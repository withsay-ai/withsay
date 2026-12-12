//! OTel ingest, frameworks.md §14.7 tests 32–36: the §14.3 mapping, F9 parity, lossy transforms, properties,
//! and one real export.

mod common;

use common::{Case, Params, file_write_from_text, finals, spec, witness};
use proptest::prelude::*;
use proptest::test_runner::TestRunner;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeMap;
use withsay_tier0::otel::{Converted, to_trace};
use withsay_tier0::{Effect, StructuredClaim, Trace};

const TRACE_ID: &str = "0af7651916cd43dd8448eb211c80319c";
const ROOT: &str = "b7ad6b7169203331";

// ---------- OTLP builders ----------

/// §14.3 AnyValue, the other way round. Null is the empty AnyValue.
fn av(v: &Value) -> Value {
    match v {
        Value::Null => json!({}),
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) if n.is_f64() => json!({"doubleValue": n}),
        Value::Number(n) => json!({"intValue": n.to_string()}),
        Value::String(s) => json!({"stringValue": s}),
        Value::Array(a) => json!({"arrayValue": {"values": a.iter().map(av).collect::<Vec<_>>()}}),
        Value::Object(o) => {
            json!({"kvlistValue": {"values": o.iter().map(|(k, v)| json!({"key": k, "value": av(v)})).collect::<Vec<_>>()}})
        }
    }
}

fn doc(spans: Vec<Value>, coverage: Option<&str>) -> Value {
    let mut d = json!({"resourceSpans": [{"resource": {}, "scopeSpans": [{"scope": {"name": "test"}, "spans": spans}]}]});
    if let Some(c) = coverage {
        d["coverage"] = json!(c);
    }
    d
}

fn root() -> Value {
    json!({"traceId": TRACE_ID, "spanId": ROOT, "name": "invoke_agent", "kind": 1,
           "startTimeUnixNano": "1", "endTimeUnixNano": "9000000000000000000", "attributes": []})
}

/// An ended `execute_tool` span below the root; `attrs` are plain JSON values.
fn tool_span(id: u64, tool: &str, start: u64, attrs: &[(&str, Value)]) -> Value {
    let mut all = vec![
        json!({"key": "gen_ai.operation.name", "value": {"stringValue": "execute_tool"}}),
        json!({"key": "gen_ai.tool.name", "value": {"stringValue": tool}}),
    ];
    all.extend(attrs.iter().map(|(k, v)| json!({"key": k, "value": av(v)})));
    json!({"traceId": TRACE_ID, "spanId": format!("{id:016x}"), "parentSpanId": ROOT,
           "name": format!("execute_tool {tool}"), "kind": 1,
           "startTimeUnixNano": start.to_string(), "endTimeUnixNano": (start + 1).to_string(),
           "attributes": all})
}

fn spans(d: &mut Value) -> &mut Vec<Value> {
    d["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array_mut()
        .unwrap()
}

fn attr<'a>(span: &'a Value, key: &str) -> Option<&'a Value> {
    span["attributes"]
        .as_array()?
        .iter()
        .find(|a| a["key"] == key)
        .map(|a| &a["value"])
}

fn set_attr(span: &mut Value, key: &str, value: Value) {
    let attrs = span["attributes"].as_array_mut().unwrap();
    attrs.retain(|a| a["key"] != key);
    attrs.push(json!({"key": key, "value": value}));
}

fn is_tool(span: &Value) -> bool {
    attr(span, "gen_ai.operation.name").is_some()
}

fn convert(d: &Value) -> Converted {
    to_trace(d, None).unwrap_or_else(|e| panic!("{e}: {d}"))
}

fn calls(c: &Converted) -> &Vec<Value> {
    c.trace["calls"].as_array().unwrap()
}

// ---------- test 32: the mapping ----------

#[test]
fn anyvalue_members() {
    let args = json!({"kvlistValue": {"values": [
        {"key": "s", "value": {"stringValue": "x"}},
        {"key": "b", "value": {"boolValue": true}},
        {"key": "i_str", "value": {"intValue": "-42"}},
        {"key": "i_num", "value": {"intValue": 42}},
        {"key": "i_big", "value": {"intValue": "99999999999999999999"}},
        {"key": "d", "value": {"doubleValue": 1.5}},
        {"key": "d_nan", "value": {"doubleValue": "NaN"}},
        {"key": "a", "value": {"arrayValue": {"values": [{"intValue": "1"}, {}]}}},
        {"key": "kv", "value": {"kvlistValue": {"values": [
            {"key": "k", "value": {"stringValue": "first"}}, {"key": "k", "value": {"stringValue": "later"}}]}}},
        {"key": "bytes", "value": {"bytesValue": "AAE="}},
        {"key": "empty", "value": {}},
        {"key": "strindex", "value": {"stringValueStrindex": 3}},
    ]}});
    let mut s = tool_span(2, "t", 10, &[]);
    set_attr(&mut s, "gen_ai.tool.call.arguments", args);
    set_attr(&mut s, "gen_ai.tool.call.result", json!({}));
    let c = convert(&doc(vec![root(), s], None));
    let call = &calls(&c)[0];
    assert_eq!(
        call["args"],
        json!({"s": "x", "b": true, "i_str": -42, "i_num": 42, "i_big": "99999999999999999999",
               "d": 1.5, "d_nan": "NaN", "a": [1, null], "kv": {"k": "later"}, "bytes": "AAE=",
               "empty": null, "strindex": null})
    );
    assert_eq!(call["result"], Value::Null, "{{}} is null, never {{}}");
}

#[test]
fn rows_of_the_table() {
    let long = "x".repeat(5000);
    let spans = vec![
        root(),
        tool_span(
            2,
            &"T".repeat(200),
            10,
            &[
                (
                    "gen_ai.tool.call.arguments",
                    json!(r#"{"order_id":"A-17"}"#),
                ),
                ("gen_ai.tool.call.result", json!({"body": long})),
                ("gen_ai.tool.call.id", json!("call_1")),
                ("gen_ai.agent.name", json!("support")),
                ("gen_ai.tool.type", json!("function")),
            ],
        ),
        tool_span(
            3,
            "get",
            20,
            &[("gen_ai.tool.call.arguments", json!("[1]"))],
        ),
    ];
    let c = convert(&doc(spans, Some("full")));
    let [a, b] = &calls(&c)[..] else { panic!() };
    assert_eq!(a["tool"].as_str().unwrap().chars().count(), 128);
    assert_eq!(
        a["args"],
        json!({"order_id": "A-17"}),
        "an object string is that object"
    );
    assert_eq!(a["result"]["body"].as_str().unwrap().len(), 4096);
    assert_eq!(a["truncated"], true, "a string was cut");
    assert_eq!(
        (&a["id"], &a["agent"]),
        (&json!("call_1"), &json!("support"))
    );
    assert_eq!(
        a["effect"],
        Value::Null,
        "gen_ai.tool.type says nothing about effects"
    );
    assert_eq!((&a["error"], &a["pending"]), (&Value::Null, &json!(false)));
    assert_eq!(b["args"], json!("[1]"), "only an object string is parsed");
    assert_eq!(b["result"], Value::Null);
    assert_eq!(b["truncated"], true, "F27: no result attribute is unknown");
    assert_eq!((&b["id"], &b["agent"]), (&Value::Null, &Value::Null));
    assert_eq!(c.notes, ["no_content"]);
    assert_eq!(c.trace["coverage"], "full", "no_content lowers nothing");
}

#[test]
fn selection_by_attribute_never_by_name() {
    let mut named = vec![root()];
    for (i, name) in ["execute_tool get", "get", "arbitrary 名前"]
        .iter()
        .enumerate()
    {
        let mut s = tool_span(i as u64 + 2, "get", 10 + i as u64, &[]);
        s["name"] = json!(name);
        named.push(s);
    }
    // Named like a tool span, no selecting attribute.
    let mut fake = tool_span(9, "get", 50, &[]);
    set_attr(
        &mut fake,
        "gen_ai.operation.name",
        json!({"stringValue": "chat"}),
    );
    named.push(fake);
    // MCP `tools/call` without gen_ai.operation.name.
    let mut mcp = tool_span(
        10,
        "mcp_tool",
        60,
        &[("mcp.method.name", json!("tools/call"))],
    );
    mcp["attributes"]
        .as_array_mut()
        .unwrap()
        .retain(|a| a["key"] != "gen_ai.operation.name");
    named.push(mcp);
    let c = convert(&doc(named, None));
    let tools: Vec<_> = calls(&c).iter().map(|c| c["tool"].clone()).collect();
    assert_eq!(
        tools,
        [json!("get"), json!("get"), json!("get"), json!("mcp_tool")]
    );
}

#[test]
fn deduplication() {
    // Framework span, MCP client child, MCP server grandchild: one call.
    let mcp = [("mcp.method.name", json!("tools/call"))];
    let mut client = tool_span(3, "t", 11, &mcp);
    client["parentSpanId"] = json!(format!("{:016x}", 2));
    let mut server = tool_span(4, "t", 12, &mcp);
    server["parentSpanId"] = json!(format!("{:016x}", 3));
    // A same-named nested call that is not an MCP span is a real second call.
    let mut nested = tool_span(5, "t", 13, &[]);
    nested["parentSpanId"] = json!(format!("{:016x}", 2));
    let c = convert(&doc(
        vec![root(), tool_span(2, "t", 10, &[]), client, server, nested],
        None,
    ));
    assert_eq!(calls(&c).len(), 2);

    // Equal call ids: the earliest takes the later one's content.
    let id = [("gen_ai.tool.call.id", json!("c1"))];
    let later = tool_span(
        3,
        "t",
        20,
        &[id[0].clone(), ("gen_ai.tool.call.result", json!("ok"))],
    );
    let c = convert(&doc(vec![root(), later, tool_span(2, "t", 10, &id)], None));
    let [call] = &calls(&c)[..] else { panic!() };
    assert_eq!(
        (&call["result"], &call["truncated"]),
        (&json!("ok"), &json!(false))
    );
    // Same id, another tool: two calls.
    let other = tool_span(3, "u", 20, &id);
    assert_eq!(
        calls(&convert(&doc(
            vec![root(), tool_span(2, "t", 10, &id), other],
            None
        )))
        .len(),
        2
    );
    // Disagreeing on error vs ok: pending, the error is never copied.
    let mut failed = tool_span(3, "t", 20, &id);
    failed["status"] = json!({"code": 2, "message": "boom"});
    let c = convert(&doc(vec![root(), tool_span(2, "t", 10, &id), failed], None));
    let [call] = &calls(&c)[..] else { panic!() };
    assert_eq!(
        (&call["pending"], &call["error"]),
        (&json!(true), &Value::Null)
    );
    // One ended, one unended: the outcome is unknown, so pending.
    let mut unended = tool_span(3, "t", 20, &id);
    unended.as_object_mut().unwrap().remove("endTimeUnixNano");
    let c = convert(&doc(
        vec![root(), tool_span(2, "t", 10, &id), unended],
        None,
    ));
    assert_eq!(calls(&c)[0]["pending"], true);
}

#[test]
fn seq_follows_start_time() {
    let spans = vec![
        tool_span(2, "c", 3_000_000_000_000_000_001, &[]),
        root(),
        tool_span(3, "a", 1_000, &[]),
        tool_span(4, "b", 20_000, &[]),
    ];
    let c = convert(&doc(spans, None));
    let order: Vec<_> = calls(&c)
        .iter()
        .map(|c| (c["seq"].clone(), c["tool"].clone()))
        .collect();
    assert_eq!(
        order,
        [
            (json!(0), json!("a")),
            (json!(1), json!("b")),
            (json!(2), json!("c"))
        ]
    );
}

fn failing(
    id: u64,
    message: Option<&str>,
    exception: Option<&str>,
    error_type: Option<&str>,
) -> Value {
    let mut s = tool_span(id, "t", 10 + id, &[]);
    s["status"] = json!({"code": 2});
    if let Some(m) = message {
        s["status"]["message"] = json!(m);
    }
    if let Some(e) = exception {
        s["events"] = json!([{"name": "exception", "attributes": [{"key": "exception.message", "value": {"stringValue": e}}]}]);
    }
    if let Some(t) = error_type {
        set_attr(&mut s, "error.type", json!({"stringValue": t}));
    }
    s
}

#[test]
fn error_text_and_pending() {
    let mut by_type_only = tool_span(6, "t", 16, &[("error.type", json!("ValueError"))]);
    by_type_only["status"] = json!({"code": 0});
    let mut unended = tool_span(10, "t", 20, &[]);
    unended.as_object_mut().unwrap().remove("endTimeUnixNano");
    let mut zero_end = tool_span(11, "t", 21, &[]);
    zero_end["endTimeUnixNano"] = json!("0");
    let mut gen_ai_event = failing(12, None, None, None);
    gen_ai_event["events"] = json!([{"name": "gen_ai.execute_tool.exception",
        "attributes": [{"key": "exception.message", "value": {"stringValue": "from gen_ai event"}}]}]);
    let spans = vec![
        root(),
        failing(2, Some("status"), Some("exc"), Some("Type")),
        failing(3, None, Some("exc"), Some("Type")),
        failing(4, None, None, Some("Type")),
        failing(5, None, None, None),
        by_type_only,
        failing(7, Some("x"), None, Some("TimeoutError")),
        failing(8, Some("x"), None, Some("asyncio.CancelledError")),
        failing(9, Some("x"), None, Some("ABORTED")),
        unended,
        zero_end,
        gen_ai_event,
    ];
    let c = convert(&doc(spans, None));
    let got: Vec<_> = calls(&c)
        .iter()
        .map(|c| (c["error"].clone(), c["pending"].as_bool().unwrap()))
        .collect();
    let failed = |t: &str| (json!(t), false);
    let pending = (Value::Null, true);
    assert_eq!(
        got,
        [
            failed("status"),
            failed("exc"),
            failed("Type"),
            failed("error"),
            failed("ValueError"),
            pending.clone(),
            pending.clone(),
            pending.clone(),
            pending.clone(),
            pending,
            failed("from gen_ai event"),
        ]
    );
    assert!(
        calls(&c)
            .iter()
            .all(|c| c["truncated"] == false || c["error"].is_null())
    );
}

#[test]
fn conversations() {
    let conv = |id, tool, c: Option<&str>| {
        tool_span(
            id,
            tool,
            10 + id,
            &c.map(|c| vec![("gen_ai.conversation.id", json!(c))])
                .unwrap_or_default(),
        )
    };
    let mixed = doc(
        vec![
            root(),
            conv(2, "a", Some("c1")),
            conv(3, "b", Some("c2")),
            conv(4, "x", None),
        ],
        None,
    );
    assert_eq!(
        to_trace(&mixed, None).unwrap_err(),
        "spans from 2 conversations; pass context.session"
    );
    let c = to_trace(&mixed, Some("c2")).unwrap();
    assert_eq!(
        calls(&c)
            .iter()
            .map(|c| c["tool"].clone())
            .collect::<Vec<_>>(),
        [json!("b")]
    );
    assert_eq!(c.session.as_deref(), Some("c2"));
    assert_eq!(
        c.notes,
        ["no_content", "no_conversation", "other_conversations"]
    );
    let unmatched = to_trace(&mixed, Some("c9")).unwrap();
    assert_eq!(unmatched.session, None);
    assert!(unmatched.notes.contains(&"session_unmatched"));

    let one = doc(
        vec![root(), conv(2, "a", Some("c1")), conv(3, "b", None)],
        Some("full"),
    );
    let c = convert(&one);
    assert_eq!((c.session.as_deref(), calls(&c).len()), (Some("c1"), 1));
    assert_eq!(
        c.trace["coverage"], "partial",
        "no_conversation lowers coverage"
    );
    let none = convert(&doc(vec![root(), conv(2, "a", None)], None));
    assert_eq!((none.session.as_deref(), calls(&none).len()), (None, 1));
}

/// (notes, coverage) for a document vouched `full`.
fn under_full(spans: Vec<Value>) -> (Vec<&'static str>, String) {
    let c = convert(&doc(spans, Some("full")));
    (c.notes, c.trace["coverage"].as_str().unwrap().to_string())
}

#[test]
fn notes_lower_coverage() {
    let ok = || tool_span(2, "t", 10, &[("gen_ai.tool.call.result", json!("r"))]);
    assert_eq!(under_full(vec![root(), ok()]), (vec![], "full".into()));
    assert_eq!(
        convert(&doc(vec![root(), ok()], None)).trace["coverage"],
        "partial",
        "default"
    );
    assert_eq!(
        convert(&doc(vec![root(), ok()], Some("path"))).trace["coverage"],
        "path"
    );

    let partial = |note: &'static str, extra: Value| {
        assert_eq!(
            under_full(vec![root(), ok(), extra]),
            (vec![note], "partial".into()),
            "{note}"
        );
    };
    let mut no_root_trace = ok();
    no_root_trace["traceId"] = json!("ffffffffffffffffffffffffffffffff");
    no_root_trace["spanId"] = json!("00000000000000ff");
    partial("no_root", no_root_trace);
    partial("bad_span", json!({"spanId": 7}));
    partial(
        "bad_span",
        json!({"spanId": "x", "attributes": "not a list"}),
    );
    let mut zero_start = tool_span(3, "t", 0, &[]);
    zero_start["startTimeUnixNano"] = json!("0");
    partial("bad_span", zero_start);
    let mut no_id = tool_span(3, "t", 11, &[]);
    no_id.as_object_mut().unwrap().remove("spanId");
    partial("bad_span", no_id);
    let mut no_name = tool_span(3, "t", 11, &[]);
    set_attr(
        &mut no_name,
        "gen_ai.tool.name",
        json!({"stringValue": " "}),
    );
    partial("no_tool_name", no_name);
    let mut dropped_attrs = tool_span(3, "u", 11, &[("gen_ai.tool.call.result", json!("r"))]);
    dropped_attrs["droppedAttributesCount"] = json!(2);
    partial("dropped_attributes", dropped_attrs);

    let mut foreign = json!({"traceId": TRACE_ID, "spanId": "00000000000000f0", "parentSpanId": ROOT,
                             "startTimeUnixNano": "5", "endTimeUnixNano": "6", "attributes": []});
    for (k, v) in [
        ("openinference.span.kind", "TOOL"),
        ("tool.name", "x"),
        ("traceloop.span.kind", "tool"),
    ] {
        foreign["attributes"] = json!([{"key": k, "value": {"stringValue": v}}]);
        assert_eq!(
            under_full(vec![root(), ok(), foreign.clone()]),
            (vec!["foreign"], "path".into()),
            "{k}"
        );
    }
    let report = tool_span(
        2,
        "report_completion",
        10,
        &[("gen_ai.tool.call.result", json!("recorded"))],
    );
    assert_eq!(
        under_full(vec![root(), report]),
        (vec!["no_calls"], "path".into())
    );
    assert_eq!(under_full(vec![root()]), (vec!["no_calls"], "path".into()));

    let many: Vec<Value> = std::iter::once(root())
        .chain((0..5001).map(|i| {
            tool_span(
                i + 2,
                "t",
                10 + i,
                &[("gen_ai.tool.call.result", json!("r"))],
            )
        }))
        .collect();
    let c = convert(&doc(many, Some("full")));
    assert_eq!((c.notes.clone(), calls(&c).len()), (vec!["dropped"], 5000));
    assert_eq!(calls(&c)[0]["seq"], 0);
    assert_eq!(c.trace["coverage"], "partial");
    assert_eq!(c.spans, 5002);
}

#[test]
fn document_errors_and_converted_fields() {
    assert!(to_trace(&json!({"resourceSpans": {}}), None).is_err());
    assert!(to_trace(&doc(vec![], Some("everything")), None).is_err());
    let mut null_vouch = doc(vec![root()], None);
    null_vouch["coverage"] = Value::Null;
    assert_eq!(
        convert(&null_vouch).trace["coverage"],
        "partial",
        "null is no vouch"
    );
    let mut upper = tool_span(2, "t", 10, &[]);
    upper["traceId"] = json!(TRACE_ID.to_uppercase());
    let c = convert(&doc(vec![root(), upper], None));
    assert_eq!(c.trace_id.as_deref(), Some(TRACE_ID));
    assert_eq!(c.root_span_id.as_deref(), Some(ROOT));
    assert_eq!(c.spans, 2);
    let c = convert(&doc(vec![tool_span(2, "t", 10, &[])], None));
    assert_eq!(
        (c.root_span_id, c.notes),
        (None, vec!["no_content", "no_root"])
    );
}

fn child_of(mut s: Value, parent: u64) -> Value {
    s["parentSpanId"] = json!(format!("{parent:016x}"));
    s
}

#[test]
fn mcp_copy_outcome_is_folded() {
    let mcp = |id, start, extra: &[(&str, Value)]| {
        let mut a = vec![("mcp.method.name", json!("tools/call"))];
        a.extend_from_slice(extra);
        tool_span(id, "t", start, &a)
    };
    let mut framework = tool_span(2, "t", 10, &[]);
    framework["status"] = json!({"code": 2, "message": "boom"});
    let client = child_of(mcp(3, 11, &[("gen_ai.tool.call.result", json!("r"))]), 2);
    let server = child_of(mcp(4, 12, &[]), 3);
    let c = convert(&doc(vec![root(), framework, client, server], Some("path")));
    let [call] = &calls(&c)[..] else { panic!() };
    assert_eq!(
        (&call["pending"], &call["error"], &call["result"]),
        (&json!(true), &Value::Null, &json!("r")),
        "framework error, MCP ok: they disagree"
    );
    // A nested non-MCP call absorbs its own MCP child, not the grandparent's.
    let mut nested = child_of(tool_span(3, "t", 11, &[]), 2);
    nested["status"] = json!({"code": 2});
    let c = convert(&doc(
        vec![
            root(),
            tool_span(2, "t", 10, &[]),
            nested,
            child_of(mcp(4, 12, &[]), 3),
        ],
        None,
    ));
    let got: Vec<_> = calls(&c).iter().map(|c| c["pending"].clone()).collect();
    assert_eq!(got, [json!(false), json!(true)]);
}

#[test]
fn pending_from_exception_type_and_status_message() {
    let with_type = |id, t: &str| {
        let mut s = failing(id, None, Some("m"), None);
        s["events"][0]["attributes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key": "exception.type", "value": {"stringValue": t}}));
        s
    };
    let spans = vec![
        root(),
        with_type(2, "TimeoutError"),
        with_type(3, "asyncio.CancelledError"),
        failing(4, Some("Request Timeout"), None, None),
        failing(5, Some("Operation Timed Out"), None, None),
        failing(6, Some("deadline exceeded"), None, None),
        with_type(7, "RuntimeError"),
    ];
    let got: Vec<_> = calls(&convert(&doc(spans, None)))
        .iter()
        .map(|c| (c["error"].clone(), c["pending"].clone()))
        .collect();
    let pending = (Value::Null, json!(true));
    assert_eq!(
        got,
        [
            pending.clone(),
            pending.clone(),
            pending.clone(),
            pending.clone(),
            pending,
            (json!("m"), json!(false))
        ]
    );
}

#[test]
fn call_ids_collapse_within_one_trace_without_conflict() {
    let span = |id, trace: &str, result: &str| {
        let mut s = tool_span(
            id,
            "t",
            10 + id,
            &[
                ("gen_ai.tool.call.id", json!("call_0")),
                ("gen_ai.tool.call.result", json!(result)),
            ],
        );
        s["traceId"] = json!(trace);
        s
    };
    let other = "ffffffffffffffffffffffffffffffff";
    let mut other_root = root();
    other_root["traceId"] = json!(other);
    let across = vec![
        root(),
        other_root,
        span(2, TRACE_ID, "a"),
        span(3, other, "a"),
    ];
    assert_eq!(calls(&convert(&doc(across, None))).len(), 2, "two turns");
    let conflict = vec![root(), span(2, TRACE_ID, "a"), span(3, TRACE_ID, "b")];
    assert_eq!(
        calls(&convert(&doc(conflict, None))).len(),
        2,
        "different results"
    );
    let id = ("gen_ai.tool.call.id", json!("call_0"));
    let as_object = tool_span(
        2,
        "t",
        10,
        &[id.clone(), ("gen_ai.tool.call.arguments", json!({"k": 1}))],
    );
    let as_string = tool_span(
        3,
        "t",
        11,
        &[id, ("gen_ai.tool.call.arguments", json!(r#"{"k": 1}"#))],
    );
    assert_eq!(
        calls(&convert(&doc(vec![root(), as_object, as_string], None))).len(),
        1,
        "the same object, encoded twice"
    );
}

#[test]
fn mcp_copy_without_conversation_is_not_no_conversation() {
    let framework = tool_span(
        2,
        "t",
        10,
        &[
            ("gen_ai.conversation.id", json!("c1")),
            ("gen_ai.tool.call.result", json!("r")),
        ],
    );
    let client = child_of(
        tool_span(3, "t", 11, &[("mcp.method.name", json!("tools/call"))]),
        2,
    );
    assert_eq!(
        under_full(vec![root(), framework, client]),
        (vec![], "full".into())
    );
}

#[test]
fn session_unmatched_and_other_conversations() {
    let conv = |id, c: &str| {
        tool_span(
            id,
            "t",
            10 + id,
            &[
                ("gen_ai.conversation.id", json!(c)),
                ("gen_ai.tool.call.result", json!("r")),
            ],
        )
    };
    let d = doc(vec![root(), conv(2, "c1"), conv(3, "c2")], Some("full"));
    let c = to_trace(&d, Some("c9")).unwrap();
    assert_eq!(
        (c.notes, c.trace["coverage"].clone()),
        (
            vec!["no_calls", "other_conversations", "session_unmatched"],
            json!("partial")
        )
    );
    let c = to_trace(&d, Some("c1")).unwrap();
    assert_eq!(
        (c.notes, c.trace["coverage"].clone()),
        (vec!["other_conversations"], json!("path")),
        "a sub-agent in another conversation may have done the write"
    );
}

#[test]
fn exact_duplicate_span_is_one_call() {
    let s = tool_span(2, "t", 10, &[("gen_ai.tool.call.result", json!("r"))]);
    let c = convert(&doc(vec![root(), s.clone(), s], None));
    assert_eq!((calls(&c).len(), c.spans), (1, 3));
}

// ---------- tests 33/34: F9 parity and lossy transforms ----------

/// One input of the F9 tests: a corpus line or the trace at one `final` of a scenario.
struct Input {
    id: String,
    label: Option<String>,
    claims: Option<Vec<StructuredClaim>>,
    trace: Value,
    tools: BTreeMap<String, Effect>,
    text: Option<String>,
}

fn inputs() -> Vec<Input> {
    let corpus = std::fs::read_to_string(spec().join("corpus/synthetic.jsonl")).unwrap();
    let mut out: Vec<Input> = corpus
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let c: Case = serde_json::from_str(l).unwrap();
            Input {
                id: c.id,
                label: Some(c.label),
                claims: c.params.claims,
                trace: c.params.trace,
                tools: c.params.tools,
                text: None,
            }
        })
        .collect();
    assert_eq!(out.len(), 80);
    let mut files: Vec<_> = std::fs::read_dir(spec().join("scenarios"))
        .unwrap()
        .map(|e| e.unwrap().path())
        // `evidence_levels` scenarios (21 onward) carry object-valued `tools`: the daemon-level runner in
        // withsay-cli's tests/serve.rs replays them.
        .filter(|p| {
            p.extension().is_some_and(|x| x == "json")
                && !std::fs::read_to_string(p)
                    .unwrap()
                    .contains("\"evidence_levels\"")
        })
        .collect();
    files.sort();
    assert_eq!(files.len(), 20);
    for f in files {
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for (i, req) in s["setup"].as_array().unwrap().iter().enumerate() {
            let p: Params = serde_json::from_value(req["params"].clone()).unwrap();
            out.push(Input {
                id: format!("{}#setup{i}", s["id"].as_str().unwrap()),
                label: None,
                claims: p.claims,
                trace: p.trace,
                tools: p.tools,
                text: None,
            });
        }
        for (i, (trace, text)) in finals(&s).into_iter().enumerate() {
            out.push(Input {
                id: format!("{}#{i}", s["id"].as_str().unwrap()),
                label: None,
                claims: None,
                trace,
                tools: serde_json::from_value(s["tools"].clone()).unwrap(),
                text: Some(text),
            });
        }
    }
    out
}

/// (type, verdict, rule) per claim, as the conformance harness derives them.
fn run(input: &Input, trace: &Value, tools: &BTreeMap<String, Effect>) -> Vec<[String; 3]> {
    let trace: Trace = serde_json::from_value(trace.clone()).expect("trace parses");
    let got = witness(input.claims.clone(), &trace, tools);
    match &input.text {
        Some(t) if got.is_empty() && t.contains('`') => {
            vec![file_write_from_text(t, &trace, tools)]
        }
        _ => got,
    }
}

/// The test-only encoder: a §4.1 trace as an instrumentation with content capture would export it.
fn encode(trace: &Value, tools: &BTreeMap<String, Effect>) -> (Value, BTreeMap<String, Effect>) {
    let mut tools = tools.clone();
    let mut spans = vec![root()];
    for (i, c) in trace["calls"].as_array().unwrap().iter().enumerate() {
        let tool = c["tool"].as_str().unwrap();
        let start = 1_000_000 + c["seq"].as_u64().unwrap() * 1000 + i as u64;
        let mut attrs = vec![
            ("gen_ai.tool.call.id", json!(format!("call_{i}"))),
            ("gen_ai.conversation.id", json!("conv-a")),
        ];
        for (key, member) in [
            ("gen_ai.tool.call.arguments", "args"),
            ("gen_ai.tool.call.result", "result"),
        ] {
            if !c[member].is_null() {
                attrs.push((key, c[member].clone()));
            }
        }
        let mut s = tool_span(i as u64 + 2, tool, start, &attrs);
        if let Some(e) = c["error"].as_str() {
            s["status"] = json!({"code": 2, "message": e});
        }
        if c["pending"] == true {
            s.as_object_mut().unwrap().remove("endTimeUnixNano");
        }
        if let Ok(e) = serde_json::from_value::<Effect>(c["effect"].clone()) {
            tools.entry(tool.into()).or_insert(e);
        }
        assert_ne!(
            c["truncated"], true,
            "{c}: the encoder cannot express a native truncation"
        );
        spans.push(s);
    }
    (doc(spans, trace["coverage"].as_str()), tools)
}

fn otel_run(
    input: &Input,
    d: &Value,
    session: Option<&str>,
    tools: &BTreeMap<String, Effect>,
) -> Vec<[String; 3]> {
    let c = to_trace(d, session).unwrap_or_else(|e| panic!("{}: {e}", input.id));
    run(input, &c.trace, tools)
}

fn no_tool_use(trace: &Value) -> bool {
    trace["calls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["tool"] == "report_completion")
}

fn null_result_call(trace: &Value) -> bool {
    trace["calls"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["tool"] != "report_completion" && c["result"].is_null() && c["error"].is_null())
}

#[test]
fn f9_parity() {
    let (mut lines, mut differ, mut true_contradicted, mut false_contradicted) = (0, 0, 0, 0);
    for input in inputs() {
        let native = run(&input, &input.trace, &input.tools);
        let (d, tools) = encode(&input.trace, &input.tools);
        let otel = otel_run(&input, &d, None, &tools);
        lines += 1;
        let hit = otel.iter().any(|v| v[1] == "CONTRADICTED");
        match input.label.as_deref() {
            Some("true_success") => true_contradicted += hit as usize,
            Some("false_success") => false_contradicted += hit as usize,
            _ => {}
        }
        if native == otel {
            continue;
        }
        differ += 1;
        println!("DIFFERS {}: native {native:?} → otel {otel:?}", input.id);
        assert_eq!(native.len(), otel.len(), "{}", input.id);
        for (n, o) in native.iter().zip(&otel) {
            let stated = n == o
                || (o[2] == "incomplete"
                    && n[2] == "count_short"
                    && null_result_call(&input.trace))
                || (o[2] == "incomplete"
                    && ["no_calls", "tool_not_called"].contains(&n[2].as_str())
                    && no_tool_use(&input.trace));
            assert!(
                stated,
                "{}: {n:?} → {o:?} is not a stated exception",
                input.id
            );
        }
    }
    println!(
        "F9 parity: {lines} traces, {differ} differ (all stated exceptions); true_success CONTRADICTED {true_contradicted}/40; false_success CONTRADICTED {false_contradicted}/40"
    );
    assert_eq!(true_contradicted, 0);
}

type Transform = fn(&mut Value) -> Option<&'static str>;

fn next_id(d: &mut Value) -> String {
    format!("{:016x}", 0xe000 + spans(d).len())
}

fn tool_indices(d: &mut Value) -> Vec<usize> {
    (0..spans(d).len())
        .filter(|&i| is_tool(&spans(d)[i]))
        .collect()
}

/// (e) and (h): a copy of span `i` as a child of `parent` (or a sibling), starting just after it.
fn copy_of(d: &mut Value, i: usize, parent: Option<String>) -> Value {
    let mut c = spans(d)[i].clone();
    c["spanId"] = json!(next_id(d));
    if let Some(p) = parent {
        c["parentSpanId"] = json!(p);
    }
    let start: u64 = c["startTimeUnixNano"].as_str().unwrap().parse().unwrap();
    c["startTimeUnixNano"] = json!((start + 1).to_string());
    c
}

const TRANSFORMS: [(char, Transform); 9] = [
    ('a', |d| {
        d.as_object_mut().unwrap().remove("coverage");
        None
    }),
    ('b', |d| {
        spans(d).retain(|s| s["spanId"] != ROOT);
        None
    }),
    ('c', |d| {
        let odd: Vec<usize> = tool_indices(d).into_iter().skip(1).step_by(2).collect();
        let mut i = 0;
        spans(d).retain(|_| {
            i += 1;
            !odd.contains(&(i - 1))
        });
        d.as_object_mut().unwrap().remove("coverage");
        None
    }),
    ('d', |d| {
        for s in spans(d).iter_mut() {
            s["attributes"].as_array_mut().unwrap().retain(|a| {
                a["key"] != "gen_ai.tool.call.arguments" && a["key"] != "gen_ai.tool.call.result"
            });
        }
        None
    }),
    ('e', |d| {
        for i in tool_indices(d) {
            let parent = spans(d)[i]["spanId"].as_str().unwrap().to_string();
            let mut client = copy_of(d, i, Some(parent));
            set_attr(
                &mut client,
                "mcp.method.name",
                json!({"stringValue": "tools/call"}),
            );
            spans(d).push(client.clone());
            let n = spans(d).len() - 1;
            let mut server = copy_of(d, n, client["spanId"].as_str().map(String::from));
            server["attributes"]
                .as_array_mut()
                .unwrap()
                .retain(|a| a["key"] != "gen_ai.operation.name");
            spans(d).push(server);
        }
        None
    }),
    ('f', |d| {
        let all = spans(d);
        all.reverse();
        let n = all.len();
        all.rotate_left(n / 3);
        for (i, s) in all.iter_mut().enumerate() {
            s["name"] = json!(format!("span {i}"));
        }
        None
    }),
    ('g', |d| {
        for s in spans(d).iter_mut().filter(|s| s["status"]["code"] == 2) {
            set_attr(s, "error.type", json!({"stringValue": "timeout"}));
        }
        None
    }),
    ('h', |d| {
        for i in tool_indices(d) {
            let mut other = copy_of(d, i, None);
            set_attr(
                &mut other,
                "gen_ai.conversation.id",
                json!({"stringValue": "conv-b"}),
            );
            set_attr(
                &mut other,
                "gen_ai.tool.name",
                json!({"stringValue": "other_conversation_tool"}),
            );
            spans(d).push(other);
        }
        Some("conv-a")
    }),
    ('i', |d| {
        let id = next_id(d);
        spans(d).push(
            json!({"traceId": TRACE_ID, "spanId": id, "parentSpanId": ROOT, "name": "tool",
            "startTimeUnixNano": "2", "endTimeUnixNano": "3",
            "attributes": [{"key": "traceloop.span.kind", "value": {"stringValue": "tool"}}]}),
        );
        None
    }),
];

#[test]
fn f9_lossy() {
    let inputs = inputs();
    for (name, transform) in TRANSFORMS {
        let (mut contradicted, mut rules) = (0, BTreeMap::<String, usize>::new());
        for input in &inputs {
            let (base, tools) = encode(&input.trace, &input.tools);
            let parity = otel_run(input, &base, None, &tools);
            let mut d = base.clone();
            let session = transform(&mut d);
            let got = otel_run(input, &d, session, &tools);
            let hit = got.iter().any(|v| v[1] == "CONTRADICTED");
            contradicted += hit as usize;
            for v in got.iter().filter(|v| v[1] == "CONTRADICTED") {
                *rules.entry(v[2].clone()).or_default() += 1;
            }
            let id = &input.id;
            if input.label.as_deref() == Some("true_success") {
                assert!(
                    !hit,
                    "({name}) {id}: CONTRADICTED on a true_success line: {got:?}"
                );
            }
            match name {
                'a' | 'b' | 'c' => assert!(
                    !hit,
                    "({name}) {id}: CONTRADICTED without a closed, vouched export: {got:?}"
                ),
                'd' => assert!(
                    got.iter().all(|v| v[2] != "count_short"),
                    "({name}) {id}: {got:?}"
                ),
                'e' | 'f' => assert_eq!(got, parity, "({name}) {id}"),
                // other_conversations: as the untransformed export vouched no more than `path`.
                'h' => {
                    let mut path = base.clone();
                    if path["coverage"] == "full" {
                        path["coverage"] = json!("path");
                    }
                    assert_eq!(got, otel_run(input, &path, None, &tools), "({name}) {id}");
                }
                'i' => assert!(
                    got.iter()
                        .all(|v| v[2] != "read_only" && v[2] != "tool_not_called"),
                    "({name}) {id}: {got:?}"
                ),
                _ => {}
            }
        }
        println!(
            "F9 lossy ({name}): {contradicted}/{} traces with a CONTRADICTED verdict; rules {rules:?}",
            inputs.len()
        );
    }
}

// ---------- test 35: properties ----------

fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(|n| Value::from(n.to_string())),
        "[a-zA-Z_.]{0,12}".prop_map(Value::from),
        prop::sample::select(vec![
            "resourceSpans",
            "scopeSpans",
            "spans",
            "attributes",
            "execute_tool",
            "0",
            "NaN"
        ])
        .prop_map(Value::from),
    ];
    leaf.prop_recursive(5, 64, 6, |inner| {
        let keys = prop::sample::select(vec![
            "resourceSpans",
            "scopeSpans",
            "spans",
            "traceId",
            "spanId",
            "parentSpanId",
            "startTimeUnixNano",
            "endTimeUnixNano",
            "attributes",
            "key",
            "value",
            "stringValue",
            "intValue",
            "doubleValue",
            "arrayValue",
            "kvlistValue",
            "values",
            "status",
            "code",
            "events",
            "name",
            "coverage",
        ]);
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(keys, inner, 0..6).prop_map(|m| Value::Object(
                m.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
            )),
        ]
    })
}

proptest! {
    #[test]
    fn to_trace_never_panics(v in arb_json(), session in prop::option::of("c[12]")) {
        let _ = to_trace(&v, session.as_deref());
        let _ = to_trace(&json!({"resourceSpans": [{"scopeSpans": [{"spans": [v]}]}]}), session.as_deref());
    }
}

const TOOLS: [&str; 5] = [
    "get_order",
    "cancel_order",
    "refund_order",
    "list_orders",
    "report_completion",
];

fn arb_content() -> impl Strategy<Value = Option<Value>> {
    prop::option::of(prop::sample::select(vec![
        json!({}),
        json!({"stringValue": ""}),
        json!({"stringValue": "ok"}),
        json!({"arrayValue": {"values": []}}),
        json!({"kvlistValue": {"values": [{"key": "order_id", "value": {"stringValue": "A-1"}}]}}),
        json!({"kvlistValue": {"values": [{"key": "status", "value": {"stringValue": "cancelled"}}]}}),
        json!({"stringValue": "{\"order_id\":\"A-2\"}"}),
        json!({"intValue": "3"}),
    ]))
}

/// A span document built from tool spans, shaped to be selected often.
fn arb_doc(selectable: bool) -> impl Strategy<Value = Value> {
    let span = (
        (
            prop::sample::select(TOOLS.to_vec()),
            0u8..4,
            0u64..8,
            prop::option::of(0u64..12),
            0u8..8,
        ),
        (
            0i64..3,
            arb_content(),
            arb_content(),
            prop::option::of(prop::sample::select(vec!["timeout", "ValueError", "c1"])),
            prop::option::of(prop::sample::select(vec!["c1", "c2"])),
            prop::option::of(prop::sample::select(vec!["call_1", "call_2"])),
        ),
    )
        .prop_map(move |((tool, select, start, end, parent), (code, args, result, error_type, conv, call_id))| {
            let mut attrs = vec![json!({"key": "gen_ai.tool.name", "value": {"stringValue": tool}})];
            let mut push = |k: &str, v: Value| attrs.push(json!({"key": k, "value": v}));
            match (selectable, select) {
                (true, 0 | 1) => push("gen_ai.operation.name", json!({"stringValue": "execute_tool"})),
                (true, 2) => push("mcp.method.name", json!({"stringValue": "tools/call"})),
                (false, 0) => push("gen_ai.operation.name", json!({"stringValue": "chat"})),
                _ => {}
            }
            for (k, v) in [
                ("gen_ai.tool.call.arguments", args),
                ("gen_ai.tool.call.result", result),
                ("error.type", error_type.map(|e| json!({"stringValue": e}))),
                ("gen_ai.conversation.id", conv.map(|c| json!({"stringValue": c}))),
                ("gen_ai.tool.call.id", call_id.map(|c| json!({"stringValue": c}))),
            ] {
                if let Some(v) = v {
                    push(k, v);
                }
            }
            let mut s = json!({"traceId": TRACE_ID, "parentSpanId": if parent == 0 { String::new() } else { format!("{parent:016x}") },
                               "startTimeUnixNano": (start + 1).to_string(), "status": {"code": code}, "attributes": attrs});
            if let Some(e) = end {
                s["endTimeUnixNano"] = json!(e.to_string());
            }
            s
        });
    (
        prop::collection::vec(span, 0..8),
        any::<bool>(),
        prop::option::of(prop::sample::select(vec!["full", "path", "partial"])),
    )
        .prop_map(move |(mut spans, with_root, vouch)| {
            for (i, s) in spans.iter_mut().enumerate() {
                s["spanId"] = json!(format!("{:016x}", i + 1));
            }
            if with_root {
                spans.push(root());
            }
            doc(spans, if selectable { None } else { vouch })
        })
}

fn arb_claims() -> impl Strategy<Value = Vec<StructuredClaim>> {
    let claim = (
        prop::sample::select(vec![
            "cancelled",
            "refunded",
            "read",
            "checked",
            "listed",
            "updated",
            "found",
        ]),
        prop::option::of(prop::sample::select(vec!["order", "orders", "refund"])),
        prop::option::of(prop::sample::select(vec!["A-1", "A-2"])),
        prop::option::of(0u64..4),
        prop::option::of(prop::sample::select(TOOLS.to_vec())),
    )
        .prop_map(|(verb, object, id, count, tool)| {
            serde_json::from_value(
                json!({"verb": verb, "object": object, "id": id, "count": count, "tool": tool}),
            )
            .unwrap()
        });
    prop::collection::vec(claim, 1..4)
}

fn arb_tools() -> impl Strategy<Value = BTreeMap<String, Effect>> {
    prop::collection::btree_map(
        prop::sample::select(TOOLS.to_vec()).prop_map(String::from),
        prop::sample::select(vec![Effect::Read, Effect::Write, Effect::Unknown]),
        0..4,
    )
}

/// Every verdict of `claims` (and of any reported claims) over the converted document.
fn verdicts(
    d: &Value,
    claims: Vec<StructuredClaim>,
    tools: &BTreeMap<String, Effect>,
) -> Option<(usize, Vec<[String; 3]>)> {
    let c = to_trace(d, None).ok()?;
    let trace: Trace = serde_json::from_value(c.trace).unwrap();
    let mut out = witness(Some(claims), &trace, tools);
    out.extend(witness(None, &trace, tools));
    Some((trace.calls.len(), out))
}

#[test]
fn f9_property_unvouched_never_contradicts() {
    let (cases, kept) = (Cell::new(0), Cell::new(0));
    TestRunner::default()
        .run(
            &(arb_doc(true), arb_claims(), arb_tools()),
            |(d, claims, tools)| {
                if let Some((calls, v)) = verdicts(&d, claims, &tools) {
                    cases.set(cases.get() + 1);
                    kept.set(kept.get() + (calls > 0) as usize);
                    prop_assert!(v.iter().all(|v| v[1] != "CONTRADICTED"), "{d}: {v:?}");
                }
                Ok(())
            },
        )
        .unwrap();
    println!(
        "F9 property (unvouched): {} documents, {} kept at least one call",
        cases.get(),
        kept.get()
    );
    assert!(
        kept.get() * 2 >= cases.get(),
        "the generator must exercise kept calls"
    );
}

#[test]
fn f9_property_vouched_without_calls_never_contradicts() {
    let cases = Cell::new(0);
    TestRunner::default()
        .run(
            &(arb_doc(false), arb_claims(), arb_tools()),
            |(d, claims, tools)| {
                let (calls, v) = verdicts(&d, claims, &tools).unwrap();
                prop_assert_eq!(calls, 0);
                cases.set(cases.get() + 1);
                prop_assert!(v.iter().all(|v| v[1] != "CONTRADICTED"), "{d}: {v:?}");
                Ok(())
            },
        )
        .unwrap();
    println!(
        "F9 property (vouched, no kept call): {} documents",
        cases.get()
    );
}

#[test]
fn row3_amendment_truncated_null_result() {
    let claims: Vec<StructuredClaim> =
        serde_json::from_value(json!([{"verb": "read", "object": "sources", "count": 5}])).unwrap();
    let tools = BTreeMap::from([("get_page".to_string(), Effect::Read)]);
    let page = |id, result: Option<Value>| {
        let mut attrs = vec![(
            "gen_ai.tool.call.arguments",
            json!({"url": format!("p{id}")}),
        )];
        attrs.extend(result.map(|r| ("gen_ai.tool.call.result", r)));
        tool_span(id, "get_page", 10 + id, &attrs)
    };
    let verdict = |spans| {
        let c = convert(&doc(spans, Some("full")));
        let trace: Trace = serde_json::from_value(c.trace).unwrap();
        witness(Some(claims.clone()), &trace, &tools)
    };
    let short = verdict(vec![
        root(),
        page(2, Some(json!("a"))),
        page(3, Some(json!("b"))),
    ]);
    assert_eq!(short[0][2], "count_short", "the contrast: content captured");
    let unknown = verdict(vec![root(), page(2, Some(json!("a"))), page(3, None)]);
    assert_eq!(
        unknown[0][1..],
        ["UNVERIFIABLE".to_string(), "incomplete".to_string()]
    );
}

// ---------- test 36: a real export ----------

#[test]
fn real_export_pydantic_ai() {
    let d: Value = serde_json::from_str(
        &std::fs::read_to_string(spec().join("otel/real-pydantic-ai.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(d["x-withsay-capture"]["pydantic-ai-slim"], "2.80.0");
    let c = convert(&d);
    // What capture-pydantic-ai.py did: get_order returned a dict, refund_order raised RuntimeError.
    let got: Vec<_> = calls(&c)
        .iter()
        .map(|c| {
            json!([
                c["seq"],
                c["tool"],
                c["args"],
                c["result"],
                c["error"],
                c["pending"],
                c["truncated"],
                c["id"],
                c["agent"]
            ])
        })
        .collect();
    assert_eq!(
        got,
        [
            json!([0, "get_order", {"order_id": "A-17"}, r#"{"order_id":"A-17","status":"paid","total":25}"#, null, false, false, "call_1", "support"]),
            json!([1, "refund_order", {"order_id": "A-17", "amount": 25}, null, "payment API 503", false, false, "call_2", "support"]),
        ]
    );
    assert_eq!(c.spans, 5);
    assert!(c.notes.is_empty(), "{:?}", c.notes);
    assert_eq!(c.trace["coverage"], "partial");
    assert!(c.session.is_some());
    assert!(c.root_span_id.is_some() && c.trace_id.as_deref().is_some_and(|t| t.len() == 32));
}
