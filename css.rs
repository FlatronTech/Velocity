use std::collections::HashMap;
use std::sync::OnceLock;

use crate::dom::{DomTree, NodeData, NodeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255, a: 255 };

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Auto,
    Px(f32),
    Percent(f32),
    Em(f32),
    Rem(f32),
    Vw(f32),
    Vh(f32),
}

impl Length {
    pub fn to_px(&self, parent_px: f32, font_size: f32, root_font_size: f32, vw: f32, vh: f32) -> Option<f32> {
        match *self {
            Length::Auto => None,
            Length::Px(v) => Some(v),
            Length::Percent(p) => Some(parent_px * (p / 100.0)),
            Length::Em(e) => Some(e * font_size),
            Length::Rem(r) => Some(r * root_font_size),
            Length::Vw(v) => Some(vw * (v / 100.0)),
            Length::Vh(v) => Some(vh * (v / 100.0)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    pub angle_deg: f32,
    pub stops: Vec<(Rgba, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Block,
    Inline,
    InlineBlock,
    Flex,
    Grid,
    Table,
    TableRow,
    TableCell,
    ListItem,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionMode {
    Static,
    Relative,
    Absolute,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDir {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrapMode {
    NoWrap,
    Wrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignMode {
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridTrack {
    Px(f32),
    Fr(f32),
    Percent(f32),
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDecoration {
    None,
    Underline,
    LineThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorType {
    Default,
    Pointer,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowMode {
    Visible,
    Hidden,
    Scroll,
    Auto,
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: DisplayMode,
    pub position: PositionMode,
    pub box_sizing: BoxSizing,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    pub left: Length,
    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub max_height: Length,
    pub margin: Edges,
    pub margin_auto_left: bool,
    pub margin_auto_right: bool,
    pub padding: Edges,
    pub border_width: Edges,
    pub border_color: Rgba,
    pub border_radius: [f32; 4],
    pub background_color: Rgba,
    pub background_gradient: Option<LinearGradient>,
    pub background_image: Option<String>,
    pub opacity: f32,
    pub box_shadow: Option<BoxShadow>,
    pub backdrop_blur: f32,
    pub z_index: i32,
    pub overflow: OverflowMode,
    pub overflow_y: OverflowMode,
    pub translate_x: Length,
    pub translate_y: Length,

    // Flex
    pub flex_direction: FlexDir,
    pub flex_wrap: FlexWrapMode,
    pub justify_content: AlignMode,
    pub align_items: AlignMode,
    pub align_self: Option<AlignMode>,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Length,
    pub row_gap: f32,
    pub column_gap: f32,

    // Grid
    pub grid_template_columns: Vec<GridTrack>,
    pub grid_template_rows: Vec<GridTrack>,
    pub grid_column_start: Option<i16>,
    pub grid_column_span: Option<u16>,
    pub grid_row_start: Option<i16>,
    pub grid_row_span: Option<u16>,

    // Typography (inherited)
    pub color: Rgba,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub monospace: bool,
    pub font_family: Option<String>,
    pub line_height: f32,
    pub text_align: TextAlign,
    pub text_decoration: TextDecoration,
    pub text_transform_upper: bool,
    pub cursor: CursorType,
    pub visibility_hidden: bool,
    pub has_mask_image: bool,
    pub list_disc: bool,
    pub aspect_ratio: Option<f32>,

    pub vars: HashMap<String, String>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: DisplayMode::Inline,
            position: PositionMode::Static,
            box_sizing: BoxSizing::ContentBox,
            top: Length::Auto,
            right: Length::Auto,
            bottom: Length::Auto,
            left: Length::Auto,
            width: Length::Auto,
            height: Length::Auto,
            min_width: Length::Auto,
            max_width: Length::Auto,
            min_height: Length::Auto,
            max_height: Length::Auto,
            margin: Edges::ZERO,
            margin_auto_left: false,
            margin_auto_right: false,
            padding: Edges::ZERO,
            border_width: Edges::ZERO,
            border_color: Rgba::BLACK,
            border_radius: [0.0; 4],
            background_color: Rgba::TRANSPARENT,
            background_gradient: None,
            background_image: None,
            opacity: 1.0,
            box_shadow: None,
            backdrop_blur: 0.0,
            z_index: 0,
            overflow: OverflowMode::Visible,
            overflow_y: OverflowMode::Visible,
            translate_x: Length::Px(0.0),
            translate_y: Length::Px(0.0),
            flex_direction: FlexDir::Row,
            flex_wrap: FlexWrapMode::NoWrap,
            justify_content: AlignMode::FlexStart,
            align_items: AlignMode::Stretch,
            align_self: None,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            row_gap: 0.0,
            column_gap: 0.0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_column_start: None,
            grid_column_span: None,
            grid_row_start: None,
            grid_row_span: None,
            color: Rgba::new(17, 24, 39, 255),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            monospace: false,
            font_family: None,
            line_height: 1.45,
            text_align: TextAlign::Left,
            text_decoration: TextDecoration::None,
            text_transform_upper: false,
            cursor: CursorType::Default,
            visibility_hidden: false,
            has_mask_image: false,
            list_disc: false,
            aspect_ratio: None,
            vars: HashMap::new(),
        }
    }
}

impl ComputedStyle {
    pub fn inherit_from(parent: &Self) -> Self {
        Self {
            color: parent.color,
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            italic: parent.italic,
            monospace: parent.monospace,
            font_family: parent.font_family.clone(),
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_decoration: parent.text_decoration,
            text_transform_upper: parent.text_transform_upper,
            cursor: parent.cursor,
            visibility_hidden: parent.visibility_hidden,
            list_disc: parent.list_disc,
            vars: parent.vars.clone(),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Declaration {
    pub prop: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub selectors: Vec<String>,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub import_urls: Vec<String>,
    pub font_urls: Vec<String>,
}

impl Stylesheet {
    pub fn parse(css: &str, viewport_w: f32) -> Self {
        let cleaned = strip_comments(css);
        let mut sheet = Stylesheet::default();
        parse_block(&cleaned, viewport_w, &mut sheet);
        sheet
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else {
            let ch = css[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_block(input: &str, viewport_w: f32, sheet: &mut Stylesheet) {
    let mut i = 0;
    let len = input.len();
    while i < len {
        let rest = input[i..].trim_start();
        let skipped = input[i..].len() - rest.len();
        i += skipped;
        if i >= len {
            break;
        }

        if rest.starts_with('@') {
            if let Some(semi_or_brace) = find_at_rule_delimiter(rest) {
                let header = rest[..semi_or_brace].trim();
                let delim = rest.as_bytes()[semi_or_brace];
                if delim == b';' {
                    if let Some(url) = parse_import_url(header) {
                        sheet.import_urls.push(url);
                    }
                    i += semi_or_brace + 1;
                } else {
                    let body_start = i + semi_or_brace + 1;
                    if let Some(body_end) = find_matching_brace(input, body_start) {
                        let body = &input[body_start..body_end];
                        let header_lower = header.to_lowercase();
                        if (header_lower.starts_with("@media") && eval_media_query(&header_lower, viewport_w))
                            || header_lower.starts_with("@supports")
                            || header_lower.starts_with("@layer")
                        {
                            parse_block(body, viewport_w, sheet);
                        } else if header_lower.starts_with("@font-face") {
                            let decls = parse_declarations(body);
                            let unicode_ok = decls.iter().find(|d| d.prop == "unicode-range").map(|d| {
                                let v = d.value.to_uppercase();
                                v.contains("U+0000") || v.contains("U+0020") || v.contains("U+0-") || v.contains("U+20-")
                            }).unwrap_or(true);
                            if unicode_ok {
                                for decl in decls {
                                    if decl.prop == "src" {
                                        let mut rest = decl.value.as_str();
                                        while let Some(pos) = rest.find("url(") {
                                            let after = &rest[pos + 4..];
                                            if let Some(end) = after.find(')') {
                                                let u = after[..end].trim().trim_matches(|c| c == '"' || c == '\'');
                                                if !u.is_empty() && !sheet.font_urls.contains(&u.to_string()) {
                                                    sheet.font_urls.push(u.to_string());
                                                }
                                                rest = &after[end + 1..];
                                            } else {
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        i = body_end + 1;
                    } else {
                        break;
                    }
                }
            } else {
                break;
            }
            continue;
        }

        if let Some(brace_pos) = rest.find('{') {
            let sel_str = rest[..brace_pos].trim();
            let body_start = i + brace_pos + 1;
            if let Some(body_end) = find_matching_brace(input, body_start) {
                let body = &input[body_start..body_end];
                if !sel_str.is_empty() {
                    let selectors = split_selectors(sel_str);
                    let declarations = parse_declarations(body);
                    if !selectors.is_empty() && !declarations.is_empty() {
                        sheet.rules.push(Rule {
                            selectors,
                            declarations,
                        });
                    }
                }
                i = body_end + 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
}

fn find_at_rule_delimiter(s: &str) -> Option<usize> {
    let mut in_quote: Option<u8> = None;
    for (idx, b) in s.bytes().enumerate() {
        match in_quote {
            Some(q) if b == q => in_quote = None,
            Some(_) => {}
            None => {
                if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'{' || b == b';' {
                    return Some(idx);
                }
            }
        }
    }
    None
}

fn find_matching_brace(s: &str, start_after_open: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    for (offset, b) in s[start_after_open..].bytes().enumerate() {
        match in_quote {
            Some(q) if b == q => in_quote = None,
            Some(_) => {}
            None => {
                if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        return Some(start_after_open + offset);
                    }
                }
            }
        }
    }
    None
}

fn parse_import_url(header: &str) -> Option<String> {
    let lower = header.to_lowercase();
    if !lower.starts_with("@import") {
        return None;
    }
    let rest = header["@import".len()..].trim();
    if let Some(inner) = rest.strip_prefix("url(").and_then(|s| s.strip_suffix(')')) {
        return Some(inner.trim().trim_matches(|c| c == '"' || c == '\'').to_string());
    }
    Some(rest.trim_matches(|c| c == '"' || c == '\'').to_string())
}

fn eval_media_query(query: &str, viewport_w: f32) -> bool {
    if query.contains("print") && !query.contains("screen") {
        return false;
    }
    if let Some(pos) = query.find("min-width:") {
        let after = &query[pos + "min-width:".len()..];
        if let Some(px) = extract_first_px(after) {
            if viewport_w < px {
                return false;
            }
        }
    }
    if let Some(pos) = query.find("max-width:") {
        let after = &query[pos + "max-width:".len()..];
        if let Some(px) = extract_first_px(after) {
            if viewport_w > px {
                return false;
            }
        }
    }
    true
}

fn extract_first_px(s: &str) -> Option<f32> {
    let s = s.trim();
    let end = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    s[..end].parse::<f32>().ok()
}

fn split_selectors(sel: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    for ch in sel.chars() {
        match ch {
            '(' => {
                paren_depth += 1;
                current.push(ch);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                current.push(ch);
            }
            '[' => {
                bracket_depth += 1;
                current.push(ch);
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if paren_depth == 0 && bracket_depth == 0 => {
                let t = current.trim().to_string();
                if !t.is_empty() {
                    out.push(t);
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let t = current.trim().to_string();
    if !t.is_empty() {
        out.push(t);
    }
    out
}

pub fn parse_declarations(body: &str) -> Vec<Declaration> {
    let mut decls = Vec::new();
    let mut current = String::new();
    let mut paren_depth = 0usize;
    let mut in_quote: Option<char> = None;

    for ch in body.chars() {
        match in_quote {
            Some(q) if ch == q => {
                in_quote = None;
                current.push(ch);
            }
            Some(_) => current.push(ch),
            None => {
                if ch == '"' || ch == '\'' {
                    in_quote = Some(ch);
                    current.push(ch);
                } else if ch == '(' {
                    paren_depth += 1;
                    current.push(ch);
                } else if ch == ')' {
                    paren_depth = paren_depth.saturating_sub(1);
                    current.push(ch);
                } else if ch == ';' && paren_depth == 0 {
                    if let Some(d) = parse_single_decl(&current) {
                        decls.push(d);
                    }
                    current.clear();
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if let Some(d) = parse_single_decl(&current) {
        decls.push(d);
    }
    decls
}

fn parse_single_decl(raw: &str) -> Option<Declaration> {
    let (prop, val) = raw.split_once(':')?;
    let prop = prop.trim();
    let prop_name = if prop.starts_with("--") {
        prop.to_string()
    } else {
        prop.to_lowercase()
    };
    let mut val_str = val.trim().to_string();
    let mut important = false;
    if let Some(idx) = val_str.to_lowercase().rfind("!important") {
        important = true;
        val_str = val_str[..idx].trim().to_string();
    }
    if prop_name.is_empty() || val_str.is_empty() {
        return None;
    }
    Some(Declaration {
        prop: prop_name,
        value: val_str,
        important,
    })
}

static UA_SHEET: OnceLock<Stylesheet> = OnceLock::new();

pub fn compute_styles(
    dom: &DomTree,
    stylesheets: &[Stylesheet],
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<ComputedStyle> {
    let mut styles = vec![ComputedStyle::default(); dom.nodes.len()];
    let ua_sheet = UA_SHEET.get_or_init(|| Stylesheet::parse(UA_CSS, 1280.0));

    compute_node_style(
        dom,
        dom.root,
        None,
        ua_sheet,
        stylesheets,
        hover_node,
        focus_node,
        16.0,
        viewport_w,
        viewport_h,
        &mut styles,
    );
    styles
}

#[allow(clippy::too_many_arguments)]
fn compute_node_style(
    dom: &DomTree,
    node_id: NodeId,
    parent_style: Option<&ComputedStyle>,
    ua_sheet: &Stylesheet,
    author_sheets: &[Stylesheet],
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
    root_font_size: f32,
    viewport_w: f32,
    viewport_h: f32,
    out: &mut [ComputedStyle],
) {
    let mut style = match parent_style {
        Some(p) => ComputedStyle::inherit_from(p),
        None => ComputedStyle::default(),
    };

    if let NodeData::Element(el) = &dom.nodes[node_id].data {
        let mut matched: Vec<(u32, usize, &Declaration)> = Vec::new();
        let mut order = 0usize;

        for rule in &ua_sheet.rules {
            for sel in &rule.selectors {
                if matches_selector(dom, node_id, sel, hover_node, focus_node) {
                    let spec = selector_specificity(sel);
                    for decl in &rule.declarations {
                        matched.push((spec, order, decl));
                        order += 1;
                    }
                }
            }
        }

        for sheet in author_sheets {
            for rule in &sheet.rules {
                for sel in &rule.selectors {
                    if matches_selector(dom, node_id, sel, hover_node, focus_node) {
                        let spec = selector_specificity(sel) + 0x0001_0000;
                        for decl in &rule.declarations {
                            matched.push((spec, order, decl));
                            order += 1;
                        }
                    }
                }
            }
        }

        let inline_decls = if !el.inline_style.is_empty() {
            parse_declarations(&el.inline_style)
        } else {
            Vec::new()
        };
        for decl in &inline_decls {
            matched.push((0x0100_0000, order, decl));
            order += 1;
        }

        matched.sort_by_key(|(spec, ord, decl)| {
            let imp = if decl.important { 1u8 } else { 0u8 };
            (imp, *spec, *ord)
        });

        // First pass: collect CSS variables
        for (_, _, decl) in &matched {
            if decl.prop.starts_with("--") {
                style.vars.insert(decl.prop.clone(), decl.value.clone());
            }
        }

        // Second pass: apply declarations
        let parent_fs = parent_style.map(|p| p.font_size).unwrap_or(16.0);
        for (_, _, decl) in &matched {
            if !decl.prop.starts_with("--") {
                let resolved_val = resolve_vars(&decl.value, &style.vars);
                apply_declaration(
                    &mut style,
                    &decl.prop,
                    &resolved_val,
                    parent_fs,
                    root_font_size,
                    viewport_w,
                    viewport_h,
                );
            }
        }

        // HTML presentational attributes fallback
        if let Some(w) = el.attrs.get("width") {
            if style.width == Length::Auto {
                if let Some(len) = parse_length(w) {
                    style.width = len;
                } else if let Ok(px) = w.trim().parse::<f32>() {
                    style.width = Length::Px(px);
                }
            }
        }
        if let Some(h) = el.attrs.get("height") {
            if style.height == Length::Auto {
                if let Some(len) = parse_length(h) {
                    style.height = len;
                } else if let Ok(px) = h.trim().parse::<f32>() {
                    style.height = Length::Px(px);
                }
            }
        }
        if let Some(bg) = el.attrs.get("bgcolor") {
            if let Some(c) = parse_color(bg) {
                style.background_color = c;
            }
        }
    }

    let next_root_fs = if let NodeData::Element(el) = &dom.nodes[node_id].data {
        if el.tag == "html" {
            style.font_size
        } else {
            root_font_size
        }
    } else {
        root_font_size
    };

    out[node_id] = style;
    let children = dom.nodes[node_id].children.clone();
    for cid in children {
        let parent_ref = out[node_id].clone();
        compute_node_style(
            dom,
            cid,
            Some(&parent_ref),
            ua_sheet,
            author_sheets,
            hover_node,
            focus_node,
            next_root_fs,
            viewport_w,
            viewport_h,
            out,
        );
    }
}

fn resolve_vars(val: &str, vars: &HashMap<String, String>) -> String {
    if !val.contains("var(") {
        return val.to_string();
    }
    let mut out = val.to_string();
    for _ in 0..5 {
        if let Some(start) = out.find("var(") {
            if let Some(end) = find_matching_paren(&out, start + 4) {
                let inner = &out[start + 4..end];
                let (name, fallback) = match inner.split_once(',') {
                    Some((n, fb)) => (n.trim(), Some(fb.trim())),
                    None => (inner.trim(), None),
                };
                let replacement = vars
                    .get(name)
                    .map(|s| s.as_str())
                    .or(fallback)
                    .unwrap_or("");
                out = format!("{}{}{}", &out[..start], replacement, &out[end + 1..]);
            } else {
                break;
            }
        } else {
            break;
        }
    }
    out
}

fn find_matching_paren(s: &str, start_after_open: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (off, ch) in s[start_after_open..].char_indices() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                return Some(start_after_open + off);
            }
        }
    }
    None
}

fn selector_specificity(sel: &str) -> u32 {
    let mut ids = 0u32;
    let mut classes = 0u32;
    let mut tags = 0u32;
    for token in sel.split_whitespace() {
        if token == ">" || token == "+" || token == "~" || token == "*" {
            continue;
        }
        let mut i = 0;
        let bytes = token.as_bytes();
        while i < bytes.len() {
            match bytes[i] {
                b'#' => {
                    ids += 1;
                    i += 1;
                    while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                        i += 1;
                    }
                }
                b'.' | b':' => {
                    classes += 1;
                    i += 1;
                    while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                        i += 1;
                    }
                }
                b'[' => {
                    classes += 1;
                    while i < bytes.len() && bytes[i] != b']' {
                        i += 1;
                    }
                    i += 1;
                }
                _ => {
                    tags += 1;
                    while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                        i += 1;
                    }
                }
            }
        }
    }
    (ids.min(255) << 16) | (classes.min(255) << 8) | tags.min(255)
}

fn matches_selector(
    dom: &DomTree,
    node_id: NodeId,
    selector: &str,
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
) -> bool {
    let parts = tokenize_complex_selector(selector);
    if parts.is_empty() {
        return false;
    }
    let last = &parts[parts.len() - 1];
    if !matches_compound(dom, node_id, &last.1, hover_node, focus_node) {
        return false;
    }
    if parts.len() == 1 {
        return true;
    }
    match_complex_rec(dom, node_id, &parts, parts.len() - 1, hover_node, focus_node)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    None,
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

fn tokenize_complex_selector(sel: &str) -> Vec<(Combinator, String)> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut next_comb = Combinator::None;
    let mut bracket = 0usize;
    let mut paren = 0usize;

    let chars: Vec<char> = sel.trim().chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' {
            bracket += 1;
            cur.push(c);
        } else if c == ']' {
            bracket = bracket.saturating_sub(1);
            cur.push(c);
        } else if c == '(' {
            paren += 1;
            cur.push(c);
        } else if c == ')' {
            paren = paren.saturating_sub(1);
            cur.push(c);
        } else if bracket == 0 && paren == 0 && (c.is_whitespace() || c == '>' || c == '+' || c == '~') {
            if !cur.is_empty() {
                tokens.push((next_comb, cur.clone()));
                cur.clear();
                next_comb = Combinator::Descendant;
            }
            if c == '>' {
                next_comb = Combinator::Child;
            } else if c == '+' {
                next_comb = Combinator::AdjacentSibling;
            } else if c == '~' {
                next_comb = Combinator::GeneralSibling;
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if !cur.is_empty() {
        tokens.push((next_comb, cur));
    }
    tokens
}

fn match_complex_rec(
    dom: &DomTree,
    node_id: NodeId,
    parts: &[(Combinator, String)],
    idx: usize,
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
) -> bool {
    if idx == 0 {
        return true;
    }
    let comb = parts[idx].0;
    let target_sel = &parts[idx - 1].1;
    match comb {
        Combinator::Child => {
            if let Some(p) = dom.nodes[node_id].parent {
                if matches_compound(dom, p, target_sel, hover_node, focus_node) {
                    return match_complex_rec(dom, p, parts, idx - 1, hover_node, focus_node);
                }
            }
            false
        }
        Combinator::Descendant => {
            let mut cur = dom.nodes[node_id].parent;
            while let Some(p) = cur {
                if matches_compound(dom, p, target_sel, hover_node, focus_node)
                    && match_complex_rec(dom, p, parts, idx - 1, hover_node, focus_node)
                {
                    return true;
                }
                cur = dom.nodes[p].parent;
            }
            false
        }
        Combinator::AdjacentSibling => {
            if let Some(prev) = prev_element_sibling(dom, node_id) {
                if matches_compound(dom, prev, target_sel, hover_node, focus_node) {
                    return match_complex_rec(dom, prev, parts, idx - 1, hover_node, focus_node);
                }
            }
            false
        }
        Combinator::GeneralSibling => {
            let mut cur = prev_element_sibling(dom, node_id);
            while let Some(prev) = cur {
                if matches_compound(dom, prev, target_sel, hover_node, focus_node)
                    && match_complex_rec(dom, prev, parts, idx - 1, hover_node, focus_node)
                {
                    return true;
                }
                cur = prev_element_sibling(dom, prev);
            }
            false
        }
        Combinator::None => true,
    }
}

fn prev_element_sibling(dom: &DomTree, node_id: NodeId) -> Option<NodeId> {
    let parent = dom.nodes[node_id].parent?;
    let siblings = &dom.nodes[parent].children;
    let pos = siblings.iter().position(|&id| id == node_id)?;
    for &sib in siblings[..pos].iter().rev() {
        if matches!(dom.nodes[sib].data, NodeData::Element(_)) {
            return Some(sib);
        }
    }
    None
}

fn matches_compound(
    dom: &DomTree,
    node_id: NodeId,
    compound: &str,
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
) -> bool {
    let el = match &dom.nodes[node_id].data {
        NodeData::Element(e) => e,
        _ => return false,
    };
    if compound == "*" {
        return true;
    }

    let chars: Vec<char> = compound.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                i += 1;
            }
            '#' => {
                i += 1;
                let start = i;
                while i < chars.len() && !matches!(chars[i], '.' | '#' | '[' | ':') {
                    i += 1;
                }
                let id_name: String = chars[start..i].iter().collect();
                if el.id.as_deref() != Some(id_name.as_str()) {
                    return false;
                }
            }
            '.' => {
                i += 1;
                let start = i;
                while i < chars.len() && !matches!(chars[i], '.' | '#' | '[' | ':') {
                    i += 1;
                }
                let cls: String = chars[start..i].iter().collect();
                if !el.classes.iter().any(|c| c == &cls) {
                    return false;
                }
            }
            '[' => {
                i += 1;
                let start = i;
                while i < chars.len() && chars[i] != ']' {
                    i += 1;
                }
                let attr_expr: String = chars[start..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
                if !match_attr(el, &attr_expr) {
                    return false;
                }
            }
            ':' => {
                i += 1;
                if i < chars.len() && chars[i] == ':' {
                    // Pseudo-elements (::before, ::after, etc.) not matched as element itself
                    return false;
                }
                let start = i;
                let mut paren = 0usize;
                while i < chars.len() {
                    if chars[i] == '(' {
                        paren += 1;
                    } else if chars[i] == ')' {
                        paren = paren.saturating_sub(1);
                        i += 1;
                        if paren == 0 {
                            break;
                        }
                        continue;
                    } else if paren == 0 && matches!(chars[i], '.' | '#' | '[' | ':') {
                        break;
                    }
                    i += 1;
                }
                let pseudo: String = chars[start..i].iter().collect();
                if !match_pseudo(dom, node_id, &pseudo, hover_node, focus_node) {
                    return false;
                }
            }
            _ => {
                let start = i;
                while i < chars.len() && !matches!(chars[i], '.' | '#' | '[' | ':') {
                    i += 1;
                }
                let tag: String = chars[start..i].iter().collect();
                if el.tag != tag.to_lowercase() {
                    return false;
                }
            }
        }
    }
    true
}

fn match_attr(el: &crate::dom::ElementData, expr: &str) -> bool {
    let expr = expr.trim();
    if let Some((k, v)) = expr.split_once("*=") {
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        return el.attrs.get(&k.trim().to_lowercase()).map(|a| a.contains(val)).unwrap_or(false);
    }
    if let Some((k, v)) = expr.split_once("^=") {
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        return el.attrs.get(&k.trim().to_lowercase()).map(|a| a.starts_with(val)).unwrap_or(false);
    }
    if let Some((k, v)) = expr.split_once("$=") {
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        return el.attrs.get(&k.trim().to_lowercase()).map(|a| a.ends_with(val)).unwrap_or(false);
    }
    if let Some((k, v)) = expr.split_once("~=") {
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        return el
            .attrs
            .get(&k.trim().to_lowercase())
            .map(|a| a.split_whitespace().any(|w| w == val))
            .unwrap_or(false);
    }
    if let Some((k, v)) = expr.split_once('=') {
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        return el.attrs.get(&k.trim().to_lowercase()).map(|a| a == val).unwrap_or(false);
    }
    el.attrs.contains_key(&expr.to_lowercase())
}

fn match_pseudo(
    dom: &DomTree,
    node_id: NodeId,
    pseudo: &str,
    hover_node: Option<NodeId>,
    focus_node: Option<NodeId>,
) -> bool {
    let p = pseudo.to_lowercase();
    if p == "hover" {
        return is_self_or_ancestor(dom, hover_node, node_id);
    }
    if p == "focus" {
        return focus_node == Some(node_id);
    }
    if p == "root" {
        return dom.element(node_id).map(|e| e.tag == "html").unwrap_or(false);
    }
    if p == "link" {
        return dom
            .element(node_id)
            .map(|e| e.tag == "a" && e.attrs.contains_key("href"))
            .unwrap_or(false);
    }
    if p == "first-child" || p == "last-child" || p.starts_with("nth-child(") {
        if let Some(parent) = dom.nodes[node_id].parent {
            let elem_siblings: Vec<NodeId> = dom.nodes[parent]
                .children
                .iter()
                .copied()
                .filter(|&id| matches!(dom.nodes[id].data, NodeData::Element(_)))
                .collect();
            if let Some(idx) = elem_siblings.iter().position(|&id| id == node_id) {
                if p == "first-child" {
                    return idx == 0;
                }
                if p == "last-child" {
                    return idx + 1 == elem_siblings.len();
                }
                if let Some(inner) = p.strip_prefix("nth-child(").and_then(|s| s.strip_suffix(')')) {
                    let arg = inner.trim();
                    let one_based = idx + 1;
                    if arg == "odd" {
                        return one_based % 2 == 1;
                    }
                    if arg == "even" {
                        return one_based % 2 == 0;
                    }
                    if let Ok(n) = arg.parse::<usize>() {
                        return one_based == n;
                    }
                }
            }
        }
        return false;
    }
    if let Some(inner) = p.strip_prefix("not(").and_then(|s| s.strip_suffix(')')) {
        return !matches_compound(dom, node_id, inner.trim(), hover_node, focus_node);
    }
    false
}

fn is_self_or_ancestor(dom: &DomTree, mut child: Option<NodeId>, target: NodeId) -> bool {
    while let Some(c) = child {
        if c == target {
            return true;
        }
        child = dom.nodes[c].parent;
    }
    false
}

fn apply_declaration(
    style: &mut ComputedStyle,
    prop: &str,
    val: &str,
    parent_fs: f32,
    root_fs: f32,
    vw: f32,
    vh: f32,
) {
    let v_lower = val.trim().to_lowercase();
    match prop {
        "display" => {
            style.display = match v_lower.as_str() {
                "block" => DisplayMode::Block,
                "inline" => DisplayMode::Inline,
                "inline-block" => DisplayMode::InlineBlock,
                "flex" | "inline-flex" => DisplayMode::Flex,
                "grid" | "inline-grid" => DisplayMode::Grid,
                "table" => DisplayMode::Table,
                "table-row" => DisplayMode::TableRow,
                "table-cell" => DisplayMode::TableCell,
                "list-item" => DisplayMode::ListItem,
                "none" => DisplayMode::None,
                _ => style.display,
            };
        }
        "position" => {
            style.position = match v_lower.as_str() {
                "relative" => PositionMode::Relative,
                "absolute" => PositionMode::Absolute,
                "fixed" => PositionMode::Fixed,
                _ => PositionMode::Static,
            };
        }
        "box-sizing" => {
            style.box_sizing = if v_lower == "border-box" {
                BoxSizing::BorderBox
            } else {
                BoxSizing::ContentBox
            };
        }
        "top" => {
            if let Some(l) = parse_length(&v_lower) {
                style.top = l;
            }
        }
        "right" => {
            if let Some(l) = parse_length(&v_lower) {
                style.right = l;
            }
        }
        "bottom" => {
            if let Some(l) = parse_length(&v_lower) {
                style.bottom = l;
            }
        }
        "left" => {
            if let Some(l) = parse_length(&v_lower) {
                style.left = l;
            }
        }
        "width" => {
            if let Some(l) = parse_length(&v_lower) {
                style.width = l;
            }
        }
        "height" => {
            if let Some(l) = parse_length(&v_lower) {
                style.height = l;
            }
        }
        "min-width" => {
            if let Some(l) = parse_length(&v_lower) {
                style.min_width = l;
            }
        }
        "max-width" => {
            if v_lower == "none" {
                style.max_width = Length::Auto;
            } else if let Some(l) = parse_length(&v_lower) {
                style.max_width = l;
            }
        }
        "min-height" => {
            if let Some(l) = parse_length(&v_lower) {
                style.min_height = l;
            }
        }
        "max-height" => {
            if v_lower == "none" {
                style.max_height = Length::Auto;
            } else if let Some(l) = parse_length(&v_lower) {
                style.max_height = l;
            }
        }
        "margin" => {
            let parts: Vec<&str> = v_lower.split_whitespace().collect();
            let resolved = |s: &str| {
                if s == "auto" {
                    0.0
                } else {
                    parse_length(s)
                        .and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh))
                        .unwrap_or(0.0)
                }
            };
            match parts.len() {
                1 => {
                    let x = resolved(parts[0]);
                    style.margin = Edges { top: x, right: x, bottom: x, left: x };
                    style.margin_auto_left = parts[0] == "auto";
                    style.margin_auto_right = parts[0] == "auto";
                }
                2 => {
                    let tb = resolved(parts[0]);
                    let lr = resolved(parts[1]);
                    style.margin = Edges { top: tb, right: lr, bottom: tb, left: lr };
                    style.margin_auto_left = parts[1] == "auto";
                    style.margin_auto_right = parts[1] == "auto";
                }
                3 => {
                    style.margin = Edges {
                        top: resolved(parts[0]),
                        right: resolved(parts[1]),
                        bottom: resolved(parts[2]),
                        left: resolved(parts[1]),
                    };
                    style.margin_auto_left = parts[1] == "auto";
                    style.margin_auto_right = parts[1] == "auto";
                }
                4.. => {
                    style.margin = Edges {
                        top: resolved(parts[0]),
                        right: resolved(parts[1]),
                        bottom: resolved(parts[2]),
                        left: resolved(parts[3]),
                    };
                    style.margin_auto_right = parts[1] == "auto";
                    style.margin_auto_left = parts[3] == "auto";
                }
                _ => {}
            }
        }
        "margin-top" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.top = px;
            }
        }
        "margin-right" => {
            style.margin_auto_right = v_lower == "auto";
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.right = px;
            }
        }
        "margin-bottom" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.bottom = px;
            }
        }
        "inset" => {
            if let Some(l) = parse_length(&v_lower) {
                style.top = l;
                style.right = l;
                style.bottom = l;
                style.left = l;
            }
        }
        "margin-inline" => {
            style.margin_auto_left = v_lower == "auto";
            style.margin_auto_right = v_lower == "auto";
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.left = px;
                style.margin.right = px;
            }
        }
        "margin-block" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.top = px;
                style.margin.bottom = px;
            }
        }
        "padding-inline" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.left = px;
                style.padding.right = px;
            }
        }
        "padding-block" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.top = px;
                style.padding.bottom = px;
            }
        }
        "margin-left" => {
            style.margin_auto_left = v_lower == "auto";
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.left = px;
            }
        }
        "inset-inline" => {
            if let Some(l) = parse_length(&v_lower) {
                style.left = l;
                style.right = l;
            }
        }
        "inset-block" => {
            if let Some(l) = parse_length(&v_lower) {
                style.top = l;
                style.bottom = l;
            }
        }
        "margin-inline-start" => {
            style.margin_auto_left = v_lower == "auto";
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.left = px;
            }
        }
        "margin-inline-end" => {
            style.margin_auto_right = v_lower == "auto";
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.margin.right = px;
            }
        }
        "padding-inline-start" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.left = px;
            }
        }
        "padding-inline-end" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.right = px;
            }
        }
        "aspect-ratio" => {
            if let Some((a, b)) = v_lower.split_once('/') {
                if let (Ok(w), Ok(h)) = (a.trim().parse::<f32>(), b.trim().parse::<f32>()) {
                    if h > 0.0 && w > 0.0 {
                        style.aspect_ratio = Some(w / h);
                    }
                }
            } else if let Ok(r) = v_lower.parse::<f32>() {
                if r > 0.0 {
                    style.aspect_ratio = Some(r);
                }
            }
        }
        "padding" => {
            style.padding = parse_edges(&v_lower, style.font_size, root_fs, vw, vh);
        }
        "padding-top" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.top = px;
            }
        }
        "padding-right" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.right = px;
            }
        }
        "padding-bottom" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.bottom = px;
            }
        }
        "padding-left" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.padding.left = px;
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            if v_lower == "none" || v_lower == "0" {
                match prop {
                    "border" => style.border_width = Edges::ZERO,
                    "border-top" => style.border_width.top = 0.0,
                    "border-right" => style.border_width.right = 0.0,
                    "border-bottom" => style.border_width.bottom = 0.0,
                    "border-left" => style.border_width.left = 0.0,
                    _ => {}
                }
            } else {
                let mut w = 1.0;
                for tok in v_lower.split_whitespace() {
                    if let Some(px) = parse_length(tok).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                        w = px;
                    } else if let Some(c) = parse_color(tok) {
                        style.border_color = c;
                    }
                }
                if !v_lower.contains("none") {
                    match prop {
                        "border" => style.border_width = Edges { top: w, right: w, bottom: w, left: w },
                        "border-top" => style.border_width.top = w,
                        "border-right" => style.border_width.right = w,
                        "border-bottom" => style.border_width.bottom = w,
                        "border-left" => style.border_width.left = w,
                        _ => {}
                    }
                }
            }
        }
        "border-color" => {
            if let Some(c) = parse_color(&v_lower) {
                style.border_color = c;
            }
        }
        "border-width" => {
            style.border_width = parse_edges(&v_lower, style.font_size, root_fs, vw, vh);
        }
        "border-radius" => {
            let parts: Vec<&str> = v_lower.split_whitespace().collect();
            let get = |s: &str| {
                parse_length(s)
                    .and_then(|l| l.to_px(100.0, style.font_size, root_fs, vw, vh))
                    .unwrap_or(0.0)
            };
            match parts.len() {
                1 => {
                    let r = get(parts[0]);
                    style.border_radius = [r; 4];
                }
                2 => {
                    let a = get(parts[0]);
                    let b = get(parts[1]);
                    style.border_radius = [a, b, a, b];
                }
                4.. => {
                    style.border_radius = [get(parts[0]), get(parts[1]), get(parts[2]), get(parts[3])];
                }
                _ => {}
            }
        }
        "border-top-left-radius" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(100.0, style.font_size, root_fs, vw, vh)) {
                style.border_radius[0] = px;
            }
        }
        "border-top-right-radius" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(100.0, style.font_size, root_fs, vw, vh)) {
                style.border_radius[1] = px;
            }
        }
        "border-bottom-right-radius" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(100.0, style.font_size, root_fs, vw, vh)) {
                style.border_radius[2] = px;
            }
        }
        "border-bottom-left-radius" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(100.0, style.font_size, root_fs, vw, vh)) {
                style.border_radius[3] = px;
            }
        }
        "background-color" => {
            if let Some(c) = parse_color(&v_lower) {
                style.background_color = c;
            }
        }
        "background" | "background-image" => {
            if v_lower.contains("linear-gradient(") {
                if let Some(grad) = parse_linear_gradient(&v_lower) {
                    style.background_gradient = Some(grad);
                }
            }
            if let Some(url) = extract_css_url(val) {
                style.background_image = Some(url);
            }
            if prop == "background" {
                if v_lower == "none" || v_lower == "transparent" {
                    style.background_color = Rgba::TRANSPARENT;
                    style.background_gradient = None;
                } else if let Some(c) = parse_color(&v_lower) {
                    style.background_color = c;
                    style.background_gradient = None;
                } else {
                    for tok in v_lower.split_whitespace() {
                        if let Some(c) = parse_color(tok) {
                            style.background_color = c;
                            break;
                        }
                    }
                }
            }
        }
        "opacity" => {
            if let Ok(op) = v_lower.parse::<f32>() {
                style.opacity = op.clamp(0.0, 1.0);
            }
        }
        "clip" => {
            if let Some(rest) = v_lower.strip_prefix("rect(").and_then(|s| s.strip_suffix(')')) {
                let nums: Vec<f32> = rest
                    .split([',', ' '])
                    .map(|t| t.trim().trim_end_matches("px"))
                    .filter(|t| !t.is_empty())
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if nums.len() == 4 && nums.iter().all(|&n| n <= 1.0) {
                    style.visibility_hidden = true;
                }
            }
        }
        "clip-path" => {
            if v_lower.contains("inset(50%)") || v_lower.contains("inset(100%)") {
                style.visibility_hidden = true;
            }
        }
        "mask-image" | "-webkit-mask-image" | "mask" | "-webkit-mask" => {
            if v_lower == "none" {
                style.has_mask_image = false;
            } else if v_lower.contains("url(") || v_lower.contains("gradient(") {
                style.has_mask_image = true;
            }
        }
        "box-shadow" => {
            if v_lower == "none" {
                style.box_shadow = None;
            } else if let Some(sh) = parse_box_shadow(&v_lower) {
                style.box_shadow = Some(sh);
            }
        }
        "overflow" => {
            let mode = match v_lower.as_str() {
                "hidden" => OverflowMode::Hidden,
                "scroll" => OverflowMode::Scroll,
                "auto" => OverflowMode::Auto,
                _ => OverflowMode::Visible,
            };
            style.overflow = mode;
            style.overflow_y = mode;
        }
        "overflow-x" => {
            style.overflow = match v_lower.as_str() {
                "hidden" => OverflowMode::Hidden,
                "scroll" => OverflowMode::Scroll,
                "auto" => OverflowMode::Auto,
                _ => OverflowMode::Visible,
            };
        }
        "overflow-y" => {
            style.overflow_y = match v_lower.as_str() {
                "hidden" => OverflowMode::Hidden,
                "scroll" => OverflowMode::Scroll,
                "auto" => OverflowMode::Auto,
                _ => OverflowMode::Visible,
            };
        }
        "transform" => {
            if let Some(start) = v_lower.find("translate(") {
                let rest = &v_lower[start + "translate(".len()..];
                if let Some(end) = rest.find(')') {
                    let inner = &rest[..end];
                    let mut parts = inner.split(',');
                    if let Some(tx) = parts.next().and_then(|s| parse_length(s.trim())) {
                        style.translate_x = tx;
                    }
                    if let Some(ty) = parts.next().and_then(|s| parse_length(s.trim())) {
                        style.translate_y = ty;
                    }
                }
            }
            if let Some(start) = v_lower.find("translatex(") {
                let rest = &v_lower[start + "translatex(".len()..];
                if let Some(end) = rest.find(')') {
                    if let Some(tx) = parse_length(rest[..end].trim()) {
                        style.translate_x = tx;
                    }
                }
            }
            if let Some(start) = v_lower.find("translatey(") {
                let rest = &v_lower[start + "translatey(".len()..];
                if let Some(end) = rest.find(')') {
                    if let Some(ty) = parse_length(rest[..end].trim()) {
                        style.translate_y = ty;
                    }
                }
            }
        }
        "flex-direction" => {
            style.flex_direction = match v_lower.as_str() {
                "column" => FlexDir::Column,
                "row-reverse" => FlexDir::RowReverse,
                "column-reverse" => FlexDir::ColumnReverse,
                _ => FlexDir::Row,
            };
        }
        "flex-wrap" => {
            style.flex_wrap = if v_lower.contains("wrap") && v_lower != "nowrap" {
                FlexWrapMode::Wrap
            } else {
                FlexWrapMode::NoWrap
            };
        }
        "justify-content" => {
            style.justify_content = parse_align(&v_lower);
        }
        "align-items" => {
            style.align_items = parse_align(&v_lower);
        }
        "align-self" => {
            style.align_self = if v_lower == "auto" {
                None
            } else {
                Some(parse_align(&v_lower))
            };
        }
        "place-items" | "place-content" => {
            let a = parse_align(&v_lower);
            style.align_items = a;
            style.justify_content = a;
        }
        "flex" => {
            if v_lower == "none" {
                style.flex_grow = 0.0;
                style.flex_shrink = 0.0;
                style.flex_basis = Length::Auto;
            } else if v_lower == "auto" {
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
                style.flex_basis = Length::Auto;
            } else {
                let parts: Vec<&str> = v_lower.split_whitespace().collect();
                if let Some(first) = parts.first() {
                    if let Ok(g) = first.parse::<f32>() {
                        style.flex_grow = g;
                        if parts.len() == 1 {
                            style.flex_shrink = 1.0;
                            style.flex_basis = Length::Px(0.0);
                        }
                    }
                }
                if let Some(second) = parts.get(1) {
                    if let Ok(sh) = second.parse::<f32>() {
                        style.flex_shrink = sh;
                    } else if let Some(b) = parse_length(second) {
                        style.flex_basis = b;
                    }
                }
                if let Some(third) = parts.get(2) {
                    if let Some(b) = parse_length(third) {
                        style.flex_basis = b;
                    }
                }
            }
        }
        "flex-basis" => {
            if let Some(b) = parse_length(&v_lower) {
                style.flex_basis = b;
            }
        }
        "flex-grow" => {
            if let Ok(g) = v_lower.parse::<f32>() {
                style.flex_grow = g;
            }
        }
        "flex-shrink" => {
            if let Ok(s) = v_lower.parse::<f32>() {
                style.flex_shrink = s;
            }
        }
        "gap" => {
            let parts: Vec<&str> = v_lower.split_whitespace().collect();
            if let Some(p0) = parts.first().and_then(|s| parse_length(s)).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.row_gap = p0;
                style.column_gap = p0;
            }
            if let Some(p1) = parts.get(1).and_then(|s| parse_length(s)).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.column_gap = p1;
            }
        }
        "row-gap" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.row_gap = px;
            }
        }
        "column-gap" => {
            if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(vw, style.font_size, root_fs, vw, vh)) {
                style.column_gap = px;
            }
        }
        "grid-template-columns" => {
            style.grid_template_columns = parse_grid_tracks(&v_lower, vw);
        }
        "grid-template-rows" => {
            style.grid_template_rows = parse_grid_tracks(&v_lower, vw);
        }
        "grid-column" => {
            let (st, sp) = parse_grid_placement(&v_lower);
            style.grid_column_start = st;
            style.grid_column_span = sp;
        }
        "grid-row" => {
            let (st, sp) = parse_grid_placement(&v_lower);
            style.grid_row_start = st;
            style.grid_row_span = sp;
        }
        "grid-column-start" => {
            if let Ok(n) = v_lower.trim().parse::<i16>() {
                style.grid_column_start = Some(n);
            }
        }
        "grid-row-start" => {
            if let Ok(n) = v_lower.trim().parse::<i16>() {
                style.grid_row_start = Some(n);
            }
        }
        "color" => {
            if let Some(c) = parse_color(&v_lower) {
                style.color = c;
            }
        }
        "font-size" => {
            style.font_size = match v_lower.as_str() {
                "xx-small" => 10.0,
                "x-small" => 11.0,
                "small" => 13.0,
                "medium" => 16.0,
                "large" => 18.0,
                "x-large" => 24.0,
                "xx-large" => 32.0,
                _ => parse_length(&v_lower)
                    .and_then(|l| l.to_px(parent_fs, parent_fs, root_fs, vw, vh))
                    .unwrap_or(style.font_size)
                    .max(6.0),
            };
        }
        "font-weight" => {
            style.font_weight = match v_lower.as_str() {
                "normal" => 400,
                "bold" => 700,
                "bolder" => 800,
                "lighter" => 300,
                _ => v_lower.parse::<u16>().unwrap_or(400),
            };
        }
        "font-style" => {
            style.italic = v_lower == "italic" || v_lower == "oblique";
        }
        "font-family" => {
            style.monospace = v_lower.contains("mono") || v_lower.contains("consolas") || v_lower.contains("courier");
            let first = val.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
            let fl = first.to_lowercase();
            if !first.is_empty() && !matches!(fl.as_str(), "sans-serif" | "serif" | "monospace" | "system-ui" | "inherit") {
                style.font_family = Some(first.to_string());
            } else {
                style.font_family = None;
            }
        }
        "line-height" => {
            if let Ok(mult) = v_lower.parse::<f32>() {
                style.line_height = mult.max(0.8);
            } else if let Some(px) = parse_length(&v_lower).and_then(|l| l.to_px(style.font_size, style.font_size, root_fs, vw, vh)) {
                style.line_height = (px / style.font_size.max(1.0)).max(0.8);
            }
        }
        "text-align" => {
            style.text_align = match v_lower.as_str() {
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => TextAlign::Left,
            };
        }
        "text-decoration" | "text-decoration-line" => {
            style.text_decoration = if v_lower.contains("underline") {
                TextDecoration::Underline
            } else if v_lower.contains("line-through") {
                TextDecoration::LineThrough
            } else {
                TextDecoration::None
            };
        }
        "text-transform" => {
            style.text_transform_upper = v_lower == "uppercase";
        }
        "cursor" => {
            style.cursor = match v_lower.as_str() {
                "pointer" => CursorType::Pointer,
                "text" => CursorType::Text,
                _ => CursorType::Default,
            };
        }
        "visibility" => {
            style.visibility_hidden = v_lower == "hidden" || v_lower == "collapse";
        }
        "list-style" | "list-style-type" => {
            style.list_disc = v_lower != "none";
        }
        "z-index" => {
            if let Ok(z) = v_lower.parse::<i32>() {
                style.z_index = z;
            }
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            if let Some(pos) = v_lower.find("blur(") {
                let rest = &v_lower[pos + 5..];
                if let Some(end) = rest.find(')') {
                    let num_str = rest[..end].trim().trim_end_matches("px");
                    if let Ok(r) = num_str.parse::<f32>() {
                        style.backdrop_blur = r.clamp(0.0, 40.0);
                    }
                }
            } else if v_lower == "none" {
                style.backdrop_blur = 0.0;
            }
        }
        _ => {}
    }
}

fn parse_align(s: &str) -> AlignMode {
    match s {
        "center" => AlignMode::Center,
        "flex-end" | "end" => AlignMode::FlexEnd,
        "space-between" => AlignMode::SpaceBetween,
        "space-around" => AlignMode::SpaceAround,
        "space-evenly" => AlignMode::SpaceEvenly,
        "stretch" => AlignMode::Stretch,
        _ => AlignMode::FlexStart,
    }
}

fn parse_edges(val: &str, fs: f32, rfs: f32, vw: f32, vh: f32) -> Edges {
    let parts: Vec<&str> = val.split_whitespace().collect();
    let get = |s: &str| {
        parse_length(s)
            .and_then(|l| l.to_px(vw, fs, rfs, vw, vh))
            .unwrap_or(0.0)
    };
    match parts.len() {
        1 => {
            let x = get(parts[0]);
            Edges { top: x, right: x, bottom: x, left: x }
        }
        2 => {
            let tb = get(parts[0]);
            let lr = get(parts[1]);
            Edges { top: tb, right: lr, bottom: tb, left: lr }
        }
        3 => Edges {
            top: get(parts[0]),
            right: get(parts[1]),
            bottom: get(parts[2]),
            left: get(parts[1]),
        },
        4.. => Edges {
            top: get(parts[0]),
            right: get(parts[1]),
            bottom: get(parts[2]),
            left: get(parts[3]),
        },
        _ => Edges::ZERO,
    }
}

pub fn parse_length(raw: &str) -> Option<Length> {
    let s = raw.trim().to_lowercase();
    if s == "auto" {
        return Some(Length::Auto);
    }
    if s == "0" {
        return Some(Length::Px(0.0));
    }
    if let Some(v) = s.strip_suffix("px") {
        return v.trim().parse::<f32>().ok().map(Length::Px);
    }
    if let Some(v) = s.strip_suffix('%') {
        return v.trim().parse::<f32>().ok().map(Length::Percent);
    }
    if let Some(v) = s.strip_suffix("rem") {
        return v.trim().parse::<f32>().ok().map(Length::Rem);
    }
    if let Some(v) = s.strip_suffix("em") {
        return v.trim().parse::<f32>().ok().map(Length::Em);
    }
    if let Some(v) = s.strip_suffix("vw") {
        return v.trim().parse::<f32>().ok().map(Length::Vw);
    }
    if let Some(v) = s.strip_suffix("vh") {
        return v.trim().parse::<f32>().ok().map(Length::Vh);
    }
    if let Some(inner) = s.strip_prefix("min(").and_then(|x| x.strip_suffix(')')) {
        let vals: Vec<f32> = inner
            .split(',')
            .filter_map(|p| parse_length(p)?.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0))
            .collect();
        if !vals.is_empty() {
            return Some(Length::Px(vals.into_iter().fold(f32::INFINITY, f32::min)));
        }
    }
    if let Some(inner) = s.strip_prefix("max(").and_then(|x| x.strip_suffix(')')) {
        let vals: Vec<f32> = inner
            .split(',')
            .filter_map(|p| parse_length(p)?.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0))
            .collect();
        if !vals.is_empty() {
            return Some(Length::Px(vals.into_iter().fold(f32::NEG_INFINITY, f32::max)));
        }
    }
    if let Some(inner) = s.strip_prefix("clamp(").and_then(|x| x.strip_suffix(')')) {
        let vals: Vec<f32> = inner
            .split(',')
            .filter_map(|p| parse_length(p)?.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0))
            .collect();
        if vals.len() == 3 {
            return Some(Length::Px(vals[1].clamp(vals[0], vals[2])));
        }
    }
    if let Some(inner) = s.strip_prefix("calc(").and_then(|x| x.strip_suffix(')')) {
        if let Some((a, b)) = inner.split_once(" + ") {
            if let (Some(va), Some(vb)) = (
                parse_length(a).and_then(|l| l.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0)),
                parse_length(b).and_then(|l| l.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0)),
            ) {
                return Some(Length::Px(va + vb));
            }
        } else if let Some((a, b)) = inner.split_once(" - ") {
            if let (Some(va), Some(vb)) = (
                parse_length(a).and_then(|l| l.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0)),
                parse_length(b).and_then(|l| l.to_px(1200.0, 16.0, 16.0, 1280.0, 800.0)),
            ) {
                return Some(Length::Px((va - vb).max(0.0)));
            }
        }
    }
    None
}

fn parse_grid_placement(val: &str) -> (Option<i16>, Option<u16>) {
    let mut start = None;
    let mut span = None;
    let parts: Vec<&str> = val.split('/').map(|p| p.trim()).collect();
    if let Some(first) = parts.first() {
        if let Some(sp) = first.strip_prefix("span ") {
            if let Ok(n) = sp.trim().parse::<u16>() {
                span = Some(n.max(1));
            }
        } else if let Ok(n) = first.parse::<i16>() {
            start = Some(n);
        }
    }
    if let Some(second) = parts.get(1) {
        if let Some(sp) = second.strip_prefix("span ") {
            if let Ok(n) = sp.trim().parse::<u16>() {
                span = Some(n.max(1));
            }
        } else if let (Some(s), Ok(e)) = (start, second.parse::<i16>()) {
            if e > s {
                span = Some((e - s) as u16);
            }
        }
    }
    (start, span)
}

fn split_grid_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                cur.push(ch);
            }
            '[' => {
                bracket += 1;
            }
            ']' => {
                bracket = bracket.saturating_sub(1);
            }
            _ if bracket > 0 => {}
            _ if ch.is_whitespace() && paren == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_grid_tracks(val: &str, vw: f32) -> Vec<GridTrack> {
    let mut tracks = Vec::new();
    let s = val.trim();
    for tok in split_grid_tokens(s) {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|x| x.strip_suffix(')')) {
            if let Some((count_str, track_str)) = inner.split_once(',') {
                let count_trim = count_str.trim();
                let track_trim = track_str.trim();
                if count_trim == "auto-fit" || count_trim == "auto-fill" {
                    let min_px = if let Some(mm) = track_trim.strip_prefix("minmax(").and_then(|x| x.strip_suffix(')')) {
                        mm.split(',')
                            .next()
                            .and_then(|m| parse_length(m.trim()))
                            .and_then(|l| l.to_px(vw, 16.0, 16.0, vw, 800.0))
                            .unwrap_or(280.0)
                    } else {
                        280.0
                    };
                    let cols = ((vw / min_px.max(80.0)).floor() as usize).clamp(1, 12);
                    for _ in 0..cols {
                        tracks.push(GridTrack::Fr(1.0));
                    }
                    continue;
                }
                if let Ok(count) = count_trim.parse::<usize>() {
                    if let Some(t) = parse_single_track(track_trim, vw) {
                        for _ in 0..count.min(24) {
                            tracks.push(t);
                        }
                        continue;
                    }
                }
            }
        }
        if let Some(t) = parse_single_track(&tok, vw) {
            tracks.push(t);
        }
    }
    tracks
}

fn parse_single_track(tok: &str, vw: f32) -> Option<GridTrack> {
    let t = tok.trim();
    if t == "auto" || t == "min-content" || t == "max-content" || t.starts_with("fit-content(") {
        return Some(GridTrack::Auto);
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|x| x.strip_suffix(')')) {
        if let Some((_min_s, max_s)) = inner.split_once(',') {
            return parse_single_track(max_s.trim(), vw).or(Some(GridTrack::Fr(1.0)));
        }
    }
    if let Some(v) = t.strip_suffix("fr") {
        return v.parse::<f32>().ok().map(|f| GridTrack::Fr(f.max(0.01)));
    }
    if let Some(v) = t.strip_suffix("px") {
        return v.parse::<f32>().ok().map(GridTrack::Px);
    }
    if let Some(v) = t.strip_suffix("rem") {
        return v.parse::<f32>().ok().map(|r| GridTrack::Px(r * 16.0));
    }
    if let Some(v) = t.strip_suffix("em") {
        return v.parse::<f32>().ok().map(|e| GridTrack::Px(e * 16.0));
    }
    if let Some(v) = t.strip_suffix("vw") {
        return v.parse::<f32>().ok().map(|p| GridTrack::Px(vw * (p / 100.0)));
    }
    if let Some(v) = t.strip_suffix('%') {
        return v.parse::<f32>().ok().map(GridTrack::Percent);
    }
    None
}

fn extract_css_url(val: &str) -> Option<String> {
    let start = val.find("url(")?;
    let rest = &val[start + 4..];
    let end = rest.find(')')?;
    Some(rest[..end].trim().trim_matches(|c| c == '"' || c == '\'').to_string())
}

fn parse_linear_gradient(val: &str) -> Option<LinearGradient> {
    let start = val.find("linear-gradient(")?;
    let inner = &val[start + "linear-gradient(".len()..];
    let end = find_matching_paren(inner, 0).or_else(|| inner.rfind(')'))?;
    let content = &inner[..end];
    let parts = split_selectors(content); // splits on top-level commas
    if parts.is_empty() {
        return None;
    }

    let mut angle = 180.0f32;
    let mut color_start_idx = 0;
    let first = parts[0].trim();
    if first.ends_with("deg") {
        if let Ok(deg) = first.trim_end_matches("deg").trim().parse::<f32>() {
            angle = deg;
            color_start_idx = 1;
        }
    } else if first.starts_with("to ") {
        angle = match first {
            "to right" => 90.0,
            "to left" => 270.0,
            "to top" => 0.0,
            "to bottom" => 180.0,
            _ => 135.0,
        };
        color_start_idx = 1;
    }

    let color_parts = &parts[color_start_idx..];
    if color_parts.is_empty() {
        return None;
    }
    let mut stops = Vec::new();
    for (idx, p) in color_parts.iter().enumerate() {
        let mut color = None;
        let mut pos = if color_parts.len() > 1 {
            idx as f32 / (color_parts.len() - 1) as f32
        } else {
            0.0
        };
        for tok in split_color_stop(p.trim()) {
            if let Some(c) = parse_color(&tok) {
                color = Some(c);
            } else if let Some(pct) = tok.strip_suffix('%').and_then(|x| x.parse::<f32>().ok()) {
                pos = (pct / 100.0).clamp(0.0, 1.0);
            }
        }
        if let Some(c) = color {
            stops.push((c, pos));
        }
    }
    if stops.len() >= 2 {
        Some(LinearGradient { angle_deg: angle, stops })
    } else {
        None
    }
}

fn split_color_stop(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut paren = 0usize;
    for ch in s.chars() {
        if ch == '(' {
            paren += 1;
            cur.push(ch);
        } else if ch == ')' {
            paren = paren.saturating_sub(1);
            cur.push(ch);
        } else if ch.is_whitespace() && paren == 0 {
            if !cur.is_empty() {
                out.push(cur.clone());
                cur.clear();
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_box_shadow(val: &str) -> Option<BoxShadow> {
    let tokens = split_color_stop(val);
    let mut nums = Vec::new();
    let mut color = Rgba::new(0, 0, 0, 80);
    for tok in tokens {
        if tok == "inset" {
            continue;
        }
        if let Some(c) = parse_color(&tok) {
            color = c;
        } else if let Some(Length::Px(px)) = parse_length(&tok) {
            nums.push(px);
        }
    }
    if nums.len() >= 2 {
        Some(BoxShadow {
            offset_x: nums[0],
            offset_y: nums[1],
            blur: nums.get(2).copied().unwrap_or(0.0),
            color,
        })
    } else {
        None
    }
}

pub fn parse_color(raw: &str) -> Option<Rgba> {
    let s = raw.trim().to_lowercase();
    if s == "transparent" {
        return Some(Rgba::TRANSPARENT);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?;
                Some(Rgba::new(r, g, b, 255))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Rgba::new(r, g, b, 255))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Rgba::new(r, g, b, a))
            }
            _ => None,
        };
    }
    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let normalized = inner.replace(',', " ").replace('/', " ");
        let parts: Vec<&str> = normalized.split_whitespace().collect();
        if parts.len() >= 3 {
            let r = parts[0].trim().parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let g = parts[1].trim().parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let b = parts[2].trim().parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let a = if let Some(a_str) = parts.get(3) {
                let a_val = if let Some(pct) = a_str.strip_suffix('%') {
                    pct.parse::<f32>().ok()? / 100.0
                } else {
                    a_str.parse::<f32>().ok()?
                };
                (a_val.clamp(0.0, 1.0) * 255.0) as u8
            } else {
                255
            };
            return Some(Rgba::new(r, g, b, a));
        }
    }
    if let Some(inner) = s
        .strip_prefix("hsla(")
        .or_else(|| s.strip_prefix("hsl("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let normalized = inner.replace(',', " ").replace('/', " ");
        let parts: Vec<&str> = normalized.split_whitespace().collect();
        if parts.len() >= 3 {
            let h = parts[0].trim_end_matches("deg").parse::<f32>().ok()? / 360.0;
            let sat = parts[1].trim_end_matches('%').parse::<f32>().ok()?.clamp(0.0, 100.0) / 100.0;
            let lig = parts[2].trim_end_matches('%').parse::<f32>().ok()?.clamp(0.0, 100.0) / 100.0;
            let a = if let Some(a_str) = parts.get(3) {
                (a_str.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0) as u8
            } else {
                255
            };
            let (r, g, b) = hsl_to_rgb(h.rem_euclid(1.0), sat, lig);
            return Some(Rgba::new(r, g, b, a));
        }
    }
    named_color(&s)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
        if t < 0.5 { return q; }
        if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
        p
    };
    (
        (hue2rgb(h + 1.0 / 3.0) * 255.0).round() as u8,
        (hue2rgb(h) * 255.0).round() as u8,
        (hue2rgb(h - 1.0 / 3.0) * 255.0).round() as u8,
    )
}

fn named_color(name: &str) -> Option<Rgba> {
    Some(match name {
        "black" => Rgba::new(0, 0, 0, 255),
        "white" => Rgba::new(255, 255, 255, 255),
        "red" => Rgba::new(255, 0, 0, 255),
        "green" => Rgba::new(0, 128, 0, 255),
        "blue" => Rgba::new(0, 0, 255, 255),
        "yellow" => Rgba::new(255, 255, 0, 255),
        "orange" => Rgba::new(255, 165, 0, 255),
        "purple" => Rgba::new(128, 0, 128, 255),
        "pink" => Rgba::new(255, 192, 203, 255),
        "gray" | "grey" => Rgba::new(128, 128, 128, 255),
        "lightgray" | "lightgrey" => Rgba::new(211, 211, 211, 255),
        "darkgray" | "darkgrey" => Rgba::new(169, 169, 169, 255),
        "silver" => Rgba::new(192, 192, 192, 255),
        "navy" => Rgba::new(0, 0, 128, 255),
        "teal" => Rgba::new(0, 128, 128, 255),
        "aqua" | "cyan" => Rgba::new(0, 255, 255, 255),
        "lime" => Rgba::new(0, 255, 0, 255),
        "maroon" => Rgba::new(128, 0, 0, 255),
        "olive" => Rgba::new(128, 128, 0, 255),
        "fuchsia" | "magenta" => Rgba::new(255, 0, 255, 255),
        "gold" => Rgba::new(255, 215, 0, 255),
        "coral" => Rgba::new(255, 127, 80, 255),
        "tomato" => Rgba::new(255, 99, 71, 255),
        "crimson" => Rgba::new(220, 20, 60, 255),
        "indigo" => Rgba::new(75, 0, 130, 255),
        "violet" => Rgba::new(238, 130, 238, 255),
        "brown" => Rgba::new(165, 42, 42, 255),
        "beige" => Rgba::new(245, 245, 220, 255),
        "ivory" => Rgba::new(255, 255, 240, 255),
        "steelblue" => Rgba::new(70, 130, 180, 255),
        "skyblue" => Rgba::new(135, 206, 235, 255),
        "slategray" | "slategrey" => Rgba::new(112, 128, 144, 255),
        "rebeccapurple" => Rgba::new(102, 51, 153, 255),
        _ => return None,
    })
}

const UA_CSS: &str = r#"
head, script, style, meta, link, title, noscript, template { display: none; }
html, body { display: block; margin: 0; padding: 0; }
body { background-color: #ffffff; color: #111827; font-size: 16px; line-height: 1.5; padding: 8px; }
div, section, article, main, header, footer, nav, aside, figure, figcaption, form, fieldset { display: block; }
h1 { display: block; font-size: 32px; font-weight: 700; margin: 16px 0 10px 0; }
h2 { display: block; font-size: 24px; font-weight: 700; margin: 14px 0 8px 0; }
h3 { display: block; font-size: 20px; font-weight: 700; margin: 12px 0 6px 0; }
h4 { display: block; font-size: 16px; font-weight: 700; margin: 10px 0 6px 0; }
h5 { display: block; font-size: 14px; font-weight: 700; margin: 8px 0 4px 0; }
h6 { display: block; font-size: 12px; font-weight: 700; margin: 8px 0 4px 0; }
p { display: block; margin: 8px 0; }
blockquote { display: block; margin: 12px 24px; padding-left: 12px; border-left: 3px solid #cbd5e1; color: #475569; }
pre { display: block; font-family: monospace; background-color: #f1f5f9; padding: 12px; border-radius: 6px; margin: 10px 0; }
code { font-family: monospace; }
ul, ol { display: block; margin: 8px 0; padding-left: 24px; }
li { display: list-item; margin: 4px 0; }
a { color: #2563eb; text-decoration: underline; cursor: pointer; }
b, strong { font-weight: 700; }
i, em { font-style: italic; }
u { text-decoration: underline; }
s, strike, del { text-decoration: line-through; }
small { font-size: 13px; }
hr { display: block; height: 1px; background-color: #e2e8f0; margin: 12px 0; }
table { display: table; margin: 8px 0; }
thead, tbody, tfoot { display: block; }
tr { display: table-row; }
th, td { display: table-cell; padding: 6px 10px; }
th { font-weight: 700; }
button, input, textarea, select { display: inline-block; font-size: 14px; }
button { background-color: #e2e8f0; color: #0f172a; padding: 6px 12px; border: 1px solid #cbd5e1; border-radius: 6px; cursor: pointer; }
input, textarea { background-color: #ffffff; color: #0f172a; padding: 6px 10px; border: 1px solid #cbd5e1; border-radius: 6px; cursor: text; }
img, svg { display: inline-block; }
"#;
