//! §20.1 (docs/design/frameworks.md): the tag hashes and the guard generation the index derives from withholding
//! receipts, and the upgrade of an index made before them. Every path is inside a TempDir.
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;
use withsay_core::{Claim, ProbeRecord, ReceiptBody, Verdict};
use withsay_ledger::{Ledger, Signer};

const CFG: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn setup() -> TempDir {
    let t = TempDir::new().unwrap();
    Ledger::init(&t.path().join(".withsay")).unwrap();
    t
}

/// Appends one withholding receipt, as the daemon shapes it for the index: the probe carries id, tags and rule.
fn receipt(dir: &Path, id: &str, tags: &[&str], observed: serde_json::Value) {
    let claim: Claim = serde_json::from_value(serde_json::json!({
        "id": "01JF3M8Q2TAAAAAAAAAAAAAAAA", "type": "git.push", "text_sha256": withsay_core::sha256_hex(id.as_bytes()),
        "excerpt": "synthetic", "hedged": false, "object": {"remote": "origin", "ref": "refs/heads/main"},
        "source": {"harness": "sdk", "session": null, "turn": null, "agent_id": null, "transcript_sha256": null},
        "extracted_by": "rules@0.1.0", "state": "UNVERIFIABLE"
    }))
    .unwrap();
    let mut ledger = Ledger::open(dir).unwrap();
    let signer = Signer::from_seed([42; 32]);
    let mut w = ledger.writer(&signer, Duration::from_millis(200)).unwrap();
    w.append(&ReceiptBody::Verdict {
        claim,
        probe: Some(ProbeRecord {
            kind: "subject.withholding".into(),
            version: "withsay 0.1.0".into(),
            inputs: serde_json::json!({"withholding": {"id": id, "tags": tags, "markers": []}}),
            observed,
            started: "2026-12-12T09:00:00Z".into(),
            duration_ms: 0,
        }),
        verdict: Verdict::Unverifiable,
        reason: "synthetic".into(),
    })
    .unwrap();
    w.checkpoint(CFG).unwrap();
}

fn rule(r: &str) -> serde_json::Value {
    serde_json::json!({"rule": r})
}

fn state(dir: &Path) -> (Vec<(String, String)>, u64) {
    let l = Ledger::open(dir).unwrap();
    (
        l.index().active_tags().unwrap(),
        l.index().guard_generation().unwrap(),
    )
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn active_tags_and_generation_follow_the_receipts() {
    let t = setup();
    let dir = t.path().join(".withsay");
    assert_eq!(state(&dir), (vec![], 0));

    receipt(&dir, "W-0001", &["aa", "bb"], rule("declared"));
    let one = pairs(&[("W-0001", "aa"), ("W-0001", "bb")]);
    assert_eq!(state(&dir), (one.clone(), 1));
    // A sighting does not change what is held.
    receipt(&dir, "W-0001", &[], rule("found_in_output"));
    assert_eq!(state(&dir), (one, 1));

    // Two holds on one tag: releasing one leaves the other.
    receipt(&dir, "W-0002", &["aa"], rule("declared"));
    assert_eq!(state(&dir).1, 3);
    receipt(&dir, "W-0001", &[], rule("released"));
    assert_eq!(state(&dir), (pairs(&[("W-0002", "aa")]), 4));

    // A restore changes the active set only when nothing remains.
    receipt(
        &dir,
        "W-0002",
        &[],
        serde_json::json!({"rule": "restored_identical", "remaining": 1}),
    );
    assert_eq!(state(&dir), (pairs(&[("W-0002", "aa")]), 4));
    receipt(
        &dir,
        "W-0002",
        &[],
        serde_json::json!({"rule": "restored_identical", "remaining": 0}),
    );
    assert_eq!(state(&dir), (vec![], 6));
}

#[test]
fn a_rebuild_gives_the_same_tags_and_generation() {
    let t = setup();
    let dir = t.path().join(".withsay");
    receipt(&dir, "W-0001", &["aa", "bb"], rule("declared"));
    receipt(&dir, "W-0002", &["cc"], rule("declared"));
    receipt(&dir, "W-0001", &[], rule("released"));
    let before = state(&dir);
    assert_eq!(before, (pairs(&[("W-0002", "cc")]), 3));
    Ledger::open(&dir).unwrap().rebuild_index().unwrap();
    assert_eq!(state(&dir), before);
}

/// The upgrade: an index made by an older binary has no tag rows and an up-to-date log position, so only the schema
/// number can make it read the log again. Without that an existing root admits tagged writes.
#[test]
fn an_older_index_with_an_active_hold_is_backfilled_on_open() {
    let t = setup();
    let dir = t.path().join(".withsay");
    receipt(&dir, "W-0001", &["aa"], rule("declared"));
    let db = rusqlite::Connection::open(dir.join("index.sqlite")).unwrap();
    db.execute_batch(
        "DROP TABLE withheld_tag;
         DELETE FROM meta WHERE key = 'guard_generation';
         UPDATE meta SET value = '1' WHERE key = 'schema';",
    )
    .unwrap();
    drop(db);
    assert_eq!(state(&dir), (pairs(&[("W-0001", "aa")]), 1));
    let db = rusqlite::Connection::open(dir.join("index.sqlite")).unwrap();
    let schema: String = db
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(schema, "3");
}
