//! T1: subject resolution (§4.6) and the log reader.
mod common;
use common::*;
use withsay_lineage::*;

fn err(l: &Led, local: Option<&Local>, arg: &str, o: &Options) -> LineageError {
    resolve(&l.entries, local, Some(arg), o).expect_err("must not resolve")
}

#[test]
fn no_argument_is_the_overview() {
    let l = claim_ledger();
    let s = resolve(&l.entries, None, None, &opts()).unwrap();
    assert_eq!(s.kind, SubjectKind::Overview);
    assert_eq!(s.query, None);
    let s = resolve(&l.entries, None, Some("  "), &opts()).unwrap();
    assert_eq!(s.kind, SubjectKind::Overview);
}

#[test]
fn erratum_forms_resolve_to_the_claim() {
    let l = claim_ledger();
    for arg in ["E-0001", "erratum:E-0001"] {
        let s = subject(&l, None, arg);
        assert_eq!(s.kind, SubjectKind::Claim, "{arg}");
        assert_eq!(s.id, format!("claim:{CLAIM_A}"));
        assert_eq!(s.query.as_deref(), Some(arg));
    }
    assert!(matches!(
        err(&l, None, "E-0099", &opts()),
        LineageError::NotFound(_)
    ));
    assert!(matches!(
        err(&l, None, "erratum:nope", &opts()),
        LineageError::NotFound(_)
    ));
}

#[test]
fn claim_prefix_forms_and_ambiguity() {
    let l = claim_ledger();
    let want = format!("claim:{CLAIM_A}");
    for arg in [
        format!("claim:{CLAIM_A}"),
        CLAIM_A.to_string(),
        CLAIM_A[..8].to_lowercase(),
        format!("claim:{}", &CLAIM_A[..7]),
    ] {
        let s = subject(&l, None, &arg);
        assert_eq!(
            (s.kind, s.id.as_str()),
            (SubjectKind::Claim, want.as_str()),
            "{arg}"
        );
    }
    // Claims A and B share the six-character prefix 01JF3M.
    match err(&l, None, "01JF3M", &opts()) {
        LineageError::Ambiguous(v) => {
            assert!(v.contains(&CLAIM_A.to_string()) && v.contains(&CLAIM_B.to_string()));
            assert!(v.len() <= 10);
        }
        e => panic!("expected Ambiguous, got {e:?}"),
    }
    // Shorter than six characters is not a claim prefix.
    assert!(matches!(
        err(&l, None, "claim:01JF3", &opts()),
        LineageError::NotFound(_)
    ));
}

#[test]
fn source_by_twelve_hex_and_with_id() {
    let l = source_ledger();
    let want = format!("source:{SRC_SHA}");
    for arg in [
        format!("source:sha256:{}", &SRC_SHA[..12]),
        format!("sha256:{}", &SRC_SHA[..12]),
        format!("source:pricing-agreement@sha256:{}", &SRC_SHA[..12]),
        format!("source:sha256:{SRC_SHA}"),
    ] {
        let s = subject(&l, None, &arg);
        assert_eq!(
            (s.kind, s.id.as_str()),
            (SubjectKind::Source, want.as_str()),
            "{arg}"
        );
    }
    for arg in [
        "source:sha256:561ee41b25",              // under 12 hex
        "source:other-name@sha256:561ee41b253f", // the hash is stored under a different id
        "source:sha256:000000000000",            // matches nothing
        "source:561ee41b253f",                   // no sha256: marker
    ] {
        assert!(
            matches!(err(&l, None, arg, &opts()), LineageError::NotFound(_)),
            "{arg}"
        );
    }
}

#[test]
fn file_relative_absolute_and_unknown() {
    let l = claim_ledger();
    let local = local_two(CLAIM_A);
    let mut o = opts();
    let s = resolve(&l.entries, Some(&local), Some("file:notes/deploy.md"), &o).unwrap();
    assert_eq!(
        (s.kind, s.id.as_str()),
        (SubjectKind::File, "file:notes/deploy.md")
    );
    let s = resolve(&l.entries, Some(&local), Some("file:./notes/deploy.md"), &o).unwrap();
    assert_eq!(s.id, "file:notes/deploy.md");
    // An absolute path under the repository root is the same subject.
    o.repo_root = Some("/work/repo".into());
    let s = resolve(
        &l.entries,
        Some(&local),
        Some("file:/work/repo/notes/deploy.md"),
        &o,
    )
    .unwrap();
    assert_eq!(s.id, "file:notes/deploy.md");
    // A path no receipt or row names, and a bare word, do not resolve.
    assert!(matches!(
        err(&l, Some(&local), "file:notes/never.md", &o),
        LineageError::NotFound(_)
    ));
    assert!(matches!(
        err(&l, Some(&local), "no-such-thing", &o),
        LineageError::NotFound(_)
    ));
    // Without the index only the signed strike locations name the path.
    let s = resolve(&l.entries, None, Some("file:MEMORY.md"), &o).unwrap();
    assert_eq!(s.id, "file:MEMORY.md");
}

#[test]
fn needs_local_names_the_claims_whose_rows_are_read() {
    let l = claim_ledger();
    let s = subject(&l, None, CLAIM_A);
    assert_eq!(needs_local(&l.entries, &s), vec![CLAIM_A.to_string()]);
    let s = subject(&l, None, "file:notes/deploy.md");
    assert_eq!(needs_local(&l.entries, &s), vec![CLAIM_A.to_string()]);
    let o = resolve(&l.entries, None, None, &opts()).unwrap();
    assert!(needs_local(&l.entries, &o).is_empty());
    let l = source_ledger();
    let s = subject(&l, None, &format!("sha256:{}", &SRC_SHA[..12]));
    assert!(needs_local(&l.entries, &s).is_empty());
}

#[test]
fn read_log_reads_a_real_ledger_and_keeps_an_unreadable_line() {
    use std::time::Duration;
    use withsay_core::{Claim, ReceiptBody, Verdict};
    use withsay_ledger::{Ledger, Signer};
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().join(".withsay");
    Ledger::init(&wd).unwrap();
    let signer = Signer::from_seed([7; 32]);
    let mut ledger = Ledger::open(&wd).unwrap();
    {
        let mut w = ledger.writer(&signer, Duration::from_secs(5)).unwrap();
        for k in 0..2 {
            let c: Claim = serde_json::from_value(claim(
                &format!("R{k:025}"),
                "git.push",
                "pushed to origin/main",
                "claude-code",
                "s",
            ))
            .unwrap();
            w.append(&ReceiptBody::Verdict {
                claim: c,
                probe: None,
                verdict: Verdict::Verified,
                reason: "ok".into(),
            })
            .unwrap();
        }
    }
    let log = wd.join("log/entries.jsonl");
    let mut text = std::fs::read(&log).unwrap();
    text.extend_from_slice(b"this is not a receipt\n");
    std::fs::write(&log, &text).unwrap();
    let got = read_log(&log).unwrap();
    assert_eq!(got.len(), 3);
    assert!(got.iter().enumerate().all(|(i, e)| e.index == i as u64));
    assert!(got[0].statement.is_some() && got[1].statement.is_some());
    assert_eq!(got[0].hash, withsay_ledger::receipt_hash(&got[0].line));
    assert!(got[2].statement.is_none());
    // The unreadable line is drawn, not skipped.
    let l = Led {
        entries: got,
        ..Led::default()
    };
    let d = doc(&l, None, "", &opts());
    assert!(d.evidence.iter().any(|e| e.kind == "unreadable"));
    assert!(matches!(
        read_log(&dir.path().join("missing")),
        Err(LineageError::Io(_))
    ));
}
