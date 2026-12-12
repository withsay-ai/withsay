//! Restart-injection tests for the withholding ops: a real `serve` in a temp env is killed at a durable step
//! (a ledger append, a vault write or a file write), restarted, and the caller continues with `resume`. Every
//! run must end with the same shape as an uninterrupted one: one effect per item, one receipt per channel and
//! state, every action in a final state, and an index that rebuilds equal. Tests only: no product code changes.
//! Temp env only (contract §1.2); every subject, marker and text is synthetic. The kill point is found by
//! counting changes of the ledger, the vault and the files, so where it lands is not exactly repeatable.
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
/// One run to its end: how many daemons were killed, or what failed.
fn run(cfg: Cfg) -> Result<usize, String> {
    let (want, _) = reference(cfg.items, cfg.file);
    let c = cfg.clone();
    std::panic::catch_unwind(move || {
        let mut r = Run::new(c);
        r.drive();
        let killed = r.killed;
        let got = r.check();
        (killed, got)
    })
    .map_err(|e| {
        e.downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    })
    .and_then(|(killed, got)| {
        if got == want {
            Ok(killed)
        } else {
            Err(format!("shown differs at {}", first_diff(&got, &want)))
        }
    })
}

/// The failures the tests below pin as defects of the product (each has its own ignored test): the sweeps
/// count them and fail on anything else.
fn known_defect(msg: &str) -> Option<&'static str> {
    [
        (
            "duplicate receipt",
            "a receipt signed twice for one channel and state",
        ),
        (
            "store writes",
            "caller actions never offered again after a crash before their intent was recorded",
        ),
        (
            "shown differs at /receipts",
            "a receipt in the interrupted run that the uninterrupted run does not have",
        ),
        (
            "receipt for the",
            "a state that was reached never got its receipt",
        ),
        (
            "the salt file is damaged",
            "an empty salt file left by a crash while it was created",
        ),
    ]
    .iter()
    .find(|(k, _)| msg.contains(k))
    .map(|(_, d)| *d)
}

/// Sorts failures into the pinned defects and the rest; prints the tally.
fn report_failures(what: &str, failed: Vec<(String, String)>) {
    let mut pinned: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rest = Vec::new();
    for (name, msg) in failed {
        match known_defect(&msg) {
            Some(d) => *pinned.entry(d).or_default() += 1,
            None => rest.push(format!("{name}: {msg}")),
        }
    }
    println!("{what}: known defects hit: {pinned:#?}");
    assert!(
        rest.is_empty(),
        "{what}: {} unexpected:\n{}",
        rest.len(),
        rest.join("\n")
    );
}

// ------------------------------------------------------------------------------------------ the tests

fn plain(items: usize, file: bool, kills: Vec<usize>) -> Cfg {
    Cfg {
        items,
        file,
        kills,
        spurious_resume: false,
        repeat_report: false,
    }
}

#[test]
fn an_uninterrupted_run_has_one_receipt_per_channel_and_state() {
    let (shape, changes) = reference(2, true);
    assert!(
        changes >= 8,
        "{changes} changes seen: the kill point would have little to land on"
    );
    let reported = shape["one"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["basis"] == "caller_reported")
        .count();
    assert_eq!(reported, 2);
}

/// The review's case: the caller's store write succeeds and the connection drops before `unlearn_report`.
#[test]
fn a_store_write_that_landed_is_read_back_and_reported_once_after_a_restart() {
    let (want, _) = reference(2, true);
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    assert_eq!(r.pending.len(), 2);
    for p in r.pending.clone() {
        let (id, ph) = (
            p["locator"].as_str().unwrap(),
            p["placeholder"].as_str().unwrap(),
        );
        r.store.insert(id.into(), ph.into());
        r.store_writes += 1;
    }
    // The daemon goes away with the writes made and nothing reported.
    let n = lines(&r.entries());
    r.restart();
    assert_eq!(lines(&r.entries()), n);
    r.drive();
    // Each item was written once; the second pass only read it back and reported it.
    let got = r.check();
    assert_eq!(got, want);
    let count = |rule: &str| {
        receipts(&r.root)
            .iter()
            .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == rule)
            .count()
    };
    assert_eq!(count("applied_reported"), 1);
    assert_eq!(count("restored_reported"), 1);
}

/// Each durable step in turn: the daemon is killed at the nth change, and the run continues with `resume`.
#[test]
fn killed_at_each_durable_step_the_run_ends_as_an_uninterrupted_one_does() {
    let (_, changes) = reference(2, true);
    let (mut landed, mut failed) = (0, Vec::new());
    for at in 1..=changes {
        match run(plain(2, true, vec![at])) {
            Ok(k) => landed += k,
            Err(e) => {
                landed += 1;
                failed.push((format!("kill at change {at}"), e));
            }
        }
    }
    assert!(
        landed * 2 >= changes,
        "the kill landed in {landed} of {changes} runs"
    );
    report_failures("each durable step", failed);
}

// splitmix64: a seeded sequence the test can replay.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn sequence(seed: u64) -> Cfg {
    let mut g = Rng(seed);
    let items = 1 + g.below(3);
    let file = g.below(4) != 0;
    let (_, changes) = reference(items, file);
    let kills = (0..g.below(3)).map(|_| 1 + g.below(changes)).collect();
    Cfg {
        items,
        file,
        kills,
        spurious_resume: g.below(2) == 0,
        repeat_report: g.below(2) == 0,
    }
}

#[test]
fn a_hundred_seeded_sequences_keep_the_receipts_the_states_and_the_index() {
    let failed: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let killed = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    // Four sequences at a time: each has its own temp env, daemon and kill point.
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed) as u64;
                    if seed >= 100 {
                        return;
                    }
                    let cfg = sequence(seed);
                    match run(cfg.clone()) {
                        Ok(k) => {
                            killed.fetch_add(k, Ordering::Relaxed);
                        }
                        Err(e) => {
                            killed.fetch_add(1, Ordering::Relaxed);
                            failed
                                .lock()
                                .unwrap()
                                .push((format!("seed {seed} {cfg:?}"), e));
                        }
                    }
                }
            });
        }
    });
    let killed = killed.load(Ordering::Relaxed);
    println!("daemons killed across 100 sequences: {killed}");
    assert!(killed >= 50, "only {killed} kills landed");
    report_failures("100 sequences", failed.into_inner().unwrap());
}

// ------------------------------------------------------------------------------------------ pinned defects
//
// Each test puts the disk in the state a crash at one point leaves (the ledger ahead of, or behind, the vault) and
// continues as a caller would. They fail today and are ignored; this package changes no product code.

impl Run {
    /// `.../vault/<origin hash>/`
    fn vault_root(&self) -> PathBuf {
        std::fs::read_dir(self.vault_dir())
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path()
    }
}

fn edit_json(path: &Path, f: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    f(&mut v);
    std::fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
}

#[test]
#[ignore = "defect: unlearn_report appends its receipts before it writes the manifest and meta; a kill between leaves \
            the actions pending, so the report that resume asks for signs a second applied_reported receipt"]
fn a_report_that_reached_the_ledger_but_not_the_vault_is_not_signed_again() {
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    let w = r.vault_root().join(r.w.clone().unwrap());
    let (manifest, meta) = (w.join("manifest.json"), w.join("meta.json"));
    let before = (
        std::fs::read(&manifest).unwrap(),
        std::fs::read(&meta).unwrap(),
    );
    assert!(r.report());
    r.restart();
    std::fs::write(&manifest, before.0).unwrap();
    std::fs::write(&meta, before.1).unwrap();
    r.drive();
    r.check();
}

#[test]
#[ignore = "defect: unlearn_apply saves the list of receipted channel#state pairs after it signs them; a kill between \
            leaves the list behind the ledger, and resume signs the file channel's applied receipt again"]
fn an_apply_whose_receipts_are_not_in_the_meta_does_not_sign_them_on_resume() {
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    let meta = r.vault_root().join(r.w.clone().unwrap()).join("meta.json");
    edit_json(&meta, |m| m["receipted"] = json!([]));
    r.restart();
    r.drive();
    r.check();
}

#[test]
#[ignore = "defect: a kill after the declaration is signed and before the manifest records the caller actions' intent \
            leaves them planned; resume takes no items, so they are never offered again and the store is not written"]
fn a_crash_between_the_declaration_and_the_intent_still_offers_the_caller_actions() {
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    let root = r.vault_root();
    let draft_meta = root
        .join("drafts")
        .join(format!("{}.meta.json", r.draft.clone().unwrap()));
    let draft_meta_bytes = std::fs::read(&draft_meta).unwrap();
    assert_eq!(r.apply(), Some(true));
    let w = root.join(r.w.clone().unwrap());
    edit_json(&w.join("manifest.json"), |m| {
        for a in m["actions"].as_array_mut().unwrap() {
            if a["actor"] == "caller" {
                a["state"] = json!("planned");
            }
        }
    });
    std::fs::remove_file(w.join("meta.json")).unwrap();
    std::fs::write(&draft_meta, draft_meta_bytes).unwrap();
    r.restart();
    r.drive();
    r.check();
}

#[test]
#[ignore = "defect: the salt file is created, then written; a kill between leaves an empty file, and every plan and \
            apply after it is refused with 'the salt file is damaged' until someone removes it by hand"]
fn an_empty_salt_file_from_a_crash_does_not_block_the_first_plan() {
    let mut r = Run::new(plain(1, false, vec![]));
    std::fs::write(r.env.home().join("keys/withheld.salt"), b"").unwrap();
    assert!(r.plan());
}

#[test]
#[ignore = "defect: unlearn_restore restores the files and writes the manifest before it signs the file receipt; a kill \
            between leaves the file restored, and a second restore skips it, so no restored receipt is ever signed"]
fn a_restore_killed_before_its_file_receipt_is_signed_gets_the_receipt_on_the_next_restore() {
    // The ledger is cut back to where it was before the restore began: the vault is ahead of it.
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    assert!(r.report() && r.verify());
    let log = r.root.join(".withsay/log");
    let size = |n: &str| std::fs::metadata(log.join(n)).unwrap().len();
    let (entries, checkpoints) = (size("entries.jsonl"), size("checkpoints.txt"));
    assert!(r.restore());
    r.restart();
    for (n, len) in [("entries.jsonl", entries), ("checkpoints.txt", checkpoints)] {
        std::fs::OpenOptions::new()
            .write(true)
            .open(log.join(n))
            .unwrap()
            .set_len(len)
            .unwrap();
    }
    r.drive_from(Phase::Restore);
    r.check();
}

#[test]
#[ignore = "defect: a resume after the caller's report finds the store actions applied and signs an applied receipt for \
            the store channel that the first run never signed (the key store:mem0:u1#applied is not recorded by report)"]
fn a_resume_after_the_report_signs_nothing_new() {
    let mut r = Run::new(plain(2, true, vec![]));
    assert!(r.plan());
    assert_eq!(r.apply(), Some(true));
    assert!(r.report());
    let before = receipts(&r.root).len();
    r.cfg.spurious_resume = true;
    assert!(r.spurious_resume());
    assert_eq!(receipts(&r.root).len(), before);
}
