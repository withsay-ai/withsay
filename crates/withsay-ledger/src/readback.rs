//! Readback of a Rekor entry (P-O6): what a log returns when asked for the entry again, checked
//! against what was sent and against the log's key. Pure: the CLI does the HTTP.
//!
//! (u) The read endpoints (`GET /api/v1/log/entries/{uuid}`, `GET /api/v1/log/entries?logIndex=N`,
//! `GET /api/v1/log`) and their JSON shapes are written from the public description of the Rekor v1
//! REST API, not from a call to a live log. The posted entry is Rekor v2 (spec section 11.1), which
//! has no lookup; a log that serves both is assumed. The log key must be an Ed25519 key; the
//! signature on the public instance's entries may use another key type, which this module refuses
//! to guess at.
use crate::anchor::check_rekor_checkpoint;
use crate::keys::PublicKey;
use crate::merkle::{Hash, leaf_hash, verify_inclusion};
use base64::prelude::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Fail,
    NotChecked,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Fail => "fail",
            Status::NotChecked => "not_checked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
}

/// A fetch: the response text, or the reason the fetch did not yield one.
pub type Fetch<'a> = Result<&'a str, &'a str>;

pub struct Input<'a> {
    /// The `hashedRekordRequestV002` request that was sent.
    pub request: &'a Value,
    /// The entry the submission returned, as stored in `anchors/rekor/<size>.json`.
    pub posted: &'a [u8],
    /// The log key, supplied by the caller out of band.
    pub log_key: &'a PublicKey,
    /// The uuid that was asked for: the hex leaf hash of the posted body.
    pub uuid: &'a str,
    pub by_uuid: Fetch<'a>,
    pub by_index: Fetch<'a>,
    pub head: Fetch<'a>,
}

/// Statements that hold whatever the checks say, for the report's `not_established` list.
pub const NOT_ESTABLISHED: [&str; 5] = [
    "that the endpoint is the public log: the log key was given by the operator and nothing here derives it",
    "that the read endpoints follow a live log: their shapes come from a public description, not from a call to a live log",
    "consistency between the signed tree head and the entry's tree when their sizes differ: no consistency proof was requested",
    "the time in the entry: integratedTime is the log's own claim and is read as data",
    "that anyone other than this machine has read the entry",
];

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn hash_hex(v: &Value, what: &str) -> Result<Hash, String> {
    v.as_str()
        .and_then(unhex)
        .and_then(|b| Hash::try_from(b).ok())
        .ok_or_else(|| format!("{what} is missing or not 32 bytes of hex"))
}

fn int(v: &Value, what: &str) -> Result<u64, String> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| format!("{what} is missing or not an integer"))
}

fn b64(v: &Value, what: &str) -> Result<Vec<u8>, String> {
    v.as_str()
        .and_then(|s| BASE64_STANDARD.decode(s).ok())
        .ok_or_else(|| format!("{what} is missing or not base64"))
}

/// The uuid to ask for: hex of the RFC 6962 leaf hash of the posted entry's body.
pub fn uuid_for(posted: &[u8]) -> Result<String, String> {
    let e: Value = serde_json::from_slice(posted).map_err(|e| format!("entry is not JSON: {e}"))?;
    Ok(hex(&leaf_hash(&b64(
        &e["canonicalizedBody"],
        "canonicalizedBody",
    )?)))
}

/// One entry from `{uuid: entry}` or `[{uuid: entry}]`; anything else is refused.
fn one_entry(text: &str) -> Result<(String, Value), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let map = match &v {
        Value::Array(a) if a.len() == 1 => a[0].as_object(),
        Value::Object(m) => Some(m),
        _ => None,
    };
    match map {
        Some(m) if m.len() == 1 => {
            let (k, e) = m.iter().next().expect("one key");
            Ok((k.clone(), e.clone()))
        }
        _ => Err("expected exactly one entry".into()),
    }
}

/// The signed entry timestamp covers the canonical JSON of four fields, keys in order.
fn set_message(e: &Value, body_b64: &str) -> Result<String, String> {
    let time = int(&e["integratedTime"], "integratedTime")?;
    let index = int(&e["logIndex"], "logIndex")?;
    let id = e["logID"].as_str().ok_or("logID is missing")?;
    Ok(format!(
        "{{\"body\":\"{body_b64}\",\"integratedTime\":{time},\"logID\":\"{id}\",\"logIndex\":{index}}}"
    ))
}

struct Proof {
    index: u64,
    size: u64,
    root: Hash,
    hashes: Vec<Hash>,
    checkpoint: String,
}

fn proof_of(e: &Value) -> Result<Proof, String> {
    let p = &e["verification"]["inclusionProof"];
    Ok(Proof {
        index: int(&p["logIndex"], "inclusionProof.logIndex")?,
        size: int(&p["treeSize"], "inclusionProof.treeSize")?,
        root: hash_hex(&p["rootHash"], "inclusionProof.rootHash")?,
        hashes: p["hashes"]
            .as_array()
            .ok_or("inclusionProof.hashes is missing")?
            .iter()
            .map(|h| hash_hex(h, "an inclusion proof hash"))
            .collect::<Result<_, _>>()?,
        checkpoint: p["checkpoint"]
            .as_str()
            .ok_or("inclusionProof.checkpoint is missing")?
            .to_string(),
    })
}

/// A note's size and root, from its first three lines.
fn note_head(note: &str) -> Result<(u64, Hash), String> {
    let mut l = note.lines().skip(1);
    let size = l.next().and_then(|s| s.parse().ok());
    let root = l
        .next()
        .and_then(|s| BASE64_STANDARD.decode(s).ok())
        .and_then(|b| Hash::try_from(b).ok());
    size.zip(root).ok_or_else(|| "note is malformed".into())
}

fn body_matches(body: &[u8], request: &Value) -> Result<String, String> {
    let b: Value = serde_json::from_slice(body).map_err(|_| "the body is not JSON".to_string())?;
    let s = &b["spec"]["hashedRekordV002"];
    let r = &request["hashedRekordRequestV002"];
    let pairs = [
        ("digest", &s["data"]["digest"], &r["digest"]),
        (
            "signature",
            &s["signature"]["content"],
            &r["signature"]["content"],
        ),
        (
            "public key",
            &s["signature"]["verifier"]["publicKey"]["rawBytes"],
            &r["signature"]["verifier"]["publicKey"]["rawBytes"],
        ),
        (
            "keyDetails",
            &s["signature"]["verifier"]["keyDetails"],
            &r["signature"]["verifier"]["keyDetails"],
        ),
    ];
    for (n, got, want) in pairs {
        if got.is_null() || got != want {
            return Err(format!("the stored {n} differs from the one sent"));
        }
    }
    Ok("digest, signature, public key and keyDetails equal the request".into())
}

fn put(out: &mut Vec<Check>, name: &'static str, r: Result<String, String>) {
    let (status, detail) = match r {
        Ok(d) => (Status::Ok, d),
        Err(d) => (Status::Fail, d),
    };
    out.push(Check {
        name,
        status,
        detail,
    });
}

fn skip(out: &mut Vec<Check>, name: &'static str, why: &str) {
    out.push(Check {
        name,
        status: Status::NotChecked,
        detail: why.into(),
    });
}

/// Every check, in a fixed order, each as data. A check whose input is missing is `not_checked`.
pub fn readback(i: &Input) -> Vec<Check> {
    let mut out = Vec::new();
    let by_uuid = i.by_uuid.map_err(String::from).and_then(one_entry);
    put(
        &mut out,
        "by_uuid_fetched",
        by_uuid
            .as_ref()
            .map(|(k, _)| format!("one entry, uuid {k}"))
            .map_err(Clone::clone),
    );
    let by_index = i.by_index.map_err(String::from).and_then(one_entry);
    put(
        &mut out,
        "by_index_fetched",
        by_index
            .as_ref()
            .map(|(k, _)| format!("one entry, uuid {k}"))
            .map_err(Clone::clone),
    );
    let posted: Result<Value, String> =
        serde_json::from_slice(i.posted).map_err(|e| format!("posted entry: {e}"));

    let Ok((key, e)) = &by_uuid else {
        for n in [
            "by_uuid_answers_the_request",
            "by_uuid_key_is_leaf_hash",
            "body_matches_submitted",
            "agrees_with_post",
            "inclusion_proof",
            "entry_checkpoint_signature",
            "signed_entry_timestamp",
            "log_id",
            "by_index_same_entry",
            "tree_head_signature",
            "tree_head_not_stale",
            "tree_head_root",
        ] {
            skip(&mut out, n, "no entry was read back by uuid");
        }
        return out;
    };
    let body_text = e["body"].as_str().unwrap_or_default();
    let body = b64(&e["body"], "body");

    put(
        &mut out,
        "by_uuid_answers_the_request",
        if key.ends_with(i.uuid) {
            Ok("the uuid returned is the uuid asked for".into())
        } else {
            Err(format!("asked for {}, the log answered {key}", i.uuid))
        },
    );
    put(
        &mut out,
        "by_uuid_key_is_leaf_hash",
        body.as_ref().map_err(Clone::clone).and_then(|b| {
            let want = hex(&leaf_hash(b));
            if key.ends_with(&want) {
                Ok("the uuid ends in the leaf hash of the returned body".into())
            } else {
                Err(format!("uuid {key} does not end in the leaf hash {want}"))
            }
        }),
    );
    put(
        &mut out,
        "body_matches_submitted",
        body.as_ref()
            .map_err(Clone::clone)
            .and_then(|b| body_matches(b, i.request)),
    );
    let proof = proof_of(e);
    put(
        &mut out,
        "agrees_with_post",
        (|| {
            let p = posted.as_ref().map_err(Clone::clone)?;
            let posted_body = b64(&p["canonicalizedBody"], "posted canonicalizedBody")?;
            if body.as_ref().map_err(Clone::clone)? != &posted_body {
                return Err(
                    "the returned body differs from the body the submission returned".into(),
                );
            }
            let at = int(&p["inclusionProof"]["logIndex"], "posted logIndex")?;
            let got = proof.as_ref().map_err(Clone::clone)?.index;
            if at != got {
                return Err(format!("posted at log index {at}, read back at {got}"));
            }
            Ok(format!("body and log index {at} equal the submission's"))
        })(),
    );
    put(
        &mut out,
        "inclusion_proof",
        (|| {
            let p = proof.as_ref().map_err(Clone::clone)?;
            let leaf = leaf_hash(body.as_ref().map_err(Clone::clone)?);
            if verify_inclusion(&leaf, p.index, p.size, &p.hashes, &p.root) {
                Ok(format!(
                    "the leaf hashes to the root at index {} in a tree of {}",
                    p.index, p.size
                ))
            } else {
                Err("the inclusion proof does not hash the body to rootHash".into())
            }
        })(),
    );
    put(
        &mut out,
        "entry_checkpoint_signature",
        proof.as_ref().map_err(Clone::clone).and_then(|p| {
            let (n, r) = note_head(&p.checkpoint)?;
            if (n, r) != (p.size, p.root) {
                return Err("the entry's checkpoint names a different tree than its proof".into());
            }
            check_rekor_checkpoint(&p.checkpoint, n, &r, i.log_key)
                .map(|()| "the entry's checkpoint is signed by the log key".into())
        }),
    );
    put(
        &mut out,
        "signed_entry_timestamp",
        (|| {
            let sig: [u8; 64] = b64(
                &e["verification"]["signedEntryTimestamp"],
                "signedEntryTimestamp",
            )?
            .try_into()
            .map_err(|_| "signedEntryTimestamp is not 64 bytes")?;
            let msg = set_message(e, body_text)?;
            if i.log_key.verify(msg.as_bytes(), &sig) {
                Ok("the timestamp signature verifies under the log key".into())
            } else {
                Err("the signed entry timestamp does not verify under the log key".into())
            }
        })(),
    );
    put(&mut out, "log_id", {
        let want = hex(&Sha256::digest(i.log_key.spki_der()));
        if e["logID"].as_str() == Some(want.as_str()) {
            Ok("logID is the SHA-256 of the log key".into())
        } else {
            Err(format!("logID is not the SHA-256 of the log key ({want})"))
        }
    });
    put(
        &mut out,
        "by_index_same_entry",
        by_index
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|(k2, e2)| {
                let same = k2 == key
                    && e2["body"] == e["body"]
                    && e2["logIndex"] == e["logIndex"]
                    && e2["verification"] == e["verification"];
                if same {
                    Ok("lookup by index returns the same entry as lookup by uuid".into())
                } else {
                    Err(format!(
                        "lookup by index returned {k2}, not the entry read by uuid"
                    ))
                }
            }),
    );

    // The signed tree head.
    let head = i.head.map_err(String::from).and_then(|t| {
        let v: Value = serde_json::from_str(t).map_err(|e| format!("not JSON: {e}"))?;
        let note = v["signedTreeHead"]
            .as_str()
            .ok_or("signedTreeHead is missing")?
            .to_string();
        let (n, r) = note_head(&note)?;
        Ok((note, n, r))
    });
    let Ok((note, n, r)) = head else {
        let why = head.err().unwrap_or_default();
        put(&mut out, "tree_head_signature", Err(why));
        skip(&mut out, "tree_head_not_stale", "no tree head");
        skip(&mut out, "tree_head_root", "no tree head");
        return out;
    };
    put(
        &mut out,
        "tree_head_signature",
        check_rekor_checkpoint(&note, n, &r, i.log_key)
            .map(|()| format!("the tree head of size {n} is signed by the log key")),
    );
    match &proof {
        Err(_) => {
            skip(&mut out, "tree_head_not_stale", "no inclusion proof");
            skip(&mut out, "tree_head_root", "no inclusion proof");
        }
        Ok(p) if n < p.size => {
            put(
                &mut out,
                "tree_head_not_stale",
                Err(format!(
                    "the tree head covers {n} entries, older than the entry's tree of {}",
                    p.size
                )),
            );
            skip(
                &mut out,
                "tree_head_root",
                "the tree head is older than the proof",
            );
        }
        Ok(p) => {
            put(
                &mut out,
                "tree_head_not_stale",
                Ok(format!(
                    "the tree head covers {n} entries, the entry's tree {}",
                    p.size
                )),
            );
            if n == p.size {
                put(
                    &mut out,
                    "tree_head_root",
                    if r == p.root {
                        Ok("the signed root equals the proof's root".into())
                    } else {
                        Err("the signed tree head has the same size and a different root".into())
                    },
                );
            } else {
                skip(
                    &mut out,
                    "tree_head_root",
                    "the head is larger than the proof's tree; no consistency proof was requested",
                );
            }
        }
    }
    out
}

/// The record a run stores and `spec/verifier/anchor.mjs` re-reads: what was sent, what came
/// back (the response text as received), the key, and each check as data.
pub fn record(i: &Input, checks: &[Check], result: &str, scope: Value) -> Value {
    let mut fetched = serde_json::Map::new();
    for (k, f) in [
        ("by_uuid", i.by_uuid),
        ("by_index", i.by_index),
        ("tree_head", i.head),
    ] {
        match f {
            Ok(t) => fetched.insert(k.into(), t.into()),
            Err(e) => fetched.insert(format!("{k}_error"), e.into()),
        };
    }
    serde_json::json!({
        "kind": "rekor-readback",
        "scope": scope,
        "log_key_spki_b64": BASE64_STANDARD.encode(i.log_key.spki_der()),
        "uuid": i.uuid,
        "request": i.request,
        "posted": serde_json::from_slice::<Value>(i.posted).unwrap_or(Value::Null),
        "fetched": fetched,
        "checks": checks.iter().map(|c| serde_json::json!({
            "name": c.name, "status": c.status.as_str(), "detail": c.detail})).collect::<Vec<_>>(),
        "result": result,
        "not_established": NOT_ESTABLISHED,
    })
}

/// `refused` when any check failed, `incomplete` when none failed and some were not checked,
/// otherwise `verified`.
pub fn result(checks: &[Check]) -> &'static str {
    if checks.iter().any(|c| c.status == Status::Fail) {
        "refused"
    } else if checks.iter().any(|c| c.status == Status::NotChecked) {
        "incomplete"
    } else {
        "verified"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Signer;
    use std::path::Path;

    fn vectors() -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/anchor/vectors.json");
        serde_json::from_slice(&std::fs::read(p).expect("spec/anchor/vectors.json")).unwrap()
    }

    /// The same cases `spec/verifier/anchor.test.mjs` reads: each must end with exactly the
    /// failed checks the file names, and the result it names.
    #[test]
    fn shared_vectors_give_the_named_failures() {
        let v = vectors();
        let mut ran = 0;
        for c in v["cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let want = &c["expect"];
            let key_b64 = c["log_key_spki_b64"].as_str().unwrap();
            let der = BASE64_STANDARD.decode(key_b64).unwrap();
            let Some(key) = PublicKey::from_spki_der(&der) else {
                assert_eq!(
                    c["key_type"], "ecdsa-p256",
                    "{name}: only an ECDSA key may be unreadable here"
                );
                continue;
            };
            let f = &c["fetched"];
            let text = |k: &str| match &f[k] {
                Value::String(s) => Ok(s.as_str()),
                _ => Err(f[format!("{k}_error")].as_str().unwrap_or("no response")),
            };
            let posted = serde_json::to_vec(&c["posted"]).unwrap();
            let input = Input {
                request: &c["request"],
                posted: &posted,
                log_key: &key,
                uuid: c["uuid"].as_str().unwrap(),
                by_uuid: text("by_uuid"),
                by_index: text("by_index"),
                head: text("tree_head"),
            };
            let checks = readback(&input);
            let failed: Vec<&str> = checks
                .iter()
                .filter(|c| c.status == Status::Fail)
                .map(|c| c.name)
                .collect();
            let want_failed: Vec<&str> = want["failed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect();
            assert_eq!(failed, want_failed, "{name}: {checks:?}");
            assert_eq!(result(&checks), want["result"], "{name}");
            ran += 1;
        }
        assert!(ran >= 9, "ran {ran} cases");
    }

    #[test]
    fn a_log_key_that_is_not_the_one_given_is_refused() {
        // The honest vector read with another key: every signature check refuses.
        let v = vectors();
        let c = &v["cases"][0];
        let other = Signer::from_seed([9; 32]).public();
        let f = &c["fetched"];
        let posted = serde_json::to_vec(&c["posted"]).unwrap();
        let checks = readback(&Input {
            request: &c["request"],
            posted: &posted,
            log_key: &other,
            uuid: c["uuid"].as_str().unwrap(),
            by_uuid: Ok(f["by_uuid"].as_str().unwrap()),
            by_index: Ok(f["by_index"].as_str().unwrap()),
            head: Ok(f["tree_head"].as_str().unwrap()),
        });
        let failed: Vec<_> = checks
            .iter()
            .filter(|c| c.status == Status::Fail)
            .map(|c| c.name)
            .collect();
        assert_eq!(
            failed,
            [
                "entry_checkpoint_signature",
                "signed_entry_timestamp",
                "log_id",
                "tree_head_signature"
            ]
        );
    }
}
