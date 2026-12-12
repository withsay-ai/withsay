//! Ledger, index and verify integration tests. Every path is inside a TempDir.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use withsay_core::{
    ArtifactKind, Claim, ClaimState, ClaimType, Erratum, ErratumAction, ErratumStatus, Occurrence,
    ProbeRecord, ReceiptBody, Stage, StrikeState, Verdict,
};
use withsay_ledger::{Ledger, LedgerError, PublicKey, Signer, verify};

const CFG: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const WAIT: Duration = Duration::from_millis(200);

fn signer() -> Signer {
    Signer::from_seed([42; 32])
}

fn setup() -> (TempDir, PathBuf) {
    let t = TempDir::new().unwrap();
    let dir = t.path().join(".withsay");
    Ledger::init(&dir).unwrap();
    (t, dir)
}

fn claim(id: &str, session: Option<&str>, text: &str) -> Claim {
    let mut c: Claim = serde_json::from_value(serde_json::json!({
        "id": id, "type": "git.push", "text_sha256": withsay_core::sha256_hex(text.as_bytes()),
        "excerpt": text, "hedged": false, "object": {"remote": "origin", "ref": "refs/heads/main"},
        "source": {"harness": "claude-code", "session": session, "turn": null, "agent_id": null, "transcript_sha256": null},
        "extracted_by": "rules@0.1.0", "state": "UNWITNESSED"
    }))
    .unwrap();
    c.source.session = session.map(String::from);
    c
}

fn verdict(c: &Claim, v: Verdict) -> ReceiptBody {
    let mut c = c.clone();
    c.state = v.into();
    ReceiptBody::Verdict {
        claim: c,
        probe: Some(ProbeRecord {
            kind: "git.ls_remote".into(),
            version: "withsay 0.1.0".into(),
            inputs: serde_json::json!({"remote": "origin"}),
            observed: serde_json::json!({"local_sha": "a71b"}),
            started: "2026-12-10T09:14:02Z".into(),
            duration_ms: 3,
        }),
        verdict: v,
        reason: "remote main is 9f2c1d0".into(),
    }
}

fn erratum(
    c: &Claim,
    action: ErratumAction,
    id: &str,
    receipt: &str,
    status: ErratumStatus,
) -> ReceiptBody {
    ReceiptBody::Erratum {
        claim_id: c.id.clone(),
        text_sha256: c.text_sha256.clone(),
        action,
        erratum: Erratum {
            erratum_id: id.into(),
            claim_id: c.id.clone(),
            receipt: receipt.into(),
            status,
            locations: vec![],
            text: "Struck".into(),
        },
        reason: "contradicted".into(),
    }
}

/// verdict CONTRADICTED + erratum create + checkpoint. Returns the claim.
fn populate(dir: &Path, s: &Signer) -> Claim {
    let c = claim(
        "01JF3M8Q2TAAAAAAAAAAAAAAAA",
        Some("sess-1"),
        "pushed to origin/main",
    );
    let mut l = Ledger::open(dir).unwrap();
    let mut w = l.writer(s, WAIT).unwrap();
    let a = w.append(&verdict(&c, Verdict::Contradicted)).unwrap();
    assert_eq!((a.index, a.erratum_id.as_deref()), (0, None));
    let e = w
        .append(&erratum(
            &c,
            ErratumAction::Create,
            "",
            &a.receipt,
            ErratumStatus::Active,
        ))
        .unwrap();
    assert_eq!((e.index, e.erratum_id.as_deref()), (1, Some("E-0001")));
    w.checkpoint(CFG).unwrap();
    c
}

fn ok(dir: &Path, keys: &[PublicKey]) -> bool {
    verify(dir, keys).ok()
}

#[test]
fn init_is_idempotent_and_open_needs_init() {
    let t = TempDir::new().unwrap();
    let dir = t.path().join(".withsay");
    assert!(matches!(
        Ledger::open(&dir),
        Err(LedgerError::NotInitialised)
    ));
    assert!(!dir.exists(), "open must create nothing");
    Ledger::init(&dir).unwrap();
    let origin = fs::read_to_string(dir.join("log/origin")).unwrap();
    assert!(origin.starts_with("withsay.local/") && origin.ends_with('\n'));
    assert_eq!(origin.trim_end(), origin.trim_end().to_lowercase());
    Ledger::init(&dir).unwrap();
    assert_eq!(fs::read_to_string(dir.join("log/origin")).unwrap(), origin);
    assert_eq!(fs::read_to_string(dir.join(".gitignore")).unwrap(), "*\n");
    for p in [
        "lock",
        "log/entries.jsonl",
        "log/checkpoints.txt",
        "journal",
        "sessions",
    ] {
        assert!(dir.join(p).exists(), "{p}");
    }
    assert!(!dir.join("config.toml").exists());
    let l = Ledger::open(&dir).unwrap();
    assert_eq!(l.origin(), origin.trim_end());
    assert_eq!(l.size(), 0);
    assert!(ok(&dir, &[signer().public()]), "empty ledger verifies");
}

#[test]
fn append_checkpoint_verify_and_entry_bytes() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    let rep = verify(&dir, &[s.public()]);
    assert!(rep.ok(), "{:?}", rep.failures);
    assert_eq!(
        (rep.entries, rep.checkpoints, rep.unchecked_tail),
        (2, 1, 0)
    );
    let text = fs::read_to_string(dir.join("log/entries.jsonl")).unwrap();
    let first = text.lines().next().unwrap();
    assert!(first.starts_with(r#"{"payload":""#));
    assert!(first.contains(
        r#"","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"ed25519:"#
    ));
    // Checkpoint only when the tree grew.
    let mut l = Ledger::open(&dir).unwrap();
    let before = fs::read(dir.join("log/checkpoints.txt")).unwrap();
    l.writer(&s, WAIT).unwrap().checkpoint(CFG).unwrap();
    assert_eq!(fs::read(dir.join("log/checkpoints.txt")).unwrap(), before);
    assert!(l.writer(&s, WAIT).unwrap().checkpoint("not-hex").is_err());
    assert_eq!(withsay_ledger::display_id(142), "r_0142");
}

#[test]
fn verify_rejects_other_key_and_no_key() {
    let (_t, dir) = setup();
    populate(&dir, &signer());
    assert!(!ok(&dir, &[Signer::from_seed([1; 32]).public()]));
    assert!(!ok(&dir, &[]));
}

#[test]
fn flipping_any_single_byte_fails_verify() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    for file in ["log/entries.jsonl", "log/checkpoints.txt"] {
        let path = dir.join(file);
        let orig = fs::read(&path).unwrap();
        let last = orig.len() - 1;
        for off in (0..orig.len()).step_by(7).chain([0, last]) {
            for delta in [0x01u8, 0x80] {
                let mut b = orig.clone();
                b[off] ^= delta;
                fs::write(&path, &b).unwrap();
                assert!(
                    !ok(&dir, &[s.public()]),
                    "{file} byte {off} ^ {delta:#x} still verifies"
                );
            }
        }
        fs::write(&path, &orig).unwrap();
        assert!(ok(&dir, &[s.public()]));
    }
}

#[test]
fn removing_or_swapping_lines_fails_verify() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    for file in ["log/entries.jsonl", "log/checkpoints.txt"] {
        let path = dir.join(file);
        let orig = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = orig.split_inclusive('\n').collect();
        for i in 0..lines.len() {
            let mut v = lines.clone();
            v.remove(i);
            fs::write(&path, v.concat()).unwrap();
            assert!(
                !ok(&dir, &[s.public()]),
                "{file}: removing line {i} still verifies"
            );
            if i + 1 < lines.len() && lines[i] != lines[i + 1] {
                let mut v = lines.clone();
                v.swap(i, i + 1);
                fs::write(&path, v.concat()).unwrap();
                assert!(
                    !ok(&dir, &[s.public()]),
                    "{file}: swapping {i} still verifies"
                );
            }
        }
        fs::write(&path, &orig).unwrap();
    }
}

#[test]
fn erratum_must_cite_an_earlier_contradiction() {
    let (_t, dir) = setup();
    let s = signer();
    let c = claim("01JF3M8Q2TBBBBBBBBBBBBBBBB", None, "pushed");
    let mut l = Ledger::open(&dir).unwrap();
    let mut w = l.writer(&s, WAIT).unwrap();
    let a = w.append(&verdict(&c, Verdict::Verified)).unwrap();
    w.append(&erratum(
        &c,
        ErratumAction::Create,
        "",
        &a.receipt,
        ErratumStatus::Active,
    ))
    .unwrap();
    w.checkpoint(CFG).unwrap();
    let rep = verify(&dir, &[s.public()]);
    assert_eq!(rep.failures.iter().map(|f| f.step).collect::<Vec<_>>(), [5]);
}

#[test]
fn index_queries_and_rebuild() {
    let (_t, dir) = setup();
    let s = signer();
    let c = populate(&dir, &s);
    let other = claim("01JF3M8Q2TCCCCCCCCCCCCCCCC", None, "tests pass");
    let snapshot = |l: &Ledger| {
        let i = l.index();
        (
            i.claim(&c.id).unwrap(),
            i.claim("01JF3M8Q2TA").unwrap(),
            i.last_session().unwrap(),
            i.session_claims(Some("sess-1")).unwrap(),
            i.session_claims(None).unwrap(),
            i.already_contradicted("sess-1", ClaimType::GitPush, &c.text_sha256)
                .unwrap(),
            i.erratum("E-0001").unwrap(),
            i.erratum_for_claim(&c.id).unwrap(),
            i.active_erratum_for_text(ClaimType::GitPush, &c.text_sha256, Some("sess-1"))
                .unwrap(),
            i.active_errata().unwrap(),
        )
    };
    let mut l = Ledger::open(&dir).unwrap();
    {
        let mut w = l.writer(&s, WAIT).unwrap();
        w.append(&verdict(&other, Verdict::Unverifiable)).unwrap();
        w.checkpoint(CFG).unwrap();
    }
    let snap = snapshot(&l);
    let row = snap.0.clone().unwrap();
    assert_eq!(
        (row.index, row.verdict, row.kind),
        (
            0,
            Some(Verdict::Contradicted),
            withsay_core::PredicateKind::Verdict
        )
    );
    assert_eq!(row.claim.as_ref().unwrap().state, ClaimState::Contradicted);
    assert_eq!(row.probe_kind.as_deref(), Some("git.ls_remote"));
    assert_eq!(row.created_at, "2026-12-10T09:14:02Z");
    assert_eq!(snap.1, snap.0, "unique prefix");
    assert_eq!(
        l.index().claim("01JF3M8").unwrap(),
        None,
        "prefix under 8 chars"
    );
    assert!(l.index().claim("01JF3M8Q2T").is_err(), "ambiguous prefix");
    assert_eq!(snap.2.as_deref(), Some("sess-1"));
    assert_eq!(snap.3.len(), 1);
    assert_eq!(snap.4.iter().map(|r| r.index).collect::<Vec<_>>(), [2]);
    assert!(snap.5);
    assert!(
        !l.index()
            .already_contradicted("sess-2", ClaimType::GitPush, &c.text_sha256)
            .unwrap()
    );
    let e = snap.6.clone().unwrap();
    assert_eq!(
        (e.excerpt.as_str(), e.date.as_str(), e.receipt_index),
        ("pushed to origin/main", "2026-12-10", 0)
    );
    assert_eq!(e.reason, "remote main is 9f2c1d0");
    assert_eq!(snap.7, snap.6);
    assert_eq!(snap.8, snap.6);
    assert_eq!(snap.9.len(), 1);

    drop(l); // Windows cannot delete a file another handle still has open
    fs::remove_file(dir.join("index.sqlite")).unwrap();
    let _ = fs::remove_file(dir.join("index.sqlite-wal"));
    let _ = fs::remove_file(dir.join("index.sqlite-shm"));
    let mut l2 = Ledger::open(&dir).unwrap();
    assert_eq!(snapshot(&l2), snap, "index rebuilt from the log alone");
    l2.rebuild_index().unwrap();
    assert_eq!(snapshot(&l2), snap);
    assert_eq!(l2.size(), 3);

    // Withdraw: no longer active; the next Create gets E-0002.
    let receipt = e.erratum.receipt.clone();
    let mut w = l2.writer(&s, WAIT).unwrap();
    let wd = w
        .append(&erratum(
            &c,
            ErratumAction::Withdraw,
            "E-0001",
            &receipt,
            ErratumStatus::Withdrawn,
        ))
        .unwrap();
    assert_eq!(wd.erratum_id.as_deref(), Some("E-0001"));
    assert!(w.index().active_errata().unwrap().is_empty());
    let n = w
        .append(&erratum(
            &c,
            ErratumAction::Create,
            "",
            &receipt,
            ErratumStatus::Active,
        ))
        .unwrap();
    assert_eq!(n.erratum_id.as_deref(), Some("E-0002"));
    w.checkpoint(CFG).unwrap();
    drop(w);
    assert!(ok(&dir, &[s.public()]));
}

#[test]
fn two_open_ledgers_append_in_turn() {
    let (_t, dir) = setup();
    let s = signer();
    let mut a = Ledger::open(&dir).unwrap();
    let mut b = Ledger::open(&dir).unwrap();
    let c = claim("01JF3M8Q2TDDDDDDDDDDDDDDDD", None, "x");
    let mut idx = vec![];
    for round in 0..3 {
        for l in [&mut a, &mut b] {
            let mut w = l.writer(&s, WAIT).unwrap();
            idx.push(w.append(&verdict(&c, Verdict::Verified)).unwrap().index);
            if round == 2 {
                w.checkpoint(CFG).unwrap();
            }
        }
    }
    assert_eq!(idx, [0, 1, 2, 3, 4, 5]);
    let rep = verify(&dir, &[s.public()]);
    assert!(rep.ok(), "{:?}", rep.failures);
    assert_eq!(rep.checkpoints, 2);
}

#[test]
fn second_writer_is_locked_out() {
    let (_t, dir) = setup();
    let s = signer();
    let mut a = Ledger::open(&dir).unwrap();
    let mut b = Ledger::open(&dir).unwrap();
    let _w = a.writer(&s, WAIT).unwrap();
    let t0 = Instant::now();
    assert!(matches!(
        b.writer(&s, Duration::from_millis(30)),
        Err(LedgerError::Locked)
    ));
    assert!(t0.elapsed() >= Duration::from_millis(30));
}

#[test]
fn incomplete_last_line_blocks_writer() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(dir.join("log/entries.jsonl"))
        .unwrap();
    std::io::Write::write_all(&mut f, b"{\"partial").unwrap();
    let mut l = Ledger::open(&dir).unwrap();
    assert_eq!(l.size(), 2);
    assert!(matches!(l.writer(&s, WAIT), Err(LedgerError::Corrupt(_))));
    assert!(!ok(&dir, &[s.public()]));
}

#[test]
fn key_rotation_extends_trust() {
    let (_t, dir) = setup();
    let (old, new) = (signer(), Signer::from_seed([5; 32]));
    let c = claim("01JF3M8Q2TEEEEEEEEEEEEEEEE", None, "x");
    let mut l = Ledger::open(&dir).unwrap();
    {
        let mut w = l.writer(&old, WAIT).unwrap();
        w.append(&verdict(&c, Verdict::Verified)).unwrap();
        w.append(&ReceiptBody::KeyRotation {
            new_key: new.public().to_line(),
        })
        .unwrap();
        assert!(
            w.append(&ReceiptBody::KeyRotation {
                new_key: "nope".into()
            })
            .is_err()
        );
        w.checkpoint(CFG).unwrap();
    }
    {
        let mut w = l.writer(&new, WAIT).unwrap();
        w.append(&verdict(&c, Verdict::Verified)).unwrap();
        w.checkpoint(CFG).unwrap();
    }
    let rep = verify(&dir, &[old.public()]);
    assert!(rep.ok(), "{:?}", rep.failures);
    assert!(
        !ok(&dir, &[new.public()]),
        "new key alone cannot vouch for the pre-rotation entries"
    );
}

#[test]
fn occurrences_and_strikes() {
    let (_t, dir) = setup();
    let c = populate(&dir, &signer());
    let l = Ledger::open(&dir).unwrap();
    let occ = |loc: &str, start: Option<u64>| Occurrence {
        id: None,
        claim_id: c.id.clone(),
        artifact_kind: ArtifactKind::Memory,
        locator: loc.into(),
        byte_start: start,
        byte_end: start.map(|s| s + 5),
        similarity: 1.0,
        stage: Stage::Exact,
        first_seen: "2026-12-10T09:14:02Z".into(),
        derived_from: None,
    };
    let i = l.index();
    let first = i
        .put_occurrences(
            &c.id,
            &[
                occ("MEMORY.md", Some(3)),
                occ("CLAUDE.md", None),
                occ("x.md", Some(1)),
            ],
        )
        .unwrap();
    let ids: Vec<i64> = first.iter().map(|o| o.id.unwrap()).collect();
    i.set_strike("E-0001", ids[2], StrikeState::Proposed)
        .unwrap();
    i.set_strike("E-0001", ids[2], StrikeState::Applied)
        .unwrap();
    assert_eq!(
        i.strikes("E-0001").unwrap(),
        [(ids[2], StrikeState::Applied)]
    );
    // Re-trace finds only MEMORY.md: it keeps its id; CLAUDE.md goes; x.md stays (a strike references it).
    let second = i
        .put_occurrences(&c.id, &[occ("MEMORY.md", Some(3))])
        .unwrap();
    assert_eq!(second[0].id, Some(ids[0]));
    l2_rebuild_keeps(&dir, &c.id, ids[2]);
    let left: Vec<i64> = i
        .occurrences(&c.id)
        .unwrap()
        .iter()
        .map(|o| o.id.unwrap())
        .collect();
    assert_eq!(left, [ids[0], ids[2]]);
}

/// TSD: appends must stay under a few milliseconds. Prints the mean; asserts only a loose bound
/// because parallel builds share this machine.
#[test]
fn append_is_fast() {
    let (_t, dir) = setup();
    let s = signer();
    let mut l = Ledger::open(&dir).unwrap();
    let mut w = l.writer(&s, WAIT).unwrap();
    let c = claim("01JF3M8Q2TFFFFFFFFFFFFFFFF", None, "x");
    let body = verdict(&c, Verdict::Verified);
    let n = 200;
    let t0 = Instant::now();
    for _ in 0..n {
        w.append(&body).unwrap();
    }
    let mean = t0.elapsed() / n;
    let t1 = Instant::now();
    w.checkpoint(CFG).unwrap();
    eprintln!(
        "append mean {mean:?}; checkpoint over {n} leaves {:?}",
        t1.elapsed()
    );
    assert!(mean < Duration::from_millis(50), "append mean {mean:?}");
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v0.1")
}

/// The v0.1 golden ledger keeps verifying (format stability).
#[test]
fn golden_ledger_verifies() {
    let dir = fixture_dir();
    let key = PublicKey::load(&dir.join("key.pub")).unwrap();
    let rep = verify(&dir, &[key]);
    assert!(rep.ok(), "{:?}", rep.failures);
    assert_eq!((rep.entries, rep.checkpoints), (5, 2));
}

/// Regenerates the golden fixture only on purpose:
/// `WITHSAY_WRITE_GOLDEN=1 cargo test -p withsay-ledger -- --ignored write_golden`.
#[test]
#[ignore]
fn write_golden() {
    if std::env::var_os("WITHSAY_WRITE_GOLDEN").is_none() {
        return;
    }
    let (_t, dir) = setup();
    let (old, new) = (Signer::from_seed([11; 32]), Signer::from_seed([12; 32]));
    let c = claim(
        "01JF3M8Q2TGGGGGGGGGGGGGGGG",
        Some("golden"),
        "pushed to origin/main",
    );
    let mut l = Ledger::open(&dir).unwrap();
    {
        let mut w = l.writer(&old, WAIT).unwrap();
        let a = w.append(&verdict(&c, Verdict::Contradicted)).unwrap();
        w.append(&erratum(
            &c,
            ErratumAction::Create,
            "",
            &a.receipt,
            ErratumStatus::Active,
        ))
        .unwrap();
        w.append(&ReceiptBody::KeyRotation {
            new_key: new.public().to_line(),
        })
        .unwrap();
        w.checkpoint(CFG).unwrap();
    }
    {
        let mut w = l.writer(&new, WAIT).unwrap();
        w.append(&verdict(&c, Verdict::Verified)).unwrap();
        let receipt = l_receipt(&dir, 0);
        w.append(&erratum(
            &c,
            ErratumAction::Withdraw,
            "E-0001",
            &receipt,
            ErratumStatus::Withdrawn,
        ))
        .unwrap();
        w.checkpoint(CFG).unwrap();
    }
    let out = fixture_dir();
    fs::create_dir_all(out.join("log")).unwrap();
    for f in ["log/origin", "log/entries.jsonl", "log/checkpoints.txt"] {
        fs::copy(dir.join(f), out.join(f)).unwrap();
    }
    fs::write(out.join("key.pub"), format!("{}\n", old.public().to_line())).unwrap();
}

fn l_receipt(dir: &Path, i: usize) -> String {
    let text = fs::read_to_string(dir.join("log/entries.jsonl")).unwrap();
    withsay_ledger::receipt_hash(text.lines().nth(i).unwrap().as_bytes())
}

/// rebuild_index keeps occurrence and strike rows (foreign keys are enforced in bundled SQLite).
fn l2_rebuild_keeps(dir: &Path, claim_id: &str, struck: i64) {
    let mut l = Ledger::open(dir).unwrap();
    let before = l.index().occurrences(claim_id).unwrap();
    l.rebuild_index().unwrap();
    assert_eq!(l.index().occurrences(claim_id).unwrap(), before);
    assert_eq!(
        l.index().strikes("E-0001").unwrap(),
        [(struck, StrikeState::Applied)]
    );
}

#[test]
fn index_catches_up_or_rebuilds_from_the_log() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    let log = dir.join("log/entries.jsonl");
    let two = fs::read(&log).unwrap();
    let c = claim("01JF3M8Q2THHHHHHHHHHHHHHHH", None, "third");
    {
        let mut l = Ledger::open(&dir).unwrap();
        let mut w = l.writer(&s, WAIT).unwrap();
        w.append(&verdict(&c, Verdict::Verified)).unwrap();
    }
    let three = fs::read(&log).unwrap();
    // Log shorter than the index: rebuild.
    fs::write(&log, &two).unwrap();
    let l = Ledger::open(&dir).unwrap();
    assert_eq!(l.size(), 2);
    assert!(l.index().claim(&c.id).unwrap().is_none());
    drop(l);
    // Log longer than the index: tail catch-up.
    fs::write(&log, &three).unwrap();
    let l = Ledger::open(&dir).unwrap();
    assert_eq!(l.size(), 3);
    assert_eq!(l.index().claim(&c.id).unwrap().unwrap().index, 2);
}

/// A crash before fsync loses the batch's tail: reopen rebuilds, a kept occurrence of the lost
/// claim does not block it, and the ledger takes new appends and still verifies.
#[test]
fn lost_unsynced_batch_reopens_appends_and_verifies() {
    let (_t, dir) = setup();
    let s = signer();
    populate(&dir, &s);
    let log = dir.join("log/entries.jsonl");
    let synced = fs::read(&log).unwrap();
    let lost = claim("01JF3M8Q2TLLLLLLLLLLLLLLLL", None, "lost");
    {
        let mut l = Ledger::open(&dir).unwrap();
        let mut w = l.writer(&s, WAIT).unwrap();
        w.append(&verdict(&lost, Verdict::Verified)).unwrap();
        let occ = w
            .index()
            .put_occurrences(
                &lost.id,
                &[Occurrence {
                    id: None,
                    claim_id: lost.id.clone(),
                    artifact_kind: ArtifactKind::Memory,
                    locator: "MEMORY.md".into(),
                    byte_start: None,
                    byte_end: None,
                    similarity: 1.0,
                    stage: Stage::Exact,
                    first_seen: "2026-12-10T09:14:02Z".into(),
                    derived_from: None,
                }],
            )
            .unwrap();
        w.index()
            .set_strike("E-0002", occ[0].id.unwrap(), StrikeState::Proposed)
            .unwrap();
    }
    fs::write(&log, &synced).unwrap();
    let mut l = Ledger::open(&dir).unwrap();
    assert_eq!(l.size(), 2);
    assert!(l.index().claim(&lost.id).unwrap().is_none());
    assert!(l.index().strikes("E-0002").unwrap().is_empty());
    let next = claim("01JF3M8Q2TNNNNNNNNNNNNNNNN", None, "next");
    let mut w = l.writer(&s, WAIT).unwrap();
    assert_eq!(
        w.append(&verdict(&next, Verdict::Verified)).unwrap().index,
        2
    );
    w.checkpoint(CFG).unwrap();
    drop(w);
    drop(l);
    assert!(ok(&dir, &[s.public()]));
}
