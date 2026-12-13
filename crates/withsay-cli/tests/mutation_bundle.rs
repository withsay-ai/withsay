//! Mutation tests for the evidence-bundle reader (`withsay lineage --check-bundle`): `proofs.json`,
//! `receipts.jsonl`, `lineage.json` and `local.json`, plus the `--key` argument. The binary runs once per case.
//!
//! A case must end with exit 0 or 4, one JSON object on stdout, and for a failed result at least one failed step
//! with a reason. A signal, exit 101, a run past `LIMIT`, or a changed `proofs.json` or `receipts.jsonl` that the
//! check reports as `holds` or `signer_unconfirmed` is a failure. A changed `lineage.json` or `local.json` may be
//! reported as holding where the check says it carries the field without checking it (`carried` in the output); the
//! suite lists where such changes landed instead of failing them.
//!
//! `SEED` (default 1) and `ROUNDS` (default 150, per fixture and per file) fix the random cases. Failing cases are
//! written under `target/mutation-failures/`.
//!
//!     ROUNDS=1500 SEED=7 cargo test --offline -p withsay-cli --test mutation_bundle -- --nocapture

mod common;
#[path = "../../withsay-ledger/tests/mutation_support/mod.rs"]
mod mutation_support;

use base64::prelude::*;
use common::Env;
use mutation_support::{Rng, env_u64, mutate, watchdog};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(30);
const THREADS: u64 = 6;
const FIXTURES: [&str; 3] = ["own-key", "before-rotation", "redacted"];
const FILES: [&str; 4] = [
    "proofs.json",
    "receipts.jsonl",
    "lineage.json",
    "local.json",
];

fn bundles() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/bundles")
}

struct Fixture {
    name: &'static str,
    keys: Vec<String>,
    files: Vec<(&'static str, Option<Vec<u8>>)>,
}

fn load(name: &'static str) -> Fixture {
    let dir = bundles().join(name);
    let keys = std::fs::read_to_string(dir.join("keys.txt"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let files = FILES
        .iter()
        .map(|f| (*f, std::fs::read(dir.join("bundle").join(f)).ok()))
        .collect();
    Fixture { name, keys, files }
}

struct Run {
    code: Option<i32>,
    out: Vec<u8>,
    err: Vec<u8>,
    timed_out: bool,
}

/// Writes the bundle with `file` replaced (None: absent), runs the check beside it, with a time limit.
fn run(env: &Env, fx: &Fixture, file: &str, bytes: Option<&[u8]>, keys: &[String]) -> Run {
    let tmp = tempfile::tempdir().unwrap();
    let b = tmp.path().join("bundle");
    std::fs::create_dir_all(&b).unwrap();
    for (name, orig) in &fx.files {
        let content = if *name == file {
            bytes
        } else {
            orig.as_deref()
        };
        if let Some(c) = content {
            std::fs::write(b.join(name), c).unwrap();
        }
    }
    let (so, se) = (tmp.path().join("so"), tmp.path().join("se"));
    let mut c = env.command(tmp.path());
    c.args(["lineage", "--check-bundle", "bundle", "--json"]);
    for k in keys {
        c.args(["--key", k]);
    }
    c.stdin(Stdio::null())
        .stdout(std::fs::File::create(&so).unwrap())
        .stderr(std::fs::File::create(&se).unwrap());
    let mut child = c.spawn().unwrap();
    let t = Instant::now();
    let (status, timed_out) = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break (Some(s), false);
        }
        if t.elapsed() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            break (None, true);
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    Run {
        code: status.and_then(|s| s.code()),
        out: std::fs::read(&so).unwrap_or_default(),
        err: std::fs::read(&se).unwrap_or_default(),
        timed_out,
    }
}

/// The first path at which two JSON values differ, with array positions written `[]`.
fn diff(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let p = format!("{at}.{k}");
                match (x.get(k), y.get(k)) {
                    (Some(u), Some(v)) => {
                        if let Some(d) = diff(u, v, &p) {
                            return Some(d);
                        }
                    }
                    _ => return Some(p),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{at}[len]"));
            }
            x.iter()
                .zip(y)
                .find_map(|(u, v)| diff(u, v, &format!("{at}[]")))
        }
        _ => (a != b).then(|| at.to_string()),
    }
}

/// JSON text without the spaces, tabs and line ends between tokens.
fn strip_ws(b: &[u8]) -> Vec<u8> {
    let (mut out, mut in_str, mut esc) = (Vec::new(), false, false);
    for &c in b {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
            out.push(c);
        } else if !c.is_ascii_whitespace() {
            out.push(c);
        }
    }
    out
}

#[derive(Default)]
struct Totals {
    cases: u64,
    refused: u64,
    identical: u64,
    same_meaning: u64,
    carried_accepts: BTreeMap<String, u64>,
    failures: Vec<String>,
}

struct Shared {
    totals: Mutex<Totals>,
    tick: Arc<AtomicU64>,
    label: Arc<Mutex<String>>,
    seed: u64,
}

impl Shared {
    fn fail(&self, name: &str, why: String, fx: &Fixture, file: &str, bytes: Option<&[u8]>) {
        let n = self.tick.load(Ordering::Relaxed);
        let out = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
            .join(format!("mutation-failures/bundle-seed{}-{n}", self.seed));
        if std::fs::create_dir_all(out.join("bundle")).is_ok() {
            for (f, orig) in &fx.files {
                let c = if *f == file { bytes } else { orig.as_deref() };
                if let Some(c) = c {
                    let _ = std::fs::write(out.join("bundle").join(f), c);
                }
            }
            let _ = std::fs::write(out.join("keys.txt"), fx.keys.join("\n"));
        }
        self.totals
            .lock()
            .unwrap()
            .failures
            .push(format!("{name}: {why} (files in {})", out.display()));
    }

    /// One case: `file` of fixture `fx` holds `bytes` (None: the file is absent).
    fn case(&self, env: &Env, fx: &Fixture, file: &'static str, bytes: Option<Vec<u8>>, how: &str) {
        let name = format!("{} {file} {how}", fx.name);
        let orig = fx
            .files
            .iter()
            .find(|f| f.0 == file)
            .and_then(|f| f.1.clone());
        self.tick.fetch_add(1, Ordering::Relaxed);
        *self.label.lock().unwrap() = name.clone();
        let mut t = self.totals.lock().unwrap();
        t.cases += 1;
        if bytes == orig {
            t.identical += 1;
            return;
        }
        drop(t);
        let r = run(env, fx, file, bytes.as_deref(), &fx.keys);
        let bad = |why: String| self.fail(&name, why, fx, file, bytes.as_deref());
        if r.timed_out {
            return bad(format!("no exit in {LIMIT:?}"));
        }
        if !matches!(r.code, Some(0) | Some(4)) {
            let e = String::from_utf8_lossy(&r.err);
            return bad(format!(
                "exit {:?}: {}",
                r.code,
                e.lines().next().unwrap_or("")
            ));
        }
        let Ok(v) = serde_json::from_slice::<Value>(&r.out) else {
            return bad("stdout is not one JSON object".into());
        };
        let result = v["result"].as_str().unwrap_or("");
        let holds = matches!(result, "holds" | "signer_unconfirmed");
        if holds != (r.code == Some(0)) || !(holds || result == "failed") {
            return bad(format!("result {result:?} with exit {:?}", r.code));
        }
        let steps = v["steps"].as_array().cloned().unwrap_or_default();
        if steps
            .iter()
            .any(|s| s["detail"].as_str().is_none_or(str::is_empty))
        {
            return bad("a step has no detail".into());
        }
        if !holds {
            if !steps.iter().any(|s| s["status"] == "failed") {
                return bad("failed result with no failed step".into());
            }
            self.totals.lock().unwrap().refused += 1;
            return;
        }
        // The check holds. Is the change one the check does not read?
        let same_json = |a: &[u8], b: Option<&[u8]>| -> Option<String> {
            let x: Value = serde_json::from_slice(a).ok()?;
            let y: Value = serde_json::from_slice(b?).ok()?;
            diff(&x, &y, "")
        };
        let (new, old) = (bytes.as_deref(), orig.as_deref());
        match file {
            "receipts.jsonl" => {
                let lines = |b: Option<&[u8]>| -> Option<Vec<String>> {
                    let t = std::str::from_utf8(b?).ok()?;
                    Some(
                        t.lines()
                            .filter(|l| !l.is_empty())
                            .map(String::from)
                            .collect(),
                    )
                };
                if lines(new).is_some() && lines(new) == lines(old) {
                    self.totals.lock().unwrap().same_meaning += 1;
                } else {
                    bad("a changed receipts.jsonl was reported as holding".into());
                }
            }
            "proofs.json" => {
                // `keys` is read only when the caller gave none.
                let strip = |b: Option<&[u8]>| -> Option<Value> {
                    let mut v: Value = serde_json::from_slice(b?).ok()?;
                    if !fx.keys.is_empty() {
                        v.as_object_mut()?.remove("keys");
                    }
                    Some(v)
                };
                // The same meaning needs the same values and no repeated key: written compactly once the
                // spaces between tokens are dropped, the text must equal what the parsed value writes back.
                let compact = |b: Option<&[u8]>| {
                    let b = b?;
                    let v: Value = serde_json::from_slice(b).ok()?;
                    (strip_ws(b) == serde_json::to_vec(&v).ok()?).then_some(())
                };
                match (strip(new), strip(old)) {
                    (Some(a), Some(b)) if a == b && compact(new).is_some() => {
                        self.totals.lock().unwrap().same_meaning += 1
                    }
                    _ => bad("a changed proofs.json was reported as holding".into()),
                }
            }
            _ => {
                let at = match (new, old) {
                    (Some(n), Some(o)) => same_json(n, Some(o)),
                    _ => Some("(file present or absent)".into()),
                };
                match at {
                    None => self.totals.lock().unwrap().same_meaning += 1,
                    Some(p) => {
                        let p: String = p.chars().take(80).collect();
                        *self
                            .totals
                            .lock()
                            .unwrap()
                            .carried_accepts
                            .entry(format!("{file} {p}"))
                            .or_default() += 1
                    }
                }
            }
        }
    }
}

/// Fixed cases per file: absent, empty, a few tokens, each line dropped, repeated, swapped.
fn structured(orig: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut v: Vec<(String, Option<Vec<u8>>)> = vec![("absent".into(), None)];
    for (i, t) in ["", "\n", "{}", "{}\n", "null", "[]", "0", "\"x\""]
        .iter()
        .enumerate()
    {
        v.push((format!("literal{i}"), Some(t.as_bytes().to_vec())));
    }
    let ls: Vec<&[u8]> = orig.split_inclusive(|&c| c == b'\n').collect();
    for i in 0..ls.len() {
        let mut d = ls.clone();
        d.remove(i);
        v.push((format!("drop-line{i}"), Some(d.concat())));
        let mut r = ls.clone();
        r.insert(i, ls[i]);
        v.push((format!("repeat-line{i}"), Some(r.concat())));
        if i + 1 < ls.len() {
            let mut s = ls.clone();
            s.swap(i, i + 1);
            v.push((format!("swap-lines{i}"), Some(s.concat())));
        }
    }
    v.push(("cut-half".into(), Some(orig[..orig.len() / 2].to_vec())));
    v
}

#[test]
fn mutated_bundles_are_refused() {
    let rounds = env_u64("ROUNDS", 150);
    let seed = env_u64("SEED", 1);
    let sh = Shared {
        totals: Mutex::new(Totals::default()),
        tick: Arc::new(AtomicU64::new(0)),
        label: Arc::new(Mutex::new(String::new())),
        seed,
    };
    let stop = watchdog(sh.tick.clone(), sh.label.clone(), Duration::from_secs(120));
    let env = Env::new();
    let fixtures: Vec<Fixture> = FIXTURES.iter().map(|n| load(n)).collect();

    // The same-meaning test below needs the committed proofs.json to be in compact, sorted form.
    for fx in &fixtures {
        let b = file_of(fx, "proofs.json");
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(strip_ws(&b), serde_json::to_vec(&v).unwrap(), "{}", fx.name);
    }

    // The unchanged bundles hold; the mutation cases below are measured against that.
    for fx in &fixtures {
        let r = run(&env, fx, "README.txt", None, &fx.keys);
        assert_eq!(
            r.code,
            Some(0),
            "{}: {}",
            fx.name,
            String::from_utf8_lossy(&r.out)
        );
    }

    // Cases are (fixture, file, how, bytes), built from the case number so a worker needs no shared list.
    let mut jobs: Vec<(usize, &'static str, String, Option<Vec<u8>>)> = Vec::new();
    for (fi, fx) in fixtures.iter().enumerate() {
        for (file, orig) in &fx.files {
            let Some(orig) = orig else { continue };
            for (how, b) in structured(orig) {
                jobs.push((fi, *file, format!("S {how}"), b));
            }
            for round in 0..rounds {
                let mut rng =
                    Rng::new(seed ^ (fi as u64) << 56 ^ (jobs.len() as u64) << 20 ^ round);
                let (how, b) = mutate(orig, &mut rng);
                jobs.push((fi, *file, format!("R{round} {how}"), Some(b)));
            }
        }
    }
    let next = AtomicU64::new(0);
    std::thread::scope(|sc| {
        for _ in 0..THREADS {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    let Some((fi, file, how, b)) = jobs.get(i) else {
                        return;
                    };
                    sh.case(&env, &fixtures[*fi], file, b.clone(), how);
                }
            });
        }
    });

    // A mutated --key argument: a refusal (exit 64) or a normal result, never a crash.
    let key_cases = rounds;
    let mut key_bad: Vec<String> = Vec::new();
    for round in 0..key_cases {
        let fx = &fixtures[1];
        let mut rng = Rng::new(seed ^ round << 8 ^ 0xE);
        let (how, bytes) = mutate(fx.keys[0].as_bytes(), &mut rng);
        let k = String::from_utf8_lossy(&bytes).replace('\0', "");
        if k.len() > 30_000 {
            continue; // beyond the smallest argument limit (Windows: 32767 characters per command line)
        }
        sh.tick.fetch_add(1, Ordering::Relaxed);
        let r = run(&env, fx, "README.txt", None, std::slice::from_ref(&k));
        let good = !r.timed_out && matches!(r.code, Some(0) | Some(4) | Some(64));
        if !good || (r.code == Some(0) && k.trim() != fx.keys[0]) {
            key_bad.push(format!(
                "--key round {round} {how}: exit {:?} for {k:?}",
                r.code
            ));
        }
    }
    sh.totals.lock().unwrap().failures.extend(key_bad);

    stop.store(true, Ordering::Relaxed);
    let t = sh.totals.lock().unwrap();
    println!(
        "mutation_bundle seed={seed} rounds={rounds}: cases={} (jobs {}, key cases {key_cases}) refused={} \
         identical_bytes={} changed_bytes_same_meaning={} carried_or_unread_accepts={} failures={}",
        t.cases + key_cases,
        jobs.len(),
        t.refused,
        t.identical,
        t.same_meaning,
        t.carried_accepts.values().sum::<u64>(),
        t.failures.len()
    );
    for (p, n) in &t.carried_accepts {
        println!("  accepted, field carried or not read: {n:5} x {p}");
    }
    assert!(
        t.failures.is_empty(),
        "{} failing cases:\n{}",
        t.failures.len(),
        t.failures.join("\n")
    );
}

fn file_of(fx: &Fixture, file: &str) -> Vec<u8> {
    fx.files
        .iter()
        .find(|f| f.0 == file)
        .unwrap()
        .1
        .clone()
        .unwrap()
}

/// Runs the check on `bytes` in place of `file`; the result must be a failed one.
fn failed_with(env: &Env, fx: &Fixture, file: &str, bytes: &[u8], keys: &[String]) -> Value {
    let r = run(env, fx, file, Some(bytes), keys);
    assert_eq!(
        r.code,
        Some(4),
        "{file}: {}",
        String::from_utf8_lossy(&r.out)
    );
    serde_json::from_slice(&r.out).unwrap()
}

/// Defects the random cases found, each as a fixed case that must end in a failed step with a reason.
#[test]
fn defects_found_by_mutation_stay_refused() {
    let env = Env::new();
    let fx = load("before-rotation");

    // 1. A proofs.json that is not an object, or names nothing, was read as an empty one and the bundle held.
    for t in ["{}", "null", "[]", "0", "\"x\""] {
        let v = failed_with(&env, &fx, "proofs.json", t.as_bytes(), &fx.keys);
        assert_eq!(v["steps"][1]["status"], "failed", "{t}: {v}");
    }

    // 2. Receipts in a different order than their indexes were read as the same bundle.
    let t = String::from_utf8(file_of(&fx, "receipts.jsonl")).unwrap();
    let mut ls: Vec<&str> = t.lines().collect();
    ls.swap(0, 1);
    let swapped = format!("{}\n", ls.join("\n"));
    let v = failed_with(&env, &fx, "receipts.jsonl", swapped.as_bytes(), &fx.keys);
    assert!(
        v["steps"][1]["detail"]
            .as_str()
            .unwrap()
            .contains("out of index order"),
        "{v}"
    );

    // 3. A value in `unanchored` that is not an index was dropped without a word.
    let mut p: Value = serde_json::from_slice(&file_of(&fx, "proofs.json")).unwrap();
    p["unanchored"] = serde_json::json!([[[0]]]);
    let v = failed_with(&env, &fx, "proofs.json", p.to_string().as_bytes(), &fx.keys);
    assert!(
        v["steps"][1]["detail"]
            .as_str()
            .unwrap()
            .contains("not an index"),
        "{v}"
    );

    // 5. Upper-case hex in a proof was read as the same bytes (the spec says lower case); a missing `items` or
    //    `unanchored` was read as an empty list.
    let mut p: Value = serde_json::from_slice(&file_of(&fx, "proofs.json")).unwrap();
    let leaf = p["items"][0]["leaf"].as_str().unwrap().to_uppercase();
    p["items"][0]["leaf"] = Value::String(leaf);
    let v = failed_with(&env, &fx, "proofs.json", p.to_string().as_bytes(), &fx.keys);
    assert_eq!(v["steps"][1]["status"], "failed", "{v}");
    for key in ["items", "unanchored", "origin"] {
        let mut p: Value = serde_json::from_slice(&file_of(&fx, "proofs.json")).unwrap();
        p.as_object_mut().unwrap().remove(key);
        let v = failed_with(&env, &fx, "proofs.json", p.to_string().as_bytes(), &fx.keys);
        assert_eq!(v["steps"][1]["status"], "failed", "{key}: {v}");
    }

    // 6. Keys read from the bundle: the name and the 8 hex digits of each key line were not looked at.
    let own = load("own-key");
    let mut p: Value = serde_json::from_slice(&file_of(&own, "proofs.json")).unwrap();
    let k = p["keys"][0]
        .as_str()
        .unwrap()
        .replacen("withsay.local/", "withsay.local;", 1);
    p["keys"][0] = Value::String(k);
    let v = failed_with(&env, &own, "proofs.json", p.to_string().as_bytes(), &[]);
    assert_eq!(v["steps"][0]["status"], "failed", "{v}");

    // 8. Receipts with CR LF line ends were read as the LF file (`str::lines`); the second reader refuses them.
    let crlf = t.replace('\n', "\r\n");
    let v = failed_with(&env, &fx, "receipts.jsonl", crlf.as_bytes(), &fx.keys);
    assert_eq!(v["steps"][0]["status"], "failed", "{v}");

    // 7. A key that occurs twice in proofs.json: the parser keeps the last value, so a first value that differs
    //    (here `size`) went unnoticed.
    let text = String::from_utf8(file_of(&fx, "proofs.json")).unwrap();
    let twice = text.replacen('{', "{\"size\":999,", 1);
    let v = failed_with(&env, &fx, "proofs.json", twice.as_bytes(), &fx.keys);
    assert!(
        v["steps"][1]["detail"]
            .as_str()
            .unwrap()
            .contains("occurs twice"),
        "{v}"
    );

    // 4. A signed payload with an invalid UTF-8 byte in a field the reader skips. The signing key is the
    //    bundle's own key, so the check runs without --key and step 1 is the step under test.
    let env_json: Value = serde_json::from_str(t.lines().next().unwrap()).unwrap();
    let old = String::from_utf8(
        BASE64_STANDARD
            .decode(env_json["payload"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let old_kid = env_json["signatures"][0]["keyid"]
        .as_str()
        .unwrap()
        .to_string();
    let key = withsay_ledger::Signer::from_seed([5; 32]);
    let mut payload = old.replace(&old_kid, &key.public().key_id()).into_bytes();
    payload.pop();
    payload.extend_from_slice(b",\"zz\":\"\xFF\"}");
    let sig = key.sign(&withsay_ledger::pae(withsay_ledger::PAYLOAD_TYPE, &payload));
    let line = format!(
        r#"{{"payload":"{}","payloadType":"{}","signatures":[{{"keyid":"{}","sig":"{}"}}]}}"#,
        BASE64_STANDARD.encode(&payload),
        withsay_ledger::PAYLOAD_TYPE,
        key.public().key_id(),
        BASE64_STANDARD.encode(sig)
    );
    let mut p: Value = serde_json::from_slice(&file_of(&fx, "proofs.json")).unwrap();
    let origin = p["origin"].as_str().unwrap().to_string();
    p["keys"] = serde_json::json!([withsay_ledger::vkey(&origin, &key.public())]);
    let own = Fixture {
        name: "own",
        keys: Vec::new(),
        files: vec![
            ("proofs.json", Some(p.to_string().into_bytes())),
            ("receipts.jsonl", Some(format!("{line}\n").into_bytes())),
            ("lineage.json", Some(file_of(&fx, "lineage.json"))),
        ],
    };
    let v = failed_with(&env, &own, "README.txt", b"", &[]);
    let d = v["steps"][0]["detail"].as_str().unwrap();
    assert!(
        v["steps"][0]["status"] == "failed" && d.contains("not UTF-8"),
        "{v}"
    );
}

/// The writer's own output, checked by the reader: a bundle written from a ledger whose `checkpoints.txt` cannot be
/// read has no checkpoint. A bundle with receipts lists them all as unanchored and holds; a redacted one has
/// nothing left to check and is refused (a change made by this package; the result is pinned here).
#[test]
fn bundles_written_from_a_ledger_with_unreadable_checkpoints() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    std::fs::write(
        repo.join("CLAUDE.md"),
        "# Notes\n\nStatus: pushed to origin/main.\n",
    )
    .unwrap();
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&common::stop_json(
            "sess-1",
            &repo,
            "Pushed to origin/main.",
        )),
    );
    assert_eq!(out.status.code(), Some(0));
    let out = e.run(&repo, &["watch", "--no-follow", "--json"], None);
    let v: Value = serde_json::from_str(common::stdout(&out).trim()).unwrap();
    let claim = format!("claim:{}", v["claim"]["id"].as_str().unwrap());
    let key = std::fs::read_to_string(e.home().join("keys/key.pub"))
        .unwrap()
        .trim()
        .to_string();
    std::fs::write(
        repo.join(".withsay/log/checkpoints.txt"),
        b"not a checkpoint\n",
    )
    .unwrap();

    let scratch = Env::new();
    let mut got = Vec::new();
    for (name, extra) in [("plain", None), ("redacted", Some("--redact"))] {
        let dest = scratch.root().join(name);
        let mut a = vec![
            "lineage",
            claim.as_str(),
            "--bundle",
            dest.to_str().unwrap(),
            "--key",
            &key,
        ];
        a.extend(extra);
        let w = e.run(&repo, &a, None);
        // The writer reports the damaged ledger; the bundle is still written.
        assert!(
            dest.is_dir(),
            "{name}: {}",
            String::from_utf8_lossy(&w.stderr)
        );
        let c = scratch.run(
            scratch.root().as_path(),
            &["lineage", "--check-bundle", name, "--key", &key, "--json"],
            None,
        );
        let v: Value = serde_json::from_str(common::stdout(&c).trim()).unwrap();
        got.push(format!(
            "{name}: writer exit {:?}, check exit {:?}, result {}, step 2: {}",
            w.status.code(),
            c.status.code(),
            v["result"],
            v["steps"][1]["detail"]
        ));
    }
    println!("{}", got.join("\n"));
    assert!(
        got[0].contains("check exit Some(0), result \"holds\""),
        "{got:?}"
    );
    assert!(
        got[1].contains("check exit Some(4), result \"failed\""),
        "{got:?}"
    );
}
