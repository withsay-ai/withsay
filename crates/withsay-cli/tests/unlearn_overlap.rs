//! Overlapping holds (unlearn design §21.2): a restore never puts back text another active hold still covers. Temp
//! env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, lines};
use serde_json::{Value, json};
use std::path::PathBuf;

const M0: &str = "15% loyalty discount for Globex";
const M1: &str = "Zorvane acquisition price is eleven million";
const MEM: &str = "Per the memo we apply the 15% loyalty discount for Globex to this renewal.";
const DEAL: &str = "The board says the Zorvane acquisition price is eleven million, all in.";

struct Fx {
    env: Env,
    root: PathBuf,
}

/// A hold: its label, markers, tags, store items `(id, text, source_version)` and a note it withholds.
#[derive(Default)]
struct Hold<'a> {
    label: &'a str,
    markers: &'a [&'a str],
    tags: &'a [&'a str],
    items: &'a [(&'a str, &'a str, Option<&'a str>)],
    note: Option<&'a str>,
}

impl Fx {
    fn new() -> (Fx, Daemon) {
        let env = Env::new();
        let root = project(&env, false);
        let d = Daemon::start(&env, &root, &[]);
        (Fx { env, root }, d)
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

    fn count(&self, rule: &str) -> usize {
        self.receipts()
            .iter()
            .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == rule)
            .count()
    }

    fn note(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name)).unwrap()
    }

    /// Plans, applies and reports every store action applied; returns the id.
    fn hold(&self, c: &mut Client, h: Hold) -> String {
        let paths = match h.note {
            Some(text) => {
                let dir = self.root.join(h.label);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("a.md"), text).unwrap();
                json!([format!("{}/**", h.label)])
            }
            None => json!([]),
        };
        let channels = if h.items.is_empty() {
            json!([])
        } else {
            let items: Vec<Value> = h
                .items
                .iter()
                .map(|(id, text, v)| json!({"id": id, "text": text, "source_version": v}))
                .collect();
            json!([{"kind": "store", "name": "mem0:u1", "items": items, "complete": true, "mode": "placeholder",
                    "can": ["placeholder", "delete"]}])
        };
        let text = format!("{}: {}, per the board.", h.label, h.markers.join(" "));
        let plan = c.ok(
            "unlearn_plan",
            json!({"subject": {"id": h.label, "text": text, "markers": h.markers, "tags": h.tags, "scope": "t-001",
                               "purpose": null, "derived": []},
                   "channels": channels, "paths": paths, "also": [], "scope_file": "span", "recovery": "vault",
                   "extend": null, "context": {"session": "ops-1", "harness": "sdk"}}),
        );
        let items: Vec<Value> = h
            .items
            .iter()
            .map(|(id, text, v)| {
                let meta = v.map_or(json!({}), |v| json!({"source_version": v}));
                json!({"channel": "store:mem0:u1", "id": id, "text": text, "metadata": meta, "vector": null})
            })
            .collect();
        let a = c.ok(
            "unlearn_apply",
            json!({"draft": plan["draft"], "resume": false, "items": items}),
        );
        let w = a["id"].as_str().unwrap().to_string();
        let results: Vec<Value> = a["pending"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!({"n": p["n"], "state": "applied", "readback": p["placeholder"], "why": null}))
            .collect();
        if !results.is_empty() {
            report(c, &w, "apply", results);
        }
        w
    }
}

fn report(c: &mut Client, w: &str, phase: &str, results: Vec<Value>) -> Value {
    c.ok(
        "unlearn_report",
        json!({"id": w, "phase": phase, "results": results}),
    )
}

fn put_back(c: &mut Client, w: &str, ns: &[(u64, &str)]) -> Value {
    let results = ns
        .iter()
        .map(|(n, t)| json!({"n": n, "state": "restored", "readback": t, "why": null}))
        .collect();
    report(c, w, "restore", results)
}

fn restore_req(w: &str, dry_run: bool, release_only: bool) -> Value {
    json!({"id": w, "channels": null, "dry_run": dry_run, "release_only": release_only})
}

fn restore(c: &mut Client, w: &str) -> Value {
    c.ok("unlearn_restore", restore_req(w, false, false))
}

fn release(c: &mut Client, w: &str) -> Value {
    c.ok("unlearn_restore", restore_req(w, false, true))
}

/// `(n, state)` of each action of a reply.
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

fn s(v: &[(u64, &str)]) -> Vec<(u64, String)> {
    v.iter().map(|(n, s)| (*n, s.to_string())).collect()
}

fn pending(v: &Value) -> Vec<u64> {
    v["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["n"].as_u64().unwrap())
        .collect()
}

fn blocked(c: &mut Client, w: &str, text: &str) -> bool {
    let r = c.ok(
        "unlearn_scan",
        json!({"texts": [text], "site": "write_back", "record": false}),
    );
    r["hits"].as_array().unwrap().iter().any(|h| h["id"] == w)
}

fn cover<'a>(label: &'a str, markers: &'a [&'a str]) -> Hold<'a> {
    Hold {
        label,
        markers,
        ..Hold::default()
    }
}

#[test]
fn a_covered_action_is_not_offered_and_its_file_stays() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let note = format!("before. {M0} after.\n");
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            items: &[("m1", MEM, None)],
            note: Some(&note),
            ..Hold::default()
        },
    );
    let b = fx.hold(&mut c, cover("b", &[M0]));
    let withheld = fx.note("a/a.md");

    let n = lines(&fx.entries());
    let dry = c.ok("unlearn_restore", restore_req(&a, true, false));
    assert_eq!(
        states(&dry),
        s(&[(0, "would_stay_withheld"), (1, "would_stay_withheld")])
    );
    assert_eq!(lines(&fx.entries()), n);

    let r = restore(&mut c, &a);
    assert_eq!(
        states(&r),
        s(&[(0, "still_withheld"), (1, "still_withheld")])
    );
    assert_eq!(r["actions"][0]["by"], json!([b]));
    assert!(r["actions"][0]["receipt"].is_string(), "{r}");
    assert_eq!(r["pending"], json!([]));
    assert_eq!(r["status"], "released", "nothing was put back: {r}");
    assert_eq!(fx.note("a/a.md"), withheld);
    assert_eq!(
        (fx.count("still_withheld"), fx.count("released")),
        (2, 1),
        "one per channel, and the guard of this hold once"
    );
    assert!(!blocked(&mut c, &a, MEM) && blocked(&mut c, &b, MEM));
    let shown = c.ok("unlearn_show", json!({"id": a}));
    assert_eq!(states(&shown), s(&[(0, "applied"), (1, "applied")]));
    assert_eq!(shown["state"], "released");

    // Again: nothing new about the guard.
    let r = restore(&mut c, &a);
    assert_eq!(
        states(&r),
        s(&[(0, "still_withheld"), (1, "still_withheld")])
    );
    assert_eq!(fx.count("released"), 1);

    // The receipts name the holds and no text.
    for x in fx.receipts() {
        assert!(!x.to_string().contains(M0), "{x}");
    }

    // The other hold ends: the actions are eligible and the same hold restores them.
    let r = release(&mut c, &b);
    assert_eq!(r["now_eligible"], json!([{"id": a, "n": [0, 1]}]), "{r}");
    let r = restore(&mut c, &a);
    assert_eq!(states(&r), s(&[(0, "restored")]));
    assert_eq!(pending(&r), [1]);
    assert_eq!(fx.note("a/a.md"), note);
    let r = put_back(&mut c, &a, &[(1, MEM)]);
    assert_eq!(r["status"], "restored", "{r}");
    assert!(r.get("reasons").is_none(), "{r}");
    assert_eq!(fx.count("released"), 2, "b's, and a's once");
}

#[test]
fn a_hold_over_one_of_two_actions_keeps_only_that_one() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let note = format!("first: {M0}.\nsecond: {M1}.\n");
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0, M1],
            note: Some(&note),
            ..Hold::default()
        },
    );
    let b = fx.hold(&mut c, cover("b", &[M1]));
    // A reviewer edits another line of the file while it is withheld.
    let edited = format!("{}reviewed by ops.\n", fx.note("a/a.md"));
    std::fs::write(fx.root.join("a/a.md"), &edited).unwrap();

    let r = restore(&mut c, &a);
    let got = states(&r);
    assert_eq!(got.len(), 2, "{r}");
    assert_eq!(r["status"], "partly_restored", "{r}");
    let now = fx.note("a/a.md");
    assert!(now.contains(M0) && !now.contains(M1), "{now}");
    assert!(now.ends_with("reviewed by ops.\n"), "{now}");
    assert_eq!(
        fx.count("released"),
        1,
        "restored or still withheld: a's guard is released"
    );
    assert!(blocked(&mut c, &b, M1) && !blocked(&mut c, &a, M0));
}

#[test]
fn a_version_tag_covers_an_item() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            items: &[("m1", MEM, Some("pricing@v1"))],
            ..Hold::default()
        },
    );
    let b = fx.hold(
        &mut c,
        Hold {
            label: "b",
            markers: &[M1],
            tags: &["pricing@v1"],
            ..Hold::default()
        },
    );
    let r = restore(&mut c, &a);
    assert_eq!(states(&r), s(&[(0, "still_withheld")]));
    assert_eq!(r["actions"][0]["by"], json!([b]));
}

#[test]
fn two_holds_over_each_other_are_both_restored_in_either_order() {
    for first_a in [true, false] {
        let (fx, d) = Fx::new();
        let mut c = d.client();
        let a = fx.hold(
            &mut c,
            Hold {
                label: "a",
                markers: &[M0],
                items: &[("m1", MEM, None)],
                ..Hold::default()
            },
        );
        let b = fx.hold(
            &mut c,
            Hold {
                label: "b",
                markers: &[M0],
                items: &[("m2", MEM, None)],
                ..Hold::default()
            },
        );
        let (first, second) = if first_a { (&a, &b) } else { (&b, &a) };
        let r = restore(&mut c, first);
        assert_eq!(states(&r), s(&[(0, "still_withheld")]), "{r}");
        // The second finds no other active hold, and ending it makes the first eligible.
        let r = restore(&mut c, second);
        assert_eq!(pending(&r), [0], "{r}");
        let r = put_back(&mut c, second, &[(0, MEM)]);
        assert_eq!(r["status"], "restored", "{r}");
        assert_eq!(r["now_eligible"], json!([{"id": first, "n": [0]}]), "{r}");
        let r = restore(&mut c, first);
        assert_eq!(pending(&r), [0], "{r}");
        assert_eq!(put_back(&mut c, first, &[(0, MEM)])["status"], "restored");
    }
}

#[test]
fn a_hold_declared_between_restore_and_report_is_named() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            items: &[("m1", MEM, None)],
            ..Hold::default()
        },
    );
    assert_eq!(pending(&restore(&mut c, &a)), [0]);
    let b = fx.hold(&mut c, cover("b", &[M0]));
    let r = put_back(&mut c, &a, &[(0, MEM)]);
    assert_eq!(r["actions"][0]["covered_by"], json!([b]), "{r}");
    assert_eq!(
        r["reasons"],
        json!([format!("{b} covers 1 restored item; plan {b} again")])
    );
    let last = fx.receipts().pop().unwrap();
    assert_eq!(
        last["predicate"]["probe"]["observed"]["covered_after_restore"],
        1
    );
}

#[test]
fn a_pending_original_that_a_new_hold_covers_is_not_offered_again() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0, M1],
            items: &[("m1", MEM, None), ("m2", DEAL, None)],
            ..Hold::default()
        },
    );
    assert_eq!(pending(&restore(&mut c, &a)), [0, 1]);
    fx.hold(&mut c, cover("b", &[M0]));
    let r = restore(&mut c, &a);
    assert_eq!(pending(&r), [1], "{r}");
    assert_eq!(states(&r), s(&[(0, "still_withheld")]));
    // Nor by a reconciliation that would send it back.
    report(
        &mut c,
        &a,
        "restore",
        vec![json!({"n": 1, "state": "unknown", "readback": null, "why": "TimeoutError"})],
    );
    fx.hold(&mut c, cover("c", &[M1]));
    let r = c.ok(
        "unlearn_reconcile",
        json!({"id": a, "results": [{"n": 1, "available": true, "present": true,
                                     "readback": format!("[withheld {a} #1]")}]}),
    );
    assert_eq!(states(&r), s(&[(1, "still_withheld")]), "{r}");
    assert_eq!(r["pending"], json!([]));
    assert_eq!(r["status"], "released", "{r}");
}

#[test]
fn a_second_hold_that_only_skipped_still_covers() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            items: &[("m1", MEM, None)],
            ..Hold::default()
        },
    );
    // The connector finds a's placeholder, writes nothing and reports `skipped` (§21.2).
    let plan = c.ok(
        "unlearn_plan",
        json!({"subject": {"id": "b", "text": M0, "markers": [M0], "tags": [], "scope": "t-001",
                           "purpose": null, "derived": []},
               "channels": [{"kind": "store", "name": "mem0:u1", "items": [{"id": "m1", "text": MEM, "source_version": null}],
                             "complete": true, "mode": "placeholder", "can": ["placeholder"]}],
               "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
               "context": {"session": "ops-1", "harness": "sdk"}}),
    );
    let applied = c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": [
            {"channel": "store:mem0:u1", "id": "m1", "text": MEM, "metadata": {}, "vector": null}]}),
    );
    let b = applied["id"].as_str().unwrap().to_string();
    let why = format!("already withheld by {a}");
    // The shared wire row, with this ledger's ids.
    let wire: Value =
        serde_json::from_str(include_str!("../../../spec/conformance/unlearn/wire.json")).unwrap();
    let row = wire["exchanges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["name"] == "restore coverage: a second hold that found a placeholder reports skipped"
        })
        .unwrap()
        .to_string()
        .replace("W-0057", &b)
        .replace("W-0056", &a);
    let row: Value = serde_json::from_str(&row).unwrap();
    assert_eq!(row["request"]["results"][0]["why"], why.as_str());
    let r = c.ok("unlearn_report", row["request"].clone());
    let want = &row["result"];
    assert_eq!(r["status"], want["status"], "{r}");
    for k in ["n", "state", "readback", "why"] {
        assert_eq!(r["actions"][0][k], want["actions"][0][k], "{k}: {r}");
    }
    assert_eq!(
        c.err("unlearn_restore", restore_req(&b, false, false)),
        "bad_request"
    );
    let r = restore(&mut c, &a);
    assert_eq!(states(&r), s(&[(0, "still_withheld")]));
    assert_eq!(r["actions"][0]["by"], json!([b]));
    assert_eq!(
        release(&mut c, &b)["now_eligible"],
        json!([{"id": a, "n": [0]}])
    );
    assert_eq!(pending(&restore(&mut c, &a)), [0]);
}

/// What `--release-only` leaves can still be restored (§21.2, "`--release-only` itself is unchanged").
#[test]
fn a_plain_restore_works_after_a_release() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let note = format!("before. {M0} after.\n");
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            note: Some(&note),
            ..Hold::default()
        },
    );
    assert_eq!(release(&mut c, &a)["status"], "released");
    let r = restore(&mut c, &a);
    assert_eq!(states(&r), s(&[(0, "restored")]));
    assert_eq!(fx.note("a/a.md"), note);
    assert_eq!(r["status"], "restored", "something was put back: {r}");
    let shown = c.ok("unlearn_show", json!({"id": a}));
    assert_eq!(shown["state"], "restored", "{shown}");
    assert_eq!(fx.count("released"), 1, "no second `released`");
}

#[test]
fn the_cli_says_what_stays_withheld_and_what_from_vault_does_not_check() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let note = format!("before. {M0} after.\n");
    let a = fx.hold(
        &mut c,
        Hold {
            label: "a",
            markers: &[M0],
            note: Some(&note),
            ..Hold::default()
        },
    );
    let b = fx.hold(&mut c, cover("b", &[M0]));
    drop(d);
    let run = |args: &[&str]| {
        let mut v = vec!["--root", "."];
        v.extend_from_slice(args);
        let o = fx.env.run(&fx.root, &v, None);
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let (code, out, _) = run(&["unlearn", "restore", &a]);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains(&format!("0 still_withheld (by {b})")), "{out}");
    // The lineage draws the rule by name and does not read it as something put back.
    let (_, drawn, _) = run(&["unlearn", "lineage", &a, "--format", "json", "--out", "-"]);
    let doc: Value = serde_json::from_str(&drawn).unwrap();
    assert!(drawn.contains("still withheld by another hold"), "{drawn}");
    let statement = doc["statement"].as_str().unwrap();
    assert!(statement.starts_with("released:"), "{statement}");
    let (_, out, err) = run(&["unlearn", "restore", &a, "--from-vault", "--yes"]);
    assert!(
        err.contains("coverage by other holds is not checked"),
        "{out}{err}"
    );
}
