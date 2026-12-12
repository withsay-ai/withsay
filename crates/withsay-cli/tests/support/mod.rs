//! A stand-in Rekor for tests: std networking on 127.0.0.1 only, one thread, any number of
//! requests. It serves what `withsay anchor submit` and `anchor readback` use:
//! `POST /api/v2/log/entries`, `GET /api/v1/log/entries/{uuid}`,
//! `GET /api/v1/log/entries?logIndex=N` and `GET /api/v1/log`.
//!
//! The reply shapes follow the public description of the Rekor read API, not a call to a log.
//! Without a `Lie` the stand-in is honest. Each `Lie` changes exactly one thing in what the read
//! endpoints return and leaves the rest valid, so a refusal can be traced to that one change.
#![allow(dead_code)]

use base64::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use withsay_ledger::merkle::{Hash, inclusion_proof, leaf_hash, root};
use withsay_ledger::{Checkpoint, PublicKey, Signer, note_key_id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lie {
    /// The first hash of the inclusion proof is not the sibling.
    WrongProof,
    /// The checkpoint, the entry timestamp and the tree head are signed by another key.
    WrongKey,
    /// The log answers with a valid entry for different content.
    OtherContent,
    /// The signed tree head is older than the entry's tree.
    StaleHead,
    /// The reply by uuid ends before its declared length.
    Truncated,
    /// The stored body is cut to half its length.
    TruncatedBody,
    /// One bit of the signed entry timestamp is changed.
    TimestampTampered,
    /// Lookup by index returns a different valid entry.
    IndexDisagrees,
    /// A signed tree head of the same size with another root.
    HeadRootForked,
}

pub struct StandIn {
    pub port: u16,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

const ORIGIN: &str = "rekor.test - 1";
const SIZE: usize = 6;
const AT: usize = 3;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn note(s: &Signer, size: usize, r: &Hash) -> String {
    let text = format!("{ORIGIN}\n{size}\n{}\n", BASE64_STANDARD.encode(r));
    let mut blob = note_key_id(ORIGIN, &s.public()).to_vec();
    blob.extend(s.sign(text.as_bytes()));
    format!(
        "{text}\n\u{2014} {ORIGIN} {}\n",
        BASE64_STANDARD.encode(blob)
    )
}

struct Built {
    uuid: String,
    entry: Value,
    root: Hash,
}

/// The read-API entry for `body` at `at` of a tree of `size`, signed by `s`; `logID` names `log`.
fn build(s: &Signer, log: &PublicKey, body: &[u8], size: usize, at: usize) -> Built {
    let mut leaves: Vec<Hash> = (0..size as u8).map(|i| leaf_hash(&[i])).collect();
    leaves[at] = leaf_hash(body);
    let r = root(&leaves);
    let body_b64 = BASE64_STANDARD.encode(body);
    let log_id = hex(&Sha256::digest(log.spki_der()));
    let msg = format!(
        "{{\"body\":\"{body_b64}\",\"integratedTime\":1700000000,\"logID\":\"{log_id}\",\"logIndex\":{at}}}"
    );
    let entry = json!({
        "body": body_b64, "integratedTime": 1700000000, "logID": log_id, "logIndex": at,
        "verification": {
            "signedEntryTimestamp": BASE64_STANDARD.encode(s.sign(msg.as_bytes())),
            "inclusionProof": {
                "checkpoint": note(s, size, &r),
                "hashes": inclusion_proof(&leaves, at).iter().map(|h| hex(h)).collect::<Vec<_>>(),
                "logIndex": at, "rootHash": hex(&r), "treeSize": size,
            },
        },
    });
    Built {
        uuid: format!("0123456789abcdef{}", hex(&leaf_hash(body))),
        entry,
        root: r,
    }
}

fn head(s: &Signer, size: usize, r: &Hash) -> String {
    json!({"rootHash": hex(r), "signedTreeHead": note(s, size, r), "treeID": "0123456789abcdef",
        "treeSize": size, "inactiveShards": []})
    .to_string()
}

struct Reply {
    status: &'static str,
    body: String,
    /// Declare this many bytes more than are sent, then close.
    short_by: usize,
}

fn ok(body: String) -> Reply {
    Reply {
        status: "200 OK",
        body,
        short_by: 0,
    }
}

fn not_found() -> Reply {
    Reply {
        status: "404 Not Found",
        body: "{}".into(),
        short_by: 0,
    }
}

impl StandIn {
    /// `ledger` is the `.withsay` directory whose checkpoints the posted digest must match.
    pub fn start(ledger: PathBuf, log: Signer, lie: Option<Lie>) -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (stop2, seen2) = (stop.clone(), seen.clone());
        let thread = std::thread::spawn(move || {
            let honest = log.public();
            let liar = Signer::from_seed([99; 32]);
            let mut posted: Option<Vec<u8>> = None;
            for stream in listener.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(mut stream) = stream else { continue };
                let Some((method, path, body)) = read_request(&stream) else {
                    continue;
                };
                seen2.lock().unwrap().push(format!("{method} {path}"));
                let reply = match (method.as_str(), path.as_str()) {
                    ("POST", "/api/v2/log/entries") => {
                        let (canon, resp) = accept(&ledger, &body, &log);
                        posted = Some(canon);
                        Reply {
                            status: "201 Created",
                            body: resp,
                            short_by: 0,
                        }
                    }
                    ("GET", p) => match &posted {
                        Some(b) => read_reply(p, b, &log, &honest, &liar, lie),
                        None => not_found(),
                    },
                    _ => not_found(),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status,
                    reply.body.len() + reply.short_by,
                    reply.body
                );
                let _ = stream.flush();
            }
        });
        StandIn {
            port,
            stop,
            seen,
            thread: Some(thread),
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Every request line the stand-in has received, as `METHOD path`.
    pub fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn read_request(stream: &TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut r = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    r.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().ok()?;
        }
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some((method, path, body))
}

/// The honest `POST`: checks the request the way a log would, answers with the entry at index 3 of
/// a tree of 6. Returns the canonical body and the response text.
fn accept(ledger: &Path, body: &[u8], log: &Signer) -> (Vec<u8>, String) {
    let req: Value = serde_json::from_slice(body).unwrap();
    let rr = &req["hashedRekordRequestV002"];
    assert_eq!(req.as_object().unwrap().len(), 1);
    assert_eq!(rr["signature"]["verifier"]["keyDetails"], "PKIX_ED25519_PH");
    let b = |v: &Value| BASE64_STANDARD.decode(v.as_str().unwrap()).unwrap();
    let digest = b(&rr["digest"]);
    let key = PublicKey::from_spki_der(&b(&rr["signature"]["verifier"]["publicKey"]["rawBytes"]))
        .expect("SPKI DER of an Ed25519 key");
    let sig: [u8; 64] = b(&rr["signature"]["content"]).try_into().unwrap();
    let text = std::fs::read_to_string(ledger.join("log/checkpoints.txt")).unwrap();
    let note_text = Checkpoint::parse_all(&text)
        .unwrap()
        .into_iter()
        .map(|c| c.0.note_text())
        .find(|n| Sha512::digest(n.as_bytes())[..] == digest[..])
        .expect("digest is SHA-512 of a local checkpoint note");
    assert!(
        key.verify_ph(note_text.as_bytes(), &sig),
        "Ed25519ph signature"
    );
    let canon = canonical(&req).into_bytes();
    let built = build(log, &log.public(), &canon, SIZE, AT);
    let ip = &built.entry["verification"]["inclusionProof"];
    let resp = json!({"logIndex": "3", "logId": {"keyId": "AAAA"},
        "kindVersion": {"kind": "hashedrekord", "version": "0.0.2"}, "integratedTime": "0",
        "inclusionProof": {"logIndex": "3", "rootHash": BASE64_STANDARD.encode(built.root), "treeSize": "6",
            "hashes": ip["hashes"].as_array().unwrap().iter().map(|h| {
                let raw: Vec<u8> = (0..64).step_by(2).map(|i| u8::from_str_radix(&h.as_str().unwrap()[i..i + 2], 16).unwrap()).collect();
                BASE64_STANDARD.encode(raw)
            }).collect::<Vec<_>>(),
            "checkpoint": {"envelope": ip["checkpoint"]}},
        "canonicalizedBody": BASE64_STANDARD.encode(&canon)})
    .to_string();
    (canon, resp)
}

fn canonical(req: &Value) -> String {
    let rr = &req["hashedRekordRequestV002"];
    json!({"apiVersion": "0.0.2", "kind": "hashedrekord", "spec": {"hashedRekordV002": {
        "data": {"algorithm": "SHA2_512", "digest": rr["digest"]},
        "signature": rr["signature"]}}})
    .to_string()
}

fn read_reply(
    path: &str,
    body: &[u8],
    log: &Signer,
    honest: &PublicKey,
    liar: &Signer,
    lie: Option<Lie>,
) -> Reply {
    let signer = if lie == Some(Lie::WrongKey) {
        liar
    } else {
        log
    };
    let mut good = build(signer, honest, body, SIZE, AT);
    let want = hex(&leaf_hash(body));
    let by_index = |g: &Built| json!([{ g.uuid.clone(): g.entry.clone() }]).to_string();
    let mut head_for = head(signer, SIZE, &good.root);
    let mut other: Option<Built> = None;

    match lie {
        Some(Lie::WrongProof) => {
            good.entry["verification"]["inclusionProof"]["hashes"][0] = json!(hex(&[9u8; 32]));
        }
        Some(Lie::OtherContent) => {
            let o = build(signer, honest, b"{\"other\":\"content\"}", SIZE, 5);
            // Its tree head is consistent with its own entry: only the content is wrong.
            head_for = head(signer, SIZE, &o.root);
            other = Some(o);
        }
        Some(Lie::StaleHead) => {
            let leaves: Vec<Hash> = (0..3u8).map(|i| leaf_hash(&[i])).collect();
            head_for = head(signer, 3, &root(&leaves));
        }
        Some(Lie::TruncatedBody) => {
            let b = good.entry["body"].as_str().unwrap();
            good.entry["body"] = json!(&b[..b.len() / 2 / 4 * 4]);
        }
        Some(Lie::TimestampTampered) => {
            let mut s = BASE64_STANDARD
                .decode(
                    good.entry["verification"]["signedEntryTimestamp"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap();
            s[0] ^= 1;
            good.entry["verification"]["signedEntryTimestamp"] = json!(BASE64_STANDARD.encode(s));
        }
        Some(Lie::HeadRootForked) => {
            head_for = head(signer, SIZE, &leaf_hash(b"a different tree"));
        }
        _ => {}
    }
    let served = other.as_ref().unwrap_or(&good);
    if path == "/api/v1/log" {
        return ok(head_for);
    }
    if path.starts_with("/api/v1/log/entries/") {
        if lie == Some(Lie::Truncated) {
            let full = json!({ good.uuid.clone(): good.entry.clone() }).to_string();
            return Reply {
                status: "200 OK",
                body: full[..full.len() / 2].to_string(),
                short_by: full.len() - full.len() / 2,
            };
        }
        if other.is_none() && !path.ends_with(&want) {
            return not_found();
        }
        return ok(json!({ served.uuid.clone(): served.entry.clone() }).to_string());
    }
    if path == format!("/api/v1/log/entries?logIndex={AT}") {
        if lie == Some(Lie::IndexDisagrees) {
            let g2 = build(signer, honest, b"{\"another\":\"entry\"}", SIZE, 2);
            return ok(by_index(&g2));
        }
        return ok(by_index(served));
    }
    not_found()
}
