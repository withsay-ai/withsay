//! Anchors (frameworks.md §18, A3–A6): checks of the git-remote copy of `checkpoints.txt` and of a
//! stored Rekor v2 entry, and the Rekor request body. Pure: the CLI runs git and the HTTP request.
//!
//! (u) Rekor: the SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public instance, are
//! not confirmed against a real Rekor. The response shape follows Rekor's CLIENTS.md.
use crate::checkpoint::{Checkpoint, note_key_id};
use crate::keys::{PublicKey, Signer};
use crate::ledger::checkpoints_path;
use crate::merkle::{Hash, leaf_hash, verify_inclusion};
use crate::verify::VerifyReport;
use base64::prelude::*;
use ed25519_dalek::Digest as _;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The local ref holding the anchored copy, and the ref `verify --against git-remote` fetches into.
pub const ANCHOR_REF: &str = "refs/withsay/checkpoints";
pub const REMOTE_REF: &str = "refs/withsay/remote-checkpoints";
pub const KEY_DETAILS: &str = "PKIX_ED25519_PH";

fn local_checkpoints(withsay_dir: &Path) -> Vec<(Checkpoint, [u8; 4], [u8; 64])> {
    std::fs::read_to_string(checkpoints_path(withsay_dir))
        .ok()
        .and_then(|t| Checkpoint::parse_all(&t).ok())
        .unwrap_or_default()
}

/// A4. Adds step-6 failures to `rep` (which must come from `verify` on the same ledger) and
/// returns the size of the newest remote checkpoint.
pub fn check_remote(rep: &mut VerifyReport, withsay_dir: &Path, remote_text: &str) -> u64 {
    let remote = match Checkpoint::parse_all(remote_text) {
        Ok(r) if !r.is_empty() => r,
        Ok(_) => {
            rep.fail(6, "git-remote", "not anchored");
            return 0;
        }
        Err(e) => {
            rep.fail(6, "git-remote", format!("remote checkpoints: {e}"));
            return 0;
        }
    };
    let local = local_checkpoints(withsay_dir);
    let mut newest = 0;
    for (n, rc) in remote.iter().enumerate() {
        let at = format!("remote checkpoint {n}");
        let (cp, kid, sig) = rc;
        let signed = rep.keys.iter().any(|k| {
            note_key_id(&cp.origin, k) == *kid && k.verify(cp.note_text().as_bytes(), sig)
        });
        if !signed {
            rep.fail(6, &at, "signature does not verify under a trusted key");
        }
        if cp.size > rep.entries {
            rep.fail(
                6,
                &at,
                format!(
                    "size {} exceeds the {} local entries: the local ledger was truncated after anchoring",
                    cp.size, rep.entries
                ),
            );
        } else if !local.contains(rc) {
            rep.fail(
                6,
                &at,
                "differs from every local checkpoint: the local ledger was rewritten after anchoring",
            );
        }
        newest = newest.max(cp.size);
    }
    newest
}

/// A5: the `POST /api/v2/log/entries` body for one checkpoint note.
pub fn rekor_request(note: &str, signer: &Signer) -> Value {
    let digest = ed25519_dalek::Sha512::digest(note.as_bytes());
    json!({"hashedRekordRequestV002": {
        "digest": BASE64_STANDARD.encode(digest),
        "signature": {
            "content": BASE64_STANDARD.encode(signer.sign_ph(note.as_bytes())),
            "verifier": {
                "publicKey": {"rawBytes": BASE64_STANDARD.encode(signer.public().spki_der())},
                "keyDetails": KEY_DETAILS,
            },
        },
    }})
}

/// Where `withsay anchor` stores the Rekor entry for the checkpoint of `size`.
pub fn rekor_entry_path(withsay_dir: &Path, size: u64) -> PathBuf {
    withsay_dir
        .join("anchors")
        .join("rekor")
        .join(format!("{size}.json"))
}

/// The stored entry with the largest checkpoint size, if any.
pub fn newest_rekor_entry(withsay_dir: &Path) -> Option<(u64, PathBuf)> {
    std::fs::read_dir(withsay_dir.join("anchors").join("rekor"))
        .ok()?
        .filter_map(|e| {
            let p = e.ok()?.path();
            let size = p
                .file_name()?
                .to_str()?
                .strip_suffix(".json")?
                .parse()
                .ok()?;
            Some((size, p))
        })
        .max_by_key(|(s, _)| *s)
}

/// A Rekor log key: base64 of the raw 32 bytes or of SPKI DER, or a path to a file holding either
/// (PEM armour allowed).
pub fn parse_rekor_key(s: &str) -> Result<PublicKey, String> {
    let decode = |t: &str| {
        let b64: String = t
            .lines()
            .filter(|l| !l.starts_with("-----"))
            .collect::<String>()
            .split_whitespace()
            .collect();
        let raw = BASE64_STANDARD.decode(b64).ok()?;
        match <[u8; 32]>::try_from(raw.as_slice()) {
            Ok(k) => Some(PublicKey(k)),
            Err(_) => PublicKey::from_spki_der(&raw),
        }
    };
    if let Some(k) = decode(s) {
        return Ok(k);
    }
    let text = std::fs::read_to_string(s).map_err(|e| format!("ledger.rekor_key {s}: {e}"))?;
    decode(&text).ok_or_else(|| format!("ledger.rekor_key {s}: not an Ed25519 public key"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RekorSummary {
    /// The local checkpoint size the entry anchors.
    pub size: u64,
    pub log_index: u64,
    pub tree_size: u64,
    /// True when Rekor's checkpoint signature was checked with `ledger.rekor_key`.
    pub checkpoint_checked: bool,
}

fn b64(v: &Value, what: &str) -> Result<Vec<u8>, String> {
    v.as_str()
        .and_then(|s| BASE64_STANDARD.decode(s).ok())
        .ok_or_else(|| format!("{what} is missing or not base64"))
}

/// Protobuf JSON writes int64 as a string; accept a number too.
fn int(v: &Value, what: &str) -> Result<u64, String> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| format!("{what} is missing or not an integer"))
}

/// A6, offline: the stored `TransparencyLogEntry` anchors one of `checkpoints` (with its note),
/// is signed by a trusted key, and its inclusion proof hashes to its `rootHash` (RFC 6962).
/// With `rekor_key`, Rekor's checkpoint must also be signed by that key and name the same tree.
/// `integratedTime` is ignored (always 0 in Rekor v2).
pub fn check_rekor(
    entry: &[u8],
    checkpoints: &[Checkpoint],
    trusted: &[PublicKey],
    rekor_key: Option<&PublicKey>,
) -> Result<RekorSummary, String> {
    let e: Value = serde_json::from_slice(entry).map_err(|e| format!("entry is not JSON: {e}"))?;
    let body_bytes = b64(&e["canonicalizedBody"], "canonicalizedBody")?;
    let body: Value = serde_json::from_slice(&body_bytes)
        .map_err(|_| "canonicalizedBody is not JSON".to_string())?;
    let spec = &body["spec"]["hashedRekordV002"];
    let digest = b64(&spec["data"]["digest"], "data.digest")?;
    // (u) the digest algorithm Rekor records for PKIX_ED25519_PH is not confirmed; only the bytes are checked.
    let cp = checkpoints
        .iter()
        .find(|c| ed25519_dalek::Sha512::digest(c.note_text().as_bytes())[..] == digest[..])
        .ok_or("the entry's digest matches no local checkpoint")?;
    let sig = &spec["signature"];
    if sig["verifier"]["keyDetails"].as_str() != Some(KEY_DETAILS) {
        return Err(format!("keyDetails is not {KEY_DETAILS}"));
    }
    let der = b64(
        &sig["verifier"]["publicKey"]["rawBytes"],
        "verifier.publicKey.rawBytes",
    )?;
    let key = PublicKey::from_spki_der(&der).ok_or("the entry's key is not an Ed25519 SPKI")?;
    if !trusted.contains(&key) {
        return Err(format!("the entry's key {} is not trusted", key.key_id()));
    }
    let sig: [u8; 64] = b64(&sig["content"], "signature.content")?
        .try_into()
        .map_err(|_| "signature.content is not 64 bytes")?;
    if !key.verify_ph(cp.note_text().as_bytes(), &sig) {
        return Err("the Ed25519ph signature does not verify".into());
    }
    let p = &e["inclusionProof"];
    let index = int(&p["logIndex"], "inclusionProof.logIndex")?;
    let tree_size = int(&p["treeSize"], "inclusionProof.treeSize")?;
    let root: Hash = b64(&p["rootHash"], "inclusionProof.rootHash")?
        .try_into()
        .map_err(|_| "inclusionProof.rootHash is not 32 bytes")?;
    let hashes = p["hashes"]
        .as_array()
        .ok_or("inclusionProof.hashes is missing")?
        .iter()
        .map(|h| {
            b64(h, "inclusionProof.hashes")?
                .try_into()
                .map_err(|_| "an inclusion proof hash is not 32 bytes".to_string())
        })
        .collect::<Result<Vec<Hash>, String>>()?;
    if !verify_inclusion(&leaf_hash(&body_bytes), index, tree_size, &hashes, &root) {
        return Err("the inclusion proof does not hash to rootHash".into());
    }
    if let Some(k) = rekor_key {
        let env = p["checkpoint"]["envelope"]
            .as_str()
            .ok_or("inclusionProof.checkpoint.envelope is missing")?;
        check_rekor_checkpoint(env, tree_size, &root, k)?;
    }
    Ok(RekorSummary {
        size: cp.size,
        log_index: index,
        tree_size,
        checkpoint_checked: rekor_key.is_some(),
    })
}

/// Rekor's checkpoint is a C2SP signed note: `origin\nsize\nroot\n[extensions]\n\n— name sig\n…`.
/// (u) assumes an Ed25519 log key and the C2SP key id; ECDSA log keys are not supported.
pub(crate) fn check_rekor_checkpoint(
    env: &str,
    size: u64,
    root: &Hash,
    key: &PublicKey,
) -> Result<(), String> {
    let bad = || "rekor checkpoint is malformed".to_string();
    let (text, sigs) = env.split_once("\n\n").ok_or_else(bad)?;
    let text = format!("{text}\n");
    let mut lines = text.lines().skip(1);
    let (Some(n), Some(r)) = (lines.next(), lines.next()) else {
        return Err(bad());
    };
    if n.parse::<u64>().ok() != Some(size)
        || BASE64_STANDARD.decode(r).ok().as_deref() != Some(&root[..])
    {
        return Err("rekor checkpoint names a different tree than the inclusion proof".into());
    }
    let signed = sigs.lines().any(|l| {
        let Some((name, blob)) = l.strip_prefix("\u{2014} ").and_then(|l| l.rsplit_once(' '))
        else {
            return false;
        };
        let blob = BASE64_STANDARD.decode(blob).unwrap_or_default();
        blob.len() == 68
            && blob[..4] == note_key_id(name, key)
            && blob[4..]
                .try_into()
                .is_ok_and(|s: [u8; 64]| key.verify(text.as_bytes(), &s))
    });
    if signed {
        Ok(())
    } else {
        Err("rekor checkpoint signature does not verify under ledger.rekor_key".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merkle::{inclusion_proof, root};

    fn cp(size: u64) -> Checkpoint {
        Checkpoint {
            origin: "withsay.local/t".into(),
            size,
            root: [size as u8; 32],
            config_sha256: "a".repeat(64),
        }
    }

    /// A TransparencyLogEntry as Rekor v2 returns it, for `note` at index 2 of a 5-leaf log.
    fn entry(req: &Value, log: &Signer) -> Value {
        let r = &req["hashedRekordRequestV002"];
        let body =
            json!({"apiVersion": "0.0.2", "kind": "hashedrekord", "spec": {"hashedRekordV002": {
            "data": {"algorithm": "SHA2_512", "digest": r["digest"]},
            "signature": r["signature"]}}})
            .to_string();
        let mut leaves: Vec<Hash> = (0..5u8).map(|i| leaf_hash(&[i])).collect();
        leaves[2] = leaf_hash(body.as_bytes());
        let rt = root(&leaves);
        let note = format!("log.example/t\n5\n{}\n", BASE64_STANDARD.encode(rt));
        let mut blob = note_key_id("log.example/t", &log.public()).to_vec();
        blob.extend(log.sign(note.as_bytes()));
        let envelope = format!(
            "{note}\n\u{2014} log.example/t {}\n",
            BASE64_STANDARD.encode(blob)
        );
        json!({"logIndex": "2", "logId": {"keyId": "AA=="}, "integratedTime": "0",
            "kindVersion": {"kind": "hashedrekord", "version": "0.0.2"},
            "inclusionProof": {"logIndex": "2", "treeSize": 5, "rootHash": BASE64_STANDARD.encode(rt),
                "hashes": inclusion_proof(&leaves, 2).iter().map(|h| BASE64_STANDARD.encode(h)).collect::<Vec<_>>(),
                "checkpoint": {"envelope": envelope}},
            "canonicalizedBody": BASE64_STANDARD.encode(&body)})
    }

    #[test]
    fn request_signature_is_ed25519ph_over_the_note() {
        let s = Signer::from_seed([3; 32]);
        let note = cp(4).note_text();
        let req = rekor_request(&note, &s);
        let r = &req["hashedRekordRequestV002"];
        let sig: [u8; 64] = BASE64_STANDARD
            .decode(r["signature"]["content"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        assert!(s.public().verify_ph(note.as_bytes(), &sig));
        // Ed25519ph is domain-separated from the plain signatures on receipts and checkpoints.
        assert!(!s.public().verify(note.as_bytes(), &sig));
        let der = BASE64_STANDARD
            .decode(
                r["signature"]["verifier"]["publicKey"]["rawBytes"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(der.len(), 44);
        assert_eq!(PublicKey::from_spki_der(&der), Some(s.public()));
        assert_eq!(
            BASE64_STANDARD
                .decode(r["digest"].as_str().unwrap())
                .unwrap()
                .len(),
            64
        );
    }

    #[test]
    fn check_rekor_accepts_a_good_entry_and_rejects_tampering() {
        let (s, log) = (Signer::from_seed([3; 32]), Signer::from_seed([4; 32]));
        let cps = [cp(2), cp(4)];
        let good = entry(&rekor_request(&cps[1].note_text(), &s), &log);
        let bytes = good.to_string().into_bytes();
        let sum = check_rekor(&bytes, &cps, &[s.public()], None).unwrap();
        assert_eq!(
            (
                sum.size,
                sum.log_index,
                sum.tree_size,
                sum.checkpoint_checked
            ),
            (4, 2, 5, false)
        );
        assert!(
            check_rekor(&bytes, &cps, &[s.public()], Some(&log.public()))
                .unwrap()
                .checkpoint_checked
        );
        assert!(check_rekor(&bytes, &cps, &[s.public()], Some(&s.public())).is_err());
        assert!(check_rekor(&bytes, &cps[..1], &[s.public()], None).is_err());
        assert!(check_rekor(&bytes, &cps, &[log.public()], None).is_err());
        let mut t = good.clone();
        t["inclusionProof"]["treeSize"] = json!("4");
        assert!(check_rekor(t.to_string().as_bytes(), &cps, &[s.public()], None).is_err());
        let mut t = good.clone();
        t["inclusionProof"]["hashes"][0] = json!(BASE64_STANDARD.encode([0u8; 32]));
        assert!(check_rekor(t.to_string().as_bytes(), &cps, &[s.public()], None).is_err());
        // A signature by the right key over another note.
        let other = rekor_request(&cps[0].note_text(), &s);
        let mut req = rekor_request(&cps[1].note_text(), &s);
        req["hashedRekordRequestV002"]["signature"] =
            other["hashedRekordRequestV002"]["signature"].clone();
        let t = entry(&req, &log);
        assert!(check_rekor(t.to_string().as_bytes(), &cps, &[s.public()], None).is_err());
    }

    #[test]
    fn rekor_key_forms() {
        let k = Signer::from_seed([5; 32]).public();
        assert_eq!(parse_rekor_key(&BASE64_STANDARD.encode(k.0)), Ok(k));
        let spki = BASE64_STANDARD.encode(k.spki_der());
        assert_eq!(parse_rekor_key(&spki), Ok(k));
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("rekor.pem");
        std::fs::write(
            &p,
            format!("-----BEGIN PUBLIC KEY-----\n{spki}\n-----END PUBLIC KEY-----\n"),
        )
        .unwrap();
        assert_eq!(parse_rekor_key(p.to_str().unwrap()), Ok(k));
        assert!(parse_rekor_key("/nonexistent/key").is_err());
    }
}
