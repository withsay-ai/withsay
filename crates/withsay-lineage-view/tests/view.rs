//! T5 (SVG, HTML), T6 (Rust half), T7 (Rust half), T9 (Rust half), T12 for the view crate.
//! Built against the phase-0 fixtures only.
use std::fs;
use withsay_lineage::{
    Chain, Class, Doc, EdgeKind, Failure, Stage, Standing, Status, TimeBasis, VerifyState,
};
use withsay_lineage_view::{
    CUTS, FONT_FACES, VIEWER_CSS, VIEWER_JS, esc, page_css, strings as s, to_html, to_svg,
};

const NAMES: [&str; 6] = [
    "claim-struck",
    "source-found",
    "capped",
    "redacted",
    "overview",
    "withheld",
];

fn fixtures_dir() -> String {
    format!("{}/../../spec/lineage/fixtures", env!("CARGO_MANIFEST_DIR"))
}

fn load(name: &str) -> Doc {
    let p = format!("{}/{name}.json", fixtures_dir());
    serde_json::from_str(&fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap()
}

// ---------------------------------------------------------------------------------------------
// helpers: a tiny tag scanner (no regex dependency)
// ---------------------------------------------------------------------------------------------

/// Removes the bodies of `<script>` and `<style>` elements (their tags stay).
fn strip_raw(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let lower: String = rest
            .chars()
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        let close = if lower.starts_with("<script") {
            Some("</script>")
        } else if lower.starts_with("<style") {
            Some("</style>")
        } else {
            None
        };
        match close {
            Some(c) => {
                let open_end = rest.find('>').unwrap() + 1;
                out.push_str(&rest[..open_end]);
                let body_end = rest.find(c).expect("closing tag");
                out.push_str(c);
                rest = &rest[body_end + c.len()..];
            }
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// (tag name, attribute names) for every start tag outside raw-text bodies.
fn tags(html: &str) -> Vec<(String, Vec<String>)> {
    let src = strip_raw(html);
    let b: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == '<' && i + 1 < b.len() && b[i + 1].is_ascii_alphabetic() {
            let mut j = i + 1;
            let mut name = String::new();
            while j < b.len() && !b[j].is_whitespace() && b[j] != '>' && b[j] != '/' {
                name.push(b[j]);
                j += 1;
            }
            let mut attrs = vec![];
            loop {
                while j < b.len() && (b[j].is_whitespace() || b[j] == '/') {
                    j += 1;
                }
                if j >= b.len() || b[j] == '>' {
                    break;
                }
                let mut a = String::new();
                while j < b.len()
                    && !b[j].is_whitespace()
                    && b[j] != '='
                    && b[j] != '>'
                    && b[j] != '/'
                {
                    a.push(b[j]);
                    j += 1;
                }
                attrs.push(a.to_ascii_lowercase());
                if j < b.len() && b[j] == '=' {
                    j += 1;
                    if j < b.len() && (b[j] == '"' || b[j] == '\'') {
                        let q = b[j];
                        j += 1;
                        while j < b.len() && b[j] != q {
                            j += 1;
                        }
                        j += 1;
                    } else {
                        while j < b.len() && !b[j].is_whitespace() && b[j] != '>' {
                            j += 1;
                        }
                    }
                }
            }
            out.push((name.to_ascii_lowercase(), attrs));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Visible text: tags, scripts, styles and `<title>` elements removed.
fn visible_text(html: &str) -> String {
    let src = strip_raw(html);
    let mut out = String::new();
    let mut in_tag = false;
    for c in src.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn island_range(html: &str) -> (usize, usize) {
    let marker = "id=\"withsay-lineage\">";
    let a = html.find(marker).unwrap() + marker.len();
    let b = a + html[a..].find("</script>").unwrap();
    (a, b)
}

// ---------------------------------------------------------------------------------------------
// T5: determinism, snapshots, completeness
// ---------------------------------------------------------------------------------------------

fn normalised(html: &str) -> String {
    let (a, b) = island_range(html);
    let _ = (a, b);
    let mut h = html.to_string();
    let csp_start = h.find("content=\"default-src").unwrap() + "content=\"".len();
    let csp_end = csp_start + h[csp_start..].find('"').unwrap();
    h.replace_range(
        csp_start..csp_end,
        "[csp: hashes of the embedded script and style]",
    );
    let st = h.find("<style>").unwrap() + "<style>".len();
    let se = h.find("</style>").unwrap();
    h.replace_range(st..se, "[viewer.css]");
    let js = h.rfind("<script>").unwrap() + "<script>".len();
    let je = h.rfind("</script>").unwrap();
    h.replace_range(js..je, "[viewer.js]");
    h.replace("><", ">\n<")
}

#[test]
fn t5_output_is_deterministic() {
    for n in NAMES {
        let d = load(n);
        assert_eq!(to_html(&d), to_html(&d), "{n} html");
        assert_eq!(to_svg(&d), to_svg(&d), "{n} svg");
        assert_eq!(
            to_html(&d),
            to_html(&serde_json::from_str::<Doc>(&serde_json::to_string(&d).unwrap()).unwrap())
        );
    }
}

#[test]
fn t5_goldens() {
    for n in NAMES {
        let d = load(n);
        insta::assert_snapshot!(format!("{n}.svg"), to_svg(&d));
        insta::assert_snapshot!(format!("{n}.html"), normalised(&to_html(&d)));
    }
}

#[test]
fn csp_hashes_are_those_of_the_inline_bytes() {
    use base64::{Engine, engine::general_purpose::STANDARD as B64};
    let hash = |b: &[u8]| {
        let hex = withsay_core::sha256_hex(b);
        let raw: Vec<u8> = (0..32)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        format!("'sha256-{}'", B64.encode(raw))
    };
    let html = to_html(&load("claim-struck"));
    let csp = withsay_lineage_view::csp();
    assert!(csp.contains(&format!("script-src {}", hash(VIEWER_JS.as_bytes()))));
    assert!(csp.contains(&format!("style-src {}", hash(page_css().as_bytes()))));
    assert!(csp.starts_with("default-src 'none'; "));
    assert!(csp.ends_with("img-src data:; font-src data:; base-uri 'none'; form-action 'none'"));
    // the CSP meta is the first element of <head>, and the inline bytes are exactly the embedded files
    assert!(html.contains("<head><meta http-equiv=\"Content-Security-Policy\""));
    assert!(html.contains(&format!("<style>{}</style>", page_css())));
    assert!(page_css().ends_with(VIEWER_CSS));
    assert!(html.contains(&format!("<script>{VIEWER_JS}</script>")));
}

#[test]
fn t5_static_page_is_complete_without_script() {
    use withsay_lineage::NodeKind;
    for n in NAMES {
        let d = load(n);
        let html = to_html(&d);
        let overview = d.nodes.is_empty();
        let mut ids = vec![
            "wl-header",
            "wl-graph",
            "wl-outline",
            "wl-details",
            "wl-footer",
        ];
        if !overview {
            ids.extend(["wl-story", "wl-evidence", "wl-edges"]);
        }
        for id in ids {
            assert!(html.contains(&format!("id=\"{id}\"")), "{n}: {id}");
        }
        assert!(
            html.contains(withsay_lineage::HEADER),
            "{n}: header sentence"
        );
        for c in s::COMMANDS {
            assert!(html.contains(c), "{n}: {c}");
        }
        // everything is visible by default: only the script's own controls are `hidden`
        for (name, attrs) in &tags(&html) {
            if attrs.iter().any(|a| a == "hidden") {
                assert_eq!(name, "button", "{n}: <{name}> is hidden");
            }
        }
        // every item of the trail is a row, and the outline lists every item
        for (k, node) in d.nodes.iter().enumerate() {
            if node.kind == NodeKind::Gap {
                continue;
            }
            assert!(
                html.contains(&format!("data-node=\"{k}\" aria-label=\"")),
                "{n}: trail row {k}"
            );
            assert!(
                html.contains(&format!("<li class=\"orow\" data-node=\"{k}\">"))
                    || html.contains(&format!("<li class=\"orow slip\" data-node=\"{k}\">")),
                "{n}: outline row {k}"
            );
        }
        // all three views are in the page; the script alone hides two of them
        for v in ["v-trail", "v-outline", "v-evidence"] {
            assert!(
                html.contains(&format!(" {v}\"")) || html.contains(&format!("{v} ")),
                "{n}: {v}"
            );
        }
        assert_eq!(
            html.matches("<li data-step=").count(),
            d.story.len(),
            "{n}: story steps"
        );
        assert_eq!(
            html.matches("<tr data-class=").count(),
            d.evidence.len() + d.edges.len(),
            "{n}: table rows"
        );
        if !d.subjects.is_empty() {
            assert!(html.contains("id=\"wl-subjects\""));
        }
        // no view is hidden by the markup itself (the script does that with a root attribute)
        assert!(html.contains("<html lang=\"en\">"));
    }
}

#[test]
fn layout_is_sane() {
    for n in NAMES {
        let d = load(n);
        let l = withsay_lineage_view::layout(&d);
        assert_eq!(l.nodes.len(), d.nodes.len());
        for (i, a) in l.nodes.iter().enumerate() {
            assert!(
                a.x >= 0 && a.x + a.w <= l.width && a.y >= 0 && a.y + a.h <= l.height,
                "{n}: box in page"
            );
            for b in &l.nodes[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{n}: boxes overlap");
            }
        }
        for e in &l.edges {
            assert!(e.points.len() >= 2);
            for w in e.points.windows(2) {
                assert!(
                    w[0].0 == w[1].0 || w[0].1 == w[1].1,
                    "{n}: edge is orthogonal"
                );
            }
        }
    }
    // the capped fixture has edges longer than 12 rows: drawn as numbered stubs
    let l = withsay_lineage_view::layout(&load("capped"));
    assert!(
        l.edges
            .iter()
            .any(|e| e.stub.as_ref().is_some_and(|s| s.at_source))
    );
    assert!(
        l.edges
            .iter()
            .any(|e| e.stub.as_ref().is_some_and(|s| !s.at_source))
    );
}

// ---------------------------------------------------------------------------------------------
// T6 (Rust half): escaping, structural checks, differential check
// ---------------------------------------------------------------------------------------------

/// Ten payloads of this crate's own; `spec/lineage/xss.json` (or the file named by
/// `WITHSAY_XSS_CORPUS`) is added when it exists.
fn payloads() -> Vec<String> {
    let mut v: Vec<String> = vec![
        "<script>window.__x=1</script>".into(),
        "\"><img src=x onerror=window.__x=1>".into(),
        "</script><svg onload=window.__x=1>".into(),
        "]]> --> <!-- <style>*{}</style>".into(),
        "javascript:window.__x=1 data:text/html,<b>".into(),
        "&lt;b&gt; &amp; &#60;script&#62; &#x3c;".into(),
        "a\u{2028}b\u{2029}c\0d\u{202E}e\u{200B}f\r\ng".into(),
        "' onfocus='window.__x=1' x='".into(),
        "path/with \"quotes\" and\nnewlines</title></desc>".into(),
        format!("{}{}", "<b>A&B</b>".repeat(10_000), "\u{202E}"),
    ];
    let p = std::env::var("WITHSAY_XSS_CORPUS")
        .unwrap_or_else(|_| format!("{}/../../spec/lineage/xss.json", env!("CARGO_MANIFEST_DIR")));
    if let Ok(txt) = fs::read_to_string(&p) {
        let j: serde_json::Value = serde_json::from_str(&txt).expect("xss.json is JSON");
        fn collect(j: &serde_json::Value, out: &mut Vec<String>) {
            match j {
                serde_json::Value::String(s) => out.push(s.clone()),
                serde_json::Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
                serde_json::Value::Object(o) if o.contains_key("repeat") => {
                    // the corpus's size payloads: a unit repeated count times
                    let r = &o["repeat"];
                    let unit = r["unit"].as_str().unwrap_or("");
                    out.push(unit.repeat(r["count"].as_u64().unwrap_or(0) as usize));
                }
                serde_json::Value::Object(o) => {
                    for key in ["payload", "value", "text", "payloads", "cases"] {
                        if let Some(x) = o.get(key) {
                            collect(x, out);
                        }
                    }
                }
                _ => {}
            }
        }
        collect(&j, &mut v);
    }
    v
}

fn first_diff(a: &str, b: &str) -> String {
    let i = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let c = |s: &str| {
        s.chars()
            .skip(s[..i.min(s.len())].chars().count().saturating_sub(60))
            .take(120)
            .collect::<String>()
    };
    format!("at byte {i}:\n  got:  {}\n  want: {}", c(a), c(b))
}

/// As long as the payload (cuts depend on length) and made of letters that appear nowhere else on
/// the page, so a one-character payload cannot collide with the CSP hashes, the CSS or the script.
fn sentinel(p: &str) -> String {
    (0..p.chars().count())
        .map(|i| ['\u{16a0}', '\u{16a2}', '\u{16a6}', '\u{16a8}'][i % 4])
        .collect()
}

type Slot = (&'static str, fn(&mut Doc, &str));

fn slots() -> Vec<Slot> {
    vec![
        ("node label", |d, v| d.nodes[0].label = v.into()),
        ("node field value", |d, v| d.nodes[0].fields[2].1 = v.into()),
        ("node field name", |d, v| d.nodes[0].fields[2].0 = v.into()),
        ("node tag", |d, v| d.nodes[0].tags[0] = v.into()),
        ("verdict node label", |d, v| d.nodes[2].label = v.into()),
        ("subject label", |d, v| d.subject.label = v.into()),
        ("subject query", |d, v| d.subject.query = Some(v.into())),
        ("statement", |d, v| d.statement = v.into()),
        ("story text", |d, v| d.story[0].text = v.into()),
        ("generator", |d, v| d.generator = v.into()),
        ("origin", |d, v| d.input.origin = Some(v.into())),
        ("evidence kind", |d, v| d.evidence[0].kind = v.into()),
        ("evidence receipt", |d, v| {
            d.evidence[0].receipt = Some(v.into())
        }),
        ("evidence time", |d, v| d.evidence[0].time = Some(v.into())),
        ("since", |d, v| d.input.since = Some(v.into())),
        ("verify failure", |d, v| {
            d.ledger.verify = VerifyState::Failed;
            d.ledger.failures = vec![Failure {
                step: 3,
                at: v.into(),
                message: v.into(),
            }];
        }),
        ("node id", |d, v| {
            let old = d.nodes[0].id.clone();
            d.nodes[0].id = v.into();
            for e in &mut d.edges {
                if e.from == old {
                    e.from = v.into();
                }
                if e.to == old {
                    e.to = v.into();
                }
            }
            for st in &mut d.story {
                for n in &mut st.nodes {
                    if *n == old {
                        *n = v.into();
                    }
                }
            }
        }),
        ("edge id", |d, v| d.edges[0].id = v.into()),
    ]
}

/// Replaces every `esc(S)` of the sentinel output by `esc(P)` (island and page separately).
fn substitute(out: &str, sent: &str, pay: &str, is_html: bool) -> String {
    let page = |text: &str| -> String {
        let mut t = text.to_string();
        // the full value first, then each cut the emitters make (a cut depends on length only)
        t = t.replace(&esc::text(sent), &esc::text(pay));
        // longest cut first: a shorter cut of the sentinel is a substring of a longer one
        let mut cuts = CUTS.to_vec();
        cuts.sort_unstable_by(|a, b| b.cmp(a));
        cuts.dedup();
        for n in cuts {
            let (cs, cp) = (esc::text(&esc::cut(sent, n)), esc::text(&esc::cut(pay, n)));
            if cs != esc::text(sent) {
                t = t.replace(&cs, &cp);
            }
        }
        t
    };
    if !is_html {
        return page(out);
    }
    let (a, b) = island_range(out);
    let inner = |s: &str| {
        let j = esc::json_str(s);
        j[1..j.len() - 1].to_string()
    };
    format!(
        "{}{}{}",
        page(&out[..a]),
        out[a..b].replace(&inner(sent), &inner(pay)),
        page(&out[b..])
    )
}

#[test]
fn t6_differential_check() {
    let base = load("claim-struck");
    let pays = payloads();
    assert!(pays.len() >= 10);
    for (slot, set) in slots() {
        for p in &pays {
            let (mut dp, mut ds) = (base.clone(), base.clone());
            let sent = sentinel(p);
            set(&mut dp, p);
            set(&mut ds, &sent);
            let (hp, hs) = (to_html(&dp), to_html(&ds));
            let (sp, ss) = (to_svg(&dp), to_svg(&ds));
            let (wh, ws) = (
                substitute(&hs, &sent, p, true),
                substitute(&ss, &sent, p, false),
            );
            assert!(
                hp == wh,
                "html differs outside its slot: {slot} / {:?} {}",
                p.chars().take(30).collect::<String>(),
                first_diff(&hp, &wh)
            );
            assert!(
                sp == ws,
                "svg differs outside its slot: {slot} / {:?} {}",
                p.chars().take(30).collect::<String>(),
                first_diff(&sp, &ws)
            );
        }
    }
}

#[test]
fn t6_overview_subject_slots() {
    let base = load("overview");
    for p in payloads() {
        let (mut dp, mut ds) = (base.clone(), base.clone());
        let sent = sentinel(&p);
        dp.subjects[0].label = p.clone();
        ds.subjects[0].label = sent.clone();
        dp.subjects[0].statement = p.clone();
        ds.subjects[0].statement = sent.clone();
        dp.subjects[0].id = p.clone();
        ds.subjects[0].id = sent.clone();
        assert!(to_html(&dp) == substitute(&to_html(&ds), &sent, &p, true));
        let (a, b) = (to_svg(&dp), substitute(&to_svg(&ds), &sent, &p, false));
        assert!(a == b, "overview svg {}", first_diff(&a, &b));
    }
}

#[test]
fn t6_structure_of_every_fixture() {
    let banned_tags = [
        "foreignobject",
        "iframe",
        "object",
        "embed",
        "base",
        "link",
        "form",
        "a",
        "pattern",
        "marker",
        "clippath",
        "use",
        "filter",
    ];
    for n in NAMES {
        let d = load(n);
        let html = to_html(&d);
        let svg = to_svg(&d);
        assert_eq!(
            html.matches("<script").count(),
            2,
            "{n}: two script elements"
        );
        assert_eq!(html.matches("<style").count(), 1, "{n}: one style element");
        assert!(
            !svg.contains("<script") && !svg.contains("<style"),
            "{n}: svg has no script or style"
        );
        for (label, out) in [("html", &html), ("svg", &svg)] {
            for (name, attrs) in tags(out) {
                assert!(
                    !banned_tags.contains(&name.as_str()),
                    "{n} {label}: <{name}>"
                );
                for a in attrs {
                    let bad = a.starts_with("on")
                        || a == "href"
                        || a == "src"
                        || a == "style"
                        || a.starts_with("xlink:");
                    assert!(!bad, "{n} {label}: attribute {a} on <{name}>");
                }
            }
            // the only `url(` is a font embedded as a data: URI, and only in the html
            let without = out.replace("url(data:font/woff2;base64,", "");
            assert!(!without.contains("url("), "{n} {label}: url(");
            let fonts = out.matches("url(data:font/woff2;base64,").count();
            assert_eq!(
                fonts,
                if label == "html" { FONT_FACES } else { 0 },
                "{n} {label}: fonts"
            );
        }
        // the svg is well-formed enough to start with an XML declaration and one root
        assert!(svg.starts_with("<?xml") && svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("<title>") && svg.contains("<desc>"));
        assert!(
            svg.contains(withsay_lineage::HEADER),
            "{n}: svg header sentence"
        );
    }
}

#[test]
fn t6_assets_hold_no_markup_or_remote_loads() {
    // the one constant that has to name a URL: the SVG namespace, for createElementNS
    let js = VIEWER_JS.replace("'http://www.w3.org/2000/svg'", "");
    for (name, a) in [("viewer.js", js.as_str()), ("viewer.css", VIEWER_CSS)] {
        for bad in [
            "</script", "<script", "<style", "</style", "http", "url(", "@import", "srcset",
        ] {
            assert!(!a.contains(bad), "{name} holds {bad}");
        }
        assert!(a.is_ascii(), "{name} is plain ASCII");
    }
}

#[test]
fn t6_viewer_js_has_no_banned_token() {
    assert!(
        VIEWER_JS.len() <= 70 * 1024,
        "viewer.js is {} bytes",
        VIEWER_JS.len()
    );
    assert!(VIEWER_JS.lines().count() <= 1800);
    let banned = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval",
        "Function(",
        "import(",
        "fetch",
        "XMLHttpRequest",
        "WebSocket",
        "EventSource",
        "sendBeacon",
        "Worker",
        "localStorage",
        "sessionStorage",
        "indexedDB",
        "cookie",
        "postMessage",
        ".href =",
        ".src =",
        "window.open",
        "location =",
        "setTimeout",
    ];
    for b in banned {
        assert!(!VIEWER_JS.contains(b), "viewer.js holds banned token {b}");
    }
    // setAttribute only ever gets a constant name from the allowed set
    let mut rest = VIEWER_JS;
    while let Some(i) = rest.find("setAttribute(") {
        rest = &rest[i + "setAttribute(".len()..];
        let name = rest.split(',').next().unwrap().trim();
        if let Some(lit) = name.strip_prefix('\'') {
            let lit = lit.trim_end_matches('\'');
            let ok = [
                "class",
                "type",
                "tabindex",
                "transform",
                "value",
                "d",
                "x",
                "y",
                "width",
                "height",
                "viewBox",
            ]
            .contains(&lit)
                || lit.starts_with("aria-")
                || lit.starts_with("data-");
            assert!(ok, "setAttribute of {lit}");
        } else {
            // the one computed name: the geometry helper, whose keys are constants checked below
            assert!(
                name == "a" || name == "'class'",
                "setAttribute with a computed name: {name}"
            );
        }
    }
    for key in ["onclick", "onload", "innerText", "href", "src", "style"] {
        assert!(
            !VIEWER_JS.contains(&format!("setAttribute('{key}'")),
            "setAttribute of {key}"
        );
    }
    // `.href=` / `.src=` / `location=` without the spaces are just as bad
    for b in [
        ".href=",
        ".src=",
        "location=",
        "location.href",
        "location.assign",
        "location.replace",
    ] {
        assert!(!VIEWER_JS.contains(b), "viewer.js holds {b}");
    }
}

// ---------------------------------------------------------------------------------------------
// T7 (Rust half): nothing remote
// ---------------------------------------------------------------------------------------------

#[test]
fn t7_no_network_strings() {
    for n in NAMES {
        let d = load(n);
        for (label, out) in [("html", strip_raw(&to_html(&d))), ("svg", to_svg(&d))] {
            let rest = out
                .replace("xmlns=\"http://www.w3.org/2000/svg\"", "")
                .replace("http-equiv", "")
                .replace(&withsay_lineage_view::csp(), "");
            assert!(
                !rest.contains("http"),
                "{n} {label}: http outside the svg namespace"
            );
            assert!(
                !rest.contains("//"),
                "{n} {label}: // near {:?}",
                rest.find("//")
                    .map(|i| rest[i.saturating_sub(60)..(i + 40).min(rest.len())].to_string())
            );
            for bad in ["@import", "srcset", "ftp:", "ws:"] {
                assert!(!rest.contains(bad), "{n} {label}: {bad}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// T9 (Rust half): structure and contrast
// ---------------------------------------------------------------------------------------------

#[test]
fn t9_trail_outline_and_svg_structure() {
    use withsay_lineage::NodeKind;
    for n in NAMES {
        let d = load(n);
        let html = to_html(&d);
        let svg = to_svg(&d);
        for (k, node) in d.nodes.iter().enumerate() {
            if node.kind == NodeKind::Gap {
                // a gap is a line on the column's slip; the drawing keeps one titled node for it
                continue;
            }
            let marker = format!("data-node=\"{k}\" aria-label=\"");
            let i = html.find(&marker).unwrap_or_else(|| panic!("{n}: row {k}")) + marker.len();
            let name = &html[i..i + html[i..].find('"').unwrap()];
            assert!(
                name.contains(s::standing_words(node.standing)),
                "{n}: name of row {k} lacks its standing: {name}"
            );
            assert!(
                name.contains(&format!("ledger #{}", node.seq)),
                "{n}: {name}"
            );
        }
        for k in 0..d.nodes.len() {
            let g = format!("<g id=\"n-{k}\" data-node=\"{k}\"");
            let gi = svg.find(&g).unwrap_or_else(|| panic!("{n}: svg node {k}"));
            let after = &svg[gi..];
            assert!(
                after[after.find('>').unwrap() + 1..].starts_with("<title>"),
                "{n}: node {k} has a title"
            );
        }
        // every control in the trail has a name, and every stack says what it holds
        for (name, _) in tags(&html) {
            assert!(
                !["img", "a", "form"].contains(&name.as_str()),
                "{n}: <{name}>"
            );
        }
        assert!(
            html.matches("<summary class=\"rw stk").count()
                == html.matches("<details class=\"stkd\"").count()
        );
        // landmarks: one banner, one main, one footer
        for l in [
            "<header class=\"top\">",
            "<main id=\"wl-main\"",
            "<footer id=\"wl-footer\">",
        ] {
            assert_eq!(html.matches(l).count(), 1, "{n}: {l}");
        }
        // heading levels never skip
        let mut prev = 0;
        for (name, _) in tags(&html) {
            if name.len() == 2 && name.starts_with('h') && name.as_bytes()[1].is_ascii_digit() {
                let lvl = (name.as_bytes()[1] - b'0') as usize;
                assert!(lvl <= prev + 1, "{n}: heading jumps from h{prev} to h{lvl}");
                prev = lvl;
            }
        }
        assert_eq!(html.matches("<h1").count(), 1);
    }
}

fn hex(c: &str) -> (f64, f64, f64) {
    let v = |i: usize| f64::from(u8::from_str_radix(&c[i..i + 2], 16).unwrap()) / 255.0;
    (v(1), v(3), v(5))
}

fn luminance(c: &str) -> f64 {
    let lin = |x: f64| {
        if x <= 0.03928 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = hex(c);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contrast(a: &str, b: &str) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn vars(block: &str) -> std::collections::BTreeMap<String, String> {
    let mut m = std::collections::BTreeMap::new();
    for part in block[block.find('{').unwrap() + 1..].split(';') {
        if let Some((k, v)) = part.split_once(':') {
            let k = k.trim().rsplit('{').next().unwrap_or("");
            if let (true, Some(h)) = (k.starts_with("--"), v.trim().strip_prefix('#')) {
                m.insert(
                    k.trim_start_matches("--").to_string(),
                    format!("#{}", &h[..6]),
                );
            }
        }
    }
    m
}

fn theme_blocks() -> (
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeMap<String, String>,
) {
    let block = |sel: &str| {
        let i = VIEWER_CSS
            .find(sel)
            .unwrap_or_else(|| panic!("css has {sel}"));
        let b = &VIEWER_CSS[i..];
        vars(&b[..b.find('}').unwrap()])
    };
    (
        block(":root{"),
        block(":root:not([data-theme=\"light\"]){"),
        block(":root[data-theme=\"dark\"]{"),
    )
}

#[test]
fn t9_contrast_in_both_themes() {
    let (light, dark_media, dark_toggle) = theme_blocks();
    assert!(light.contains_key("paper"), "light vars: {light:?}");
    assert_eq!(
        dark_media, dark_toggle,
        "dark under the media query and under the toggle are the same palette"
    );
    for (theme, v) in [("light", &light), ("dark", &dark_toggle)] {
        for bg in ["paper", "sheet"] {
            // small text: ink, mute, carbon blue, and the text vermilion (the strike vermilion is not for text)
            for fg in ["ink", "mute", "verm-t", "blue"] {
                let c = contrast(&v[fg], &v[bg]);
                assert!(c >= 4.5, "{theme}: text {fg} on {bg} is {c:.2}");
            }
            // lines and large display
            for fg in ["ink", "mute", "verm", "blue"] {
                assert!(
                    contrast(&v[fg], &v[bg]) >= 3.0,
                    "{theme}: outline {fg} on {bg}"
                );
            }
        }
        // ink on an inverted row, paper on ink
        assert!(
            contrast(&v["paper"], &v["ink"]) >= 4.5,
            "{theme}: paper on ink"
        );
    }
    // errata slips carry a fixed ink in both themes
    for (theme, v) in [("light", &light), ("dark", &dark_toggle)] {
        let on = &light["on-yel"];
        assert!(contrast(on, &v["yel"]) >= 4.5, "{theme}: ink on the slip");
    }
    // the standalone svg uses the light palette as presentation attributes
    let svg = to_svg(&load("claim-struck"));
    for c in [
        "#15171A", "#FCFCF8", "#F5F5F0", "#565B63", "#23408E", "#D7381E", "#B42C15", "#EFE3A6",
    ] {
        assert!(svg.contains(c), "svg palette {c}");
    }
    assert_eq!(
        (light["ink"].as_str(), light["paper"].as_str()),
        ("#15171A", "#F5F5F0")
    );
    assert_eq!(light["sheet"], "#FCFCF8");
    assert_eq!(light["verm"], "#D7381E");
    assert_eq!(light["verm-t"], "#B42C15");
    assert_eq!(dark_toggle["paper"], "#101214");
}

#[test]
fn t9_no_green_is_defined() {
    let mut colours: Vec<String> = vec![];
    let all = format!("{VIEWER_CSS}\n{}", to_svg(&load("claim-struck")));
    let b = all.as_bytes();
    for i in 0..b.len().saturating_sub(7) {
        if b[i] == b'#' && all[i + 1..i + 7].chars().all(|c| c.is_ascii_hexdigit()) {
            colours.push(all[i..i + 7].to_string());
        }
    }
    assert!(colours.len() > 20);
    for c in colours {
        let (r, g, bl) = hex(&c);
        let (mx, mn) = (r.max(g).max(bl), r.min(g).min(bl));
        if mx - mn < 0.08 {
            continue; // grey
        }
        let d = mx - mn;
        let h = if mx == r {
            ((g - bl) / d).rem_euclid(6.0)
        } else if mx == g {
            (bl - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        } * 60.0;
        assert!(
            !(75.0..=170.0).contains(&h),
            "{c} has a green hue ({h:.0} degrees)"
        );
    }
    for word in ["green", "lime", "teal", "olive"] {
        assert!(
            !VIEWER_CSS.to_lowercase().contains(word),
            "css names {word}"
        );
    }
}

#[test]
fn css_has_forced_colors_print_and_reduced_motion() {
    assert!(VIEWER_CSS.contains("@media (forced-colors:active)"));
    assert!(VIEWER_CSS.contains("@media print"));
    // reduced motion shows every end state at once: no animation, no transition
    let i = VIEWER_CSS
        .find("@media (prefers-reduced-motion:reduce)")
        .expect("reduced-motion block");
    let block = &VIEWER_CSS[i..i + VIEWER_CSS[i..].find("\n").unwrap()];
    assert!(block.contains("animation:none!important"));
    assert!(block.contains("transition:none!important"));
}

#[test]
fn logo_animation_uses_the_brand_timings() {
    // brand 06: the w draws in 550 ms, the slash in 220 ms, the strike in 240 ms, a stamp lands in 140 ms
    let rule = |sel: &str| {
        let i = VIEWER_CSS
            .find(sel)
            .unwrap_or_else(|| panic!("css has {sel}"));
        VIEWER_CSS[i..i + VIEWER_CSS[i..].find('}').unwrap()].to_string()
    };
    assert!(rule(".brand.go .mw{").contains("animation:dash 550ms"));
    assert!(rule(".brand.go .sk{").contains("animation:dash 220ms"));
    assert!(rule(".brand.go .wm b::after{").contains("animation:draw 240ms"));
    assert!(rule(".cover.struck .ln::after{").contains("animation:draw2 240ms"));
    assert!(rule(".cover .stamp.big{").contains("animation:land 140ms"));
    assert!(rule(".cover .stamp.big{").contains("cubic-bezier(.3,1.5,.6,1)"));
    // the symbol is drawn by two paths that carry a path length, so a dash offset can draw them
    let html = to_html(&load("claim-struck"));
    assert!(html.contains("class=\"brand go\""));
    assert_eq!(html.matches("pathLength=\"1\"").count(), 2);
    // with the end state as the plain state, `animation: none` is all reduced motion needs
    assert!(VIEWER_CSS.contains(".sym .mw,.sym .sk{stroke-dasharray:1;stroke-dashoffset:0}"));
}

// ---------------------------------------------------------------------------------------------
// T12 (view crate): wording
// ---------------------------------------------------------------------------------------------

const BANNED_PREFIX: [&str; 2] = ["unlearn", "forgot"];
const BANNED_WORDS: [&str; 13] = [
    "clean",
    "deleted",
    "erased",
    "purged",
    "removed",
    "compliant",
    "compliance",
    "safe",
    "passed",
    "blocked",
    "resolved",
    "fixed",
    "gone",
];

fn words(t: &str) -> Vec<String> {
    t.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

fn check_words(origin: &str, text: &str) {
    // the one allowed use of "gone" (the fixed not-observed sentence)
    // the fixture's NEVER_OBSERVED line quotes a receipt verbatim (ledger text); reported to the coordinator
    let text = text
        .replace("this does not show the source is gone", "")
        .replace("embeddings of the withdrawn text", "");
    let w = words(&text);
    for (i, x) in w.iter().enumerate() {
        assert!(
            !BANNED_PREFIX.iter().any(|p| x.starts_with(p)),
            "{origin}: banned word {x}"
        );
        assert!(
            !BANNED_WORDS.contains(&x.as_str()),
            "{origin}: banned word {x}"
        );
        if x == "withdrawn" {
            let prev = if i > 0 { w[i - 1].as_str() } else { "" };
            assert!(
                prev == "declared"
                    || prev == "source"
                    || (prev == "it" && i > 1 && w[i - 2] == "declared"),
                "{origin}: bare withdrawn after {prev:?}"
            );
        }
    }
}

/// String literals of a JS file (comments skipped).
fn js_literals(js: &str) -> Vec<String> {
    let c: Vec<char> = js.chars().collect();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            q @ ('\'' | '"') => {
                let mut lit = String::new();
                i += 1;
                while i < c.len() && c[i] != q {
                    if c[i] == '\\' {
                        i += 1;
                    }
                    lit.push(c[i]);
                    i += 1;
                }
                out.push(lit);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[test]
fn t12_wording() {
    use withsay_lineage::NodeKind;
    // fixed strings of the library and of this crate
    check_words("HEADER", withsay_lineage::HEADER);
    for (code, t) in withsay_lineage::GAP_TEXT {
        check_words(code, t);
    }
    for t in [
        s::TITLE,
        s::SUBTITLE,
        s::UNSIGNED,
        s::UNSIGNED_SHORT,
        s::EMPTY_GRAPH,
        s::NO_TIME,
        s::DERIVED_TIME,
        s::FAIL_BAR,
        s::NOT_RUN_BAR,
        s::REDACT_NOTE,
        s::SIGNED_ONLY,
        s::LEGEND_TITLE,
        s::OUTLINE,
        s::GRAPH,
        s::STORY,
        s::EVIDENCE,
        s::EDGES,
        s::SUBJECTS,
        s::DETAILS,
        s::FOOTER_LABEL,
        s::LEGEND_ALARM,
        s::READ_FIRST,
        s::READ_FIRST_TEXT,
        s::TRAIL,
        s::TRAIL_SUB,
        s::TRAIL_SUB_STATIC,
        s::HOW_TO_READ,
        s::HOW_LEAD,
        s::HOW_JS,
        s::HOW_JS_STORY,
        s::HOW_STATIC,
        s::NOTHING_HERE,
        s::NOT_IN_LEDGER,
        s::RECEIPT_DETAILS,
        s::EVIDENCE_LEAD,
        s::WALKTHROUGH,
        s::TAB_TRAIL,
        s::TAB_OUTLINE,
        s::TAB_EVIDENCE,
        s::THEME_BUTTON,
        s::BRAND_TAG,
        s::BRAND_LABEL,
    ] {
        check_words(t, t);
    }
    for (_, w, m) in s::LEGEND_TAGS {
        check_words(w, w);
        check_words(m, m);
    }
    for code in [
        "block_not_recorded",
        "inject_not_recorded",
        "refusal_not_recorded",
        "store_strike_not_recorded",
        "undo_result_not_recorded",
        "no_occurrences",
        "files_not_reread",
        "no_check",
        "never_observed",
        "other_ledgers",
    ] {
        for signed_only in [false, true] {
            check_words(code, s::gap_short(code, signed_only).expect("a short line"));
        }
    }
    for k in [
        NodeKind::Occurrence,
        NodeKind::Verdict,
        NodeKind::Check,
        NodeKind::Use,
        NodeKind::Route,
        NodeKind::Claim,
        NodeKind::Session,
        NodeKind::Location,
        NodeKind::Source,
        NodeKind::Act,
    ] {
        check_words("plural", &s::plural(k));
    }
    for c in s::COMMANDS {
        check_words(c, c);
    }
    for (_, t) in s::LEGEND {
        check_words(t, t);
    }
    for st in [
        Standing::Recorded,
        Standing::Declared,
        Standing::Local,
        Standing::Derived,
        Standing::NotObserved,
        Standing::Undecided,
        Standing::NotTested,
        Standing::NotRecorded,
        Standing::NotShown,
    ] {
        check_words("standing", s::standing_words(st));
        check_words("standing tag", s::standing_tag(st).unwrap_or(""));
    }
    for st in [
        Stage::Origin,
        Stage::Found,
        Stage::Action,
        Stage::Output,
        Stage::Now,
    ] {
        check_words("stage", s::stage_words(st));
        check_words("stage", s::stage_question(st));
        let (a, b) = s::trail_stage(st);
        check_words("trail stage", a);
        check_words("trail stage", b);
        let (a, b) = s::outline_stage(st);
        check_words("outline stage", a);
        check_words("outline stage", b);
    }
    for c in [Class::Signed, Class::Declared, Class::Local, Class::None] {
        check_words("class", s::class_words(c));
    }
    for c in [
        Chain::Ok,
        Chain::UncheckedTail,
        Chain::Failed,
        Chain::NotRun,
        Chain::Unsigned,
    ] {
        check_words("chain", s::chain_words(c));
        check_words("chain", s::chain_tag(c).unwrap_or(""));
    }
    for b in [TimeBasis::Probe, TimeBasis::Inherited, TimeBasis::None] {
        check_words("basis", s::basis_words(b));
    }
    for k in [
        EdgeKind::MadeIn,
        EdgeKind::Judged,
        EdgeKind::CorrectedBy,
        EdgeKind::Acted,
        EdgeKind::StruckAt,
        EdgeKind::FoundAt,
        EdgeKind::CopiedFrom,
        EdgeKind::SamePlace,
        EdgeKind::SeenAgain,
        EdgeKind::CheckedAgainst,
        EdgeKind::UsesClaim,
        EdgeKind::Declares,
        EdgeKind::CheckedOn,
        EdgeKind::ControlFor,
        EdgeKind::DeclaredUntested,
        EdgeKind::Gap,
        EdgeKind::Folds,
    ] {
        check_words("edge phrase", s::edge_phrase(k));
    }
    check_words("kind", s::kind_words(NodeKind::Gap));
    for st in [
        Status::Struck,
        Status::ErratumActive,
        Status::CorrectionTakenBack,
        Status::StrikeUndone,
        Status::Contradicted,
        Status::NoContradiction,
        Status::Found,
        Status::NotObserved,
        Status::Incomplete,
        Status::NoCheck,
        Status::Listed,
        Status::Overview,
    ] {
        check_words("status", &s::status_words(st));
    }
    // the script's string literals and the stylesheet's content values
    for lit in js_literals(VIEWER_JS) {
        check_words("viewer.js literal", &lit);
    }
    let mut rest = VIEWER_CSS;
    while let Some(i) = rest.find("content:") {
        rest = &rest[i + 8..];
        if let Some(q) = rest.find('"') {
            let end = rest[q + 1..].find('"').unwrap();
            check_words("viewer.css content", &rest[q + 1..q + 1 + end]);
        }
    }
    // the text a reader sees in each fixture's page and drawing
    for n in NAMES {
        let d = load(n);
        check_words(&format!("{n} html"), &visible_text(&to_html(&d)));
        check_words(&format!("{n} svg"), &visible_text(&to_svg(&d)));
    }
    // the page says what it is
    let html = visible_text(&to_html(&load("claim-struck")));
    assert!(html.contains("An empty space is not evidence of absence."));
    assert!(html.contains("An empty space is not evidence that nothing happened."));
    let svg = visible_text(&to_svg(&load("claim-struck")));
    assert!(svg.contains("what this ledger recorded"));
}

#[test]
fn t12_no_public_item_named_ok_passed_or_clean() {
    for f in [
        "lib.rs",
        "esc.rs",
        "strings.rs",
        "layout.rs",
        "svg.rs",
        "html.rs",
        "fonts.rs",
    ] {
        let src = fs::read_to_string(format!("{}/src/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for line in src.lines() {
            let l = line.trim_start();
            for kw in [
                "pub fn ",
                "pub const ",
                "pub struct ",
                "pub enum ",
                "pub mod ",
            ] {
                if let Some(rest) = l.strip_prefix(kw) {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    assert!(
                        !["ok", "passed", "clean"].contains(&name.as_str()),
                        "{f}: pub item {name}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_failure_bar_is_drawn_and_cannot_be_dismissed() {
    let mut d = load("claim-struck");
    d.ledger.verify = VerifyState::Failed;
    d.ledger.failures = vec![Failure {
        step: 2,
        at: "#9".into(),
        message: "hash chain broken".into(),
    }];
    let html = to_html(&d);
    assert!(html.contains("<div class=\"bar\" role=\"alert\">"));
    assert!(html.contains("hash chain broken"));
    assert!(!html.contains("dismiss"));
    d.ledger.verify = VerifyState::NotRun;
    assert!(to_html(&d).contains(s::NOT_RUN_BAR));
}

#[test]
fn redacted_pages_say_so() {
    let html = to_html(&load("redacted"));
    assert!(
        html.contains("redacted because the ledger&#39;s configuration does not store excerpts")
            || html.contains("redacted because the ledger's configuration")
    );
    assert!(html.contains(s::REDACT_NOTE));
}

#[test]
fn unused_class_import_guard() {
    // keeps the imports above honest if a test is removed
    let _ = (Class::None, Status::Overview);
}

// ---------------------------------------------------------------------------------------------
// brand compliance (website/brand.html), over the generated page and its stylesheet
// ---------------------------------------------------------------------------------------------

/// (selector, body) of every style rule, at-rules flattened (`@media` bodies are read, `@keyframes` steps too).
fn css_rules(css: &str) -> Vec<(String, String)> {
    fn walk(css: &str, out: &mut Vec<(String, String)>) {
        let b: Vec<char> = css.chars().collect();
        let mut i = 0;
        while i < b.len() {
            let start = i;
            while i < b.len() && b[i] != '{' && b[i] != ';' {
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            if b[i] == ';' {
                i += 1;
                continue;
            }
            let sel: String = b[start..i].iter().collect();
            let (mut depth, body_start) = (1, i + 1);
            i += 1;
            while i < b.len() && depth > 0 {
                match b[i] {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            let body: String = b[body_start..i - 1].iter().collect();
            if sel.trim_start().starts_with('@') && !sel.contains("@font-face") {
                walk(&body, out);
            } else {
                out.push((sel.trim().to_string(), body));
            }
        }
    }
    let mut out = vec![];
    walk(css, &mut out);
    out
}

#[test]
fn brand_css_rules() {
    let rules = css_rules(VIEWER_CSS);
    assert!(rules.len() > 150, "{} rules read", rules.len());
    for (sel, body) in &rules {
        for decl in body.split(';') {
            let Some((prop, val)) = decl.split_once(':') else {
                continue;
            };
            let (prop, val) = (prop.trim(), val.trim());
            // radius 0 everywhere
            if prop.starts_with("border") && prop.contains("radius") {
                assert!(val == "0", "{sel}: {prop}:{val}");
            }
            // no shadows, blur, gradients, tints or transparency, no opacity at all
            for bad in [
                "box-shadow",
                "text-shadow",
                "filter",
                "backdrop-filter",
                "opacity",
                "mix-blend-mode",
            ] {
                assert_ne!(prop, bad, "{sel}: {prop}");
            }
            for bad in [
                "gradient",
                "rgba",
                "hsla",
                "transparent",
                "color-mix",
                "blur(",
            ] {
                assert!(!val.contains(bad), "{sel}: {prop}:{val}");
            }
            // vermilion never on a button, never as a link colour
            if sel.contains(".btn")
                || sel.starts_with("button")
                || sel.contains(".seg")
                || sel == "a"
            {
                assert!(!val.contains("--verm"), "{sel}: vermilion on a control");
            }
            // capitals only in mono labels and stamps: an uppercase transform sits beside the mono face or in a stamp
            if prop == "text-transform" && val == "uppercase" {
                assert!(
                    body.contains("var(--mono)")
                        || sel.contains("stamp")
                        || sel.contains(".tg")
                        || sel.contains(".go"),
                    "{sel}: uppercase outside a mono label"
                );
            }
        }
    }
    // focus: a 3 px carbon-blue outline, 3 px away
    assert!(
        VIEWER_CSS.contains(":focus-visible{outline:3px solid var(--blue);outline-offset:3px}")
    );
    // the brand font stacks, exactly
    assert!(VIEWER_CSS.contains(
        "--sans:\"Libre Franklin\",\"Franklin Gothic Medium\",\"Helvetica Neue\",Arial,sans-serif"
    ));
    assert!(
        VIEWER_CSS.contains("--mono:\"Sometype Mono\",\"SFMono-Regular\",Menlo,Consolas,monospace")
    );
    // radius, shadows and fades are not even named in the page's svg
    for n in NAMES {
        let svg = to_svg(&load(n));
        for bad in [
            "rx=",
            "ry=",
            "opacity",
            "filter",
            "shadow",
            "transparent",
            "Gradient",
        ] {
            assert!(!svg.contains(bad), "{n} svg: {bad}");
        }
    }
}

#[test]
fn brand_colours_are_the_five_plus_supporting_and_documented_dark_values() {
    let allowed: std::collections::BTreeSet<&str> = [
        // paper, ink, carbon blue, vermilion, duplicate yellow
        "#F5F5F0", "#15171A", "#23408E", "#D7381E", "#EFE3A6",
        // sheet, rule, mute, text vermilion
        "#FCFCF8", "#C9CCC4", "#565B63", "#B42C15",
        // dark: ground, sheet, text, rule, mute, blue, vermilion, text vermilion, yellow
        "#101214", "#171A1D", "#E8E8E2", "#3A3D42", "#A3A8AF", "#8FA9F5", "#FF5A3C", "#FF7C64",
        "#E6CF6A",
    ]
    .into_iter()
    .collect();
    for n in NAMES {
        let d = load(n);
        let html = to_html(&d);
        // every colour literal outside the base64 payloads: the stylesheet, the svg, the markup
        for (label, text) in [
            ("css", page_css().to_string()),
            ("svg", to_svg(&d)),
            ("html", strip_raw(&html)),
        ] {
            for bad in ["rgb(", "rgba(", "hsl(", "hsla("] {
                assert!(!text.contains(bad), "{n} {label}: {bad}");
            }
            let b = text.as_bytes();
            for i in 0..b.len().saturating_sub(6) {
                if b[i] == b'#' && text[i + 1..i + 7].chars().all(|c| c.is_ascii_hexdigit()) {
                    let c = text[i..i + 7].to_uppercase();
                    assert!(allowed.contains(c.as_str()), "{n} {label}: colour {c}");
                }
            }
        }
    }
    // and none of the five is missing from the light palette
    let (light, _, dark) = theme_blocks();
    for k in [
        "paper", "ink", "blue", "verm", "yel", "sheet", "rule", "mute", "verm-t",
    ] {
        assert!(allowed.contains(light[k].to_uppercase().as_str()), "{k}");
        assert!(
            allowed.contains(dark[k].to_uppercase().as_str()),
            "dark {k}"
        );
    }
}

#[test]
fn brand_fonts_load_from_data_uris_only() {
    let csp = withsay_lineage_view::csp();
    let directives: Vec<&str> = csp.split("; ").collect();
    assert_eq!(directives.len(), 7, "{csp}");
    for (name, value) in [
        ("default-src", "'none'"),
        ("img-src", "data:"),
        ("font-src", "data:"),
        ("base-uri", "'none'"),
        ("form-action", "'none'"),
    ] {
        assert!(
            directives.contains(&format!("{name} {value}").as_str()),
            "{name}"
        );
    }
    assert!(
        directives
            .iter()
            .any(|d| d.starts_with("script-src 'sha256-"))
    );
    assert!(
        directives
            .iter()
            .any(|d| d.starts_with("style-src 'sha256-"))
    );
    for n in NAMES {
        let html = to_html(&load(n));
        let css = &html[html.find("<style>").unwrap()..html.find("</style>").unwrap()];
        assert_eq!(css.matches("@font-face").count(), FONT_FACES, "{n}");
        assert_eq!(css.matches("src:url(").count(), FONT_FACES, "{n}");
        assert_eq!(
            css.matches("url(data:font/woff2;base64,").count(),
            FONT_FACES,
            "{n}"
        );
        assert!(!css.contains("local("), "{n}");
        // each embedded file really is a woff2 font
        let mut rest = css;
        while let Some(i) = rest.find("base64,") {
            rest = &rest[i + 7..];
            let b64 = &rest[..rest.find(')').unwrap()];
            use base64::{Engine, engine::general_purpose::STANDARD};
            let raw = STANDARD.decode(b64).expect("valid base64");
            assert_eq!(&raw[..4], b"wOF2", "{n}: not a woff2 file");
        }
        // and the whole file stays one offline document
        assert!(!html.contains("<link"), "{n}");
    }
}

#[test]
fn brand_visible_text_has_none_of_the_banned_words() {
    // the brand voice list, whole words, over the text a reader sees in every page and drawing
    let banned = [
        "forgotten",
        "clean",
        "safe",
        "compliant",
        "compliance",
        "gone",
        "erased",
        "purged",
        "removed",
        "passed",
    ];
    for n in NAMES {
        let d = load(n);
        for (label, text) in [
            ("html", visible_text(&to_html(&d))),
            ("svg", visible_text(&to_svg(&d))),
        ] {
            let text = text
                .replace("this does not show the source is gone", "")
                .replace("embeddings of the withdrawn text", "");
            let w = words(&text);
            for b in banned {
                assert!(!w.iter().any(|x| x == b), "{n} {label}: {b}");
            }
            assert!(
                !text.to_lowercase().contains("deleted everywhere"),
                "{n} {label}"
            );
        }
    }
}

#[test]
fn brand_page_voice_and_motion_hooks() {
    let html = to_html(&load("claim-struck"));
    // Withsay.ai capitalised in prose; the logo's wordmark is lowercase
    assert!(html.contains("Withsay.ai changes no model and deletes nothing."));
    assert!(html.contains("with<b>say</b><i>.ai</i>"));
    // the stamp lands, the strike draws: classes the stylesheet animates
    assert!(html.contains("class=\"cover struck\""));
    assert!(html.contains("stamp big c\">STRUCK<"));
    // buttons are never vermilion and every primary action is 40px tall
    assert!(
        VIEWER_CSS.contains(".btn{display:inline-flex;align-items:center;gap:8px;min-height:40px")
    );
}

#[test]
fn fonts_are_licensed_and_noticed() {
    let root = env!("CARGO_MANIFEST_DIR");
    for f in ["OFL-lf.txt", "OFL-sm.txt"] {
        let t = fs::read_to_string(format!("{root}/assets/fonts/{f}")).unwrap();
        assert!(t.contains("SIL OPEN FONT LICENSE Version 1.1"), "{f}");
        // no Reserved Font Name is declared by either project, so the subsets keep the family names
        assert!(
            !t.lines()
                .take(3)
                .any(|l| l.contains("with Reserved Font Name")),
            "{f}"
        );
    }
    let notice = fs::read_to_string(format!("{root}/../../NOTICE")).unwrap();
    for want in ["Libre Franklin", "Sometype Mono", "SIL Open Font License"] {
        assert!(notice.contains(want), "NOTICE names {want}");
    }
}
