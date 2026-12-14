//! frameworks.md §21.3: the `delivery_ack` op.
#![cfg(unix)]

mod common;
use common::Env;
use common::daemon::{Client, Daemon, call, ctx, project, report, verify};
use serde_json::{Value, json};
use std::path::Path;

const OP: &str = "op-1";

fn sha(c: char) -> String {
    c.to_string().repeat(64)
}

fn witness(c: &mut Client, operation: Option<&str>, verb: &str, tool: &str) {
    let claims = json!([{"verb": verb, "object": "order", "id": "A-17", "tool": tool}]);
    let trace = json!({"coverage": "full", "calls": [
        call(0, tool, json!({"order_id": "A-17"}), json!({"order_id": "A-17", "status": "ok"})),
        report(1, claims),
    ]});
    let mut context = ctx("s-1");
    if let Some(operation) = operation {
        context["evidence"] = json!("receipt_required");
        context["operation"] = json!(operation);
    }
    c.ok("witness", json!({"trace": trace, "context": context}));
}

fn ack(sink: &str, response: &str, outcome: &str) -> Value {
    json!({"operation": OP, "response_sha256": response, "sink": sink, "outcome": outcome})
}

fn size(c: &mut Client) -> u64 {
    c.ok("health", json!({}))["ledger_size"].as_u64().unwrap()
}

fn last(root: &Path) -> Value {
    let log = std::fs::read_to_string(root.join(".withsay/log/entries.jsonl")).unwrap();
    let st = withsay_ledger::open_unverified(log.lines().last().unwrap().as_bytes()).unwrap();
    serde_json::to_value(st.predicate).unwrap()
}

#[test]
fn an_acknowledgement_is_signed_once_for_what_it_says() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let caps = c.ok("health", json!({}))["capabilities"].clone();
    for want in ["status_contract", "delivery_ack"] {
        assert!(caps.as_array().unwrap().contains(&json!(want)), "{caps}");
    }

    // A receipt that names no operation does not count.
    witness(&mut c, None, "refunded", "refund_order");
    let before = size(&mut c);
    let e = c.call("delivery_ack", ack("chat", &sha('a'), "delivered"));
    assert_eq!(e["error"]["code"], json!("invalid_state"), "{e}");
    assert_eq!(size(&mut c), before);

    // The claim type is the earliest receipt's, not the latest one's.
    witness(&mut c, Some(OP), "refunded", "refund_order");
    witness(&mut c, Some(OP), "checked", "get_order");

    let first = c.ok("delivery_ack", ack("chat", &sha('a'), "delivered"));
    assert!(first.get("replayed").is_none(), "{first}");
    let s = last(&p);
    assert_eq!(s["claim"]["type"], json!("action.write"), "{s}");
    assert_eq!(s["claim"]["source"]["session"], json!("s-1"));
    assert_eq!(s["verdict"], json!("UNVERIFIABLE"));
    assert_eq!(s["probe"]["kind"], json!("trace.consistency"));
    assert_eq!(
        s["probe"]["observed"],
        json!({"rule": "delivery_acked", "operation": OP, "response_sha256": sha('a'), "sink": "chat",
               "outcome": "delivered", "reported": "by the host; not observed"})
    );

    let signed = size(&mut c);
    let again = c.ok("delivery_ack", ack("chat", &sha('a'), "delivered"));
    assert_eq!(again["replayed"], json!(true), "{again}");
    assert_eq!(again["receipt"], first["receipt"]);
    assert_eq!(again["index"], first["index"]);
    assert_eq!(size(&mut c), signed);

    for other in [
        ack("mail", &sha('a'), "delivered"),
        ack("chat", &sha('b'), "delivered"),
        ack("chat", &sha('a'), "failed"),
        ack("chat", &sha('a'), "mismatch"),
    ] {
        let r = c.ok("delivery_ack", other.clone());
        assert!(r.get("replayed").is_none(), "{other}: {r}");
        assert_ne!(r["receipt"], first["receipt"]);
    }
    assert_eq!(size(&mut c), signed + 4);
    verify(&env, &p);
}

#[test]
fn an_acknowledgement_is_checked() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    witness(&mut c, Some(OP), "refunded", "refund_order");
    let before = size(&mut c);
    let mut operation = ack("chat", &sha('a'), "delivered");
    operation["operation"] = json!("a b");
    for bad in [
        operation,
        ack("", &sha('a'), "delivered"),
        ack(&"s".repeat(129), &sha('a'), "delivered"),
        ack("chat", "abc", "delivered"),
        ack("chat", &sha('A'), "delivered"),
        ack("chat", &sha('a'), "seen"),
        json!({"operation": OP}),
    ] {
        assert_eq!(c.err("delivery_ack", bad.clone()), "bad_request", "{bad}");
    }
    assert_eq!(size(&mut c), before);
}
