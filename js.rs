use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use reqwest::cookie::Jar;

use crate::css::parse_color;
use crate::dom::{DomTree, NodeId};
use crate::net::{resolve_url, NetClient};
use crate::storage::BrowserData;

static V8_INIT: OnceLock<()> = OnceLock::new();
static LOCAL_STORAGE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn local_storage_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("Velocity").join("localStorage.json"))
}

fn local_storage_map() -> &'static Mutex<HashMap<String, String>> {
    LOCAL_STORAGE.get_or_init(|| {
        let map = local_storage_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
            .unwrap_or_default();
        Mutex::new(map)
    })
}

fn save_local_storage(map: &HashMap<String, String>) {
    if let Some(p) = local_storage_path() {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(map) {
            let _ = std::fs::write(p, json);
        }
    }
}

fn ensure_v8_initialized() {
    V8_INIT.get_or_init(|| {
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    });
}

thread_local! {
    static V8_ISOLATE: RefCell<Option<v8::OwnedIsolate>> = const { RefCell::new(None) };
}

fn with_isolate<R>(f: impl FnOnce(&mut v8::OwnedIsolate) -> R) -> R {
    ensure_v8_initialized();
    V8_ISOLATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if borrow.is_none() {
            *borrow = Some(v8::Isolate::new(Default::default()));
        }
        f(borrow.as_mut().unwrap())
    })
}

#[derive(Debug, Clone)]
pub enum ConsoleLevel {
    Log,
    Warn,
    Error,
    Info,
}

#[derive(Debug, Clone)]
pub struct ConsoleEntry {
    pub level: ConsoleLevel,
    pub message: String,
}

#[derive(Clone)]
struct JsSharedState {
    logs: Arc<Mutex<Vec<ConsoleEntry>>>,
    dom: Arc<Mutex<DomTree>>,
    canvases: Arc<Mutex<HashMap<NodeId, Pixmap>>>,
    layout_rects: Arc<Mutex<HashMap<NodeId, [f32; 4]>>>,
    checkbox_states: Arc<Mutex<HashMap<NodeId, bool>>>,
    form_values: Arc<Mutex<HashMap<NodeId, String>>>,
    mutated: Arc<Mutex<bool>>,
    canvas_dirty: Arc<Mutex<bool>>,
    page_title: Arc<Mutex<String>>,
    cookies_set: Arc<Mutex<Vec<String>>>,
    pending_redirect: Arc<Mutex<Option<String>>>,
    cookie_jar: Arc<Jar>,
    media: crate::media::MediaManager,
    adblock_enabled: bool,
    current_url: String,
}

pub struct JsRuntime {
    context: Option<v8::Global<v8::Context>>,
    state: JsSharedState,
    pub logs: Arc<Mutex<Vec<ConsoleEntry>>>,
    pub mutated: Arc<Mutex<bool>>,
    pub canvas_dirty: Arc<Mutex<bool>>,
    pub page_title: Arc<Mutex<String>>,
    pub cookies_set: Arc<Mutex<Vec<String>>>,
    pub pending_redirect: Arc<Mutex<Option<String>>>,
}

impl Drop for JsRuntime {
    fn drop(&mut self) {
        // Drop Global<Context> while the thread-local Isolate is active
        let ctx = self.context.take();
        drop(ctx);
    }
}

impl JsRuntime {
    pub fn new(
        dom: Arc<Mutex<DomTree>>,
        canvases: Arc<Mutex<HashMap<NodeId, Pixmap>>>,
        layout_rects: Arc<Mutex<HashMap<NodeId, [f32; 4]>>>,
        checkbox_states: Arc<Mutex<HashMap<NodeId, bool>>>,
        form_values: Arc<Mutex<HashMap<NodeId, String>>>,
        page_title: Arc<Mutex<String>>,
        cookie_jar: Arc<Jar>,
        media: crate::media::MediaManager,
        adblock_enabled: bool,
        current_url: &str,
    ) -> Self {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let mutated = Arc::new(Mutex::new(false));
        let canvas_dirty = Arc::new(Mutex::new(false));
        let cookies_set = Arc::new(Mutex::new(Vec::new()));
        let pending_redirect = Arc::new(Mutex::new(None));

        let state = JsSharedState {
            logs: Arc::clone(&logs),
            dom: Arc::clone(&dom),
            canvases: Arc::clone(&canvases),
            layout_rects,
            checkbox_states,
            form_values,
            mutated: Arc::clone(&mutated),
            canvas_dirty: Arc::clone(&canvas_dirty),
            page_title: Arc::clone(&page_title),
            cookies_set: Arc::clone(&cookies_set),
            pending_redirect: Arc::clone(&pending_redirect),
            cookie_jar,
            media,
            adblock_enabled,
            current_url: current_url.to_string(),
        };

        let global_ctx = with_isolate(|isolate| {
            isolate.set_slot(state.clone());
            v8::scope!(let scope, isolate);
            let ctx = v8::Context::new(&scope, Default::default());
            let scope = &mut v8::ContextScope::new(scope, ctx);

            let global = ctx.global(scope);
            let bridge = v8::Object::new(scope);

            bind_fn(scope, bridge, "log", cb_log);
            bind_fn(scope, bridge, "getById", cb_get_by_id);
            bind_fn(scope, bridge, "getAllIds", cb_get_all_ids);
            bind_fn(scope, bridge, "getTagId", cb_get_tag_id);
            bind_fn(scope, bridge, "getParentId", cb_get_parent_id);
            bind_fn(scope, bridge, "getChildren", cb_get_children);
            bind_fn(scope, bridge, "queryAll", cb_query_all);
            bind_fn(scope, bridge, "getText", cb_get_text);
            bind_fn(scope, bridge, "setText", cb_set_text);
            bind_fn(scope, bridge, "getHtml", cb_get_html);
            bind_fn(scope, bridge, "getOuterHtml", cb_get_outer_html);
            bind_fn(scope, bridge, "setHtml", cb_set_html);
            bind_fn(scope, bridge, "setStyle", cb_set_style);
            bind_fn(scope, bridge, "getAttr", cb_get_attr);
            bind_fn(scope, bridge, "getAttrs", cb_get_attrs);
            bind_fn(scope, bridge, "setAttr", cb_set_attr);
            bind_fn(scope, bridge, "createElement", cb_create_element);
            bind_fn(scope, bridge, "appendChild", cb_append_child);
            bind_fn(scope, bridge, "removeNode", cb_remove_node);
            bind_fn(scope, bridge, "removeAttr", cb_remove_attr);
            bind_fn(scope, bridge, "setTitle", cb_set_title);
            bind_fn(scope, bridge, "setCookie", cb_set_cookie);
            bind_fn(scope, bridge, "setLocation", cb_set_location);
            bind_fn(scope, bridge, "canvasRect", cb_canvas_rect);
            bind_fn(scope, bridge, "canvasPath", cb_canvas_path);
            bind_fn(scope, bridge, "canvasDrawImage", cb_canvas_draw_image);
            bind_fn(scope, bridge, "canvasReset", cb_canvas_reset);
            bind_fn(scope, bridge, "getChecked", cb_get_checked);
            bind_fn(scope, bridge, "setChecked", cb_set_checked);
            bind_fn(scope, bridge, "getValue", cb_get_value);
            bind_fn(scope, bridge, "setValue", cb_set_value);
            bind_fn(scope, bridge, "lsGet", cb_ls_get);
            bind_fn(scope, bridge, "lsSet", cb_ls_set);
            bind_fn(scope, bridge, "lsDel", cb_ls_del);
            bind_fn(scope, bridge, "lsClear", cb_ls_clear);
            bind_fn(scope, bridge, "fetchSync", cb_fetch_sync);
            bind_fn(scope, bridge, "getTagName", cb_get_tag_name);
            bind_fn(scope, bridge, "getRect", cb_get_rect);
            bind_fn(scope, bridge, "mediaPreload", cb_media_preload);
            bind_fn(scope, bridge, "mediaPlay", cb_media_play);
            bind_fn(scope, bridge, "mediaPause", cb_media_pause);
            bind_fn(scope, bridge, "mediaVolume", cb_media_volume);
            bind_fn(scope, bridge, "mediaState", cb_media_state);

            let key = v8::String::new(scope, "__cegla").unwrap();
            global.set(scope, key.into(), bridge.into());

            v8::Global::new(scope, ctx)
        });

        let mut rt = Self {
            context: Some(global_ctx),
            state,
            logs,
            mutated,
            canvas_dirty,
            page_title,
            cookies_set,
            pending_redirect,
        };

        let bootstrap = build_bootstrap_js(current_url);
        let _ = rt.eval(&bootstrap);
        rt
    }

    pub fn eval(&mut self, code: &str) -> (Result<String, String>, bool) {
        if let Ok(mut m) = self.mutated.lock() {
            *m = false;
        }

        let Some(global_ctx) = self.context.as_ref() else {
            return (Err("JS Context dropped".to_string()), false);
        };

        let state = self.state.clone();
        let logs = Arc::clone(&self.logs);

        let res = with_isolate(|isolate| {
            isolate.set_slot(state);
            v8::scope!(let scope, isolate);
            let ctx = v8::Local::new(&scope, global_ctx);
            let mut scope = v8::ContextScope::new(scope, ctx);
            let try_catch = std::pin::pin!(v8::TryCatch::new(&mut scope));
            let mut try_catch = try_catch.init();

            let Some(src) = v8::String::new(&try_catch, code) else {
                return Err("JS Error: Invalid UTF-8 script".to_string());
            };

            match v8::Script::compile(&try_catch, src, None) {
                Some(script) => match script.run(&try_catch) {
                    Some(val) => {
                        let out = val.to_rust_string_lossy(&try_catch);
                        try_catch.perform_microtask_checkpoint();
                        Ok(out)
                    }
                    None => {
                        let msg = if let Some(exc) = try_catch.exception() {
                            let s = exc.to_rust_string_lossy(&try_catch);
                            let line = try_catch
                                .message()
                                .and_then(|m| m.get_line_number(&try_catch))
                                .unwrap_or(0);
                            format!("JS Error (line {}): {}", line, s)
                        } else {
                            "JS Error".to_string()
                        };
                        if let Ok(mut l) = logs.lock() {
                            l.push(ConsoleEntry {
                                level: ConsoleLevel::Error,
                                message: msg.clone(),
                            });
                        }
                        Err(msg)
                    }
                },
                None => {
                    let msg = if let Some(exc) = try_catch.exception() {
                        let s = exc.to_rust_string_lossy(&try_catch);
                        let line = try_catch
                            .message()
                            .and_then(|m| m.get_line_number(&try_catch))
                            .unwrap_or(0);
                        format!("JS Error (line {}): {}", line, s)
                    } else {
                        "JS Error".to_string()
                    };
                    if let Ok(mut l) = logs.lock() {
                        l.push(ConsoleEntry {
                            level: ConsoleLevel::Error,
                            message: msg.clone(),
                        });
                    }
                    Err(msg)
                }
            }
        });

        let did_mutate = self
            .mutated
            .lock()
            .map(|mut m| {
                let v = *m;
                *m = false;
                v
            })
            .unwrap_or(false);
        (res, did_mutate)
    }

    pub fn dispatch_load_events(&mut self) -> bool {
        let (_, m) = self.eval("if (typeof globalThis.__ceglaDispatchLoad === 'function') globalThis.__ceglaDispatchLoad();");
        m
    }

    pub fn tick_timers(&mut self) -> bool {
        let (_, m) = self.eval("if (typeof globalThis.__ceglaTickTimers === 'function') globalThis.__ceglaTickTimers();");
        m
    }

    pub fn take_canvas_dirty(&self) -> bool {
        self.canvas_dirty
            .lock()
            .map(|mut d| {
                let v = *d;
                *d = false;
                v
            })
            .unwrap_or(false)
    }
}

fn bind_fn(
    scope: &mut v8::PinScope<'_, '_>,
    obj: v8::Local<'_, v8::Object>,
    name: &str,
    callback: impl v8::MapFnTo<v8::FunctionCallback>,
) {
    let key = v8::String::new(scope, name).unwrap();
    let func = v8::Function::new(scope, callback).unwrap();
    obj.set(scope, key.into(), func.into());
}

fn get_state(scope: &mut v8::PinScope<'_, '_>) -> Option<JsSharedState> {
    scope.get_slot::<JsSharedState>().cloned()
}

fn cb_log(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let level_str = args.get(0).to_rust_string_lossy(scope);
    let msg = args.get(1).to_rust_string_lossy(scope);
    let level = match level_str.as_str() {
        "warn" => ConsoleLevel::Warn,
        "error" => ConsoleLevel::Error,
        "info" => ConsoleLevel::Info,
        _ => ConsoleLevel::Log,
    };
    if let Some(st) = get_state(scope) {
        if let Ok(mut l) = st.logs.lock() {
            l.push(ConsoleEntry { level, message: msg });
        }
    }
}

fn cb_get_by_id(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let id_str = args.get(0).to_rust_string_lossy(scope);
    let found = get_state(scope)
        .and_then(|st| st.dom.lock().ok().and_then(|d| d.find_by_id(&id_str)))
        .map(|id| id as i32)
        .unwrap_or(-1);
    rv.set(v8::Integer::new(scope, found).into());
}

fn cb_get_all_ids(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let arr = v8::Array::new(scope, 0);
    if let Some(st) = get_state(scope) {
        if let Ok(d) = st.dom.lock() {
            let mut idx = 0u32;
            for node in &d.nodes {
                if let crate::dom::NodeData::Element(el) = &node.data {
                    if let Some(ref id_str) = el.id {
                        if !id_str.is_empty() {
                            let pair = v8::Array::new(scope, 2);
                            let s = v8::String::new(scope, id_str).unwrap();
                            let n = v8::Integer::new(scope, node.id as i32);
                            pair.set_index(scope, 0, s.into());
                            pair.set_index(scope, 1, n.into());
                            arr.set_index(scope, idx, pair.into());
                            idx += 1;
                        }
                    }
                }
            }
        }
    }
    rv.set(arr.into());
}

fn cb_get_tag_id(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let tag_str = args.get(0).to_rust_string_lossy(scope);
    let found = get_state(scope)
        .and_then(|st| st.dom.lock().ok().and_then(|d| d.find_by_tag(&tag_str)))
        .map(|id| id as i32)
        .unwrap_or(0);
    rv.set(v8::Integer::new(scope, found).into());
}

fn cb_get_parent_id(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let pid = if nid > 0 {
        get_state(scope)
            .and_then(|st| {
                st.dom
                    .lock()
                    .ok()
                    .and_then(|d| d.nodes.get(nid as NodeId).and_then(|n| n.parent))
            })
            .map(|p| p as i32)
            .unwrap_or(-1)
    } else {
        -1
    };
    rv.set(v8::Integer::new(scope, pid).into());
}

fn cb_get_children(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let arr = v8::Array::new(scope, 0);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(dom) = st.dom.lock() {
                if let Some(node) = dom.nodes.get(nid as NodeId) {
                    let mut idx = 0u32;
                    for &cid in &node.children {
                        if matches!(dom.nodes.get(cid).map(|n| &n.data), Some(crate::dom::NodeData::Element(_))) {
                            let val = v8::Integer::new(scope, cid as i32);
                            arr.set_index(scope, idx, val.into());
                            idx += 1;
                        }
                    }
                }
            }
        }
    }
    rv.set(arr.into());
}

fn cb_query_all(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let sel = args.get(0).to_rust_string_lossy(scope);
    let mut matches: Vec<i32> = Vec::new();
    if let Some(st) = get_state(scope) {
        let cb_map = st.checkbox_states.lock().ok().map(|m| m.clone()).unwrap_or_default();
        if let Ok(dom) = st.dom.lock() {
            for part in sel.split(',') {
                let s = part.trim();
                if s.is_empty() {
                    continue;
                }
                let chain: Vec<&str> = s.split_whitespace().collect();
                if chain.is_empty() {
                    continue;
                }
                let target_sel = chain[chain.len() - 1];
                for node in &dom.nodes {
                    if let crate::dom::NodeData::Element(el) = &node.data {
                        if !matches_compound_js(node.id, el, target_sel, &cb_map) {
                            continue;
                        }
                        if chain.len() > 1 {
                            let mut cur = node.parent;
                            let mut idx = (chain.len() - 2) as isize;
                            while idx >= 0 {
                                let want = chain[idx as usize];
                                let mut found_anc = false;
                                while let Some(pid) = cur {
                                    cur = dom.nodes.get(pid).and_then(|n| n.parent);
                                    if let Some(pel) = dom.element(pid) {
                                        if matches_compound_js(pid, pel, want, &cb_map) {
                                            found_anc = true;
                                            break;
                                        }
                                    }
                                }
                                if !found_anc {
                                    break;
                                }
                                idx -= 1;
                            }
                            if idx >= 0 {
                                continue;
                            }
                        }
                        if !matches.contains(&(node.id as i32)) {
                            matches.push(node.id as i32);
                        }
                    }
                }
            }
        }
    }
    let arr = v8::Array::new(scope, matches.len() as i32);
    for (i, id) in matches.iter().enumerate() {
        let val = v8::Integer::new(scope, *id);
        arr.set_index(scope, i as u32, val.into());
    }
    rv.set(arr.into());
}

fn matches_compound_js(
    nid: NodeId,
    el: &crate::dom::ElementData,
    sel: &str,
    cb_map: &HashMap<NodeId, bool>,
) -> bool {
    let mut rest = sel;
    if let Some(stripped) = rest.strip_suffix(":checked") {
        if !cb_map.get(&nid).copied().unwrap_or(false) {
            return false;
        }
        rest = stripped;
    }
    let mut base = rest;
    if let Some(b_start) = rest.find('[') {
        if let Some(b_end) = rest.rfind(']') {
            base = &rest[..b_start];
            let inner = &rest[b_start + 1..b_end];
            if let Some((k, v)) = inner.split_once('=') {
                let v_clean = v.trim().trim_matches(|c| c == '"' || c == '\'');
                if el.attrs.get(&k.trim().to_lowercase()).map(|s| s.as_str()) != Some(v_clean) {
                    return false;
                }
            } else if !el.attrs.contains_key(&inner.trim().to_lowercase()) {
                return false;
            }
        }
    }
    if base.is_empty() || base == "*" {
        return true;
    }
    let mut parts = base.split('.');
    let first = parts.next().unwrap_or("");
    if !first.is_empty() {
        if let Some(id) = first.strip_prefix('#') {
            if el.id.as_deref() != Some(id) {
                return false;
            }
        } else if el.tag != first.to_lowercase() {
            return false;
        }
    }
    for cls in parts {
        if !cls.is_empty() && !el.classes.iter().any(|c| c == cls) {
            return false;
        }
    }
    true
}

fn cb_get_text(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid < 0 {
        rv.set(v8::String::new(scope, "").unwrap().into());
        return;
    }
    let txt = get_state(scope)
        .and_then(|st| st.dom.lock().ok().map(|d| d.text_content(nid as NodeId)))
        .unwrap_or_default();
    rv.set(v8::String::new(scope, &txt).unwrap().into());
}

fn cb_set_text(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let txt = args.get(1).to_rust_string_lossy(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                d.set_text_content(nid as NodeId, &txt);
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_get_html(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let html = if nid >= 0 {
        get_state(scope)
            .and_then(|st| st.dom.lock().ok().map(|d| d.serialize_children(nid as NodeId)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    rv.set(v8::String::new(scope, &html).unwrap().into());
}

fn cb_get_outer_html(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let html = if nid >= 0 {
        get_state(scope)
            .and_then(|st| st.dom.lock().ok().map(|d| d.serialize_element(nid as NodeId)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    rv.set(v8::String::new(scope, &html).unwrap().into());
}

fn cb_set_html(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let html = args.get(1).to_rust_string_lossy(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                d.set_inner_html(nid as NodeId, &html);
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_set_style(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let prop = args.get(1).to_rust_string_lossy(scope);
    let val = args.get(2).to_rust_string_lossy(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                if let Some(el) = d.element_mut(nid as NodeId) {
                    let prop_lower = prop.trim().to_ascii_lowercase();
                    let val_trim = val.trim();
                    let mut parts: Vec<String> = el
                        .inline_style
                        .split(';')
                        .filter_map(|decl| {
                            let d = decl.trim();
                            if d.is_empty() {
                                return None;
                            }
                            if let Some((k, _)) = d.split_once(':') {
                                if k.trim().eq_ignore_ascii_case(&prop_lower) {
                                    return None;
                                }
                            }
                            Some(d.to_string())
                        })
                        .collect();
                    if !val_trim.is_empty() {
                        parts.push(format!("{}:{}", prop_lower, val_trim));
                    }
                    el.inline_style = parts.join(";");
                    if !el.inline_style.is_empty() {
                        el.inline_style.push(';');
                    }
                }
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_get_attr(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let key = args.get(1).to_rust_string_lossy(scope).to_lowercase();
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(d) = st.dom.lock() {
                if let Some(el) = d.element(nid as NodeId) {
                    if let Some(v) = el.attrs.get(&key) {
                        rv.set(v8::String::new(scope, v).unwrap().into());
                        return;
                    }
                }
            }
        }
    }
    rv.set(v8::null(scope).into());
}

fn cb_get_attrs(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let arr = v8::Array::new(scope, 0);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(d) = st.dom.lock() {
                if let Some(el) = d.element(nid as NodeId) {
                    let mut idx = 0u32;
                    for (k, v) in &el.attrs {
                        let obj = v8::Object::new(scope);
                        let nk = v8::String::new(scope, "name").unwrap();
                        let vk = v8::String::new(scope, "value").unwrap();
                        let nv = v8::String::new(scope, k).unwrap();
                        let vv = v8::String::new(scope, v).unwrap();
                        obj.set(scope, nk.into(), nv.into());
                        obj.set(scope, vk.into(), vv.into());
                        arr.set_index(scope, idx, obj.into());
                        idx += 1;
                    }
                }
            }
        }
    }
    rv.set(arr.into());
}

fn cb_set_attr(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let key = args.get(1).to_rust_string_lossy(scope).to_lowercase();
    let val = args.get(2).to_rust_string_lossy(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                if let Some(el) = d.element_mut(nid as NodeId) {
                    if key == "style" {
                        el.inline_style = val.clone();
                    } else if key == "class" {
                        el.classes = val.split_whitespace().map(|s| s.to_string()).collect();
                    } else if key == "id" {
                        el.id = if val.is_empty() { None } else { Some(val.clone()) };
                    }
                    el.attrs.insert(key, val);
                }
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_remove_attr(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let key = args.get(1).to_rust_string_lossy(scope).to_lowercase();
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                if let Some(el) = d.element_mut(nid as NodeId) {
                    el.attrs.remove(&key);
                    if key == "style" {
                        el.inline_style.clear();
                    } else if key == "class" {
                        el.classes.clear();
                    } else if key == "id" {
                        el.id = None;
                    }
                }
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_remove_node(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid > 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                let target = nid as NodeId;
                if let Some(parent_id) = d.nodes.get(target).and_then(|n| n.parent) {
                    if let Some(p) = d.nodes.get_mut(parent_id) {
                        p.children.retain(|&c| c != target);
                    }
                }
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_create_element(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let tag = args.get(0).to_rust_string_lossy(scope);
    let nid = get_state(scope)
        .and_then(|st| st.dom.lock().ok().map(|mut d| d.create_element(&tag) as i32))
        .unwrap_or(-1);
    rv.set(v8::Integer::new(scope, nid).into());
}

fn cb_append_child(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let parent = args.get(0).int32_value(scope).unwrap_or(-1);
    let child = args.get(1).int32_value(scope).unwrap_or(-1);
    if parent >= 0 && child >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut d) = st.dom.lock() {
                d.append_child(parent as NodeId, child as NodeId);
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_canvas_draw_image(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid < 0 {
        return;
    }
    let cw = args.get(1).int32_value(scope).unwrap_or(300).clamp(1, 4096) as u32;
    let ch = args.get(2).int32_value(scope).unwrap_or(150).clamp(1, 4096) as u32;
    let src = args.get(3).to_rust_string_lossy(scope);
    let sx = args.get(4).number_value(scope).unwrap_or(0.0) as f32;
    let sy = args.get(5).number_value(scope).unwrap_or(0.0) as f32;
    let sw = args.get(6).number_value(scope).unwrap_or(0.0) as f32;
    let sh = args.get(7).number_value(scope).unwrap_or(0.0) as f32;
    let dx = args.get(8).number_value(scope).unwrap_or(0.0) as f32;
    let dy = args.get(9).number_value(scope).unwrap_or(0.0) as f32;
    let dw = args.get(10).number_value(scope).unwrap_or(0.0) as f32;
    let dh = args.get(11).number_value(scope).unwrap_or(0.0) as f32;
    if src.is_empty()
        || !sx.is_finite()
        || !sy.is_finite()
        || !sw.is_finite()
        || !sh.is_finite()
        || !dx.is_finite()
        || !dy.is_finite()
        || !dw.is_finite()
        || !dh.is_finite()
    {
        return;
    }
    static IMG_CACHE: std::sync::OnceLock<Mutex<HashMap<String, Option<Pixmap>>>> = std::sync::OnceLock::new();
    static HTTP_CLIENT: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();
    let cache = IMG_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let Some(st) = get_state(scope) else { return; };
    let resolved = crate::net::resolve_url(&st.current_url, &src);

    let img_pix = {
        let cached = cache.lock().ok().and_then(|c| c.get(&resolved).cloned());
        if let Some(opt_p) = cached {
            opt_p
        } else if let Some(rest) = resolved.strip_prefix("data:") {
            let decoded = rest.split_once(',').and_then(|(meta, payload)| {
                if meta.contains(";base64") {
                    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, payload.trim()).ok()
                } else {
                    Some(payload.as_bytes().to_vec())
                }
            });
            let p = decoded.and_then(|b| crate::paint::decode_image_or_svg(&b, "", &resolved));
            if let Ok(mut c) = cache.lock() {
                c.insert(resolved.clone(), p.clone());
            }
            p
        } else if resolved.starts_with("http://") || resolved.starts_with("https://") {
            let client = HTTP_CLIENT.get_or_init(|| {
                reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(3))
                    .build()
                    .unwrap_or_else(|_| reqwest::blocking::Client::new())
            });
            let fetched = client.get(&resolved).send().ok().and_then(|r| {
                let ct = r.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                r.bytes().ok().map(|b| (b.to_vec(), ct))
            });
            let p = fetched.and_then(|(b, ct)| crate::paint::decode_image_or_svg(&b, &ct, &resolved));
            if let Ok(mut c) = cache.lock() {
                c.insert(resolved.clone(), p.clone());
            }
            p
        } else {
            None
        }
    };

    if let Some(src_pix) = img_pix {
        if let Ok(mut map) = st.canvases.lock() {
            if let Some(dst) = ensure_canvas_pixmap(&mut map, nid as NodeId, cw, ch) {
                let src_w = if sw > 0.0 { sw } else { src_pix.width() as f32 };
                let src_h = if sh > 0.0 { sh } else { src_pix.height() as f32 };
                let dst_w = if dw > 0.0 { dw } else { src_w };
                let dst_h = if dh > 0.0 { dh } else { src_h };
                if src_w > 0.5 && src_h > 0.5 && dst_w > 0.5 && dst_h > 0.5 {
                    let scale_x = dst_w / src_w;
                    let scale_y = dst_h / src_h;
                    let tx = dx - sx * scale_x;
                    let ty = dy - sy * scale_y;
                    if scale_x.is_finite() && scale_y.is_finite() && tx.is_finite() && ty.is_finite() {
                        if let Some(clip_rect) = Rect::from_xywh(dx, dy, dst_w, dst_h) {
                            let mut pb = PathBuilder::new();
                            pb.push_rect(clip_rect);
                            if let Some(clip_path) = pb.finish() {
                                let mut mask = tiny_skia::Mask::new(dst.width(), dst.height());
                                if let Some(ref mut m) = mask {
                                    m.fill_path(&clip_path, tiny_skia::FillRule::Winding, false, Transform::identity());
                                }
                                dst.draw_pixmap(
                                    0,
                                    0,
                                    src_pix.as_ref(),
                                    &tiny_skia::PixmapPaint::default(),
                                    Transform::from_translate(tx, ty).pre_scale(scale_x, scale_y),
                                    mask.as_ref(),
                                );
                            }
                        }
                    }
                }
            }
        }
        if let Ok(mut m) = st.canvas_dirty.lock() {
            *m = true;
        }
    }
}

fn cb_canvas_reset(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid < 0 {
        return;
    }
    let cw = args.get(1).int32_value(scope).unwrap_or(300).clamp(1, 4096) as u32;
    let ch = args.get(2).int32_value(scope).unwrap_or(150).clamp(1, 4096) as u32;
    if let Some(st) = get_state(scope) {
        if let Ok(mut map) = st.canvases.lock() {
            if let Some(pix) = Pixmap::new(cw, ch) {
                map.insert(nid as NodeId, pix);
            }
        }
        if let Ok(mut m) = st.canvas_dirty.lock() {
            *m = true;
        }
    }
}

fn cb_set_title(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let t = args.get(0).to_rust_string_lossy(scope);
    if let Some(st) = get_state(scope) {
        if let Ok(mut pt) = st.page_title.lock() {
            *pt = t;
        }
    }
}

fn cb_set_cookie(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let c = args.get(0).to_rust_string_lossy(scope);
    if let Some(st) = get_state(scope) {
        if let Ok(mut list) = st.cookies_set.lock() {
            list.push(c);
        }
    }
}

fn cb_set_location(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let u = args.get(0).to_rust_string_lossy(scope);
    if !u.is_empty() {
        if let Some(st) = get_state(scope) {
            if let Ok(mut r) = st.pending_redirect.lock() {
                *r = Some(u);
            }
        }
    }
}

fn ensure_canvas_pixmap<'a>(
    map: &'a mut HashMap<NodeId, Pixmap>,
    nid: NodeId,
    w: u32,
    h: u32,
) -> Option<&'a mut Pixmap> {
    let w = w.clamp(1, 2048);
    let h = h.clamp(1, 2048);
    let needs_new = map
        .get(&nid)
        .map(|p| p.width() != w || p.height() != h)
        .unwrap_or(true);
    if needs_new {
        if let Some(p) = Pixmap::new(w, h) {
            map.insert(nid, p);
        }
    }
    map.get_mut(&nid)
}

fn cb_canvas_rect(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid < 0 {
        return;
    }
    let cw = args.get(1).int32_value(scope).unwrap_or(300).max(1) as u32;
    let ch = args.get(2).int32_value(scope).unwrap_or(150).max(1) as u32;
    let mode = args.get(3).to_rust_string_lossy(scope);
    let x = args.get(4).number_value(scope).unwrap_or(0.0) as f32;
    let y = args.get(5).number_value(scope).unwrap_or(0.0) as f32;
    let rw = args.get(6).number_value(scope).unwrap_or(0.0) as f32;
    let rh = args.get(7).number_value(scope).unwrap_or(0.0) as f32;
    let color_str = args.get(8).to_rust_string_lossy(scope);
    let lw = args.get(9).number_value(scope).unwrap_or(1.0) as f32;

    if let Some(st) = get_state(scope) {
        if let Ok(mut map) = st.canvases.lock() {
            if let Some(pix) = ensure_canvas_pixmap(&mut map, nid as NodeId, cw, ch) {
                if let Some(rect) = Rect::from_xywh(x, y, rw, rh) {
                    if mode == "clear" {
                        let mut p = Paint::default();
                        p.blend_mode = tiny_skia::BlendMode::Clear;
                        pix.fill_rect(rect, &p, Transform::identity(), None);
                    } else if mode == "stroke" {
                        let c = parse_color(&color_str).unwrap_or(crate::css::Rgba::BLACK);
                        let mut p = Paint::default();
                        p.set_color_rgba8(c.r, c.g, c.b, c.a);
                        p.anti_alias = true;
                        let mut pb = PathBuilder::new();
                        pb.push_rect(rect);
                        if let Some(path) = pb.finish() {
                            let mut stroke = Stroke::default();
                            stroke.width = lw.max(0.5);
                            pix.stroke_path(&path, &p, &stroke, Transform::identity(), None);
                        }
                    } else {
                        let c = parse_color(&color_str).unwrap_or(crate::css::Rgba::BLACK);
                        let mut p = Paint::default();
                        p.set_color_rgba8(c.r, c.g, c.b, c.a);
                        p.anti_alias = true;
                        pix.fill_rect(rect, &p, Transform::identity(), None);
                    }
                }
            }
        }
        if let Ok(mut m) = st.canvas_dirty.lock() {
            *m = true;
        }
    }
}

fn cb_canvas_path(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid < 0 {
        return;
    }
    let cw = args.get(1).int32_value(scope).unwrap_or(300).max(1) as u32;
    let ch = args.get(2).int32_value(scope).unwrap_or(150).max(1) as u32;
    let mode = args.get(3).to_rust_string_lossy(scope);
    let cmds_json = args.get(4).to_rust_string_lossy(scope);
    let color_str = args.get(5).to_rust_string_lossy(scope);
    let lw = args.get(6).number_value(scope).unwrap_or(1.0) as f32;

    let Ok(cmds) = serde_json::from_str::<Vec<serde_json::Value>>(&cmds_json) else {
        return;
    };
    let mut pb = PathBuilder::new();
    for cmd in cmds {
        let op = cmd.get(0).and_then(|v| v.as_str()).unwrap_or("");
        match op {
            "M" => {
                let x = cmd.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = cmd.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                pb.move_to(x, y);
            }
            "L" => {
                let x = cmd.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = cmd.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                pb.line_to(x, y);
            }
            "R" => {
                let x = cmd.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y = cmd.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let w = cmd.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let h = cmd.get(4).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                if let Some(r) = Rect::from_xywh(x, y, w, h) {
                    pb.push_rect(r);
                }
            }
            "A" => {
                let cx = cmd.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let cy = cmd.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let r = cmd.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                if r > 0.0 {
                    pb.push_circle(cx, cy, r);
                }
            }
            "Z" => pb.close(),
            _ => {}
        }
    }
    let Some(path) = pb.finish() else {
        return;
    };

    if let Some(st) = get_state(scope) {
        if let Ok(mut map) = st.canvases.lock() {
            if let Some(pix) = ensure_canvas_pixmap(&mut map, nid as NodeId, cw, ch) {
                let c = parse_color(&color_str).unwrap_or(crate::css::Rgba::BLACK);
                let mut p = Paint::default();
                p.set_color_rgba8(c.r, c.g, c.b, c.a);
                p.anti_alias = true;
                if mode == "stroke" {
                    let mut stroke = Stroke::default();
                    stroke.width = lw.max(0.5);
                    pix.stroke_path(&path, &p, &stroke, Transform::identity(), None);
                } else {
                    pix.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
        if let Ok(mut m) = st.canvas_dirty.lock() {
            *m = true;
        }
    }
}

fn cb_get_checked(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let checked = if nid >= 0 {
        get_state(scope)
            .and_then(|st| {
                st.checkbox_states
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&(nid as NodeId)).copied())
            })
            .unwrap_or(false)
    } else {
        false
    };
    rv.set(v8::Boolean::new(scope, checked).into());
}

fn cb_set_checked(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let val = args.get(1).boolean_value(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut m) = st.checkbox_states.lock() {
                m.insert(nid as NodeId, val);
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_get_value(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let val = if nid >= 0 {
        get_state(scope)
            .and_then(|st| {
                st.form_values
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&(nid as NodeId)).cloned())
                    .or_else(|| {
                        st.dom.lock().ok().and_then(|d| {
                            let el = d.element(nid as NodeId)?;
                            if el.tag == "select" {
                                let mut first: Option<String> = None;
                                for &cid in &d.nodes[nid as NodeId].children {
                                    if let Some(oel) = d.element(cid) {
                                        if oel.tag == "option" {
                                            let v = oel.attrs.get("value").cloned().unwrap_or_else(|| d.text_content(cid).trim().to_string());
                                            if oel.attrs.contains_key("selected") {
                                                return Some(v);
                                            }
                                            if first.is_none() {
                                                first = Some(v);
                                            }
                                        }
                                    }
                                }
                                first
                            } else {
                                el.attrs.get("value").cloned()
                            }
                        })
                    })
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    rv.set(v8::String::new(scope, &val).unwrap().into());
}

fn cb_set_value(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let val = args.get(1).to_rust_string_lossy(scope);
    if nid >= 0 {
        if let Some(st) = get_state(scope) {
            if let Ok(mut m) = st.form_values.lock() {
                m.insert(nid as NodeId, val);
            }
            if let Ok(mut m) = st.mutated.lock() {
                *m = true;
            }
        }
    }
}

fn cb_ls_get(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let k = args.get(0).to_rust_string_lossy(scope);
    let val = local_storage_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&k).cloned());
    match val {
        Some(v) => rv.set(v8::String::new(scope, &v).unwrap().into()),
        None => rv.set(v8::null(scope).into()),
    }
}

fn cb_ls_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let k = args.get(0).to_rust_string_lossy(scope);
    let v = args.get(1).to_rust_string_lossy(scope);
    if let Ok(mut m) = local_storage_map().lock() {
        m.insert(k, v);
        save_local_storage(&m);
    }
}

fn cb_ls_del(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let k = args.get(0).to_rust_string_lossy(scope);
    if let Ok(mut m) = local_storage_map().lock() {
        m.remove(&k);
        save_local_storage(&m);
    }
}

fn cb_ls_clear(
    _scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Ok(mut m) = local_storage_map().lock() {
        m.clear();
        save_local_storage(&m);
    }
}

fn cb_get_tag_name(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    if nid >= 0 {
        if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
            if let Ok(dom) = st.dom.lock() {
                if let Some(el) = dom.element(nid as usize) {
                    let tag = el.tag.to_uppercase();
                    rv.set(v8::String::new(scope, &tag).unwrap().into());
                    return;
                }
            }
        }
    }
    rv.set(v8::String::new(scope, "DIV").unwrap().into());
}

fn cb_get_rect(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let nid = args.get(0).int32_value(scope).unwrap_or(-1);
    let r = if nid >= 0 {
        get_state(scope)
            .and_then(|st| {
                st.layout_rects
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&(nid as NodeId)).copied())
                    .or_else(|| {
                        st.dom.lock().ok().and_then(|d| {
                            d.element(nid as NodeId).map(|e| {
                                if e.tag == "html" || e.tag == "body" {
                                    [0.0, 0.0, 1280.0, 800.0]
                                } else {
                                    let w = e.attrs.get("width").and_then(|s| s.parse::<f32>().ok()).unwrap_or(600.0);
                                    let h = e.attrs.get("height").and_then(|s| s.parse::<f32>().ok()).unwrap_or(150.0);
                                    [0.0, 0.0, w, h]
                                }
                            })
                        })
                    })
            })
            .unwrap_or([0.0, 0.0, 600.0, 150.0])
    } else {
        [0.0, 0.0, 600.0, 150.0]
    };
    let arr = v8::Array::new(scope, 4);
    for (i, v) in r.iter().enumerate() {
        let num = v8::Number::new(scope, *v as f64);
        arr.set_index(scope, i as u32, num.into());
    }
    rv.set(arr.into());
}

fn cb_media_preload(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let url = args.get(0).to_rust_string_lossy(scope);
    if url.trim().is_empty() {
        return;
    }
    if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
        let resolved = crate::net::resolve_url(&st.current_url, &url);
        st.media.preload(&resolved, Some(Arc::clone(&st.cookie_jar)));
    }
}

fn cb_media_play(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let key = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let vol = args.get(2).number_value(scope).unwrap_or(1.0) as f32;
    let looped = args.get(3).boolean_value(scope);
    if url.trim().is_empty() {
        return;
    }
    if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
        let resolved = crate::net::resolve_url(&st.current_url, &url);
        st.media.play(&key, &resolved, Some(Arc::clone(&st.cookie_jar)), vol, looped);
    }
}

fn cb_media_pause(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let key = args.get(0).to_rust_string_lossy(scope);
    if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
        st.media.pause(&key);
    }
}

fn cb_media_volume(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let key = args.get(0).to_rust_string_lossy(scope);
    let vol = args.get(1).number_value(scope).unwrap_or(1.0) as f32;
    let muted = args.get(2).boolean_value(scope);
    if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
        st.media.set_volume(&key, vol, muted);
    }
}

fn cb_media_state(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let key = args.get(0).to_rust_string_lossy(scope);
    let (playing, current_time) = if let Some(st) = scope.get_slot::<JsSharedState>().cloned() {
        (st.media.is_playing(&key), st.media.current_time(&key))
    } else {
        (false, 0.0)
    };
    let json = serde_json::json!({ "playing": playing, "currentTime": current_time }).to_string();
    rv.set(v8::String::new(scope, &json).unwrap().into());
}

fn cb_fetch_sync(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let raw_url = args.get(0).to_rust_string_lossy(scope);
    let method = args.get(1).to_rust_string_lossy(scope).to_uppercase();
    let body = args.get(2).to_rust_string_lossy(scope);

    let (ok, status, text) = if let Some(st) = get_state(scope) {
        let full = resolve_url(&st.current_url, &raw_url);
        let mut net = NetClient::with_jar(Arc::clone(&st.cookie_jar), st.adblock_enabled);
        if method == "POST" {
            match net.fetch_post(&full, &body) {
                Ok((s, t)) => ((200..300).contains(&s), s, t),
                Err(e) => (false, 500, e),
            }
        } else {
            let (res, _) = net.fetch(&full, &BrowserData::default());
            match res {
                Ok(r) => (
                    (200..300).contains(&r.status),
                    r.status,
                    String::from_utf8_lossy(&r.body).to_string(),
                ),
                Err(e) => (false, 500, e),
            }
        }
    } else {
        (false, 500, String::new())
    };
    let json = serde_json::json!({ "ok": ok, "status": status, "text": text }).to_string();
    rv.set(v8::String::new(scope, &json).unwrap().into());
}

fn build_bootstrap_js(current_url: &str) -> String {
    format!(
        r###"
        globalThis.window = globalThis;
        globalThis.self = globalThis;
        globalThis.top = globalThis;
        globalThis.parent = globalThis;
        globalThis.frames = globalThis;
        globalThis.self = globalThis;
        globalThis.top = globalThis;
        globalThis.parent = globalThis;

        globalThis.console = {{
            log: (...a) => __cegla.log("log", a.map(x => String(x)).join(" ")),
            warn: (...a) => __cegla.log("warn", a.map(x => String(x)).join(" ")),
            error: (...a) => __cegla.log("error", a.map(x => String(x)).join(" ")),
            info: (...a) => __cegla.log("info", a.map(x => String(x)).join(" ")),
            debug: (...a) => __cegla.log("log", a.map(x => String(x)).join(" ")),
        }};
        globalThis.alert = (msg) => __cegla.log("info", "[alert] " + String(msg));
        globalThis.confirm = () => true;
        globalThis.prompt = (_m, def) => def || "";

        let __href = {url:?};
        let __parsedUrl;
        try {{
            const m = __href.match(/^([a-zA-Z][a-zA-Z0-9+.-]*:)\/\/([^\/:?#]+)(:\d+)?([^?#]*)(\?[^#]*)?(#.*)?$/);
            __parsedUrl = m ? {{
                protocol: m[1], hostname: m[2], port: (m[3] || "").slice(1),
                host: m[2] + (m[3] || ""), pathname: m[4] || "/",
                search: m[5] || "", hash: m[6] || "",
                origin: m[1] + "//" + m[2] + (m[3] || "")
            }} : {{ protocol: "https:", hostname: "", port: "", host: "", pathname: "/", search: "", hash: "", origin: "" }};
        }} catch (_) {{
            __parsedUrl = {{ protocol: "https:", hostname: "", port: "", host: "", pathname: "/", search: "", hash: "", origin: "" }};
        }}

        globalThis.location = {{
            get href() {{ return __href; }},
            set href(v) {{ __href = String(v); __cegla.setLocation(__href); }},
            get protocol() {{ return __parsedUrl.protocol; }},
            get host() {{ return __parsedUrl.host; }},
            get hostname() {{ return __parsedUrl.hostname; }},
            get port() {{ return __parsedUrl.port; }},
            get pathname() {{ return __parsedUrl.pathname; }},
            get search() {{ return __parsedUrl.search; }},
            get hash() {{ return __parsedUrl.hash; }},
            set hash(v) {{
                const h = String(v);
                const nh = h.startsWith("#") ? h : ("#" + h);
                if (__parsedUrl.hash !== nh) {{
                    __parsedUrl.hash = nh;
                    __href = __href.split("#")[0] + nh;
                    const ev = new Event("hashchange", {{ bubbles: false }});
                    globalThis.dispatchEvent(ev);
                }}
            }},
            get origin() {{ return __parsedUrl.origin; }},
            replace: (v) => {{ __href = String(v); __cegla.setLocation(__href); }},
            assign: (v) => {{ __href = String(v); __cegla.setLocation(__href); }},
            reload: () => {{ __cegla.setLocation(__href); }},
            toString: () => __href,
        }};

        globalThis.navigator = {{
            userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36 Velocity/1.0",
            appVersion: "5.0 (Windows NT 10.0; Win64; x64)",
            appName: "Netscape",
            platform: "Win32",
            language: "pl-PL",
            languages: ["pl-PL", "pl", "en-US", "en"],
            onLine: true,
            cookieEnabled: true,
            hardwareConcurrency: 8,
            deviceMemory: 8,
            maxTouchPoints: 0,
            vendor: "Velocity",
            webdriver: false,
            userAgentData: {{ brands: [{{ brand: "Velocity", version: "1" }}], mobile: false, platform: "Windows" }},
            clipboard: {{ writeText: () => Promise.resolve(), readText: () => Promise.resolve("") }},
            permissions: {{ query: () => Promise.resolve({{ state: "granted" }}) }},
            geolocation: {{
                getCurrentPosition: (_ok, err) => {{ if (typeof err === "function") err({{ code: 2, message: "Geolocation unavailable" }}); }},
                watchPosition: () => 0,
                clearWatch: () => {{}}
            }},
            serviceWorker: {{
                register: () => Promise.resolve({{ scope: "/" }}),
                ready: Promise.resolve({{}}),
                controller: null,
                addEventListener: () => {{}}
            }}
        }};

        globalThis.screen = {{
            width: 1920, height: 1080, availWidth: 1920, availHeight: 1040,
            colorDepth: 24, pixelDepth: 24, orientation: {{ type: "landscape-primary", angle: 0 }}
        }};
        globalThis.innerWidth = 1280;
        globalThis.innerHeight = 800;
        globalThis.outerWidth = 1280;
        globalThis.outerHeight = 820;
        globalThis.devicePixelRatio = 1;
        globalThis.scrollX = 0;
        globalThis.scrollY = 0;
        globalThis.pageXOffset = 0;
        globalThis.pageYOffset = 0;
        globalThis.scrollTo = () => {{}};
        globalThis.scroll = () => {{}};

        globalThis.history = {{
            length: 1,
            state: null,
            pushState: (s, _t, u) => {{ history.state = s; if (u) __href = String(u); }},
            replaceState: (s, _t, u) => {{ history.state = s; if (u) __href = String(u); }},
            back: () => {{}}, forward: () => {{}}, go: () => {{}}
        }};

        function __makeStorage() {{
            const m = new Map();
            return {{
                get length() {{ return m.size; }},
                getItem: (k) => m.has(String(k)) ? m.get(String(k)) : null,
                setItem: (k, v) => {{ m.set(String(k), String(v)); }},
                removeItem: (k) => {{ m.delete(String(k)); }},
                clear: () => {{ m.clear(); }},
                key: (i) => Array.from(m.keys())[i] ?? null,
            }};
        }}
        globalThis.localStorage = {{
            get length() {{ return 0; }},
            getItem: (k) => __cegla.lsGet(String(k)),
            setItem: (k, v) => __cegla.lsSet(String(k), String(v)),
            removeItem: (k) => __cegla.lsDel(String(k)),
            clear: () => __cegla.lsClear(),
            key: () => null,
        }};
        globalThis.sessionStorage = __makeStorage();

        const __startPerf = Date.now();
        globalThis.performance = {{
            now: () => Date.now() - __startPerf,
            timeOrigin: __startPerf,
            mark: () => {{}}, measure: () => {{}}, getEntriesByType: () => [],
        }};

        let __timerId = 1;
        const __timers = new Map();
        globalThis.setTimeout = (fn, ms = 0, ...args) => {{
            const id = __timerId++;
            const delay = Math.max(0, Number(ms) || 0);
            const cb = typeof fn === "string" ? (() => (0, eval)(fn)) : fn;
            if (typeof cb === "function") {{
                __timers.set(id, {{ fn: cb, args, delay, nextRun: Date.now() + delay, repeat: false }});
            }}
            return id;
        }};
        globalThis.clearTimeout = (id) => {{ __timers.delete(id); }};
        globalThis.setInterval = (fn, ms = 16, ...args) => {{
            const id = __timerId++;
            const delay = Math.max(16, Number(ms) || 16);
            const cb = typeof fn === "string" ? (() => (0, eval)(fn)) : fn;
            if (typeof cb === "function") {{
                __timers.set(id, {{ fn: cb, args, delay, nextRun: Date.now() + delay, repeat: true }});
            }}
            return id;
        }};
        globalThis.clearInterval = (id) => {{ __timers.delete(id); }};
        globalThis.__ceglaTickTimers = () => {{
            const start = Date.now();
            let count = 0;
            for (const [id, t] of Array.from(__timers.entries())) {{
                if (count >= 64 || (Date.now() - start) >= 12) break;
                if (start >= t.nextRun) {{
                    count++;
                    if (t.repeat) {{
                        t.nextRun = start + t.delay;
                    }} else {{
                        __timers.delete(id);
                    }}
                    if (typeof t.fn === "function") {{
                        try {{ t.fn(...t.args); }} catch (e) {{ console.error(e); }}
                    }}
                }}
            }}
        }};
        globalThis.requestAnimationFrame = (fn) => typeof fn === "function" ? setTimeout(() => fn(performance.now()), 16) : 0;
        globalThis.cancelAnimationFrame = (id) => clearTimeout(id);
        globalThis.Image = class {{
            constructor(w = 0, h = 0) {{
                this.width = w; this.height = h;
                this.naturalWidth = w || 100; this.naturalHeight = h || 100;
                this.complete = false; this._src = "";
                this.onload = null; this.onerror = null;
                this._listeners = new Map();
            }}
            get src() {{ return this._src; }}
            set src(v) {{
                this._src = String(v || "");
                this.complete = true;
                setTimeout(() => {{
                    if (typeof this.onload === "function") this.onload(new Event("load"));
                    for (const fn of (this._listeners.get("load") || [])) {{
                        try {{
                            if (typeof fn === "function") fn(new Event("load"));
                            else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(new Event("load"));
                        }} catch (e) {{ console.error(e); }}
                    }}
                }}, 0);
            }}
            addEventListener(t, fn) {{ if (!this._listeners.has(t)) this._listeners.set(t, []); this._listeners.get(t).push(fn); }}
            removeEventListener() {{}}
        }};
        globalThis.cancelAnimationFrame = (id) => {{ __timers.delete(id); }};

        globalThis.btoa = (str) => {{
            const chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
            let out = "";
            const s = String(str);
            for (let i = 0; i < s.length; ) {{
                const a = s.charCodeAt(i++);
                const b = i < s.length ? s.charCodeAt(i++) : NaN;
                const c = i < s.length ? s.charCodeAt(i++) : NaN;
                const e1 = a >> 2;
                const e2 = ((a & 3) << 4) | (isNaN(b) ? 0 : (b >> 4));
                const e3 = isNaN(b) ? 64 : (((b & 15) << 2) | (isNaN(c) ? 0 : (c >> 6)));
                const e4 = isNaN(c) ? 64 : (c & 63);
                out += chars.charAt(e1) + chars.charAt(e2) + chars.charAt(e3) + chars.charAt(e4);
            }}
            return out;
        }};
        globalThis.atob = (str) => {{
            const chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
            let out = "";
            const s = String(str).replace(/=+$/, "");
            for (let i = 0; i < s.length; ) {{
                const e1 = chars.indexOf(s.charAt(i++));
                const e2 = chars.indexOf(s.charAt(i++));
                const e3 = chars.indexOf(s.charAt(i++));
                const e4 = chars.indexOf(s.charAt(i++));
                const a = (e1 << 2) | (e2 >> 4);
                const b = ((e2 & 15) << 4) | (e3 >> 2);
                const c = ((e3 & 3) << 6) | e4;
                out += String.fromCharCode(a);
                if (e3 !== 64 && e3 !== -1) out += String.fromCharCode(b);
                if (e4 !== 64 && e4 !== -1) out += String.fromCharCode(c);
            }}
            return out;
        }};

        globalThis.TextEncoder = class {{ encode(s) {{ return new Uint8Array(Array.from(unescape(encodeURIComponent(String(s)))).map(c => c.charCodeAt(0))); }} }};
        globalThis.TextDecoder = class {{ decode(arr) {{ return decodeURIComponent(escape(String.fromCharCode(...new Uint8Array(arr)))); }} }};

        globalThis.URLSearchParams = class {{
            constructor(init = "") {{
                this._map = new Map();
                const s = String(init).replace(/^\?/, "");
                if (s) for (const part of s.split("&")) {{
                    const [k, v = ""] = part.split("=");
                    this._map.set(decodeURIComponent(k), decodeURIComponent(v));
                }}
            }}
            get(k) {{ return this._map.has(k) ? this._map.get(k) : null; }}
            set(k, v) {{ this._map.set(String(k), String(v)); }}
            has(k) {{ return this._map.has(k); }}
            delete(k) {{ this._map.delete(k); }}
            toString() {{ return Array.from(this._map.entries()).map(([k,v]) => encodeURIComponent(k)+"="+encodeURIComponent(v)).join("&"); }}
        }};
        globalThis.URL = class {{
            constructor(url, base) {{
                this.href = base ? String(url) : String(url);
                const m = this.href.match(/^([a-zA-Z]+:)\/\/([^\/:?#]+)(:\d+)?([^?#]*)(\?[^#]*)?(#.*)?$/);
                this.protocol = m ? m[1] : "https:";
                this.hostname = m ? m[2] : "";
                this.port = m && m[3] ? m[3].slice(1) : "";
                this.host = this.hostname + (this.port ? ":" + this.port : "");
                this.pathname = m && m[4] ? m[4] : "/";
                this.search = m && m[5] ? m[5] : "";
                this.hash = m && m[6] ? m[6] : "";
                this.origin = this.protocol + "//" + this.host;
                this.searchParams = new URLSearchParams(this.search);
            }}
            toString() {{ return this.href; }}
        }};

        globalThis.Event = class {{
            constructor(type, opts = {{}}) {{
                this.type = type;
                this.bubbles = !!opts.bubbles;
                this.cancelable = !!opts.cancelable;
                this.defaultPrevented = false;
                this.cancelBubble = false;
            }}
            preventDefault() {{ if (this.cancelable) this.defaultPrevented = true; }}
            stopPropagation() {{ this.cancelBubble = true; }}
        }};
        let __audioSeq = 0;
        globalThis.Audio = class {{
            constructor(src = "") {{
                this._key = "audio_" + (++__audioSeq);
                this._src = String(src || "");
                if (this._src) __cegla.mediaPreload(this._src);
                this._volume = 1.0;
                this._muted = false;
                this.duration = 0;
                this.ended = false;
                this.loop = false;
                this._listeners = new Map();
            }}
            get src() {{ return this._src; }}
            set src(v) {{ this._src = String(v || ""); if (this._src) __cegla.mediaPreload(this._src); }}
            get volume() {{ return this._volume; }}
            set volume(v) {{ this._volume = Math.max(0, Math.min(1, Number(v) || 0)); __cegla.mediaVolume(this._key, this._volume, this._muted); }}
            get muted() {{ return this._muted; }}
            set muted(v) {{ this._muted = !!v; __cegla.mediaVolume(this._key, this._volume, this._muted); }}
            get paused() {{ return !JSON.parse(__cegla.mediaState(this._key)).playing; }}
            get currentTime() {{ return JSON.parse(__cegla.mediaState(this._key)).currentTime || 0; }}
            set currentTime(_v) {{}}
            canPlayType(t) {{ return /audio\/(mpeg|mp3|wav|ogg|flac|aac)/i.test(String(t)) ? "probably" : "maybe"; }}
            play() {{
                if (this.src) __cegla.mediaPlay(this._key, this.src, this._muted ? 0 : this._volume, !!this.loop);
                return Promise.resolve();
            }}
            pause() {{ __cegla.mediaPause(this._key); }}
            load() {{}}
            cloneNode() {{ return new Audio(this.src); }}
            addEventListener(t, fn) {{ if (!this._listeners.has(t)) this._listeners.set(t, []); this._listeners.get(t).push(fn); }}
            removeEventListener(t, fn) {{ const a = this._listeners.get(t); if (a) this._listeners.set(t, a.filter(f => f !== fn)); }}
        }};
        globalThis.Node = class {{}};
        globalThis.Element = class extends globalThis.Node {{}};
        globalThis.HTMLElement = class extends globalThis.Element {{}};
        globalThis.HTMLElement.prototype[Symbol.toStringTag] = "HTMLElement";
        globalThis.HTMLMediaElement = class extends globalThis.HTMLElement {{}};
        globalThis.HTMLAudioElement = class extends globalThis.HTMLMediaElement {{}};
        globalThis.AudioContext = class {{
            constructor() {{ this.currentTime = 0; this.destination = {{}}; this.state = "running"; }}
            createGain() {{ return {{ gain: {{ value: 1, setValueAtTime: () => {{}} }}, connect: () => {{}} }}; }}
            createOscillator() {{ return {{ frequency: {{ value: 440, setValueAtTime: () => {{}} }}, type: "sine", connect: () => {{}}, start: () => {{}}, stop: () => {{}} }}; }}
            createBufferSource() {{ return {{ buffer: null, connect: () => {{}}, start: () => {{}}, stop: () => {{}} }}; }}
            decodeAudioData(_buf, ok) {{ const b = {{ duration: 0.1 }}; if (typeof ok === "function") ok(b); return Promise.resolve(b); }}
            resume() {{ return Promise.resolve(); }}
            close() {{ return Promise.resolve(); }}
        }};
        globalThis.webkitAudioContext = globalThis.AudioContext;
        globalThis.HTMLVideoElement = class extends globalThis.HTMLMediaElement {{}};
        globalThis.HTMLCanvasElement = class extends globalThis.HTMLElement {{}};
        globalThis.CustomEvent = class extends globalThis.Event {{ constructor(type, opts = {{}}) {{ super(type, opts); this.detail = opts.detail ?? null; }} }};
        globalThis.MutationObserver = class {{ observe() {{}} disconnect() {{}} takeRecords() {{ return []; }} }};
        globalThis.ResizeObserver = class {{ observe() {{}} unobserve() {{}} disconnect() {{}} }};
        globalThis.IntersectionObserver = class {{ observe() {{}} unobserve() {{}} disconnect() {{}} }};
        globalThis.PerformanceObserver = class {{ static supportedEntryTypes = []; observe() {{}} disconnect() {{}} takeRecords() {{ return []; }} }};
        globalThis.AbortSignal = class {{
            constructor() {{ this.aborted = false; this.reason = undefined; this._l = []; }}
            addEventListener(_t, fn) {{ if (typeof fn === "function") this._l.push(fn); }}
            removeEventListener() {{}}
            static abort(r) {{ const s = new AbortSignal(); s.aborted = true; s.reason = r; return s; }}
        }};
        globalThis.AbortController = class {{
            constructor() {{ this.signal = new AbortSignal(); }}
            abort(r) {{ this.signal.aborted = true; this.signal.reason = r; for (const fn of this.signal._l) try {{ fn(new Event("abort")); }} catch (_) {{}} }}
        }};
        globalThis.queueMicrotask = (fn) => Promise.resolve().then(fn);
        globalThis.requestIdleCallback = (fn) => setTimeout(() => fn({{ didTimeout: false, timeRemaining: () => 50 }}), 16);
        globalThis.cancelIdleCallback = (id) => clearTimeout(id);
        globalThis.structuredClone = (v) => {{ try {{ return JSON.parse(JSON.stringify(v)); }} catch (_) {{ return v; }} }};
        globalThis.crypto = {{
            randomUUID: () => "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, c => {{ const r = Math.random() * 16 | 0; return (c === "x" ? r : (r & 3 | 8)).toString(16); }}),
            getRandomValues: (arr) => {{ for (let i = 0; i < arr.length; i++) arr[i] = Math.floor(Math.random() * 256); return arr; }},
            subtle: {{ digest: () => Promise.resolve(new ArrayBuffer(32)) }}
        }};
        globalThis.CSS = {{
            supports: () => true,
            escape: (s) => String(s).replace(/([^\w-])/g, "\\$1")
        }};
        if (globalThis.navigator && !globalThis.navigator.sendBeacon) {{
            globalThis.navigator.sendBeacon = () => true;
        }}
        const __ceReg = new Map();
        const __ceWhen = new Map();
        globalThis.customElements = {{
            define: (name, ctor) => {{
                const k = String(name).toLowerCase();
                __ceReg.set(k, ctor);
                const w = __ceWhen.get(k);
                if (w) {{ w.resolve(ctor); __ceWhen.delete(k); }}
            }},
            get: (name) => __ceReg.get(String(name).toLowerCase()),
            whenDefined: (name) => {{
                const k = String(name).toLowerCase();
                if (__ceReg.has(k)) return Promise.resolve(__ceReg.get(k));
                if (!__ceWhen.has(k)) {{
                    let resolve;
                    const promise = new Promise(r => {{ resolve = r; }});
                    __ceWhen.set(k, {{ promise, resolve }});
                }}
                return __ceWhen.get(k).promise;
            }},
            upgrade: () => {{}}
        }};
        globalThis.matchMedia = (q) => ({{ matches: String(q).includes("dark"), media: q, addListener: () => {{}}, removeListener: () => {{}}, addEventListener: () => {{}}, removeEventListener: () => {{}} }});
        globalThis.getComputedStyle = () => new Proxy({{}}, {{ get: () => "" }});
        globalThis.fetch = (url, opts = {{}}) => {{
            const method = (opts && opts.method) ? String(opts.method).toUpperCase() : "GET";
            const body = (opts && opts.body) ? String(opts.body) : "";
            const res = JSON.parse(__cegla.fetchSync(String(url), method, body));
            return Promise.resolve({{
                ok: res.ok,
                status: res.status,
                text: () => Promise.resolve(res.text),
                json: () => Promise.resolve(JSON.parse(res.text || "{{}}")),
            }});
        }};
        globalThis.WebSocket = class {{
            static CONNECTING = 0; static OPEN = 1; static CLOSING = 2; static CLOSED = 3;
            constructor(url) {{ this.url = String(url); this.readyState = 3; }}
            send() {{}} close() {{}} addEventListener() {{}} removeEventListener() {{}}
        }};
        globalThis.CanvasRenderingContext2D = class {{}};
        globalThis.WebGLRenderingContext = class {{}};
        globalThis.FormData = class {{
            constructor() {{ this._pairs = []; }}
            append(k, v) {{ this._pairs.push([String(k), String(v)]); }}
            toString() {{ return this._pairs.map(([k, v]) => encodeURIComponent(k) + "=" + encodeURIComponent(v)).join("&"); }}
        }};
        globalThis.Headers = class {{
            constructor(init = {{}}) {{ this._m = new Map(Object.entries(init || {{}})); }}
            get(k) {{ return this._m.get(String(k)) ?? null; }}
            set(k, v) {{ this._m.set(String(k), String(v)); }}
        }};
        globalThis.DOMParser = class {{
            parseFromString(str, _type) {{
                const root = document.createElement("div");
                root.innerHTML = String(str || "");
                return root;
            }}
        }};
        globalThis.XMLHttpRequest = class {{
            constructor() {{
                this.readyState = 0; this.status = 0; this.responseText = ""; this.response = "";
                this.onreadystatechange = null; this.onload = null; this.onerror = null;
                this._method = "GET"; this._url = "";
            }}
            open(method, url) {{ this._method = String(method).toUpperCase(); this._url = String(url); this.readyState = 1; }}
            setRequestHeader() {{}}
            send(body = "") {{
                const b = (body instanceof FormData) ? body.toString() : String(body || "");
                const res = JSON.parse(__cegla.fetchSync(this._url, this._method, b));
                this.readyState = 4;
                this.status = res.status;
                this.responseText = res.text;
                this.response = res.text;
                if (typeof this.onreadystatechange === "function") this.onreadystatechange();
                if (typeof this.onload === "function") this.onload();
            }}
        }};

        const __elCache = new Map();
        globalThis.__ceglaInvokeHandler = (nid, type, code) => {{
            const el = __wrapEl(nid);
            if (!el) return true;
            const ev = new Event(type, {{ bubbles: true, cancelable: true }});
            ev.target = el;
            ev.currentTarget = el;
            const prevEv = globalThis.event;
            globalThis.event = ev;
            try {{
                const fn = new Function("event", String(code));
                const res = fn.call(el, ev);
                if (res === false || ev.defaultPrevented) return false;
            }} catch (e) {{
                console.error(e);
            }} finally {{
                globalThis.event = prevEv;
            }}
            return true;
        }};
        globalThis.__ceglaDispatchEvent = (nid, type, cx = 0, cy = 0) => {{
            const target = __wrapEl(nid);
            if (!target) return true;
            const ev = new Event(type, {{ bubbles: true, cancelable: true }});
            ev.target = target;
            ev.clientX = cx; ev.clientY = cy;
            ev.pageX = cx; ev.pageY = cy;
            ev.screenX = cx; ev.screenY = cy;
            ev.button = 0; ev.buttons = (type === "mouseup") ? 0 : 1;
            const prevEv = globalThis.event;
            globalThis.event = ev;
            try {{
                let cur = target;
                while (cur && !ev.cancelBubble) {{
                    ev.currentTarget = cur;
                    cur.dispatchEvent(ev);
                    const pid = __cegla.getParentId(cur.__id);
                    cur = pid > 0 ? __wrapEl(pid) : null;
                }}
                if (!ev.cancelBubble) {{
                    ev.currentTarget = document;
                    for (const fn of (__docListeners.get(type) || [])) {{
                        try {{ fn(ev); }} catch (e) {{ console.error(e); }}
                    }}
                    ev.currentTarget = window;
                    for (const fn of (__winListeners.get(type) || [])) {{
                        try {{ fn(ev); }} catch (e) {{ console.error(e); }}
                    }}
                }}
            }} finally {{
                globalThis.event = prevEv;
            }}
            return !ev.defaultPrevented;
        }};
        function __wrapEl(nid) {{
            if (nid < 0) return null;
            if (__elCache.has(nid)) return __elCache.get(nid);
            const listeners = new Map();
            const el = {{
                __id: nid,
                nodeType: 1,
                get tagName() {{ return __cegla.getTagName(nid); }},
                get nodeName() {{ return __cegla.getTagName(nid); }},
                get ownerDocument() {{ return globalThis.document; }},
                get contentWindow() {{ return globalThis; }},
                get contentDocument() {{ return globalThis.document; }},
                get content() {{ return el; }},
                getElementById: (id) => el.querySelector("#" + String(id)) || __wrapEl(__cegla.getById(String(id))),
                get children() {{ return __cegla.getChildren(nid).map(id => __wrapEl(id)); }},
                get childNodes() {{ return el.children; }},
                get firstElementChild() {{ const c = el.children; return c.length ? c[0] : null; }},
                get lastElementChild() {{ const c = el.children; return c.length ? c[c.length - 1] : null; }},
                get nextElementSibling() {{ const p = el.parentElement; if (!p) return null; const c = p.children; const i = c.findIndex(x => x.__id === nid); return i >= 0 && i + 1 < c.length ? c[i + 1] : null; }},
                get previousElementSibling() {{ const p = el.parentElement; if (!p) return null; const c = p.children; const i = c.findIndex(x => x.__id === nid); return i > 0 ? c[i - 1] : null; }},
                contains: (other) => {{
                    if (!other || other.__id == null) return false;
                    let c = other.__id;
                    while (c > 0) {{
                        if (c === nid) return true;
                        c = __cegla.getParentId(c);
                    }}
                    return false;
                }},
                get id() {{ return __cegla.getAttr(nid, "id") || ""; }},
                set id(v) {{ __cegla.setAttr(nid, "id", String(v)); }},
                get className() {{ return __cegla.getAttr(nid, "class") || ""; }},
                set className(v) {{ __cegla.setAttr(nid, "class", String(v)); }},
                get parentNode() {{ const p = __cegla.getParentId(nid); return p >= 0 ? __wrapEl(p) : null; }},
                get parentElement() {{ const p = __cegla.getParentId(nid); return p > 0 ? __wrapEl(p) : null; }},
                getAttribute: (k) => __cegla.getAttr(nid, String(k)),
                setAttribute: (k, v) => __cegla.setAttr(nid, String(k), String(v)),
                removeAttribute: (k) => __cegla.removeAttr(nid, String(k)),
                hasAttribute: (k) => __cegla.getAttr(nid, String(k)) !== null,
                toggleAttribute: (k, force) => {{
                    const has = __cegla.getAttr(nid, String(k)) !== null;
                    const next = force === undefined ? !has : !!force;
                    if (next) __cegla.setAttr(nid, String(k), ""); else __cegla.removeAttr(nid, String(k));
                    return next;
                }},
                get attributes() {{ return __cegla.getAttrs(nid); }},
                get isConnected() {{ return nid > 0; }},
                getRootNode: () => globalThis.document,
                attachShadow: () => el,
                get shadowRoot() {{ return el; }},
                appendChild: (c) => {{ if (c && c.__id >= 0) __cegla.appendChild(nid, c.__id); return c; }},
                removeChild: (c) => {{ if (c && c.__id >= 0) __cegla.removeNode(c.__id); return c; }},
                replaceChild: (n, o) => {{ if (o && o.__id >= 0) __cegla.removeNode(o.__id); if (n && n.__id >= 0) __cegla.appendChild(nid, n.__id); return o; }},
                append: (...nodes) => {{ for (const n of nodes) if (n && n.__id >= 0) __cegla.appendChild(nid, n.__id); }},
                prepend: (...nodes) => {{ for (const n of nodes) if (n && n.__id >= 0) __cegla.appendChild(nid, n.__id); }},
                replaceChildren: (...nodes) => {{ __cegla.setHtml(nid, ""); for (const n of nodes) if (n && n.__id >= 0) __cegla.appendChild(nid, n.__id); }},
                before: () => {{}},
                after: () => {{}},
                replaceWith: () => {{}},
                remove: () => __cegla.removeNode(nid),
                insertBefore: (c) => {{ if (c && c.__id >= 0) __cegla.appendChild(nid, c.__id); return c; }},
                cloneNode: () => __wrapEl(nid),
                scrollIntoView: () => {{}},
                reset: () => {{}},
                submit: () => {{}},
                querySelectorAll: (sel) => __cegla.queryAll(String(sel)).map(id => __wrapEl(id)).filter(c => c && c.__id !== nid && el.contains(c)),
                querySelector: (sel) => el.querySelectorAll(sel)[0] || null,
                getElementsByTagName: (tag) => el.querySelectorAll(String(tag) || "*"),
                getElementsByClassName: (cls) => el.querySelectorAll("." + String(cls).trim().split(/\s+/).filter(Boolean).join(".")),
                complete: true,
                naturalWidth: 100,
                naturalHeight: 100,
                dataset: new Proxy({{}}, {{
                    get: (_, prop) => {{ const k = "data-" + String(prop).replace(/[A-Z]/g, m => "-" + m.toLowerCase()); return __cegla.getAttr(nid, k) ?? undefined; }},
                    set: (_, prop, val) => {{ const k = "data-" + String(prop).replace(/[A-Z]/g, m => "-" + m.toLowerCase()); __cegla.setAttr(nid, k, String(val)); return true; }}
                }}),
                matches: (sel) => __cegla.queryAll(String(sel)).includes(nid),
                closest: (sel) => {{
                    const set = new Set(__cegla.queryAll(String(sel)));
                    let c = nid;
                    while (c > 0) {{
                        if (set.has(c)) return __wrapEl(c);
                        c = __cegla.getParentId(c);
                    }}
                    return null;
                }},
                getBoundingClientRect: () => {{
                    const r = __cegla.getRect(nid);
                    return {{ top: r[1], left: r[0], right: r[0] + r[2], bottom: r[1] + r[3], width: r[2], height: r[3], x: r[0], y: r[1] }};
                }},
                get offsetLeft() {{ return __cegla.getRect(nid)[0]; }},
                get offsetTop() {{ return __cegla.getRect(nid)[1]; }},
                get offsetWidth() {{ return __cegla.getRect(nid)[2]; }},
                get offsetHeight() {{ return __cegla.getRect(nid)[3]; }},
                get clientWidth() {{ return __cegla.getRect(nid)[2]; }},
                get clientHeight() {{ return __cegla.getRect(nid)[3]; }},
                focus: () => {{}}, blur: () => {{}}, click: () => {{ __ceglaDispatchEvent(nid, "click"); }},
                _vol: 1.0,
                _muted: false,
                get volume() {{ return el._vol; }},
                set volume(v) {{ el._vol = Math.max(0, Math.min(1, Number(v) || 0)); __cegla.mediaVolume("dom_" + nid, el._vol, el._muted); }},
                get muted() {{ return el._muted; }},
                set muted(v) {{ el._muted = !!v; __cegla.mediaVolume("dom_" + nid, el._vol, el._muted); }},
                get loop() {{ return __cegla.getAttr(nid, "loop") !== null; }},
                set loop(v) {{ if (v) __cegla.setAttr(nid, "loop", ""); else __cegla.removeAttr(nid, "loop"); }},
                get paused() {{ return !JSON.parse(__cegla.mediaState("dom_" + nid)).playing; }},
                get currentTime() {{ return JSON.parse(__cegla.mediaState("dom_" + nid)).currentTime || 0; }},
                set currentTime(_v) {{}},
                readyState: 4,
                canPlayType: (t) => /(audio|video)\//i.test(String(t)) ? "maybe" : "",
                play: () => {{
                    let src = __cegla.getAttr(nid, "src") || "";
                    if (!src) {{
                        const s = el.querySelector("source");
                        if (s) src = s.getAttribute("src") || "";
                    }}
                    if (src) __cegla.mediaPlay("dom_" + nid, src, el._muted ? 0 : el._vol, el.loop);
                    return Promise.resolve();
                }},
                pause: () => {{ __cegla.mediaPause("dom_" + nid); }},
                load: () => {{}},
                get src() {{ return __cegla.getAttr(nid, "src") || ""; }},
                set src(v) {{ __cegla.setAttr(nid, "src", String(v)); }},
                get href() {{ return __cegla.getAttr(nid, "href") || ""; }},
                set href(v) {{ __cegla.setAttr(nid, "href", String(v)); }},
                get rel() {{ return __cegla.getAttr(nid, "rel") || ""; }},
                set rel(v) {{ __cegla.setAttr(nid, "rel", String(v)); }},
                get type() {{ return __cegla.getAttr(nid, "type") || ""; }},
                set type(v) {{ __cegla.setAttr(nid, "type", String(v)); }},
                get width() {{ return Number(__cegla.getAttr(nid, "width") || 300); }},
                set width(v) {{ __cegla.setAttr(nid, "width", String(v)); if (el.tagName === "CANVAS") __cegla.canvasReset(nid, el.width, el.height); }},
                get height() {{ return Number(__cegla.getAttr(nid, "height") || 150); }},
                set height(v) {{ __cegla.setAttr(nid, "height", String(v)); if (el.tagName === "CANVAS") __cegla.canvasReset(nid, el.width, el.height); }},
                getContext: (kind) => {{
                    const k = String(kind).toLowerCase();
                    if (k === "2d") {{
                        let pathCmds = [];
                        let tx = 0, ty = 0, sx = 1, sy = 1;
                        const stack = [];
                        const ctx2d = {{
                            fillStyle: "#000000", strokeStyle: "#000000", lineWidth: 1, font: "16px sans-serif",
                            fillRect: (x, y, w, h) => __cegla.canvasRect(nid, el.width, el.height, "fill", (+x * sx) + tx, (+y * sy) + ty, +w * sx, +h * sy, String(ctx2d.fillStyle), +ctx2d.lineWidth),
                            strokeRect: (x, y, w, h) => __cegla.canvasRect(nid, el.width, el.height, "stroke", (+x * sx) + tx, (+y * sy) + ty, +w * sx, +h * sy, String(ctx2d.strokeStyle), +ctx2d.lineWidth),
                            clearRect: (x, y, w, h) => __cegla.canvasRect(nid, el.width, el.height, "clear", (+x * sx) + tx, (+y * sy) + ty, +w * sx, +h * sy, "", 1),
                            beginPath: () => {{ pathCmds = []; }},
                            closePath: () => {{ pathCmds.push(["Z"]); }},
                            moveTo: (x, y) => {{ pathCmds.push(["M", (+x * sx) + tx, (+y * sy) + ty]); }},
                            lineTo: (x, y) => {{ pathCmds.push(["L", (+x * sx) + tx, (+y * sy) + ty]); }},
                            rect: (x, y, w, h) => {{ pathCmds.push(["R", (+x * sx) + tx, (+y * sy) + ty, +w * sx, +h * sy]); }},
                            arc: (x, y, r) => {{ pathCmds.push(["A", (+x * sx) + tx, (+y * sy) + ty, +r * sx]); }},
                            fill: () => __cegla.canvasPath(nid, el.width, el.height, "fill", JSON.stringify(pathCmds), String(ctx2d.fillStyle), +ctx2d.lineWidth),
                            stroke: () => __cegla.canvasPath(nid, el.width, el.height, "stroke", JSON.stringify(pathCmds), String(ctx2d.strokeStyle), +ctx2d.lineWidth),
                            fillText: () => {{}}, strokeText: () => {{}},
                            drawImage: (img, a, b, c, d, e, f, g, h) => {{
                                const src = img && img.src ? String(img.src) : "";
                                if (!src) return;
                                if (g !== undefined && h !== undefined) __cegla.canvasDrawImage(nid, el.width, el.height, src, +a, +b, +c, +d, (+e * sx) + tx, (+f * sy) + ty, +g * sx, +h * sy);
                                else if (c !== undefined && d !== undefined) __cegla.canvasDrawImage(nid, el.width, el.height, src, 0, 0, 0, 0, (+a * sx) + tx, (+b * sy) + ty, +c * sx, +d * sy);
                                else __cegla.canvasDrawImage(nid, el.width, el.height, src, 0, 0, 0, 0, ((+a || 0) * sx) + tx, ((+b || 0) * sy) + ty, 0, 0);
                            }},
                            measureText: (t) => ({{ width: String(t).length * 8 }}),
                            save: () => {{ stack.push([tx, ty, sx, sy]); }},
                            restore: () => {{ const s = stack.pop(); if (s) {{ [tx, ty, sx, sy] = s; }} }},
                            translate: (x, y) => {{ tx += (+x || 0) * sx; ty += (+y || 0) * sy; }},
                            rotate: () => {{}},
                            scale: (x, y) => {{ sx *= (+x || 1); sy *= (+y || 1); }},
                            getImageData: (_x, _y, w, h) => ({{ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }}),
                            putImageData: () => {{}},
                            createLinearGradient: () => ({{ addColorStop: () => {{}} }}),
                        }};
                        Object.setPrototypeOf(ctx2d, globalThis.CanvasRenderingContext2D.prototype);
                        return ctx2d;
                    }}
                    if (k === "webgl" || k === "experimental-webgl" || k === "webgl2") {{
                        return {{
                            getParameter: () => "Velocity WebGL",
                            getExtension: () => null,
                            createShader: () => ({{}}), createProgram: () => ({{}}),
                            clearColor: () => {{}}, clear: () => {{}}, viewport: () => {{}}
                        }};
                    }}
                    return null;
                }},
                toDataURL: () => "data:image/png;base64,",
                addEventListener: (t, fn) => {{ if (typeof fn !== "function" && !(fn && typeof fn.handleEvent === "function")) return; if (!listeners.has(t)) listeners.set(t, []); listeners.get(t).push(fn); }},
                removeEventListener: (t, fn) => {{
                    const a = listeners.get(t);
                    if (a) listeners.set(t, a.filter(f => f !== fn));
                }},
                dispatchEvent: (ev) => {{ for (const fn of (listeners.get(ev.type) || [])) {{ try {{ if (typeof fn === "function") fn(ev); else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(ev); }} catch (e) {{ console.error(e); }} }} return true; }},
                classList: {{
                    _list() {{ return (__cegla.getAttr(nid, "class") || "").split(/\s+/).filter(Boolean); }},
                    add(...cls) {{ const s = new Set(this._list()); cls.forEach(c => s.add(c)); __cegla.setAttr(nid, "class", Array.from(s).join(" ")); }},
                    remove(...cls) {{ const s = new Set(this._list()); cls.forEach(c => s.delete(c)); __cegla.setAttr(nid, "class", Array.from(s).join(" ")); }},
                    toggle(c) {{ const s = new Set(this._list()); if (s.has(c)) s.delete(c); else s.add(c); __cegla.setAttr(nid, "class", Array.from(s).join(" ")); }},
                    contains(c) {{ return this._list().includes(c); }},
                }},
                style: (() => {{
                    const styleVals = new Map();
                    const setP = (prop, val) => {{
                        const kebab = String(prop).replace(/[A-Z]/g, m => "-" + m.toLowerCase());
                        styleVals.set(kebab, String(val));
                        __cegla.setStyle(nid, kebab, String(val));
                    }};
                    return new Proxy({{}}, {{
                        set: (_, prop, val) => {{ setP(prop, val); return true; }},
                        get: (_, prop) => {{
                            if (prop === "setProperty") return (k, v) => setP(k, v);
                            if (prop === "getPropertyValue") return (k) => styleVals.get(String(k).toLowerCase()) || "";
                            if (prop === "removeProperty") return (k) => {{ const kk = String(k).toLowerCase(); const old = styleVals.get(kk) || ""; styleVals.delete(kk); __cegla.setStyle(nid, kk, ""); return old; }};
                            const kebab = String(prop).replace(/[A-Z]/g, m => "-" + m.toLowerCase());
                            return styleVals.get(kebab) || "";
                        }},
                        has: () => true
                    }});
                }})()
            }};
            Object.defineProperty(el, "textContent", {{
                get: () => __cegla.getText(nid),
                set: (v) => __cegla.setText(nid, String(v))
            }});
            Object.defineProperty(el, "innerText", {{
                get: () => __cegla.getText(nid),
                set: (v) => __cegla.setText(nid, String(v))
            }});
            Object.defineProperty(el, "innerHTML", {{
                get: () => __cegla.getHtml(nid),
                set: (v) => {{ __cegla.setHtml(nid, String(v)); __ceglaBindIds(); }}
            }});
            Object.defineProperty(el, "outerHTML", {{
                get: () => __cegla.getOuterHtml(nid)
            }});
            Object.defineProperty(el, "checked", {{
                get: () => __cegla.getChecked(nid),
                set: (v) => __cegla.setChecked(nid, !!v)
            }});
            Object.defineProperty(el, "value", {{
                get: () => __cegla.getValue(nid),
                set: (v) => __cegla.setValue(nid, String(v))
            }});
            Object.defineProperty(el, "disabled", {{
                get: () => __cegla.getAttr(nid, "disabled") !== null,
                set: (v) => {{ if (v) __cegla.setAttr(nid, "disabled", "true"); else __cegla.removeAttr(nid, "disabled"); }}
            }});
            const tag = __cegla.getTagName(nid);
            if (tag === "CANVAS") Object.setPrototypeOf(el, globalThis.HTMLCanvasElement.prototype);
            else if (tag === "AUDIO") Object.setPrototypeOf(el, globalThis.HTMLAudioElement.prototype);
            else if (tag === "VIDEO") Object.setPrototypeOf(el, globalThis.HTMLVideoElement.prototype);
            else Object.setPrototypeOf(el, globalThis.HTMLElement.prototype);
            __elCache.set(nid, el);
            return el;
        }}

        let __docListeners = new Map();
        let __winListeners = new Map();
        globalThis.__ceglaBindIds = () => {{
            for (const [id] of __cegla.getAllIds()) {{
                if (id && !(id in globalThis)) {{
                    Object.defineProperty(globalThis, id, {{
                        configurable: true,
                        enumerable: false,
                        get: () => __wrapEl(__cegla.getById(id))
                    }});
                }}
            }}
        }};
        globalThis.__ceglaDispatchLoad = () => {{
            __ceglaBindIds();
            const ev1 = new Event("DOMContentLoaded");
            for (const fn of (__docListeners.get("DOMContentLoaded") || [])) {{
                try {{ fn(ev1); }} catch (e) {{ console.error(e); }}
            }}
            for (const fn of (__winListeners.get("DOMContentLoaded") || [])) {{
                try {{ fn(ev1); }} catch (e) {{ console.error(e); }}
            }}
            const ev2 = new Event("load");
            for (const fn of (__winListeners.get("load") || [])) {{
                try {{ fn(ev2); }} catch (e) {{ console.error(e); }}
            }}
            if (typeof globalThis.onload === "function") {{
                try {{ globalThis.onload(ev2); }} catch (e) {{ console.error(e); }}
            }}
        }};

        let __cookies = "";
        globalThis.document = {{
            nodeType: 9,
            nodeName: "#document",
            readyState: "complete",
            compatMode: "CSS1Compat",
            characterSet: "UTF-8",
            location: globalThis.location,
            defaultView: globalThis,
            implementation: {{ createHTMLDocument: () => globalThis.document }},
            fonts: {{ ready: Promise.resolve(), add: () => {{}}, check: () => true }},
            styleSheets: [],
            get scripts() {{ return __cegla.queryAll("script").map(id => __wrapEl(id)); }},
            createRange: () => ({{ selectNode: () => {{}}, createContextualFragment: () => __wrapEl(0) }}),
            get documentElement() {{ return __wrapEl(__cegla.getTagId("html")); }},
            get head() {{ return __wrapEl(__cegla.getTagId("head")); }},
            get body() {{ return __wrapEl(__cegla.getTagId("body")); }},
            get activeElement() {{ return globalThis.document.body || globalThis.document.documentElement; }},
            currentScript: null,
            getElementById: (id) => __wrapEl(__cegla.getById(String(id))),
            querySelector: (sel) => {{
                const arr = __cegla.queryAll(String(sel));
                return arr.length > 0 ? __wrapEl(arr[0]) : null;
            }},
            querySelectorAll: (sel) => __cegla.queryAll(String(sel)).map(id => __wrapEl(id)),
            getElementsByTagName: (tag) => __cegla.queryAll(String(tag)).map(id => __wrapEl(id)),
            getElementsByClassName: (cls) => __cegla.queryAll("." + String(cls)).map(id => __wrapEl(id)),
            createElement: (tag) => __wrapEl(__cegla.createElement(String(tag))),
            createElementNS: (_ns, tag) => __wrapEl(__cegla.createElement(String(tag))),
            createTextNode: (t) => ({{ nodeType: 3, nodeName: "#text", nodeValue: String(t || ""), data: String(t || ""), textContent: String(t || "") }}),
            createComment: (t) => ({{ nodeType: 8, nodeName: "#comment", nodeValue: String(t || ""), data: String(t || "") }}),
            createDocumentFragment: () => __wrapEl(0),
            importNode: (n) => n,
            adoptNode: (n) => n,
            createTreeWalker: () => ({{ nextNode: () => null, currentNode: null }}),
            createEvent: (t) => new Event(String(t || "Event")),
            queryCommandSupported: () => false,
            hasFocus: () => true,
            hidden: false,
            visibilityState: "visible",
            contains: (other) => !!(other && other.__id > 0),
            addEventListener: (t, fn) => {{
                if (typeof fn !== "function" && !(fn && typeof fn.handleEvent === "function")) return;
                if (!__docListeners.has(t)) __docListeners.set(t, []);
                __docListeners.get(t).push(fn);
            }},
            removeEventListener: (t, fn) => {{
                const a = __docListeners.get(t);
                if (a) __docListeners.set(t, a.filter(f => f !== fn));
            }},
            dispatchEvent: (ev) => {{
                ev.currentTarget = document;
                for (const fn of (__docListeners.get(ev.type) || [])) {{
                    try {{ if (typeof fn === "function") fn(ev); else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(ev); }} catch (e) {{ console.error(e); }}
                }}
                return !ev.defaultPrevented;
            }},
            set title(v) {{ __cegla.setTitle(String(v)); }},
            get cookie() {{ return __cookies; }},
            set cookie(v) {{
                const s = String(v);
                const kv = s.split(";")[0];
                __cookies = __cookies ? (__cookies + "; " + kv) : kv;
                __cegla.setCookie(s);
            }}
        }};
        globalThis.addEventListener = (t, fn) => {{
            if (typeof fn !== "function" && !(fn && typeof fn.handleEvent === "function")) return;
            if (!__winListeners.has(t)) __winListeners.set(t, []);
            __winListeners.get(t).push(fn);
        }};
        globalThis.removeEventListener = (t, fn) => {{
            const a = __winListeners.get(t);
            if (a) __winListeners.set(t, a.filter(f => f !== fn));
        }};
        globalThis.dispatchEvent = (ev) => {{
            ev.currentTarget = window;
            const onProp = "on" + ev.type;
            if (typeof globalThis[onProp] === "function") {{
                try {{ globalThis[onProp](ev); }} catch (e) {{ console.error(e); }}
            }}
            for (const fn of (__winListeners.get(ev.type) || [])) {{
                try {{ if (typeof fn === "function") fn(ev); else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(ev); }} catch (e) {{ console.error(e); }}
            }}
            return !ev.defaultPrevented;
        }};
        globalThis.postMessage = () => {{}};
        __ceglaBindIds();
        "###,
        url = current_url
    )
}
