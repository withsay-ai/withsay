//! The one SVG drawer. The same markup serves the standalone file (no script, no style element)
//! and the inline graph of the page: light colours are presentation attributes, the page's
//! stylesheet overrides them by class for the dark theme. Hatches, dots and arrowheads are plain
//! `<line>`, `<circle>` and `<path>` geometry: no pattern, marker, use, filter, href or url().
use crate::esc::{cut, text};
use crate::layout::{self, COL_PITCH, LEFT, Layout, NodeBox, PAGE_W};
use crate::strings as s;
use std::fmt::Write;
use withsay_lineage::{Chain, Class, Doc, EdgeKind, Node, NodeKind, Stage, Standing, Status};

pub const INK: &str = "#1c1b19";
pub const SHEET: &str = "#fffdf8";
pub const PAPER: &str = "#f7f4ee";
pub const MUTE: &str = "#5d584d";
pub const BLUE: &str = "#1f4fb5";
pub const VERM: &str = "#b5301a";
pub const YEL: &str = "#f2dd7e";
const MONO: &str = "ui-monospace,Menlo,Consolas,monospace";
const SANS: &str = "system-ui,-apple-system,Segoe UI,sans-serif";

/// Cut lengths (fixed numbers, so a cut depends on length only).
pub const CUT_LABEL: usize = 26;
pub const CUT_TAG: usize = 24;
pub const CUT_NOTE: usize = 20;
pub const CUT_MEMBERS: usize = 6;
pub const CUT_SUBJECT: usize = 90;
pub const CUT_STATEMENT: usize = 110;
pub const CUT_ROW_LABEL: usize = 40;
pub const CUT_ROW_STMT: usize = 60;

macro_rules! p {
    ($o:expr, $($a:tt)*) => { { let _ = write!($o, $($a)*); } };
}

/// The most worrying chain state among a node's evidence.
pub fn node_chain(doc: &Doc, n: &Node) -> Chain {
    let mut best: Option<Chain> = None;
    let rank = |c: Chain| match c {
        Chain::Failed => 4,
        Chain::NotRun => 3,
        Chain::UncheckedTail => 2,
        Chain::Ok => 1,
        Chain::Unsigned => 0,
    };
    for &e in &n.evidence {
        let ev = match doc.evidence.get(e as usize) {
            Some(x) if x.n == e => Some(x),
            _ => doc.evidence.iter().find(|x| x.n == e),
        };
        if let Some(ev) = ev.filter(|ev| best.is_none_or(|b| rank(ev.chain) > rank(b))) {
            best = Some(ev.chain);
        }
    }
    best.unwrap_or(Chain::Ok)
}

pub fn is_alarm(n: &Node) -> bool {
    n.tags
        .iter()
        .any(|t| matches!(t.as_str(), "CONTRADICTED" | "leak_tagged" | "leak_marker"))
}

pub fn field<'a>(n: &'a Node, name: &str) -> Option<&'a str> {
    n.fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Text of the tag line (§9.2 "Tag text").
fn tag_text(n: &Node) -> String {
    match n.standing {
        Standing::Recorded => cut(
            n.tags.first().map_or(s::kind_words(n.kind), |t| t.as_str()),
            CUT_TAG,
        ),
        Standing::NotShown => {
            format!(
                "+{} not shown",
                cut(field(n, "members").unwrap_or("?"), CUT_MEMBERS)
            )
        }
        st => s::standing_tag(st).unwrap_or("").to_string(),
    }
}

/// Third line: a chain notice, or the rule of a check that decided nothing.
fn note_text(doc: &Doc, n: &Node) -> String {
    if let Some(t) = s::chain_tag(node_chain(doc, n)) {
        t.to_string()
    } else if n.standing == Standing::Undecided {
        n.tags.first().map_or(String::new(), |t| cut(t, CUT_NOTE))
    } else {
        String::new()
    }
}

/// The accessible description of a node: its `<title>` (`button == false`) or the name of its
/// outline button (`button == true`), which starts with the visible text so the name contains it.
pub fn node_name(doc: &Doc, n: &Node, button: bool) -> String {
    let mut o = if button {
        let mut v = format!("{} {}", s::stage_words(n.stage), n.label);
        if !n.tags.is_empty() {
            v.push(' ');
            v.push_str(&n.tags.join(", "));
        }
        v.push_str(", ");
        v.push_str(s::standing_words(n.standing));
        v
    } else {
        let mut v = format!(
            "{}, {}, {}",
            s::stage_words(n.stage),
            n.label,
            s::standing_words(n.standing)
        );
        for t in &n.tags {
            v.push_str(", ");
            v.push_str(t);
        }
        v
    };
    let mut receipt = String::from("no receipt");
    for &e in &n.evidence {
        if let Some(ev) = doc.evidence.iter().find(|x| x.n == e) {
            match ev.index {
                Some(i) => receipt = format!("receipt #{i}"),
                None if receipt == "no receipt" => receipt = "unsigned, no receipt".into(),
                None => {}
            }
            if ev.index.is_some() {
                break;
            }
        }
    }
    o.push_str(", ");
    o.push_str(&receipt);
    o.push_str(", ");
    o.push_str(s::chain_words(node_chain(doc, n)));
    o
}

#[allow(clippy::too_many_arguments)]
fn rect(
    o: &mut String,
    cls: &str,
    fill: &str,
    stroke: &str,
    sw: &str,
    dash: &str,
    b: (i32, i32, i32, i32),
) {
    let d = if dash.is_empty() {
        String::new()
    } else {
        format!(" stroke-dasharray=\"{dash}\"")
    };
    p!(
        o,
        "<rect class=\"{cls}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"3\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{sw}\"{d}/>",
        b.0,
        b.1,
        b.2,
        b.3
    );
}

/// The outline marks of one standing, as geometry (§9.2).
pub fn shapes(st: Standing, alarm: bool, x: i32, y: i32, w: i32, h: i32) -> String {
    let (sw, col) = if alarm { ("2.5", VERM) } else { ("1.5", INK) };
    let mut o = String::new();
    let full = (x, y, w, h);
    match st {
        Standing::Recorded => rect(&mut o, "bx", SHEET, col, sw, "", full),
        Standing::Declared => {
            rect(&mut o, "bx", SHEET, col, "1", "", full);
            rect(
                &mut o,
                "bx2",
                "none",
                col,
                "1",
                "",
                (x + 3, y + 3, w - 6, h - 6),
            );
        }
        Standing::Local => rect(&mut o, "bx", SHEET, col, sw, "5 3", full),
        Standing::NotObserved => rect(&mut o, "bx open", PAPER, col, sw, "1.5 3", full),
        Standing::Undecided => {
            rect(&mut o, "bx open", PAPER, col, sw, "1.5 3", full);
            for gy in (7..h).step_by(14) {
                for gx in (7..w).step_by(14) {
                    p!(
                        o,
                        "<circle class=\"dt\" cx=\"{}\" cy=\"{}\" r=\"1\" fill=\"{MUTE}\"/>",
                        x + gx,
                        y + gy
                    );
                }
            }
        }
        Standing::NotTested => {
            rect(&mut o, "bx open", PAPER, col, sw, "1.5 3", full);
            for c in (10..w + h).step_by(10) {
                let sx = c.min(w);
                let ex = c - c.min(h);
                p!(
                    o,
                    "<line class=\"ht\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{MUTE}\" stroke-width=\"0.6\"/>",
                    x + sx,
                    y + c - sx,
                    x + ex,
                    y + c.min(h)
                );
            }
        }
        Standing::Derived => {
            rect(&mut o, "bx", SHEET, col, sw, "", full);
            p!(
                o,
                "<line class=\"tr\" x1=\"{x}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"{col}\" stroke-width=\"5\"/>",
                x + w
            );
        }
        Standing::NotRecorded => {
            p!(
                o,
                "<rect class=\"hit\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"transparent\" stroke=\"none\"/>"
            );
            p!(
                o,
                "<path class=\"bk\" d=\"M{} {y} L{x} {y} L{x} {} L{} {}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"{sw}\"/>",
                x + 8,
                y + h,
                x + 8,
                y + h
            );
            p!(
                o,
                "<path class=\"bk\" d=\"M{} {y} L{} {y} L{} {} L{} {}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"{sw}\"/>",
                x + w - 8,
                x + w,
                x + w,
                y + h,
                x + w - 8,
                y + h
            );
        }
        Standing::NotShown => {
            rect(&mut o, "bx st", SHEET, col, "1", "", (x + 6, y + 6, w, h));
            rect(&mut o, "bx st", SHEET, col, "1", "", (x + 3, y + 3, w, h));
            rect(&mut o, "bx", SHEET, col, sw, "", full);
        }
    }
    o
}

fn open_arrow(o: &mut String, end: (i32, i32), dir: (i32, i32), open: bool, col: &str) {
    let (dx, dy) = dir;
    let b1 = (end.0 - 7 * dx - 3 * dy, end.1 - 7 * dy + 3 * dx);
    let b2 = (end.0 - 7 * dx + 3 * dy, end.1 - 7 * dy - 3 * dx);
    if open {
        p!(
            o,
            "<path class=\"ar ao\" d=\"M{} {} L{} {} L{} {}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.2\"/>",
            b1.0,
            b1.1,
            end.0,
            end.1,
            b2.0,
            b2.1
        );
    } else {
        p!(
            o,
            "<path class=\"ar\" d=\"M{} {} L{} {} L{} {} Z\" fill=\"{col}\" stroke=\"{col}\" stroke-width=\"1\"/>",
            end.0,
            end.1,
            b1.0,
            b1.1,
            b2.0,
            b2.1
        );
    }
}

fn sign(v: i32) -> i32 {
    v.signum()
}

/// `d` for a polyline; with `gap` the longest segment is broken in the middle and a `?` is returned.
fn path_d(pts: &[(i32, i32)], gap: bool) -> (String, Option<(i32, i32)>) {
    let seg_len = |i: usize| (pts[i + 1].0 - pts[i].0).abs() + (pts[i + 1].1 - pts[i].1).abs();
    let mut best = None;
    if gap {
        for i in 0..pts.len().saturating_sub(1) {
            if seg_len(i) >= 24 && best.is_none_or(|b| seg_len(i) > seg_len(b)) {
                best = Some(i);
            }
        }
    }
    let mut d = String::new();
    let mut q = None;
    for (i, pt) in pts.iter().enumerate() {
        if i == 0 {
            p!(d, "M{} {}", pt.0, pt.1);
            continue;
        }
        if best == Some(i - 1) {
            let a = pts[i - 1];
            let (ux, uy) = (sign(pt.0 - a.0), sign(pt.1 - a.1));
            let l = seg_len(i - 1);
            let m = (a.0 + ux * l / 2, a.1 + uy * l / 2);
            p!(
                d,
                " L{} {} M{} {}",
                m.0 - ux * 6,
                m.1 - uy * 6,
                m.0 + ux * 6,
                m.1 + uy * 6
            );
            q = Some(m);
        }
        p!(d, " L{} {}", pt.0, pt.1);
    }
    (d, q)
}

fn edge_group(doc: &Doc, lay: &Layout, i: usize) -> String {
    let e = &doc.edges[i];
    let target = doc.nodes.iter().find(|n| n.id == e.to);
    let faint = target.is_some_and(|n| {
        matches!(
            n.standing,
            Standing::NotObserved | Standing::Undecided | Standing::NotTested
        )
    });
    let dash = if e.class == Class::Local {
        " stroke-dasharray=\"5 3\""
    } else if faint {
        " stroke-dasharray=\"1.5 3\""
    } else {
        ""
    };
    let sw = if e.kind == EdgeKind::Folds {
        "0.8"
    } else {
        "1.2"
    };
    let gap = e.class == Class::None;
    let mut o = String::new();
    p!(
        o,
        "<g class=\"ed c-{} k-{}\" data-edge=\"{i}\">",
        e.class.as_str(),
        e.kind.as_str()
    );
    for ep in lay.edges.iter().filter(|x| x.edge == i) {
        let (d, q) = path_d(&ep.points, gap);
        p!(
            o,
            "<path class=\"ln\" d=\"{d}\" fill=\"none\" stroke=\"{INK}\" stroke-width=\"{sw}\"{dash}/>"
        );
        if let Some(m) = q {
            p!(
                o,
                "<text class=\"qm\" x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"10\" font-family=\"{MONO}\" fill=\"{INK}\">?</text>",
                m.0,
                m.1 + 4
            );
        }
        let last = ep.points[ep.points.len() - 1];
        let before = ep.points[ep.points.len() - 2];
        let ends_here = ep.stub.as_ref().is_none_or(|s| !s.at_source);
        if ends_here {
            let dir = (sign(last.0 - before.0), sign(last.1 - before.1));
            open_arrow(&mut o, last, dir, e.class == Class::Declared, INK);
        }
        if let Some(st) = &ep.stub {
            let c = if st.at_source { last } else { ep.points[0] };
            p!(
                o,
                "<circle class=\"mk\" cx=\"{}\" cy=\"{}\" r=\"8\" fill=\"{SHEET}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
                c.0,
                c.1
            );
            p!(
                o,
                "<text class=\"mn\" x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"9\" font-family=\"{MONO}\" fill=\"{INK}\">{}</text>",
                c.0,
                c.1 + 3,
                st.n
            );
        }
    }
    o.push_str("</g>");
    o
}

fn node_group(doc: &Doc, k: usize, b: &NodeBox) -> String {
    let n = &doc.nodes[k];
    let alarm = is_alarm(n);
    let struck = n.kind == NodeKind::Claim && doc.status == Status::Struck;
    let chain = node_chain(doc, n);
    let mut o = String::new();
    p!(
        o,
        "<g id=\"n-{k}\" data-node=\"{k}\" class=\"nd s-{} k-{}{}{}\">",
        n.standing.as_str(),
        n.kind.as_str(),
        if alarm { " alarm" } else { "" },
        if struck { " struck" } else { "" }
    );
    p!(o, "<title>{}</title>", text(&node_name(doc, n, false)));
    let desc: Vec<String> = n.fields.iter().map(|(a, v)| format!("{a}: {v}")).collect();
    p!(o, "<desc>{}</desc>", text(&desc.join("; ")));
    o.push_str(&shapes(n.standing, alarm, b.x, b.y, b.w, b.h));
    p!(
        o,
        "<rect class=\"hlr\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"3\" fill=\"{YEL}\" opacity=\"0\"/>",
        b.x,
        b.y,
        b.w,
        b.h
    );
    p!(
        o,
        "<rect class=\"ring\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"5\" fill=\"none\" stroke=\"{BLUE}\" stroke-width=\"3\" opacity=\"0\"/>",
        b.x - 4,
        b.y - 4,
        b.w + 8,
        b.h + 8
    );
    if matches!(chain, Chain::Failed | Chain::NotRun | Chain::UncheckedTail) {
        p!(
            o,
            "<path class=\"nt\" d=\"M{} {} L{} {} L{} {} Z\" fill=\"{INK}\"/>",
            b.x,
            b.y + 8,
            b.x + 8,
            b.y + b.h / 2,
            b.x,
            b.y + b.h - 8
        );
    }
    p!(
        o,
        "<text class=\"sq\" x=\"{}\" y=\"{}\" font-size=\"10\" font-family=\"{MONO}\" fill=\"{MUTE}\">#{}</text>",
        b.x + 10,
        b.y + 15,
        n.seq
    );
    p!(
        o,
        "<text class=\"tg\" x=\"{}\" y=\"{}\" font-size=\"10\" font-family=\"{MONO}\" fill=\"{INK}\">{}</text>",
        b.x + 44,
        b.y + 15,
        text(&tag_text(n))
    );
    let deco = if struck {
        " text-decoration=\"line-through\""
    } else {
        ""
    };
    p!(
        o,
        "<text class=\"lb\" x=\"{}\" y=\"{}\" font-size=\"12\" font-family=\"{SANS}\" fill=\"{INK}\"{deco}>{}</text>",
        b.x + 10,
        b.y + 31,
        text(&cut(&n.label, CUT_LABEL))
    );
    let note = note_text(doc, n);
    if !note.is_empty() {
        p!(
            o,
            "<text class=\"nn\" x=\"{}\" y=\"{}\" font-size=\"9\" font-family=\"{MONO}\" fill=\"{MUTE}\">{}</text>",
            b.x + 10,
            b.y + 43,
            text(&note)
        );
    }
    o.push_str("</g>");
    o
}

/// Column headings, edges, nodes (no `<svg>` wrapper).
pub fn graph_body(doc: &Doc, lay: &Layout) -> String {
    let mut o = String::new();
    o.push_str("<g class=\"cols\">");
    for st in [
        Stage::Origin,
        Stage::Found,
        Stage::Action,
        Stage::Output,
        Stage::Now,
    ] {
        p!(
            o,
            "<text class=\"ch\" x=\"{}\" y=\"18\" font-size=\"11\" font-family=\"{SANS}\" fill=\"{MUTE}\">{}</text>",
            LEFT + i32::from(layout::column(st)) * COL_PITCH,
            text(&format!(
                "{}: {}",
                s::stage_words(st),
                s::stage_question(st)
            ))
        );
    }
    o.push_str("</g><g class=\"edges\">");
    for i in 0..doc.edges.len() {
        if lay.edges.iter().any(|e| e.edge == i) {
            o.push_str(&edge_group(doc, lay, i));
        }
    }
    o.push_str("</g><g class=\"nodes\">");
    for (k, b) in lay.nodes.iter().enumerate() {
        o.push_str(&node_group(doc, k, b));
    }
    o.push_str("</g>");
    o
}

/// The inline graph of the page (an `<svg>` with the contract id).
pub fn graph_svg(doc: &Doc, lay: &Layout) -> String {
    format!(
        "<svg id=\"wl-graph\" class=\"wl-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" aria-hidden=\"true\" focusable=\"false\">{}</svg>",
        graph_body(doc, lay),
        w = lay.width,
        h = lay.height
    )
}

/// Legend swatches, three per row; returns the markup and its height.
fn legend(y0: i32) -> (String, i32) {
    let mut o = String::new();
    p!(
        o,
        "<text class=\"lg\" x=\"{LEFT}\" y=\"{}\" font-size=\"12\" font-family=\"{SANS}\" fill=\"{INK}\">{}</text>",
        y0 + 12,
        s::LEGEND_TITLE
    );
    let mut y = y0 + 24;
    let mut items: Vec<(Standing, bool, &str)> =
        s::LEGEND.iter().map(|(st, t)| (*st, false, *t)).collect();
    items.push((Standing::Recorded, true, s::LEGEND_ALARM));
    for (i, (st, alarm, label)) in items.iter().enumerate() {
        let (cx, cy) = (LEFT + (i as i32 % 3) * 400, y + (i as i32 / 3) * 28);
        o.push_str(&shapes(*st, *alarm, cx, cy, 36, 18));
        p!(
            o,
            "<text x=\"{}\" y=\"{}\" font-size=\"11\" font-family=\"{SANS}\" fill=\"{INK}\">{}</text>",
            cx + 46,
            cy + 13,
            text(label)
        );
    }
    y += 3 * 28;
    (o, y - y0)
}

fn wrap(t: &str, n: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for w in t.split(' ') {
        let cur = lines.last_mut().expect("one line");
        if !cur.is_empty() && cur.len() + 1 + w.len() > n {
            lines.push(w.to_string());
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
    }
    lines
}

pub fn verify_line(doc: &Doc) -> String {
    use withsay_lineage::{GitRemote, Rekor, VerifyState};
    let l = &doc.ledger;
    let rekor = match l.anchor.rekor {
        Rekor::None => "rekor: none",
        Rekor::StoredOk => "rekor: stored, offline check ok",
        Rekor::StoredFailed => "rekor: stored, offline check failed",
    };
    let git = match l.anchor.git_remote {
        GitRemote::NotChecked => "git remote: not checked",
        GitRemote::None => "git remote: none",
    };
    let head = match l.verify {
        VerifyState::Ok => format!(
            "ledger verified: {} entries, {} after the last checkpoint",
            doc.input.entries, l.unchecked_tail
        ),
        VerifyState::Failed => format!(
            "ledger verification failed: {} failure(s) listed",
            l.failures.len()
        ),
        VerifyState::NotRun => "ledger verification was not run".to_string(),
    };
    format!("{head} · anchors: {git}; {rekor}")
}

/// `--format svg`: the same drawing with the header and a legend inside, no script, no style.
pub fn standalone(doc: &Doc, lay: &Layout) -> String {
    let head_h = 150;
    let hdr = withsay_lineage::HEADER;
    let (leg, leg_h) = legend(0);
    let overview = doc.nodes.is_empty();
    let rows = if overview {
        doc.subjects.len() as i32 * 18 + 40
    } else {
        lay.height
    };
    let h = head_h + rows + leg_h + 60;
    let mut o = String::new();
    p!(o, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    p!(
        o,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{PAGE_W}\" height=\"{h}\" viewBox=\"0 0 {PAGE_W} {h}\" role=\"img\">"
    );
    p!(
        o,
        "<title>{}</title>",
        text(&format!("{}: {}", s::TITLE, doc.subject.label))
    );
    p!(
        o,
        "<desc>{}</desc>",
        text(&format!("{} {}", doc.statement, hdr))
    );
    p!(
        o,
        "<rect width=\"{PAGE_W}\" height=\"{h}\" fill=\"{PAPER}\"/>"
    );
    let t = |o: &mut String, y: i32, size: i32, fill: &str, body: &str| {
        p!(
            o,
            "<text x=\"{LEFT}\" y=\"{y}\" font-size=\"{size}\" font-family=\"{SANS}\" fill=\"{fill}\">{}</text>",
            text(body)
        );
    };
    t(
        &mut o,
        30,
        20,
        INK,
        &format!("{} ({})", s::TITLE, s::SUBTITLE),
    );
    t(
        &mut o,
        54,
        13,
        INK,
        &format!(
            "{}: {}",
            doc.subject.kind.as_str(),
            cut(&doc.subject.label, CUT_SUBJECT)
        ),
    );
    t(&mut o, 74, 13, INK, &cut(&doc.statement, CUT_STATEMENT));
    t(&mut o, 94, 11, MUTE, &verify_line(doc));
    for (i, l) in wrap(hdr, 160).iter().enumerate() {
        t(&mut o, 114 + 16 * i as i32, 11, MUTE, l);
    }
    if overview {
        for (i, r) in doc.subjects.iter().enumerate() {
            let line = format!(
                "{}  {}  {}  {}",
                r.kind.as_str(),
                cut(&r.label, CUT_ROW_LABEL),
                s::status_words(r.status),
                cut(&r.statement, CUT_ROW_STMT)
            );
            t(&mut o, head_h + 18 * i as i32 + 10, 11, INK, &line);
        }
    } else {
        p!(
            o,
            "<g transform=\"translate(0,{head_h})\">{}</g>",
            graph_body(doc, lay)
        );
    }
    p!(
        o,
        "<g transform=\"translate(0,{})\">{leg}</g>",
        head_h + rows + 16
    );
    t(
        &mut o,
        h - 14,
        10,
        MUTE,
        &format!("{} log_sha256 {}", s::UNSIGNED_SHORT, doc.input.log_sha256),
    );
    o.push_str("</svg>\n");
    o
}

/// The legend as a small inline drawing for the page header.
pub fn legend_svg() -> String {
    let (body, h) = legend(0);
    format!(
        "<svg class=\"wl-legend\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {PAGE_W} {h}\" width=\"{PAGE_W}\" height=\"{h}\" aria-hidden=\"true\" focusable=\"false\">{body}</svg>"
    )
}
