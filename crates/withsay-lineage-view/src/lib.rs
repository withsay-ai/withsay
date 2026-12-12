//! Lineage emitters and viewer (design `docs/design/lineage.md` §8, §9). Pure: Doc in, bytes out.
//! Phase 0: signatures and stubs.
// Phase 0 stubs have unused parameters; the view package removes this with the stubs.
#![allow(unused_variables)]

use withsay_lineage::Doc;

/// A node box in integer pixels.
pub struct NodeBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// An orthogonal edge path in integer pixels.
pub struct EdgePath {
    pub points: Vec<(i32, i32)>,
}

pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub nodes: Vec<NodeBox>,
    pub edges: Vec<EdgePath>,
}

/// Row/column boxes and edge paths in integer pixels.
pub fn layout(doc: &Doc) -> Layout {
    todo!()
}

/// Standalone, static.
pub fn to_svg(doc: &Doc) -> String {
    todo!()
}

/// Single file: CSP, CSS, static SVG + outline + table, JSON island, script.
pub fn to_html(doc: &Doc) -> String {
    todo!()
}

pub const VIEWER_JS: &str = include_str!("../viewer/viewer.js");
pub const VIEWER_CSS: &str = include_str!("../viewer/viewer.css");
