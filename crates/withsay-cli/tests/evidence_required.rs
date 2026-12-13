//! frameworks.md §21.2: `witness` under `context.evidence: "receipt_required"`, and `receipt_get`.
#![cfg(unix)]

mod common;
use common::Env;
use common::daemon::{Client, Daemon, call, ctx, project, report, verify};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

const OP: &str = "op-1";

fn trace(status: &str) -> Value {
    let claims =
        json!([{"verb": "cancelled", "object": "order", "id": "A-17", "tool": "cancel_order"}]);
    json!({"coverage": "full", "calls": [
        call(0, "cancel_order", json!({"order_id": "A-17"}), json!({"order_id": "A-17", "status": status})),
        report(1, claims),
    ]})
}

fn request(trace: Value, operation: &str) -> Value {
    let mut context = ctx("s-1");
    context["evidence"] = json!("receipt_required");
    context["operation"] = json!(operation);
    json!({"trace": trace, "context": context})
}

fn size(c: &mut Client) -> u64 {
    c.ok("health", json!({}))["ledger_size"].as_u64().unwrap()
}

fn entries(root: &Path) -> String {
    std::fs::read_to_string(root.join(".withsay/log/entries.jsonl")).unwrap_or_default()
}

fn statements(root: &Path) -> Vec<Value> {
    entries(root)
        .lines()
        .map(|l| {
            let st = withsay_ledger::open_unverified(l.as_bytes()).unwrap();
            serde_json::to_value(st.predicate).unwrap()
        })
        .collect()
}

#[test]
fn a_request_without_evidence_gets_today_s_reply_and_signs_today_s_receipts() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    assert!(
        c.ok("health", json!({}))["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("receipt_required"))
    );

    // `operation` alone opts into nothing, whatever it holds.
    let mut context = ctx("s-1");
    context["operation"] = json!("not a valid operation");
    let params = json!({"trace": trace("cancelled"), "context": context});
    let first = c.ok("witness", params.clone());
    let second = c.ok("witness", params);
    for r in [&first, &second] {
        assert!(r.get("record_error").is_none(), "{r}");
        assert!(r["verdicts"][0].get("replayed").is_none(), "{r}");
    }
    assert_ne!(
        first["verdicts"][0]["receipt"],
        second["verdicts"][0]["receipt"]
    );
    assert!(
        statements(&p)
            .iter()
            .all(|s| s["probe"]["observed"].get("operation").is_none())
    );
}

#[test]
fn the_same_observation_is_signed_once_and_another_trace_again() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();

    let first = c.ok("witness", request(trace("cancelled"), OP));
    let v = &first["verdicts"][0];
    assert_eq!(
        (v["verdict"].clone(), v["evidence"].clone()),
        (json!("VERIFIED"), json!("E2"))
    );
    assert!(v.get("replayed").is_none(), "{v}");
    let signed = size(&mut c);

    let again = c.ok("witness", request(trace("cancelled"), OP));
    let a = &again["verdicts"][0];
    assert_eq!(a["replayed"], json!(true), "{a}");
    assert_eq!(a["receipt"], v["receipt"]);
    assert_eq!(a["index"], v["index"]);
    assert_eq!(a["claim_id"], v["claim_id"]);
    assert_eq!(again["recorded"], json!(true));
    assert_eq!(size(&mut c), signed);

    // Another operation, and a longer trace, are new observations.
    let other = c.ok("witness", request(trace("cancelled"), "op-2"));
    assert_ne!(other["verdicts"][0]["receipt"], v["receipt"]);
    let mut longer = trace("cancelled");
    longer["calls"].as_array_mut().unwrap().push(call(
        2,
        "lookup_order",
        json!({"order_id": "A-17"}),
        json!("open"),
    ));
    let grown = c.ok("witness", request(longer, OP));
    assert!(grown["verdicts"][0].get("replayed").is_none(), "{grown}");
    assert_ne!(grown["verdicts"][0]["receipt"], v["receipt"]);
    assert_eq!(size(&mut c), signed + 2);

    // The same key with a verdict the stored receipt does not say is signed, not replayed.
    let mut stricter = request(trace("cancelled"), OP);
    stricter["context"]["min_evidence"] = json!("E4");
    let below = c.ok("witness", stricter);
    let b = &below["verdicts"][0];
    assert_eq!(b["verdict"], json!("UNVERIFIABLE"), "{b}");
    assert!(b.get("replayed").is_none(), "{b}");
    assert_ne!(b["receipt"], v["receipt"]);
    verify(&env, &p);
}

#[test]
fn a_replayed_contradiction_signs_no_second_erratum() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let empty = json!({"coverage": "full", "calls": [report(0, json!([
        {"verb": "cancelled", "object": "order", "id": "A-17", "tool": "cancel_order"}
    ]))]});
    for session in [Some("s-1"), None] {
        let mut params = request(empty.clone(), OP);
        if session.is_none() {
            params["context"].as_object_mut().unwrap().remove("session");
        }
        let first = c.ok("witness", params.clone());
        let v = &first["verdicts"][0];
        assert_eq!(v["verdict"], json!("CONTRADICTED"), "{v}");
        let signed = size(&mut c);
        let again = c.ok("witness", params);
        let a = &again["verdicts"][0];
        assert_eq!(a["replayed"], json!(true), "{a}");
        assert_eq!(a["erratum_id"], v["erratum_id"]);
        assert_eq!(a["receipt"], v["receipt"]);
        assert_eq!(size(&mut c), signed);
    }
}

#[test]
fn receipt_get_returns_the_recorded_fields_and_lists_what_it_does_not_have() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let r = c.ok("witness", request(trace("cancelled"), OP));
    let v = &r["verdicts"][0];
    let hash = v["receipt"].as_str().unwrap();
    let unknown = format!("sha256:{}", "0".repeat(64));

    let got = c.ok("receipt_get", json!({"receipts": [hash, unknown]}));
    assert_eq!(got["missing"], json!([unknown]));
    let e = &got["receipts"][hash];
    let stored = &statements(&p)[0];
    assert_eq!(
        *e,
        json!({
            "index": v["index"],
            "claim_sha256": stored["claim"]["text_sha256"],
            "session": "s-1",
            "operation": OP,
            "trace_sha256": r["trace_sha256"],
            "recorded_at": stored["probe"]["started"],
            "verdict": "VERIFIED",
            "evidence": "E2",
        })
    );
    assert_eq!(stored["probe"]["observed"]["operation"], json!(OP));

    let many: Vec<&str> = vec![hash; 65];
    assert_eq!(
        c.err("receipt_get", json!({"receipts": many})),
        "bad_request"
    );
    assert_eq!(c.err("receipt_get", json!({})), "bad_request");
}

#[test]
fn a_result_that_could_not_be_recorded_says_why() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let unrecorded = |c: &mut Client, kind: &str| {
        let r = c.ok("witness", request(trace("cancelled"), OP));
        assert_eq!(r["recorded"], json!(false), "{r}");
        assert_eq!(r["record_error"], json!(kind), "{r}");
        assert_eq!(r["verdicts"][0]["verdict"], json!("VERIFIED"));
        assert_eq!(r["verdicts"][0]["receipt"], Value::Null);
        // Without the opt-in the reply is today's.
        let plain = c.ok("witness", json!({"trace": trace("cancelled")}));
        assert!(plain.get("record_error").is_none(), "{plain}");
    };

    // Another process holds the writer lock past the daemon's one second wait.
    let held = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(p.join(".withsay/lock"))
        .unwrap();
    held.lock().unwrap();
    unrecorded(&mut c, "locked");
    held.unlock().unwrap();
    std::thread::sleep(Duration::from_millis(10));

    std::fs::rename(env.home().join("keys"), env.home().join("keys.away")).unwrap();
    unrecorded(&mut c, "key");
    assert_eq!(entries(&p), "");
}

#[test]
fn the_new_context_members_are_checked() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    for operation in ["", "a b", &"x".repeat(65)] {
        assert_eq!(
            c.err("witness", request(trace("cancelled"), operation)),
            "bad_request",
            "{operation:?}"
        );
    }
    let mut params = request(trace("cancelled"), OP);
    params["context"]["evidence"] = json!("trusted");
    assert_eq!(c.err("witness", params), "bad_request");
    let mut params = request(trace("cancelled"), OP);
    params["context"]["evidence"] = json!("observational");
    let r = c.ok("witness", params);
    assert!(r["verdicts"][0]["receipt"].is_string());
}
