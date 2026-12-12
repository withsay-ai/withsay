//! T12: wording. No banned word in any text a reader sees: the fixed strings, the string
//! literals of the crate, and the visible text of generated documents.
mod common;
use common::*;
use std::path::{Path, PathBuf};
use withsay_lineage::*;

const BANNED: [&str; 14] = [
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
    "withdrawn",
];

/// The words of `text` that are banned. The only allowed uses: the §19.2 sentence for `gone`,
/// and the §3 phrases ("declared withdrawn", "declared it withdrawn") for `withdrawn`.
fn offences(text: &str) -> Vec<String> {
    let lower = text
        .to_lowercase()
        .replace("this does not show the source is gone", " ")
        .replace("declared it withdrawn", " ")
        .replace("declared withdrawn", " ")
        .replace("source.withdrawn", " ")
        .replace("declared-withdrawn", " ");
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.starts_with("unlearn") || w.starts_with("forgot") || BANNED.contains(w))
        .map(str::to_string)
        .collect()
}

fn visible(d: &Doc) -> String {
    let mut t = vec![d.statement.clone(), d.subject.label.clone()];
    for n in &d.nodes {
        t.push(n.label.clone());
        t.extend(n.tags.iter().cloned());
        t.extend(n.fields.iter().map(|f| format!("{} {}", f.0, f.1)));
    }
    t.extend(d.story.iter().map(|s| s.text.clone()));
    t.extend(
        d.subjects
            .iter()
            .map(|r| format!("{} {}", r.label, r.statement)),
    );
    t.join("\n")
}

fn docs() -> Vec<Doc> {
    let c = claim_ledger();
    let s = source_ledger();
    let local = local_two(CLAIM_A);
    let mut redacted = opts();
    redacted.redact = Some(RedactedBy::Flag);
    let arg = format!("sha256:{}", &SRC_SHA[..12]);
    let mut out = vec![
        doc(&c, None, CLAIM_A, &opts()),
        doc(&c, Some(&local), CLAIM_A, &opts()),
        doc(&c, None, CLAIM_B, &opts()),
        doc(&c, Some(&local), "file:notes/deploy.md", &opts()),
        doc(&c, Some(&local), CLAIM_A, &redacted),
        doc(&s, None, &arg, &opts()),
        doc(&s, None, &arg, &redacted),
        doc(&s, None, "", &opts()),
    ];
    let mut windowed = opts();
    windowed.since = Some("2026-12-11".into());
    out.push(doc(&c, None, CLAIM_A, &windowed));
    out
}

#[test]
fn the_checker_finds_what_it_should() {
    for bad in [
        "it was deleted",
        "Unlearned!",
        "forgotten",
        "all clean",
        "the source is gone",
        "withdrawn by Withsay",
        "it is safe",
    ] {
        assert!(!offences(bad).is_empty(), "{bad}");
    }
    for good in [
        "not observed on the tested route x; this does not show the source is gone",
        "A caller declared it withdrawn for t-1",
        "declared withdrawn for t-1, effective 2026-12-10",
        "cleanup is a prefix, not a word",
    ] {
        assert!(offences(good).is_empty(), "{good}");
    }
}

#[test]
fn fixed_strings_hold_no_banned_word() {
    let mut all: Vec<&str> = strings::ALL.to_vec();
    all.extend(GAP_TEXT.iter().map(|g| g.1));
    all.push(HEADER);
    assert!(all.len() > 50);
    for s in all {
        assert!(offences(s).is_empty(), "{s:?}: {:?}", offences(s));
    }
}

#[test]
fn generated_documents_hold_no_banned_word() {
    for d in docs() {
        let t = visible(&d);
        assert!(
            offences(&t).is_empty(),
            "{}: {:?}",
            d.subject.id,
            offences(&t)
        );
        assert!(!t.contains("unlearn"));
    }
}

fn sources() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Double-quoted literals of a source file, without a real parser: enough to catch a word in a string.
fn literals(src: &str) -> Vec<String> {
    let (mut out, mut cur, mut inside, mut esc) = (Vec::new(), String::new(), false, false);
    for line in src.lines() {
        let line = line.trim_start();
        if !inside && (line.starts_with("//") || line.starts_with("#[")) {
            continue;
        }
        for c in line.chars() {
            if inside {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    inside = false;
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.push(c);
                }
            } else if c == '"' {
                inside = true;
            }
        }
        if inside {
            cur.push(' ');
        }
    }
    out
}

#[test]
fn string_literals_of_the_crate_hold_no_banned_word() {
    let mut seen = 0;
    for p in sources() {
        if p.ends_with("model.rs") {
            continue; // frozen: serde names such as `withdrawn` are the ledger's enum values
        }
        let src = std::fs::read_to_string(&p).unwrap();
        // The unit tests of a module are not text a reader sees.
        let body = src.split("#[cfg(test)]").next().unwrap();
        for l in literals(body) {
            seen += 1;
            assert!(
                offences(&l).is_empty(),
                "{}: {l:?} -> {:?}",
                p.display(),
                offences(&l)
            );
        }
    }
    assert!(seen > 200, "the literal scan found only {seen} strings");
}

#[test]
fn no_public_item_is_named_ok_passed_or_clean() {
    for p in sources() {
        if p.ends_with("model.rs") {
            continue;
        }
        for line in std::fs::read_to_string(&p).unwrap().lines() {
            let l = line.trim_start();
            let Some(rest) = l.strip_prefix("pub ") else {
                continue;
            };
            if rest.starts_with('(') {
                continue; // pub(crate) is not public
            }
            let name = rest
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            assert!(
                !["ok", "passed", "clean"].contains(&name),
                "{}: {l}",
                p.display()
            );
        }
    }
}

#[test]
fn fixed_texts_match_the_conformance_list_when_it_exists() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/wording.json");
    let Ok(text) = std::fs::read_to_string(&p) else {
        return;
    };
    let v: serde_json::Value = serde_json::from_str(&text).expect("wording.json is JSON");
    let flat = v.to_string();
    for (code, t) in GAP_TEXT {
        assert!(
            flat.contains(&serde_json::Value::from(t).to_string()),
            "gap text {code} is not in wording.json"
        );
    }
    assert!(
        flat.contains(&serde_json::Value::from(HEADER).to_string()),
        "HEADER is not in wording.json"
    );
}
