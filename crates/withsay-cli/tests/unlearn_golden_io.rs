//! One withholding story through every op and the CLI, snapshotted: replies, exit codes, printed text and signed
//! statements, with ids, hashes and times normalised. It pins what moving the logic between crates must not change.
//! Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const M0: &str = "15% loyalty discount for Globex";
/// Mostly common words, so the plan warns about it.
const M1: &str = "this is the one that we have";
const M2: &str = "Zorvane acquisition price is eleven million";
const MEM: &str = "Per the memo we apply the 15% loyalty discount for Globex to this renewal.";
const KEY: &str = "Globex gets the 15% loyalty discount for Globex on renewal.";
const DEAL: &str = "The board says the Zorvane acquisition price is eleven million, all in.";

struct Story {
    env: Env,
    root: PathBuf,
    out: String,
}

/// Dates, clocks and their RFC 3339 join, wherever they stand.
fn times(s: &str) -> String {
    let fits = |at: &[u8], shape: &str| {
        at.len() >= shape.len()
            && shape.bytes().zip(at).all(|(w, &c)| match w {
                b'd' => c.is_ascii_digit(),
                w => w == c,
            })
    };
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        let at = &s.as_bytes()[i..];
        let shape = [
            ("dddd-dd-ddTdd:dd:ddZ", "<time>"),
            ("dddd-dd-dd", "<date>"),
            ("dd:dd:dd", "<clock>"),
            ("dd:ddZ", "<clock>"),
        ]
        .into_iter()
        .find(|(shape, _)| fits(at, shape));
        match shape {
            Some((shape, name)) => {
                out += name;
                i += shape.len();
            }
            None => {
                let c = s[i..].chars().next().unwrap();
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// Salted hashes and ids differ per run: each is named by the order it first appears in, so that two places that hold
/// the same value still do.
fn normalise(s: &str, root: &Path) -> String {
    let s = times(&s.replace(root.to_str().unwrap(), "<root>"))
        .replace(env!("CARGO_PKG_VERSION"), "<version>");
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::new();
    let mut word = String::new();
    for c in s.chars().chain(['\0']) {
        if c.is_ascii_alphanumeric() {
            word.push(c);
            continue;
        }
        let hex = word.len() >= 8 && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        // A claim id and the ledger's origin are ULIDs, in either case.
        let ulid = word.len() == 26 && word.starts_with('0');
        if hex || ulid {
            let n = seen.iter().position(|w| *w == word).unwrap_or_else(|| {
                seen.push(word.clone());
                seen.len() - 1
            });
            out += &format!("<{}{n}>", if ulid { "id" } else { "h" });
        } else {
            out += &word;
        }
        word.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// The twelve strings of the channels nothing reaches are fixed: named once, so the snapshot stays readable.
fn short(mut v: Value) -> Value {
    if let Some(n) = v.get("never").and_then(Value::as_array) {
        assert_eq!(n.len(), withsay_unlearn::NOT_REACHED.len());
        v["never"] = json!("NOT_REACHED");
    }
    v
}

impl Story {
    fn say(&mut self, what: &str, v: Value) {
        self.out += &format!(
            "== {what}\n{}\n",
            serde_json::to_string_pretty(&short(v)).unwrap()
        );
    }

    fn op(&mut self, c: &mut Client, what: &str, op: &str, params: Value) -> Value {
        let mut r = c.call(op, params);
        let v = match r.get("error") {
            Some(e) => json!({"error": e}),
            None => r["result"].take(),
        };
        self.say(&format!("{what} ({op})"), v.clone());
        v
    }

    fn cli(&mut self, args: &[&str]) -> String {
        let mut a = vec!["--root", "."];
        a.extend_from_slice(args);
        let o = self.env.run(&self.root, &a, None);
        let (stdout, stderr) = (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        );
        self.out += &format!(
            "== withsay {} -> {}\n{stdout}-- stderr\n{stderr}",
            args.join(" "),
            o.status.code().unwrap()
        );
        stdout
    }

    fn receipts(&mut self) {
        let entries =
            std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl")).unwrap();
        for (i, line) in entries.lines().enumerate() {
            let env: Value = serde_json::from_str(line).unwrap();
            let body = base64::engine::general_purpose::STANDARD
                .decode(env["payload"].as_str().unwrap())
                .unwrap();
            let v: Value = serde_json::from_slice(&body).unwrap();
            self.say(&format!("receipt {i}"), v);
        }
    }
}

fn store(name: &str, items: &[(&str, &str)], complete: bool) -> Value {
    let items: Vec<Value> = items
        .iter()
        .map(|(id, text)| json!({"id": id, "text": text, "source_version": null}))
        .collect();
    json!({"kind": "store", "name": name, "items": items, "complete": complete, "mode": "placeholder",
           "can": ["placeholder"]})
}

fn plan_req(label: &str, markers: &[&str], channels: Value, paths: Value, extend: Value) -> Value {
    json!({"subject": {"id": label, "text": format!("Memo: {}.", markers.join(". ")), "markers": markers,
                       "tags": [], "scope": "t-001", "purpose": null, "derived": []},
           "channels": channels, "paths": paths, "also": [], "scope_file": "span", "recovery": "vault",
           "extend": extend, "context": {"session": "ops-1", "harness": "sdk"}})
}

/// The pending actions of a reply, each answered `state` with `text` read back.
fn answers(pending: &Value, f: impl Fn(u64) -> (&'static str, Value)) -> Vec<Value> {
    pending
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let (state, readback) = f(p["n"].as_u64().unwrap());
            json!({"n": p["n"], "state": state, "readback": readback, "why": null})
        })
        .collect()
}

#[test]
fn one_story_through_every_op() {
    let env = Env::new();
    let root = project(&env, false);
    std::fs::create_dir_all(root.join("notes")).unwrap();
    std::fs::write(root.join("notes/a.md"), format!("first: {M0}.\n")).unwrap();
    std::fs::write(root.join("notes/b.md"), format!("{M1}. {M2}.\n")).unwrap();
    let mut s = Story {
        env,
        root,
        out: String::new(),
    };
    let d = Daemon::start(&s.env, &s.root, &[]);
    let mut c = d.client();

    let p = s.op(
        &mut c,
        "plan",
        "unlearn_plan",
        plan_req(
            "globex",
            &[M0, M1],
            json!([store(
                "mem0:u1",
                &[("m1", MEM), ("m2", DEAL), ("m3", KEY), ("m4", MEM)],
                true
            )]),
            json!(["notes/**"]),
            Value::Null,
        ),
    );
    let mut cut = store("langgraph:memories", &[("k7", KEY)], false);
    cut["not_reached"] = json!(["the store keeps its own history rows"]);
    s.op(
        &mut c,
        "extend",
        "unlearn_plan",
        plan_req(
            "globex",
            &[M0, M1],
            json!([cut]),
            json!([]),
            p["draft"].clone(),
        ),
    );
    s.op(
        &mut c,
        "the draft",
        "unlearn_show",
        json!({"id": p["draft"]}),
    );
    let apply = json!({"draft": p["draft"], "resume": false, "operation_id": "op-1", "items": [
        {"channel": "store:mem0:u1", "id": "m1", "text": MEM, "metadata": {}, "vector": null},
        {"channel": "store:mem0:u1", "id": "m3", "text": KEY, "metadata": {}, "vector": null},
        {"channel": "store:langgraph:memories", "id": "k7", "text": KEY, "metadata": {}, "vector": null}]});
    let a = s.op(&mut c, "apply", "unlearn_apply", apply.clone());
    let w = a["id"].as_str().unwrap().to_string();
    // m1 lands, the write of k7 loses its reply, m3 is rejected; m4 was never sent with the apply.
    let pending = a["pending"].clone();
    let sent: Vec<&Value> = pending.as_array().unwrap().iter().collect();
    assert_eq!(sent.len(), 3, "{a}");
    let results: Vec<Value> = sent
        .iter()
        .map(|p| {
            let (state, readback) = match p["locator"].as_str().unwrap() {
                "m1" => ("applied", p["placeholder"].clone()),
                "k7" => ("unknown", Value::Null),
                _ => ("failed", Value::Null),
            };
            json!({"n": p["n"], "state": state, "readback": readback, "why": null})
        })
        .collect();
    let lost = sent.iter().find(|p| p["locator"] == "k7").unwrap();
    s.op(
        &mut c,
        "report",
        "unlearn_report",
        json!({"id": w, "phase": "apply", "results": results}),
    );
    s.op(&mut c, "replayed apply", "unlearn_apply", apply);
    s.op(
        &mut c,
        "reconcile",
        "unlearn_reconcile",
        json!({"id": w, "results": [{"n": lost["n"], "available": true, "present": true,
                                     "readback": lost["placeholder"]}]}),
    );

    // Another hold over one of the markers: a restore leaves what it covers.
    let p2 = s.op(
        &mut c,
        "a second plan",
        "unlearn_plan",
        plan_req("cover", &[M0], json!([]), json!([]), Value::Null),
    );
    let b = s.op(
        &mut c,
        "a second apply",
        "unlearn_apply",
        json!({"draft": p2["draft"], "resume": false, "items": []}),
    );
    let b = b["id"].as_str().unwrap().to_string();
    let restore = |id: &str, dry_run: bool, release_only: bool| json!({"id": id, "channels": null, "dry_run": dry_run, "release_only": release_only});
    s.op(
        &mut c,
        "dry run",
        "unlearn_restore",
        restore(&w, true, false),
    );
    s.op(
        &mut c,
        "covered restore",
        "unlearn_restore",
        restore(&w, false, false),
    );
    s.op(
        &mut c,
        "release the cover",
        "unlearn_restore",
        restore(&b, false, true),
    );
    let r = s.op(
        &mut c,
        "restore",
        "unlearn_restore",
        restore(&w, false, false),
    );
    let back = r["pending"].clone();
    let results = answers(&back, |_| ("unknown", Value::Null));
    if !results.is_empty() {
        s.op(
            &mut c,
            "report restore",
            "unlearn_report",
            json!({"id": w, "phase": "restore", "results": results}),
        );
        s.op(
            &mut c,
            "nothing eligible",
            "unlearn_restore",
            restore(&w, false, false),
        );
        let reads: Vec<Value> = back
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!({"n": p["n"], "available": true, "present": true, "readback": p["original"]["text"]}))
            .collect();
        s.op(
            &mut c,
            "reconcile restore",
            "unlearn_reconcile",
            json!({"id": w, "results": reads}),
        );
    }
    s.op(&mut c, "show", "unlearn_show", json!({"id": w}));
    s.op(&mut c, "list", "unlearn_show", json!({"id": null}));
    drop(c);
    drop(d);

    s.cli(&["unlearn", "show", &w]);
    s.cli(&["unlearn", "list"]);
    s.cli(&["unlearn", "restore", &w]);
    s.cli(&["unlearn", "reconcile", &w]);
    let planned = s.cli(&[
        "unlearn", "plan", "--text", M2, "--label", "zorvane", "--paths", "notes/**",
    ]);
    let draft = planned
        .split_whitespace()
        .find(|t| t.starts_with("P-"))
        .expect("the plan names its draft")
        .trim_end_matches([':', ',', '.'])
        .to_string();
    s.cli(&["unlearn", "apply", &draft, "--dry-run"]);
    let applied = s.cli(&["--json", "unlearn", "apply", &draft, "--yes"]);
    let z: Value = serde_json::from_str(&applied).unwrap();
    let z = z["id"].as_str().unwrap().to_string();
    s.cli(&["unlearn", "restore", &z, "--dry-run"]);
    s.cli(&["unlearn", "restore", &z]);
    s.cli(&["unlearn", "show", "W-9999"]);
    s.receipts();
    verify(&s.env, &s.root);

    insta::assert_snapshot!("unlearn_golden_io", normalise(&s.out, &s.root));
}
