//! The single-file page (design §9.3, §9.6). Complete and readable with scripts off: header,
//! graph, outline, story, evidence table and edge table are all static. The script only adds
//! interaction. Every ledger string goes through `esc` here.
use crate::esc::{attr, cut, json_island, text};
use crate::layout::{Layout, layout};
use crate::strings as s;
use crate::svg::{field, graph_svg, legend_svg, node_name, verify_line};
use crate::{VIEWER_CSS, VIEWER_JS};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::collections::BTreeMap;
use std::fmt::Write;
use withsay_lineage::{Doc, Evidence, RedactedBy, Standing, TimeBasis, VerifyState};

pub const CUT_LINK: usize = 40;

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

/// The CSP value for the two inline blocks.
pub fn csp() -> String {
    format!(
        "default-src 'none'; script-src {}; style-src {}; img-src data:; base-uri 'none'; form-action 'none'",
        csp_hash(VIEWER_JS.as_bytes()),
        csp_hash(VIEWER_CSS.as_bytes())
    )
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

fn link(doc: &Doc, k: usize) -> String {
    format!(
        "<button type=\"button\" class=\"lnk\" data-node=\"{k}\">{}</button>",
        text(&cut(&doc.nodes[k].label, CUT_LINK))
    )
}

fn header(doc: &Doc) -> String {
    let mut o = String::new();
    o.push_str("<header id=\"wl-header\">");
    p!(
        o,
        "<h1>{} <span class=\"sub\">{}</span></h1>",
        s::TITLE,
        s::SUBTITLE
    );
    match doc.ledger.verify {
        VerifyState::Failed => {
            p!(
                o,
                "<div class=\"bar\" role=\"alert\"><p>{}</p><ul>",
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
            "<div class=\"bar\" role=\"alert\"><p>{}</p></div>",
            s::NOT_RUN_BAR
        ),
        VerifyState::Ok => {}
    }
    p!(
        o,
        "<p class=\"subj\"><span class=\"tagk\">{}</span> <strong>{}</strong> <span class=\"tagk\">status: {}</span></p>",
        doc.subject.kind.as_str(),
        text(&doc.subject.label),
        s::status_words(doc.status)
    );
    p!(
        o,
        "<p id=\"wl-statement\" class=\"stmt\">{}</p><p id=\"wl-asof\" class=\"stmt\" hidden></p>",
        text(&doc.statement)
    );
    if !doc.nodes.is_empty() {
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
        p!(o, "<p class=\"counts\">{}</p>", parts.join(" · "));
    }
    p!(o, "<p class=\"vline\">{}</p>", text(&verify_line(doc)));
    let window = match &doc.input.since {
        Some(d) => format!("window: since {}", text(d)),
        None => "window: whole ledger".to_string(),
    };
    let folded = if doc.folded.nodes > 0 || doc.folded.evidence > 0 {
        format!(
            " · not shown: {} nodes and {} evidence rows are folded or outside the window",
            doc.folded.nodes, doc.folded.evidence
        )
    } else {
        String::new()
    };
    let signed = if doc.input.signed_only {
        format!(" · {}", s::SIGNED_ONLY)
    } else {
        String::new()
    };
    p!(
        o,
        "<p class=\"win\">{window}{folded}{signed} · node cap {}</p>",
        doc.input.max_nodes
    );
    if let Some(by) = doc.input.redacted_by {
        let why = match by {
            RedactedBy::Flag => "redacted by flag",
            RedactedBy::Config => {
                "redacted because the ledger's configuration does not store excerpts"
            }
        };
        p!(o, "<p class=\"win\">{why}. {}</p>", s::REDACT_NOTE);
    }
    p!(
        o,
        "<p class=\"fixed\">{}</p>",
        text(withsay_lineage::HEADER)
    );
    p!(o, "<p class=\"unsigned\">{}", s::UNSIGNED);
    o.push_str("</p><ul class=\"cmds\">");
    for c in s::COMMANDS {
        p!(o, "<li><code>{c}</code></li>");
    }
    o.push_str("</ul>");
    p!(
        o,
        "<details class=\"legend\"><summary>{}</summary>{}</details>",
        s::LEGEND_TITLE,
        legend_svg()
    );
    o.push_str("</header>");
    o
}

fn outline(doc: &Doc, ids: &BTreeMap<&str, usize>) -> String {
    let mut inc: Vec<Vec<usize>> = vec![vec![]; doc.nodes.len()];
    let mut out: Vec<Vec<usize>> = vec![vec![]; doc.nodes.len()];
    for (i, e) in doc.edges.iter().enumerate() {
        if let (Some(&a), Some(&b)) = (ids.get(e.from.as_str()), ids.get(e.to.as_str())) {
            out[a].push(i);
            inc[b].push(i);
        }
    }
    let mut o = String::from("<ol class=\"og\">");
    let mut open_seq: Option<u64> = None;
    for (k, n) in doc.nodes.iter().enumerate() {
        if open_seq != Some(n.seq) {
            if open_seq.is_some() {
                o.push_str("</ol></li>");
            }
            p!(
                o,
                "<li class=\"gh\" data-seq=\"{0}\"><h3>At ledger position #{0}</h3><ol>",
                n.seq
            );
            open_seq = Some(n.seq);
        }
        let alarm = if crate::svg::is_alarm(n) {
            " alarm"
        } else {
            ""
        };
        p!(
            o,
            "<li id=\"o-{k}\" class=\"on s-{} k-{}{alarm}\"><button type=\"button\" id=\"ob-{k}\" class=\"ob\" data-node=\"{k}\" aria-label=\"{}\"><span class=\"os\">{}</span> <span class=\"ol\">{}</span> <span class=\"ot\">{}</span></button>",
            n.standing.as_str(),
            n.kind.as_str(),
            attr(&node_name(doc, n, true)),
            s::stage_words(n.stage),
            text(&n.label),
            text(&n.tags.join(", "))
        );
        p!(
            o,
            "<details class=\"od\"><summary>{}</summary><dl class=\"of\">",
            s::DETAILS
        );
        for (name, value) in &n.fields {
            p!(o, "<dt>{}</dt><dd>{}</dd>", text(name), text(value));
        }
        o.push_str("</dl><ul class=\"oe\">");
        for &i in &out[k] {
            let e = &doc.edges[i];
            let t = ids[e.to.as_str()];
            p!(
                o,
                "<li>{} <em>{}</em>: joined by <code>{}</code> ({})</li>",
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
                "<li>reached from <em>{}</em> ({}): joined by <code>{}</code> ({})</li>",
                text(&doc.nodes[f].label),
                s::edge_phrase(e.kind),
                text(e.basis.as_str()),
                s::class_words(e.class)
            );
        }
        o.push_str("</ul><ul class=\"ov\">");
        for &n_ev in &n.evidence {
            if let Some(ev) = doc.evidence.iter().find(|x| x.n == n_ev) {
                let idx = ev.index.map_or("no index".to_string(), |i| format!("#{i}"));
                let (rc, rcode) = match &ev.receipt {
                    Some(r) => (
                        format!(" data-receipt=\"{}\"", attr(r)),
                        format!(" <code>{}</code>", text(r)),
                    ),
                    None => (String::new(), String::new()),
                };
                p!(
                    o,
                    "<li{rc}>evidence {} · {} · {}{rcode} · {} · {}</li>",
                    ev.n,
                    idx,
                    s::class_words(ev.class),
                    text(&time_text(ev)),
                    s::chain_words(ev.chain)
                );
            }
        }
        o.push_str("</ul></details></li>");
    }
    if open_seq.is_some() {
        o.push_str("</ol></li>");
    }
    o.push_str("</ol>");
    o
}

fn evidence_table(doc: &Doc) -> String {
    let mut o = String::new();
    p!(
        o,
        "<table id=\"wl-evidence\" class=\"tb\"><caption>{}</caption><thead><tr>",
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
            "<tr data-class=\"{}\" data-chain=\"{}\"><td>{}</td><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>",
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
    o.push_str("</tbody></table>");
    o
}

fn edges_table(doc: &Doc, ids: &BTreeMap<&str, usize>) -> String {
    let mut o = String::new();
    p!(
        o,
        "<table id=\"wl-edges\" class=\"tb\"><caption>{}</caption><thead><tr>",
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
            "<tr data-class=\"{}\"><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><code>{}</code></td><td>{}</td></tr>",
            e.class.as_str(),
            text(&e.id),
            e.kind.as_str(),
            end(&e.from),
            end(&e.to),
            text(e.basis.as_str()),
            s::class_words(e.class)
        );
    }
    o.push_str("</tbody></table>");
    o
}

fn subjects_table(doc: &Doc) -> String {
    if doc.subjects.is_empty() {
        return String::new();
    }
    let mut o = String::new();
    p!(
        o,
        "<section id=\"wl-subjects-wrap\"><h2>{}</h2><table id=\"wl-subjects\" class=\"tb\"><thead><tr>",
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
            "<tr><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>#{}</td><td>#{}</td><td>{}</td><td>{}</td></tr>",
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
    o.push_str("</tbody></table></section>");
    o
}

fn footer(doc: &Doc) -> String {
    let i = &doc.input;
    let mut o = String::from("<footer id=\"wl-footer\">");
    p!(o, "<h2>{}</h2><dl>", s::FOOTER_LABEL);
    p!(o, "<dt>entries</dt><dd>{}</dd>", i.entries);
    p!(
        o,
        "<dt>log_sha256</dt><dd><code>{}</code></dd>",
        text(&i.log_sha256)
    );
    p!(
        o,
        "<dt>checkpoints_sha256</dt><dd><code>{}</code></dd>",
        text(&i.checkpoints_sha256)
    );
    p!(
        o,
        "<dt>local_sha256</dt><dd><code>{}</code></dd>",
        i.local_sha256
            .as_deref()
            .map_or_else(|| s::SIGNED_ONLY.to_string(), text)
    );
    p!(
        o,
        "<dt>ledger origin</dt><dd>{}</dd>",
        i.origin
            .as_deref()
            .map_or_else(|| "not shown (redacted)".to_string(), text)
    );
    p!(
        o,
        "<dt>generator</dt><dd>{}</dd></dl>",
        text(&doc.generator)
    );
    p!(o, "<p>{}</p>", text(withsay_lineage::HEADER));
    if i.redacted {
        p!(o, "<p>{}</p>", s::REDACT_NOTE);
    }
    o.push_str("</footer>");
    o
}

/// Single file: CSP, CSS, static SVG + outline + tables, JSON island, script.
pub fn to_html(doc: &Doc) -> String {
    let lay: Layout = layout(doc);
    let ids: BTreeMap<&str, usize> = doc
        .nodes
        .iter()
        .enumerate()
        .map(|(k, n)| (n.id.as_str(), k))
        .collect();
    let mut o = String::with_capacity(VIEWER_JS.len() + VIEWER_CSS.len() + 64 * 1024);
    p!(
        o,
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
        csp()
    );
    o.push_str("<meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"color-scheme\" content=\"light dark\">");
    p!(
        o,
        "<title>{}</title><style>{}</style></head><body>",
        text(&format!("{}: {}", s::TITLE, doc.subject.label)),
        VIEWER_CSS
    );
    o.push_str(&header(doc));
    o.push_str(
        "<section id=\"wl-tools\" class=\"tools\" aria-label=\"View controls\" hidden></section>",
    );
    o.push_str("<div id=\"wl-live\" class=\"sr\" role=\"status\" aria-live=\"polite\"></div>");
    o.push_str("<div class=\"wl-body\">");
    p!(
        o,
        "<nav id=\"wl-nav\" aria-label=\"{0}\"><h2>{0}</h2><div id=\"wl-outline\">{1}</div></nav>",
        s::OUTLINE,
        outline(doc, &ids)
    );
    o.push_str("<main id=\"wl-main\">");
    p!(
        o,
        "<section id=\"wl-graphwrap\" class=\"z-fit\"><h2>{}</h2>",
        s::GRAPH
    );
    if doc.nodes.is_empty() {
        p!(o, "<p>{}</p>", s::EMPTY_GRAPH);
    }
    o.push_str(&graph_svg(doc, &lay));
    o.push_str("</section>");
    p!(
        o,
        "<section id=\"wl-storywrap\"><h2>{}</h2><ol id=\"wl-story\">",
        s::STORY
    );
    for st in &doc.story {
        p!(o, "<li data-step=\"{}\">{}</li>", st.n, text(&st.text));
    }
    o.push_str("</ol></section>");
    o.push_str(&subjects_table(doc));
    p!(
        o,
        "<section id=\"wl-audit\"><h2>{}</h2>{}{}</section>",
        s::EVIDENCE,
        evidence_table(doc),
        edges_table(doc, &ids)
    );
    o.push_str("</main>");
    p!(
        o,
        "<aside id=\"wl-details\" aria-label=\"{0}\" hidden><h2>{0}</h2><div id=\"wl-details-body\"></div></aside>",
        s::DETAILS
    );
    o.push_str("</div>");
    o.push_str(&footer(doc));
    p!(
        o,
        "<script type=\"application/json\" id=\"withsay-lineage\">{}</script>",
        json_island(doc)
    );
    p!(o, "<script>{}</script></body></html>\n", VIEWER_JS);
    o
}
