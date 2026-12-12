//! Mutation tests for the ledger readers: the entry line (DSSE envelope and receipt statement), the checkpoint
//! note, the origin file and the trusted-key line. Each mutated ledger must end in a refusal that names a reason.
//! A panic, a case that runs past `SLOW`, or a mutated ledger that reads as the original is a failure.
//!
//! `SEED` (default 1) and `ROUNDS` (default 500, per file and per phase) fix the random cases. Failing cases are
//! written under `target/mutation-failures/` in a directory named with the seed and a case counter.
//!
//!     ROUNDS=20000 SEED=7 cargo test --offline -p withsay-ledger --test mutation_ledger -- --nocapture
//!
//! Phase A is systematic: every byte of origin and checkpoints.txt changed once and every truncation length, and
//! the same for every fifth byte of entries.jsonl (every byte when `ROUNDS` is 6000 or more); every line of each
//! file dropped, repeated or swapped with its neighbour. Phase B is random. Phase C changes the signed
//! payload of one entry and signs it again with the test key, so the statement parser is reached past the
//! signature check. Phase D calls the small parsers directly.

mod mutation_support;

use base64::prelude::*;
use mutation_support::{Rng, env_u64, mutate, watchdog};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use withsay_ledger::{
    Checkpoint, PAYLOAD_TYPE, PublicKey, Signer, VerifyReport, open_unverified, pae, verify,
};

const THREADS: u64 = 4;
const SLOW: Duration = Duration::from_secs(10);
// RFC 8032 section 7.1 test seeds, the two keys of the golden ledger (`spec/vectors/gen.py`).
const SEED_A: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const SEED_B: &str = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/vectors/ledger")
}

fn signer(hex: &str) -> Signer {
    let seed: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    Signer::from_seed(seed.try_into().unwrap())
}

#[derive(Clone)]
struct Files {
    origin: Vec<u8>,
    entries: Vec<u8>,
    cps: Vec<u8>,
}

#[derive(Default)]
struct Stats {
    cases: u64,
    refused: u64,
    same_bytes: u64,
    shorter_but_valid: u64,
    parser_refused: u64,
    parser_read: u64,
    /// Kinds of re-signed change that the entry parser read without refusing (spec section 5: no canonical form).
    read_kinds: std::collections::BTreeMap<String, u64>,
}

struct Suite {
    base: Files,
    base_report: VerifyReport,
    trusted: Vec<PublicKey>,
    dir: PathBuf,
    _tmp: tempfile::TempDir,
    failures: Vec<String>,
    stats: Stats,
    tick: Arc<AtomicU64>,
    label: Arc<Mutex<String>>,
    seed: u64,
    /// Phase A takes every `stride`-th byte position of entries.jsonl: 1 (all of them) when ROUNDS is 6000 or more.
    stride: usize,
}

impl Suite {
    fn new() -> Suite {
        Suite::build(
            Arc::new(AtomicU64::new(0)),
            Arc::new(Mutex::new(String::new())),
        )
    }

    /// A suite with its own directory that shares the progress counter, for one worker thread.
    fn fork(&self) -> Suite {
        Suite::build(self.tick.clone(), self.label.clone())
    }

    fn merge(&mut self, o: Suite) {
        self.failures.extend(o.failures);
        let (a, b) = (&mut self.stats, o.stats);
        a.cases += b.cases;
        a.refused += b.refused;
        a.same_bytes += b.same_bytes;
        a.shorter_but_valid += b.shorter_but_valid;
        a.parser_refused += b.parser_refused;
        a.parser_read += b.parser_read;
        for (k, n) in b.read_kinds {
            *a.read_kinds.entry(k).or_default() += n;
        }
    }

    /// Runs `f(suite, i)` for `i` in `0..n` over `THREADS` workers; results are merged into `self`.
    fn par(&mut self, n: u64, f: impl Fn(&mut Suite, u64) + Sync) {
        let forks: Vec<Suite> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..THREADS)
                .map(|t| {
                    let f = &f;
                    let mut w = self.fork();
                    sc.spawn(move || {
                        let mut i = t;
                        while i < n {
                            f(&mut w, i);
                            i += THREADS;
                        }
                        w
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for w in forks {
            self.merge(w);
        }
    }

    fn build(tick: Arc<AtomicU64>, label: Arc<Mutex<String>>) -> Suite {
        let log = root().join("valid/log");
        let base = Files {
            origin: std::fs::read(log.join("origin")).unwrap(),
            entries: std::fs::read(log.join("entries.jsonl")).unwrap(),
            cps: std::fs::read(log.join("checkpoints.txt")).unwrap(),
        };
        let trusted =
            vec![PublicKey::load(&root().join("trusted.pub")).expect("trusted.pub reads")];
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".withsay");
        std::fs::create_dir_all(dir.join("log")).unwrap();
        let mut s = Suite {
            base_report: VerifyReport::default(),
            base,
            trusted,
            dir,
            _tmp: tmp,
            failures: Vec::new(),
            stats: Stats::default(),
            tick,
            label,
            seed: env_u64("SEED", 1),
            stride: if env_u64("ROUNDS", 500) >= 6000 { 1 } else { 5 },
        };
        let b = s.base.clone();
        s.write(&b);
        s.base_report = verify(&s.dir, &s.trusted);
        assert!(
            s.base_report.ok(),
            "the golden ledger must verify: {:?}",
            s.base_report.failures
        );
        assert_eq!((s.base_report.entries, s.base_report.checkpoints), (5, 2));
        s
    }

    fn write(&self, f: &Files) {
        std::fs::write(self.dir.join("log/origin"), &f.origin).unwrap();
        std::fs::write(self.dir.join("log/entries.jsonl"), &f.entries).unwrap();
        std::fs::write(self.dir.join("log/checkpoints.txt"), &f.cps).unwrap();
    }

    fn record(&mut self, label: &str, f: &Files, why: String) {
        let n = self.tick.load(Ordering::Relaxed);
        let out = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
            .join(format!(
                "mutation-failures/ledger-seed{}-{n}/log",
                self.seed
            ));
        if std::fs::create_dir_all(&out).is_ok() {
            let _ = std::fs::write(out.join("origin"), &f.origin);
            let _ = std::fs::write(out.join("entries.jsonl"), &f.entries);
            let _ = std::fs::write(out.join("checkpoints.txt"), &f.cps);
        }
        self.failures
            .push(format!("{label}: {why} (files in {})", out.display()));
    }

    /// Runs `verify` on `f`; returns the report when it did not panic.
    fn run(&mut self, label: &str, f: &Files) -> Option<VerifyReport> {
        self.tick.fetch_add(1, Ordering::Relaxed);
        *self.label.lock().unwrap() = label.to_string();
        self.stats.cases += 1;
        self.write(f);
        let t = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| verify(&self.dir, &self.trusted)));
        let took = t.elapsed();
        let rep = match r {
            Ok(rep) => rep,
            Err(p) => {
                let m = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                self.record(label, f, format!("panic: {m}"));
                return None;
            }
        };
        if took > SLOW {
            self.record(label, f, format!("took {took:?}"));
        }
        for x in &rep.failures {
            if x.message.is_empty() || !(1..=5).contains(&x.step) {
                self.record(label, f, format!("refusal without a reason: {x:?}"));
            }
        }
        Some(rep)
    }

    /// A changed ledger must be refused. A shorter checkpoint list is the one valid change a file cut can make:
    /// it shows as `unchecked_tail`, and the suite counts it apart.
    fn check(&mut self, label: &str, f: &Files) {
        if f.origin == self.base.origin && f.entries == self.base.entries && f.cps == self.base.cps
        {
            self.stats.same_bytes += 1;
            return;
        }
        let Some(rep) = self.run(label, f) else {
            return;
        };
        if !rep.ok() {
            self.stats.refused += 1;
            return;
        }
        let b = &self.base_report;
        if (rep.entries, rep.checkpoints, rep.unchecked_tail)
            == (b.entries, b.checkpoints, b.unchecked_tail)
        {
            self.record(label, f, "a changed ledger verified as the original".into());
        } else {
            self.stats.shorter_but_valid += 1;
            let ok_shape = rep.entries <= b.entries
                && rep.checkpoints <= b.checkpoints
                && rep.unchecked_tail > 0;
            if !ok_shape {
                self.record(
                    label,
                    f,
                    format!("verified with an unexpected shape: {rep:?}"),
                );
            }
        }
    }

    /// Phase A for one file: variant `i` is a byte change, a cut, or a line dropped, repeated or swapped.
    fn variant(&self, which: usize, i: usize) -> Option<(String, Vec<u8>)> {
        let b = [&self.base.origin, &self.base.entries, &self.base.cps][which];
        let n = b.len();
        // Debug-build signature checks dominate; the entries file is sampled unless ROUNDS is large.
        let skip = |k: usize| which == 1 && !k.is_multiple_of(self.stride);
        if i < n && skip(i) || (n..2 * n).contains(&i) && skip(i - n) {
            return None;
        }
        if i < n {
            let mut o = b.to_vec();
            o[i] ^= 0x01;
            return Some((format!("flip@{i}"), o));
        }
        if i < 2 * n {
            return Some((format!("cut@{}", i - n), b[..i - n].to_vec()));
        }
        let ls: Vec<&[u8]> = b.split_inclusive(|&c| c == b'\n').collect();
        let (l, k) = ((i - 2 * n) / 3, (i - 2 * n) % 3);
        if l >= ls.len() {
            return None;
        }
        let mut v = ls.clone();
        match k {
            0 => drop(v.remove(l)),
            1 => v.insert(l, ls[l]),
            _ if l + 1 < ls.len() => v.swap(l, l + 1),
            _ => return None,
        }
        Some((format!("line-op{k}@{l}"), v.concat()))
    }

    fn variant_count(&self, which: usize) -> u64 {
        let b = [&self.base.origin, &self.base.entries, &self.base.cps][which];
        let lines = b.iter().filter(|&&c| c == b'\n').count() + 1;
        (2 * b.len() + 3 * lines) as u64
    }

    fn with(&self, which: usize, bytes: Vec<u8>) -> Files {
        let mut f = self.base.clone();
        match which {
            0 => f.origin = bytes,
            1 => f.entries = bytes,
            _ => f.cps = bytes,
        }
        f
    }
}

const NAMES: [&str; 3] = ["origin", "entries.jsonl", "checkpoints.txt"];

#[test]
fn mutated_ledgers_are_refused() {
    let rounds = env_u64("ROUNDS", 500);
    let mut s = Suite::new();
    let stop = watchdog(s.tick.clone(), s.label.clone(), Duration::from_secs(60));

    // Phase A.
    for (which, name) in NAMES.iter().enumerate() {
        let n = s.variant_count(which);
        s.par(n, |w, i| {
            if let Some((label, bytes)) = w.variant(which, i as usize) {
                let f = w.with(which, bytes);
                w.check(&format!("A {name} {label}"), &f);
            }
        });
    }
    let a = s.stats.cases;

    // Phase B.
    for which in 0..3 {
        s.par(rounds, |w, round| {
            let mut rng = Rng::new(w.seed ^ (which as u64) << 56 ^ round << 8 ^ 0xB);
            let base = [&w.base.origin, &w.base.entries, &w.base.cps][which].clone();
            let (label, bytes) = mutate(&base, &mut rng);
            let f = w.with(which, bytes);
            w.check(&format!("B {} round {round} {label}", NAMES[which]), &f);
        });
    }
    let b = s.stats.cases - a;

    // Phase C.
    let keys = [signer(SEED_A), signer(SEED_B)];
    let lines: Vec<Vec<u8>> = s
        .base
        .entries
        .split(|&c| c == b'\n')
        .filter(|l| !l.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    s.par(rounds * 3, |s, round| {
        let mut rng = Rng::new(s.seed ^ round << 8 ^ 0xC);
        let i = rng.below(lines.len());
        let env: serde_json::Value = serde_json::from_slice(&lines[i]).unwrap();
        let payload = BASE64_STANDARD.decode(env["payload"].as_str().unwrap()).unwrap();
        let kid = env["signatures"][0]["keyid"].as_str().unwrap().to_string();
        let key = keys.iter().find(|k| k.public().key_id() == kid).unwrap();
        let (label, bad) = mutate(&payload, &mut rng);
        if bad == payload {
            s.stats.same_bytes += 1;
            return;
        }
        let sig = key.sign(&pae(PAYLOAD_TYPE, &bad));
        let line = format!(
            r#"{{"payload":"{}","payloadType":"{PAYLOAD_TYPE}","signatures":[{{"keyid":"{kid}","sig":"{}"}}]}}"#,
            BASE64_STANDARD.encode(&bad),
            BASE64_STANDARD.encode(sig)
        );
        let mut all = lines.clone();
        all[i] = line.clone().into_bytes();
        let mut entries = all.join(&b'\n');
        entries.push(b'\n');
        let f = Files { entries, ..s.base.clone() };
        let name = format!("C entry {i} round {round} {label}");
        let Some(rep) = s.run(&name, &f) else { return };
        // The entry bytes changed, so the Merkle root of every checkpoint that covers it must differ.
        if rep.ok() {
            s.record(&name, &f, "a re-signed changed payload verified as the original".into());
            return;
        }
        s.stats.refused += 1;
        let at = format!("entry {i}");
        let refused_here = rep.failures.iter().any(|x| x.step == 2 && x.at == at);
        if !refused_here && std::str::from_utf8(&bad).is_err() {
            s.record(&name, &f, "a signed payload that is not UTF-8 was read".into());
        }
        if refused_here {
            s.stats.parser_refused += 1;
        } else {
            s.stats.parser_read += 1;
            let kind = label.split(['@', '(']).next().unwrap_or_default().to_string();
            *s.stats.read_kinds.entry(kind).or_default() += 1;
        }
        let r = catch_unwind(|| open_unverified(line.as_bytes()));
        if r.is_err() {
            s.record(&name, &f, "open_unverified panicked".into());
        }
    });
    let c = s.stats.cases - a - b;

    // Phase D.
    let cps_text = String::from_utf8(s.base.cps.clone()).unwrap();
    let key_line = String::from_utf8(std::fs::read(root().join("trusted.pub")).unwrap()).unwrap();
    for round in 0..rounds {
        let mut rng = Rng::new(s.seed ^ round << 8 ^ 0xD);
        let (label, bytes) = mutate(cps_text.as_bytes(), &mut rng);
        if let Ok(t) = String::from_utf8(bytes)
            && t != cps_text
        {
            let n = t.len();
            match catch_unwind(|| Checkpoint::parse_all(&t).map(|v| v.len())) {
                Ok(Ok(k)) if k > 0 && n == cps_text.len() => {
                    // Same length and still parses: only a changed record that re-renders to itself could do that.
                    let again = Checkpoint::parse_all(&t).unwrap();
                    let orig = Checkpoint::parse_all(&cps_text).unwrap();
                    if again == orig {
                        s.failures.push(format!("D checkpoints round {round} {label}: changed text parsed as the original"));
                    }
                }
                Ok(_) => {}
                Err(_) => s.failures.push(format!(
                    "D checkpoints round {round} {label}: parse_all panicked"
                )),
            }
        }
        let (label, bytes) = mutate(key_line.as_bytes(), &mut rng);
        let t = String::from_utf8_lossy(&bytes).into_owned();
        if catch_unwind(|| PublicKey::parse_line(&t).is_ok()).is_err() {
            s.failures.push(format!(
                "D key line round {round} {label}: parse_line panicked"
            ));
        }
        let (label, bytes) = mutate(&lines[round as usize % lines.len()], &mut rng);
        if catch_unwind(|| open_unverified(&bytes)).is_err() {
            s.failures.push(format!(
                "D entry round {round} {label}: open_unverified panicked"
            ));
        }
    }

    let st = &s.stats;
    println!(
        "mutation_ledger seed={} rounds={rounds}: cases A={a} B={b} C={c}; refused={} same_bytes={} \
         valid_shorter_checkpoint_list={} resigned_refused_by_entry_parser={} resigned_parsed_then_refused_later={} failures={}",
        s.seed,
        st.refused,
        st.same_bytes,
        st.shorter_but_valid,
        st.parser_refused,
        st.parser_read,
        s.failures.len()
    );
    stop.store(true, Ordering::Relaxed);
    for (k, n) in &st.read_kinds {
        println!("  re-signed change read by the entry parser and refused later: {n:5} x {k}");
    }
    assert!(
        s.failures.is_empty(),
        "{} failing cases:\n{}",
        s.failures.len(),
        s.failures.join("\n")
    );
}

/// Re-signs entry 0 with `payload` and returns whether the entry reader refused that entry (step 2).
fn entry_refused(payload: &[u8]) -> bool {
    let mut s = Suite::new();
    let key = signer(SEED_A);
    let line = format!(
        r#"{{"payload":"{}","payloadType":"{PAYLOAD_TYPE}","signatures":[{{"keyid":"{}","sig":"{}"}}]}}"#,
        BASE64_STANDARD.encode(payload),
        key.public().key_id(),
        BASE64_STANDARD.encode(key.sign(&pae(PAYLOAD_TYPE, payload)))
    );
    let mut lines: Vec<&[u8]> = s
        .base
        .entries
        .split(|&c| c == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    lines[0] = line.as_bytes();
    let mut entries = lines.join(&b'\n');
    entries.push(b'\n');
    let f = Files {
        entries,
        ..s.base.clone()
    };
    let rep = s.run("entry_refused", &f).unwrap();
    rep.failures
        .iter()
        .any(|x| x.step == 2 && x.at == "entry 0")
}

fn payload0() -> Vec<u8> {
    let first = std::fs::read(root().join("valid/log/entries.jsonl")).unwrap();
    let line = first.split(|&c| c == b'\n').next().unwrap();
    let v: serde_json::Value = serde_json::from_slice(line).unwrap();
    BASE64_STANDARD
        .decode(v["payload"].as_str().unwrap())
        .unwrap()
}

#[test]
fn signed_payload_that_is_not_utf8_is_refused() {
    // Found by phase C: an unknown field is skipped by the statement reader without checking its bytes.
    let mut p = payload0();
    assert!(
        !entry_refused(&p) || p.is_empty(),
        "the unchanged payload is read"
    );
    p.pop();
    p.extend_from_slice(b",\"zz\":\"\xFF\"}");
    assert!(
        entry_refused(&p),
        "a signed payload with an invalid UTF-8 byte in an unknown field was read"
    );
}

/// Hand-picked changes to the signed payload of entry 0, each signed again. For each: is the entry refused at step 2?
/// The answers are pinned, so a change in the statement reader shows here. `false` means the reader accepts the
/// payload (the chain and the root still refuse the ledger, since the entry differs).
#[test]
fn statement_reader_on_hand_picked_inputs() {
    let p = String::from_utf8(payload0()).unwrap();
    // (name, text to change, replacement, refused at step 2)
    let cases: &[(&str, &str, &str, bool)] = &[
        (
            "duplicate kind",
            r#""kind":"verdict","claim""#,
            r#""kind":"verdict","kind":"erratum","claim""#,
            true,
        ),
        (
            "duplicate key in claim.object",
            r#""object":{"remote":"origin","#,
            r#""object":{"remote":"x","remote":"origin","#,
            true,
        ),
        (
            "duplicate key in probe.inputs",
            r#""inputs":{"remote":"origin","#,
            r#""inputs":{"remote":"x","remote":"origin","#,
            false,
        ),
        (
            "duplicate key in probe.observed",
            r#""observed":{"local_sha""#,
            r#""observed":{"shallow":true,"local_sha""#,
            false,
        ),
        ("index -0", r#""index":0}"#, r#""index":-0}"#, true),
        ("index 0.0", r#""index":0}"#, r#""index":0.0}"#, true),
        ("index 0e0", r#""index":0}"#, r#""index":0e0}"#, true),
        ("index 00", r#""index":0}"#, r#""index":00}"#, true),
        (
            "index past 2^64",
            r#""index":0}"#,
            r#""index":18446744073709551616}"#,
            true,
        ),
        (
            "duration_ms -0",
            r#""duration_ms":412"#,
            r#""duration_ms":-0"#,
            true,
        ),
        (
            "duration_ms 412.0",
            r#""duration_ms":412"#,
            r#""duration_ms":412.0"#,
            true,
        ),
        (
            "spaces between tokens",
            r#""kind":"verdict","#,
            r#""kind": "verdict", "#,
            false,
        ),
        (
            "unknown field",
            r#""hedged":false,"#,
            r#""hedged":false,"zz":1,"#,
            false,
        ),
        (
            "fields in another order",
            r#""id":"01JF3M8Q2T5V7W9X1Y2Z3A4B5D","type":"git.push""#,
            r#""type":"git.push","id":"01JF3M8Q2T5V7W9X1Y2Z3A4B5D""#,
            false,
        ),
    ];
    let mut lines = Vec::new();
    for (name, from, to, refused) in cases {
        assert!(
            p.contains(from),
            "{name}: the text to change is not in the payload"
        );
        let got = entry_refused(p.replacen(from, to, 1).as_bytes());
        lines.push(format!("{name}: {}", if got { "refused" } else { "read" }));
        assert_eq!(got, *refused, "{name}");
    }
    println!(
        "statement reader on hand-picked inputs:\n  {}",
        lines.join("\n  ")
    );
}
