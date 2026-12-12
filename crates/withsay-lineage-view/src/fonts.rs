//! The two brand typefaces, embedded as Latin subsets (woff2) and written into the page's one
//! `<style>` as `data:` URIs, so the file loads nothing. Libre Franklin and Sometype Mono are under
//! the SIL Open Font License 1.1; the licence texts sit beside the files in `assets/fonts/` and the
//! attribution is in the repository's `NOTICE`.
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::fmt::Write;
use std::sync::LazyLock;

/// (family, weight, bytes). The 300 cut holds the wordmark glyphs only.
const FACES: [(&str, u16, &[u8]); 8] = [
    (
        "Libre Franklin",
        300,
        include_bytes!("../assets/fonts/lf-300.woff2"),
    ),
    (
        "Libre Franklin",
        400,
        include_bytes!("../assets/fonts/lf-400.woff2"),
    ),
    (
        "Libre Franklin",
        500,
        include_bytes!("../assets/fonts/lf-500.woff2"),
    ),
    (
        "Libre Franklin",
        700,
        include_bytes!("../assets/fonts/lf-700.woff2"),
    ),
    (
        "Libre Franklin",
        800,
        include_bytes!("../assets/fonts/lf-800.woff2"),
    ),
    (
        "Sometype Mono",
        400,
        include_bytes!("../assets/fonts/sm-400.woff2"),
    ),
    (
        "Sometype Mono",
        500,
        include_bytes!("../assets/fonts/sm-500.woff2"),
    ),
    (
        "Sometype Mono",
        700,
        include_bytes!("../assets/fonts/sm-700.woff2"),
    ),
];

/// Number of `url(data:` references the font block holds (the brand test counts them).
pub const FACE_COUNT: usize = FACES.len();

static FONT_CSS: LazyLock<String> = LazyLock::new(|| {
    let mut o = String::with_capacity(100_000);
    o.push_str("/* Libre Franklin and Sometype Mono, Latin subsets, SIL Open Font License 1.1. Licence texts and attribution ship with the withsay source. */\n");
    for (family, weight, bytes) in FACES {
        let _ = writeln!(
            o,
            "@font-face{{font-family:\"{family}\";font-style:normal;font-weight:{weight};font-display:swap;src:url(data:font/woff2;base64,{}) format(\"woff2\")}}",
            B64.encode(bytes)
        );
    }
    o
});

/// The `@font-face` rules, byte-identical on every call.
pub fn font_css() -> &'static str {
    &FONT_CSS
}
