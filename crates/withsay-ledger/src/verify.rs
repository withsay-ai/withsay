//! Offline verification (contract §3.8). Reads only the three log files; never panics on input bytes.
use crate::checkpoint::{Checkpoint, note_key_id};
use crate::dsse::{Envelope, PAYLOAD_TYPE, STATEMENT_TYPE, pae, receipt_hash};
use crate::keys::PublicKey;
use crate::ledger::{checkpoints_path, entries_path, read_origin};
use crate::merkle::{Hash, consistency_proof, leaf_hash, root, verify_consistency};
use base64::prelude::*;
use std::path::Path;
use withsay_core::{PREDICATE_TYPE, PredicateKind, Statement, Verdict};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyFailure {
    pub step: u8,
    pub at: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerifyReport {
    pub entries: u64,
    pub checkpoints: u64,
    pub unchecked_tail: u64,
    /// The trusted keys after every key_rotation entry (used by the anchor checks).
    pub keys: Vec<PublicKey>,
    pub failures: Vec<VerifyFailure>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.failures.is_empty()
    }

    pub fn fail(&mut self, step: u8, at: impl Into<String>, message: impl Into<String>) {
        self.failures.push(VerifyFailure {
            step,
            at: at.into(),
            message: message.into(),
        });
    }
}

/// Checks one line; returns the statement only when the signature verified under `trusted`.
fn check_entry(
    line: &[u8],
    i: usize,
    origin: &str,
    trusted: &[PublicKey],
) -> Result<Statement, String> {
    let env: Envelope = serde_json::from_slice(line).map_err(|_| "not a DSSE envelope")?;
    if serde_json::to_vec(&env).ok().as_deref() != Some(line) {
        return Err("envelope bytes are not in canonical form".into());
    }
    if env.payload_type != PAYLOAD_TYPE {
        return Err("wrong payloadType".into());
    }
    let [sig] = env.signatures.as_slice() else {
        return Err("expected exactly one signature".into());
    };
    let key = trusted
        .iter()
        .find(|k| k.key_id() == sig.keyid)
        .ok_or_else(|| format!("key {} is not trusted", sig.keyid))?;
    let payload = BASE64_STANDARD
        .decode(&env.payload)
        .map_err(|_| "payload is not base64")?;
    let sig_bytes: [u8; 64] = BASE64_STANDARD
        .decode(&sig.sig)
        .ok()
        .and_then(|s| s.try_into().ok())
        .ok_or("signature is not 64 bytes of base64")?;
    if !key.verify(&pae(PAYLOAD_TYPE, &payload), &sig_bytes) {
        return Err("signature does not verify".into());
    }
    // The statement reader skips the bytes of fields it does not know without checking them as UTF-8.
    if std::str::from_utf8(&payload).is_err() {
        return Err("payload is not UTF-8".into());
    }
    let st: Statement =
        serde_json::from_slice(&payload).map_err(|e| format!("payload is not a receipt: {e}"))?;
    let p = &st.predicate;
    if st.type_ != STATEMENT_TYPE || st.predicate_type != PREDICATE_TYPE {
        return Err("wrong _type or predicateType".into());
    }
    if p.key_id != sig.keyid {
        return Err("predicate.key_id differs from the signing key".into());
    }
    if p.ledger.index != i as u64 {
        return Err(format!("ledger.index is {}, line is {i}", p.ledger.index));
    }
    if p.ledger.origin != origin {
        return Err("ledger.origin differs from log/origin".into());
    }
    Ok(st)
}

/// The whole lines of the log, and the byte where the last of them ends.
fn complete_lines(bytes: &[u8]) -> (usize, Vec<&[u8]>) {
    let complete = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
    let lines = bytes[..complete]
        .split_inclusive(|&b| b == b'\n')
        .map(|l| &l[..l.len() - 1])
        .collect();
    (complete, lines)
}

/// The log against a head the caller kept (frameworks.md §21.5): entry `index` and the Merkle root over
/// entries 0 to `index`. It compares hashes only; signatures are `verify`'s.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct History {
    /// The last whole entry and the root over all of them; None for an empty or unreadable log.
    pub observed: Option<(u64, Hash)>,
    pub consistent: bool,
    /// Entries after the expected head: it says nothing about them.
    pub unchecked_suffix: Vec<u64>,
    /// Entries the expected head covers that the log does not hold.
    pub missing: Vec<u64>,
}

pub fn history(withsay_dir: &Path, index: u64, expected: &Hash) -> History {
    let bytes = std::fs::read(entries_path(withsay_dir)).unwrap_or_default();
    let leaves: Vec<Hash> = complete_lines(&bytes)
        .1
        .iter()
        .map(|l| leaf_hash(l))
        .collect();
    let n = leaves.len() as u64;
    History {
        observed: n.checked_sub(1).map(|last| (last, root(&leaves))),
        consistent: index < n && root(&leaves[..=index as usize]) == *expected,
        unchecked_suffix: (index.saturating_add(1)..n).collect(),
        missing: (n..=index).collect(),
    }
}

/// Reads only log/origin, log/entries.jsonl, log/checkpoints.txt. Never the index. Never writes.
pub fn verify(withsay_dir: &Path, trusted: &[PublicKey]) -> VerifyReport {
    let mut rep = VerifyReport::default();
    // Step 1: keys. `keys` grows with key_rotation entries; `added_at[k]` = entry index that added key k.
    if trusted.is_empty() {
        rep.fail(1, "keys", "no trusted public key");
    }
    let mut keys: Vec<PublicKey> = trusted.to_vec();
    let mut added_at: Vec<u64> = vec![0; keys.len()];

    // Step 2: envelopes.
    let origin = match read_origin(withsay_dir) {
        Ok(o) => o,
        Err(e) => {
            rep.fail(2, "log/origin", e.to_string());
            String::new()
        }
    };
    let bytes = match std::fs::read(entries_path(withsay_dir)) {
        Ok(b) => b,
        Err(e) => {
            rep.fail(2, "log/entries.jsonl", e.to_string());
            Vec::new()
        }
    };
    // A torn last line is not an entry: it is reported below and nothing repairs it (issue #13).
    let (complete, lines) = complete_lines(&bytes);
    rep.entries = lines.len() as u64;
    let leaves: Vec<Hash> = lines.iter().map(|l| leaf_hash(l)).collect();
    let mut stmts: Vec<Option<Statement>> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        match check_entry(line, i, &origin, &keys) {
            Ok(st) => {
                if st.predicate.kind == PredicateKind::KeyRotation {
                    match st.predicate.new_key.as_deref().map(PublicKey::parse_line) {
                        Some(Ok(k)) => {
                            keys.push(k);
                            added_at.push(i as u64 + 1);
                        }
                        _ => rep.fail(
                            2,
                            format!("entry {i}"),
                            "key_rotation without a valid new_key",
                        ),
                    }
                }
                stmts.push(Some(st));
            }
            Err(m) => {
                rep.fail(2, format!("entry {i}"), m);
                stmts.push(None);
            }
        }
    }

    if complete < bytes.len() {
        let verified = stmts.iter().flatten().count();
        rep.fail(
            2,
            "log/entries.jsonl",
            format!(
                "incomplete last line at byte {complete}; {verified} entries verified before it"
            ),
        );
    }

    // Step 3: roots.
    let text = std::fs::read(checkpoints_path(withsay_dir))
        .map_err(|e| e.to_string())
        .and_then(|b| String::from_utf8(b).map_err(|_| "checkpoints.txt is not UTF-8".to_string()));
    let cps = match text.and_then(|t| Checkpoint::parse_all(&t).map_err(|e| e.to_string())) {
        Ok(c) => c,
        Err(m) => {
            rep.fail(3, "log/checkpoints.txt", m);
            Vec::new()
        }
    };
    rep.checkpoints = cps.len() as u64;
    if rep.entries > 0 && cps.is_empty() {
        rep.fail(
            3,
            "log/checkpoints.txt",
            "entries are not covered by any checkpoint",
        );
    }
    let mut prev_size = 0u64;
    for (n, (cp, kid, sig)) in cps.iter().enumerate() {
        let at = format!("checkpoint {n}");
        if cp.origin != origin {
            rep.fail(3, &at, "origin differs from log/origin");
        }
        let signed = keys
            .iter()
            .zip(&added_at)
            .filter(|(_, from)| **from <= cp.size)
            .any(|(k, _)| {
                note_key_id(&cp.origin, k) == *kid && k.verify(cp.note_text().as_bytes(), sig)
            });
        if !signed {
            rep.fail(3, &at, "signature does not verify under a trusted key");
        }
        if n > 0 && cp.size <= prev_size {
            rep.fail(3, &at, "tree size does not increase");
        }
        prev_size = cp.size;
        if cp.size > rep.entries {
            rep.fail(
                3,
                &at,
                format!("size {} exceeds {} entries", cp.size, rep.entries),
            );
        } else if root(&leaves[..cp.size as usize]) != cp.root {
            rep.fail(3, &at, "root does not match the entries");
        }
    }
    if let Some((last, _, _)) = cps.last() {
        rep.unchecked_tail = rep.entries.saturating_sub(last.size);
    }

    // Step 4: consistency between successive checkpoints.
    for (n, pair) in cps.windows(2).enumerate() {
        let (a, b) = (&pair[0].0, &pair[1].0);
        if a.size < b.size && b.size <= rep.entries {
            let proof = consistency_proof(&leaves[..b.size as usize], a.size as usize);
            if !verify_consistency(a.size, b.size, &a.root, &b.root, &proof) {
                rep.fail(
                    4,
                    format!("checkpoint {}", n + 1),
                    "not consistent with the previous checkpoint",
                );
            }
        }
    }

    // Step 5: chain and errata.
    for (i, st) in stmts.iter().enumerate() {
        let Some(st) = st else { continue };
        let p = &st.predicate;
        let want = i.checked_sub(1).map(|j| receipt_hash(lines[j]));
        if p.prev_receipt != want {
            rep.fail(
                5,
                format!("entry {i}"),
                "prev_receipt does not match the previous entry",
            );
        }
        if p.kind == PredicateKind::Erratum {
            let cited = p.erratum.as_ref().and_then(|e| {
                (0..i).find(|&j| {
                    stmts[j].as_ref().is_some_and(|s| {
                        s.predicate.kind == PredicateKind::Verdict
                            && s.predicate.verdict == Some(Verdict::Contradicted)
                            && s.predicate
                                .claim
                                .as_ref()
                                .is_some_and(|c| c.id == e.claim_id)
                            && receipt_hash(lines[j]) == e.receipt
                    })
                })
            });
            if cited.is_none() {
                rep.fail(
                    5,
                    format!("entry {i}"),
                    "erratum does not cite an earlier CONTRADICTED receipt of its claim",
                );
            }
        }
    }
    rep.keys = keys;
    rep
}
