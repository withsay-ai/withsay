//! Lineage emitters and viewer (design `docs/design/lineage.md` §8, §9). Pure: Doc in, bytes out.
//! No I/O, no clock, no hash-map iteration order, no floats.
use withsay_lineage::Doc;

pub mod esc;
mod fonts;
mod html;
mod layout;
pub mod strings;
mod svg;

pub use layout::{EdgePath, Layout, NodeBox, Stub};

pub const VIEWER_JS: &str = include_str!("../viewer/viewer.js");
pub const VIEWER_CSS: &str = include_str!("../viewer/viewer.css");

/// Row/column boxes and edge paths in integer pixels.
pub fn layout(doc: &Doc) -> Layout {
    layout::layout(doc)
}

/// Standalone, static: header and legend inside, no script, no style element.
pub fn to_svg(doc: &Doc) -> String {
    svg::standalone(doc, &layout::layout(doc))
}

/// Single file: CSP, fonts and CSS, the static page (cover, trail, outline, evidence), JSON island, script.
pub fn to_html(doc: &Doc) -> String {
    html::to_html(doc)
}

/// The Content-Security-Policy value `to_html` writes (hashes of the embedded script and style).
pub fn csp() -> String {
    html::csp()
}

/// The exact bytes of the page's one `<style>`: the `data:` fonts, then `VIEWER_CSS`.
pub fn page_css() -> &'static str {
    html::page_css()
}

/// Number of fonts embedded in the page.
pub const FONT_FACES: usize = fonts::FACE_COUNT;

/// Cut lengths the emitters use for dynamic text (tests substitute through them).
pub const CUTS: [usize; 9] = [
    svg::CUT_LABEL,
    svg::CUT_TAG,
    svg::CUT_NOTE,
    svg::CUT_MEMBERS,
    svg::CUT_SUBJECT,
    svg::CUT_STATEMENT,
    svg::CUT_ROW_LABEL,
    svg::CUT_ROW_STMT,
    html::CUT_LINK,
];
