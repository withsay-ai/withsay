//! The single-file page (design §9.3, §9.6, visual language: the withsay.ai brand guide). Complete
//! and readable with scripts off: cover, the five-column trail (stacks are `<details>`), the
//! outline, the evidence, the walkthrough list and the footer are all static. The script only adds
//! interaction. Every ledger string goes through `esc` here and is never rewritten on the way.
use crate::esc::{attr, cut, json_island, text};
use crate::fonts::font_css;
use crate::strings as s;
use crate::svg::{field, is_alarm, node_chain, verify_line};
use crate::{VIEWER_CSS, VIEWER_JS};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::LazyLock;
use withsay_lineage::{
    Doc, Evidence, GitRemote, Node, NodeKind, RedactedBy, Rekor, Stage, Standing, Status,
    TimeBasis, VerifyState,
};

pub const CUT_LINK: usize = 40;

const STAGES: [Stage; 5] = [
    Stage::Origin,
    Stage::Found,
    Stage::Action,
    Stage::Output,
    Stage::Now,
];

macro_rules! p {
    ($o:expr, $($a:tt)*) => { { let _ = write!($o, $($a)*); } };
}

fn csp_hash(bytes: &[u8]) -> String {
    let hex = withsay_core::sha256_hex(bytes);
    let raw: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex digest"))
        .collect();
    format!("'sha256-{}'", B64.encode(raw))
}

static PAGE_CSS: LazyLock<String> = LazyLock::new(|| format!("{}{}", font_css(), VIEWER_CSS));

/// The exact bytes of the page's one `<style>`: the embedded fonts, then the stylesheet.
pub fn page_css() -> &'static str {
    &PAGE_CSS
}

static CSP: LazyLock<String> = LazyLock::new(|| {
    format!(
        "default-src 'none'; script-src {}; style-src {}; img-src data:; font-src data:; base-uri 'none'; form-action 'none'",
        csp_hash(VIEWER_JS.as_bytes()),
        csp_hash(page_css().as_bytes())
    )
});

/// The CSP value for the two inline blocks (fonts load from `data:` only).
pub fn csp() -> String {
    CSP.clone()
}

// ---------------------------------------------------------------------------------------------
// small vocabulary
// ---------------------------------------------------------------------------------------------

fn is_gap(n: &Node) -> bool {
    n.kind == NodeKind::Gap
}

fn has_tag(n: &Node, names: &[&str]) -> bool {
    n.tags.iter().any(|t| names.contains(&t.as_str()))
}

/// (word, class) of the stamp a node carries, if any. Colour never stands alone: the word is the stamp.
fn stamp_of(n: &Node) -> Option<(&'static str, &'static str)> {
    if has_tag(n, &["CONTRADICTED"]) {
        Some(("CONTRADICTED", "c"))
    } else if has_tag(n, &["leak_marker", "leak_tagged"]) {
        Some(("FOUND", "c"))
    } else if has_tag(n, &["VERIFIED", "control_found"]) {
        Some(("VERIFIED", "v"))
    } else if n.standing == Standing::NotObserved {
        Some(("UNWITNESSED", "s"))
    } else {
        None
    }
}

/// (class, word) of the standing tag.
fn tag_of(st: Standing) -> (&'static str, &'static str) {
    match st {
        Standing::Recorded => ("s", "SIGNED"),
        Standing::Local => ("u", "UNSIGNED"),
        Standing::Declared => ("d", "DECLARED"),
        Standing::Derived => ("m", "SUMMARY"),
        Standing::NotObserved => ("m", "NOT OBSERVED"),
        Standing::Undecided => ("m", "CHECKED, NOTHING DECIDED"),
        Standing::NotTested => ("m", "NOT TESTED"),
        Standing::NotRecorded => ("m", "NOT RECORDED"),
        Standing::NotShown => ("m", "NOT SHOWN"),
    }
}

fn stamp_html(n: &Node) -> String {
    stamp_of(n).map_or(String::new(), |(w, c)| {
        format!("<span class=\"stamp {c}\">{w}</span>")
    })
}

/// Everything after the stamp on a row, as (class, text): the standing tag, the rule of an undecided
/// check, the chain notice.
fn tag_list(doc: &Doc, n: &Node) -> Vec<(&'static str, String)> {
    let mut v = vec![];
    if n.kind == NodeKind::Erratum {
        v.push(("d", "ERRATUM".to_string()));
    } else {
        let (c, w) = tag_of(n.standing);
        v.push((c, w.to_string()));
    }
    if let (Standing::Undecided, Some(t)) = (n.standing, n.tags.first()) {
        v.push(("m", t.clone()));
    }
    if let Some(t) = s::chain_tag(node_chain(doc, n)) {
        v.push(("m", t.to_string()));
    }
    v
}

/// The tags as spans. A space between them keeps the visible text readable as one phrase, so that
/// a row's accessible name can begin with exactly what is shown.
fn tags_html(doc: &Doc, n: &Node) -> String {
    tag_list(doc, n)
        .iter()
        .map(|(c, t)| format!("<span class=\"tg {c}\">{}</span>", text(t)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn time_text(ev: &Evidence) -> String {
    match (&ev.time, ev.time_basis) {
        (Some(t), TimeBasis::Probe) if !t.starts_with("1970-01-01T00:00:00") => t.clone(),
        (Some(t), TimeBasis::Inherited) if !t.starts_with("1970-01-01T00:00:00") => {
            format!("{t} ({})", s::DERIVED_TIME)
        }
        _ => s::NO_TIME.to_string(),
    }
}

/// `2026-12-10T09:20:11Z` exactly: split into a date and a time. Anything else is shown whole.
fn split_time(t: &str) -> Vec<String> {
    let b = t.as_bytes();
    let shape = b"dddd-dd-ddTdd:dd:ddZ";
    let ok = b.len() == shape.len()
        && b.iter().zip(shape).all(|(c, s)| match s {
            b'd' => c.is_ascii_digit(),
            s => c == s,
        });
    if ok {
        vec![t[..10].to_string(), format!("{} UTC", &t[11..16])]
    } else {
        vec![t.to_string()]
    }
}

/// The lines under a ledger position in the outline: the time of the first evidence at that position.
fn when_lines(doc: &Doc, n: &Node) -> Vec<String> {
    let owner = doc
        .nodes
        .iter()
        .find(|x| x.seq == n.seq && !x.evidence.is_empty());
    let ev = owner
        .and_then(|o| doc.evidence.iter().find(|e| e.n == o.evidence[0]))
        .filter(|e| {
            e.time_basis != TimeBasis::None
                && e.time
                    .as_deref()
                    .is_some_and(|t| !t.starts_with("1970-01-01T00:00:00"))
        });
    let Some(ev) = ev else { return vec![] };
    let mut v = split_time(ev.time.as_deref().unwrap_or(""));
    if ev.time_basis == TimeBasis::Inherited {
        v.push(s::DERIVED_TIME.to_string());
    }
    v
}

fn short_gap(doc: &Doc, n: &Node) -> String {
    field(n, "code")
        .and_then(|c| s::gap_short(c, doc.input.signed_only))
        .map_or_else(|| n.label.clone(), String::from)
}

fn link(doc: &Doc, k: usize) -> String {
    format!(
        "<button type=\"button\" class=\"lnk\" data-node=\"{k}\" disabled>{}</button>",
        text(&cut(&doc.nodes[k].label, CUT_LINK))
    )
}

// ---------------------------------------------------------------------------------------------
// top bar and cover
// ---------------------------------------------------------------------------------------------

fn logo() -> &'static str {
    "<svg class=\"sym\" viewBox=\"0 0 64 64\" aria-hidden=\"true\" focusable=\"false\"><path class=\"mw\" d=\"M5 15 14 46 23 23 32 46 41 15\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"8\" stroke-linejoin=\"miter\" stroke-miterlimit=\"2\" pathLength=\"1\"/><path class=\"sk\" d=\"M45.5 60 59.5 4\" stroke-width=\"6.5\" pathLength=\"1\"/></svg>"
}

fn top_bar() -> String {
    let mut o = String::from("<header class=\"top\"><div class=\"wrap\">");
    p!(
        o,
        "<button type=\"button\" id=\"wl-brand\" class=\"brand go\" disabled>{}<span class=\"wm\">with<b>say</b><i>.ai</i></span> <span class=\"wm-tag\">{}</span></button>",
        logo(),
        s::BRAND_TAG
    );
    p!(
        o,
        "<div id=\"wl-tabs\" class=\"seg jsonly\" role=\"group\" aria-label=\"View\"><button type=\"button\" class=\"btn\" data-view=\"trail\" aria-pressed=\"true\">{}</button><button type=\"button\" class=\"btn\" data-view=\"outline\" aria-pressed=\"false\">{}</button><button type=\"button\" class=\"btn\" data-view=\"evidence\" aria-pressed=\"false\">{}</button></div>",
        s::TAB_TRAIL,
        s::TAB_OUTLINE,
        s::TAB_EVIDENCE
    );
    p!(
        o,
        "<div class=\"tools jsonly\"><button type=\"button\" id=\"wl-theme\" class=\"btn\">{}</button></div></div></header>",
        s::THEME_BUTTON
    );
    o
}

fn status_stamp(doc: &Doc) -> (String, &'static str) {
    let word = s::status_words(doc.status).to_uppercase();
    let class = match doc.status {
        Status::Struck | Status::Contradicted | Status::Found | Status::FoundAgain => "c",
        _ => "s",
    };
    (word, class)
}

fn anchor_text(doc: &Doc) -> String {
    let a = &doc.ledger.anchor;
    let mut v = vec![];
    match a.git_remote {
        GitRemote::NotChecked => v.push("git remote not checked".to_string()),
        GitRemote::None => {}
    }
    match a.rekor {
        Rekor::None => {}
        Rekor::StoredOk => v.push("rekor stored, offline check ok".into()),
        Rekor::StoredFailed => v.push("rekor stored, offline check failed".into()),
    }
    if v.is_empty() {
        "none".into()
    } else {
        v.join("; ")
    }
}

fn meta_item(o: &mut String, k: &str, v: &str, ok: bool) {
    p!(
        o,
        "<div><dt class=\"fl\">{k}</dt><dd{}>{v}</dd></div>",
        if ok { " class=\"ok\"" } else { "" }
    );
}

fn cover(doc: &Doc) -> String {
    let struck = matches!(
        doc.status,
        Status::Struck | Status::Contradicted | Status::Found | Status::FoundAgain
    );
    let (word, class) = status_stamp(doc);
    let mut o = String::new();
    p!(
        o,
        "<section id=\"wl-header\" class=\"cover{}\" aria-labelledby=\"wl-title\"><div class=\"claimline\"><h1 id=\"wl-title\"><span class=\"ln\">{}</span></h1><span class=\"stamp big {class}\">{word}</span></div>",
        if struck { " struck" } else { "" },
        text(&doc.subject.label)
    );
    p!(
        o,
        "<p id=\"wl-statement\" class=\"lead\">{}.</p><dl class=\"meta\">",
        text(&doc.statement)
    );
    let l = &doc.ledger;
    meta_item(
        &mut o,
        "Ledger entries",
        &doc.input.entries.to_string(),
        false,
    );
    match l.verify {
        VerifyState::Ok => meta_item(&mut o, "Signatures and chain", "check out", true),
        VerifyState::Failed => {
            meta_item(&mut o, "Signatures and chain", "verification failed", false)
        }
        VerifyState::NotRun => meta_item(&mut o, "Signatures and chain", "not run", false),
    }
    meta_item(
        &mut o,
        "After newest checkpoint",
        &l.unchecked_tail.to_string(),
        false,
    );
    meta_item(&mut o, "External anchor", &anchor_text(doc), false);
    if let Some(d) = &doc.input.since {
        meta_item(&mut o, "Window", &format!("since {}", text(d)), false);
    }
    if doc.folded.nodes > 0 || doc.folded.evidence > 0 {
        meta_item(
            &mut o,
            "Not shown",
            &format!(
                "{} nodes and {} evidence rows are folded or outside the window",
                doc.folded.nodes, doc.folded.evidence
            ),
            false,
        );
    }
    if doc.input.signed_only {
        meta_item(&mut o, "Local index", s::SIGNED_ONLY, false);
    }
    if doc.input.redacted {
        meta_item(&mut o, "Redacted", "labels and hashes only", false);
    }
    o.push_str("</dl></section>");
    o
}

fn bars_and_notes(doc: &Doc) -> String {
    let mut o = String::new();
    match doc.ledger.verify {
        VerifyState::Failed => {
            p!(
                o,
                "<div class=\"bar\" role=\"alert\"><span class=\"stamp c\">VERIFICATION FAILED</span><p>{}</p><ul>",
                s::FAIL_BAR
            );
            for f in &doc.ledger.failures {
                p!(
                    o,
                    "<li>step {}, at {}: {}</li>",
                    f.step,
                    text(&f.at),
                    text(&f.message)
                );
            }
            o.push_str("</ul></div>");
        }
        VerifyState::NotRun => p!(
            o,
            "<div class=\"bar\" role=\"alert\"><span class=\"stamp s\">NOT VERIFIED</span><p>{}</p></div>",
            s::NOT_RUN_BAR
        ),
        VerifyState::Ok => {}
    }
    p!(
        o,
        "<div class=\"note\"><span class=\"fl\">{}</span><span>{}</span></div>",
        s::READ_FIRST,
        s::READ_FIRST_TEXT
    );
    if let Some(by) = doc.input.redacted_by {
        let why = match by {
            RedactedBy::Flag => "redacted by flag",
            RedactedBy::Config => {
                "redacted because the ledger's configuration does not store excerpts"
            }
        };
        p!(
            o,
            "<div class=\"note\"><span class=\"fl\">Redacted</span><span>{why}. {}</span></div>",
            s::REDACT_NOTE
        );
    }
    o
}

// ---------------------------------------------------------------------------------------------
// the trail
// ---------------------------------------------------------------------------------------------

/// The accessible name of a row: first the text the row shows (the kind, the ledger number, the
/// label, the stamp and the tags, so that the name contains the visible label), then the standing
/// in words and the ledger number.
fn row_name(doc: &Doc, n: &Node) -> String {
    let mut v = format!("{} · #{} {}", kind_word(n), n.seq, n.label);
    if let Some((w, _)) = stamp_of(n) {
        v.push(' ');
        v.push_str(w);
    }
    if !matches!(n.kind, NodeKind::Aggregate | NodeKind::Boundary) {
        for (_, t) in tag_list(doc, n) {
            v.push(' ');
            v.push_str(&t);
        }
    }
    v.push_str(". ");
    v.push_str(s::standing_words(n.standing));
    p!(v, ", ledger #{}", n.seq);
    v
}

fn kind_word(n: &Node) -> &'static str {
    match n.kind {
        NodeKind::Aggregate | NodeKind::Boundary => "Not shown",
        k => k.as_str(),
    }
}

fn row(doc: &Doc, k: usize, sub: bool) -> String {
    let n = &doc.nodes[k];
    let mut cls = String::from("rw");
    if is_alarm(n) {
        cls.push_str(" bad");
    }
    if sub {
        cls.push_str(" sub");
    }
    if n.kind == NodeKind::Erratum {
        cls.push_str(" slip");
    }
    let stamp = stamp_html(n);
    let tags = if matches!(n.kind, NodeKind::Aggregate | NodeKind::Boundary) {
        String::new()
    } else if stamp.is_empty() {
        tags_html(doc, n)
    } else {
        format!(" {}", tags_html(doc, n))
    };
    format!(
        "<button type=\"button\" class=\"{cls}\" data-node=\"{k}\" aria-label=\"{}\" disabled><span class=\"rk\">{} · #{}</span> <span class=\"rt\">{}</span> <span class=\"rf\">{stamp}{tags}</span></button>",
        attr(&row_name(doc, n)),
        kind_word(n),
        n.seq,
        text(&n.label)
    )
}

fn stack(doc: &Doc, id: usize, members: &[usize]) -> String {
    let n0 = &doc.nodes[members[0]];
    let bad = members.iter().any(|&k| is_alarm(&doc.nodes[k]));
    let ids: Vec<String> = members.iter().map(|k| k.to_string()).collect();
    let plural = s::plural(n0.kind);
    let mut o = String::new();
    let first = if let Some((w, c)) = stamp_of(n0) {
        format!("<span class=\"stamp {c}\">{w}</span>")
    } else {
        let (c, w) = tag_of(n0.standing);
        format!("<span class=\"tg {c}\">{w}</span>")
    };
    p!(
        o,
        "<details class=\"stkd\" id=\"wl-stack-{id}\" data-members=\"{}\"><summary class=\"rw stk{}\"><span class=\"rk\">{} · stack</span> <span class=\"rt\"><span class=\"big\">{}</span> {plural}</span> <span class=\"rf\">{first} <span class=\"go o\">Show all {}</span><span class=\"go c\">Fold</span></span></summary><div class=\"stackwrap\">",
        ids.join(","),
        if bad { " bad" } else { "" },
        n0.kind.as_str(),
        members.len(),
        members.len()
    );
    for &k in members {
        o.push_str(&row(doc, k, true));
    }
    o.push_str("</div></details>");
    o
}

fn slip(doc: &Doc, gaps: &[usize]) -> String {
    let mut seen: Vec<String> = vec![];
    for &k in gaps {
        let t = short_gap(doc, &doc.nodes[k]);
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    let mut o = String::new();
    p!(
        o,
        "<div class=\"slipbox\" role=\"group\" aria-label=\"Not recorded: {}\"><div class=\"gh\">{} · {}</div><ul>",
        attr(&seen.join("; ")),
        s::NOT_IN_LEDGER,
        seen.len()
    );
    for t in &seen {
        p!(o, "<li>{}</li>", text(t));
    }
    o.push_str("</ul></div>");
    o
}

enum Item {
    One(usize),
    Stack(Vec<usize>),
}

/// The items of one column in reading order, and its gap nodes. Three or more look-alike items
/// (same kind, standing and alarm) fold into one stack; errata, aggregates and boundaries never do.
fn column_items(doc: &Doc, order: &[usize], st: Stage) -> (Vec<Item>, Vec<usize>) {
    let mine: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&k| doc.nodes[k].stage == st)
        .collect();
    let gaps: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&k| is_gap(&doc.nodes[k]))
        .collect();
    let mut groups: Vec<((NodeKind, Standing, bool), Vec<usize>)> = vec![];
    for &k in &mine {
        let n = &doc.nodes[k];
        if is_gap(n)
            || matches!(
                n.kind,
                NodeKind::Aggregate | NodeKind::Boundary | NodeKind::Erratum
            )
        {
            continue;
        }
        let key = (n.kind, n.standing, is_alarm(n));
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(k),
            None => groups.push((key, vec![k])),
        }
    }
    let mut items: Vec<(u64, u32, Item)> = vec![];
    let mut stacked: Vec<usize> = vec![];
    for (_, g) in groups {
        if g.len() >= 3 {
            let seq = g.iter().map(|&k| doc.nodes[k].seq).min().unwrap_or(0);
            stacked.extend(&g);
            items.push((seq, doc.nodes[g[0]].row, Item::Stack(g)));
        }
    }
    for &k in &mine {
        if !stacked.contains(&k) && !is_gap(&doc.nodes[k]) {
            items.push((doc.nodes[k].seq, doc.nodes[k].row, Item::One(k)));
        }
    }
    items.sort_by_key(|i| (i.0, i.1));
    (items.into_iter().map(|i| i.2).collect(), gaps)
}

fn trail(doc: &Doc, order: &[usize]) -> String {
    let mut o = String::new();
    p!(
        o,
        "<section id=\"wl-trail\" class=\"sec v-trail\" aria-labelledby=\"wl-trail-h\"><div class=\"sechead\"><aside class=\"stub\"><span class=\"no\">01</span><h2 class=\"t\" id=\"wl-trail-h\">{}</h2><p><span class=\"jsonly\">{}</span><span class=\"nojs\">{}</span></p></aside>",
        s::TRAIL,
        s::TRAIL_SUB,
        s::TRAIL_SUB_STATIC
    );
    p!(
        o,
        "<div class=\"reader\" id=\"wl-details\"><div class=\"rtxt\" id=\"wl-rtxt\"><span class=\"fl\">{}</span><p class=\"big\">{}<em class=\"jsonly\">{}{}</em><em class=\"nojs\">{}</em></p></div>",
        s::HOW_TO_READ,
        s::HOW_LEAD,
        s::HOW_JS,
        if doc.story.is_empty() {
            "."
        } else {
            s::HOW_JS_STORY
        },
        s::HOW_STATIC
    );
    o.push_str("<div class=\"rctl jsonly\">");
    if !doc.story.is_empty() {
        o.push_str(
            "<button type=\"button\" class=\"btn p\" id=\"wl-play\">Play walkthrough</button>",
        );
    }
    o.push_str("<button type=\"button\" class=\"btn\" id=\"wl-prev\" hidden>Back</button><button type=\"button\" class=\"btn p\" id=\"wl-next\" hidden>Next</button><button type=\"button\" class=\"btn\" id=\"wl-auto\" hidden>Auto-play</button><button type=\"button\" class=\"btn\" id=\"wl-exit\" hidden>Exit</button><button type=\"button\" class=\"btn\" id=\"wl-clear\" hidden>Clear</button></div></div></div>");
    o.push_str("<div class=\"trailscroll\"><div class=\"trail\" id=\"wl-graph\">");
    if doc.nodes.is_empty() {
        p!(o, "<p class=\"empty\">{}</p>", s::EMPTY_GRAPH);
    }
    let mut stack_id = 0;
    for (i, st) in STAGES.iter().enumerate() {
        if doc.nodes.is_empty() {
            break;
        }
        let (title, sub) = s::trail_stage(*st);
        let (items, gaps) = column_items(doc, order, *st);
        p!(
            o,
            "<section class=\"colw{}\" data-stage=\"{}\" aria-labelledby=\"wl-col-{i}\"><div class=\"col\"><div class=\"ch\"><h3 id=\"wl-col-{i}\"><span>{}</span>{title}</h3><p>{sub}</p></div>",
            if *st == Stage::Now { " now" } else { "" },
            st.as_str(),
            i + 1
        );
        if items.is_empty() {
            p!(o, "<div class=\"empty\">{}</div>", s::NOTHING_HERE);
        }
        for it in items {
            match it {
                Item::One(k) => o.push_str(&row(doc, k, false)),
                Item::Stack(m) => {
                    o.push_str(&stack(doc, stack_id, &m));
                    stack_id += 1;
                }
            }
        }
        o.push_str("</div>");
        if !gaps.is_empty() {
            o.push_str(&slip(doc, &gaps));
        }
        o.push_str("</section>");
    }
    o.push_str("</div></div><ul class=\"legend\" aria-label=\"Legend\">");
    for (c, w, m) in s::LEGEND_TAGS {
        p!(o, "<li><span class=\"{c}\">{w}</span>{m}</li>");
    }
    o.push_str("</ul></section>");
    o
}

// ---------------------------------------------------------------------------------------------
// outline
// ---------------------------------------------------------------------------------------------

fn outline(doc: &Doc, order: &[usize], ids: &BTreeMap<&str, usize>) -> String {
    let mut inc: Vec<Vec<usize>> = vec![vec![]; doc.nodes.len()];
    let mut out: Vec<Vec<usize>> = vec![vec![]; doc.nodes.len()];
    for (i, e) in doc.edges.iter().enumerate() {
        if let (Some(&a), Some(&b)) = (ids.get(e.from.as_str()), ids.get(e.to.as_str())) {
            out[a].push(i);
            inc[b].push(i);
        }
    }
    let mut o = String::from("<div id=\"wl-outline\" class=\"sec v-outline\">");
    for (i, st) in STAGES.iter().enumerate() {
        let (title, sub) = s::outline_stage(*st);
        p!(
            o,
            "<section class=\"leaf\" data-stage=\"{}\"><aside class=\"stub\"><span class=\"no\">{:02}</span><h2 class=\"t\">{title}</h2><p>{sub}</p></aside><div class=\"leafbody\">",
            st.as_str(),
            i + 1
        );
        let mine: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&k| doc.nodes[k].stage == *st)
            .collect();
        let gaps: Vec<usize> = mine
            .iter()
            .copied()
            .filter(|&k| is_gap(&doc.nodes[k]))
            .collect();
        let rows: Vec<usize> = mine
            .iter()
            .copied()
            .filter(|&k| !is_gap(&doc.nodes[k]))
            .collect();
        if rows.is_empty() && gaps.is_empty() {
            p!(o, "<p class=\"fl\">{}</p>", s::NOTHING_HERE);
        }
        if !rows.is_empty() {
            o.push_str("<ol>");
        }
        for &k in &rows {
            let n = &doc.nodes[k];
            p!(
                o,
                "<li class=\"orow{}\" data-node=\"{k}\"><div class=\"when\">#{}",
                if n.kind == NodeKind::Erratum {
                    " slip"
                } else {
                    ""
                },
                n.seq
            );
            let w = when_lines(doc, n);
            if !w.is_empty() {
                o.push_str("<small>");
                o.push_str(&w.iter().map(|l| text(l)).collect::<Vec<_>>().join("<br>"));
                o.push_str("</small>");
            }
            p!(
                o,
                "</div><div><div class=\"t\">{}</div><div class=\"rf\">{}{}<span class=\"rk\">{}</span></div>",
                text(&n.label),
                stamp_html(n),
                tags_html(doc, n),
                kind_word(n)
            );
            p!(
                o,
                "<details class=\"od\"><summary>{}</summary><dl class=\"rc\">",
                s::RECEIPT_DETAILS
            );
            for (name, value) in &n.fields {
                p!(
                    o,
                    "<div class=\"r\"><dt>{}</dt><dd>{}</dd></div>",
                    text(name),
                    text(value)
                );
            }
            o.push_str("</dl><ul>");
            for &i in &out[k] {
                let e = &doc.edges[i];
                let t = ids[e.to.as_str()];
                p!(
                    o,
                    "<li>{} <span class=\"lb\">{}</span>: joined by <code>{}</code> ({})</li>",
                    s::edge_phrase(e.kind),
                    text(&doc.nodes[t].label),
                    text(e.basis.as_str()),
                    s::class_words(e.class)
                );
            }
            for &i in &inc[k] {
                let e = &doc.edges[i];
                let f = ids[e.from.as_str()];
                p!(
                    o,
                    "<li>reached from <span class=\"lb\">{}</span> ({}): joined by <code>{}</code> ({})</li>",
                    text(&doc.nodes[f].label),
                    s::edge_phrase(e.kind),
                    text(e.basis.as_str()),
                    s::class_words(e.class)
                );
            }
            for &n_ev in &n.evidence {
                if let Some(ev) = doc.evidence.iter().find(|x| x.n == n_ev) {
                    let idx = ev.index.map_or("no index".to_string(), |i| format!("#{i}"));
                    let rcode = ev
                        .receipt
                        .as_deref()
                        .map_or(String::new(), |r| format!(" <code>{}</code>", text(r)));
                    p!(
                        o,
                        "<li>evidence {} · {} · {}{rcode} · {} · {}</li>",
                        ev.n,
                        idx,
                        s::class_words(ev.class),
                        text(&time_text(ev)),
                        s::chain_words(ev.chain)
                    );
                }
            }
            o.push_str("</ul></details></div></li>");
        }
        if !rows.is_empty() {
            o.push_str("</ol>");
        }
        if !gaps.is_empty() {
            let mut seen: Vec<String> = vec![];
            for &k in &gaps {
                let n = &doc.nodes[k];
                let t = field(n, "text").map_or_else(|| n.label.clone(), String::from);
                if !seen.contains(&t) {
                    seen.push(t);
                }
            }
            p!(
                o,
                "<div class=\"slipbox flat\"><div class=\"gh\">{} · {}</div><ul>",
                s::NOT_IN_LEDGER,
                seen.len()
            );
            for t in &seen {
                p!(o, "<li>{}</li>", text(t));
            }
            o.push_str("</ul></div>");
        }
        o.push_str("</div></section>");
    }
    o.push_str("</div>");
    o
}

// ---------------------------------------------------------------------------------------------
// evidence
// ---------------------------------------------------------------------------------------------

fn fact(o: &mut String, k: &str, v: &str) {
    p!(o, "<dt>{k}</dt><dd>{v}</dd>");
}

fn facts(doc: &Doc) -> String {
    let i = &doc.input;
    let mut a = String::from("<dl>");
    fact(&mut a, "Subject", doc.subject.kind.as_str());
    fact(&mut a, "Ledger check", &text(&verify_line(doc)));
    fact(
        &mut a,
        "Window",
        &doc.input.since.as_deref().map_or_else(
            || "whole ledger".to_string(),
            |d| format!("since {}", text(d)),
        ),
    );
    fact(&mut a, "Checkpoints", &doc.ledger.checkpoints.to_string());
    let order = [
        Standing::Recorded,
        Standing::Declared,
        Standing::Local,
        Standing::Derived,
        Standing::NotObserved,
        Standing::Undecided,
        Standing::NotTested,
        Standing::NotRecorded,
        Standing::NotShown,
    ];
    let parts: Vec<String> = order
        .iter()
        .filter_map(|st| {
            let c = doc.nodes.iter().filter(|n| n.standing == *st).count();
            (c > 0).then(|| format!("{} {c}", s::standing_words(*st)))
        })
        .collect();
    if !parts.is_empty() {
        fact(&mut a, "Items by standing", &parts.join(" · "));
    }
    fact(&mut a, "Node cap", &i.max_nodes.to_string());
    a.push_str("</dl>");
    let mut b = String::from("<dl>");
    fact(
        &mut b,
        "Ledger origin",
        &i.origin
            .as_deref()
            .map_or_else(|| "not shown (redacted)".to_string(), text),
    );
    fact(&mut b, "Entries", &i.entries.to_string());
    fact(&mut b, "log sha256", &text(&i.log_sha256));
    fact(&mut b, "checkpoints sha256", &text(&i.checkpoints_sha256));
    fact(
        &mut b,
        "local sha256",
        &i.local_sha256
            .as_deref()
            .map_or_else(|| s::SIGNED_ONLY.to_string(), text),
    );
    fact(&mut b, "Generator", &text(&doc.generator));
    b.push_str("</dl>");
    format!("<div class=\"facts\">{a}{b}</div>")
}

fn evidence_table(doc: &Doc) -> String {
    let mut o = String::new();
    p!(
        o,
        "<div class=\"tscroll\" tabindex=\"0\" role=\"region\" aria-label=\"{0} table\"><table id=\"wl-evidence\"><caption>{0}</caption><thead><tr>",
        s::EVIDENCE
    );
    for h in [
        "#",
        "index",
        "receipt",
        "kind",
        "action or verdict",
        "rule",
        "class",
        "chain",
        "time",
        "basis",
        "cited by",
    ] {
        p!(o, "<th scope=\"col\">{h}</th>");
    }
    o.push_str("</tr></thead><tbody>");
    for ev in &doc.evidence {
        let citing: Vec<usize> = doc
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.evidence.contains(&ev.n))
            .map(|(k, _)| k)
            .collect();
        let pick = |name: &str| {
            citing
                .iter()
                .find_map(|&k| field(&doc.nodes[k], name))
                .unwrap_or("")
        };
        p!(
            o,
            "<tr data-class=\"{}\" data-chain=\"{}\"><td>{}</td><td>{}</td><td class=\"m\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>",
            ev.class.as_str(),
            ev.chain.as_str(),
            ev.n,
            ev.index.map_or("none".to_string(), |i| i.to_string()),
            text(ev.receipt.as_deref().unwrap_or("none")),
            text(&ev.kind),
            text(pick("verdict")),
            text(pick("rule")),
            s::class_words(ev.class),
            s::chain_words(ev.chain),
            text(&time_text(ev)),
            s::basis_words(ev.time_basis)
        );
        for k in citing {
            o.push_str(&link(doc, k));
            o.push(' ');
        }
        o.push_str("</td></tr>");
    }
    o.push_str("</tbody></table></div>");
    o
}

fn edges_table(doc: &Doc, ids: &BTreeMap<&str, usize>) -> String {
    let mut o = String::new();
    p!(
        o,
        "<div class=\"tscroll\" tabindex=\"0\" role=\"region\" aria-label=\"{0} table\"><table id=\"wl-edges\"><caption>{0}</caption><thead><tr>",
        s::EDGES
    );
    for h in ["id", "kind", "from", "to", "basis", "class"] {
        p!(o, "<th scope=\"col\">{h}</th>");
    }
    o.push_str("</tr></thead><tbody>");
    for e in &doc.edges {
        let end = |id: &str| match ids.get(id) {
            Some(&k) => link(doc, k),
            None => text(id),
        };
        p!(
            o,
            "<tr data-class=\"{}\"><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"m\">{}</td><td>{}</td></tr>",
            e.class.as_str(),
            text(&e.id),
            e.kind.as_str(),
            end(&e.from),
            end(&e.to),
            text(e.basis.as_str()),
            s::class_words(e.class)
        );
    }
    o.push_str("</tbody></table></div>");
    o
}

fn subjects_table(doc: &Doc) -> String {
    if doc.subjects.is_empty() {
        return String::new();
    }
    let mut o = String::new();
    p!(
        o,
        "<h3>{0}</h3><div class=\"tscroll\" tabindex=\"0\" role=\"region\" aria-label=\"{0} table\"><table id=\"wl-subjects\"><thead><tr>",
        s::SUBJECTS
    );
    for h in [
        "kind",
        "id",
        "label",
        "status",
        "statement",
        "first",
        "last",
        "receipts",
        "last time",
    ] {
        p!(o, "<th scope=\"col\">{h}</th>");
    }
    o.push_str("</tr></thead><tbody>");
    for r in &doc.subjects {
        let time = match (&r.last_time, r.time_basis) {
            (Some(t), TimeBasis::Probe) => t.clone(),
            (Some(t), TimeBasis::Inherited) => format!("{t} ({})", s::DERIVED_TIME),
            _ => s::NO_TIME.to_string(),
        };
        p!(
            o,
            "<tr><td>{}</td><td class=\"m\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>#{}</td><td>#{}</td><td>{}</td><td>{}</td></tr>",
            r.kind.as_str(),
            text(&r.id),
            text(&r.label),
            s::status_words(r.status),
            text(&r.statement),
            r.first_seq,
            r.last_seq,
            r.receipts,
            text(&time)
        );
    }
    o.push_str("</tbody></table></div>");
    o
}

fn evidence_view(doc: &Doc, ids: &BTreeMap<&str, usize>) -> String {
    let mut o = String::new();
    p!(
        o,
        "<section id=\"wl-evidence-view\" class=\"sec evtab v-evidence\" aria-labelledby=\"wl-evidence-h\"><h2 id=\"wl-evidence-h\">{}</h2><p class=\"lead\">{}</p>{}",
        s::EVIDENCE,
        s::EVIDENCE_LEAD,
        facts(doc)
    );
    o.push_str(&subjects_table(doc));
    if !doc.evidence.is_empty() {
        o.push_str(&evidence_table(doc));
    }
    if !doc.edges.is_empty() {
        o.push_str("<h3>How the items join</h3>");
        o.push_str(&edges_table(doc, ids));
    }
    if !doc.story.is_empty() {
        p!(
            o,
            "<h3>{}</h3><ol id=\"wl-story\" class=\"story\">",
            s::WALKTHROUGH
        );
        for st in &doc.story {
            p!(o, "<li data-step=\"{}\">{}</li>", st.n, text(&st.text));
        }
        o.push_str("</ol>");
    }
    o.push_str("</section>");
    o
}

fn footer(doc: &Doc) -> String {
    let mut o = String::from("<footer id=\"wl-footer\"><div class=\"wrap\">");
    p!(o, "<p>{}</p><ul class=\"cmds\">", s::UNSIGNED);
    for c in s::COMMANDS {
        p!(o, "<li><code>{c}</code></li>");
    }
    o.push_str("</ul>");
    p!(o, "<p>{}</p>", text(withsay_lineage::HEADER));
    if doc.input.redacted {
        p!(o, "<p>{}</p>", s::REDACT_NOTE);
    }
    o.push_str("</div></footer>");
    o
}

/// Single file: CSP, fonts and CSS, the whole static page, the JSON island, the script.
pub fn to_html(doc: &Doc) -> String {
    let ids: BTreeMap<&str, usize> = doc
        .nodes
        .iter()
        .enumerate()
        .map(|(k, n)| (n.id.as_str(), k))
        .collect();
    let mut order: Vec<usize> = (0..doc.nodes.len()).collect();
    order.sort_by_key(|&k| (doc.nodes[k].seq, doc.nodes[k].row));
    let css = page_css();
    let mut o = String::with_capacity(VIEWER_JS.len() + css.len() + 64 * 1024);
    p!(
        o,
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
        csp()
    );
    o.push_str("<meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"color-scheme\" content=\"light dark\">");
    p!(
        o,
        "<title>{}</title><style>{css}</style></head><body>",
        text(&format!("{}: {}", s::TITLE, doc.subject.label)),
    );
    o.push_str(&top_bar());
    o.push_str("<main id=\"wl-main\" class=\"wrap\">");
    o.push_str(&cover(doc));
    o.push_str(&bars_and_notes(doc));
    o.push_str("<div id=\"wl-live\" class=\"sr\" role=\"status\" aria-live=\"polite\"></div>");
    o.push_str(&trail(doc, &order));
    o.push_str(&outline(doc, &order, &ids));
    o.push_str(&evidence_view(doc, &ids));
    o.push_str("</main>");
    o.push_str(&footer(doc));
    p!(
        o,
        "<script type=\"application/json\" id=\"withsay-lineage\">{}</script>",
        json_island(doc)
    );
    p!(o, "<script>{}</script></body></html>\n", VIEWER_JS);
    o
}
