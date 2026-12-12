//! T5: goldens for the JSON and DOT bytes of T2's two ledgers and the phase-0 fixtures, byte
//! determinism, and `spec/lineage/lint.py` accepting every JSON output.
mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use withsay_lineage::*;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage")
}

fn cases() -> Vec<(&'static str, Doc)> {
    let c = claim_ledger();
    let s = source_ledger();
    let local = local_two(CLAIM_A);
    let src = format!("sha256:{}", &SRC_SHA[..12]);
    let mut redacted = opts();
    redacted.redact = Some(RedactedBy::Config);
    let mut since = opts();
    since.since = Some("2026-12-11".into());
    vec![
        ("claim_signed_only", doc(&c, None, CLAIM_A, &opts())),
        ("claim_with_index", doc(&c, Some(&local), CLAIM_A, &opts())),
        ("claim_no_erratum", doc(&c, None, CLAIM_B, &opts())),
        ("claim_since", doc(&c, None, CLAIM_A, &since)),
        ("claim_redacted", doc(&c, Some(&local), CLAIM_A, &redacted)),
        (
            "file",
            doc(&c, Some(&local), "file:notes/deploy.md", &opts()),
        ),
        ("source", doc(&s, None, &src, &opts())),
        ("source_redacted", doc(&s, None, &src, &redacted)),
        ("overview", doc(&s, None, "", &opts())),
    ]
}

#[test]
fn json_goldens() {
    for (name, d) in cases() {
        insta::assert_snapshot!(format!("{name}.json"), to_json(&d));
    }
}

#[test]
fn dot_goldens() {
    for (name, d) in cases() {
        insta::assert_snapshot!(format!("{name}.dot"), to_dot(&d));
    }
}

#[test]
fn fixture_dot_goldens() {
    let mut names: Vec<_> = std::fs::read_dir(root().join("fixtures"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    for p in names {
        let d: Doc = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        insta::assert_snapshot!(format!("fixture_{stem}.dot"), to_dot(&d));
    }
}

#[test]
fn the_same_ledger_gives_the_same_bytes() {
    let (a, b) = (cases(), cases());
    for ((n, x), (_, y)) in a.iter().zip(&b) {
        assert_eq!(to_json(x), to_json(y), "{n}");
        assert_eq!(to_dot(x), to_dot(y), "{n}");
        assert!(
            to_json(x).ends_with("}\n") && !to_json(x).contains('\r'),
            "{n}"
        );
        assert!(!to_dot(x).contains('\r'), "{n}");
    }
}

#[test]
fn dot_uses_quoted_strings_only() {
    for (n, d) in cases() {
        let t = to_dot(&d);
        assert!(t.starts_with("digraph "), "{n}");
        assert!(
            !t.contains("label=<") && !t.contains("<TABLE") && !t.contains("<table"),
            "{n}"
        );
        // Every `label=` is followed by a quoted string.
        for part in t.split("label=").skip(1) {
            assert!(
                part.starts_with('"'),
                "{n}: {}",
                &part[..part.len().min(30)]
            );
        }
        assert!(t.contains('{'), "{n}");
    }
}

#[test]
fn lint_accepts_every_json_output() {
    let lint = root().join("lint.py");
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("python3 is not installed; lint.py not run");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for (name, d) in cases() {
        let p = dir.path().join(format!("{name}.json"));
        std::fs::write(&p, to_json(&d)).unwrap();
        files.push(p);
    }
    let out = Command::new("python3")
        .arg(&lint)
        .args(&files)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "lint.py rejected an output:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
