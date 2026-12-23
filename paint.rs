use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, Style as FontStyle,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient as SkiaLinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::css::{ComputedStyle, Rgba, TextAlign, TextDecoration};
use crate::dom::NodeId;
use crate::layout::{BoxKind, LayoutBox, LayoutResult};

pub fn decode_image_or_svg(bytes: &[u8], content_type: &str, url: &str) -> Option<Pixmap> {
    let ct_lower = content_type.to_lowercase();
    let url_lower = url.to_lowercase();
    if ct_lower.contains("svg") || url_lower.ends_with(".svg") {
        let xml = std::str::from_utf8(bytes).ok()?;
        return render_svg_to_pixmap(xml, None, None);
    }
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut pixmap = Pixmap::new(w, h)?;
    let data = pixmap.data_mut();
    for (dst, src) in data.chunks_exact_mut(4).zip(img.as_raw().chunks_exact(4)) {
        let a = src[3] as f32 / 255.0;
        dst[0] = (src[0] as f32 * a) as u8;
        dst[1] = (src[1] as f32 * a) as u8;
        dst[2] = (src[2] as f32 * a) as u8;
        dst[3] = src[3];
    }
    Some(pixmap)
}

pub fn render_svg_to_pixmap(xml: &str, target_w: Option<u32>, target_h: Option<u32>) -> Option<Pixmap> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(xml, &opt).ok()?;
    let size = tree.size();
    let w = target_w.unwrap_or(size.width().ceil().max(1.0) as u32).max(1);
    let h = target_h.unwrap_or(size.height().ceil().max(1.0) as u32).max(1);
    let mut pixmap = Pixmap::new(w, h)?;
    let sx = w as f32 / size.width().max(1.0);
    let sy = h as f32 / size.height().max(1.0);
    resvg::render(&tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    Some(pixmap)
}

#[allow(clippy::too_many_arguments)]
pub fn paint_viewport(
    layout: &LayoutResult,
    styles: &[ComputedStyle],
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    images: &mut HashMap<String, Pixmap>,
    canvases: &HashMap<NodeId, Pixmap>,
    media: Option<&crate::media::MediaManager>,
    base_url: &str,
    focus_node: Option<NodeId>,
    viewport_w: u32,
    viewport_h: u32,
    scroll_y: f32,
    zoom: f32,
) -> Pixmap {
    let w = viewport_w.max(1);
    let h = viewport_h.max(1);
    let mut pixmap = Pixmap::new(w, h).unwrap_or_else(|| Pixmap::new(1, 1).unwrap());

    let mut bg = Color::WHITE;
    let mut root_bg_img: Option<String> = None;
    for b in layout.boxes.iter().take(4) {
        if let Some(st) = styles.get(b.dom_id) {
            if st.background_color.a > 0 {
                bg = Color::from_rgba8(
                    st.background_color.r,
                    st.background_color.g,
                    st.background_color.b,
                    255,
                );
            }
            if root_bg_img.is_none() && st.background_image.is_some() {
                root_bg_img = st.background_image.clone();
            }
        }
    }
    pixmap.fill(bg);
    if let Some(bg_url) = root_bg_img {
        let resolved = crate::net::resolve_url(base_url, &bg_url);
        if let Some(bg_pix) = images.get(&resolved) {
            draw_pixmap_scaled(bg_pix, 0.0, 0.0, w as f32, h as f32, &mut pixmap);
        }
    }

    let Some(root_idx) = layout.root_box else {
        return pixmap;
    };

    paint_box_rec(
        &layout.boxes,
        root_idx,
        styles,
        font_system,
        swash_cache,
        images,
        canvases,
        media,
        base_url,
        focus_node,
        scroll_y,
        zoom,
        w as f32,
        h as f32,
        &mut pixmap,
    );

    pixmap
}

#[allow(clippy::too_many_arguments)]
fn paint_box_rec(
    boxes: &[LayoutBox],
    box_idx: usize,
    styles: &[ComputedStyle],
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    images: &mut HashMap<String, Pixmap>,
    canvases: &HashMap<NodeId, Pixmap>,
    media: Option<&crate::media::MediaManager>,
    base_url: &str,
    focus_node: Option<NodeId>,
    scroll_y: f32,
    zoom: f32,
    vp_w: f32,
    vp_h: f32,
    pixmap: &mut Pixmap,
) {
    let b = &boxes[box_idx];
    let style = &styles[b.dom_id];
    if style.visibility_hidden || style.opacity <= 0.0 {
        return;
    }

    let x = b.rect.x * zoom;
    let effective_scroll_y = if b.is_fixed { 0.0 } else { scroll_y };
    let y = (b.rect.y - effective_scroll_y) * zoom;
    let w = b.rect.width * zoom;
    let h = b.rect.height * zoom;
    if (style.overflow == crate::css::OverflowMode::Hidden
        || style.overflow_y == crate::css::OverflowMode::Hidden)
        && (w <= 2.0 || h <= 2.0)
    {
        return;
    }

    // If root/body has a background_image, keep it covering the full viewport even when scrolled
    let drew_root_bg = if box_idx <= 2 && style.background_image.is_some() {
        if let Some(bg_url) = &style.background_image {
            let resolved = crate::net::resolve_url(base_url, bg_url);
            if let Some(bg_pix) = images.get(&resolved) {
                draw_pixmap_scaled(bg_pix, 0.0, 0.0, vp_w, vp_h, pixmap);
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    // Cull offscreen boxes (if leaf or clipped)
    let offscreen = y + h < -40.0 || y > vp_h + 40.0 || x + w < -40.0 || x > vp_w + 40.0;

    if !offscreen && w > 0.5 && h > 0.5 {
        match &b.kind {
            BoxKind::Element => {
                let mut el_style = style.clone();
                if drew_root_bg {
                    el_style.background_image = None;
                    el_style.background_color = Rgba::TRANSPARENT;
                    el_style.background_gradient = None;
                }
                paint_element_box(x, y, w, h, &el_style, zoom, images, base_url, pixmap);
            }
            BoxKind::Text(text) => {
                let display_text = if style.text_transform_upper {
                    text.to_uppercase()
                } else {
                    text.clone()
                };
                paint_text(
                    &display_text,
                    x,
                    y,
                    w,
                    h,
                    style,
                    zoom,
                    font_system,
                    swash_cache,
                    pixmap,
                );
            }
            BoxKind::ListMarker(marker) => {
                paint_text(
                    marker,
                    x,
                    y,
                    w,
                    h,
                    style,
                    zoom,
                    font_system,
                    swash_cache,
                    pixmap,
                );
            }
            BoxKind::Image(url) => {
                paint_element_box(x, y, w, h, style, zoom, images, base_url, pixmap);
                if let Some(img_pix) = images.get(url) {
                    draw_pixmap_scaled(img_pix, x, y, w, h, pixmap);
                } else {
                    // Clean placeholder frame
                    let mut p = Paint::default();
                    p.set_color_rgba8(226, 232, 240, 255);
                    if let Some(r) = Rect::from_xywh(x, y, w, h) {
                        pixmap.fill_rect(r, &p, Transform::identity(), None);
                    }
                }
            }
            BoxKind::InlineSvg(xml) => {
                let tw = w.ceil().max(1.0) as u32;
                let th = h.ceil().max(1.0) as u32;
                let cache_key = format!("__svg_{}_{}x{}", b.dom_id, tw, th);
                if !images.contains_key(&cache_key) {
                    if let Some(svg_pix) = render_svg_to_pixmap(xml, Some(tw), Some(th)) {
                        images.insert(cache_key.clone(), svg_pix);
                    }
                }
                if let Some(svg_pix) = images.get(&cache_key) {
                    draw_pixmap_scaled(svg_pix, x, y, w, h, pixmap);
                }
            }
            BoxKind::Canvas => {
                paint_element_box(x, y, w, h, style, zoom, images, base_url, pixmap);
                if let Some(canvas_pix) = canvases.get(&b.dom_id) {
                    draw_pixmap_scaled(canvas_pix, x, y, w, h, pixmap);
                }
            }
            BoxKind::Iframe(url) => {
                paint_element_box(x, y, w, h, style, zoom, images, base_url, pixmap);
                let key = format!("__iframe_{}", url);
                if let Some(iframe_pix) = images.get(&key) {
                    draw_pixmap_scaled(iframe_pix, x, y, w, h, pixmap);
                } else {
                    let mut txt_st = style.clone();
                    txt_st.color = Rgba::new(100, 116, 139, 255);
                    paint_text(
                        &format!("iframe: {}", url),
                        x + 12.0 * zoom,
                        y + 12.0 * zoom,
                        (w - 24.0 * zoom).max(1.0),
                        h,
                        &txt_st,
                        zoom,
                        font_system,
                        swash_cache,
                        pixmap,
                    );
                }
            }
            BoxKind::Video { src, poster, controls } => {
                let mut v_style = style.clone();
                if v_style.background_color.a == 0 {
                    v_style.background_color = Rgba::new(15, 23, 42, 255);
                }
                paint_element_box(x, y, w, h, &v_style, zoom, images, base_url, pixmap);
                if !poster.is_empty() {
                    if let Some(p_pix) = images.get(poster) {
                        draw_pixmap_scaled(p_pix, x, y, w, h, pixmap);
                    }
                }
                let key = format!("dom_{}", b.dom_id);
                let playing = media.map(|m| m.is_playing(&key)).unwrap_or(false);
                if *controls || poster.is_empty() {
                    let bar_h = (32.0 * zoom).min(h * 0.35).max(20.0);
                    let bar_y = y + h - bar_h;
                    let mut bar_st = ComputedStyle::default();
                    bar_st.background_color = Rgba::new(15, 23, 42, 210);
                    paint_element_box(x, bar_y, w, bar_h, &bar_st, zoom, images, base_url, pixmap);

                    let mut txt_st = style.clone();
                    txt_st.color = Rgba::WHITE;
                    txt_st.font_size = 12.0;
                    let icon = if playing { "⏸" } else { "▶" };
                    if !playing && w > 80.0 && h > 80.0 {
                        let cx = x + w * 0.5;
                        let cy = y + (h - bar_h) * 0.5;
                        let rad = (24.0 * zoom).min(w * 0.15);
                        if let Some(circle) = build_rounded_rect(cx - rad, cy - rad, rad * 2.0, rad * 2.0, [rad; 4]) {
                            let mut cp = Paint::default();
                            cp.set_color_rgba8(15, 23, 42, 200);
                            cp.anti_alias = true;
                            pixmap.fill_path(&circle, &cp, FillRule::Winding, Transform::identity(), None);
                        }
                        let mut play_st = ComputedStyle::default();
                        play_st.color = Rgba::WHITE;
                        play_st.font_size = 20.0;
                        play_st.text_align = TextAlign::Center;
                        paint_text(
                            "▶",
                            cx - rad,
                            cy - 12.0 * zoom,
                            rad * 2.0,
                            rad * 2.0,
                            &play_st,
                            zoom,
                            font_system,
                            swash_cache,
                            pixmap,
                        );
                    }
                    let label = src.rsplit('/').next().unwrap_or("Wideo");
                    paint_text(
                        &format!("{}  {}", icon, if label.is_empty() { "Wideo" } else { label }),
                        x + 10.0 * zoom,
                        bar_y + (bar_h - 14.0 * zoom).max(0.0) * 0.5,
                        (w - 20.0 * zoom).max(1.0),
                        bar_h,
                        &txt_st,
                        zoom,
                        font_system,
                        swash_cache,
                        pixmap,
                    );
                }
            }
            BoxKind::Audio { src, controls } => {
                if *controls {
                    let mut a_style = style.clone();
                    if a_style.background_color.a == 0 {
                        a_style.background_color = Rgba::new(30, 41, 59, 255);
                    }
                    a_style.border_radius = [18.0; 4];
                    paint_element_box(x, y, w, h, &a_style, zoom, images, base_url, pixmap);
                    let key = format!("dom_{}", b.dom_id);
                    let playing = media.map(|m| m.is_playing(&key)).unwrap_or(false);
                    let mut txt_st = style.clone();
                    txt_st.color = Rgba::WHITE;
                    txt_st.font_size = 13.0;
                    let icon = if playing { "⏸" } else { "▶" };
                    let label = src.rsplit('/').next().unwrap_or("Audio");
                    paint_text(
                        &format!("{}  {}", icon, if label.is_empty() { "Audio" } else { label }),
                        x + 14.0 * zoom,
                        y + (h - 16.0 * zoom).max(0.0) * 0.5,
                        (w - 28.0 * zoom).max(1.0),
                        h,
                        &txt_st,
                        zoom,
                        font_system,
                        swash_cache,
                        pixmap,
                    );
                }
            }
            BoxKind::FormSelect { display_text } => {
                let is_focused = focus_node == Some(b.dom_id);
                let mut box_style = style.clone();
                if box_style.background_color.a == 0 {
                    box_style.background_color = Rgba::WHITE;
                }
                if box_style.border_width.top == 0.0 {
                    box_style.border_width = crate::css::Edges {
                        top: 1.0,
                        right: 1.0,
                        bottom: 1.0,
                        left: 1.0,
                    };
                    box_style.border_color = Rgba::new(171, 173, 179, 255);
                }
                if is_focused {
                    box_style.border_color = Rgba::new(51, 153, 255, 255);
                }
                paint_element_box(x, y, w, h, &box_style, zoom, images, base_url, pixmap);
                paint_text(
                    display_text,
                    x + 8.0 * zoom,
                    y + (h - style.font_size * zoom * 1.2).max(0.0) * 0.5,
                    (w - 28.0 * zoom).max(1.0),
                    h,
                    style,
                    zoom,
                    font_system,
                    swash_cache,
                    pixmap,
                );
                paint_text(
                    "▾",
                    x + (w - 18.0 * zoom).max(0.0),
                    y + (h - style.font_size * zoom * 1.2).max(0.0) * 0.5,
                    16.0 * zoom,
                    h,
                    style,
                    zoom,
                    font_system,
                    swash_cache,
                    pixmap,
                );
            }
            BoxKind::FormInput {
                input_type,
                value,
                placeholder,
                checked,
            } => {
                let is_focused = focus_node == Some(b.dom_id);
                if input_type == "checkbox" || input_type == "radio" {
                    paint_checkbox(x, y, w, h, *checked, input_type == "radio", is_focused, pixmap);
                } else {
                    paint_input_box(
                        x,
                        y,
                        w,
                        h,
                        value,
                        placeholder,
                        input_type == "password",
                        is_focused,
                        style,
                        zoom,
                        font_system,
                        swash_cache,
                        pixmap,
                    );
                }
            }
            BoxKind::FormButton(label) => {
                paint_element_box(x, y, w, h, style, zoom, images, base_url, pixmap);
                let mut btn_style = style.clone();
                btn_style.text_align = TextAlign::Center;
                paint_text(
                    label,
                    x + 6.0 * zoom,
                    y + (h - style.font_size * zoom * 1.2).max(0.0) * 0.5,
                    (w - 12.0 * zoom).max(1.0),
                    h,
                    &btn_style,
                    zoom,
                    font_system,
                    swash_cache,
                    pixmap,
                );
            }
        }
    }

    let mut sorted_children = b.children.clone();
    sorted_children.sort_by_key(|&cid| styles.get(boxes[cid].dom_id).map(|s| s.z_index).unwrap_or(0));
    for cid in sorted_children {
        paint_box_rec(
            boxes,
            cid,
            styles,
            font_system,
            swash_cache,
            images,
            canvases,
            media,
            base_url,
            focus_node,
            effective_scroll_y,
            zoom,
            vp_w,
            vp_h,
            pixmap,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_element_box(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    style: &ComputedStyle,
    zoom: f32,
    images: &HashMap<String, Pixmap>,
    base_url: &str,
    pixmap: &mut Pixmap,
) {
    let radii = [
        style.border_radius[0] * zoom,
        style.border_radius[1] * zoom,
        style.border_radius[2] * zoom,
        style.border_radius[3] * zoom,
    ];

    // Box shadow
    if let Some(sh) = style.box_shadow {
        let sx = x + sh.offset_x * zoom;
        let sy = y + sh.offset_y * zoom;
        let alpha = ((sh.color.a as f32) * style.opacity * 0.45) as u8;
        if let Some(path) = build_rounded_rect(sx, sy, w, h, radii) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(sh.color.r, sh.color.g, sh.color.b, alpha);
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    // Backdrop blur (backdrop-filter: blur(...))
    if style.backdrop_blur > 0.5 && style.opacity > 0.05 {
        let rad = ((style.backdrop_blur * style.opacity * zoom).round() as usize).clamp(1, 24);
        apply_backdrop_blur(pixmap, x, y, w, h, rad);
    }

    // Background gradient or solid color
    if let Some(grad) = &style.background_gradient {
        if let Some(path) = build_rounded_rect(x, y, w, h, radii) {
            let stops: Vec<GradientStop> = grad
                .stops
                .iter()
                .map(|(c, pos)| {
                    let a = ((c.a as f32) * style.opacity) as u8;
                    GradientStop::new(*pos, Color::from_rgba8(c.r, c.g, c.b, a))
                })
                .collect();
            let rad = (grad.angle_deg - 90.0).to_radians();
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let dx = rad.cos() * w * 0.5;
            let dy = rad.sin() * h * 0.5;
            if let Some(shader) = SkiaLinearGradient::new(
                Point::from_xy(cx - dx, cy - dy),
                Point::from_xy(cx + dx, cy + dy),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let mut paint = Paint::default();
                paint.shader = shader;
                paint.anti_alias = true;
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    } else if style.background_color.a > 0 && !style.has_mask_image {
        let c = style.background_color;
        let a = ((c.a as f32) * style.opacity) as u8;
        if let Some(path) = build_rounded_rect(x, y, w, h, radii) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, a);
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    if let Some(bg_url) = &style.background_image {
        let resolved = crate::net::resolve_url(base_url, bg_url);
        if let Some(bg_pix) = images.get(&resolved) {
            draw_pixmap_scaled(bg_pix, x, y, w, h, pixmap);
        }
    }

    // Borders
    let bw = style.border_width;
    let max_bw = bw.top.max(bw.right).max(bw.bottom).max(bw.left) * zoom;
    if max_bw > 0.1 && style.border_color.a > 0 {
        let bc = style.border_color;
        let a = ((bc.a as f32) * style.opacity) as u8;
        let mut paint = Paint::default();
        paint.set_color_rgba8(bc.r, bc.g, bc.b, a);
        paint.anti_alias = true;

        if (bw.top - bw.bottom).abs() < 0.1
            && (bw.left - bw.right).abs() < 0.1
            && (bw.top - bw.left).abs() < 0.1
        {
            if let Some(path) = build_rounded_rect(x, y, w, h, radii) {
                let mut stroke = Stroke::default();
                stroke.width = max_bw;
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        } else {
            if bw.top > 0.0 {
                if let Some(r) = Rect::from_xywh(x, y, w, bw.top * zoom) {
                    pixmap.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
            if bw.bottom > 0.0 {
                if let Some(r) = Rect::from_xywh(x, y + h - bw.bottom * zoom, w, bw.bottom * zoom) {
                    pixmap.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
            if bw.left > 0.0 {
                if let Some(r) = Rect::from_xywh(x, y, bw.left * zoom, h) {
                    pixmap.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
            if bw.right > 0.0 {
                if let Some(r) = Rect::from_xywh(x + w - bw.right * zoom, y, bw.right * zoom, h) {
                    pixmap.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    _h: f32,
    style: &ComputedStyle,
    zoom: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
) {
    let fs = (style.font_size * zoom).max(6.0);
    let lh = (fs * style.line_height).max(fs + 2.0);
    let mut buffer = Buffer::new(font_system, Metrics::new(fs, lh));
    buffer.set_wrap(font_system, Wrap::WordOrGlyph);
    buffer.set_size(font_system, Some(w.max(1.0)), None);

    let fam = style
        .font_family
        .as_deref()
        .filter(|name| {
            font_system
                .db()
                .faces()
                .any(|f| f.families.iter().any(|(fnm, _)| fnm.eq_ignore_ascii_case(name)))
        })
        .map(Family::Name)
        .unwrap_or(if style.monospace {
            Family::Monospace
        } else {
            Family::SansSerif
        });
    let snapped_weight = if style.font_weight >= 600 { 700 } else { 400 };
    let attrs = Attrs::new()
        .family(fam)
        .weight(Weight(snapped_weight))
        .style(if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        });

    buffer.set_text(font_system, text, attrs, Shaping::Advanced);
    buffer.shape_until_scroll(font_system, false);

    let c = style.color;
    let alpha = ((c.a as f32) * style.opacity) as u8;
    let cosmic_color = CosmicColor::rgba(c.r, c.g, c.b, alpha);

    let pix_w = pixmap.width() as i32;
    let pix_h = pixmap.height() as i32;

    for run in buffer.layout_runs() {
        let align_offset = match style.text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => ((w - run.line_w) * 0.5).max(0.0),
            TextAlign::Right => (w - run.line_w).max(0.0),
        };

        for glyph in run.glyphs.iter() {
            let physical = glyph.physical((x + align_offset, y), 1.0);
            if let Some(image) = swash_cache.get_image(font_system, physical.cache_key) {
                let gx = physical.x + image.placement.left;
                let gy = physical.y + run.line_y as i32 - image.placement.top;
                let gw = image.placement.width as i32;
                let gh = image.placement.height as i32;

                if gx + gw <= 0 || gx >= pix_w || gy + gh <= 0 || gy >= pix_h {
                    continue;
                }

                let data = pixmap.data_mut();
                match image.content {
                    cosmic_text::SwashContent::Mask => {
                        for row in 0..gh {
                            let py = gy + row;
                            if py < 0 || py >= pix_h {
                                continue;
                            }
                            for col in 0..gw {
                                let px = gx + col;
                                if px < 0 || px >= pix_w {
                                    continue;
                                }
                                let mask_a = image.data[(row * gw + col) as usize];
                                if mask_a == 0 {
                                    continue;
                                }
                                let src_a = (mask_a as f32 / 255.0) * (alpha as f32 / 255.0);
                                let idx = ((py * pix_w + px) * 4) as usize;
                                blend_pixel(data, idx, c.r, c.g, c.b, src_a);
                            }
                        }
                    }
                    cosmic_text::SwashContent::Color => {
                        for row in 0..gh {
                            let py = gy + row;
                            if py < 0 || py >= pix_h {
                                continue;
                            }
                            for col in 0..gw {
                                let px = gx + col;
                                if px < 0 || px >= pix_w {
                                    continue;
                                }
                                let sidx = ((row * gw + col) * 4) as usize;
                                let sr = image.data[sidx];
                                let sg = image.data[sidx + 1];
                                let sb = image.data[sidx + 2];
                                let sa = image.data[sidx + 3] as f32 / 255.0;
                                if sa == 0.0 {
                                    continue;
                                }
                                let idx = ((py * pix_w + px) * 4) as usize;
                                blend_pixel(data, idx, sr, sg, sb, sa);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Underline / line-through
        if style.text_decoration != TextDecoration::None && run.line_w > 0.0 {
            let line_y = match style.text_decoration {
                TextDecoration::Underline => y + run.line_y + 2.0,
                TextDecoration::LineThrough => y + run.line_y - fs * 0.3,
                TextDecoration::None => y,
            };
            let mut paint = Paint::default();
            paint.set_color_rgba8(
                cosmic_color.r(),
                cosmic_color.g(),
                cosmic_color.b(),
                cosmic_color.a(),
            );
            if let Some(r) = Rect::from_xywh(x + align_offset, line_y, run.line_w, (1.2 * zoom).max(1.0)) {
                pixmap.fill_rect(r, &paint, Transform::identity(), None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_input_box(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    value: &str,
    placeholder: &str,
    is_password: bool,
    is_focused: bool,
    style: &ComputedStyle,
    zoom: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
) {
    let mut box_style = style.clone();
    if box_style.background_color.a == 0 {
        box_style.background_color = Rgba::WHITE;
    }
    if is_focused {
        box_style.border_color = Rgba::new(249, 115, 22, 255);
        box_style.border_width = crate::css::Edges {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
    }
    let empty_imgs = HashMap::new();
    paint_element_box(x, y, w, h, &box_style, zoom, &empty_imgs, "", pixmap);

    let (text, is_placeholder) = if value.is_empty() {
        (placeholder.to_string(), true)
    } else if is_password {
        ("•".repeat(value.chars().count()), false)
    } else {
        (value.to_string(), false)
    };

    if !text.is_empty() {
        let mut txt_style = style.clone();
        if is_placeholder {
            txt_style.color = Rgba::new(148, 163, 184, 255);
        }
        paint_text(
            &text,
            x + 10.0 * zoom,
            y + (h - style.font_size * zoom * 1.2).max(0.0) * 0.5,
            (w - 20.0 * zoom).max(1.0),
            h,
            &txt_style,
            zoom,
            font_system,
            swash_cache,
            pixmap,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_checkbox(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    checked: bool,
    is_radio: bool,
    is_focused: bool,
    pixmap: &mut Pixmap,
) {
    let r = if is_radio { w * 0.5 } else { 4.0 };
    if let Some(path) = build_rounded_rect(x, y, w, h, [r; 4]) {
        let mut paint = Paint::default();
        paint.anti_alias = true;
        if checked {
            paint.set_color_rgba8(249, 115, 22, 255);
        } else {
            paint.set_color_rgba8(255, 255, 255, 255);
        }
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);

        let mut border = Paint::default();
        border.anti_alias = true;
        if is_focused {
            border.set_color_rgba8(249, 115, 22, 255);
        } else {
            border.set_color_rgba8(148, 163, 184, 255);
        }
        let mut stroke = Stroke::default();
        stroke.width = 1.5;
        pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
    }
}

fn apply_backdrop_blur(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, radius: usize) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = (x.floor() as i32).clamp(0, pw);
    let y0 = (y.floor() as i32).clamp(0, ph);
    let x1 = ((x + w).ceil() as i32).clamp(0, pw);
    let y1 = ((y + h).ceil() as i32).clamp(0, ph);
    let rw = (x1 - x0) as usize;
    let rh = (y1 - y0) as usize;
    if rw < 2 || rh < 2 || radius == 0 {
        return;
    }
    let r = radius.min(24) as isize;
    let data = pixmap.data_mut();
    let stride = pw as usize;

    // O(W*H) sliding-window horizontal pass
    let mut tmp = vec![0u8; rw * rh * 4];
    for ry in 0..rh {
        let row_base = (y0 as usize + ry) * stride + x0 as usize;
        let out_row = ry * rw;
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;
        let mut sa = 0u32;
        let mut cnt = 0u32;
        let init_end = (r as usize).min(rw - 1);
        for kx in 0..=init_end {
            let idx = (row_base + kx) * 4;
            sr += data[idx] as u32;
            sg += data[idx + 1] as u32;
            sb += data[idx + 2] as u32;
            sa += data[idx + 3] as u32;
            cnt += 1;
        }
        for rx in 0..rw {
            let out_i = (out_row + rx) * 4;
            tmp[out_i] = (sr / cnt) as u8;
            tmp[out_i + 1] = (sg / cnt) as u8;
            tmp[out_i + 2] = (sb / cnt) as u8;
            tmp[out_i + 3] = (sa / cnt) as u8;

            let rem_x = rx as isize - r;
            if rem_x >= 0 {
                let idx = (row_base + rem_x as usize) * 4;
                sr -= data[idx] as u32;
                sg -= data[idx + 1] as u32;
                sb -= data[idx + 2] as u32;
                sa -= data[idx + 3] as u32;
                cnt -= 1;
            }
            let add_x = rx as isize + r + 1;
            if add_x < rw as isize {
                let idx = (row_base + add_x as usize) * 4;
                sr += data[idx] as u32;
                sg += data[idx + 1] as u32;
                sb += data[idx + 2] as u32;
                sa += data[idx + 3] as u32;
                cnt += 1;
            }
        }
    }

    // O(W*H) sliding-window vertical pass
    for rx in 0..rw {
        let mut sr = 0u32;
        let mut sg = 0u32;
        let mut sb = 0u32;
        let mut sa = 0u32;
        let mut cnt = 0u32;
        let init_end = (r as usize).min(rh - 1);
        for ky in 0..=init_end {
            let idx = (ky * rw + rx) * 4;
            sr += tmp[idx] as u32;
            sg += tmp[idx + 1] as u32;
            sb += tmp[idx + 2] as u32;
            sa += tmp[idx + 3] as u32;
            cnt += 1;
        }
        for ry in 0..rh {
            let out_i = ((y0 as usize + ry) * stride + x0 as usize + rx) * 4;
            data[out_i] = (sr / cnt) as u8;
            data[out_i + 1] = (sg / cnt) as u8;
            data[out_i + 2] = (sb / cnt) as u8;
            data[out_i + 3] = (sa / cnt) as u8;

            let rem_y = ry as isize - r;
            if rem_y >= 0 {
                let idx = (rem_y as usize * rw + rx) * 4;
                sr -= tmp[idx] as u32;
                sg -= tmp[idx + 1] as u32;
                sb -= tmp[idx + 2] as u32;
                sa -= tmp[idx + 3] as u32;
                cnt -= 1;
            }
            let add_y = ry as isize + r + 1;
            if add_y < rh as isize {
                let idx = (add_y as usize * rw + rx) * 4;
                sr += tmp[idx] as u32;
                sg += tmp[idx + 1] as u32;
                sb += tmp[idx + 2] as u32;
                sa += tmp[idx + 3] as u32;
                cnt += 1;
            }
        }
    }
}

fn draw_pixmap_scaled(src: &Pixmap, x: f32, y: f32, w: f32, h: f32, dst: &mut Pixmap) {
    let sx = w / src.width().max(1) as f32;
    let sy = h / src.height().max(1) as f32;
    let transform = Transform::from_scale(sx, sy).post_translate(x, y);
    let paint = tiny_skia::PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: tiny_skia::FilterQuality::Bilinear,
    };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
}

#[inline]
fn blend_pixel(data: &mut [u8], idx: usize, sr: u8, sg: u8, sb: u8, sa: f32) {
    let inv_a = 1.0 - sa;
    let dr = data[idx] as f32;
    let dg = data[idx + 1] as f32;
    let db = data[idx + 2] as f32;
    let da = data[idx + 3] as f32;
    data[idx] = (sr as f32 * sa + dr * inv_a).min(255.0) as u8;
    data[idx + 1] = (sg as f32 * sa + dg * inv_a).min(255.0) as u8;
    data[idx + 2] = (sb as f32 * sa + db * inv_a).min(255.0) as u8;
    data[idx + 3] = (255.0 * sa + da * inv_a).min(255.0) as u8;
}

fn build_rounded_rect(x: f32, y: f32, w: f32, h: f32, radii: [f32; 4]) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let max_r = (w * 0.5).min(h * 0.5);
    let tl = radii[0].clamp(0.0, max_r);
    let tr = radii[1].clamp(0.0, max_r);
    let br = radii[2].clamp(0.0, max_r);
    let bl = radii[3].clamp(0.0, max_r);

    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.0 {
        pb.quad_to(x + w, y, x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0.0 {
        pb.quad_to(x + w, y + h, x + w - br, y + h);
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.0 {
        pb.quad_to(x, y + h, x, y + h - bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0.0 {
        pb.quad_to(x, y, x + tl, y);
    }
    pb.close();
    pb.finish()
}
