//! Plan disclosure (frameworks design §21.1): what a connector says it can do is echoed per channel and printed with
//! the plan, before any approval. Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use common::daemon::*;
use common::{Env, stdout};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The shared wire row: two store channels, each with the support its connector declares.
fn row() -> Value {
    let wire: Value =
        serde_json::from_str(include_str!("../../../spec/conformance/unlearn/wire.json")).unwrap();
    wire["exchanges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["name"]
                == "plan support: each channel's declared support is echoed in the plan result"
        })
        .unwrap()
        .clone()
}

fn start() -> (Env, PathBuf, Daemon) {
    let env = Env::new();
    let root = project(&env, false);
    let d = Daemon::start(&env, &root, &[]);
    (env, root, d)
}

fn show(env: &Env, root: &std::path::Path, draft: &Value) -> String {
    let o = env.run(
        root,
        &["--root", ".", "unlearn", "show", draft.as_str().unwrap()],
        None,
    );
    stdout(&o)
}

#[test]
fn support_is_echoed_and_printed_with_the_plan() {
    let (env, root, d) = start();
    let mut c = d.client();
    let row = row();
    let plan = c.ok("unlearn_plan", row["request"].clone());
    assert_eq!(plan["channels"], row["result"]["channels"], "{plan}");
    let shown = c.ok("unlearn_show", json!({"id": plan["draft"]}));
    assert_eq!(shown["channels"], row["result"]["channels"], "{shown}");

    // An extension of the draft keeps the support of the channels it does not name.
    let mut more = row["request"].clone();
    more["extend"] = plan["draft"].clone();
    more["channels"] = json!([{"kind": "store", "name": "graphiti:g", "items": [], "complete": true,
                               "support": {"writers": "conditional", "conditional_mutation": "native"}}]);
    let extended = c.ok("unlearn_plan", more);
    let names: Vec<&str> = extended["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["mem0:u1", "langgraph:memories", "graphiti:g"]);

    drop(d);
    let text = show(&env, &root, &plan["draft"]);
    assert!(
        text.contains("store:mem0:u1\n  writers: refused   conditional mutation: not stated\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "store:langgraph:memories\n  writers: single-writer-assumed   conditional mutation: unsupported\n"
        ),
        "{text}"
    );
    assert!(!text.contains("stores: none given"), "{text}");
}

#[test]
fn a_plan_without_support_is_unchanged() {
    let (env, root, d) = start();
    let mut c = d.client();
    let mut request = row()["request"].clone();
    for ch in request["channels"].as_array_mut().unwrap() {
        ch.as_object_mut().unwrap().remove("support");
    }
    let plan = c.ok("unlearn_plan", request);
    assert!(plan.get("channels").is_none(), "{plan}");
    drop(d);
    let text = show(&env, &root, &plan["draft"]);
    assert!(
        text.contains("stores: none given\n") && !text.contains("writers:"),
        "{text}"
    );
}

#[test]
fn support_is_bounded_and_printable() {
    let (_env, _root, d) = start();
    let mut c = d.client();
    let many: serde_json::Map<String, Value> =
        (0..17).map(|i| (format!("k{i}"), json!("v"))).collect();
    for bad in [
        Value::Object(many),
        json!({"writers": "x\u{1b}[2J"}),
        json!({"writers": ""}),
        json!({"writers": "v".repeat(129)}),
        json!({"k".repeat(65): "v"}),
        json!({"writers": 1}),
    ] {
        let mut request = row()["request"].clone();
        request["channels"][0]["support"] = bad.clone();
        assert_eq!(c.err("unlearn_plan", request), "bad_request", "{bad}");
    }
}
