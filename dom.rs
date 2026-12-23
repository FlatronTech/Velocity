use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData as RcNodeData, RcDom};
use std::collections::HashMap;

pub type NodeId = usize;

#[derive(Debug, Clone)]
pub struct ElementData {
    pub tag: String,
    pub attrs: HashMap<String, String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub inline_style: String,
}

#[derive(Debug, Clone)]
pub enum NodeData {
    Document,
    Element(ElementData),
    Text(String),
}

#[derive(Debug, Clone)]
pub struct DomNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

#[derive(Debug, Clone)]
pub struct DomTree {
    pub nodes: Vec<DomNode>,
    pub root: NodeId,
}

impl DomTree {
    pub fn parse(html: &str) -> Self {
        let dom = parse_document(RcDom::default(), ParseOpts::default())
            .from_utf8()
            .read_from(&mut html.as_bytes())
            .unwrap_or_else(|_| RcDom::default());

        let mut tree = Self {
            nodes: Vec::new(),
            root: 0,
        };
        let root_id = tree.convert_node(&dom.document, None);
        tree.root = root_id;
        tree
    }

    fn convert_node(&mut self, handle: &Handle, parent: Option<NodeId>) -> NodeId {
        let data = match &handle.data {
            RcNodeData::Document => NodeData::Document,
            RcNodeData::Element { name, attrs, .. } => {
                let tag = name.local.to_string().to_lowercase();
                let mut attr_map = HashMap::new();
                for attr in attrs.borrow().iter() {
                    attr_map.insert(
                        attr.name.local.to_string().to_lowercase(),
                        attr.value.to_string(),
                    );
                }
                let id = attr_map.get("id").cloned().filter(|s| !s.is_empty());
                let classes = attr_map
                    .get("class")
                    .map(|c| {
                        c.split_whitespace()
                            .map(|s| s.to_string())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let inline_style = attr_map.get("style").cloned().unwrap_or_default();

                NodeData::Element(ElementData {
                    tag,
                    attrs: attr_map,
                    id,
                    classes,
                    inline_style,
                })
            }
            RcNodeData::Text { contents } => {
                NodeData::Text(contents.borrow().to_string())
            }
            _ => NodeData::Text(String::new()),
        };

        let id = self.nodes.len();
        self.nodes.push(DomNode {
            id,
            parent,
            children: Vec::new(),
            data,
        });

        let mut child_ids = Vec::new();
        for child in handle.children.borrow().iter() {
            match &child.data {
                RcNodeData::Comment { .. }
                | RcNodeData::Doctype { .. }
                | RcNodeData::ProcessingInstruction { .. } => continue,
                RcNodeData::Text { contents } => {
                    if contents.borrow().is_empty() {
                        continue;
                    }
                }
                _ => {}
            }
            let cid = self.convert_node(child, Some(id));
            child_ids.push(cid);
        }
        if let RcNodeData::Element {
            template_contents, ..
        } = &handle.data
        {
            if let Some(tmpl) = template_contents.borrow().as_ref() {
                for child in tmpl.children.borrow().iter() {
                    match &child.data {
                        RcNodeData::Comment { .. }
                        | RcNodeData::Doctype { .. }
                        | RcNodeData::ProcessingInstruction { .. } => continue,
                        RcNodeData::Text { contents } => {
                            if contents.borrow().is_empty() {
                                continue;
                            }
                        }
                        _ => {}
                    }
                    let cid = self.convert_node(child, Some(id));
                    child_ids.push(cid);
                }
            }
        }
        self.nodes[id].children = child_ids;
        id
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes.get(id)?.data {
            NodeData::Element(el) => Some(el),
            _ => None,
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        match &mut self.nodes.get_mut(id)?.data {
            NodeData::Element(el) => Some(el),
            _ => None,
        }
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id].data {
            NodeData::Text(t) => out.push_str(t),
            NodeData::Element(el) => {
                if el.tag == "script" || el.tag == "style" {
                    return;
                }
                for &c in &self.nodes[id].children {
                    self.collect_text(c, out);
                }
            }
            NodeData::Document => {
                for &c in &self.nodes[id].children {
                    self.collect_text(c, out);
                }
            }
        }
    }

    pub fn set_text_content(&mut self, id: NodeId, text: &str) {
        let new_id = self.nodes.len();
        self.nodes.push(DomNode {
            id: new_id,
            parent: Some(id),
            children: Vec::new(),
            data: NodeData::Text(text.to_string()),
        });
        if let Some(node) = self.nodes.get_mut(id) {
            node.children = vec![new_id];
        }
    }

    pub fn set_inner_html(&mut self, id: NodeId, html: &str) {
        let wrapped = format!("<!DOCTYPE html><html><body>{}</body></html>", html);
        let frag = DomTree::parse(&wrapped);
        let Some(body_id) = frag.find_body() else {
            self.set_text_content(id, html);
            return;
        };
        let mut new_children = Vec::new();
        for &cid in &frag.nodes[body_id].children {
            let copied = self.copy_subtree_from(&frag, cid, Some(id));
            new_children.push(copied);
        }
        if let Some(node) = self.nodes.get_mut(id) {
            node.children = new_children;
        }
    }

    fn copy_subtree_from(&mut self, src: &DomTree, src_id: NodeId, parent: Option<NodeId>) -> NodeId {
        let new_id = self.nodes.len();
        let data = src.nodes[src_id].data.clone();
        self.nodes.push(DomNode {
            id: new_id,
            parent,
            children: Vec::new(),
            data,
        });
        let mut child_ids = Vec::new();
        for &cid in &src.nodes[src_id].children {
            child_ids.push(self.copy_subtree_from(src, cid, Some(new_id)));
        }
        self.nodes[new_id].children = child_ids;
        new_id
    }

    pub fn create_element(&mut self, tag: &str) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(DomNode {
            id,
            parent: None,
            children: Vec::new(),
            data: NodeData::Element(ElementData {
                tag: tag.to_lowercase(),
                attrs: HashMap::new(),
                id: None,
                classes: Vec::new(),
                inline_style: String::new(),
            }),
        });
        id
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if let Some(c) = self.nodes.get_mut(child) {
            c.parent = Some(parent);
        }
        if let Some(p) = self.nodes.get_mut(parent) {
            if !p.children.contains(&child) {
                p.children.push(child);
            }
        }
    }

    pub fn find_title(&self) -> Option<String> {
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "title" {
                    let t = self.text_content(node.id).trim().to_string();
                    if !t.is_empty() {
                        return Some(t);
                    }
                }
            }
        }
        None
    }

    pub fn find_body(&self) -> Option<NodeId> {
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "body" {
                    return Some(node.id);
                }
            }
        }
        self.find_html()
    }

    pub fn find_html(&self) -> Option<NodeId> {
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "html" {
                    return Some(node.id);
                }
            }
        }
        None
    }

    pub fn find_by_tag(&self, target_tag: &str) -> Option<NodeId> {
        let t = target_tag.to_lowercase();
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == t {
                    return Some(node.id);
                }
            }
        }
        None
    }

    pub fn find_favicon(&self) -> Option<String> {
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "link" {
                    if let Some(rel) = el.attrs.get("rel") {
                        let r = rel.to_lowercase();
                        if r.contains("icon") {
                            if let Some(href) = el.attrs.get("href") {
                                return Some(href.clone());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    pub fn extract_stylesheets(&self) -> (Vec<String>, Vec<String>) {
        let mut inline_css = Vec::new();
        let mut external_urls = Vec::new();
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "style" {
                    let mut css = String::new();
                    for &c in &node.children {
                        if let NodeData::Text(t) = &self.nodes[c].data {
                            css.push_str(t);
                        }
                    }
                    if !css.trim().is_empty() {
                        inline_css.push(css);
                    }
                } else if el.tag == "link" {
                    let is_stylesheet = el
                        .attrs
                        .get("rel")
                        .map(|r| r.to_lowercase().contains("stylesheet"))
                        .unwrap_or(false);
                    if is_stylesheet {
                        if let Some(href) = el.attrs.get("href") {
                            external_urls.push(href.clone());
                        }
                    }
                }
            }
        }
        (inline_css, external_urls)
    }

    pub fn extract_scripts(&self) -> Vec<(Option<String>, Option<String>)> {
        let mut scripts = Vec::new();
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.tag == "script" {
                    let typ = el.attrs.get("type").map(|s| s.to_lowercase());
                    if let Some(t) = &typ {
                        if !t.is_empty()
                            && !t.contains("javascript")
                            && !t.contains("ecmascript")
                            && t != "module"
                        {
                            continue;
                        }
                    }
                    if let Some(src) = el.attrs.get("src") {
                        scripts.push((Some(src.clone()), None));
                    } else {
                        let mut code = String::new();
                        for &c in &node.children {
                            if let NodeData::Text(t) = &self.nodes[c].data {
                                code.push_str(t);
                            }
                        }
                        if !code.trim().is_empty() {
                            scripts.push((None, Some(code)));
                        }
                    }
                }
            }
        }
        scripts
    }

    pub fn find_by_id(&self, target_id: &str) -> Option<NodeId> {
        for node in &self.nodes {
            if let NodeData::Element(el) = &node.data {
                if el.id.as_deref() == Some(target_id) {
                    return Some(node.id);
                }
            }
        }
        None
    }

    pub fn find_ancestor_link(&self, mut id: NodeId) -> Option<(NodeId, String)> {
        loop {
            if let Some(el) = self.element(id) {
                if el.tag == "a" {
                    if let Some(href) = el.attrs.get("href") {
                        return Some((id, href.clone()));
                    }
                }
            }
            match self.nodes.get(id).and_then(|n| n.parent) {
                Some(p) => id = p,
                None => return None,
            }
        }
    }

    pub fn serialize_element(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.serialize_rec(id, &mut out);
        out
    }

    pub fn serialize_children(&self, id: NodeId) -> String {
        let mut out = String::new();
        if let Some(node) = self.nodes.get(id) {
            for &c in &node.children {
                self.serialize_rec(c, &mut out);
            }
        }
        out
    }

    fn serialize_rec(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id].data {
            NodeData::Document => {
                for &c in &self.nodes[id].children {
                    self.serialize_rec(c, out);
                }
            }
            NodeData::Text(t) => {
                out.push_str(t);
            }
            NodeData::Element(el) => {
                out.push('<');
                out.push_str(&el.tag);
                if el.tag == "svg" && !el.attrs.contains_key("xmlns") {
                    out.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
                }
                for (k, v) in &el.attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    out.push_str(&v.replace('"', "&quot;"));
                    out.push('"');
                }
                out.push('>');
                if matches!(
                    el.tag.as_str(),
                    "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input"
                        | "link" | "meta" | "source" | "track" | "wbr"
                ) {
                    return;
                }
                for &c in &self.nodes[id].children {
                    self.serialize_rec(c, out);
                }
                out.push_str("</");
                out.push_str(&el.tag);
                out.push('>');
            }
        }
    }
}
