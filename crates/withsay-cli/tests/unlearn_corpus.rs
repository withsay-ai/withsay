//! The withholding conformance corpus (spec/conformance/unlearn/cases.json) against a real daemon
//! (docs/design/unlearn.md T15). Every case gets a temp root, a temp home and its own daemon; every subject is
//! synthetic. A case stops, and is listed, at the first step that needs something this runner does not have
//! (a failpoint build, a client's gate, the otel file channel).
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::Env;
use common::daemon::{Client, Daemon, project};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($a:tt)*) => { return Err(format!($($a)*)) };
}

const SPEC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../spec/conformance/unlearn"
);
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn get<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut c = v;
    for seg in path.split('.') {
        c = match c {
            Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            Value::Object(o) => o.get(seg)?,
            _ => return None,
        };
    }
    Some(c)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn strs(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(text).collect(),
        Value::Null => Vec::new(),
        other => vec![text(other)],
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// Holds the string, or (for a string of 12 bytes or more) any 12-byte piece of it.
fn holds(hay: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    contains(hay, n) || (n.len() >= 12 && n.windows(12).any(|w| contains(hay, w)))
}

/// `[withheld W-0042 #3]` starting at the front of `s`: its length and its id.
fn placeholder_at(s: &str) -> Option<(usize, String)> {
    let rest = s.strip_prefix("[withheld W-")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits < 4 {
        return None;
    }
    let after = rest[digits..].strip_prefix(" #")?;
    let n = after.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 || after.as_bytes().get(n) != Some(&b']') {
        return None;
    }
    let len = "[withheld W-".len() + digits + 2 + n + 1;
    Some((len, format!("W-{}", &rest[..digits])))
}

fn placeholders(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in s.match_indices("[withheld W-") {
        if let Some((n, _)) = placeholder_at(&s[i..]) {
            out.push(s[i..i + n].to_string());
        }
    }
    out
}

/// A partial object matches by the keys it names; strings ending in ":" match by prefix.
fn pm(e: &Value, a: &Value) -> bool {
    match (e, a) {
        (Value::Object(eo), Value::Object(ao)) => eo.iter().all(|(k, ev)| match k.as_str() {
            "reason_contains" => ao
                .get("reason")
                .and_then(Value::as_str)
                .is_some_and(|r| r.contains(ev.as_str().unwrap_or("\u{0}"))),
            "text_contains" => {
                let t = ao.get("text").and_then(Value::as_str).unwrap_or("");
                strs(ev).iter().all(|s| t.contains(s.as_str()))
            }
            _ => match ao.get(k) {
                Some(av) => pm(ev, av),
                None => ev.is_null(),
            },
        }),
        (Value::Array(ea), Value::Array(aa)) => {
            let mut used = vec![false; aa.len()];
            ea.iter().all(|x| {
                let hit = (0..aa.len()).find(|&i| !used[i] && pm(x, &aa[i]));
                if let Some(i) = hit {
                    used[i] = true;
                }
                hit.is_some()
            })
        }
        // wire.json answers `control` as {rule, verdict, ...}; a case names it by its rule.
        (Value::String(es), Value::Object(ao)) => {
            ao.get("rule").and_then(Value::as_str) == Some(es.as_str())
        }
        (Value::String(es), Value::String(s)) if es.ends_with(':') => s.starts_with(es.as_str()),
        _ => e == a,
    }
}

fn walk_keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                out.push(k.clone());
                walk_keys(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk_keys(x, out)),
        _ => {}
    }
}

fn walk_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Object(o) => o.values().for_each(|x| walk_strings(x, out)),
        Value::Array(a) => a.iter().for_each(|x| walk_strings(x, out)),
        _ => {}
    }
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => files_under(&p, out),
            Ok(t) if t.is_file() => out.push(p),
            _ => {}
        }
    }
}

/// What one step produced.
#[derive(Default)]
struct Out {
    result: Value,
    err: Option<(String, String)>,
    code: Option<i32>,
    stdout: String,
    stderr: String,
    /// A hook or a write: (it blocked, the text sent back).
    reply: Option<(bool, String)>,
}

struct Run {
    env: Env,
    root: PathBuf,
    wording: Value,
    daemon: Option<Daemon>,
    client: Option<Client>,
    dvars: Vec<(String, String)>,
    cfg: Vec<(String, String, String)>,
    dirty: bool,
    vars: HashMap<String, Value>,
    p: Option<String>,
    w: Option<String>,
    snaps: HashMap<String, (Vec<u8>, u32)>,
    seed: Option<String>,
    last_plan_subject: Value,
    serve_args: Vec<String>,
}

impl Run {
    fn new(wording: &Value) -> Run {
        let env = Env::new();
        let root = project(&env, false);
        Run {
            env,
            root,
            wording: wording.clone(),
            daemon: None,
            client: None,
            dvars: Vec::new(),
            cfg: Vec::new(),
            dirty: false,
            vars: HashMap::new(),
            p: None,
            w: None,
            snaps: HashMap::new(),
            seed: None,
            last_plan_subject: Value::Null,
            serve_args: Vec::new(),
        }
    }

    fn user_dir(&self) -> PathBuf {
        self.env.home().join(".config/withsay")
    }

    fn vault_dir(&self) -> Option<PathBuf> {
        let rd = std::fs::read_dir(self.user_dir().join("vault")).ok()?;
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs.into_iter().next()
    }

    fn path(&self, p: &str) -> PathBuf {
        let q = Path::new(p);
        if q.is_absolute() {
            q.to_path_buf()
        } else {
            self.root.join(q)
        }
    }

    fn never(&self) -> Value {
        self.wording["not_reached"].clone()
    }

    // ---------------------------------------------------------------------------------------- variables

    fn lookup(&self, path: &str) -> Option<Value> {
        match path {
            "P" => self.p.clone().map(Value::String),
            "W" => self.w.clone().map(Value::String),
            "S" => self.receipt_of("found_in_output", true).map(Value::String),
            "D" => self.receipt_of("declared", false).map(Value::String),
            "vault_dir" => self.vault_dir().map(|p| json!(p.display().to_string())),
            _ => {
                let (head, rest) = path.split_once('.').unwrap_or((path, ""));
                let base = if head == "seed" {
                    json!({"claim_id": self.seed})
                } else {
                    self.vars.get(head)?.clone()
                };
                if rest.is_empty() {
                    Some(base)
                } else {
                    get(&base, rest).cloned()
                }
            }
        }
    }

    fn sub_str(&self, s: &str) -> Value {
        if let Some(r) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}'))
            && !r.contains(['$', '{', '}'])
        {
            return self.lookup(r).unwrap_or_else(|| json!(s));
        }
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find("${") {
            out.push_str(&rest[..i]);
            let Some(j) = rest[i..].find('}') else { break };
            let name = &rest[i + 2..i + j];
            match self.lookup(name) {
                Some(v) => out.push_str(&text(&v)),
                None => out.push_str(&rest[i..i + j + 1]),
            }
            rest = &rest[i + j + 1..];
        }
        out.push_str(rest);
        json!(out)
    }

    fn sub(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => self.sub_str(s),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.sub(x)).collect()),
            Value::Object(o) => {
                if let Some(r) = o.get("$repeat") {
                    let t = r["text"].as_str().unwrap_or("x");
                    let n = r["bytes"].as_u64().unwrap_or(0) as usize;
                    let mut s = String::new();
                    while s.len() < n {
                        s.push_str(t);
                    }
                    return json!(s);
                }
                if let Some(j) = o.get("$b64_json") {
                    return json!(B64.encode(serde_json::to_vec(&self.sub(j)).unwrap()));
                }
                Value::Object(o.iter().map(|(k, x)| (k.clone(), self.sub(x))).collect())
            }
            _ => v.clone(),
        }
    }

    // ---------------------------------------------------------------------------------------- daemon, cli

    fn client(&mut self) -> &mut Client {
        if self.dirty {
            self.client = None;
            self.daemon = None;
            self.dirty = false;
        }
        if self.daemon.is_none() {
            let vars: Vec<(&str, &str)> = self
                .dvars
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .collect();
            let extra: Vec<&str> = self.serve_args.iter().map(String::as_str).collect();
            let d = Daemon::start_with(&self.env, &self.root, &extra, &vars, Stdio::null());
            self.client = Some(d.client());
            self.daemon = Some(d);
        }
        self.client.as_mut().unwrap()
    }

    fn cli(&self, args: &[String], stdin: Option<&str>) -> std::process::Output {
        let mut c = self.env.command(&self.root);
        c.args(["--root", "."])
            .args(args)
            .envs(self.dvars.iter().cloned())
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        if let Some(s) = stdin {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
        }
        child.wait_with_output().unwrap()
    }

    fn write_config(&mut self) {
        let mut sections: Vec<&str> = self.cfg.iter().map(|(s, _, _)| s.as_str()).collect();
        sections.dedup();
        let mut t = String::new();
        let mut seen = Vec::new();
        for s in sections {
            if seen.contains(&s) {
                continue;
            }
            seen.push(s);
            t += &format!("[{s}]\n");
            for (_, k, v) in self.cfg.iter().filter(|(x, _, _)| x == s) {
                t += &format!("{k} = {v}\n");
            }
        }
        let p = self.user_dir().join("config.toml");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
        self.dirty = true;
    }

    // ---------------------------------------------------------------------------------------- receipts

    /// The receipt hash of the newest (or first) receipt of this withholding with this rule.
    fn receipt_of(&self, rule: &str, newest: bool) -> Option<String> {
        let t = std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl")).ok()?;
        let mut hit = t.lines().filter(|l| {
            let env: Value = serde_json::from_str(l).unwrap_or(Value::Null);
            let st: Value = env["payload"]
                .as_str()
                .and_then(|p| B64.decode(p).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null);
            let pr = &st["predicate"]["probe"];
            pr["observed"]["rule"] == rule
                && Some(pr["inputs"]["withholding"]["id"].as_str().unwrap_or(""))
                    == self.w.as_deref()
        });
        let l = if newest { hit.next_back() } else { hit.next() }?;
        Some(withsay_ledger::receipt_hash(l.as_bytes()))
    }

    fn receipts(&self) -> Vec<Value> {
        let t = std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl"))
            .unwrap_or_default();
        t.lines()
            .filter_map(|l| {
                let env: Value = serde_json::from_str(l).ok()?;
                let b = B64.decode(env["payload"].as_str()?).ok()?;
                serde_json::from_slice(&b).ok()
            })
            .collect()
    }

    fn checkpoints(&self) -> usize {
        common::checkpoints(&self.root)
    }

    fn rmatch(&self, m: &Value, s: &Value) -> R<bool> {
        let pr = &s["predicate"];
        let inp = &pr["probe"]["inputs"];
        let obs = &pr["probe"]["observed"];
        let chan = &inp["channel"];
        let (ck, cn) = (chan["kind"].as_str(), chan["name"].as_str());
        let channel = match (ck, cn) {
            (Some(k), Some(n)) => format!("{k}:{n}"),
            _ => "*".to_string(),
        };
        let mut ok = true;
        for (k, v) in m.as_object().unwrap() {
            ok &= match k.as_str() {
                "type" => pr["claim"]["type"] == *v,
                "rule" => obs["rule"] == *v,
                "verdict" => pr["verdict"] == *v,
                "channel" => v.as_str() == Some(channel.as_str()),
                "channel_kind" => v.as_str() == Some(ck.unwrap_or("*")),
                "ref" => inp["withdrawal"]["ref"] == *v,
                "readback" => obs["readback"] == *v,
                "outcome" => inp["delivery"]["outcome"] == *v,
                "remaining" => obs["remaining"] == *v,
                "reply" => obs["reply"] == *v,
                "recovery" => inp["withholding"]["recovery"] == *v,
                "action_mode" => inp["action"]["mode"] == *v,
                "reply_note" => {
                    (obs["reply_note"] == "whether the harness honoured the reply is not recorded")
                        == v.as_bool().unwrap()
                }
                "never" => v == "NOT_REACHED" && obs["never"] == self.never(),
                other => bail!("unsupported receipt key {other}"),
            };
        }
        Ok(ok)
    }

    fn payload_texts(&self) -> Vec<String> {
        self.receipts().iter().map(Value::to_string).collect()
    }

    // ---------------------------------------------------------------------------------------- one step

    /// Ok(Some(why)): the case stops here, the step needs something this runner does not have.
    fn step(&mut self, s: &Value) -> R<Option<String>> {
        let op = s["op"].as_str().unwrap().to_string();
        let params = self.sub(&s["params"]);
        let expect = self.sub(&s["expect"]);
        let expect = expect.as_object().cloned().unwrap_or_default();
        let before = self.receipts().len();
        let cp_before = self.checkpoints();
        let mut out = Out::default();
        match op.as_str() {
            "failpoint" => return Ok(Some("failpoint (test build only)".into())),
            "serve_option" => {
                let f = self.path(params["otel_file"].as_str().unwrap());
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                self.serve_args = vec!["--otel-file".into(), f.display().to_string()];
                self.dirty = true;
                // The daemon opens (and makes 0600) the file now, before the case writes to it.
                self.client();
            }
            "adapter_gate" => return Ok(Some("adapter_gate (client op)".into())),
            "guarded_write" if params["via"] == "connector" => {
                return Ok(Some("guarded_write via connector (client op)".into()));
            }
            "fs_write" => {
                let p = self.path(params["path"].as_str().unwrap());
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, params["text"].as_str().unwrap()).unwrap();
                if let Some(m) = params["mode"].as_str() {
                    std::fs::set_permissions(
                        &p,
                        std::fs::Permissions::from_mode(u32::from_str_radix(m, 8).unwrap()),
                    )
                    .unwrap();
                }
            }
            "fs_snapshot" => {
                let p = self.path(params["path"].as_str().unwrap());
                let mode = std::fs::metadata(&p)
                    .map_err(|e| e.to_string())?
                    .permissions()
                    .mode()
                    & 0o777;
                let name = params["name"].as_str().unwrap_or("orig").to_string();
                self.snaps
                    .insert(name, (std::fs::read(&p).map_err(|e| e.to_string())?, mode));
            }
            "fs_chmod" => {
                let p = self.path(params["path"].as_str().unwrap());
                let m = u32::from_str_radix(params["mode"].as_str().unwrap(), 8).unwrap();
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
            }
            "config_set" => {
                let key = params["key"].as_str().unwrap();
                let (sec, k) = key.split_once('.').unwrap();
                let lit = match &params["value"] {
                    Value::String(s) => format!("{s:?}"),
                    other => other.to_string(),
                };
                self.cfg.retain(|(a, b, _)| !(a == sec && b == k));
                self.cfg.push((sec.into(), k.into(), lit));
                self.write_config();
            }
            "env_set" => {
                let n = params["name"].as_str().unwrap().to_string();
                self.dvars.retain(|(a, _)| *a != n);
                self.dvars
                    .push((n, params["value"].as_str().unwrap().to_string()));
                self.dirty = true;
            }
            "env_unset" => {
                let n = params["name"].as_str().unwrap();
                self.dvars.retain(|(a, _)| a != n);
                self.dirty = true;
            }
            "salt_remove" => {
                let _ = std::fs::remove_file(self.env.home().join("keys/withheld.salt"));
            }
            "salt_replace" => {
                std::fs::write(self.env.home().join("keys/withheld.salt"), [0x5au8; 32]).unwrap();
            }
            "daemon_stop" => {
                self.client = None;
                self.daemon = None;
            }
            "root_uninitialise" => {
                self.client();
                let _ = std::fs::remove_dir_all(self.root.join(".withsay/log"));
            }
            "git_commit" => {
                let root = self.root.clone();
                self.env.git(&root, &["init", "-q", "-b", "main"]);
                self.env
                    .git(&root, &["add", params["path"].as_str().unwrap()]);
                self.env.git(
                    &root,
                    &["commit", "-q", "-m", params["message"].as_str().unwrap()],
                );
            }
            "ledger_seed" => {
                let r = self.client().call(
                    "witness",
                    json!({"claims": [{"verb": "confirmed", "object": "rate", "text": params["excerpt"]}],
                           "context": {"harness": "sdk", "session": "seed", "turn": "t-0"}}),
                );
                if r["ok"] != json!(true) {
                    bail!("ledger_seed: {r}");
                }
                self.seed = r["result"]["verdicts"][0]["claim_id"]
                    .as_str()
                    .map(str::to_string);
                if self.receipts().len() == before {
                    bail!("ledger_seed: the sentence produced no receipt: {r}");
                }
            }
            "transcript_write" => {
                let slug: String = self
                    .root
                    .to_string_lossy()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect();
                let dir = self.env.home().join(".claude/projects").join(slug);
                std::fs::create_dir_all(&dir).unwrap();
                let mut body = String::new();
                for line in params["text"].as_str().unwrap().lines() {
                    let (role, msg) = line.split_once(": ").unwrap_or(("user", line));
                    body += &json!({"type": role, "message": {"role": role, "content": msg}})
                        .to_string();
                    body.push('\n');
                }
                std::fs::write(
                    dir.join(format!("{}.jsonl", params["session"].as_str().unwrap())),
                    body,
                )
                .unwrap();
            }
            "hook_stop" | "hook_subagent_stop" => {
                let mut input = json!({"session_id": params["session"], "cwd": self.root, "transcript_path": null,
                    "hook_event_name": "Stop", "stop_hook_active": params["stop_hook_active"].as_bool().unwrap_or(false),
                    "last_assistant_message": params["message"], "prompt_id": params["turn"]});
                if op == "hook_subagent_stop" {
                    input["agent_id"] = params["agent_id"].clone();
                    input["hook_event_name"] = json!("SubagentStop");
                }
                let event = if op == "hook_stop" {
                    "stop"
                } else {
                    "subagent-stop"
                };
                out = self.hook(event, &input);
            }
            "guarded_write" => {
                let path = self.path(params["path"].as_str().unwrap());
                let input = json!({"session_id": "s-1", "cwd": self.root, "transcript_path": null,
                    "hook_event_name": "PostToolUse", "tool_name": "Write",
                    "tool_input": {"file_path": path, "content": params["text"]}});
                out = self.hook("post-write", &input);
            }
            "cli" => {
                let args: Vec<String> = strs(&params["args"]);
                let o = self.cli(&args, params["stdin"].as_str());
                out.code = o.status.code();
                out.stdout = String::from_utf8_lossy(&o.stdout).into_owned();
                out.stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                let all = format!("{}\n{}", out.stdout, out.stderr);
                if let Some(p) = find_id(&all, "P-", 8, true) {
                    self.p = Some(p);
                }
                if let Some(w) = find_id(&all, "W-", 4, false) {
                    self.w = Some(w);
                }
            }
            "fs_check" | "vault_check" | "disk_check" => {}
            "witness" | "errata" | "unlearn_plan" | "unlearn_apply" | "unlearn_report"
            | "unlearn_verify" | "unlearn_restore" | "unlearn_show" | "unlearn_scan"
            | "delivery_report" => {
                if op == "unlearn_plan" {
                    self.last_plan_subject = params["subject"].clone();
                }
                let r = self.client().call(&op, params.clone());
                if r["ok"] == json!(true) {
                    out.result = r["result"].clone();
                } else {
                    out.err = Some((
                        r["error"]["code"].as_str().unwrap_or("").to_string(),
                        r["error"]["message"].as_str().unwrap_or("").to_string(),
                    ));
                }
                out.result = if out.err.is_some() {
                    r["error"].clone()
                } else {
                    out.result
                };
                self.bind(&op, s, &out);
            }
            other => return Ok(Some(format!("op {other} is not supported by the runner"))),
        }
        if std::env::var_os("UNLEARN_TRACE").is_some() {
            eprintln!(
                "--- {op} {params}\n    err {:?} code {:?}\n    result {}\n    stdout {}\n    stderr {}\n    reply {:?}",
                out.err, out.code, out.result, out.stdout, out.stderr, out.reply
            );
        }
        let all = self.receipts();
        let new = &all[before.min(all.len())..];
        self.check(
            &op,
            &params,
            &out,
            &expect,
            new,
            self.checkpoints().saturating_sub(cp_before),
        )
        .map_err(|e| format!("step {op}: {e}"))?;
        // The kill rule: no subject.withheld receipt is ever VERIFIED.
        for r in &all {
            if r["predicate"]["claim"]["type"] == "subject.withheld"
                && r["predicate"]["verdict"] == "VERIFIED"
            {
                bail!("step {op}: a subject.withheld receipt is VERIFIED");
            }
        }
        Ok(None)
    }

    fn bind(&mut self, op: &str, s: &Value, out: &Out) {
        if out.err.is_some() {
            return;
        }
        let r = &out.result;
        self.vars.insert("last".into(), r.clone());
        if let Some(n) = op.strip_prefix("unlearn_") {
            self.vars.insert(n.into(), r.clone());
        }
        if let Some(n) = s["as"].as_str() {
            self.vars.insert(n.into(), r.clone());
        }
        if op == "unlearn_plan"
            && let Some(d) = r["draft"].as_str()
        {
            self.p = Some(d.to_string());
        }
        if op == "unlearn_apply"
            && let Some(w) = r["id"].as_str()
        {
            self.w = Some(w.to_string());
        }
    }

    fn hook(&self, event: &str, input: &Value) -> Out {
        // The temp root is not a git repository: `--root .` is how the hook finds `.withsay`.
        let o = self.env.run(
            &self.root,
            &["--root", ".", "hook", "claude-code", event],
            Some(&input.to_string()),
        );
        let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
        let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        let block = v["decision"] == "block";
        Out {
            code: o.status.code(),
            reply: Some((block, v["reason"].as_str().unwrap_or("").to_string())),
            stdout,
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
            ..Default::default()
        }
    }

    // ---------------------------------------------------------------------------------------- checks

    fn check(
        &self,
        op: &str,
        params: &Value,
        out: &Out,
        expect: &Map<String, Value>,
        new: &[Value],
        cps: usize,
    ) -> R {
        if let Some((code, msg)) = &out.err {
            match expect.get("error") {
                Some(e) if e.as_str() == Some(code.as_str()) => {}
                _ => bail!("unexpected error {code}: {msg}"),
            }
        } else if let Some(e) = expect.get("error") {
            bail!("expected error {e}, got {}", out.result);
        }
        let r = &out.result;
        let w = self.w.clone().unwrap_or_default();
        for (k, v) in expect {
            let want = |ok: bool, what: &str| -> R {
                if ok {
                    Ok(())
                } else {
                    Err(format!("{k}: {what}; expected {v}"))
                }
            };
            if out.err.is_some()
                && !matches!(k.as_str(), "error" | "appended" | "names_withholding")
            {
                continue;
            }
            match k.as_str() {
                "error" => {}
                "appended" => want(
                    new.len() as u64 == v.as_u64().unwrap(),
                    &format!("appended {}", new.len()),
                )?,
                "sightings_appended" => {
                    let n = new
                        .iter()
                        .filter(|s| {
                            s["predicate"]["probe"]["observed"]["rule"] == "found_in_output"
                        })
                        .count();
                    want(n as u64 == v.as_u64().unwrap(), &format!("{n} sightings"))?;
                }
                "checkpoints_appended" => want(
                    cps as u64 == v.as_u64().unwrap(),
                    &format!("{cps} checkpoints"),
                )?,
                "names_withholding" => {
                    let m = out.err.as_ref().map(|e| e.1.clone()).unwrap_or_default();
                    want(
                        m.contains(&w) && !w.is_empty(),
                        &format!("message {m:?} lacks {w}"),
                    )?;
                }
                "status" => want(r["status"] == *v, &format!("status {}", r["status"]))?,
                "state" => want(r["state"] == *v, &format!("state {}", r["state"]))?,
                "recovery" if out.reply.is_none() => {
                    want(r["recovery"] == *v, &format!("recovery {}", r["recovery"]))?
                }
                "salt_present" | "salt" | "sightings" | "statement" => {
                    want(r[k.as_str()] == *v, &format!("{} {}", k, r[k.as_str()]))?
                }
                "statement_contains" | "statement_lacks" => {
                    let st = r["statement"].as_str().unwrap_or("");
                    for n in strs(v) {
                        want(
                            st.contains(&n) == (k == "statement_contains"),
                            &format!("statement {st:?} and {n:?}"),
                        )?;
                    }
                }
                "reasons_contain" | "reasons_lack" => {
                    let rs = strs(&r["reasons"]);
                    for n in strs(v) {
                        want(
                            rs.iter().any(|x| x.contains(&n)) == (k == "reasons_contain"),
                            &format!("reasons {rs:?} and {n:?}"),
                        )?;
                    }
                }
                "withdrawal_sha256_differs_from" => {
                    let other = self
                        .vars
                        .get(v.as_str().unwrap())
                        .map(|o| o["withdrawal_sha256"].clone());
                    want(
                        other.is_some() && other.as_ref() != Some(&r["withdrawal_sha256"]),
                        "withdrawal_sha256",
                    )?
                }
                "occurrence_count" => want(
                    r["occurrences"].as_array().map(Vec::len) == v.as_u64().map(|n| n as usize),
                    &format!("{} occurrences", r["occurrences"]),
                )?,
                "pending_count" => want(
                    r["pending"].as_array().map(Vec::len) == v.as_u64().map(|n| n as usize),
                    &format!("pending {}", r["pending"]),
                )?,
                "occurrences" | "actions" | "pending" | "not_reached" | "routes" | "hits"
                | "withheld" | "notices" => list_match(v, &r[k.as_str()])
                    .map_err(|e| format!("{k}: {e}; got {}", r[k.as_str()]))?,
                "list" => list_match(v, &r["withholdings"])
                    .map_err(|e| format!("list: {e}; got {}", r["withholdings"]))?,
                "unobserved" => {
                    let a = strs(&r["unobserved"]);
                    want(
                        strs(v).iter().all(|x| a.contains(x)),
                        &format!("unobserved {a:?}"),
                    )?
                }
                "no_occurrence" => {
                    let a = r["occurrences"].as_array().cloned().unwrap_or_default();
                    want(!a.iter().any(|o| pm(v, o)), "an occurrence matches")?
                }
                "never" => want(
                    v == "NOT_REACHED" && r["never"] == self.never(),
                    &format!("never {}", r["never"]),
                )?,
                "never_contains" => {
                    let a = strs(&r["never"]);
                    want(
                        strs(v).iter().all(|x| a.contains(x)),
                        "never lacks a member",
                    )?
                }
                "never_observed" => want(!r["never_observed"].is_null(), "never_observed missing")?,
                "withheld_empty" => want(
                    r["withheld"].as_array().is_none_or(Vec::is_empty),
                    &format!("withheld {}", r["withheld"]),
                )?,
                "notices_empty" => want(
                    r["notices"].as_array().is_none_or(Vec::is_empty),
                    &format!("notices {}", r["notices"]),
                )?,
                "withheld_has_no_ranges" => want(
                    r["withheld"]
                        .as_array()
                        .is_some_and(|a| a.iter().all(|h| h.get("range").is_none())),
                    "a withheld hit carries a range",
                )?,
                "result_has" => {
                    for (key, val) in v.as_object().into_iter().flatten() {
                        want(
                            r[key.as_str()] == *val,
                            &format!("{key} is {}", r[key.as_str()]),
                        )?;
                    }
                }
                "plan_sha256_equals" | "plan_sha256_differs_from" => {
                    let other = self
                        .vars
                        .get(v.as_str().unwrap())
                        .map(|o| o["plan_sha256"].clone());
                    let same = other.as_ref() == Some(&r["plan_sha256"]);
                    want(same == (k == "plan_sha256_equals"), "plan_sha256")?
                }
                "draft_equals" => {
                    let other = self
                        .vars
                        .get(v.as_str().unwrap())
                        .map(|o| o["draft"].clone());
                    want(other.as_ref() == Some(&r["draft"]), "draft")?
                }
                "draft_prefix" => want(
                    r["draft"]
                        .as_str()
                        .is_some_and(|d| d.starts_with(v.as_str().unwrap())),
                    "draft prefix",
                )?,
                "reason_contains" | "reason_lacks" | "reason_max_chars" => {
                    let texts: Vec<String> = match &out.reply {
                        Some((_, t)) => vec![t.clone()],
                        None => new
                            .iter()
                            .map(|s| text(&s["predicate"]["reason"]))
                            .collect(),
                    };
                    match k.as_str() {
                        "reason_contains" => {
                            for needle in strs(v) {
                                want(
                                    texts.iter().any(|t| t.contains(&needle)),
                                    &format!("no reason holds {needle:?} in {texts:?}"),
                                )?;
                            }
                        }
                        "reason_lacks" => {
                            for needle in strs(v) {
                                want(
                                    !texts.iter().any(|t| t.contains(&needle)),
                                    &format!("a reason holds {needle:?}"),
                                )?;
                            }
                        }
                        _ => want(
                            texts
                                .iter()
                                .all(|t| t.chars().count() as u64 <= v.as_u64().unwrap()),
                            "a reason is too long",
                        )?,
                    }
                }
                "pending_placeholder_matches" => {
                    let ok = r["pending"].as_array().is_some_and(|a| {
                        a.iter().all(|p| {
                            let ph = p["placeholder"].as_str().unwrap_or("");
                            placeholder_at(ph).is_some_and(|(n, id)| n == ph.len() && id == w)
                        })
                    });
                    want(ok, &format!("pending {}", r["pending"]))?
                }
                "pending_has_post_hs" => want(
                    r["pending"].as_array().is_some_and(|a| {
                        a.iter()
                            .all(|p| p["post_hs"].as_str().is_some_and(|h| !h.is_empty()))
                    }),
                    "a pending entry lacks post_hs",
                )?,
                "sessions_contain" => {
                    let a = strs(&r["sessions"]);
                    want(
                        strs(v).iter().all(|x| a.contains(x)),
                        &format!("sessions {a:?}"),
                    )?
                }
                "list_order" => {
                    let ids: Vec<String> = r["withholdings"]
                        .as_array()
                        .map(|a| a.iter().map(|x| text(&x["id"])).collect())
                        .unwrap_or_default();
                    let mut sorted = ids.clone();
                    sorted.sort_by(|a, b| b.cmp(a));
                    want(ids == sorted, &format!("order {ids:?}"))?
                }
                "result_lacks_keys" => {
                    let mut keys = Vec::new();
                    walk_keys(r, &mut keys);
                    for n in strs(v) {
                        want(!keys.contains(&n), &format!("key {n} in the result"))?;
                    }
                }
                "result_lacks_substrings" => {
                    let s = r.to_string();
                    for n in strs(v) {
                        want(
                            !holds(s.as_bytes(), &n),
                            &format!("the result holds a piece of {n:?}"),
                        )?;
                    }
                }
                "guard_error_contains" => want(
                    r["guard_error"]
                        .as_str()
                        .into_iter()
                        .chain(
                            r["guard_warnings"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str),
                        )
                        .any(|e| e.contains(v.as_str().unwrap())),
                    &format!("guard_error {} {}", r["guard_error"], r["guard_warnings"]),
                )?,
                "fail_mode_applies" => want(
                    r["withheld"].as_array().is_none_or(Vec::is_empty)
                        && r["instruction"].is_null(),
                    "the policy's fail mode did not decide",
                )?,
                "no_erratum" => want(
                    !new.iter().any(|s| s["predicate"]["kind"] == "erratum"),
                    "an erratum was appended",
                )?,
                "block" | "refused" => want(
                    out.reply
                        .as_ref()
                        .is_some_and(|(b, _)| Some(*b) == v.as_bool()),
                    &format!("reply {:?}", out.reply),
                )?,
                "withheld_id" => want(
                    out.reply.as_ref().is_some_and(|(_, t)| t.contains(&w)),
                    &format!("reply {:?}", out.reply),
                )?,
                "receipts" => {
                    for m in v.as_array().unwrap() {
                        let mut hit = false;
                        for s in new {
                            hit |= self.rmatch(m, s)?;
                        }
                        want(
                            hit,
                            &format!("no receipt matches {m}; new: {}", self.brief(new)),
                        )?;
                    }
                }
                "receipts_lack" => {
                    let ms = if v.is_array() {
                        v.as_array().unwrap().clone()
                    } else {
                        vec![v.clone()]
                    };
                    for m in ms {
                        for s in new {
                            want(!self.rmatch(&m, s)?, &format!("a receipt matches {m}"))?;
                        }
                    }
                }
                "receipts_lack_kind" => want(
                    !new.iter().any(|s| s["predicate"]["kind"] == *v),
                    "a receipt of that kind was appended",
                )?,
                "receipt_count_of_type" => {
                    for (t, n) in v.as_object().unwrap() {
                        let c = new
                            .iter()
                            .filter(|s| s["predicate"]["claim"]["type"] == json!(t))
                            .count();
                        want(c as u64 == n.as_u64().unwrap(), &format!("{c} of {t}"))?;
                    }
                }
                "receipts_hold_no" => {
                    let all = self.payload_texts().join("\n");
                    for n in strs(v) {
                        want(
                            !holds(all.as_bytes(), &n),
                            &format!("a receipt holds a piece of {n:?}"),
                        )?;
                    }
                }
                "disk_holds_no_text" => {
                    let except = strs(expect.get("disk_except_paths").unwrap_or(&Value::Null));
                    self.disk_scan(&[self.env.root()], &except, &strs(v))
                        .map_err(|e| format!("{k}: {e}"))?
                }
                "disk_except_paths" => {}
                "no_verified_withheld" => want(
                    !self.receipts().iter().any(|s| {
                        s["predicate"]["claim"]["type"] == "subject.withheld"
                            && s["predicate"]["verdict"] == "VERIFIED"
                    }),
                    "a subject.withheld receipt is VERIFIED",
                )?,
                "ledger_verifies" => {
                    let o = self.cli(&["verify".to_string()], None);
                    want(
                        o.status.code() == Some(0),
                        &format!("withsay verify exited {:?}", o.status.code()),
                    )?
                }
                "no_plain_marker_hash" => {
                    let all = new.iter().map(Value::to_string).collect::<String>();
                    for m in strs(&self.last_plan_subject["markers"]) {
                        let folded = withsay_unlearn::folded_words(&m).join(" ");
                        want(
                            !all.contains(&sha_hex(folded.as_bytes())),
                            "an unsalted marker hash is in a receipt",
                        )?;
                    }
                }
                "exit_class" => {
                    let got = match op {
                        "unlearn_verify" => {
                            if r["status"] == "found" {
                                2
                            } else {
                                3
                            }
                        }
                        "unlearn_restore" => {
                            i32::from(!(r["status"] == "restored" || r["status"] == "released")) * 3
                        }
                        _ => {
                            let clean = (r["status"] == "applied" || r["state"] == "applied")
                                && r["pending"].as_array().is_none_or(Vec::is_empty)
                                && r["not_reached"].as_array().is_none_or(Vec::is_empty);
                            if clean { 0 } else { 3 }
                        }
                    };
                    want(json!(got) == *v, &format!("exit class {got}"))?
                }
                // CLI.
                "exit" => want(
                    out.code.map(|c| json!(c)) == Some(v.clone()),
                    &format!("exit {:?}; {}{}", out.code, out.stdout, out.stderr),
                )?,
                "exit_not" => want(
                    !out.code
                        .is_some_and(|c| v.as_array().unwrap().contains(&json!(c))),
                    &format!("exit {:?}", out.code),
                )?,
                "exit_in" => want(
                    out.code
                        .is_some_and(|c| v.as_array().unwrap().contains(&json!(c))),
                    &format!("exit {:?}", out.code),
                )?,
                "first_line" => want(
                    out.stdout.lines().next() == self.wording["header"].as_str(),
                    &format!("first line {:?}", out.stdout.lines().next()),
                )?,
                "header_count" => {
                    let h = self.wording["header"].as_str().unwrap();
                    want(
                        out.stdout.matches(h).count() as u64 == v.as_u64().unwrap(),
                        "header count",
                    )?
                }
                "stdout_contains" => {
                    for n in strs(v) {
                        want(
                            out.stdout.contains(&n),
                            &format!("stdout lacks {n:?}: {}", out.stdout),
                        )?;
                    }
                }
                "stdout_lacks" => {
                    for n in strs(v) {
                        want(!out.stdout.contains(&n), &format!("stdout holds {n:?}"))?;
                    }
                }
                "stderr_or_stdout_contains" => {
                    for n in strs(v) {
                        want(
                            out.stdout.contains(&n) || out.stderr.contains(&n),
                            &format!("neither holds {n:?}: {}{}", out.stdout, out.stderr),
                        )?;
                    }
                }
                "stdout_or_stderr_lacks" => {
                    for n in strs(v) {
                        want(
                            !out.stdout.contains(&n) && !out.stderr.contains(&n),
                            &format!("output holds {n:?}"),
                        )?;
                    }
                }
                "if_exit_64_contains" => {
                    if out.code == Some(64) {
                        for n in strs(v) {
                            want(
                                out.stdout.contains(&n) || out.stderr.contains(&n),
                                &format!("exit 64 output lacks {n:?}"),
                            )?;
                        }
                    }
                }
                "stdout_order" => {
                    let mut at = 0;
                    for n in strs(&self.never()) {
                        match out.stdout[at..].find(&n) {
                            Some(i) => at += i + n.len(),
                            None => bail!(
                                "stdout_order: {n:?} is missing or out of order in {}",
                                out.stdout
                            ),
                        }
                    }
                }
                "stdout_lacks_words" => self.words(&out.stdout)?,
                // Files, vault, disk.
                "contains"
                | "not_contains"
                | "matches"
                | "count_of"
                | "equals_snapshot"
                | "equals_template"
                | "mode"
                | "distinct_placeholders"
                | "placeholder_holds_nothing"
                    if op == "fs_check" =>
                {
                    self.fs_key(k, v, params)?
                }
                "dir_mode"
                | "file_mode"
                | "encrypted"
                | "holds_subject"
                | "outside_repository"
                | "readable_by_same_user"
                | "has_original_for"
                    if op == "vault_check" =>
                {
                    self.vault_key(k, v, params)?
                }
                "holds_no_text"
                | "except_paths"
                | "file_absent_or_unchanged"
                | "declared_markers"
                | "signed_lacks_words"
                | "claim_types"
                | "probe_kind"
                    if op == "disk_check" =>
                {
                    self.disk_key(k, v, params, expect)?
                }
                other => bail!("unsupported expect key {other} on {op}"),
            }
        }
        Ok(())
    }

    fn brief(&self, new: &[Value]) -> String {
        new.iter()
            .map(|s| {
                let o = &s["predicate"]["probe"]["observed"];
                format!(
                    "{}/{}/{}",
                    s["predicate"]["claim"]["type"], o["rule"], s["predicate"]["verdict"]
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn words(&self, out: &str) -> R {
        let w = &self.wording;
        let banned: Vec<String> = strs(&w["banned_words"]);
        let prefixes: Vec<String> = strs(&w["banned_prefixes"]);
        let phrases: Vec<String> = strs(&w["banned_phrases"]);
        let exc: Vec<String> = w["word_exceptions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| text(&e["text"]).to_lowercase())
            .collect();
        for line in out.lines() {
            let mut l = line.to_lowercase();
            for e in &exc {
                l = l.replace(e.as_str(), " ");
            }
            for p in &phrases {
                if l.contains(p.as_str()) {
                    bail!("banned phrase {p:?} in {line:?}");
                }
            }
            for t in l
                .split(|c: char| !c.is_alphanumeric())
                .filter(|t| !t.is_empty())
            {
                if banned.iter().any(|b| b == t)
                    || prefixes.iter().any(|p| t.starts_with(p.as_str()))
                {
                    bail!("banned word {t:?} in {line:?}");
                }
            }
        }
        Ok(())
    }

    fn fs_key(&self, k: &str, v: &Value, params: &Value) -> R {
        let p = self.path(params["path"].as_str().unwrap());
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let t = String::from_utf8_lossy(&bytes).into_owned();
        match k {
            "contains" => {
                for n in strs(v) {
                    if !t.contains(&n) {
                        bail!("file lacks {n:?}: {t}");
                    }
                }
            }
            "not_contains" => {
                for n in strs(v) {
                    if t.contains(&n) {
                        bail!("file holds {n:?}");
                    }
                }
            }
            "matches" => {
                for n in strs(v) {
                    if n != r"\[withheld W-[0-9]{4,} #[0-9]+\]" || placeholders(&t).is_empty() {
                        bail!("file does not match {n}: {t}");
                    }
                }
            }
            "count_of" => {
                for c in v.as_array().unwrap() {
                    if c["pattern"] != r"\[withheld W-[0-9]{4,} #[0-9]+\]" {
                        bail!("unsupported pattern {}", c["pattern"]);
                    }
                    let n = placeholders(&t).len() as u64;
                    if Some(n) != c["n"].as_u64() {
                        bail!("{n} placeholders, expected {}: {t}", c["n"]);
                    }
                }
            }
            "distinct_placeholders" => {
                let mut ph = placeholders(&t);
                ph.sort();
                ph.dedup();
                if ph.len() as u64 != v.as_u64().unwrap() {
                    bail!("{} distinct placeholders: {t}", ph.len());
                }
            }
            "placeholder_holds_nothing" => {
                for ph in placeholders(&t) {
                    for n in strs(&self.last_plan_subject["text"])
                        .iter()
                        .chain(strs(&self.last_plan_subject["markers"]).iter())
                    {
                        if holds(ph.as_bytes(), n) {
                            bail!("a placeholder holds a piece of {n:?}");
                        }
                    }
                }
            }
            "mode" => {
                let m = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
                if format!("{m:04o}") != v.as_str().unwrap() {
                    bail!("mode {m:04o}");
                }
            }
            "equals_snapshot" => {
                let Some((b, m)) = self.snaps.get(v.as_str().unwrap()) else {
                    bail!("no snapshot {v}")
                };
                let now = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
                if &bytes != b || now != *m {
                    bail!("file differs from the snapshot (mode {now:04o} vs {m:04o}): {t:?}");
                }
            }
            "equals_template" => {
                let w = self.w.clone().unwrap_or_default();
                let mut rest = t.as_str();
                let parts: Vec<&str> = v.as_str().unwrap().split("<placeholder>").collect();
                for (i, lit) in parts.iter().enumerate() {
                    let Some(r) = rest.strip_prefix(lit) else {
                        bail!("template mismatch near {lit:?}: {t:?}")
                    };
                    rest = r;
                    if i + 1 < parts.len() {
                        let Some((n, id)) = placeholder_at(rest) else {
                            bail!("no placeholder where one is expected: {t:?}")
                        };
                        if id != w {
                            bail!("placeholder names {id}, not {w}");
                        }
                        rest = &rest[n..];
                    }
                }
                if !rest.is_empty() {
                    bail!("template leaves {rest:?}");
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn wdir(&self) -> R<PathBuf> {
        let v = self.vault_dir().ok_or("no vault directory")?;
        Ok(v.join(self.w.clone().unwrap_or_default()))
    }

    fn vault_key(&self, k: &str, v: &Value, _params: &Value) -> R {
        let vd = self.vault_dir().ok_or("no vault directory")?;
        let wd = self.wdir()?;
        let mut files = Vec::new();
        files_under(&wd, &mut files);
        let mode = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0)
        };
        match k {
            "dir_mode" => {
                for d in [&vd, &wd] {
                    if format!("{:04o}", mode(d)) != v.as_str().unwrap() {
                        bail!("{} has mode {:04o}", d.display(), mode(d));
                    }
                }
            }
            "file_mode" => {
                if files.is_empty() {
                    bail!("the vault holds no file for the withholding");
                }
                for f in &files {
                    if format!("{:04o}", mode(f)) != v.as_str().unwrap() {
                        bail!("{} has mode {:04o}", f.display(), mode(f));
                    }
                }
            }
            "outside_repository" => {
                if vd.starts_with(&self.root) == v.as_bool().unwrap() {
                    bail!(
                        "vault {} against root {}",
                        vd.display(),
                        self.root.display()
                    );
                }
            }
            "readable_by_same_user" => {
                if files.is_empty() || !files.iter().all(|f| std::fs::read(f).is_ok()) {
                    bail!("a vault file is not readable");
                }
            }
            "encrypted" => {
                let recs: Vec<&PathBuf> = files
                    .iter()
                    .filter(|f| f.extension().is_some_and(|e| e == "rec"))
                    .collect();
                if recs.is_empty() {
                    bail!("no .rec file");
                }
                let sealed = recs.iter().all(|f| {
                    std::fs::read(f).ok().and_then(|b| b.first().map(|h| h & 1)) == Some(1)
                });
                if sealed != v.as_bool().unwrap() {
                    bail!("sealed = {sealed}");
                }
            }
            "holds_subject" => {
                let subject = text(&self.last_plan_subject["text"]);
                let held = files
                    .iter()
                    .any(|f| std::fs::read(f).is_ok_and(|b| contains(&b, subject.as_bytes())));
                if held != v.as_bool().unwrap() {
                    bail!("a vault file in clear holds the subject: {held}");
                }
            }
            "has_original_for" => {
                let rec = wd.join("originals.rec");
                if std::fs::metadata(&rec).map_or(true, |m| m.len() == 0) {
                    bail!("no originals.rec");
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn disk_scan(&self, dirs: &[PathBuf], except: &[String], needles: &[String]) -> R {
        let mut files = Vec::new();
        for d in dirs {
            files_under(d, &mut files);
        }
        for f in files {
            let rel = f
                .strip_prefix(&self.root)
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if except.contains(&rel) {
                continue;
            }
            let Ok(mut b) = std::fs::read(&f) else {
                continue;
            };
            if f.file_name().is_some_and(|n| n == "entries.jsonl") {
                for r in self.receipts() {
                    b.extend_from_slice(r.to_string().as_bytes());
                }
            }
            for n in needles {
                if holds(&b, n) {
                    bail!("{} holds a piece of {n:?}", f.display());
                }
            }
        }
        Ok(())
    }

    fn disk_key(&self, k: &str, v: &Value, params: &Value, expect: &Map<String, Value>) -> R {
        let scope = params["scope"].as_str().unwrap();
        let dir = match scope {
            "repository" => vec![self.root.clone()],
            "vault" => vec![self.user_dir().join("vault")],
            _ => vec![self.root.join(".withsay/log")],
        };
        let receipts = self.receipts();
        match k {
            "holds_no_text" => {
                let except = strs(expect.get("except_paths").unwrap_or(&Value::Null));
                self.disk_scan(&dir, &except, &strs(v))?
            }
            "except_paths" => {}
            "file_absent_or_unchanged" => {
                // `ledger init` makes the journal directory; it must hold no file.
                let p = self.root.join(v.as_str().unwrap());
                let mut files = Vec::new();
                files_under(&p, &mut files);
                if p.is_file() || !files.is_empty() {
                    bail!("{v} was written: {files:?}");
                }
            }
            "declared_markers" => {
                let decl = receipts
                    .iter()
                    .find(|s| s["predicate"]["probe"]["observed"]["rule"] == "declared")
                    .ok_or("no declaration receipt")?;
                let ms = decl["predicate"]["probe"]["inputs"]["withholding"]["markers"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let want = v.as_array().unwrap();
                if ms.len() != want.len() {
                    bail!("{} markers declared, expected {}", ms.len(), want.len());
                }
                for (m, e) in ms.iter().zip(want) {
                    let hex = m["h"].as_str().unwrap_or("");
                    if hex.len() != 64 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                        bail!("h is not 64 hex characters: {hex:?}");
                    }
                    if m["words"] != e["words"] || m["chars"] != e["chars"] {
                        bail!("marker {m} against {e}");
                    }
                }
            }
            "signed_lacks_words" => {
                let mut ss = Vec::new();
                for r in &receipts {
                    walk_strings(r, &mut ss);
                }
                for w in strs(v) {
                    if ss
                        .iter()
                        .any(|s| s.to_lowercase().contains(&w.to_lowercase()))
                    {
                        bail!("a signed string holds {w:?}");
                    }
                }
            }
            "claim_types" => {
                let want = strs(v);
                for r in receipts
                    .iter()
                    .filter(|r| r["predicate"]["probe"]["kind"] == "subject.withholding")
                {
                    if !want.contains(&text(&r["predicate"]["claim"]["type"])) {
                        bail!("claim type {}", r["predicate"]["claim"]["type"]);
                    }
                }
            }
            "probe_kind" => {
                let n = receipts
                    .iter()
                    .filter(|r| {
                        r["predicate"]["claim"]["type"]
                            .as_str()
                            .is_some_and(|t| t.starts_with("subject."))
                    })
                    .count();
                let ok = receipts
                    .iter()
                    .filter(|r| {
                        r["predicate"]["claim"]["type"]
                            .as_str()
                            .is_some_and(|t| t.starts_with("subject."))
                    })
                    .all(|r| r["predicate"]["probe"]["kind"] == *v);
                if n == 0 || !ok {
                    bail!("probe kinds differ from {v}");
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}

/// The first `P-<8 hex>` (`hex`) or `W-<digits>` of a text.
fn find_id(s: &str, prefix: &str, min: usize, hex: bool) -> Option<String> {
    for (i, _) in s.match_indices(prefix) {
        if s[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let rest = &s[i + prefix.len()..];
        let n = rest
            .bytes()
            .take_while(|b| {
                if hex {
                    b.is_ascii_hexdigit()
                } else {
                    b.is_ascii_digit()
                }
            })
            .count();
        if n >= min && (!hex || n == min) {
            return Some(format!("{prefix}{}", &rest[..n]));
        }
    }
    None
}

fn list_match(want: &Value, got: &Value) -> Result<(), String> {
    let w = want.as_array().ok_or("expected a list")?;
    let g = got.as_array().cloned().unwrap_or_default();
    if w.is_empty() {
        return if g.is_empty() {
            Ok(())
        } else {
            Err("expected an empty list".into())
        };
    }
    if pm(want, &Value::Array(g)) {
        Ok(())
    } else {
        Err(format!("no match for {want}"))
    }
}

#[test]
fn corpus() {
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(format!("{SPEC}/cases.json")).unwrap())
            .unwrap();
    let wording: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{SPEC}/wording.json")).unwrap())
            .unwrap();
    let only = std::env::var("UNLEARN_CASE").ok();
    let (mut full, mut partial, mut failed, mut tolerated) =
        (0, Vec::new(), Vec::new(), Vec::new());
    for c in &cases {
        let id = c["id"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| !id.contains(o)) {
            continue;
        }
        let missed = c["tags"].as_array().unwrap().iter().any(|t| t == "missed");
        let mut run = Run::new(&wording);
        let mut stopped = None;
        let mut error = None;
        for (i, s) in c["steps"].as_array().unwrap().iter().enumerate() {
            match run.step(s) {
                Ok(None) => {}
                Ok(Some(why)) => {
                    stopped = Some(format!("step {i}: {why}"));
                    break;
                }
                Err(e) => {
                    error = Some(format!("step {i}: {e}"));
                    break;
                }
            }
        }
        match (error, stopped) {
            (Some(e), _) if missed => tolerated.push(format!("{id}: {e}")),
            (Some(e), _) => failed.push(format!("{id}: {e}")),
            (None, Some(w)) => partial.push(format!("{id}: stopped at {w}")),
            (None, None) => full += 1,
        }
    }
    eprintln!(
        "corpus: {full} cases ran to the end, {} stopped at a step the runner lacks, {} missed-tolerated, {} failed",
        partial.len(),
        tolerated.len(),
        failed.len()
    );
    for p in &partial {
        eprintln!("  partial {p}");
    }
    for p in &tolerated {
        eprintln!("  tolerated (missed) {p}");
    }
    for p in &failed {
        eprintln!("  FAILED {p}");
    }
    assert!(failed.is_empty(), "{} corpus cases failed", failed.len());
}
