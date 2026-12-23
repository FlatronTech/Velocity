use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style as FontStyle, Weight, Wrap,
};
use taffy::prelude::*;

use crate::css::{
    AlignMode, ComputedStyle, DisplayMode, FlexDir, FlexWrapMode, GridTrack, Length as CssLen,
    PositionMode,
};
use crate::dom::{DomTree, NodeData, NodeId};

#[derive(Debug, Clone, Copy)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutRect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

#[derive(Debug, Clone)]
pub enum BoxKind {
    Element,
    Text(String),
    Image(String),
    InlineSvg(String),
    Canvas,
    Iframe(String),
    Video {
        src: String,
        poster: String,
        controls: bool,
    },
    Audio {
        src: String,
        controls: bool,
    },
    FormInput {
        input_type: String,
        value: String,
        placeholder: String,
        checked: bool,
    },
    FormSelect {
        display_text: String,
    },
    FormButton(String),
    ListMarker(String),
}

#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub dom_id: NodeId,
    pub rect: LayoutRect,
    pub kind: BoxKind,
    pub is_fixed: bool,
    pub z_index: i32,
    pub visible: bool,
    pub children: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct LayoutResult {
    pub boxes: Vec<LayoutBox>,
    pub root_box: Option<usize>,
    pub total_height: f32,
}

impl LayoutResult {
    pub fn empty() -> Self {
        Self {
            boxes: Vec::new(),
            root_box: None,
            total_height: 0.0,
        }
    }

    pub fn hit_test(&self, x: f32, vp_y: f32, scroll_y: f32) -> Option<NodeId> {
        let root = self.root_box?;
        self.hit_test_rec(root, x, vp_y, scroll_y)
    }

    fn hit_test_rec(&self, box_id: usize, x: f32, vp_y: f32, scroll_y: f32) -> Option<NodeId> {
        let b = &self.boxes[box_id];
        if !b.visible {
            return None;
        }
        let mut sorted = b.children.clone();
        sorted.sort_by_key(|&cid| self.boxes[cid].z_index);
        for cid in sorted.into_iter().rev() {
            if let Some(hit) = self.hit_test_rec(cid, x, vp_y, scroll_y) {
                return Some(hit);
            }
        }
        let y = if b.is_fixed { vp_y } else { vp_y + scroll_y };
        if b.rect.contains(x, y) {
            return Some(b.dom_id);
        }
        None
    }
}

#[derive(Debug, Clone)]
struct TaffyCtx {
    dom_id: NodeId,
    kind: BoxKind,
    font_size: f32,
    line_height: f32,
    font_weight: u16,
    italic: bool,
    monospace: bool,
    intrinsic_size: Option<(f32, f32)>,
}

pub fn compute_layout(
    dom: &DomTree,
    styles: &[ComputedStyle],
    font_system: &mut FontSystem,
    image_sizes: &HashMap<String, (u32, u32)>,
    form_values: &HashMap<NodeId, String>,
    checkbox_states: &HashMap<NodeId, bool>,
    viewport_w: f32,
    viewport_h: f32,
    base_url: &str,
) -> LayoutResult {
    let mut taffy: TaffyTree<TaffyCtx> = TaffyTree::new();
    let root_dom = dom.find_html().unwrap_or(dom.root);

    let Some(root_taffy) = build_taffy_node(
        dom,
        styles,
        root_dom,
        &mut taffy,
        image_sizes,
        form_values,
        checkbox_states,
        viewport_w,
        viewport_h,
        base_url,
    ) else {
        return LayoutResult::empty();
    };

    let avail = Size {
        width: AvailableSpace::Definite(viewport_w),
        height: AvailableSpace::MaxContent,
    };

    let _ = taffy.compute_layout_with_measure(
        root_taffy,
        avail,
        |known_dims, avail_space, _node_id, node_ctx, _style| {
            let Some(ctx) = node_ctx else {
                return Size::ZERO;
            };
            match &ctx.kind {
                BoxKind::Text(text) => {
                    let (max_w, wrap_mode) = match (known_dims.width, avail_space.width) {
                        (Some(w), _) => (Some(w.max(1.0)), Wrap::WordOrGlyph),
                        (None, AvailableSpace::Definite(w)) => (Some(w.max(1.0)), Wrap::WordOrGlyph),
                        (None, AvailableSpace::MinContent) => (Some(1.0), Wrap::Word),
                        (None, AvailableSpace::MaxContent) => (None, Wrap::WordOrGlyph),
                    };
                    measure_text(
                        font_system,
                        text,
                        ctx.font_size,
                        ctx.line_height,
                        ctx.font_weight,
                        ctx.italic,
                        ctx.monospace,
                        max_w,
                        wrap_mode,
                    )
                }
                BoxKind::Image(_)
                | BoxKind::InlineSvg(_)
                | BoxKind::Canvas
                | BoxKind::Iframe(_)
                | BoxKind::Video { .. }
                | BoxKind::Audio { .. } => {
                    if let Some((iw, ih)) = ctx.intrinsic_size {
                        let (w, h) = match (known_dims.width, known_dims.height) {
                            (Some(w), Some(h)) => (w, h),
                            (Some(w), None) => (w, if iw > 0.0 { w * (ih / iw) } else { ih }),
                            (None, Some(h)) => (if ih > 0.0 { h * (iw / ih) } else { iw }, h),
                            (None, None) => (iw, ih),
                        };
                        Size { width: w, height: h }
                    } else {
                        Size {
                            width: known_dims.width.unwrap_or(120.0),
                            height: known_dims.height.unwrap_or(80.0),
                        }
                    }
                }
                BoxKind::FormInput { input_type, .. } => {
                    if input_type == "checkbox" || input_type == "radio" {
                        Size {
                            width: known_dims.width.unwrap_or(18.0),
                            height: known_dims.height.unwrap_or(18.0),
                        }
                    } else if input_type == "textarea" {
                        Size {
                            width: known_dims.width.unwrap_or(280.0),
                            height: known_dims.height.unwrap_or(90.0),
                        }
                    } else {
                        Size {
                            width: known_dims.width.unwrap_or(220.0),
                            height: known_dims.height.unwrap_or(36.0),
                        }
                    }
                }
                BoxKind::FormSelect { display_text } => {
                    let s = measure_text(
                        font_system,
                        display_text,
                        ctx.font_size,
                        ctx.line_height,
                        400,
                        false,
                        false,
                        None,
                        Wrap::WordOrGlyph,
                    );
                    Size {
                        width: known_dims.width.unwrap_or((s.width + 36.0).max(180.0)),
                        height: known_dims.height.unwrap_or(s.height + 12.0),
                    }
                }
                BoxKind::FormButton(label) => {
                    let s = measure_text(
                        font_system,
                        label,
                        ctx.font_size,
                        ctx.line_height,
                        600,
                        false,
                        false,
                        None,
                        Wrap::WordOrGlyph,
                    );
                    Size {
                        width: known_dims.width.unwrap_or(s.width + 24.0),
                        height: known_dims.height.unwrap_or(s.height + 14.0),
                    }
                }
                BoxKind::ListMarker(_) => Size {
                    width: 18.0,
                    height: ctx.font_size * ctx.line_height,
                },
                BoxKind::Element => Size::ZERO,
            }
        },
    );

    let mut boxes = Vec::new();
    let mut max_y = viewport_h;
    let root_box = collect_layout_boxes(
        &taffy,
        root_taffy,
        styles,
        viewport_w,
        viewport_h,
        0.0,
        0.0,
        false,
        &mut boxes,
        &mut max_y,
    );

    let has_scroll_container = styles.iter().any(|s| {
        matches!(
            s.overflow_y,
            crate::css::OverflowMode::Auto | crate::css::OverflowMode::Scroll
        )
    });
    let body_hidden = !has_scroll_container
        && boxes.iter().take(4).any(|b| {
            dom.element(b.dom_id)
                .map(|e| e.tag == "body" || e.tag == "html")
                .unwrap_or(false)
                && styles
                    .get(b.dom_id)
                    .map(|s| {
                        s.overflow_y == crate::css::OverflowMode::Hidden
                            && s.height != crate::css::Length::Auto
                    })
                    .unwrap_or(false)
        });
    let total_height = if body_hidden {
        max_y.min(viewport_h)
    } else {
        max_y
    };

    LayoutResult {
        boxes,
        root_box: Some(root_box),
        total_height,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_taffy_node(
    dom: &DomTree,
    styles: &[ComputedStyle],
    node_id: NodeId,
    taffy: &mut TaffyTree<TaffyCtx>,
    image_sizes: &HashMap<String, (u32, u32)>,
    form_values: &HashMap<NodeId, String>,
    checkbox_states: &HashMap<NodeId, bool>,
    vw: f32,
    vh: f32,
    base_url: &str,
) -> Option<taffy::NodeId> {
    let style = &styles[node_id];
    if style.display == DisplayMode::None {
        return None;
    }

    match &dom.nodes[node_id].data {
        NodeData::Text(raw) => {
            let normalized = collapse_whitespace(raw);
            if normalized.is_empty() {
                return None;
            }
            let t_style = Style {
                flex_shrink: 1.0,
                min_size: Size {
                    width: Dimension::Length(0.0),
                    height: Dimension::Auto,
                },
                max_size: Size {
                    width: Dimension::Percent(1.0),
                    height: Dimension::Auto,
                },
                ..Default::default()
            };
            let ctx = TaffyCtx {
                dom_id: node_id,
                kind: BoxKind::Text(normalized),
                font_size: style.font_size,
                line_height: style.line_height,
                font_weight: style.font_weight,
                italic: style.italic,
                monospace: style.monospace,
                intrinsic_size: None,
            };
            return taffy.new_leaf_with_context(t_style, ctx).ok();
        }
        NodeData::Document => return None,
        NodeData::Element(el) => {
            if el.tag == "svg" {
                let svg_xml = dom.serialize_element(node_id);
                let w = el
                    .attrs
                    .get("width")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(100.0);
                let h = el
                    .attrs
                    .get("height")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(100.0);
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::InlineSvg(svg_xml),
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: style.italic,
                    monospace: style.monospace,
                    intrinsic_size: Some((w, h)),
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "canvas" {
                let w = el
                    .attrs
                    .get("width")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(300.0);
                let h = el
                    .attrs
                    .get("height")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(150.0);
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::Canvas,
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: style.italic,
                    monospace: style.monospace,
                    intrinsic_size: Some((w, h)),
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "iframe" {
                let resolved = if el.attrs.contains_key("srcdoc") {
                    format!("__doc_{}", node_id)
                } else {
                    let src = el.attrs.get("src").cloned().unwrap_or_default();
                    crate::net::resolve_url(base_url, &src)
                };
                let w = el
                    .attrs
                    .get("width")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(600.0);
                let h = el
                    .attrs
                    .get("height")
                    .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(400.0);
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::Iframe(resolved),
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: style.italic,
                    monospace: style.monospace,
                    intrinsic_size: Some((w, h)),
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "video" || el.tag == "audio" {
                let mut raw_src = el.attrs.get("src").cloned().unwrap_or_default();
                if raw_src.is_empty() {
                    for &cid in &dom.nodes[node_id].children {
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
                let resolved_src = if raw_src.is_empty() {
                    String::new()
                } else {
                    crate::net::resolve_url(base_url, &raw_src)
                };
                let controls = el.attrs.contains_key("controls");
                if el.tag == "video" {
                    let poster = el
                        .attrs
                        .get("poster")
                        .map(|p| crate::net::resolve_url(base_url, p))
                        .unwrap_or_default();
                    let w = el
                        .attrs
                        .get("width")
                        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                        .unwrap_or(300.0);
                    let h = el
                        .attrs
                        .get("height")
                        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                        .unwrap_or(150.0);
                    let t_style = to_taffy_style(style, &el.tag, vw, vh);
                    let ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::Video {
                            src: resolved_src,
                            poster,
                            controls,
                        },
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: style.font_weight,
                        italic: style.italic,
                        monospace: style.monospace,
                        intrinsic_size: Some((w, h)),
                    };
                    return taffy.new_leaf_with_context(t_style, ctx).ok();
                } else {
                    let (w, h) = if controls {
                        (
                            el.attrs
                                .get("width")
                                .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                                .unwrap_or(300.0),
                            el.attrs
                                .get("height")
                                .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                                .unwrap_or(36.0),
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    let t_style = to_taffy_style(style, &el.tag, vw, vh);
                    let ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::Audio {
                            src: resolved_src,
                            controls,
                        },
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: style.font_weight,
                        italic: style.italic,
                        monospace: style.monospace,
                        intrinsic_size: Some((w, h)),
                    };
                    return taffy.new_leaf_with_context(t_style, ctx).ok();
                }
            }

            if el.tag == "select" {
                let current_val = form_values.get(&node_id).cloned();
                let mut first_label = String::new();
                let mut selected_label = None;
                for &cid in &dom.nodes[node_id].children {
                    if let Some(opt_el) = dom.element(cid) {
                        if opt_el.tag == "option" {
                            let label = dom.text_content(cid).trim().to_string();
                            let opt_val = opt_el
                                .attrs
                                .get("value")
                                .cloned()
                                .unwrap_or_else(|| label.clone());
                            if first_label.is_empty() {
                                first_label = label.clone();
                            }
                            if let Some(ref cv) = current_val {
                                if cv == &opt_val {
                                    selected_label = Some(label);
                                    break;
                                }
                            } else if opt_el.attrs.contains_key("selected") {
                                selected_label = Some(label);
                            }
                        }
                    }
                }
                let display_text = selected_label.unwrap_or(first_label);
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::FormSelect { display_text },
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: false,
                    monospace: false,
                    intrinsic_size: None,
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "img" {
                let src = el.attrs.get("src").cloned().unwrap_or_default();
                let resolved = crate::net::resolve_url(base_url, &src);
                let intrinsic = image_sizes
                    .get(&resolved)
                    .map(|&(w, h)| (w as f32, h as f32))
                    .or_else(|| {
                        let w = el.attrs.get("width").and_then(|s| s.parse::<f32>().ok());
                        let h = el.attrs.get("height").and_then(|s| s.parse::<f32>().ok());
                        match (w, h) {
                            (Some(w), Some(h)) => Some((w, h)),
                            _ => Some((160.0, 100.0)),
                        }
                    });
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::Image(resolved),
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: style.italic,
                    monospace: style.monospace,
                    intrinsic_size: intrinsic,
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "input" || el.tag == "textarea" {
                let input_type = if el.tag == "textarea" {
                    "textarea".to_string()
                } else {
                    el.attrs
                        .get("type")
                        .map(|s| s.to_lowercase())
                        .unwrap_or_else(|| "text".to_string())
                };
                if input_type == "hidden" {
                    return None;
                }
                if input_type == "submit" || input_type == "button" {
                    let label = el
                        .attrs
                        .get("value")
                        .cloned()
                        .unwrap_or_else(|| "Wyślij".to_string());
                    let t_style = to_taffy_style(style, "button", vw, vh);
                    let ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::FormButton(label),
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: 600,
                        italic: false,
                        monospace: false,
                        intrinsic_size: None,
                    };
                    return taffy.new_leaf_with_context(t_style, ctx).ok();
                }
                let val = form_values
                    .get(&node_id)
                    .cloned()
                    .or_else(|| el.attrs.get("value").cloned())
                    .unwrap_or_else(|| {
                        if el.tag == "textarea" {
                            dom.text_content(node_id)
                        } else {
                            String::new()
                        }
                    });
                let placeholder = el.attrs.get("placeholder").cloned().unwrap_or_default();
                let checked = checkbox_states
                    .get(&node_id)
                    .copied()
                    .unwrap_or_else(|| el.attrs.contains_key("checked"));
                let t_style = to_taffy_style(style, &el.tag, vw, vh);
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::FormInput {
                        input_type,
                        value: val,
                        placeholder,
                        checked,
                    },
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: false,
                    monospace: false,
                    intrinsic_size: None,
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            if el.tag == "button" {
                let has_elem_children = dom.nodes[node_id]
                    .children
                    .iter()
                    .any(|&cid| matches!(dom.nodes[cid].data, NodeData::Element(_)));
                if !has_elem_children {
                    let label = dom.text_content(node_id).trim().to_string();
                    let t_style = to_taffy_style(style, &el.tag, vw, vh);
                    let ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::FormButton(label),
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: 600,
                        italic: false,
                        monospace: false,
                        intrinsic_size: None,
                    };
                    return taffy.new_leaf_with_context(t_style, ctx).ok();
                }
            }

            if el.tag == "br" {
                let t_style = Style {
                    size: Size {
                        width: Dimension::Percent(1.0),
                        height: Dimension::Length(style.font_size * 0.6),
                    },
                    ..Default::default()
                };
                let ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::Element,
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: style.font_weight,
                    italic: false,
                    monospace: false,
                    intrinsic_size: None,
                };
                return taffy.new_leaf_with_context(t_style, ctx).ok();
            }

            // General container element
            let mut taffy_children = Vec::new();
            let has_list_marker = style.display == DisplayMode::ListItem && style.list_disc;
            if has_list_marker {
                let marker_ctx = TaffyCtx {
                    dom_id: node_id,
                    kind: BoxKind::ListMarker("•".to_string()),
                    font_size: style.font_size,
                    line_height: style.line_height,
                    font_weight: 700,
                    italic: false,
                    monospace: false,
                    intrinsic_size: None,
                };
                if let Ok(m) = taffy.new_leaf_with_context(
                    Style {
                        flex_shrink: 0.0,
                        ..Default::default()
                    },
                    marker_ctx,
                ) {
                    taffy_children.push(m);
                }
            }

            let is_block_flow = matches!(
                style.display,
                DisplayMode::Block | DisplayMode::TableCell | DisplayMode::ListItem
            );

            let mut inline_run: Vec<taffy::NodeId> = Vec::new();
            let flush_inline_run = |run: &mut Vec<taffy::NodeId>,
                                    out: &mut Vec<taffy::NodeId>,
                                    taffy: &mut TaffyTree<TaffyCtx>| {
                if run.is_empty() {
                    return;
                }
                if run.len() == 1 {
                    out.push(run.remove(0));
                    return;
                }
                let row_style = Style {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    align_items: Some(AlignItems::Baseline),
                    gap: Size {
                        width: LengthPercentage::Length(0.0),
                        height: LengthPercentage::Length(2.0),
                    },
                    size: Size {
                        width: Dimension::Percent(1.0),
                        height: Dimension::Auto,
                    },
                    ..Default::default()
                };
                if let Ok(wrapper) = taffy.new_with_children(row_style, run) {
                    let ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::Element,
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: style.font_weight,
                        italic: style.italic,
                        monospace: style.monospace,
                        intrinsic_size: None,
                    };
                    let _ = taffy.set_node_context(wrapper, Some(ctx));
                    out.push(wrapper);
                }
                run.clear();
            };

            for &cid in &dom.nodes[node_id].children {
                let is_inline = match &dom.nodes[cid].data {
                    NodeData::Text(_) => true,
                    NodeData::Element(cel) => {
                        cel.tag != "br"
                            && matches!(
                                styles[cid].display,
                                DisplayMode::Inline | DisplayMode::InlineBlock
                            )
                    }
                    NodeData::Document => false,
                };
                if let Some(child_taffy) = build_taffy_node(
                    dom,
                    styles,
                    cid,
                    taffy,
                    image_sizes,
                    form_values,
                    checkbox_states,
                    vw,
                    vh,
                    base_url,
                ) {
                    if is_block_flow && is_inline {
                        inline_run.push(child_taffy);
                    } else {
                        flush_inline_run(&mut inline_run, &mut taffy_children, taffy);

            if has_list_marker && taffy_children.len() > 1 {
                let marker_node = taffy_children.remove(0);
                let col_style = Style {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_size: Size {
                        width: Dimension::Length(0.0),
                        height: Dimension::Auto,
                    },
                    max_size: Size {
                        width: Dimension::Percent(1.0),
                        height: Dimension::Auto,
                    },
                    ..Default::default()
                };
                if let Ok(content_col) = taffy.new_with_children(col_style, &taffy_children) {
                    let col_ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::Element,
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: style.font_weight,
                        italic: style.italic,
                        monospace: style.monospace,
                        intrinsic_size: None,
                    };
                    let _ = taffy.set_node_context(content_col, Some(col_ctx));
                    taffy_children = vec![marker_node, content_col];
                } else {
                    taffy_children.insert(0, marker_node);
                }
            }
                        taffy_children.push(child_taffy);
                    }
                }
            }
            flush_inline_run(&mut inline_run, &mut taffy_children, taffy);

            if has_list_marker && taffy_children.len() > 1 {
                let marker_node = taffy_children.remove(0);
                let col_style = Style {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_size: Size {
                        width: Dimension::Length(0.0),
                        height: Dimension::Auto,
                    },
                    max_size: Size {
                        width: Dimension::Percent(1.0),
                        height: Dimension::Auto,
                    },
                    ..Default::default()
                };
                if let Ok(content_col) = taffy.new_with_children(col_style, &taffy_children) {
                    let col_ctx = TaffyCtx {
                        dom_id: node_id,
                        kind: BoxKind::Element,
                        font_size: style.font_size,
                        line_height: style.line_height,
                        font_weight: style.font_weight,
                        italic: style.italic,
                        monospace: style.monospace,
                        intrinsic_size: None,
                    };
                    let _ = taffy.set_node_context(content_col, Some(col_ctx));
                    taffy_children = vec![marker_node, content_col];
                } else {
                    taffy_children.insert(0, marker_node);
                }
            }

            let t_style = to_taffy_style(style, &el.tag, vw, vh);
            let ctx = TaffyCtx {
                dom_id: node_id,
                kind: BoxKind::Element,
                font_size: style.font_size,
                line_height: style.line_height,
                font_weight: style.font_weight,
                italic: style.italic,
                monospace: style.monospace,
                intrinsic_size: None,
            };
            let node = taffy.new_with_children(t_style, &taffy_children).ok()?;
            let _ = taffy.set_node_context(node, Some(ctx));
            Some(node)
        }
    }
}

fn to_taffy_style(style: &ComputedStyle, tag: &str, vw: f32, vh: f32) -> Style {
    let mut s = Style::default();

    match style.display {
        DisplayMode::None => s.display = Display::None,
        DisplayMode::Flex => {
            s.display = Display::Flex;
            s.flex_direction = match style.flex_direction {
                FlexDir::Row => FlexDirection::Row,
                FlexDir::RowReverse => FlexDirection::RowReverse,
                FlexDir::Column => FlexDirection::Column,
                FlexDir::ColumnReverse => FlexDirection::ColumnReverse,
            };
            s.flex_wrap = match style.flex_wrap {
                FlexWrapMode::NoWrap => FlexWrap::NoWrap,
                FlexWrapMode::Wrap => FlexWrap::Wrap,
            };
            s.justify_content = Some(to_justify(style.justify_content));
            s.align_items = Some(to_align(style.align_items));
        }
        DisplayMode::Grid => {
            s.display = Display::Grid;
            s.grid_template_columns = style
                .grid_template_columns
                .iter()
                .map(|t| match *t {
                    GridTrack::Px(px) => length(px),
                    GridTrack::Fr(f) => fr(f),
                    GridTrack::Percent(p) => percent(p / 100.0),
                    GridTrack::Auto => auto(),
                })
                .collect();
            s.grid_template_rows = style
                .grid_template_rows
                .iter()
                .map(|t| match *t {
                    GridTrack::Px(px) => length(px),
                    GridTrack::Fr(f) => fr(f),
                    GridTrack::Percent(p) => percent(p / 100.0),
                    GridTrack::Auto => auto(),
                })
                .collect();
        }
        DisplayMode::Table => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Column;
            s.size.width = Dimension::Percent(1.0);
        }
        DisplayMode::TableRow => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Row;
            s.size.width = Dimension::Percent(1.0);
        }
        DisplayMode::TableCell => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Column;
            s.flex_grow = 1.0;
            s.flex_basis = Dimension::Length(0.0);
        }
        DisplayMode::ListItem => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Row;
            s.align_items = Some(AlignItems::FlexStart);
            s.gap = Size {
                width: LengthPercentage::Length(6.0),
                height: LengthPercentage::Length(0.0),
            };
        }
        DisplayMode::Block => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Column;
            if tag == "html" || tag == "body" {
                s.size.width = Dimension::Percent(1.0);
            }
        }
        DisplayMode::Inline | DisplayMode::InlineBlock => {
            s.display = Display::Flex;
            s.flex_direction = FlexDirection::Row;
            s.flex_wrap = FlexWrap::Wrap;
            s.align_items = Some(AlignItems::Baseline);
        }
    }

    s.position = match style.position {
        PositionMode::Absolute | PositionMode::Fixed => Position::Absolute,
        _ => Position::Relative,
    };

    if style.position == PositionMode::Fixed {
        s.inset = Rect {
            top: to_lpa_fixed(style.top, style.font_size, vh, vw, vh),
            right: to_lpa_fixed(style.right, style.font_size, vw, vw, vh),
            bottom: to_lpa_fixed(style.bottom, style.font_size, vh, vw, vh),
            left: to_lpa_fixed(style.left, style.font_size, vw, vw, vh),
        };
    } else {
        s.inset = Rect {
            top: to_lpa(style.top, style.font_size, vw, vh),
            right: to_lpa(style.right, style.font_size, vw, vh),
            bottom: to_lpa(style.bottom, style.font_size, vw, vh),
            left: to_lpa(style.left, style.font_size, vw, vh),
        };
    }

    s.size = Size {
        width: to_dim(style.width, style.font_size, vw, vh),
        height: to_dim(style.height, style.font_size, vw, vh),
    };
    if let Some(ar) = style.aspect_ratio {
        s.aspect_ratio = Some(ar);
    }
    if style.width == CssLen::Auto {
        if tag == "html"
            || tag == "body"
            || matches!(style.display, DisplayMode::Table | DisplayMode::TableRow)
        {
            s.size.width = Dimension::Percent(1.0);
        } else if matches!(style.display, DisplayMode::Block | DisplayMode::Flex)
            && style.max_width != CssLen::Auto
        {
            s.size.width = Dimension::Percent(1.0);
        }
    }
    if tag == "img" && style.width == CssLen::Auto && style.align_self.is_none() {
        s.align_self = Some(AlignSelf::FlexStart);
    }
    if style.position == PositionMode::Fixed {
        if let CssLen::Percent(p) = style.width {
            s.size.width = Dimension::Length(vw * (p / 100.0));
        } else if style.width == CssLen::Auto && style.left != CssLen::Auto && style.right != CssLen::Auto {
            s.size.width = Dimension::Length(vw);
        }
        if let CssLen::Percent(p) = style.height {
            s.size.height = Dimension::Length(vh * (p / 100.0));
        } else if style.height == CssLen::Auto && style.top != CssLen::Auto && style.bottom != CssLen::Auto {
            s.size.height = Dimension::Length(vh);
        }
        s.min_size = Size {
            width: to_dim_fixed(style.min_width, style.font_size, vw, vw, vh),
            height: to_dim_fixed(style.min_height, style.font_size, vh, vw, vh),
        };
        s.max_size = Size {
            width: to_dim_fixed(style.max_width, style.font_size, vw, vw, vh),
            height: to_dim_fixed(style.max_height, style.font_size, vh, vw, vh),
        };
    } else {
        s.min_size = Size {
            width: if style.min_width == CssLen::Auto
                && matches!(
                    style.display,
                    DisplayMode::Block
                        | DisplayMode::Flex
                        | DisplayMode::Grid
                        | DisplayMode::TableCell
                        | DisplayMode::ListItem
                        | DisplayMode::Inline
                        | DisplayMode::InlineBlock
                )
            {
                Dimension::Length(0.0)
            } else {
                to_dim(style.min_width, style.font_size, vw, vh)
            },
            height: to_dim(style.min_height, style.font_size, vw, vh),
        };
        s.max_size = Size {
            width: if style.max_width == CssLen::Auto
                && matches!(
                    style.position,
                    PositionMode::Static | PositionMode::Relative
                )
                && matches!(
                    style.display,
                    DisplayMode::Block
                        | DisplayMode::Flex
                        | DisplayMode::Grid
                        | DisplayMode::ListItem
                        | DisplayMode::Inline
                        | DisplayMode::InlineBlock
                )
            {
                Dimension::Percent(1.0)
            } else {
                to_dim(style.max_width, style.font_size, vw, vh)
            },
            height: to_dim(style.max_height, style.font_size, vw, vh),
        };
    }

    if style.grid_column_start.is_some() || style.grid_column_span.is_some() {
        s.grid_column = Line {
            start: style
                .grid_column_start
                .map(|n| GridPlacement::Line(n.into()))
                .unwrap_or(GridPlacement::Auto),
            end: style
                .grid_column_span
                .map(|sp| GridPlacement::Span(sp))
                .unwrap_or(GridPlacement::Auto),
        };
    }
    if style.grid_row_start.is_some() || style.grid_row_span.is_some() {
        s.grid_row = Line {
            start: style
                .grid_row_start
                .map(|n| GridPlacement::Line(n.into()))
                .unwrap_or(GridPlacement::Auto),
            end: style
                .grid_row_span
                .map(|sp| GridPlacement::Span(sp))
                .unwrap_or(GridPlacement::Auto),
        };
    }

    s.margin = Rect {
        top: LengthPercentageAuto::Length(style.margin.top),
        right: if style.margin_auto_right {
            LengthPercentageAuto::Auto
        } else {
            LengthPercentageAuto::Length(style.margin.right)
        },
        bottom: LengthPercentageAuto::Length(style.margin.bottom),
        left: if style.margin_auto_left {
            LengthPercentageAuto::Auto
        } else {
            LengthPercentageAuto::Length(style.margin.left)
        },
    };

    s.padding = Rect {
        top: LengthPercentage::Length(style.padding.top),
        right: LengthPercentage::Length(style.padding.right),
        bottom: LengthPercentage::Length(style.padding.bottom),
        left: LengthPercentage::Length(style.padding.left),
    };

    s.border = Rect {
        top: LengthPercentage::Length(style.border_width.top),
        right: LengthPercentage::Length(style.border_width.right),
        bottom: LengthPercentage::Length(style.border_width.bottom),
        left: LengthPercentage::Length(style.border_width.left),
    };

    if style.row_gap > 0.0 || style.column_gap > 0.0 {
        s.gap = Size {
            width: LengthPercentage::Length(style.column_gap),
            height: LengthPercentage::Length(style.row_gap),
        };
    }

    s.flex_grow = style.flex_grow;
    s.flex_shrink = style.flex_shrink;
    if style.flex_basis != CssLen::Auto {
        s.flex_basis = to_dim(style.flex_basis, style.font_size, vw, vh);
    }
    if let Some(a) = style.align_self {
        s.align_self = match a {
            AlignMode::FlexStart => Some(AlignSelf::FlexStart),
            AlignMode::FlexEnd => Some(AlignSelf::FlexEnd),
            AlignMode::Center => Some(AlignSelf::Center),
            AlignMode::Stretch => Some(AlignSelf::Stretch),
            _ => None,
        };
    }

    s
}

fn to_dim_fixed(len: CssLen, fs: f32, ref_len: f32, vw: f32, vh: f32) -> Dimension {
    match len {
        CssLen::Percent(p) => Dimension::Length(ref_len * (p / 100.0)),
        _ => to_dim(len, fs, vw, vh),
    }
}

fn to_lpa_fixed(len: CssLen, fs: f32, ref_len: f32, vw: f32, vh: f32) -> LengthPercentageAuto {
    match len {
        CssLen::Percent(p) => LengthPercentageAuto::Length(ref_len * (p / 100.0)),
        _ => to_lpa(len, fs, vw, vh),
    }
}

fn to_dim(len: CssLen, fs: f32, vw: f32, vh: f32) -> Dimension {
    match len {
        CssLen::Auto => Dimension::Auto,
        CssLen::Px(v) => Dimension::Length(v),
        CssLen::Percent(p) => Dimension::Percent(p / 100.0),
        CssLen::Em(e) => Dimension::Length(e * fs),
        CssLen::Rem(r) => Dimension::Length(r * 16.0),
        CssLen::Vw(v) => Dimension::Length(vw * (v / 100.0)),
        CssLen::Vh(v) => Dimension::Length(vh * (v / 100.0)),
    }
}

fn to_lpa(len: CssLen, fs: f32, vw: f32, vh: f32) -> LengthPercentageAuto {
    match len {
        CssLen::Auto => LengthPercentageAuto::Auto,
        CssLen::Px(v) => LengthPercentageAuto::Length(v),
        CssLen::Percent(p) => LengthPercentageAuto::Percent(p / 100.0),
        CssLen::Em(e) => LengthPercentageAuto::Length(e * fs),
        CssLen::Rem(r) => LengthPercentageAuto::Length(r * 16.0),
        CssLen::Vw(v) => LengthPercentageAuto::Length(vw * (v / 100.0)),
        CssLen::Vh(v) => LengthPercentageAuto::Length(vh * (v / 100.0)),
    }
}

fn to_justify(a: AlignMode) -> JustifyContent {
    match a {
        AlignMode::FlexStart => JustifyContent::FlexStart,
        AlignMode::FlexEnd => JustifyContent::FlexEnd,
        AlignMode::Center => JustifyContent::Center,
        AlignMode::SpaceBetween => JustifyContent::SpaceBetween,
        AlignMode::SpaceAround => JustifyContent::SpaceAround,
        AlignMode::SpaceEvenly => JustifyContent::SpaceEvenly,
        AlignMode::Stretch => JustifyContent::Stretch,
    }
}

fn to_align(a: AlignMode) -> AlignItems {
    match a {
        AlignMode::FlexStart => AlignItems::FlexStart,
        AlignMode::FlexEnd => AlignItems::FlexEnd,
        AlignMode::Center => AlignItems::Center,
        AlignMode::Stretch => AlignItems::Stretch,
        _ => AlignItems::FlexStart,
    }
}

#[allow(clippy::too_many_arguments)]
fn measure_text(
    font_system: &mut FontSystem,
    text: &str,
    font_size: f32,
    line_height: f32,
    font_weight: u16,
    italic: bool,
    monospace: bool,
    max_width: Option<f32>,
    wrap_mode: Wrap,
) -> Size<f32> {
    let lh = (font_size * line_height).max(font_size + 2.0);
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, lh));
    buffer.set_wrap(font_system, wrap_mode);
    buffer.set_size(font_system, max_width, None);
    let attrs = Attrs::new()
        .family(if monospace {
            Family::Monospace
        } else {
            Family::SansSerif
        })
        .weight(Weight(if font_weight >= 600 { 700 } else { 400 }))
        .style(if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        });
    buffer.set_text(font_system, text, attrs, Shaping::Advanced);
    buffer.shape_until_scroll(font_system, false);

    let mut max_w = 0.0f32;
    let mut total_h = 0.0f32;
    for run in buffer.layout_runs() {
        max_w = max_w.max(run.line_w);
        total_h = total_h.max(run.line_y + lh * 0.35);
    }
    if total_h < lh {
        total_h = lh;
    }
    Size {
        width: max_w.ceil() + 1.0,
        height: total_h.ceil(),
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out == " " {
        String::new()
    } else {
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_layout_boxes(
    taffy: &TaffyTree<TaffyCtx>,
    node: taffy::NodeId,
    styles: &[ComputedStyle],
    vw: f32,
    vh: f32,
    offset_x: f32,
    offset_y: f32,
    parent_fixed: bool,
    out: &mut Vec<LayoutBox>,
    max_y: &mut f32,
) -> usize {
    let layout = taffy.layout(node).unwrap();
    let w = layout.size.width;
    let h = layout.size.height;

    let ctx = taffy.get_node_context(node).cloned().unwrap_or(TaffyCtx {
        dom_id: 0,
        kind: BoxKind::Element,
        font_size: 16.0,
        line_height: 1.4,
        font_weight: 400,
        italic: false,
        monospace: false,
        intrinsic_size: None,
    });

    let is_fixed = parent_fixed
        || styles
            .get(ctx.dom_id)
            .map(|s| s.position == PositionMode::Fixed)
            .unwrap_or(false);

    let (tx, ty) = if let Some(st) = styles.get(ctx.dom_id) {
        if matches!(ctx.kind, BoxKind::Element) {
            (
                st.translate_x.to_px(w, st.font_size, 16.0, vw, vh).unwrap_or(0.0),
                st.translate_y.to_px(h, st.font_size, 16.0, vw, vh).unwrap_or(0.0),
            )
        } else {
            (0.0, 0.0)
        }
    } else {
        (0.0, 0.0)
    };

    let (base_x, base_y) = if let Some(st) = styles.get(ctx.dom_id) {
        if st.position == PositionMode::Fixed && matches!(ctx.kind, BoxKind::Element) {
            let fx = if st.left != CssLen::Auto
                && st.right != CssLen::Auto
                && st.margin_auto_left
                && st.margin_auto_right
            {
                (vw - w) * 0.5
            } else if st.left != CssLen::Auto {
                st.left.to_px(vw, st.font_size, 16.0, vw, vh).unwrap_or(0.0) + st.margin.left
            } else if st.right != CssLen::Auto {
                vw - st.right.to_px(vw, st.font_size, 16.0, vw, vh).unwrap_or(0.0) - st.margin.right - w
            } else {
                offset_x + layout.location.x
            };
            let fy = if st.top != CssLen::Auto {
                st.top.to_px(vh, st.font_size, 16.0, vw, vh).unwrap_or(0.0) + st.margin.top
            } else if st.bottom != CssLen::Auto {
                vh - st.bottom.to_px(vh, st.font_size, 16.0, vw, vh).unwrap_or(0.0) - st.margin.bottom - h
            } else {
                offset_y + layout.location.y
            };
            (fx, fy)
        } else {
            (offset_x + layout.location.x, offset_y + layout.location.y)
        }
    } else {
        (offset_x + layout.location.x, offset_y + layout.location.y)
    };

    let abs_x = base_x + tx;
    let abs_y = base_y + ty;
    *max_y = (*max_y).max(abs_y + h + 24.0);

    let (z_index, visible) = styles
        .get(ctx.dom_id)
        .map(|s| (s.z_index, !s.visibility_hidden && s.opacity > 0.0))
        .unwrap_or((0, true));

    let my_idx = out.len();
    out.push(LayoutBox {
        dom_id: ctx.dom_id,
        rect: LayoutRect {
            x: abs_x,
            y: abs_y,
            width: w,
            height: h,
        },
        kind: ctx.kind,
        is_fixed,
        z_index,
        visible,
        children: Vec::new(),
    });

    let mut child_indices = Vec::new();
    if let Ok(children) = taffy.children(node) {
        for cid in children {
            let cidx = collect_layout_boxes(
                taffy, cid, styles, vw, vh, abs_x, abs_y, is_fixed, out, max_y,
            );
            child_indices.push(cidx);
        }
    }
    out[my_idx].children = child_indices;
    my_idx
}
