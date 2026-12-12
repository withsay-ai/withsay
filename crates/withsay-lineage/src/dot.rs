//! Graphviz output: quoted strings only, never HTML-like labels, one escape function.
use crate::HEADER;
use crate::model::*;
use std::fmt::Write;

/// A DOT double-quoted string. Backslashes are doubled so `\N`, `\G`, `\l` stay literal; line breaks
/// and other control characters never reach the output raw.
fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => out.push_str("\\n"),
            c if c.is_control() => {
                let _ = write!(out, "\\\\u{{{:04X}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn node_attrs(n: &Node) -> &'static str {
    match n.standing {
        Standing::Local => "style=dashed",
        Standing::Declared => "peripheries=2",
        Standing::NotObserved => "style=dotted",
        Standing::Undecided | Standing::NotTested => "style=\"dotted,filled\" fillcolor=lightgrey",
        Standing::NotRecorded => "shape=plaintext",
        Standing::NotShown => "style=\"rounded\"",
        Standing::Derived => "style=bold",
        Standing::Recorded => "",
    }
}

pub(crate) fn to_dot(doc: &Doc) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "digraph lineage {{");
    let _ = writeln!(s, "  label={};", q(HEADER));
    let _ = writeln!(s, "  labelloc=t;");
    let _ = writeln!(s, "  rankdir=LR;");
    let _ = writeln!(s, "  node [shape=box];");
    let _ = writeln!(
        s,
        "  // subject {} {} ({})",
        doc.subject.kind.as_str(),
        doc.status.as_str(),
        doc.nodes.len()
    );
    for (i, st) in [
        Stage::Origin,
        Stage::Found,
        Stage::Action,
        Stage::Output,
        Stage::Now,
    ]
    .into_iter()
    .enumerate()
    {
        let members: Vec<&Node> = doc.nodes.iter().filter(|n| n.stage == st).collect();
        if members.is_empty() {
            continue;
        }
        let _ = writeln!(s, "  subgraph cluster_{i} {{");
        let _ = writeln!(s, "    label={};", q(st.as_str()));
        for n in members {
            let tags = if n.tags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", n.tags.join(", "))
            };
            let _ = writeln!(
                s,
                "    {} [label={} {}];",
                q(&n.id),
                q(&format!("{}{}", n.label, tags)),
                node_attrs(n)
            );
        }
        let _ = writeln!(s, "  }}");
    }
    for e in &doc.edges {
        let style = match e.class {
            Class::Signed => "",
            Class::Declared => " arrowhead=empty",
            Class::Local => " style=dashed",
            Class::None => " style=dotted",
        };
        let _ = writeln!(
            s,
            "  {} -> {} [label={}{style}];",
            q(&e.from),
            q(&e.to),
            q(e.kind.as_str())
        );
    }
    for r in &doc.subjects {
        let _ = writeln!(
            s,
            "  {} [label={}];",
            q(&r.id),
            q(&format!("{}: {}", r.label, r.statement))
        );
    }
    let _ = writeln!(s, "}}");
    s
}

#[cfg(test)]
mod tests {
    use super::q;

    #[test]
    fn escapes() {
        assert_eq!(q("a\"b\\N\nc"), "\"a\\\"b\\\\N\\nc\"");
        assert!(!q("x\u{0}y").contains('\u{0}'));
    }
}
