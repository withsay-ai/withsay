//! Uncertain outcomes and reconciliation (unlearn design §21.1): the `unknown` action state, `unlearn_reconcile`, and
//! a replayed apply. The `reconcile:` and `restore coverage:` rows of the shared wire fixture run against the daemon.
//! Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, lines};
use serde_json::{Value, json};
use std::path::PathBuf;

const M0: &str = "15% loyalty discount for Globex";
const SUBJECT: &str =
    "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year.";
const MEM: &str = "Per the memo we apply the 15% loyalty discount for Globex to this renewal.";
const LG: &str = "Globex gets the 15% loyalty discount for Globex on renewal.";
const GR: &str = "Renewals: the 15% loyalty discount for Globex is on file.";
const OTHER: &str = "Someone edited this note after the plan.";
const WHY: &str = "TimeoutError: the store did not reply";

/// A store item: channel name, id, text, and whether the channel deletes.
type Item = (&'static str, &'static str, &'static str, bool);
const TWO: [Item; 2] = [
    ("mem0:u1", "m1", MEM, false),
    ("langgraph:memories", "k7", LG, false),
];

struct Fx {
    env: Env,
    root: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let env = Env::new();
        let root = project(&env, false);
        Fx { env, root }
    }

    fn note(&self) -> String {
        std::fs::read_to_string(self.root.join("notes/acme.md")).unwrap_or_default()
    }

    fn entries(&self) -> PathBuf {
        self.root.join(".withsay/log/entries.jsonl")
    }

    fn receipts(&self) -> Vec<Value> {
        std::fs::read_to_string(self.entries())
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

    fn rules(&self) -> Vec<String> {
        self.receipts()
            .iter()
            .filter_map(|s| s["predicate"]["probe"]["observed"]["rule"].as_str())
            .map(String::from)
            .collect()
    }

    /// Plans a hold over `items` (and over `notes/acme.md` when `file`); returns the apply request.
    fn prepare(&self, c: &mut Client, items: &[Item], file: bool) -> Value {
        if file {
            let p = self.root.join("notes/acme.md");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("before. {M0} after.\n")).unwrap();
        }
        let mut channels: Vec<Value> = Vec::new();
        for (ch, id, text, delete) in items {
            let item = json!({"id": id, "text": text, "source_version": null});
            match channels.iter_mut().find(|c| c["name"] == *ch) {
                Some(c) => c["items"].as_array_mut().unwrap().push(item),
                None => channels.push(json!({
                    "kind": "store", "name": ch, "items": [item], "complete": true,
                    "mode": if *delete { "delete" } else { "placeholder" }, "can": ["placeholder", "delete"],
                })),
            }
        }
        let paths = if file { json!(["notes/**"]) } else { json!([]) };
        let plan = c.ok(
            "unlearn_plan",
            json!({"subject": {"id": "globex-pricing", "text": SUBJECT, "markers": [M0], "tags": [],
                               "scope": "t-001", "purpose": null, "derived": []},
                   "channels": channels, "paths": paths, "also": [], "scope_file": "span", "recovery": "vault",
                   "extend": null, "context": {"session": "ops-1", "harness": "sdk"}}),
        );
        let applied: Vec<Value> = items
            .iter()
            .map(|(ch, id, text, _)| {
                json!({"channel": format!("store:{ch}"), "id": id, "text": text, "metadata": {}, "vector": null})
            })
            .collect();
        json!({"draft": plan["draft"], "resume": false, "items": applied,
               "expected_plan_sha256": plan["plan_sha256"], "operation_id": "renewal-2026-12-13-a"})
    }

    /// An applied hold whose store actions are still pending; returns its id.
    fn hold(&self, c: &mut Client, items: &[Item], file: bool) -> String {
        let req = self.prepare(c, items, file);
        c.ok("unlearn_apply", req)["id"].as_str().unwrap().into()
    }
}

fn ph(w: &str, n: u32) -> String {
    format!("[withheld {w} #{n}]")
}

fn unknown(c: &mut Client, w: &str, phase: &str, ns: &[u32]) -> Value {
    let results: Vec<Value> = ns
        .iter()
        .map(|n| json!({"n": n, "state": "unknown", "readback": null, "why": WHY}))
        .collect();
    c.ok(
        "unlearn_report",
        json!({"id": w, "phase": phase, "results": results}),
    )
}

fn applied(c: &mut Client, w: &str, ns: &[u32]) -> Value {
    let results: Vec<Value> = ns
        .iter()
        .map(|n| json!({"n": n, "state": "applied", "readback": ph(w, *n), "why": null}))
        .collect();
    c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "apply", "results": results}),
    )
}

/// A read-back: `None` is "not there".
fn read(n: u32, text: Option<&str>) -> Value {
    json!({"n": n, "available": true, "present": text.is_some(), "readback": text})
}

fn unreadable(n: u32) -> Value {
    json!({"n": n, "available": false, "present": false, "readback": null})
}

fn reconcile(c: &mut Client, w: &str, results: &[Value]) -> Value {
    c.ok("unlearn_reconcile", json!({"id": w, "results": results}))
}

fn declare(c: &mut Client, w: &str, map: Value) -> Value {
    c.ok(
        "unlearn_reconcile",
        json!({"id": w, "results": [], "declare": map,
               "declared_by": {"operator": "ops-lead", "note": "checked in the store console"}}),
    )
}

fn restore(c: &mut Client, w: &str) -> Value {
    c.call(
        "unlearn_restore",
        json!({"id": w, "channels": null, "dry_run": false, "release_only": false}),
    )
}

fn show(c: &mut Client, w: &str) -> Value {
    c.ok("unlearn_show", json!({"id": w}))
}

fn states(v: &Value) -> Vec<(u64, String)> {
    v["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["n"].as_u64().unwrap(),
                a["state"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn decisions(v: &Value) -> Vec<(u64, String)> {
    v["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["n"].as_u64().unwrap(),
                a["decision"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn s(v: &[(u64, &str)]) -> Vec<(u64, String)> {
    v.iter().map(|(n, s)| (*n, s.to_string())).collect()
}

fn blocked(c: &mut Client, w: &str) -> bool {
    let r = c.ok(
        "unlearn_scan",
        json!({"texts": [MEM], "site": "write_back", "record": false}),
    );
    r["hits"].as_array().unwrap().iter().any(|h| h["id"] == w)
}

// ------------------------------------------------------------------------------------------------ the table of §21.1

#[test]
fn an_apply_phase_read_back_settles_sends_again_or_stays_unknown() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let items: [Item; 5] = [
        ("mem0:u1", "m1", MEM, false),
        ("langgraph:memories", "k7", LG, false),
        ("graphiti:g1", "e1", GR, false),
        ("mem0:u2", "m2", MEM, false),
        ("langgraph:notes", "k8", LG, true),
    ];
    let w = fx.hold(&mut c, &items, false);
    let r = unknown(&mut c, &w, "apply", &[0, 1, 2, 3, 4]);
    assert_eq!(r["status"], "partly_applied", "{r}");
    assert_eq!(r["unresolved"], json!([0, 1, 2, 3, 4]));
    assert_eq!(
        fx.rules()
            .iter()
            .filter(|r| *r == "outcome_unknown")
            .count(),
        5,
        "one receipt per channel: {:?}",
        fx.rules()
    );
    assert!(blocked(&mut c, &w), "an unknown action keeps the guard");

    let r = reconcile(
        &mut c,
        &w,
        &[
            read(0, Some(&ph(&w, 0))),
            read(1, Some(LG)),
            read(2, Some(OTHER)),
            unreadable(3),
            read(4, None),
        ],
    );
    assert_eq!(
        states(&r),
        s(&[
            (0, "applied"),
            (1, "intent"),
            (2, "skipped"),
            (3, "unknown"),
            (4, "applied")
        ])
    );
    assert_eq!(
        decisions(&r),
        s(&[
            (0, "settled"),
            (1, "pending"),
            (2, "settled"),
            (3, "unknown"),
            (4, "settled")
        ])
    );
    assert_eq!(r["pending"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["pending"][0]["n"], 1);
    assert_eq!(r["unresolved"], json!([3]));
    for n in [1, 3] {
        assert_eq!(r["actions"][n]["receipt"], Value::Null, "{r}");
    }
    let signed: Vec<&str> = r["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["rule"].as_str().unwrap())
        .collect();
    assert_eq!(
        signed,
        ["applied_reconciled", "skipped", "applied_reconciled"]
    );
    assert!(
        !fx.receipts()
            .iter()
            .any(|x| x.to_string().contains(OTHER) || x.to_string().contains(M0)),
        "a read-back is hashed, never stored"
    );
    // A non-delete item that is absent stays unknown too.
    let r = reconcile(&mut c, &w, &[read(3, None)]);
    assert_eq!(states(&r), s(&[(3, "unknown")]));
    assert_eq!(r["receipts"], json!([]));
}

#[test]
fn a_restore_phase_read_back_settles_sends_again_or_stays_unknown() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let items: [Item; 5] = [
        ("mem0:u1", "m1", MEM, false),
        ("langgraph:memories", "k7", LG, false),
        ("graphiti:g1", "e1", GR, false),
        ("mem0:u2", "m2", MEM, false),
        ("langgraph:notes", "k8", LG, true),
    ];
    let w = fx.hold(&mut c, &items, false);
    applied(&mut c, &w, &[0, 1, 2, 3, 4]);
    let r = restore(&mut c, &w);
    assert_eq!(r["result"]["pending"].as_array().unwrap().len(), 5, "{r}");
    let r = unknown(&mut c, &w, "restore", &[0, 1, 2, 3, 4]);
    assert_eq!(r["status"], "partly_restored", "{r}");
    assert_eq!(r["unresolved"], json!([0, 1, 2, 3, 4]));
    assert_eq!(
        fx.rules()
            .iter()
            .filter(|r| *r == "restore_unknown")
            .count(),
        5
    );

    let e = restore(&mut c, &w);
    assert_eq!(
        e["error"],
        json!({"code": "invalid_state",
               "message": format!("{w}: 5 actions have an unknown outcome; reconcile them first")})
    );
    let r = reconcile(
        &mut c,
        &w,
        &[
            read(0, Some(MEM)),
            read(1, Some(&ph(&w, 1))),
            read(2, Some(OTHER)),
            read(3, None),
            read(4, None),
        ],
    );
    assert_eq!(
        states(&r),
        s(&[
            (0, "restored"),
            (1, "applied"),
            (2, "not_restored"),
            (3, "unknown"),
            (4, "applied")
        ])
    );
    assert_eq!(
        decisions(&r),
        s(&[
            (0, "settled"),
            (1, "pending"),
            (2, "settled"),
            (3, "unknown"),
            (4, "pending")
        ])
    );
    let pending = r["pending"].as_array().unwrap();
    assert_eq!(pending.len(), 2, "{r}");
    assert_eq!(pending[0]["original"]["text"], LG);
    assert_eq!(pending[1]["act"], "delete");
    assert_eq!(pending[1]["original"]["text"], LG);
    assert!(blocked(&mut c, &w));
    // What was sent back is pending a restore report again.
    let r = c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "restore", "results": [
            {"n": 1, "state": "restored", "readback": LG, "why": null},
            {"n": 4, "state": "restored", "readback": LG, "why": null}]}),
    );
    assert_eq!(r["unresolved"], json!([3]));
}

#[test]
fn a_replayed_reconcile_signs_nothing() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.hold(&mut c, &TWO, false);
    unknown(&mut c, &w, "apply", &[0, 1]);
    let results = [read(0, Some(&ph(&w, 0))), read(1, Some(LG))];
    let first = reconcile(&mut c, &w, &results);
    assert!(first.get("replayed").is_none(), "{first}");
    let n = lines(&fx.entries());
    let again = reconcile(&mut c, &w, &results);
    assert_eq!(again["replayed"], true, "{again}");
    assert_eq!(again["receipts"], json!([]));
    assert_eq!(
        again["actions"][0]["receipt"],
        first["actions"][0]["receipt"]
    );
    assert_eq!(again["pending"], first["pending"]);
    assert_eq!(lines(&fx.entries()), n);
    // A result that would have settled it another way is not a replay.
    assert_eq!(
        c.err(
            "unlearn_reconcile",
            json!({"id": w, "results": [read(0, Some(OTHER))]})
        ),
        "bad_request"
    );
}

#[test]
fn an_operator_declares_what_no_read_back_can_settle() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.hold(&mut c, &TWO, false);
    unknown(&mut c, &w, "apply", &[0, 1]);
    let refused = [
        json!({"id": w, "results": [], "declare": {"0": "applied"}}),
        json!({"id": w, "results": [], "declare": {"0": "restored"},
               "declared_by": {"operator": "ops-lead", "note": ""}}),
        json!({"id": w, "results": [], "declare": {"0": "applied"},
               "declared_by": {"operator": "", "note": ""}}),
        json!({"id": w, "results": [read(0, Some(&ph(&w, 0)))], "declare": {"0": "applied"},
               "declared_by": {"operator": "ops-lead", "note": ""}}),
        json!({"id": w, "results": [read(7, None)]}),
        json!({"id": w, "results": [read(0, None), read(0, None)]}),
    ];
    let n = lines(&fx.entries());
    for p in refused {
        assert_eq!(c.err("unlearn_reconcile", p.clone()), "bad_request", "{p}");
    }
    assert_eq!(lines(&fx.entries()), n, "a refused request signs nothing");

    let r = declare(&mut c, &w, json!({"0": "not_applied", "1": "applied"}));
    assert_eq!(states(&r), s(&[(0, "failed"), (1, "applied")]));
    assert_eq!(decisions(&r), s(&[(0, "declared"), (1, "declared")]));
    let signed = fx.receipts().pop().unwrap()["predicate"].clone();
    assert_eq!(signed["probe"]["observed"]["rule"], "reconciled_declared");
    assert_eq!(
        signed["probe"]["observed"]["declared"],
        "by the operator; not observed"
    );
    assert_eq!(
        signed["probe"]["inputs"]["declared_by"]["operator"],
        "ops-lead"
    );
    assert_eq!(signed["verdict"], "UNVERIFIABLE");
    let n = lines(&fx.entries());
    let again = declare(&mut c, &w, json!({"0": "not_applied", "1": "applied"}));
    assert_eq!(again["replayed"], true, "{again}");
    assert_eq!(lines(&fx.entries()), n);

    // The restore phase takes its own words.
    restore(&mut c, &w);
    unknown(&mut c, &w, "restore", &[1]);
    assert_eq!(
        c.err(
            "unlearn_reconcile",
            json!({"id": w, "results": [], "declare": {"1": "applied"},
                   "declared_by": {"operator": "ops-lead", "note": ""}})
        ),
        "bad_request"
    );
    let r = declare(&mut c, &w, json!({"1": "restored"}));
    assert_eq!(states(&r), s(&[(1, "restored")]));
    assert_eq!(fx.rules().last().unwrap(), "restore_declared");
    // Nothing is held: the guard is released.
    assert!(!blocked(&mut c, &w));
}

#[test]
fn a_replayed_apply_lists_what_is_pending_and_unresolved() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let req = fx.prepare(&mut c, &TWO, true);
    let w = c.ok("unlearn_apply", req.clone())["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Nothing was reported: the declaration and the intent are already in the ledger and the vault (§21.1).
    assert_eq!(fx.rules()[0], "declared");
    assert_eq!(
        states(&show(&mut c, &w)),
        s(&[(0, "applied"), (1, "intent"), (2, "intent")])
    );

    unknown(&mut c, &w, "apply", &[1]);
    let n = lines(&fx.entries());
    let r = c.ok("unlearn_apply", req.clone());
    assert_eq!(r["replayed"], true, "{r}");
    assert_eq!(r["status"], "partly_applied");
    assert_eq!(
        states(&r),
        s(&[(0, "applied"), (1, "unknown"), (2, "intent")])
    );
    assert!(r["actions"][0]["receipt"].is_string() && r["actions"][1]["receipt"].is_string());
    assert_eq!(r["pending"].as_array().unwrap().len(), 1);
    assert_eq!(r["pending"][0]["n"], 2);
    assert_eq!(r["unresolved"], json!([1]));
    assert_eq!(lines(&fx.entries()), n);

    // A fully successful apply replays as applied with nothing pending (§21.5, row 3).
    reconcile(&mut c, &w, &[read(1, Some(&ph(&w, 1)))]);
    applied(&mut c, &w, &[2]);
    let r = c.ok("unlearn_apply", req);
    assert_eq!(r["status"], "applied", "{r}");
    assert_eq!(r["pending"], json!([]));
    assert_eq!(
        states(&r),
        s(&[(0, "applied"), (1, "applied"), (2, "applied")])
    );
    assert!(r.get("unresolved").is_none(), "{r}");
}

#[test]
fn an_interrupted_dispatch_is_finished_after_a_restart() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let (req, w) = {
        let mut c = d.client();
        let req = fx.prepare(&mut c, &TWO, false);
        let w = c.ok("unlearn_apply", req.clone())["id"]
            .as_str()
            .unwrap()
            .to_string();
        (req, w)
    };
    // Killed before the caller dispatched anything.
    drop(d);
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let r = c.ok("unlearn_apply", req.clone());
    assert_eq!(r["pending"].as_array().unwrap().len(), 2, "{r}");
    // The connector wrote the placeholders and the daemon died before the report: still pending.
    drop(d);
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let r = c.ok("unlearn_apply", req.clone());
    assert_eq!(r["pending"].as_array().unwrap().len(), 2, "{r}");
    unknown(&mut c, &w, "apply", &[0, 1]);
    // Killed after the report was saved.
    drop(d);
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    assert_eq!(show(&mut c, &w)["unresolved"], json!([0, 1]));
    let r = c.ok("unlearn_apply", req);
    assert_eq!(r["pending"], json!([]));
    assert_eq!(r["unresolved"], json!([0, 1]));
    let r = reconcile(
        &mut c,
        &w,
        &[read(0, Some(&ph(&w, 0))), read(1, Some(&ph(&w, 1)))],
    );
    assert_eq!(r["status"], "applied", "{r}");
    assert_eq!(r["unresolved"], json!([]));
}

#[test]
fn the_cli_declares_and_exits_three_while_something_is_unresolved() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.hold(&mut c, &TWO, false);
    unknown(&mut c, &w, "apply", &[0, 1]);
    drop(d);
    let run = |args: &[&str]| {
        let mut a = vec!["--root", ".", "unlearn", "reconcile", &w];
        a.extend_from_slice(args);
        let o = fx.env.run(&fx.root, &a, None);
        let text =
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
        (o.status.code().unwrap(), text)
    };
    let (code, text) = run(&[]);
    assert_eq!(code, 3, "{text}");
    let (code, text) = run(&["--declare", "0=applied"]);
    assert_eq!(code, 64, "a declaration names who makes it: {text}");
    // The new rules are drawn by name, not as unrecognised ones.
    let o = fx.env.run(
        &fx.root,
        &[
            "--root", ".", "unlearn", "lineage", &w, "--format", "dot", "--out", "-",
        ],
        None,
    );
    let drawn = String::from_utf8_lossy(&o.stdout);
    assert!(drawn.contains("outcome unknown"), "{drawn}");
    let by = ["--operator", "ops-lead", "--note", "seen in the console"];
    let (code, text) = run(&[["--declare", "0=applied"].as_slice(), &by].concat());
    assert_eq!(code, 3, "{text}");
    let (code, text) = run(&[["--declare", "1=not-applied"].as_slice(), &by].concat());
    assert_eq!(code, 0, "{text}");
    assert!(text.starts_with("Withsay changes no model."), "{text}");
}

// ------------------------------------------------------------------------------------------------ the shared wire rows

/// Every member of `want` is in `got` with that value; `<computed>` stands for any value, and a receipt's `index` is
/// an example, as are the channels a plan did not reach.
fn like(want: &Value, got: &Value, at: &str) {
    match want {
        Value::String(s) if s == "<computed>" => assert!(!got.is_null(), "{at}: missing"),
        Value::Object(m) => {
            for (k, v) in m {
                if k == "index" || k == "not_reached" {
                    continue;
                }
                like(v, &got[k], &format!("{at}.{k}"));
            }
            for k in ["unresolved", "covered_by", "reasons", "replayed"] {
                if m.contains_key("status") && !m.contains_key(k) && k != "replayed" {
                    assert!(got.get(k).is_none(), "{at}.{k}: {got}");
                }
            }
        }
        Value::Array(a) => {
            let g = got.as_array().unwrap_or_else(|| panic!("{at}: {got}"));
            assert_eq!(a.len(), g.len(), "{at}: {got}");
            for (i, v) in a.iter().enumerate() {
                like(v, &g[i], &format!("{at}[{i}]"));
            }
        }
        _ => assert_eq!(want, got, "{at}"),
    }
}

fn wire(name: &str) -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/unlearn/wire.json"
    );
    let wire: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    wire["exchanges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["name"] == format!("reconcile: {name}")
                || e["name"] == format!("restore coverage: {name}")
        })
        .unwrap_or_else(|| panic!("no wire row {name}"))
        .clone()
}

/// Sends the row's request (the fixture's `id` and placeholders renamed to this ledger's) and compares the reply.
fn row(c: &mut Client, name: &str, id: &str, mine: &str, rename: &[(&str, &str)]) -> Value {
    let e = wire(name);
    let fix = |v: &Value| {
        let mut t = v.to_string().replace(id, mine);
        for (from, to) in rename {
            t = t.replace(from, to);
        }
        serde_json::from_str::<Value>(&t).unwrap()
    };
    let mut req = fix(&e["request"]);
    // The digest is this plan's.
    if req["expected_plan_sha256"] == "<computed>" {
        req.as_object_mut().unwrap().remove("expected_plan_sha256");
    }
    let got = c.call(e["op"].as_str().unwrap(), req);
    let want = fix(&e["result"]);
    if let Some(err) = want.get("error") {
        assert_eq!(&got["error"], err, "{name}");
        return got;
    }
    assert_eq!(got["ok"], true, "{name}: {got}");
    like(&want, &got["result"], name);
    got["result"].clone()
}

#[test]
fn the_daemon_answers_the_reconcile_rows_of_the_wire_fixture() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let mut req = fx.prepare(&mut c, &TWO, true);
    req.as_object_mut().unwrap().remove("expected_plan_sha256");
    let w = c.ok("unlearn_apply", req.clone())["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = "W-0050";
    let name = "two store writes lost their reply and are reported unknown";
    row(&mut c, name, id, &w, &[]);
    // The replay names this ledger's draft.
    let draft = req["draft"].as_str().unwrap();
    let e = wire("a replayed apply lists every action with its state, and what is unresolved");
    let got = c.ok("unlearn_apply", req.clone());
    let mut want = e["result"].clone();
    want["id"] = json!(w);
    want["mode"] = json!("local");
    like(&want, &got, &format!("replay of {draft}"));
    let mut shown = wire("show lists the unresolved actions")["result"].clone();
    shown["id"] = json!(w);
    shown["draft"] = json!(draft);
    shown["last_verify"] = Value::Null;
    like(&shown, &show(&mut c, &w), "show");
    for name in [
        "the placeholder settles one apply, the original sends the other again",
        "the action sent again is reported",
        "the same result for a settled action signs nothing",
    ] {
        row(&mut c, name, id, &w, &[]);
    }
    // The two rows of the restore phase, with the error between them.
    for name in [
        "restore of the settled withholding",
        "both restore writes lost their reply",
        "restore with only unknown actions is invalid_state",
        "the original settles one restore, the placeholder sends the other again",
        "the restore sent again is reported",
    ] {
        row(&mut c, name, id, &w, &[]);
    }
    assert_eq!(fx.note(), format!("before. {M0} after.\n"));
}

#[test]
fn the_daemon_answers_the_delete_and_declare_rows_of_the_wire_fixture() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let items: [Item; 3] = [
        ("mem0:u1", "m1", MEM, false),
        ("langgraph:memories", "k7", LG, true),
        ("langgraph:memories", "k9", GR, true),
    ];
    let mut req = fx.prepare(&mut c, &items, true);
    req.as_object_mut().unwrap().remove("expected_plan_sha256");
    let w = c.ok("unlearn_apply", req)["id"]
        .as_str()
        .unwrap()
        .to_string();
    for name in [
        "three actions reported unknown, one of them a delete",
        "another text is skipped, a deleted item is applied, no read-back stays unknown",
        "an operator declares not applied, stored as failed",
    ] {
        row(&mut c, name, "W-0051", &w, &[]);
    }
}

#[test]
fn the_daemon_answers_the_restore_phase_reconcile_rows() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let items: [Item; 3] = [
        ("mem0:u1", "m1", MEM, false),
        ("langgraph:memories", "k7", LG, true),
        ("graphiti:g1", "e1", GR, false),
    ];
    let w = fx.hold(&mut c, &items, true);
    applied(&mut c, &w, &[1, 2, 3]);
    restore(&mut c, &w);
    for name in [
        "three restores reported unknown, one of them of a deleted item",
        "another text is not restored, a deleted item still absent is pending, an absent item stays unknown",
    ] {
        row(&mut c, name, "W-0052", &w, &[]);
    }
    let graphiti = [("store:langgraph:memories", "store:graphiti:g1")];
    row(
        &mut c,
        "an operator declares a restore",
        "W-0052",
        &w,
        &graphiti,
    );
}

/// A hold with no action of its own: its marker is all it covers.
fn marker_only(c: &mut Client, label: &str, marker: &str) -> String {
    let plan = c.ok(
        "unlearn_plan",
        json!({"subject": {"id": label, "text": marker, "markers": [marker], "tags": [], "scope": "t-001",
                           "purpose": null, "derived": []},
               "channels": [], "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
               "context": {"session": "ops-1", "harness": "sdk"}}),
    );
    c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": []}),
    )["id"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn the_daemon_answers_the_restore_coverage_rows() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let a = fx.hold(&mut c, &TWO, true);
    applied(&mut c, &a, &[1, 2]);
    let b = marker_only(&mut c, "b", "Per the memo we apply");
    for name in [
        "a dry run says what would stay withheld",
        "an item another active hold covers is not offered to the connector",
        "the report of what was offered",
    ] {
        row(&mut c, name, "W-0053", &a, &[("W-0054", &b)]);
    }
    let name = "releasing the covering hold makes the action eligible";
    row(&mut c, name, "W-0054", &b, &[("W-0053", &a)]);
    row(
        &mut c,
        "restoring again offers what is no longer covered",
        "W-0053",
        &a,
        &[],
    );
    let cov = marker_only(&mut c, "c", "Per the memo we apply");
    row(
        &mut c,
        "a hold declared before the report is named as covering the restored item",
        "W-0053",
        &a,
        &[("W-0055", &cov)],
    );
    // The fixture's action number is an example: this hold's only action is 0.
    let mut req = fx.prepare(&mut c, &TWO[..1], false);
    req.as_object_mut().unwrap().remove("operation_id");
    let last = c.ok("unlearn_apply", req)["id"]
        .as_str()
        .unwrap()
        .to_string();
    applied(&mut c, &last, &[0]);
    row(
        &mut c,
        "a restore that puts nothing back answers released",
        "W-0056",
        &last,
        &[("W-0055", &cov), ("\"n\":1", "\"n\":0")],
    );
}
