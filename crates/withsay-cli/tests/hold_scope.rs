//! Hold scope (unlearn design §21.3): a hold declared with a `guard_scope` is met by a scan that names that scope and
//! by a scan that names none. Declared by the host, not authenticated. Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, lines, stdout};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const MARKER: &str = "15% loyalty discount for Globex";
const MEM: &str = "Per the memo we apply the 15% loyalty discount for Globex to this renewal.";
/// Distinctive, so that a search of every file cannot match anything else.
const A: &str = "tenant-zq7-alpha";
const B: &str = "tenant-zq7-bravo";

struct Fx {
    env: Env,
    root: PathBuf,
}

fn start() -> (Fx, Daemon) {
    let env = Env::new();
    let root = project(&env, false);
    let d = Daemon::start(&env, &root, &[]);
    (Fx { env, root }, d)
}

/// The plan request of a hold over one store item, the same for every scope but for `guard_scope`.
fn request(scope: Option<&str>) -> Value {
    let mut subject = json!({"id": "globex-pricing", "text": MEM, "markers": [MARKER], "tags": ["v-1"],
                             "scope": "t-001", "purpose": null, "derived": []});
    if let Some(s) = scope {
        subject["guard_scope"] = json!(s);
    }
    json!({"subject": subject,
           "channels": [{"kind": "store", "name": "mem0:u1", "items": [{"id": "m1", "text": MEM, "source_version": null}],
                         "complete": true, "mode": "placeholder", "can": ["placeholder"]}],
           "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
           "context": {"session": "ops-1", "harness": "sdk"}})
}

/// Applies the draft of `plan` and reports the store action applied; returns the id.
fn declare(c: &mut Client, plan: &Value) -> String {
    let a = c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": [
            {"channel": "store:mem0:u1", "id": "m1", "text": MEM, "metadata": {}, "vector": null}]}),
    );
    let w = a["id"].as_str().unwrap().to_string();
    let results: Vec<Value> = a["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(
            |p| json!({"n": p["n"], "state": "applied", "readback": p["placeholder"], "why": null}),
        )
        .collect();
    c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "apply", "results": results}),
    );
    w
}

fn hold(c: &mut Client, scope: Option<&str>) -> String {
    let plan = c.ok("unlearn_plan", request(scope));
    declare(c, &plan)
}

/// The ids a scan of `text` and `versions` is stopped by.
fn met(c: &mut Client, text: &str, versions: &[&str], scope: Option<&str>) -> Vec<String> {
    let mut p =
        json!({"texts": [text], "versions": versions, "site": "write_back", "record": false});
    if let Some(s) = scope {
        p["scope"] = json!(s);
    }
    let r = c.ok("unlearn_scan", p);
    let mut ids: Vec<String> = ["hits", "version_hits"]
        .iter()
        .flat_map(|k| r[*k].as_array().into_iter().flatten())
        .map(|h| h["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn row(name: &str) -> Value {
    let wire: Value =
        serde_json::from_str(include_str!("../../../spec/conformance/unlearn/wire.json")).unwrap();
    wire["exchanges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no wire row {name}"))
        .clone()
}

#[test]
fn the_shared_wire_rows() {
    let (_fx, d) = start();
    let mut c = d.client();
    let plan = c.ok(
        "unlearn_plan",
        row("scan scope: a plan declares the scope of its hold")["request"].clone(),
    );
    let applied = c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": [
            {"channel": "store:mem0:u1", "id": "m1",
             "text": "Per the memo we apply the 15% loyalty discount for Globex to this renewal.", "metadata": {}}]}),
    );
    let w = applied["id"].as_str().unwrap();
    for name in [
        "scan scope: a scan that names the hold's scope is matched",
        "scan scope: a scan that names another scope is not matched",
        "scan scope: a scan that names no scope is matched by every hold",
    ] {
        let row = row(name);
        let got = c.ok("unlearn_scan", row["request"].clone());
        let want: Value =
            serde_json::from_str(&row["result"].to_string().replace("W-0060", w)).unwrap();
        assert_eq!(got["hits"], want["hits"], "{name}: {got}");
        assert_eq!(got["reply"], want["reply"], "{name}: {got}");
    }
    let witness = row("scan scope: witness takes the scope in its context");
    let other = c.ok("witness", witness["request"].clone());
    assert!(other.get("withheld").is_none(), "{other}");
    let mut same = witness["request"].clone();
    same["context"]["scope"] = json!("tenant-a");
    let got = c.ok("witness", same);
    assert_eq!(got["withheld"][0]["id"], w, "{got}");
}

#[test]
fn the_same_literal_and_tag_in_two_scopes() {
    let (_fx, d) = start();
    let mut c = d.client();
    let a = hold(&mut c, Some(A));
    let b = hold(&mut c, Some(B));
    assert_ne!(a, b, "two scopes are two drafts");
    for versions in [&[][..], &["v-1"][..]] {
        let text = if versions.is_empty() {
            MEM
        } else {
            "nothing held here"
        };
        assert_eq!(
            met(&mut c, text, versions, Some(A)),
            std::slice::from_ref(&a),
            "A writes are stopped by A"
        );
        assert_eq!(
            met(&mut c, text, versions, Some(B)),
            std::slice::from_ref(&b)
        );
        assert!(met(&mut c, text, versions, Some("tenant-zq7-charlie")).is_empty());
        assert_eq!(met(&mut c, text, versions, None), [a.clone(), b.clone()]);
    }
    // A hold with no scope is root-wide.
    let mut request = request(None);
    request["subject"]["id"] = json!("org-wide");
    let plan = c.ok("unlearn_plan", request);
    let all = declare(&mut c, &plan);
    assert_eq!(met(&mut c, MEM, &[], Some(A)), [a, all.clone()]);
    assert_eq!(met(&mut c, MEM, &[], Some("tenant-zq7-charlie")), [all]);
}

/// The holds that keep `w` withheld, from a dry-run restore: none means it would go back.
fn covered_by(c: &mut Client, w: &str) -> Vec<String> {
    let r = c.ok(
        "unlearn_restore",
        json!({"id": w, "channels": null, "dry_run": false, "release_only": false}),
    );
    r["actions"][0]["by"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn coverage_honours_the_scope() {
    let (_fx, d) = start();
    let mut c = d.client();
    let a = hold(&mut c, Some(A));
    let b = hold(&mut c, Some(B));
    let mut request = request(None);
    request["subject"]["id"] = json!("org-wide");
    let plan = c.ok("unlearn_plan", request);
    let all = declare(&mut c, &plan);
    // The other tenant's hold does not cover A's item; the root-wide one does.
    assert_eq!(covered_by(&mut c, &a), std::slice::from_ref(&all));
    // A hold with no scope is covered by every scoped one.
    assert_eq!(
        covered_by(&mut c, &all),
        std::slice::from_ref(&b),
        "A's guard is released"
    );
    // Ending B makes nothing of A eligible: B never covered it.
    let r = c.ok(
        "unlearn_restore",
        json!({"id": b, "channels": null, "dry_run": false, "release_only": true}),
    );
    assert_eq!(r["now_eligible"], json!([{"id": all, "n": [0]}]), "{r}");
}

/// Every file under `dir`, as bytes.
fn files(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else if let Ok(b) = std::fs::read(&p) {
            out.push((p, b));
        }
    }
}

#[test]
fn the_receipt_holds_a_hash_and_no_file_holds_the_scope() {
    let (fx, d) = start();
    let mut c = d.client();
    hold(&mut c, Some(A));
    let entries = fx.root.join(".withsay/log/entries.jsonl");
    let bodies: Vec<Value> = std::fs::read_to_string(&entries)
        .unwrap()
        .lines()
        .map(|l| {
            let env: Value = serde_json::from_str(l).unwrap();
            let b = base64::engine::general_purpose::STANDARD
                .decode(env["payload"].as_str().unwrap())
                .unwrap();
            serde_json::from_slice(&b).unwrap()
        })
        .collect();
    let scoped: Vec<(&str, &Value)> = bodies
        .iter()
        .map(|s| {
            let p = &s["predicate"]["probe"];
            (
                p["observed"]["rule"].as_str().unwrap(),
                &p["inputs"]["withholding"]["scope_h"],
            )
        })
        .filter(|(_, h)| !h.is_null())
        .collect();
    assert_eq!(scoped.len(), 1, "the declaration only: {scoped:?}");
    assert_eq!(scoped[0].0, "declared");
    assert_eq!(scoped[0].1.as_str().unwrap().len(), 64);
    drop(d);
    let mut all = Vec::new();
    files(fx.env.home().parent().unwrap(), &mut all);
    files(&fx.root, &mut all);
    assert!(all.len() > 5, "the vault and the log are searched");
    for (path, bytes) in all {
        let lit = [
            A.as_bytes(),
            base64::engine::general_purpose::STANDARD
                .encode(A)
                .as_bytes(),
        ]
        .iter()
        .any(|n| bytes.windows(n.len()).any(|w| w == *n));
        assert!(!lit, "{}", path.display());
    }
}

#[test]
fn a_scope_is_bounded_and_an_extension_keeps_it() {
    let (_fx, d) = start();
    let mut c = d.client();
    let long = "s".repeat(129);
    for bad in ["", &long] {
        assert_eq!(c.err("unlearn_plan", request(Some(bad))), "bad_request");
        assert_eq!(
            c.err("unlearn_scan", json!({"texts": ["x"], "scope": bad})),
            "bad_request"
        );
        assert_eq!(
            c.err(
                "witness",
                json!({"text": "x", "context": {"session": "s", "scope": bad}})
            ),
            "bad_request"
        );
    }
    let plan = c.ok("unlearn_plan", request(Some(A)));
    let mut more = request(Some(B));
    more["extend"] = plan["draft"].clone();
    assert_eq!(c.err("unlearn_plan", more.clone()), "bad_request");
    let mut unscoped = request(None);
    unscoped["extend"] = plan["draft"].clone();
    assert_eq!(c.err("unlearn_plan", unscoped), "bad_request");
    more["subject"]["guard_scope"] = json!(A);
    c.ok("unlearn_plan", more);
}

#[test]
fn every_surface_says_the_scope_is_declared() {
    let (fx, d) = start();
    let mut c = d.client();
    let note = "scope declared by the host; not authenticated";
    let plan = c.ok("unlearn_plan", request(Some(A)));
    assert!(plan["warnings"].to_string().contains(note), "{plan}");
    let drafted = c.ok("unlearn_show", json!({"id": plan["draft"]}));
    assert!(drafted["warnings"].to_string().contains(note), "{drafted}");
    let w = declare(&mut c, &plan);
    let shown = c.ok("unlearn_show", json!({"id": w}));
    assert_eq!(shown["guard_scope_note"], note, "{shown}");
    let plain = hold(&mut c, None);
    let shown = c.ok("unlearn_show", json!({"id": plain}));
    assert!(shown.get("guard_scope_note").is_none(), "{shown}");
    let health = c.ok("health", json!({}));
    assert!(
        health["capabilities"].to_string().contains("hold_scope"),
        "{health}"
    );
    drop(d);
    let o = fx
        .env
        .run(&fx.root, &["--root", ".", "unlearn", "show", &w], None);
    assert!(stdout(&o).contains(note), "{}", stdout(&o));
    assert!(lines(&fx.root.join(".withsay/log/entries.jsonl")) > 0);
}
