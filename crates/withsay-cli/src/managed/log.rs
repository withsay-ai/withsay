//! Appends to a scope's ledger through a `Custody`, so the signing key need not be a file the process holds.
//!
//! This writes the same bytes as `withsay_ledger::Writer` (DSSE line, C2SP checkpoint) using only the ledger
//! crate's public parts, and takes the same `lock` file. `withsay verify` and the index read what it writes; the
//! tests check that. It writes verdict receipts for text given to `managed record`, key rotations and checkpoints,
//! and nothing else.

use super::custody::Custody;
use super::scope::Scope;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::{Duration, Instant};
use withsay_core::{
    Claim, ClaimObject, ClaimState, ClaimType, Harness, LedgerRef, PREDICATE_TYPE, Predicate,
    PredicateKind, Source, Statement, Subject, Verdict, new_id, sha256_hex,
};
use withsay_ledger::merkle::{leaf_hash, root};
use withsay_ledger::{Checkpoint, PAYLOAD_TYPE, PublicKey, note_key_id, pae, receipt_hash};

const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";

pub fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Holds the ledger's `lock` file until dropped (polls up to 5 s), the file the daemon's writer takes.
pub struct Lock(#[allow(dead_code)] fs::File);

pub fn lock(scope: &Scope) -> Result<Lock, String> {
    let path = scope.file(".withsay/lock")?;
    let f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!(".withsay/lock: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Lock(f)),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err("the ledger is locked by another withsay process".into());
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
    }
}

pub struct Head {
    pub origin: String,
    pub lines: Vec<Vec<u8>>,
}

impl Head {
    pub fn read(scope: &Scope) -> Result<Head, String> {
        let origin = String::from_utf8(scope.read(".withsay/log/origin")?)
            .map_err(|_| "log/origin is not UTF-8")?
            .strip_suffix('\n')
            .filter(|o| !o.is_empty())
            .ok_or("log/origin is malformed")?
            .to_string();
        let bytes = scope.read(".withsay/log/entries.jsonl")?;
        if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
            return Err(
                "log/entries.jsonl ends with an incomplete line: no entry is appended".into(),
            );
        }
        let lines = bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(<[u8]>::to_vec)
            .collect();
        Ok(Head { origin, lines })
    }
    pub fn size(&self) -> u64 {
        self.lines.len() as u64
    }
}

/// Appends one receipt signed by `c`. `fill` sets the kind-specific fields and names the subject.
fn append(
    scope: &Scope,
    c: &dyn Custody,
    kind: PredicateKind,
    fill: impl FnOnce(&mut Predicate) -> Subject,
) -> Result<u64, String> {
    let _lock = lock(scope)?;
    let head = Head::read(scope)?;
    let mut p = Predicate {
        kind,
        claim: None,
        probe: None,
        verdict: None,
        reason: None,
        erratum: None,
        action: None,
        new_key: None,
        key_id: c.public().key_id(),
        prev_receipt: head.lines.last().map(|l| receipt_hash(l)),
        ledger: LedgerRef {
            origin: head.origin.clone(),
            index: head.size(),
        },
    };
    let subject = fill(&mut p);
    let payload = serde_json::to_vec(&Statement {
        type_: STATEMENT_TYPE.into(),
        subject: vec![subject],
        predicate_type: PREDICATE_TYPE.into(),
        predicate: p,
    })
    .map_err(|e| e.to_string())?;
    let sig = c.sign(&pae(PAYLOAD_TYPE, &payload))?;
    // Field order is the wire order (payload, payloadType, signatures; keyid, sig).
    let mut line = serde_json::to_vec(&serde_json::json!({
        "payload": b64(&payload),
        "payloadType": PAYLOAD_TYPE,
        "signatures": [{"keyid": c.public().key_id(), "sig": b64(&sig)}],
    }))
    .map_err(|e| e.to_string())?;
    line.push(b'\n');
    let mut f = OpenOptions::new()
        .append(true)
        .open(scope.file(".withsay/log/entries.jsonl")?)
        .map_err(|e| e.to_string())?;
    f.write_all(&line)
        .and_then(|_| f.sync_data())
        .map_err(|e| e.to_string())?;
    Ok(head.size())
}

fn note_claim(text: &str) -> Claim {
    Claim {
        id: new_id(),
        claim_type: ClaimType::ActionOther,
        text_sha256: sha256_hex(text.as_bytes()),
        excerpt: text.chars().take(120).collect(),
        hedged: false,
        object: ClaimObject::default(),
        source: Source {
            harness: Harness::Cli,
            session: Some("managed".into()),
            turn: None,
            agent_id: None,
            transcript_sha256: None,
        },
        extracted_by: "managed-record".into(),
        state: ClaimState::Unverifiable,
    }
}

/// A verdict receipt for `text`: UNVERIFIABLE, no probe was run. Returns (entry index, claim id).
pub fn append_note(scope: &Scope, c: &dyn Custody, text: &str) -> Result<(u64, String), String> {
    let claim = note_claim(text);
    let id = claim.id.clone();
    let i = append(scope, c, PredicateKind::Verdict, |p| {
        let s = Subject {
            name: format!("claim:{}", claim.id),
            digest: [("sha256".to_string(), claim.text_sha256.clone())].into(),
        };
        p.claim = Some(claim);
        p.verdict = Some(Verdict::Unverifiable);
        p.reason = Some("recorded by managed record; no probe was run".into());
        s
    })?;
    Ok((i, id))
}

/// A key rotation entry signed by `c` (the old key), naming `new`.
pub fn append_rotation(scope: &Scope, c: &dyn Custody, new: &PublicKey) -> Result<u64, String> {
    append(scope, c, PredicateKind::KeyRotation, |p| {
        p.new_key = Some(new.to_line());
        Subject {
            name: format!("key:{}", new.key_id()),
            digest: [("sha256".to_string(), sha256_hex(&new.0))].into(),
        }
    })
}

/// Signs and appends a checkpoint over every entry when none covers them yet. Returns the size, or None.
pub fn checkpoint(scope: &Scope, c: &dyn Custody) -> Result<Option<u64>, String> {
    let _lock = lock(scope)?;
    let head = Head::read(scope)?;
    let path = scope.file(".withsay/log/checkpoints.txt")?;
    let text = fs::read_to_string(&path).map_err(|e| format!("log/checkpoints.txt: {e}"))?;
    let last = Checkpoint::parse_all(&text)
        .map_err(|e| e.to_string())?
        .last()
        .map_or(0, |c| c.0.size);
    if head.size() <= last {
        return Ok(None);
    }
    let leaves: Vec<_> = head.lines.iter().map(|l| leaf_hash(l)).collect();
    let cp = Checkpoint {
        origin: head.origin.clone(),
        size: head.size(),
        root: root(&leaves),
        config_sha256: sha256_hex(&scope.read("custody.json")?),
    };
    let note = cp.note_text();
    let sig = c.sign(note.as_bytes())?;
    let mut blob = note_key_id(&cp.origin, &c.public()).to_vec();
    blob.extend_from_slice(&sig);
    let record = format!("{note}\n\u{2014} {} {}\n\n", cp.origin, b64(&blob));
    let mut f = OpenOptions::new()
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    f.write_all(record.as_bytes())
        .and_then(|_| f.sync_data())
        .map_err(|e| e.to_string())?;
    Ok(Some(head.size()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managed::{custody, scope::Root};
    use withsay_core::ReceiptBody;
    use withsay_ledger::{Ledger, Signer};

    #[test]
    fn the_ledger_writer_and_this_appender_share_one_chain() {
        let t = tempfile::tempdir().unwrap();
        let scope = Root::open(&t.path().join("r"), true)
            .unwrap()
            .create("t")
            .unwrap();
        custody::init(&scope, None).unwrap();
        let c = custody::load(&scope).unwrap();
        append_note(&scope, &*c, "one").unwrap();
        log_checkpoint(&scope, &*c);
        let dir = scope.ledger().unwrap();
        let mut ledger = Ledger::open(&dir).unwrap();
        let signer = Signer::load(&scope.keys().unwrap()).unwrap();
        {
            let mut w = ledger.writer(&signer, Duration::from_secs(1)).unwrap();
            w.append(&ReceiptBody::Verdict {
                claim: note_claim("two"),
                probe: None,
                verdict: Verdict::Unverifiable,
                reason: "r".into(),
            })
            .unwrap();
            w.checkpoint(&"0".repeat(64)).unwrap();
        }
        append_note(&scope, &*c, "three").unwrap();
        log_checkpoint(&scope, &*c);
        let r = withsay_ledger::verify(&dir, &[signer.public()]);
        assert!(r.ok(), "{:?}", r.failures);
        assert_eq!((r.entries, r.checkpoints), (3, 3));
        // The index the ordinary reader keeps follows entries this appender wrote.
        assert_eq!(Ledger::open(&dir).unwrap().size(), 3);
    }

    fn log_checkpoint(scope: &Scope, c: &dyn Custody) {
        checkpoint(scope, c).unwrap().unwrap();
    }

    #[test]
    fn base64_vectors() {
        for (i, o) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
        ] {
            assert_eq!(b64(i), o);
        }
    }
}
