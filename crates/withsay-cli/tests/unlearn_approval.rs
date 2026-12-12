//! `operation_id` across a restart, and the approval a caller declares on `unlearn_apply`: recorded under a key that
//! says it is the caller's word, shown by `unlearn show`, never checked. Temp env only (contract §1.2); every text
//! is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, lines};
use serde_json::{Value, json};
use std::path::PathBuf;

const SUBJECT: &str =
    "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year.";
const M0: &str = "15% loyalty discount for Globex";
const LABEL: &str = "declared by the caller; not authenticated";

struct Fx {
    env: Env,
    root: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let env = Env::new();
        let root = project(&env, false);
        let p = root.join("notes/a.md");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, format!("before. {M0} after.\n")).unwrap();
        Fx { env, root }
    }

    fn entries(&self) -> PathBuf {
        self.root.join(".withsay/log/entries.jsonl")
    }

    fn note(&self) -> String {
        std::fs::read_to_string(self.root.join("notes/a.md")).unwrap()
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

    fn plan(&self, c: &mut Client) -> (String, String) {
        let p = c.ok(
            "unlearn_plan",
            json!({"subject": {"id": "globex-pricing", "text": SUBJECT, "markers": [M0], "tags": [],
                               "scope": "t-001", "purpose": null, "derived": []},
                   "channels": [], "paths": ["notes/**"], "also": [], "scope_file": "span", "recovery": "vault",
                   "extend": null, "context": {"session": "ops-1", "harness": "sdk"}}),
        );
        (
            p["draft"].as_str().unwrap().into(),
            p["plan_sha256"].as_str().unwrap().into(),
        )
    }
}

fn apply(draft: &str, sha: Option<&str>, op: Option<&str>, approval: Option<Value>) -> Value {
    let mut r = json!({"draft": draft, "resume": false, "items": []});
    if let Some(s) = sha {
        r["expected_plan_sha256"] = json!(s);
    }
    if let Some(o) = op {
        r["operation_id"] = json!(o);
    }
    if let Some(a) = approval {
        r["approval"] = a;
    }
    r
}

#[test]
fn an_operation_id_replays_after_a_restart_and_a_reuse_with_another_digest_says_why() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let (draft, sha) = {
        let mut c = d.client();
        let (draft, sha) = fx.plan(&mut c);
        let first = c.ok(
            "unlearn_apply",
            apply(&draft, Some(&sha), Some("op-7"), None),
        );
        assert_eq!(first["replayed"], json!(false), "{first}");
        (draft, sha)
    };
    let (n, text) = (lines(&fx.entries()), fx.note());
    drop(d);

    // The daemon is a new process; the retry is answered from what the first one stored.
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let again = c.ok(
        "unlearn_apply",
        apply(&draft, Some(&sha), Some("op-7"), None),
    );
    assert_eq!(again["replayed"], json!(true), "{again}");
    assert_eq!(again["plan_sha256"], json!(sha));
    assert_eq!((lines(&fx.entries()), fx.note()), (n, text.clone()));

    // The same id with another digest names one apply twice: refused, and the message says why.
    let other = "0".repeat(64);
    let e = c.call(
        "unlearn_apply",
        apply(&draft, Some(&other), Some("op-7"), None),
    );
    assert_eq!(e["error"]["code"], "invalid_state", "{e}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("another draft or digest") && msg.contains("an operation id names one apply"),
        "{msg}"
    );
    // And so does an id used without a digest the first time.
    let e = c.call("unlearn_apply", apply(&draft, None, Some("op-7"), None));
    assert_eq!(e["error"]["code"], "invalid_state", "{e}");
    assert_eq!((lines(&fx.entries()), fx.note()), (n, text));
}

#[test]
fn a_declared_approval_is_recorded_as_the_callers_word_and_shown() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let (draft, sha) = fx.plan(&mut c);
    let approval = json!({"approver": "ops-lead", "policy_version": "p-3", "expires_at": "2099-01-01T00:00:00Z"});
    let a = c.ok(
        "unlearn_apply",
        apply(&draft, Some(&sha), Some("op-1"), Some(approval)),
    );
    assert_eq!(
        a["approval_declared"],
        json!({"approver": "ops-lead", "policy_version": "p-3", "expires_at": "2099-01-01T00:00:00Z",
               "recorded_as": LABEL}),
        "{a}"
    );
    // Every receipt of the apply names it, under a key that says whose word it is.
    let w = a["id"].as_str().unwrap();
    for s in fx.receipts() {
        let i = &s["predicate"]["probe"]["inputs"];
        assert_eq!(i["withholding"]["id"], json!(w));
        assert_eq!(i["approval_declared"]["recorded_as"], LABEL, "{i}");
    }
    // A retry returns the same record; show says it too.
    let again = c.ok(
        "unlearn_apply",
        apply(&draft, Some(&sha), Some("op-1"), None),
    );
    assert_eq!(again["approval_declared"], a["approval_declared"]);
    let shown = c.ok("unlearn_show", json!({"id": w}));
    assert_eq!(
        shown["approval_declared"]["approver"], "ops-lead",
        "{shown}"
    );
    let o = fx
        .env
        .run(&fx.root, &["--root", ".", "unlearn", "show", w], None);
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        text.contains(&format!("approval ({LABEL}): approver ops-lead, policy version p-3, expires 2099-01-01T00:00:00Z")),
        "{text}"
    );
    verify(&fx.env, &fx.root);
}

#[test]
fn an_apply_without_an_approval_signs_the_receipts_it_always_did() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let (draft, _) = fx.plan(&mut c);
    let a = c.ok("unlearn_apply", apply(&draft, None, None, None));
    assert!(a.get("approval_declared").is_none(), "{a}");
    for s in fx.receipts() {
        assert!(
            s["predicate"]["probe"]["inputs"]
                .get("approval_declared")
                .is_none()
        );
    }
    let shown = c.ok("unlearn_show", json!({"id": a["id"]}));
    assert!(shown.get("approval_declared").is_none());
}

#[test]
fn an_approval_that_has_expired_applies_nothing() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let (draft, sha) = fx.plan(&mut c);
    let (n, text) = (lines(&fx.entries()), fx.note());
    let old = json!({"approver": "ops-lead", "policy_version": "p-3", "expires_at": "2020-01-01T00:00:00Z"});
    let e = c.call(
        "unlearn_apply",
        apply(&draft, Some(&sha), Some("op-2"), Some(old)),
    );
    assert_eq!(e["error"]["code"], "invalid_state", "{e}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("expired at 2020-01-01T00:00:00Z") && msg.contains("nothing was applied"),
        "{msg}"
    );
    assert_eq!((lines(&fx.entries()), fx.note()), (n, text));
    // The draft is still there: the same request without the old approval applies.
    let ok = c.ok(
        "unlearn_apply",
        apply(&draft, Some(&sha), Some("op-2"), None),
    );
    assert_eq!(ok["replayed"], json!(false), "{ok}");
    assert!(lines(&fx.entries()) > n);
}

#[test]
fn a_malformed_approval_is_a_bad_request() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let (draft, _) = fx.plan(&mut c);
    let n = lines(&fx.entries());
    for a in [
        json!({"approver": ""}),
        json!({"approver": "x".repeat(201)}),
        json!({"approver": "a", "policy_version": "v".repeat(65)}),
        json!({"approver": "a", "expires_at": "tomorrow"}),
        json!({"approver": "a", "expires_at": "2099-01-01"}),
        json!({"approver": "a", "role": "admin"}),
        json!({"policy_version": "p-1"}),
        json!("ops-lead"),
    ] {
        let e = c.call("unlearn_apply", apply(&draft, None, None, Some(a.clone())));
        assert_eq!(e["error"]["code"], "bad_request", "{a} gave {e}");
    }
    assert_eq!(lines(&fx.entries()), n);
    // No approval is needed, and require_plan_digest stays off by default.
    c.ok("unlearn_apply", apply(&draft, None, None, None));
}
