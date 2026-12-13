//! The restart-sequence gate: seeded sequences of kills and restarts across the durable steps of the withholding
//! ops. It is `#[ignore]` by default; run it with
//!
//! ```text
//! SEQUENCES=1000 SEED=1 cargo test --offline -p withsay-cli --test restart_gate -- --ignored --nocapture
//! ```
//!
//! Each sequence is a run of the caller's program (plan, apply, report, verify, restore, report the restore) against a
//! real `serve` in a temp env. The daemon is killed at randomly chosen change boundaries of the ledger, the vault and
//! the withheld file (up to `STEPS` times). After a kill the disk may also be put in the state a cut write leaves: the
//! ledger behind the vault, or the vault behind the ledger. Then the caller restarts,
//! resumes and finishes, and the end state is held to the invariants of `tests/unlearn_replay.rs`: one receipt per
//! channel and state, every action in a final state, the ledger verifies, the originals are back, the index rebuilds
//! equal, and a further resume signs nothing.
//!
//! Environment: `SEQUENCES` (default 1000), `SEED` (default 1), `STEPS` (most kills in one sequence, default 3),
//! `SEQUENCE` (run only that sequence number), `FAULTS=0` (kills alone, no disk states), `THREADS` (default 4),
//! `RESTART_GATE_OUT` (where the directory of a failing sequence is copied, default `target/restart-gate`). A failing sequence prints one line:
//! `SEED=.. SEQUENCE=.. STEPS=..` plus the shape it ran.
//!
//! This is a harness and what one run of it showed. It is not a result for any other machine or release. It covers
//! the ops of `unlearn` as they are on this tree; the delivery report is not part of it yet. A kill lands after a
//! change has been seen, so a write cut in half is modelled by the disk states above, not by stopping the process
//! inside a write. A half-written ledger line is not generated: the ledger refuses every later append after one
//! (`LedgerError::Corrupt`, "ends with an incomplete line"), so each such sequence would end the same way. Temp env only (contract §1.2); every subject, marker and text is synthetic.
#![cfg(unix)]

mod common;

use common::daemon::*;
use common::{Env, lines};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SUBJECT: &str =
    "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year.";
const M0: &str = "15% loyalty discount for Globex";
const FILE: &str = "notes/a.md";

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

fn item_text(i: usize) -> String {
    format!("Per the memo we apply the 15% loyalty discount for Globex to renewal {i}.")
}

fn file_text() -> String {
    format!("before. {M0} after.\n")
}

// ------------------------------------------------------------------------------------------ the kill point

/// What a durable step changes: the ledger log, the vault tree and the withheld file.
fn fingerprint(root: &Path, vault: &Path) -> (u64, u64, u64) {
    fn walk(dir: &Path, h: &mut u64) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let Ok(m) = std::fs::metadata(&p) else {
                continue;
            };
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64);
            for b in p.to_string_lossy().bytes() {
                *h = h.wrapping_mul(1099511628211).wrapping_add(b as u64);
            }
            *h = h.wrapping_mul(1099511628211).wrapping_add(m.len() ^ t);
            if m.is_dir() {
                walk(&p, h);
            }
        }
    }
    let len = |p: PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
    let mut v = 0u64;
    walk(vault, &mut v);
    let mut f = 0u64;
    walk(&root.join("notes"), &mut f);
    (len(root.join(".withsay/log/entries.jsonl")), v, f)
}

/// Kills the daemon with SIGKILL when the `at`th change has been seen (counted from the arming).
struct Arm {
    stop: Arc<AtomicBool>,
    fired: Arc<AtomicBool>,
    seen: Arc<AtomicUsize>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Arm {
    fn new(pid: u32, root: &Path, vault: &Path, at: usize) -> Arm {
        let (stop, fired, seen) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let (s, f, n) = (stop.clone(), fired.clone(), seen.clone());
        let (root, vault) = (root.to_path_buf(), vault.to_path_buf());
        let mut last = fingerprint(&root, &vault);
        let handle = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                let now = fingerprint(&root, &vault);
                if now != last {
                    last = now;
                    if n.fetch_add(1, Ordering::Relaxed) + 1 == at {
                        // SAFETY: a plain signal to a child this test started; libc is linked by std already.
                        unsafe { kill(pid as i32, 9) };
                        f.store(true, Ordering::Relaxed);
                        return;
                    }
                }
                std::thread::sleep(Duration::from_micros(40));
            }
        });
        Arm {
            stop,
            fired,
            seen,
            handle: Some(handle),
        }
    }

    /// (killed, changes seen).
    fn finish(mut self) -> (bool, usize) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.join().unwrap();
        }
        (
            self.fired.load(Ordering::Relaxed),
            self.seen.load(Ordering::Relaxed),
        )
    }
}

// ------------------------------------------------------------------------------------------ the caller

enum R {
    Dead,
    Err(String, String),
    Ok(Value),
}

/// What one run is: the shape of the withholding, where the daemon is killed and which extra calls the caller makes.
#[derive(Clone, Debug)]
struct Cfg {
    items: usize,
    file: bool,
    /// Kill the nth daemon (in start order) at this change; the last daemon is never armed.
    kills: Vec<usize>,
    /// Call `unlearn_apply` with `resume` once more after every phase (it must sign nothing new).
    spurious_resume: bool,
    /// Report each phase a second time (it must be refused and change nothing).
    repeat_report: bool,
    /// What the disk shows after the nth kill, before the restart that follows it.
    faults: Vec<Fault>,
}

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Phase {
    Plan,
    Apply,
    Report,
    Verify,
    Restore,
    RestoreReport,
    Done,
}

struct Run {
    env: Env,
    root: PathBuf,
    cfg: Cfg,
    daemon: Option<Daemon>,
    sock: Option<BufReader<UnixStream>>,
    arm: Option<Arm>,
    starts: usize,
    killed: usize,
    changes: usize,
    store: BTreeMap<String, String>,
    store_writes: usize,
    store_restores: usize,
    draft: Option<String>,
    applied_once: bool,
    w: Option<String>,
    pending: Vec<Value>,
    calls: u64,
    restarts: usize,
    injected: usize,
    snap: Snap,
}

impl Run {
    fn new(cfg: Cfg) -> Run {
        let env = Env::new();
        let root = project(&env, false);
        if cfg.file {
            std::fs::create_dir_all(root.join("notes")).unwrap();
            std::fs::write(root.join(FILE), file_text()).unwrap();
        }
        let store = (0..cfg.items)
            .map(|i| (format!("m{i}"), item_text(i)))
            .collect();
        let mut r = Run {
            env,
            root,
            cfg,
            daemon: None,
            sock: None,
            arm: None,
            starts: 0,
            killed: 0,
            changes: 0,
            store,
            store_writes: 0,
            store_restores: 0,
            draft: None,
            applied_once: false,
            w: None,
            pending: Vec::new(),
            calls: 0,
            restarts: 0,
            injected: 0,
            snap: Snap::default(),
        };
        r.start();
        r
    }

    fn vault_dir(&self) -> PathBuf {
        self.env.home().join(".config/withsay/vault")
    }

    fn entries(&self) -> PathBuf {
        self.root.join(".withsay/log/entries.jsonl")
    }

    fn start(&mut self) {
        self.stop_arm();
        self.sock = None;
        self.daemon = None;
        let d = Daemon::start(&self.env, &self.root, &[]);
        let at = self.cfg.kills.get(self.starts).copied();
        self.starts += 1;
        self.arm = Some(Arm::new(
            d.child.id(),
            &self.root,
            &self.vault_dir(),
            at.unwrap_or(usize::MAX),
        ));
        self.daemon = Some(d);
    }

    fn stop_arm(&mut self) {
        if let Some(a) = self.arm.take() {
            let (fired, seen) = a.finish();
            self.killed += usize::from(fired);
            self.changes += seen;
        }
    }

    fn restart(&mut self) {
        // Make sure the old process has ended before the next one starts.
        if let Some(d) = self.daemon.as_mut() {
            let _ = d.child.kill();
            let _ = d.child.wait();
        }
        self.stop_arm();
        let fault = self
            .cfg
            .faults
            .get(self.restarts)
            .copied()
            .unwrap_or(Fault::None);
        self.restarts += 1;
        self.inject(fault);
        self.start();
    }

    fn call(&mut self, op: &str, params: Value) -> R {
        if self.sock.is_none() {
            let path = self.daemon.as_ref().unwrap().info["path"]
                .as_str()
                .unwrap()
                .to_string();
            let Ok(s) = UnixStream::connect(path) else {
                return R::Dead;
            };
            s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            self.sock = Some(BufReader::new(s));
        }
        // What the disk holds before this call: a kill during it can cost the ledger or the vault what the call wrote.
        self.take_snap();
        self.calls += 1;
        let req = json!({"v": 1, "id": self.calls.to_string(), "op": op, "params": params});
        let sock = self.sock.as_mut().unwrap();
        let mut line = String::new();
        let got = sock
            .get_mut()
            .write_all(format!("{req}\n").as_bytes())
            .ok()
            .and_then(|_| sock.read_line(&mut line).ok())
            .filter(|n| *n > 0 && line.ends_with('\n'));
        let Some(_) = got else {
            self.sock = None;
            return R::Dead;
        };
        let resp: Value = serde_json::from_str(&line).unwrap();
        if resp["ok"] == json!(true) {
            R::Ok(resp["result"].clone())
        } else {
            R::Err(
                resp["error"]["code"].as_str().unwrap_or("").to_string(),
                resp["error"]["message"].as_str().unwrap_or("").to_string(),
            )
        }
    }

    // ---- the phases; each returns false when the daemon died and the caller must restart and continue

    fn plan(&mut self) -> bool {
        let items: Vec<Value> = self
            .store
            .iter()
            .map(|(id, t)| json!({"id": id, "text": t, "source_version": null}))
            .collect();
        let channels = if items.is_empty() {
            json!([])
        } else {
            json!([{"kind": "store", "name": "mem0:u1", "items": items, "complete": true,
                    "mode": "placeholder", "can": ["placeholder", "delete"]}])
        };
        let paths = if self.cfg.file {
            json!(["notes/**"])
        } else {
            json!([])
        };
        let req = json!({"subject": {"id": "globex-pricing", "text": SUBJECT, "markers": [M0], "tags": [],
                         "scope": "t-001", "purpose": null, "derived": []},
                         "channels": channels, "paths": paths, "also": [], "scope_file": "span",
                         "recovery": "vault", "extend": null, "context": {"session": "ops-1", "harness": "sdk"}});
        match self.call("unlearn_plan", req) {
            R::Dead => false,
            R::Ok(v) => {
                self.draft = Some(v["draft"].as_str().unwrap().to_string());
                true
            }
            R::Err(code, msg) => panic!("plan: {code} {msg}"),
        }
    }

    /// Applies, or after a death resumes. `None`: the daemon died. `Some(false)`: nothing was started, plan again.
    fn apply(&mut self) -> Option<bool> {
        let items: Vec<Value> = self
            .store
            .iter()
            .map(|(id, t)| json!({"channel": "store:mem0:u1", "id": id, "text": t, "metadata": {}, "vector": null}))
            .collect();
        let resume = self.applied_once;
        self.applied_once = true;
        let req = json!({"draft": self.draft, "resume": resume, "items": if resume { json!([]) } else { json!(items) }});
        match self.call("unlearn_apply", req) {
            R::Dead => None,
            R::Ok(v) => {
                self.w = Some(v["id"].as_str().unwrap().to_string());
                self.pending = v["pending"].as_array().unwrap().clone();
                Some(true)
            }
            R::Err(code, msg) if resume && code == "not_found" => {
                let _ = msg;
                self.applied_once = false;
                self.draft = None;
                Some(false)
            }
            R::Err(code, msg) => panic!("apply: {code} {msg}"),
        }
    }

    /// The caller's own store: writes the placeholder unless it is already there, then reports what it reads back.
    fn report(&mut self) -> bool {
        let w = self.w.clone().unwrap();
        let mut results = Vec::new();
        for p in self.pending.clone() {
            let (id, ph) = (
                p["locator"].as_str().unwrap().to_string(),
                p["placeholder"].as_str().unwrap().to_string(),
            );
            if self.store[&id] != ph {
                self.store.insert(id.clone(), ph);
                self.store_writes += 1;
            }
            results.push(
                json!({"n": p["n"], "state": "applied", "readback": self.store[&id], "why": null}),
            );
        }
        if results.is_empty() {
            return true;
        }
        match self.report_call(&w, "apply", results) {
            R::Dead => false,
            R::Ok(_) => {
                self.pending.clear();
                true
            }
            R::Err(code, msg) => panic!("report apply: {code} {msg}"),
        }
    }

    /// A report; with `repeat_report` the same report sent again must be refused and sign nothing.
    fn report_call(&mut self, w: &str, phase: &str, results: Vec<Value>) -> R {
        let req = json!({"id": w, "phase": phase, "results": results});
        let first = self.call("unlearn_report", req.clone());
        if self.cfg.repeat_report && matches!(first, R::Ok(_)) {
            let before = lines(&self.entries());
            match self.call("unlearn_report", req) {
                R::Ok(_) => panic!("a report sent twice was accepted twice"),
                R::Err(..) => assert_eq!(lines(&self.entries()), before),
                R::Dead => {}
            }
        }
        first
    }

    fn verify(&mut self) -> bool {
        let items: Vec<Value> = self
            .store
            .iter()
            .map(|(id, t)| json!({"id": id, "text": t}))
            .collect();
        let routes = json!([{"kind": "retrieval", "name": "store:mem0:u1", "queries": ["discount"],
                             "items": items, "complete": true}]);
        let control = json!({"source": {"id": "holiday-calendar", "text": "The warehouse is closed on the first Monday of September."},
                             "markers": ["closed on the first Monday of September"]});
        let w = self.w.clone().unwrap();
        match self.call(
            "unlearn_verify",
            json!({"id": w, "routes": routes, "control": control, "unobserved": [], "markers": null}),
        ) {
            R::Dead => false,
            R::Ok(_) => true,
            R::Err(code, msg) => panic!("verify: {code} {msg}"),
        }
    }

    /// Asks for the restore, writes each original back once, and reports it.
    fn restore(&mut self) -> bool {
        let w = self.w.clone().unwrap();
        let back = match self.call(
            "unlearn_restore",
            json!({"id": w, "channels": null, "dry_run": false, "release_only": false}),
        ) {
            R::Dead => return false,
            R::Ok(v) => v,
            // The restore and its report both landed before the reply was lost: nothing is left to ask for.
            R::Err(code, msg) if code == "bad_request" && msg.starts_with("nothing to restore") => {
                self.pending.clear();
                return true;
            }
            R::Err(code, msg) => panic!("restore: {code} {msg}"),
        };
        self.pending = back["pending"].as_array().unwrap().clone();
        true
    }

    fn restore_report(&mut self) -> bool {
        let w = self.w.clone().unwrap();
        let mut results = Vec::new();
        for p in self.pending.clone() {
            let id = p["locator"].as_str().unwrap().to_string();
            let original = p["original"]["text"].as_str().unwrap().to_string();
            if self.store[&id] != original {
                self.store.insert(id.clone(), original);
                self.store_restores += 1;
            }
            results.push(
                json!({"n": p["n"], "state": "restored", "readback": self.store[&id], "why": null}),
            );
        }
        if results.is_empty() {
            return true;
        }
        match self.report_call(&w, "restore", results) {
            R::Dead => false,
            R::Ok(_) => {
                self.pending.clear();
                true
            }
            R::Err(code, msg) => panic!("report restore: {code} {msg}"),
        }
    }

    /// A careful caller may ask to resume again after a finished phase: it must sign nothing. False: the daemon died.
    fn spurious_resume(&mut self) -> bool {
        let Some(d) = self
            .draft
            .clone()
            .filter(|_| self.cfg.spurious_resume && self.applied_once)
        else {
            return true;
        };
        let before = lines(&self.entries());
        match self.call(
            "unlearn_apply",
            json!({"draft": d, "resume": true, "items": []}),
        ) {
            R::Dead => false,
            R::Ok(_) => {
                let now = receipts(&self.root);
                assert_eq!(
                    now.len(),
                    before,
                    "a spurious resume signed something: {:?}",
                    now[before.min(now.len())..]
                        .iter()
                        .map(|s| (
                            s["predicate"]["probe"]["observed"]["rule"].clone(),
                            s["predicate"]["probe"]["inputs"]["channel"].clone()
                        ))
                        .collect::<Vec<_>>()
                );
                true
            }
            R::Err(code, msg) => panic!("spurious resume: {code} {msg}"),
        }
    }

    /// Runs the caller's program to its end, restarting the daemon after every death.
    fn drive(&mut self) {
        self.drive_from(Phase::Plan);
    }

    fn drive_from(&mut self, mut phase: Phase) {
        let mut guard = 0;
        while phase != Phase::Done {
            guard += 1;
            assert!(guard < 200, "the caller does not converge at {phase:?}");
            let (alive, next) = match phase {
                Phase::Plan => (self.draft.is_some() || self.plan(), Phase::Apply),
                Phase::Apply => match self.apply() {
                    None => (false, Phase::Apply),
                    Some(false) => (true, Phase::Plan),
                    Some(true) => (true, Phase::Report),
                },
                Phase::Report => (self.report(), Phase::Verify),
                Phase::Verify => (self.verify(), Phase::Restore),
                Phase::Restore => (self.restore(), Phase::RestoreReport),
                Phase::RestoreReport => (self.restore_report(), Phase::Done),
                Phase::Done => unreachable!(),
            };
            let alive = alive && (phase != Phase::Apply || self.spurious_resume());
            if alive {
                phase = next;
                continue;
            }
            self.restart();
            // After a death the caller asks the daemon what is pending again, in the phase it was in.
            phase = match phase {
                Phase::Plan if self.applied_once => Phase::Apply,
                Phase::Plan => Phase::Plan,
                Phase::Apply | Phase::Report => Phase::Apply,
                Phase::Verify => Phase::Verify,
                Phase::Restore | Phase::RestoreReport => Phase::Restore,
                Phase::Done => Phase::Done,
            };
        }
        self.stop_arm();
    }
}

// ------------------------------------------------------------------------------------------ what a run must show

fn receipts(root: &Path) -> Vec<Value> {
    use base64::Engine as _;
    std::fs::read_to_string(root.join(".withsay/log/entries.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| {
            let env: Value = serde_json::from_str(l).unwrap();
            let b = base64::engine::general_purpose::STANDARD
                .decode(env["payload"].as_str().unwrap())
                .unwrap();
            serde_json::from_slice(&b).unwrap()
        })
        .collect()
}

/// Times, digests of the plan and the verify stamp differ between two environments; the rest must not.
fn first_diff(a: &Value, b: &Value) -> String {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                if x.get(k) != y.get(k) {
                    return format!(
                        "/{k}{}",
                        match (x.get(k), y.get(k)) {
                            (Some(p), Some(q)) => first_diff(p, q),
                            (p, q) => format!(": {p:?} vs {q:?}"),
                        }
                    );
                }
            }
            String::new()
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find(|(_, (p, q))| p != q)
            .map_or(String::new(), |(i, (p, q))| {
                format!("[{i}]{}", first_diff(p, q))
            }),
        _ => format!(": {a} vs {b}"),
    }
}

fn norm(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "declared" | "plan_sha256" | "draft"))
                .map(|(k, x)| {
                    let x = if k == "last_verify" {
                        json!(x.is_string())
                    } else {
                        norm(x)
                    };
                    (k.clone(), x)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        o => o.clone(),
    }
}

impl Run {
    fn ask(&mut self, op: &str, params: Value) -> Value {
        for _ in 0..3 {
            match self.call(op, params.clone()) {
                R::Ok(v) => return v,
                R::Err(c, m) => panic!("{op}: {c} {m}"),
                R::Dead => self.restart(),
            }
        }
        panic!("{op}: the daemon keeps dying");
    }

    /// The list and the withholding as the daemon shows them.
    fn shown(&mut self) -> (Value, Value) {
        self.cfg.kills.clear();
        let w = self.w.clone().expect("a withholding");
        let list = self.ask("unlearn_show", json!({}));
        let one = self.ask("unlearn_show", json!({"id": w}));
        (list, one)
    }

    /// Asserts the end state of a finished run and returns its normalised `unlearn show`.
    fn check(&mut self) -> Value {
        let (items, file) = (self.cfg.items, self.cfg.file);
        // One effect per item, on the caller's side.
        assert_eq!(self.store_writes, items, "store writes");
        assert_eq!(self.store_restores, items, "store restores");
        for (i, text) in &self.store {
            let n: usize = i[1..].parse().unwrap();
            assert_eq!(*text, item_text(n));
        }
        if file {
            assert_eq!(
                std::fs::read_to_string(self.root.join(FILE)).unwrap(),
                file_text()
            );
        }
        // One receipt per channel and state; verify receipts are not part of this.
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for s in receipts(&self.root) {
            let probe = &s["predicate"]["probe"];
            if probe["kind"] != "subject.withholding" {
                continue;
            }
            let key = format!(
                "{}#{}",
                probe["inputs"]["channel"], probe["observed"]["rule"]
            );
            assert!(seen.insert(key.clone()), "duplicate receipt {key}");
        }
        // And none missing: each channel signed the states it went through.
        let has = |kind: &str, name: &str, rules: &[&str]| {
            rules
                .iter()
                .any(|r| seen.contains(&format!(r#"{{"kind":"{kind}","name":"{name}"}}#"{r}""#)))
        };
        assert!(
            has("store", "mem0:u1", &["applied_reported"]),
            "no applied receipt for the store"
        );
        assert!(
            has("store", "mem0:u1", &["restored_reported"]),
            "no restored receipt for the store"
        );
        if file {
            assert!(
                has("file", FILE, &["applied"]),
                "no applied receipt for the file"
            );
            assert!(
                has("file", FILE, &["restored_identical", "restored_span"]),
                "no restored receipt for the file"
            );
        }
        let (list, one) = self.shown();
        // No action without a final state.
        let acts = one["actions"].as_array().unwrap();
        assert_eq!(acts.len(), items + usize::from(file), "{one}");
        for a in acts {
            assert_eq!(a["state"], "restored", "{one}");
        }
        assert_eq!(one["state"], "restored", "{one}");
        verify(&self.env, &self.root);
        // The index rebuilds from the log and shows the same.
        self.daemon = None;
        self.sock = None;
        let log = self.root.join(".withsay/log");
        for e in std::fs::read_dir(&log).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with("index.sqlite") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
        self.start();
        let (list2, one2) = self.shown();
        assert_eq!((&list, &one), (&list2, &one2), "the rebuilt index differs");
        self.stop_arm();
        json!({"list": norm(&list), "one": norm(&one), "receipts": seen})
    }
}

/// The uninterrupted run of a shape: what every interrupted run of it must show, and how many changes it makes.
fn reference(items: usize, file: bool) -> (Value, usize) {
    type Entry = ((usize, bool), (Value, usize));
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    if let Some((_, v)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(k, _)| *k == (items, file))
    {
        return v.clone();
    }
    let mut r = Run::new(Cfg {
        items,
        file,
        kills: vec![],
        faults: vec![],
        spurious_resume: false,
        repeat_report: false,
    });
    r.drive();
    let changes = r.changes;
    assert_eq!(r.killed, 0);
    let shape = r.check();
    CACHE
        .lock()
        .unwrap()
        .push(((items, file), (shape.clone(), changes)));
    (shape, changes)
}

// ------------------------------------------------------------------------------------------ the disk after a cut write

/// What a cut write can leave behind after a kill, applied on the restart that follows it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// The ledger is cut back to where it was when the call in flight began: the vault is ahead of it.
    LedgerBehind,
    /// The withholding's manifest and meta are put back to where they were when the call in flight began: the ledger
    /// is ahead. A call the caller saw answered is never taken back.
    VaultBehind,
}

/// The ledger sizes and the withholding's manifest and meta as they were when the last call began.
#[derive(Default)]
struct Snap {
    ledger: Option<(u64, u64)>,
    vault: Option<(PathBuf, Vec<u8>, Vec<u8>)>,
}

impl Run {
    fn log_dir(&self) -> PathBuf {
        self.root.join(".withsay/log")
    }

    fn take_snap(&mut self) {
        let size = |n: &str| {
            std::fs::metadata(self.log_dir().join(n))
                .ok()
                .map(|m| m.len())
        };
        let ledger = size("entries.jsonl").zip(size("checkpoints.txt"));
        let vault = self.w.as_ref().and_then(|w| {
            let dir = std::fs::read_dir(self.vault_dir())
                .ok()?
                .flatten()
                .next()?
                .path()
                .join(w);
            let (m, t) = (dir.join("manifest.json"), dir.join("meta.json"));
            Some((dir, std::fs::read(m).ok()?, std::fs::read(t).ok()?))
        });
        self.snap = Snap { ledger, vault };
    }

    /// Puts the disk in the state `f` names. Counts it only when something on disk changed.
    fn inject(&mut self, f: Fault) {
        let log = self.log_dir();
        let changed = match f {
            Fault::None => false,
            Fault::LedgerBehind => self.snap.ledger.is_some_and(|(e, c)| {
                let mut cut = false;
                for (n, len) in [("entries.jsonl", e), ("checkpoints.txt", c)] {
                    let p = log.join(n);
                    if std::fs::metadata(&p).is_ok_and(|m| m.len() > len) {
                        let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
                        f.set_len(len).unwrap();
                        cut = true;
                    }
                }
                cut
            }),
            Fault::VaultBehind => self.snap.vault.as_ref().is_some_and(|(dir, m, t)| {
                let now = |n: &str| std::fs::read(dir.join(n)).ok();
                let differs = now("manifest.json").as_ref() != Some(m)
                    || now("meta.json").as_ref() != Some(t);
                if differs {
                    std::fs::write(dir.join("manifest.json"), m).unwrap();
                    std::fs::write(dir.join("meta.json"), t).unwrap();
                }
                differs
            }),
        };
        self.injected += usize::from(changed);
    }

    /// One more `resume` after the end: it must sign nothing (the ledger may refuse it, but not grow).
    fn final_resume(&mut self) {
        let Some(d) = self.draft.clone() else {
            return;
        };
        self.cfg.kills.clear();
        let before = lines(&self.entries());
        match self.call(
            "unlearn_apply",
            json!({"draft": d, "resume": true, "items": []}),
        ) {
            R::Dead => panic!("the daemon died on the final resume"),
            R::Ok(_) | R::Err(..) => {}
        }
        assert_eq!(
            lines(&self.entries()),
            before,
            "the final resume signed something"
        );
    }

    /// Stops the daemon and copies the whole temp env to `dest` for inspection.
    fn keep(&mut self, dest: &Path) {
        self.stop_arm();
        self.sock = None;
        self.daemon = None;
        let _ = std::fs::create_dir_all(dest.parent().unwrap());
        let _ = std::process::Command::new("cp")
            .arg("-R")
            .arg(self.env.tmp.path())
            .arg(dest)
            .status();
    }
}

// ------------------------------------------------------------------------------------------ the generator

/// xorshift64*: a seeded sequence the gate can replay. `new` mixes the sequence number into the seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64, n: u64) -> Rng {
        let mut r = Rng((seed ^ n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1);
        for _ in 0..8 {
            r.next();
        }
        r
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Sequence `n` of `seed`: the shape, 1 to `steps` kill points over the changes of an uninterrupted run, and what
/// the disk shows after each kill.
fn sequence_cfg(seed: u64, n: u64, steps: usize, changes: &dyn Fn(usize, bool) -> usize) -> Cfg {
    let mut g = Rng::new(seed, n);
    let items = 1 + g.below(3);
    let file = g.below(4) != 0;
    let total = changes(items, file);
    let count = 1 + g.below(steps.max(1));
    let kills: Vec<usize> = (0..count).map(|_| 1 + g.below(total)).collect();
    let faults = kills
        .iter()
        .map(|_| match g.below(4) {
            2 => Fault::LedgerBehind,
            3 => Fault::VaultBehind,
            _ => Fault::None,
        })
        .collect();
    Cfg {
        items,
        file,
        kills,
        faults,
        spurious_resume: g.below(2) == 0,
        repeat_report: g.below(2) == 0,
    }
}

// ------------------------------------------------------------------------------------------ the gate

/// One sequence to its end: (daemons killed, disk states injected), or what failed. A failure keeps its directory.
fn gate_one(cfg: Cfg, dest: &Path) -> Result<(usize, usize), String> {
    let (want, _) = reference(cfg.items, cfg.file);
    let mut r = Run::new(cfg);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        r.drive();
        r.final_resume();
        r.check()
    }));
    let out = match res {
        Ok(got) if got == want => Ok((r.killed, r.injected)),
        Ok(got) => Err(format!("shown differs at {}", first_diff(&got, &want))),
        Err(e) => Err(e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()),
    };
    if out.is_err() {
        r.keep(dest);
    }
    out
}

struct Outcome {
    run: usize,
    failed: Vec<(u64, Cfg, String)>,
    killed: usize,
}

/// Runs the sequences (all of `0..sequences`, or only `only`) on `threads` threads and prints one line per failure.
fn gate(
    sequences: u64,
    seed: u64,
    steps: usize,
    only: Option<u64>,
    threads: usize,
    faults: bool,
    out: &Path,
) -> Outcome {
    let started = std::time::Instant::now();
    let ns: Vec<u64> = only.map_or_else(|| (0..sequences).collect(), |n| vec![n]);
    // Generated one after another, so each uninterrupted reference run is made once.
    let cfgs: Vec<Cfg> = ns
        .iter()
        .map(|n| {
            let mut c = sequence_cfg(seed, *n, steps, &|i, f| reference(i, f).1);
            if !faults {
                c.faults.clear();
            }
            c
        })
        .collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new((0usize, 0usize, 0usize, Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(cfg) = cfgs.get(i) else {
                        return;
                    };
                    let n = ns[i];
                    let res = gate_one(cfg.clone(), &out.join(format!("seq-{seed}-{n}")));
                    let mut d = done.lock().unwrap();
                    d.0 += 1;
                    match res {
                        Ok((k, j)) => {
                            d.1 += k;
                            d.2 += j;
                        }
                        Err(e) => d.3.push((n, cfg.clone(), e)),
                    }
                }
            });
        }
    });
    let (run, killed, injected, mut failed) = done.into_inner().unwrap();
    failed.sort_by_key(|(n, ..)| *n);
    for (n, cfg, e) in &failed {
        println!(
            "FAILED SEED={seed} SEQUENCE={n} STEPS={steps}  shape {cfg:?}\n  {e}\n  kept: {}",
            out.join(format!("seq-{seed}-{n}")).display()
        );
    }
    println!(
        "restart gate: seed {seed}, steps {steps}, {run} sequences run, {} failed, {killed} daemons killed, \
         {injected} disk states injected, {:.0} s",
        failed.len(),
        started.elapsed().as_secs_f64()
    );
    Outcome {
        run,
        failed,
        killed,
    }
}

fn knob(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn out_dir() -> PathBuf {
    std::env::var_os("RESTART_GATE_OUT").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/restart-gate"),
        PathBuf::from,
    )
}

// ------------------------------------------------------------------------------------------ the tests

/// The gate itself: `SEQUENCES` (default 1000) sequences. Ignored by default because it takes a long time.
#[test]
#[ignore = "long run: SEQUENCES=1000 cargo test --offline -p withsay-cli --test restart_gate -- --ignored --nocapture"]
fn restart_sequences_keep_the_receipts_the_states_the_ledger_and_the_vault() {
    let o = gate(
        knob("SEQUENCES", 1000),
        knob("SEED", 1),
        knob("STEPS", 3) as usize,
        std::env::var("SEQUENCE").ok().and_then(|v| v.parse().ok()),
        knob("THREADS", 4) as usize,
        knob("FAULTS", 1) != 0,
        &out_dir(),
    );
    assert!(
        o.failed.is_empty(),
        "{} of {} sequences failed; the lines above give SEED and SEQUENCE to replay each",
        o.failed.len(),
        o.run
    );
}

/// The harness itself runs end to end: a few sequences of a fixed seed, so the default test run notices a broken gate.
#[test]
fn a_few_sequences_run_through_the_gate() {
    let dir = Env::new();
    let o = gate(4, 7, 3, None, 2, false, dir.tmp.path());
    assert_eq!(o.run, 4);
    assert!(o.killed >= 1, "no kill landed in 4 sequences");
    assert!(o.failed.is_empty(), "{:?}", o.failed);
}

#[test]
fn a_sequence_is_replayable_from_its_seed_and_number() {
    let c = |seed, n| format!("{:?}", sequence_cfg(seed, n, 3, &|_, _| 9));
    assert_eq!(c(1, 5), c(1, 5));
    let all: BTreeSet<String> = (0..50).map(|n| c(1, n)).collect();
    assert!(
        all.len() > 25,
        "only {} distinct sequences of 50",
        all.len()
    );
    assert_ne!(c(1, 5), c(2, 5));
}

#[test]
fn every_generated_sequence_stays_inside_its_bounds() {
    for n in 0..500 {
        let cfg = sequence_cfg(3, n, 3, &|_, _| 9);
        assert!((1..=3).contains(&cfg.items));
        assert!((1..=3).contains(&cfg.kills.len()));
        assert_eq!(cfg.faults.len(), cfg.kills.len());
        assert!(cfg.kills.iter().all(|k| (1..=9).contains(k)));
    }
}

// ------------------------------------------------------------------------------------------ defects the gate found
//
// Each is the smallest sequence that shows what the gate printed. The first is a state a plain kill can leave (the
// ledger written, the vault write not yet made); `unlearn_restore` now finds the receipt it signed and uses it, and
// the test runs by default. The second is kept `#[ignore]`: it needs the vault ahead of the ledger, and every op
// writes the ledger first, so only a ledger put back from an older copy reaches it; it is not a kill.

fn pinned(items: usize, file: bool, fault: Fault) -> Cfg {
    Cfg {
        items,
        file,
        kills: vec![],
        faults: vec![fault],
        spurious_resume: false,
        repeat_report: false,
    }
}

#[test]
fn a_restore_cut_before_the_vault_write_does_not_sign_the_file_receipt_again() {
    let mut r = Run::new(pinned(1, true, Fault::VaultBehind));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    assert!(r.report() && r.verify());
    assert!(r.restore());
    // The restart puts the manifest and meta back to where they were before the restore call.
    r.restart();
    r.drive_from(Phase::Restore);
    r.check();
}

#[test]
#[ignore = "outside the model: the ledger was restored from an older copy while the vault kept a newer write; a kill cannot reach it, because the ledger is written before the vault"]
fn a_report_lost_from_the_ledger_while_the_vault_has_it_still_has_an_applied_receipt() {
    let mut r = Run::new(pinned(1, false, Fault::LedgerBehind));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    assert!(r.report());
    // The restart cuts the ledger back to where it was before the report call.
    r.restart();
    r.drive_from(Phase::Apply);
    r.check();
}
