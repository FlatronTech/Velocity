use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cosmic_text::{FontSystem, SwashCache};
use tiny_skia::{Color, Pixmap};

use crate::css::{compute_styles, ComputedStyle, CursorType, Stylesheet};
use crate::dom::{DomTree, NodeData, NodeId};
use crate::js::{ConsoleEntry, JsRuntime};
use crate::layout::{compute_layout, LayoutResult};
use crate::net::{resolve_url, NetClient, NetworkLogEntry};
use crate::paint::{decode_image_or_svg, paint_viewport};
use crate::storage::BrowserData;

const TILE_H: u32 = 1024;

#[derive(Debug, Clone, Default)]
pub struct EngineMetrics {
    pub parse_ms: f32,
    pub style_ms: f32,
    pub layout_ms: f32,
    pub paint_ms: f32,
    pub dom_nodes: usize,
    pub layout_boxes: usize,
}

pub struct LoadedPageData {
    pub final_url: String,
    pub title: String,
    pub dom: DomTree,
    pub parse_ms: f32,
    pub stylesheets: Vec<Stylesheet>,
    pub loaded_fonts: Vec<Vec<u8>>,
    pub images: HashMap<String, Pixmap>,
    pub image_sizes: HashMap<String, (u32, u32)>,
    pub iframe_media: HashMap<String, String>,
    pub scripts: Vec<(Option<String>, Option<String>)>,
    pub fetched_scripts: HashMap<String, String>,
    pub favicon: Option<Pixmap>,
    pub network_logs: Vec<NetworkLogEntry>,
    pub error_message: Option<String>,
    pub blocked_delta: usize,
}

pub struct BrowserTab {
    pub id: usize,
    pub url: String,
    pub title: String,
    pub favicon: Option<Pixmap>,
    pub favicon_url: Option<String>,
    pub favicon_dirty: bool,
    pub is_loading: bool,
    pub history: Vec<String>,
    pub history_idx: usize,
    pub scroll_y: f32,
    pub zoom: f32,

    pub dom: Arc<Mutex<DomTree>>,
    pub stylesheets: Vec<Stylesheet>,
    pub styles: Vec<ComputedStyle>,
    pub layout: LayoutResult,

    pub images: HashMap<String, Pixmap>,
    pub image_sizes: HashMap<String, (u32, u32)>,
    pub iframe_media: HashMap<String, String>,
    pub attempted_urls: std::collections::HashSet<String>,
    pub canvases: Arc<Mutex<HashMap<NodeId, Pixmap>>>,
    pub layout_rects: Arc<Mutex<HashMap<NodeId, [f32; 4]>>>,
    pub form_values: Arc<Mutex<HashMap<NodeId, String>>>,
    pub checkbox_states: Arc<Mutex<HashMap<NodeId, bool>>>,
    pub media: crate::media::MediaManager,

    pub hover_node: Option<NodeId>,
    pub last_hover_pos: (f32, f32),
    pub focus_node: Option<NodeId>,
    pub hover_link: Option<String>,
    pub hover_cursor: CursorType,
    pub active_select: Option<(NodeId, Vec<(String, String)>)>,

    pub js: Option<JsRuntime>,
    pub console_logs: Vec<ConsoleEntry>,
    pub network_logs: Vec<NetworkLogEntry>,
    pub metrics: EngineMetrics,
    pub error_message: Option<String>,

    pub dirty_style: bool,
    pub dirty_layout: bool,
    pub dirty_paint: bool,
    pub dirty_scroll: bool,
    pub last_vp_w: u32,
    pub last_vp_h: u32,
    pub cached_pixmap: Option<Pixmap>,

    pub tile_cache: HashMap<i32, Pixmap>,
    pub tile_vp_w: u32,
    pub tile_zoom: f32,

    load_rx: Option<Receiver<LoadedPageData>>,
}

impl Drop for BrowserTab {
    fn drop(&mut self) {
        self.media.stop_all();
    }
}

impl BrowserTab {
    pub fn new(id: usize, zoom: f32) -> Self {
        let dom = Arc::new(Mutex::new(DomTree::parse("")));
        Self {
            id,
            url: "velocity://newtab".to_string(),
            title: "New Tab".to_string(),
            favicon: None,
            favicon_url: None,
            favicon_dirty: false,
            is_loading: false,
            history: Vec::new(),
            history_idx: 0,
            scroll_y: 0.0,
            zoom,
            dom,
            stylesheets: Vec::new(),
            styles: Vec::new(),
            layout: LayoutResult::empty(),
            images: HashMap::new(),
            image_sizes: HashMap::new(),
            iframe_media: HashMap::new(),
            attempted_urls: std::collections::HashSet::new(),
            canvases: Arc::new(Mutex::new(HashMap::new())),
            layout_rects: Arc::new(Mutex::new(HashMap::new())),
            form_values: Arc::new(Mutex::new(HashMap::new())),
            checkbox_states: Arc::new(Mutex::new(HashMap::new())),
            media: crate::media::MediaManager::shared(),
            hover_node: None,
            last_hover_pos: (-1.0, -1.0),
            focus_node: None,
            hover_link: None,
            hover_cursor: CursorType::Default,
            active_select: None,
            js: None,
            console_logs: Vec::new(),
            network_logs: Vec::new(),
            metrics: EngineMetrics::default(),
            error_message: None,
            dirty_style: true,
            dirty_layout: true,
            dirty_paint: true,
            dirty_scroll: false,
            last_vp_w: 1024,
            last_vp_h: 720,
            cached_pixmap: None,
            tile_cache: HashMap::new(),
            tile_vp_w: 0,
            tile_zoom: 1.0,
            load_rx: None,
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn start_navigate(
        &mut self,
        target_url: &str,
        push_history: bool,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        self.start_navigate_with_post(target_url, None, push_history, net, data, font_system, repaint_cb);
    }

    pub fn start_navigate_with_post(
        &mut self,
        target_url: &str,
        post_body: Option<String>,
        push_history: bool,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        self.media.stop_all();
        self.url = target_url.to_string();
        self.scroll_y = 0.0;
        self.favicon = None;
        self.favicon_url = None;
        self.favicon_dirty = true;
        self.attempted_urls.clear();
        self.hover_node = None;
        self.focus_node = None;
        self.hover_link = None;
        self.active_select = None;
        if let Ok(mut fv) = self.form_values.lock() {
            fv.clear();
        }
        if let Ok(mut cb) = self.checkbox_states.lock() {
            cb.clear();
        }
        self.network_logs.clear();
        self.console_logs.clear();
        self.attempted_urls.clear();
        self.iframe_media.clear();
        self.error_message = None;
        self.tile_cache.clear();

        if push_history {
            if !self.history.is_empty() && self.history_idx + 1 < self.history.len() {
                self.history.truncate(self.history_idx + 1);
            }
            if self.history.last().map(|s| s.as_str()) != Some(target_url) {
                self.history.push(target_url.to_string());
                self.history_idx = self.history.len() - 1;
            }
        }

        // Fast path for local / internal pages
        if target_url.starts_with("velocity://")
            || target_url.starts_with("cegla://")
            || target_url.starts_with("data:")
            || target_url.starts_with("file://")
        {
            let loaded = fetch_and_parse_page(
                target_url.to_string(),
                net.clone(),
                data.clone(),
                self.last_vp_w as f32 / self.zoom.max(0.25),
            );
            net.blocked_count += loaded.blocked_delta;
            self.apply_loaded_page(loaded, net, data, font_system, None);
            return;
        }

        // Non-blocking background thread for HTTP/HTTPS
        self.is_loading = true;
        self.title = format!("Ładowanie: {}", target_url);
        let (tx, rx) = mpsc::channel();
        self.load_rx = Some(rx);

        let url_owned = target_url.to_string();
        let net_clone = net.clone();
        let data_clone = data.clone();
        let vp_w = self.last_vp_w as f32 / self.zoom.max(0.25);

        std::thread::spawn(move || {
            let loaded = fetch_and_parse_page_with_post(url_owned, post_body, net_clone, data_clone, vp_w);
            let _ = tx.send(loaded);
            if let Some(cb) = repaint_cb {
                cb();
            }
        });
    }

    pub fn navigate(
        &mut self,
        target_url: &str,
        push_history: bool,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
    ) {
        let loaded = fetch_and_parse_page(
            target_url.to_string(),
            net.clone(),
            data.clone(),
            self.last_vp_w as f32 / self.zoom.max(0.25),
        );
        self.url = target_url.to_string();
        self.scroll_y = 0.0;
        self.favicon = None;
        self.favicon_url = None;
        self.favicon_dirty = true;
        self.attempted_urls.clear();
        if push_history {
            if !self.history.is_empty() && self.history_idx + 1 < self.history.len() {
                self.history.truncate(self.history_idx + 1);
            }
            if self.history.last().map(|s| s.as_str()) != Some(target_url) {
                self.history.push(target_url.to_string());
                self.history_idx = self.history.len() - 1;
            }
        }
        net.blocked_count += loaded.blocked_delta;
        self.apply_loaded_page(loaded, net, data, font_system, None);
    }

    pub fn poll_loading(
        &mut self,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Option<(String, String)> {
        let rx = self.load_rx.as_ref()?;
        match rx.try_recv() {
            Ok(loaded) => {
                self.load_rx = None;
                self.is_loading = false;
                net.blocked_count += loaded.blocked_delta;
                self.apply_loaded_page(loaded, net, data, font_system, repaint_cb);
                if self.is_loading {
                    return None;
                }
                Some((self.title.clone(), self.url.clone()))
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.load_rx = None;
                self.is_loading = false;
                None
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    fn apply_loaded_page(
        &mut self,
        loaded: LoadedPageData,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        for font_bytes in loaded.loaded_fonts {
            font_system.db_mut().load_font_data(font_bytes);
        }
        self.url = loaded.final_url.clone();
        self.title = loaded.title;
        self.favicon = loaded.favicon;
        self.favicon_dirty = true;
        self.metrics.parse_ms = loaded.parse_ms;
        self.metrics.dom_nodes = loaded.dom.nodes.len();
        self.dom = Arc::new(Mutex::new(loaded.dom));
        self.stylesheets = loaded.stylesheets;
        self.images = loaded.images;
        self.image_sizes = loaded.image_sizes;
        self.iframe_media = loaded.iframe_media;
        self.canvases = Arc::new(Mutex::new(HashMap::new()));
        self.network_logs = loaded.network_logs;
        self.error_message = loaded.error_message;
        self.tile_cache.clear();

        if data.settings.js_enabled {
            let title_arc = Arc::new(Mutex::new(self.title.clone()));
            let mut js = JsRuntime::new(
                Arc::clone(&self.dom),
                Arc::clone(&self.canvases),
                Arc::clone(&self.layout_rects),
                Arc::clone(&self.checkbox_states),
                Arc::clone(&self.form_values),
                Arc::clone(&title_arc),
                Arc::clone(&net.cookie_jar),
                self.media.clone(),
                net.adblock_enabled,
                &self.url,
            );
            for (src_opt, inline_opt) in loaded.scripts {
                if let Some(src) = src_opt {
                    let full = resolve_url(&self.url, &src);
                    if let Some(code) = loaded.fetched_scripts.get(&full) {
                        let _ = js.eval(code);
                    }
                } else if let Some(code) = inline_opt {
                    let _ = js.eval(&code);
                }
            }
            js.dispatch_load_events();
            if let Ok(logs) = js.logs.lock() {
                self.console_logs = logs.clone();
            }
            if let Ok(t) = title_arc.lock() {
                if !t.is_empty() {
                    self.title = t.clone();
                }
            }
            if let Ok(cookies) = js.cookies_set.lock() {
                for c in cookies.iter() {
                    net.set_cookie(&self.url, c);
                }
            }
            let redirect_target = js
                .pending_redirect
                .lock()
                .ok()
                .and_then(|r| r.clone());
            self.js = Some(js);

            if let Some(redir) = redirect_target {
                let resolved = resolve_url(&self.url, &redir);
                if resolved != self.url {
                    net.cache.remove(&resolved);
                    self.start_navigate(&resolved, false, net, data, font_system, repaint_cb);
                    return;
                }
            }
        }

        // Start autoplay <audio> / <video> elements
        if let Ok(dom) = self.dom.lock() {
            for (nid, node) in dom.nodes.iter().enumerate() {
                if let NodeData::Element(el) = &node.data {
                    if (el.tag == "audio" || el.tag == "video") && el.attrs.contains_key("autoplay") {
                        let mut raw_src = el.attrs.get("src").cloned().unwrap_or_default();
                        if raw_src.is_empty() {
                            for &cid in &node.children {
                                if let Some(cel) = dom.element(cid) {
                                    if cel.tag == "source" {
                                        if let Some(s) = cel.attrs.get("src") {
                                            raw_src = s.clone();
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        if !raw_src.is_empty() {
                            let resolved = resolve_url(&self.url, &raw_src);
                            let vol = if el.attrs.contains_key("muted") { 0.0 } else { 1.0 };
                            let looped = el.attrs.contains_key("loop");
                            self.media.play(&format!("dom_{}", nid), &resolved, Some(Arc::clone(&net.cookie_jar)), vol, looped);
                        }
                    }
                }
            }
        } else {
            self.js = None;
        }

        self.dirty_style = true;
        self.dirty_layout = true;
        self.dirty_paint = true;
        self.cached_pixmap = None;
        self.fetch_inline_bg_images(net, data);
    }

    fn fetch_inline_bg_images(&mut self, net: &mut NetClient, data: &BrowserData) {
        let mut urls = Vec::new();
        let mut iframe_urls: Vec<(String, Option<String>, u32, u32)> = Vec::new();
        if let Ok(dom) = self.dom.lock() {
            for node in &dom.nodes {
                if let NodeData::Element(el) = &node.data {
                    let mut rest = el.inline_style.as_str();
                    while let Some(start) = rest.find("url(") {
                        let after = &rest[start + 4..];
                        if let Some(end) = after.find(')') {
                            let raw_u = after[..end].trim().trim_matches(|c| c == '"' || c == '\'');
                            let resolved = resolve_url(&self.url, raw_u);
                            if !self.images.contains_key(&resolved)
                                && !self.attempted_urls.contains(&resolved)
                                && !urls.contains(&resolved)
                            {
                                urls.push(resolved);
                            }
                            rest = &after[end + 1..];
                        } else {
                            break;
                        }
                    }
                    if el.tag == "iframe" {
                        let w = el.attrs.get("width").and_then(|s| s.trim_end_matches("px").parse::<u32>().ok()).unwrap_or(600).clamp(100, 1600);
                        let h = el.attrs.get("height").and_then(|s| s.trim_end_matches("px").parse::<u32>().ok()).unwrap_or(400).clamp(60, 1200);
                        if let Some(srcdoc) = el.attrs.get("srcdoc") {
                            let key = format!("__doc_{}", node.id);
                            let full_k = format!("__iframe_{}", key);
                            if !self.images.contains_key(&full_k) && !self.attempted_urls.contains(&full_k) {
                                iframe_urls.push((key, Some(srcdoc.clone()), w, h));
                            }
                        } else if let Some(src) = el.attrs.get("src") {
                            if !src.trim().is_empty() {
                                let resolved = resolve_url(&self.url, src);
                                let full_k = format!("__iframe_{}", resolved);
                                if !self.images.contains_key(&full_k)
                                    && !self.attempted_urls.contains(&full_k)
                                    && !iframe_urls.iter().any(|(u, _, _, _)| u == &resolved)
                                {
                                    iframe_urls.push((resolved, None, w, h));
                                }
                            }
                        }
                    }
                }
            }
        }
        for (if_u, srcdoc, iw, ih) in iframe_urls.into_iter().take(6) {
            let full_k = format!("__iframe_{}", if_u);
            self.attempted_urls.insert(full_k.clone());
            if let Some(doc_html) = srcdoc {
                let (pix, media_url) = render_iframe_document(&doc_html, &self.url, iw, ih, net, data, &mut self.network_logs);
                if let Some(mu) = media_url {
                    self.iframe_media.insert(if_u.clone(), mu);
                }
                self.images.insert(full_k, pix);
            } else {
                let (r, l) = net.fetch(&if_u, data);
                self.network_logs.push(l);
                if let Ok(resp) = r {
                    let if_html = String::from_utf8_lossy(&resp.body).to_string();
                    let (pix, media_url) = render_iframe_document(&if_html, &resp.final_url, iw, ih, net, data, &mut self.network_logs);
                    if let Some(mu) = media_url {
                        self.iframe_media.insert(if_u.clone(), mu);
                    }
                    self.images.insert(full_k, pix);
                }
            }
        }
        for bg_u in urls.into_iter().take(8) {
            self.attempted_urls.insert(bg_u.clone());
            let (r, l) = net.fetch(&bg_u, data);
            self.network_logs.push(l);
            if let Ok(resp) = r {
                if let Some(pix) = decode_image_or_svg(&resp.body, &resp.content_type, &bg_u) {
                    self.image_sizes.insert(bg_u.clone(), (pix.width(), pix.height()));
                    self.images.insert(bg_u, pix);
                }
            }
        }
    }

    pub fn recompute_if_needed(
        &mut self,
        font_system: &mut FontSystem,
        swash_cache: &mut SwashCache,
        vp_w: u32,
        vp_h: u32,
    ) -> bool {
        let vp_w = vp_w.max(100);
        let vp_h = vp_h.max(100);
        if vp_w != self.last_vp_w || vp_h != self.last_vp_h {
            self.last_vp_w = vp_w;
            self.last_vp_h = vp_h;
            self.dirty_style = true;
            self.dirty_layout = true;
            self.dirty_paint = true;
            self.cached_pixmap = None;
        }

        let logical_w = vp_w as f32 / self.zoom.max(0.25);
        let logical_h = vp_h as f32 / self.zoom.max(0.25);

        if self.dirty_style {
            let t = Instant::now();
            if let Ok(dom) = self.dom.lock() {
                self.styles = compute_styles(
                    &dom,
                    &self.stylesheets,
                    self.hover_node,
                    self.focus_node,
                    logical_w,
                    logical_h,
                );
            }
            self.metrics.style_ms = t.elapsed().as_secs_f32() * 1000.0;
            self.dirty_style = false;
            self.dirty_layout = true;
        }

        if self.dirty_layout {
            let t = Instant::now();
            if let Ok(dom) = self.dom.lock() {
                if self.styles.len() != dom.nodes.len() {
                    self.styles = compute_styles(
                        &dom,
                        &self.stylesheets,
                        self.hover_node,
                        self.focus_node,
                        logical_w,
                        logical_h,
                    );
                }
                let fv_snap = self.form_values.lock().map(|m| m.clone()).unwrap_or_default();
                let cb_snap = self.checkbox_states.lock().map(|m| m.clone()).unwrap_or_default();
                self.layout = compute_layout(
                    &dom,
                    &self.styles,
                    font_system,
                    &self.image_sizes,
                    &fv_snap,
                    &cb_snap,
                    logical_w,
                    logical_h,
                    &self.url,
                );
                self.metrics.layout_boxes = self.layout.boxes.len();
                if let Ok(mut lr) = self.layout_rects.lock() {
                    lr.clear();
                    for b in &self.layout.boxes {
                        let vy = if b.is_fixed { b.rect.y } else { b.rect.y - self.scroll_y };
                        lr.entry(b.dom_id).or_insert([b.rect.x, vy, b.rect.width, b.rect.height]);
                    }
                }
            }
            self.metrics.layout_ms = t.elapsed().as_secs_f32() * 1000.0;
            self.dirty_layout = false;
            self.dirty_paint = true;
        }

        if self.dirty_paint || self.tile_vp_w != vp_w || (self.tile_zoom - self.zoom).abs() > 0.001 {
            self.tile_cache.clear();
            self.cached_pixmap = None;
            self.tile_vp_w = vp_w;
            self.tile_zoom = self.zoom;
            self.dirty_paint = false;
            self.dirty_scroll = true;
        }

        if self.dirty_scroll || self.cached_pixmap.is_none() {
            let t = Instant::now();
            let has_fixed = self
                .styles
                .iter()
                .any(|s| s.position == crate::css::PositionMode::Fixed);
            if has_fixed {
                let canvases_snap = self.canvases.lock().map(|c| c.clone()).unwrap_or_default();
                let out = paint_viewport(
                    &self.layout,
                    &self.styles,
                    font_system,
                    swash_cache,
                    &mut self.images,
                    &canvases_snap,
                    Some(&self.media),
                    &self.url,
                    self.focus_node,
                    vp_w,
                    vp_h,
                    self.scroll_y,
                    self.zoom,
                );
                self.metrics.paint_ms = t.elapsed().as_secs_f32() * 1000.0;
                self.cached_pixmap = Some(out);
                self.dirty_scroll = false;
                return true;
            }
            let scroll_px = (self.scroll_y * self.zoom).max(0.0) as u32;
            let first_tile = (scroll_px / TILE_H) as i32;
            let last_tile = ((scroll_px + vp_h) / TILE_H) as i32;

            let canvases_snap = self.canvases.lock().map(|c| c.clone()).unwrap_or_default();
            for t_idx in first_tile..=last_tile {
                if !self.tile_cache.contains_key(&t_idx) {
                    let tile_scroll_y = (t_idx as f32 * TILE_H as f32) / self.zoom.max(0.25);
                    let tile_pix = paint_viewport(
                        &self.layout,
                        &self.styles,
                        font_system,
                        swash_cache,
                        &mut self.images,
                        &canvases_snap,
                        Some(&self.media),
                        &self.url,
                        self.focus_node,
                        vp_w,
                        TILE_H,
                        tile_scroll_y,
                        self.zoom,
                    );
                    self.tile_cache.insert(t_idx, tile_pix);
                }
            }

            // Limit tile cache to 16 tiles (~64MB max)
            if self.tile_cache.len() > 16 {
                self.tile_cache
                    .retain(|&k, _| (k - first_tile).abs() <= 6);
            }

            let mut out = Pixmap::new(vp_w, vp_h).unwrap_or_else(|| Pixmap::new(1, 1).unwrap());
            out.fill(Color::WHITE);
            let dst_data = out.data_mut();
            let row_bytes = (vp_w * 4) as usize;

            for t_idx in first_tile..=last_tile {
                if let Some(tile) = self.tile_cache.get(&t_idx) {
                    let tile_top_px = (t_idx as u32) * TILE_H;
                    let src_data = tile.data();
                    for vy in 0..vp_h {
                        let doc_py = scroll_px + vy;
                        if doc_py >= tile_top_px && doc_py < tile_top_px + TILE_H {
                            let sy = (doc_py - tile_top_px) as usize;
                            let src_off = sy * row_bytes;
                            let dst_off = (vy as usize) * row_bytes;
                            if src_off + row_bytes <= src_data.len()
                                && dst_off + row_bytes <= dst_data.len()
                            {
                                dst_data[dst_off..dst_off + row_bytes]
                                    .copy_from_slice(&src_data[src_off..src_off + row_bytes]);
                            }
                        }
                    }
                }
            }

            self.metrics.paint_ms = t.elapsed().as_secs_f32() * 1000.0;
            self.cached_pixmap = Some(out);
            self.dirty_scroll = false;
            return true;
        }
        false
    }

    pub fn handle_mouse_event(&mut self, ev_type: &str, vp_x: f32, vp_y: f32) {
        let doc_x = vp_x / self.zoom.max(0.25);
        let vp_y_logical = vp_y / self.zoom.max(0.25);
        let hit = self
            .layout
            .hit_test(doc_x, vp_y_logical, self.scroll_y)
            .unwrap_or(0);
        if let Some(js) = &mut self.js {
            let (_, m) = js.eval(&format!(
                "__ceglaDispatchEvent({}, '{}', {}, {})",
                hit, ev_type, doc_x, vp_y_logical
            ));
            if m {
                self.dirty_style = true;
                self.dirty_layout = true;
                self.dirty_paint = true;
            }
        }
    }

    pub fn handle_hover(&mut self, vp_x: f32, vp_y: f32) {
        let doc_x = vp_x / self.zoom.max(0.25);
        let vp_y_logical = vp_y / self.zoom.max(0.25);
        let hit = self.layout.hit_test(doc_x, vp_y_logical, self.scroll_y);

        if hit != self.hover_node {
            self.hover_node = hit;
            self.hover_link = None;
            self.hover_cursor = CursorType::Default;
            if let Some(nid) = hit {
                if let Some(st) = self.styles.get(nid) {
                    self.hover_cursor = st.cursor;
                }
                if let Ok(dom) = self.dom.lock() {
                    if let Some((_, href)) = dom.find_ancestor_link(nid) {
                        self.hover_link = Some(resolve_url(&self.url, &href));
                        self.hover_cursor = CursorType::Pointer;
                    }
                }
            }
        }
        let moved = (vp_x - self.last_hover_pos.0).abs() >= 4.0
            || (vp_y - self.last_hover_pos.1).abs() >= 4.0;
        if moved {
            self.last_hover_pos = (vp_x, vp_y);
            if let Some(nid) = hit {
                if let Some(js) = &mut self.js {
                    let (_, m) = js.eval(&format!(
                        "__ceglaDispatchEvent({}, 'mousemove', {}, {})",
                        nid, doc_x, vp_y_logical
                    ));
                    if m {
                        self.dirty_style = true;
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                }
            }
        }
    }

    pub fn handle_click(
        &mut self,
        vp_x: f32,
        vp_y: f32,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Option<String> {
        let doc_x = vp_x / self.zoom.max(0.25);
        let vp_y_logical = vp_y / self.zoom.max(0.25);
        let hit = self.layout.hit_test(doc_x, vp_y_logical, self.scroll_y)?;

        self.focus_node = Some(hit);
        self.dirty_style = true;
        self.dirty_paint = true;

        let (click_target, raw_href, link_url, onclick_js, onchange_js, is_checkbox, is_submit, select_opts) = {
            let dom = self.dom.lock().ok()?;
            let raw_h = dom.find_ancestor_link(hit).map(|(_, h)| h);
            let link = raw_h.as_ref().map(|h| resolve_url(&self.url, h));

            // Walk up to find nearest ancestor with onclick or button/input
            let mut target = hit;
            let mut onclick = None;
            let mut cur = Some(hit);
            while let Some(cid) = cur {
                if let Some(cel) = dom.element(cid) {
                    if let Some(oc) = cel.attrs.get("onclick") {
                        target = cid;
                        onclick = Some(oc.clone());
                        break;
                    }
                    if cel.tag == "button" || cel.tag == "input" || cel.tag == "select" {
                        target = cid;
                    }
                }
                cur = dom.nodes.get(cid).and_then(|n| n.parent);
            }

            let el = dom.element(target);
            let select_opts = if el.map(|e| e.tag == "select").unwrap_or(false) {
                let mut opts = Vec::new();
                fn collect_opts(dom: &DomTree, id: NodeId, opts: &mut Vec<(String, String)>) {
                    for &cid in &dom.nodes[id].children {
                        if let Some(oel) = dom.element(cid) {
                            if oel.tag == "option" {
                                let lbl = dom.text_content(cid).trim().to_string();
                                let val = oel.attrs.get("value").cloned().unwrap_or_else(|| lbl.clone());
                                opts.push((val, lbl));
                            } else {
                                collect_opts(dom, cid, opts);
                            }
                        }
                    }
                }
                collect_opts(&dom, target, &mut opts);
                Some(opts)
            } else {
                None
            };
            (target, raw_h, link, onclick.clone(), el.and_then(|e| e.attrs.get("onchange").cloned()),
             el.map(|e| {
                 e.tag == "input"
                     && matches!(
                         e.attrs.get("type").map(|s| s.to_lowercase()).as_deref(),
                         Some("checkbox") | Some("radio")
                     )
             }).unwrap_or(false),
             el.map(|e| {
                 let t = e.attrs.get("type").map(|s| s.to_lowercase());
                 (e.tag == "button" && t.as_deref() != Some("button") && t.as_deref() != Some("reset"))
                     || (e.tag == "input" && t.as_deref() == Some("submit"))
             }).unwrap_or(false),
             select_opts)
        };

        let form_submit = if is_submit {
            self.dom.lock().ok().and_then(|d| self.collect_form_submit(&d, click_target))
        } else {
            None
        };

        if let Some(opts) = select_opts {
            self.active_select = Some((click_target, opts));
            return None;
        }
        self.active_select = None;

        if is_checkbox {
            if let Ok(mut cb) = self.checkbox_states.lock() {
                let cur = cb.get(&click_target).copied().unwrap_or(false);
                cb.insert(click_target, !cur);
            }
            self.dirty_layout = true;
            self.dirty_paint = true;
        }

        // Toggle <audio> / <video> playback when clicked
        if let Ok(dom) = self.dom.lock() {
            if let Some(el) = dom.element(click_target) {
                if el.tag == "audio" || el.tag == "video" {
                    let mut raw_src = el.attrs.get("src").cloned().unwrap_or_default();
                    if raw_src.is_empty() {
                        for &cid in &dom.nodes[click_target].children {
                            if let Some(cel) = dom.element(cid) {
                                if cel.tag == "source" {
                                    if let Some(s) = cel.attrs.get("src") {
                                        raw_src = s.clone();
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if !raw_src.is_empty() {
                        let resolved = resolve_url(&self.url, &raw_src);
                        self.media.toggle(
                            &format!("dom_{}", click_target),
                            &resolved,
                            Some(Arc::clone(&net.cookie_jar)),
                        );
                        self.dirty_paint = true;
                    }
                } else if el.tag == "iframe" {
                    if let Some(src) = el.attrs.get("src") {
                        let resolved = resolve_url(&self.url, src);
                        if let Some(media_url) = self.iframe_media.get(&resolved).cloned() {
                            self.media.toggle(
                                &format!("iframe_{}", click_target),
                                &media_url,
                                Some(Arc::clone(&net.cookie_jar)),
                            );
                            self.dirty_paint = true;
                        }
                    }
                }
            }
        }

        let mut prevent_default = false;
        let mut redirect_after_js: Option<String> = None;
        if let Some(js) = &mut self.js {
            let mut any_mutated = false;
            if let Some(js_code) = onclick_js {
                let code_json = serde_json::to_string(&js_code).unwrap_or_else(|_| "\"\"".to_string());
                let (res, m) = js.eval(&format!("__ceglaInvokeHandler({}, 'click', {})", click_target, code_json));
                any_mutated |= m;
                if res.as_deref() == Ok("false") {
                    prevent_default = true;
                }
            }
            let (res_click, m_click) = js.eval(&format!("__ceglaDispatchEvent({}, 'click', {}, {})", click_target, doc_x, vp_y_logical));
            any_mutated |= m_click;
            if res_click.as_deref() == Ok("false") {
                prevent_default = true;
            }
            if !prevent_default {
                if let Some(ref fs) = form_submit {
                    if let Some(ref js_code) = fs.onsubmit {
                        let code_json = serde_json::to_string(js_code).unwrap_or_else(|_| "\"\"".to_string());
                        let (res, m) = js.eval(&format!("__ceglaInvokeHandler({}, 'submit', {})", fs.form_id, code_json));
                        any_mutated |= m;
                        if res.as_deref() == Ok("false") {
                            prevent_default = true;
                        }
                    }
                    let (res_sub, m_sub) = js.eval(&format!("__ceglaDispatchEvent({}, 'submit')", fs.form_id));
                    any_mutated |= m_sub;
                    if res_sub.as_deref() == Ok("false") {
                        prevent_default = true;
                    }
                }
            }
            if is_checkbox {
                if let Some(js_code) = onchange_js {
                    let code_json = serde_json::to_string(&js_code).unwrap_or_else(|_| "\"\"".to_string());
                    let (_, m) = js.eval(&format!("__ceglaInvokeHandler({}, 'change', {})", click_target, code_json));
                    any_mutated |= m;
                }
                let (_, m_chg) = js.eval(&format!("__ceglaDispatchEvent({}, 'change')", click_target));
                any_mutated |= m_chg;
            }
            if let Ok(pt) = js.page_title.lock() {
                if !pt.is_empty() {
                    self.title = pt.clone();
                }
            }
            if let Ok(logs) = js.logs.lock() {
                self.console_logs = logs.clone();
            }
            if let Ok(mut cookies) = js.cookies_set.lock() {
                for c in cookies.drain(..) {
                    net.set_cookie(&self.url, &c);
                }
            }
            redirect_after_js = js
                .pending_redirect
                .lock()
                .ok()
                .and_then(|mut r| r.take());
            if any_mutated {
                self.fetch_inline_bg_images(net, data);
                self.dirty_style = true;
                self.dirty_layout = true;
                self.dirty_paint = true;
            }
        }
        if let Some(redir) = redirect_after_js {
            let resolved = resolve_url(&self.url, &redir);
            net.cache.remove(&resolved);
            self.start_navigate(&resolved, false, net, data, font_system, repaint_cb);
            return Some(resolved);
        }

        if !prevent_default {
            if let Some(fs) = form_submit {
                let nav_url = fs.url.clone();
                self.start_navigate_with_post(&fs.url, fs.post_body, true, net, data, font_system, repaint_cb);
                return Some(nav_url);
            }
        }

        if !prevent_default {
            if let Some(url) = link_url {
            let raw = raw_href.unwrap_or_default();
            let raw_trim = raw.trim();
            if raw_trim.to_lowercase().starts_with("javascript:") {
                let code = &raw_trim["javascript:".len()..];
                if let Some(js) = &mut self.js {
                    let (_, m) = js.eval(code);
                    if m {
                        self.dirty_style = true;
                        self.dirty_layout = true;
                        self.dirty_paint = true;
                    }
                }
                return None;
            }
                if let Some(hash) = raw_trim.strip_prefix('#') {
                    let target_y = if hash.is_empty() {
                        Some(0.0)
                    } else {
                        let target_id = self.dom.lock().ok().and_then(|dom| {
                            dom.find_by_id(hash).or_else(|| {
                                dom.nodes.iter().enumerate().find_map(|(i, n)| {
                                    if let NodeData::Element(el) = &n.data {
                                        if el.tag == "a" && el.attrs.get("name").map(|s| s.as_str()) == Some(hash) {
                                            return Some(i);
                                        }
                                    }
                                    None
                                })
                            })
                        });
                        target_id.and_then(|nid| {
                            self.layout.boxes.iter().find(|b| b.dom_id == nid).map(|b| b.rect.y)
                        })
                    };
                    if let Some(ty) = target_y {
                        self.scroll_y = ty.max(0.0);
                        self.dirty_scroll = true;
                    }
                    let base = self.url.split('#').next().unwrap_or(&self.url).to_string();
                    self.url = format!("{}#{}", base, hash);
                    if let Some(js) = &mut self.js {
                        let h_json = serde_json::to_string(&format!("#{}", hash)).unwrap_or_else(|_| "\"#\"".to_string());
                        let (_, m) = js.eval(&format!("location.hash = {};", h_json));
                        if m {
                            self.dirty_style = true;
                            self.dirty_layout = true;
                            self.dirty_paint = true;
                        }
                    }
                    return Some(self.url.clone());
                }
                if !raw_trim.is_empty() {
                    self.start_navigate(&url, true, net, data, font_system, repaint_cb);
                    return Some(url);
                }
            }
        }

        None
    }

    pub fn submit_focused_form(
        &mut self,
        net: &mut NetClient,
        data: &BrowserData,
        font_system: &mut FontSystem,
        repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Option<String> {
        let fid = self.focus_node?;
        let fs = self
            .dom
            .lock()
            .ok()
            .and_then(|d| self.collect_form_submit(&d, fid))?;
        let mut prevent_default = false;
        if let Some(js) = &mut self.js {
            let mut any_mutated = false;
            if let Some(ref js_code) = fs.onsubmit {
                let code_json = serde_json::to_string(js_code).unwrap_or_else(|_| "\"\"".to_string());
                let (res, m) = js.eval(&format!("__ceglaInvokeHandler({}, 'submit', {})", fs.form_id, code_json));
                any_mutated |= m;
                if res.as_deref() == Ok("false") {
                    prevent_default = true;
                }
            }
            let (res_sub, m_sub) = js.eval(&format!("__ceglaDispatchEvent({}, 'submit')", fs.form_id));
            any_mutated |= m_sub;
            if res_sub.as_deref() == Ok("false") {
                prevent_default = true;
            }
            if let Ok(logs) = js.logs.lock() {
                self.console_logs = logs.clone();
            }
            if any_mutated {
                self.fetch_inline_bg_images(net, data);
                self.dirty_style = true;
                self.dirty_layout = true;
                self.dirty_paint = true;
            }
        }
        if prevent_default {
            return None;
        }
        let nav_url = fs.url.clone();
        self.start_navigate_with_post(&fs.url, fs.post_body, true, net, data, font_system, repaint_cb);
        Some(nav_url)
    }

    fn collect_form_submit(&self, dom: &DomTree, btn_id: NodeId) -> Option<FormSubmit> {
        let mut cur = Some(btn_id);
        let mut form_id = None;
        while let Some(id) = cur {
            if let Some(el) = dom.element(id) {
                if el.tag == "form" {
                    form_id = Some(id);
                    break;
                }
            }
            cur = dom.nodes[id].parent;
        }
        let fid = form_id?;
        let form_el = dom.element(fid)?;
        let onsubmit = form_el.attrs.get("onsubmit").cloned();
        let action = form_el.attrs.get("action").cloned().unwrap_or_default();
        let base_action = if action.trim().is_empty() {
            self.url.clone()
        } else {
            resolve_url(&self.url, &action)
        };
        let is_post = form_el
            .attrs
            .get("method")
            .map(|m| m.trim().eq_ignore_ascii_case("post"))
            .unwrap_or(false);

        let mut params = Vec::new();
        self.collect_inputs_rec(dom, fid, Some(btn_id), &mut params);
        let query: String = params
            .iter()
            .map(|(k, v)| {
                let ek: String = url::form_urlencoded::byte_serialize(k.as_bytes()).collect();
                let ev: String = url::form_urlencoded::byte_serialize(v.as_bytes()).collect();
                format!("{}={}", ek, ev)
            })
            .collect::<Vec<_>>()
            .join("&");

        if is_post {
            Some(FormSubmit {
                form_id: fid,
                onsubmit,
                url: base_action,
                post_body: Some(query),
            })
        } else if query.is_empty() {
            Some(FormSubmit {
                form_id: fid,
                onsubmit,
                url: base_action,
                post_body: None,
            })
        } else if base_action.contains('?') {
            Some(FormSubmit {
                form_id: fid,
                onsubmit,
                url: format!("{}&{}", base_action, query),
                post_body: None,
            })
        } else {
            Some(FormSubmit {
                form_id: fid,
                onsubmit,
                url: format!("{}?{}", base_action, query),
                post_body: None,
            })
        }
    }

    fn collect_inputs_rec(&self, dom: &DomTree, id: NodeId, clicked_btn: Option<NodeId>, out: &mut Vec<(String, String)>) {
        if let Some(el) = dom.element(id) {
            if el.tag == "input" {
                let itype = el.attrs.get("type").map(|s| s.to_lowercase()).unwrap_or_else(|| "text".to_string());
                if let Some(name) = el.attrs.get("name") {
                    if !name.is_empty() {
                        match itype.as_str() {
                            "checkbox" | "radio" => {
                                let checked = self
                                    .checkbox_states
                                    .lock()
                                    .ok()
                                    .and_then(|m| m.get(&id).copied())
                                    .unwrap_or_else(|| el.attrs.contains_key("checked"));
                                if checked {
                                    let val = el.attrs.get("value").cloned().unwrap_or_else(|| "on".to_string());
                                    out.push((name.clone(), val));
                                }
                            }
                            "submit" | "button" | "image" => {
                                if clicked_btn == Some(id) {
                                    let val = el.attrs.get("value").cloned().unwrap_or_default();
                                    out.push((name.clone(), val));
                                }
                            }
                            "reset" | "file" => {}
                            _ => {
                                let val = self
                                    .form_values
                                    .lock()
                                    .ok()
                                    .and_then(|m| m.get(&id).cloned())
                                    .or_else(|| el.attrs.get("value").cloned())
                                    .unwrap_or_default();
                                out.push((name.clone(), val));
                            }
                        }
                    }
                }
            } else if el.tag == "textarea" {
                if let Some(name) = el.attrs.get("name") {
                    if !name.is_empty() {
                        let val = self
                            .form_values
                            .lock()
                            .ok()
                            .and_then(|m| m.get(&id).cloned())
                            .unwrap_or_else(|| dom.text_content(id));
                        out.push((name.clone(), val));
                    }
                }
            } else if el.tag == "button" {
                let btype = el.attrs.get("type").map(|s| s.to_lowercase()).unwrap_or_else(|| "submit".to_string());
                if btype == "submit" && clicked_btn == Some(id) {
                    if let Some(name) = el.attrs.get("name") {
                        if !name.is_empty() {
                            let val = el.attrs.get("value").cloned().unwrap_or_default();
                            out.push((name.clone(), val));
                        }
                    }
                }
            } else if el.tag == "select" {
                if let Some(name) = el.attrs.get("name") {
                    if !name.is_empty() {
                        let val = self
                            .form_values
                            .lock()
                            .ok()
                            .and_then(|m| m.get(&id).cloned())
                            .unwrap_or_else(|| {
                                let mut first = None;
                                let mut selected = None;
                                for &cid in &dom.nodes[id].children {
                                    if let Some(oel) = dom.element(cid) {
                                        if oel.tag == "option" {
                                            let ov = oel.attrs.get("value").cloned().unwrap_or_else(|| dom.text_content(cid).trim().to_string());
                                            if first.is_none() {
                                                first = Some(ov.clone());
                                            }
                                            if oel.attrs.contains_key("selected") {
                                                selected = Some(ov);
                                                break;
                                            }
                                        }
                                    }
                                }
                                selected.or(first).unwrap_or_default()
                            });
                        out.push((name.clone(), val));
                    }
                }
            }
        }
        for &c in &dom.nodes[id].children {
            self.collect_inputs_rec(dom, c, clicked_btn, out);
        }
    }

    pub fn eval_console(&mut self, code: &str) -> Result<String, String> {
        if let Some(js) = &mut self.js {
            let (res, mutated) = js.eval(code);
            if let Ok(logs) = js.logs.lock() {
                self.console_logs = logs.clone();
            }
            if mutated {
                self.dirty_style = true;
                self.dirty_layout = true;
                self.dirty_paint = true;
            }
            res
        } else {
            Err("JavaScript jest wyłączony lub niedostępny na tej karcie.".to_string())
        }
    }

    pub fn select_option(&mut self, select_id: NodeId, value: &str, net: &mut NetClient, data: &BrowserData) {
        if let Ok(mut fv) = self.form_values.lock() {
            fv.insert(select_id, value.to_string());
        }
        self.active_select = None;
        let onchange_js = self
            .dom
            .lock()
            .ok()
            .and_then(|d| d.element(select_id).and_then(|e| e.attrs.get("onchange").cloned()));
        if let Some(js) = &mut self.js {
            if let Some(code) = onchange_js {
                let _ = js.eval(&code);
            }
            let _ = js.eval(&format!("__ceglaDispatchEvent({}, 'change')", select_id));
            if let Ok(logs) = js.logs.lock() {
                self.console_logs = logs.clone();
            }
        }
        self.fetch_inline_bg_images(net, data);
        self.dirty_style = true;
        self.dirty_layout = true;
        self.dirty_paint = true;
    }

    pub fn tick(&mut self, net: &mut NetClient, data: &BrowserData) {
        if let Some(err) = self.media.take_error() {
            self.console_logs.push(ConsoleEntry {
                level: crate::js::ConsoleLevel::Error,
                message: err,
            });
        }
        let mut mutated = false;
        let mut canvas_dirty = false;
        if let Some(js) = &mut self.js {
            mutated = js.tick_timers();
            canvas_dirty = js.take_canvas_dirty();
            if let Ok(pt) = js.page_title.lock() {
                if !pt.is_empty() && *pt != self.title {
                    self.title = pt.clone();
                }
            }
            if let Ok(logs) = js.logs.lock() {
                if logs.len() != self.console_logs.len() {
                    self.console_logs = logs.clone();
                }
            }
        }
        if mutated {
            self.fetch_inline_bg_images(net, data);
            let new_fav = self
                .dom
                .lock()
                .ok()
                .and_then(|d| d.find_favicon())
                .map(|f| resolve_url(&self.url, &f));
            if new_fav.is_some() && new_fav != self.favicon_url {
                if let Some(ref fu) = new_fav {
                    if !self.attempted_urls.contains(fu) {
                        self.attempted_urls.insert(fu.clone());
                        let (r, _l) = net.fetch(fu, data);
                        if let Ok(resp) = r {
                            if resp.status == 200 {
                                if let Some(pix) =
                                    decode_image_or_svg(&resp.body, &resp.content_type, fu)
                                {
                                    self.favicon = Some(pix);
                                    self.favicon_url = new_fav;
                                    self.favicon_dirty = true;
                                }
                            }
                        }
                    }
                }
            }
            self.dirty_style = true;
            self.dirty_layout = true;
            self.dirty_paint = true;
        } else if canvas_dirty {
            self.dirty_paint = true;
        }
    }
}

struct FormSubmit {
    form_id: NodeId,
    onsubmit: Option<String>,
    url: String,
    post_body: Option<String>,
}

fn fetch_and_parse_page(
    target_url: String,
    net: NetClient,
    data: BrowserData,
    vp_w: f32,
) -> LoadedPageData {
    fetch_and_parse_page_with_post(target_url, None, net, data, vp_w)
}

fn fetch_and_parse_page_with_post(
    target_url: String,
    post_body: Option<String>,
    mut net: NetClient,
    data: BrowserData,
    vp_w: f32,
) -> LoadedPageData {
    let start_blocked = net.blocked_count;
    let mut network_logs = Vec::new();
    let (res, log) = if let Some(ref body) = post_body {
        net.fetch_post_page(&target_url, body, "application/x-www-form-urlencoded")
    } else {
        net.fetch(&target_url, &data)
    };
    network_logs.push(log);

    let mut images = HashMap::new();
    let mut image_sizes = HashMap::new();
    let mut error_message = None;

    let (final_url, html) = match res {
        Ok(resp) => {
            let ct = resp.content_type.to_lowercase();
            if ct.starts_with("image/") {
                if let Some(pix) = decode_image_or_svg(&resp.body, &ct, &resp.final_url) {
                    image_sizes.insert(resp.final_url.clone(), (pix.width(), pix.height()));
                    images.insert(resp.final_url.clone(), pix);
                }
                let h = format!(
                    r#"<!DOCTYPE html><html><body style="background:#0f172a;display:flex;justify-content:center;align-items:center;min-height:100vh;margin:0;"><img src="{}" style="max-width:95%;max-height:95vh;" /></body></html>"#,
                    resp.final_url
                );
                (resp.final_url, h)
            } else {
                (
                    resp.final_url,
                    String::from_utf8_lossy(&resp.body).to_string(),
                )
            }
        }
        Err(err) => {
            error_message = Some(err.clone());
            let err_html = format!(
                r#"<!DOCTYPE html><html><body style="font-family:'Segoe UI',sans-serif;background:#0b0f19;color:#e2e8f0;padding:48px;">
                <div style="max-width:640px;margin:40px auto;background:#162032;border:1px solid #ef4444;border-radius:14px;padding:28px;">
                  <h1 style="color:#f87171;margin:0 0 12px 0;font-size:24px;">Nie udało się wczytać strony</h1>
                  <p style="color:#94a3b8;margin:0 0 16px 0;">{}</p>
                  <div style="background:#0f172a;padding:12px;border-radius:8px;color:#fca5a5;font-family:monospace;font-size:13px;">{}</div>
                </div></body></html>"#,
                target_url, err
            );
            (target_url, err_html)
        }
    };

    let t_parse = Instant::now();
    let mut dom = DomTree::parse(&html);
    let parse_ms = t_parse.elapsed().as_secs_f32() * 1000.0;
    let title = dom.find_title().unwrap_or_else(|| final_url.clone());

    let (inline_css, ext_css_urls) = dom.extract_stylesheets();
    let mut img_urls = Vec::new();
    inject_cda_players(&mut dom, &final_url, &mut net, &data, &mut network_logs, &mut img_urls);
    for node in &dom.nodes {
        if let NodeData::Element(el) = &node.data {
            if el.tag == "img" {
                if let Some(src) = el.attrs.get("src") {
                    let resolved = resolve_url(&final_url, src);
                    if !img_urls.contains(&resolved) {
                        img_urls.push(resolved);
                    }
                }
            } else if el.tag == "video" {
                if let Some(poster) = el.attrs.get("poster") {
                    let resolved = resolve_url(&final_url, poster);
                    if !img_urls.contains(&resolved) {
                        img_urls.push(resolved);
                    }
                }
            }
        }
    }
    let scripts = dom.extract_scripts();

    // Parallel fetch of external CSS, Images, and JS
    let css_targets: Vec<String> = ext_css_urls
        .into_iter()
        .take(24)
        .map(|u| resolve_url(&final_url, &u))
        .collect();
    let img_targets: Vec<String> = img_urls.into_iter().take(48).collect();
    let js_targets: Vec<String> = if data.settings.js_enabled {
        scripts
            .iter()
            .filter_map(|(s, _)| s.as_ref().map(|u| resolve_url(&final_url, u)))
            .take(24)
            .collect()
    } else {
        Vec::new()
    };

    let css_results = Arc::new(Mutex::new(Vec::new()));
    let img_results = Arc::new(Mutex::new(Vec::new()));
    let js_results = Arc::new(Mutex::new(HashMap::new()));
    let sub_logs = Arc::new(Mutex::new(Vec::new()));
    let blocked_total = Arc::new(Mutex::new(0usize));

    std::thread::scope(|s| {
        for css_u in css_targets {
            let mut n = net.clone();
            let d = &data;
            let res_out = Arc::clone(&css_results);
            let logs_out = Arc::clone(&sub_logs);
            let blk = Arc::clone(&blocked_total);
            s.spawn(move || {
                let b0 = n.blocked_count;
                let (r, l) = n.fetch(&css_u, d);
                if let Ok(mut b) = blk.lock() {
                    *b += n.blocked_count - b0;
                }
                if let Ok(mut lg) = logs_out.lock() {
                    lg.push(l);
                }
                if let Ok(resp) = r {
                    let css_str = if css_u.contains("fonts.googleapis.com") {
                        // Google Fonts serves TTF (compatible with cosmic-text) to legacy User-Agents
                        reqwest::blocking::Client::builder()
                            .user_agent("Mozilla/4.0")
                            .timeout(std::time::Duration::from_secs(8))
                            .build()
                            .ok()
                            .and_then(|c| c.get(&css_u).send().ok())
                            .and_then(|res| res.text().ok())
                            .unwrap_or_else(|| String::from_utf8_lossy(&resp.body).to_string())
                    } else {
                        String::from_utf8_lossy(&resp.body).to_string()
                    };
                    let sheet = Stylesheet::parse(&css_str, vp_w);
                    if let Ok(mut out) = res_out.lock() {
                        out.push(sheet);
                    }
                }
            });
        }

        for img_u in img_targets {
            let mut n = net.clone();
            let d = &data;
            let res_out = Arc::clone(&img_results);
            let logs_out = Arc::clone(&sub_logs);
            let blk = Arc::clone(&blocked_total);
            s.spawn(move || {
                let b0 = n.blocked_count;
                let (r, l) = n.fetch(&img_u, d);
                if let Ok(mut b) = blk.lock() {
                    *b += n.blocked_count - b0;
                }
                if let Ok(mut lg) = logs_out.lock() {
                    lg.push(l);
                }
                if let Ok(resp) = r {
                    if let Some(pix) = decode_image_or_svg(&resp.body, &resp.content_type, &img_u) {
                        if let Ok(mut out) = res_out.lock() {
                            out.push((img_u, pix));
                        }
                    }
                }
            });
        }

        for js_u in js_targets {
            let mut n = net.clone();
            let d = &data;
            let res_out = Arc::clone(&js_results);
            let logs_out = Arc::clone(&sub_logs);
            let blk = Arc::clone(&blocked_total);
            s.spawn(move || {
                let b0 = n.blocked_count;
                let (r, l) = n.fetch(&js_u, d);
                if let Ok(mut b) = blk.lock() {
                    *b += n.blocked_count - b0;
                }
                if let Ok(mut lg) = logs_out.lock() {
                    lg.push(l);
                }
                if let Ok(resp) = r {
                    let code = String::from_utf8_lossy(&resp.body).to_string();
                    if let Ok(mut out) = res_out.lock() {
                        out.insert(js_u, code);
                    }
                }
            });
        }
    });

    let mut stylesheets = Vec::new();
    if let Ok(mut cr) = css_results.lock() {
        stylesheets.append(&mut *cr);
    }
    for css in inline_css {
        stylesheets.push(Stylesheet::parse(&css, vp_w));
    }

    // Fetch @import stylesheets (including Google Fonts) and @font-face TTF/OTF fonts
    let mut import_urls = Vec::new();
    for sheet in &stylesheets {
        for imp in &sheet.import_urls {
            let resolved = resolve_url(&final_url, imp);
            if !import_urls.contains(&resolved) {
                import_urls.push(resolved);
            }
        }
    }
    for imp_u in import_urls.into_iter().take(6) {
        let css_str = if imp_u.contains("fonts.googleapis.com") {
            reqwest::blocking::Client::builder()
                .user_agent("Mozilla/4.0")
                .timeout(std::time::Duration::from_secs(8))
                .build()
                .ok()
                .and_then(|c| c.get(&imp_u).send().ok())
                .and_then(|res| res.text().ok())
        } else {
            net.fetch(&imp_u, &data).0.ok().map(|r| String::from_utf8_lossy(&r.body).to_string())
        };
        if let Some(s) = css_str {
            stylesheets.push(Stylesheet::parse(&s, vp_w));
        }
    }

    let mut font_urls = Vec::new();
    for sheet in &stylesheets {
        for fu in &sheet.font_urls {
            let resolved = resolve_url(&final_url, fu);
            let lower = resolved.to_lowercase();
            if (lower.contains(".ttf") || lower.contains(".otf")) && !font_urls.contains(&resolved) {
                font_urls.push(resolved);
            }
        }
    }
    let mut loaded_fonts = Vec::new();
    for fu in font_urls.into_iter().take(8) {
        let (r, l) = net.fetch(&fu, &data);
        network_logs.push(l);
        if let Ok(resp) = r {
            if resp.status == 200 && resp.body.len() > 256 {
                loaded_fonts.push(resp.body);
            }
        }
    }

    if let Ok(mut ir) = img_results.lock() {
        for (u, pix) in ir.drain(..) {
            image_sizes.insert(u.clone(), (pix.width(), pix.height()));
            images.insert(u, pix);
        }
    }

    // Fetch CSS background-image: url(...) assets not yet in `images`
    let mut bg_urls = Vec::new();
    for sheet in &stylesheets {
        for rule in &sheet.rules {
            for decl in &rule.declarations {
                if decl.prop == "background" || decl.prop == "background-image" {
                    if let Some(start) = decl.value.find("url(") {
                        let rest = &decl.value[start + 4..];
                        if let Some(end) = rest.find(')') {
                            let raw_u = rest[..end].trim().trim_matches(|c| c == '"' || c == '\'');
                            let resolved = resolve_url(&final_url, raw_u);
                            if !images.contains_key(&resolved) && !bg_urls.contains(&resolved) {
                                bg_urls.push(resolved);
                            }
                        }
                    }
                }
            }
        }
    }
    for bg_u in bg_urls.into_iter().take(10) {
        let b0 = net.blocked_count;
        let (r, l) = net.fetch(&bg_u, &data);
        net.blocked_count += net.blocked_count - b0;
        network_logs.push(l);
        if let Ok(resp) = r {
            if let Some(pix) = decode_image_or_svg(&resp.body, &resp.content_type, &bg_u) {
                image_sizes.insert(bg_u.clone(), (pix.width(), pix.height()));
                images.insert(bg_u, pix);
            }
        }
    }

    // Fetch & render <iframe> documents (depth 1)
    let mut iframe_targets: Vec<(String, Option<String>, u32, u32)> = Vec::new();
    for node in &dom.nodes {
        if let NodeData::Element(el) = &node.data {
            if el.tag == "iframe" {
                let w = el
                    .attrs
                    .get("width")
                    .and_then(|s| s.trim_end_matches("px").parse::<u32>().ok())
                    .unwrap_or(600)
                    .clamp(100, 1600);
                let h = el
                    .attrs
                    .get("height")
                    .and_then(|s| s.trim_end_matches("px").parse::<u32>().ok())
                    .unwrap_or(400)
                    .clamp(60, 1200);
                if let Some(srcdoc) = el.attrs.get("srcdoc") {
                    let key = format!("__doc_{}", node.id);
                    iframe_targets.push((key, Some(srcdoc.clone()), w, h));
                } else if let Some(src) = el.attrs.get("src") {
                    if !src.trim().is_empty() {
                        let resolved = resolve_url(&final_url, src);
                        if !iframe_targets.iter().any(|(u, _, _, _)| u == &resolved) {
                            iframe_targets.push((resolved, None, w, h));
                        }
                    }
                }
            }
        }
    }
    let mut iframe_media = HashMap::new();
    for (if_u, srcdoc, iw, ih) in iframe_targets.into_iter().take(12) {
        if let Some(doc_html) = srcdoc {
            let (if_pix, media_url) = render_iframe_document(
                &doc_html,
                &final_url,
                iw,
                ih,
                &mut net,
                &data,
                &mut network_logs,
            );
            if let Some(mu) = media_url {
                iframe_media.insert(if_u.clone(), mu);
            }
            images.insert(format!("__iframe_{}", if_u), if_pix);
        } else {
            let (r, l) = net.fetch(&if_u, &data);
            network_logs.push(l);
            if let Ok(resp) = r {
                let if_html = String::from_utf8_lossy(&resp.body).to_string();
                let (if_pix, media_url) = render_iframe_document(
                    &if_html,
                    &resp.final_url,
                    iw,
                    ih,
                    &mut net,
                    &data,
                    &mut network_logs,
                );
                if let Some(mu) = media_url {
                    iframe_media.insert(if_u.clone(), mu);
                }
                images.insert(format!("__iframe_{}", if_u), if_pix);
            }
        }
    }

    let mut favicon = None;
    let fav_url = dom.find_favicon().map(|f| resolve_url(&final_url, &f)).or_else(|| {
        if final_url.starts_with("http://") || final_url.starts_with("https://") {
            Some(resolve_url(&final_url, "/favicon.ico"))
        } else {
            None
        }
    });
    if let Some(fu) = fav_url {
        let (r, _l) = net.fetch(&fu, &data);
        if let Ok(resp) = r {
            if resp.status == 200 {
                favicon = decode_image_or_svg(&resp.body, &resp.content_type, &fu);
            }
        }
    }

    let fetched_scripts = js_results.lock().map(|g| g.clone()).unwrap_or_default();
    if let Ok(mut sl) = sub_logs.lock() {
        network_logs.append(&mut *sl);
    }
    let sub_blk = blocked_total.lock().map(|b| *b).unwrap_or(0);

    LoadedPageData {
        final_url,
        title,
        dom,
        parse_ms,
        stylesheets,
        loaded_fonts,
        images,
        image_sizes,
        iframe_media,
        scripts,
        fetched_scripts,
        favicon,
        network_logs,
        error_message,
        blocked_delta: (net.blocked_count - start_blocked) + sub_blk,
    }
}

fn inject_cda_players(
    dom: &mut DomTree,
    base_url: &str,
    net: &mut NetClient,
    data: &BrowserData,
    network_logs: &mut Vec<NetworkLogEntry>,
    img_urls: &mut Vec<String>,
) -> Option<String> {
    let mut targets: Vec<(NodeId, String)> = Vec::new();
    for node in &dom.nodes {
        if let NodeData::Element(el) = &node.data {
            if let Some(pd) = el.attrs.get("player_data") {
                targets.push((node.id, pd.clone()));
            }
        }
    }
    let mut first_stream: Option<String> = None;
    for (nid, pd_raw) in targets {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&pd_raw) else {
            continue;
        };
        let Some(video) = val.get("video") else {
            continue;
        };
        let thumb_raw = video
            .get("thumb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| video.get("poster").and_then(|v| v.as_str()))
            .unwrap_or("");
        let thumb_url = if thumb_raw.is_empty() {
            String::new()
        } else {
            let r = resolve_url(base_url, thumb_raw);
            if !img_urls.contains(&r) {
                img_urls.push(r.clone());
            }
            r
        };

        let file_url = video
            .get("file")
            .and_then(|v| v.as_str())
            .filter(|s| s.starts_with("http"))
            .map(|s| s.to_string());
        let stream_url = file_url.or_else(|| {
            let m3u8 = video.get("manifest_apple").and_then(|v| v.as_str())?;
            resolve_cda_m3u8_audio(m3u8, net, data, network_logs)
        });
        if first_stream.is_none() {
            first_stream = stream_url.clone();
        }

        let is_embed = base_url.contains("ebd.cda.pl");
        if is_embed {
            if let Some(body_id) = dom.find_body() {
                if let Some(bel) = dom.element_mut(body_id) {
                    bel.inline_style = "margin:0;padding:0;background:#000000;overflow:hidden;".to_string();
                }
            }
            if let Some(mel) = dom.element_mut(nid) {
                mel.inline_style = "width:100%;height:100%;background:#000000;".to_string();
            }
        }
        let vid_id = dom.create_element("video");
        if let Some(el) = dom.element_mut(vid_id) {
            el.attrs.insert("controls".to_string(), "".to_string());
            if !thumb_url.is_empty() {
                el.attrs.insert("poster".to_string(), thumb_url);
            }
            if let Some(ref su) = stream_url {
                el.attrs.insert("src".to_string(), su.clone());
            }
            el.inline_style = if is_embed {
                "width:100%;height:100%;display:block;".to_string()
            } else {
                "width:100%;height:100%;min-height:360px;display:block;".to_string()
            };
        }
        dom.append_child(nid, vid_id);
    }
    first_stream
}

fn resolve_cda_m3u8_audio(
    m3u8_url: &str,
    net: &mut NetClient,
    data: &BrowserData,
    network_logs: &mut Vec<NetworkLogEntry>,
) -> Option<String> {
    let (r, l) = net.fetch(m3u8_url, data);
    network_logs.push(l);
    let resp = r.ok()?;
    let text = String::from_utf8_lossy(&resp.body);
    let mut sub_playlist: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#EXT-X-MEDIA:") && trimmed.contains("TYPE=AUDIO") {
            if let Some(pos) = trimmed.find("URI=\"") {
                let rest = &trimmed[pos + 5..];
                if let Some(end) = rest.find('"') {
                    sub_playlist = Some(resolve_url(&resp.final_url, &rest[..end]));
                    break;
                }
            }
        }
    }
    let sub_url = sub_playlist?;
    let (r2, l2) = net.fetch(&sub_url, data);
    network_logs.push(l2);
    let resp2 = r2.ok()?;
    let text2 = String::from_utf8_lossy(&resp2.body);
    for line in text2.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#EXT-X-MAP:") {
            if let Some(pos) = trimmed.find("URI=\"") {
                let rest = &trimmed[pos + 5..];
                if let Some(end) = rest.find('"') {
                    return Some(resolve_url(&resp2.final_url, &rest[..end]));
                }
            }
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            return Some(resolve_url(&resp2.final_url, trimmed));
        }
    }
    None
}

fn render_iframe_document(
    if_html: &str,
    base_url: &str,
    w: u32,
    h: u32,
    net: &mut NetClient,
    data: &BrowserData,
    network_logs: &mut Vec<NetworkLogEntry>,
) -> (Pixmap, Option<String>) {
    let mut if_dom = DomTree::parse(if_html);
    let (if_ic, if_ec) = if_dom.extract_stylesheets();
    let mut if_sheets: Vec<Stylesheet> = if_ic
        .into_iter()
        .map(|c| Stylesheet::parse(&c, w as f32))
        .collect();
    for css_rel in if_ec.into_iter().take(6) {
        let css_u = resolve_url(base_url, &css_rel);
        let (r, l) = net.fetch(&css_u, data);
        network_logs.push(l);
        if let Ok(resp) = r {
            let css_str = String::from_utf8_lossy(&resp.body).to_string();
            if_sheets.push(Stylesheet::parse(&css_str, w as f32));
        }
    }

    let mut if_imgs = HashMap::new();
    let mut if_img_sizes = HashMap::new();
    let mut img_urls = Vec::new();
    let cda_stream = inject_cda_players(&mut if_dom, base_url, net, data, network_logs, &mut img_urls);
    for node in &if_dom.nodes {
        if let NodeData::Element(el) = &node.data {
            if el.tag == "img" {
                if let Some(src) = el.attrs.get("src") {
                    let u = resolve_url(base_url, src);
                    if !img_urls.contains(&u) {
                        img_urls.push(u);
                    }
                }
            } else if el.tag == "video" {
                if let Some(poster) = el.attrs.get("poster") {
                    let u = resolve_url(base_url, poster);
                    if !img_urls.contains(&u) {
                        img_urls.push(u);
                    }
                }
            }
        }
    }
    for img_u in img_urls.into_iter().take(12) {
        let (r, l) = net.fetch(&img_u, data);
        network_logs.push(l);
        if let Ok(resp) = r {
            if let Some(pix) = decode_image_or_svg(&resp.body, &resp.content_type, &img_u) {
                if_img_sizes.insert(img_u.clone(), (pix.width(), pix.height()));
                if_imgs.insert(img_u, pix);
            }
        }
    }

    let if_styles = compute_styles(&if_dom, &if_sheets, None, None, w as f32, h as f32);
    let mut if_fs = FontSystem::new();
    let mut if_sc = SwashCache::new();
    let if_layout = compute_layout(
        &if_dom,
        &if_styles,
        &mut if_fs,
        &if_img_sizes,
        &HashMap::new(),
        &HashMap::new(),
        w as f32,
        h as f32,
        base_url,
    );
    let pix = paint_viewport(
        &if_layout,
        &if_styles,
        &mut if_fs,
        &mut if_sc,
        &mut if_imgs,
        &HashMap::new(),
        None,
        base_url,
        None,
        w,
        h,
        0.0,
        1.0,
    );
    (pix, cda_stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::BrowserData;

    #[test]
    fn test_full_engine_pipeline_newtab_and_showcase() {
        let mut net = NetClient::new(true);
        let data = BrowserData::default();
        let mut font_system = FontSystem::new();
        let mut swash_cache = SwashCache::new();

        for url in ["cegla://newtab", "cegla://showcase"] {
            let mut tab = BrowserTab::new(1, 1.0);
            tab.navigate(url, true, &mut net, &data, &mut font_system);
            tab.recompute_if_needed(&mut font_system, &mut swash_cache, 1200, 800);

            assert!(tab.metrics.dom_nodes > 10, "DOM should have nodes for {}", url);
            assert!(tab.metrics.layout_boxes > 5, "Layout should have boxes for {}", url);
            let pix = tab.cached_pixmap.as_ref().expect("Pixmap should be rendered");
            assert_eq!(pix.width(), 1200);
            assert_eq!(pix.height(), 800);
        }
    }

    #[test]
    fn test_js_dom_mutation_and_repaint() {
        let mut net = NetClient::new(true);
        let data = BrowserData::default();
        let mut font_system = FontSystem::new();
        let mut swash_cache = SwashCache::new();

        let mut tab = BrowserTab::new(1, 1.0);
        tab.navigate("cegla://showcase", true, &mut net, &data, &mut font_system);
        let res = tab.eval_console("document.getElementById('js-output').textContent = 'OK_TEST';");
        assert!(
            res.is_ok(),
            "res={:?} find_by_id={:?} logs={:?}",
            res,
            tab.dom.lock().unwrap().find_by_id("js-output"),
            tab.console_logs
        );
        tab.recompute_if_needed(&mut font_system, &mut swash_cache, 1200, 800);

        let dom = tab.dom.lock().unwrap();
        let node = dom.find_by_id("js-output").unwrap();
        assert_eq!(dom.text_content(node), "OK_TEST");
    }

    #[test]
    fn test_v8_drop_and_recreate_no_crash() {
        let mut net = NetClient::new(true);
        let data = BrowserData::default();
        let mut font_system = FontSystem::new();
        let mut swash_cache = SwashCache::new();

        let mut tab = BrowserTab::new(1, 1.0);
        tab.navigate("cegla://showcase", true, &mut net, &data, &mut font_system);
        tab.recompute_if_needed(&mut font_system, &mut swash_cache, 1200, 800);
        // Navigate a second time to force dropping the previous V8 JsRuntime
        tab.navigate("cegla://newtab", true, &mut net, &data, &mut font_system);
        tab.recompute_if_needed(&mut font_system, &mut swash_cache, 1200, 800);
        assert!(tab.cached_pixmap.is_some());
    }

    #[test]
    fn test_html5_canvas_2d_drawing() {
        let mut net = NetClient::new(true);
        let data = BrowserData::default();
        let mut font_system = FontSystem::new();
        let mut swash_cache = SwashCache::new();

        let html = r#"<!DOCTYPE html><html><body><canvas id="c" width="100" height="50"></canvas>
        <script>
          const ctx = document.getElementById('c').getContext('2d');
          ctx.fillStyle = '#f97316';
          ctx.fillRect(0, 0, 50, 50);
        </script></body></html>"#;
        let url = format!("data:text/html,{}", html);
        let mut tab = BrowserTab::new(1, 1.0);
        tab.navigate(&url, true, &mut net, &data, &mut font_system);
        tab.recompute_if_needed(&mut font_system, &mut swash_cache, 800, 600);

        let canvases = tab.canvases.lock().unwrap();
        assert_eq!(canvases.len(), 1);
        let pix = canvases.values().next().unwrap();
        assert_eq!(pix.width(), 100);
        assert_eq!(pix.height(), 50);
        // First pixel should be #f97316 (249, 115, 22, 255)
        let d = pix.data();
        assert_eq!((d[0], d[1], d[2], d[3]), (249, 115, 22, 255));
    }
}
