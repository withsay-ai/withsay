use super::*;
use proptest::prelude::*;

fn opts() -> Options {
    Options {
        upstream: vec!["x".into()],
        session: "s".into(),
        ..Options::default()
    }
}

fn client(s: &mut State, line: Value) -> FromClient {
    s.client_line(line.to_string().as_bytes())
}

fn upstream(s: &mut State, line: Value) -> Option<Value> {
    s.upstream_line(line.to_string().as_bytes())
        .map(|l| serde_json::from_slice(&l).unwrap())
}

fn call(id: Value, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

fn ok(id: Value, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}]}})
}

fn calls(s: &State) -> Vec<Value> {
    s.witness_params()["trace"]["calls"]
        .as_array()
        .unwrap()
        .clone()
}

fn report(s: &mut State, id: Value) -> (bool, Value) {
    match client(s, call(id, REPORT_TOOL, json!({"claims": []}))) {
        FromClient::Report { modern, params, .. } => (modern, params),
        FromClient::Forward => panic!("report_completion was forwarded"),
    }
}

#[test]
fn operator_sources_ground_the_report_text_only() {
    // Without --source nothing changes, even when the agent sends its own "sources".
    let agent = json!({"claims": [{"verb": "read", "object": "report", "text": "Revenue grew 12%"}],
                       "sources": [{"name": "mine", "text": "Revenue grew 12%"}]});
    let mut s = State::new(&opts());
    let FromClient::Report { params, .. } =
        client(&mut s, call(json!(1), REPORT_TOOL, agent.clone()))
    else {
        panic!()
    };
    assert!(params.get("sources").is_none() && params.get("text").is_none());

    let mut o = opts();
    o.sources = vec![("q3.txt".into(), "Revenue grew 8%.".into())];
    let mut s = State::new(&o);
    // A report with no sentence to ground is witnessed exactly as without sources.
    let (_, params) = report(&mut s, json!(1));
    assert!(params.get("sources").is_none() && params.get("text").is_none());
    let FromClient::Report { params, .. } = client(&mut s, call(json!(2), REPORT_TOOL, agent))
    else {
        panic!()
    };
    assert_eq!(params["text"], "Revenue grew 12%");
    // The operator's document only: the agent's "sources" argument is never a source (G13).
    assert_eq!(
        params["sources"],
        json!([{"name": "q3.txt", "text": "Revenue grew 8%."}])
    );
}

#[test]
fn ids_are_raw_json_values_and_per_direction() {
    let mut s = State::new(&opts());
    client(&mut s, call(json!(1), "a", json!({})));
    client(&mut s, call(json!("1"), "b", json!({})));
    // A legacy server request reusing id 1, and the client's response to it, touch nothing.
    assert!(
        upstream(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 1, "method": "elicitation/create", "params": {}})
        )
        .is_none()
    );
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 1, "result": {"action": "decline"}}),
    );
    upstream(
        &mut s,
        json!({"jsonrpc": "2.0", "id": "1", "error": {"code": -32602, "message": "bad"}}),
    );
    upstream(&mut s, ok(json!(1), "done"));
    let c = calls(&s);
    assert_eq!(
        (c[0]["tool"].as_str(), &c[0]["result"], &c[0]["error"]),
        (Some("a"), &json!("done"), &Value::Null)
    );
    assert_eq!(
        (c[1]["tool"].as_str(), &c[1]["error"]),
        (Some("b"), &json!("-32602: bad"))
    );
    assert_eq!(c[1]["id"], "\"1\"");
}

#[test]
fn reused_id_after_completion_maps_to_the_new_request() {
    let mut s = State::new(&opts());
    client(&mut s, call(json!(5), "a", json!({})));
    upstream(&mut s, ok(json!(5), "first"));
    client(&mut s, json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}));
    // The ping's response must not be read as a tools/call outcome.
    upstream(&mut s, json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    client(&mut s, call(json!(5), "b", json!({})));
    upstream(&mut s, ok(json!(5), "second"));
    let c = calls(&s);
    assert_eq!(
        (c[0]["result"].as_str(), c[1]["result"].as_str()),
        (Some("first"), Some("second"))
    );
}

#[test]
fn classification_hints_and_overrides() {
    let mut o = opts();
    o.read = vec!["lookup".into(), "both".into()];
    o.write = vec!["get_secret".into(), "both".into()];
    let mut s = State::new(&o);
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 0, "method": "tools/list"}),
    );
    let tools = json!([
        {"name": "get_order", "annotations": {"readOnlyHint": true}},
        {"name": "get_secret", "annotations": {"readOnlyHint": true}},
        {"name": "flaky", "annotations": {"readOnlyHint": "true"}},
        {"name": "refund", "annotations": {"readOnlyHint": false}},
        {"name": "wipe", "annotations": {"destructiveHint": true}},
        {"name": "plain"}]);
    upstream(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"tools": tools}}),
    );
    for (i, t) in [
        "get_order",
        "get_secret",
        "flaky",
        "refund",
        "wipe",
        "plain",
        "never_listed",
        "lookup",
        "both",
    ]
    .iter()
    .enumerate()
    {
        client(&mut s, call(json!(i + 1), t, json!({})));
    }
    let effects: Vec<_> = calls(&s).iter().map(|c| c["effect"].clone()).collect();
    // No flag and no positive hint: null, so the daemon classifies the name (§4.3), never a blanket write.
    let n = Value::Null;
    assert_eq!(
        effects,
        [
            json!("read"),
            json!("write"),
            n.clone(),
            n.clone(),
            json!("write"),
            n.clone(),
            n,
            json!("read"),
            json!("write")
        ]
    );
}

#[test]
fn tools_list_injects_once_on_the_last_page_only() {
    let mut s = State::new(&opts());
    // Not asked by the client: untouched.
    assert!(
        upstream(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 9, "result": {"tools": []}})
        )
        .is_none()
    );
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    );
    let page1 = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "a", "annotations": {"readOnlyHint": true}}], "nextCursor": "c"}});
    assert!(upstream(&mut s, page1).is_none());
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {"cursor": "c"}}),
    );
    let page2 = json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "b"}], "ttlMs": 5, "cacheScope": "public", "resultType": "complete"}});
    let out = upstream(&mut s, page2).unwrap();
    let names: Vec<_> = out["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["b", REPORT_TOOL]);
    assert_eq!(out["result"]["ttlMs"], 5);
    assert_eq!(
        out["result"]["tools"][1]["inputSchema"],
        serde_json::from_str::<Value>(REPORT_SCHEMA).unwrap()
    );
    assert_eq!(
        out["result"]["tools"][1]["annotations"],
        json!({"readOnlyHint": true})
    );
    // Page 1's hints survive page 2.
    client(&mut s, call(json!(3), "a", json!({})));
    assert_eq!(calls(&s)[0]["effect"], "read");
    // The response was consumed: a duplicate is not rewritten.
    assert!(
        upstream(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": []}})
        )
        .is_none()
    );
}

#[test]
fn upstream_owning_report_completion_disables_the_proxy_tool() {
    let mut s = State::new(&opts());
    report(&mut s, json!(1)); // not yet known to be the upstream's: answered
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let r = json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": REPORT_TOOL}]}});
    assert!(upstream(&mut s, r).is_none());
    assert!(matches!(
        client(&mut s, call(json!(3), REPORT_TOOL, json!({}))),
        FromClient::Forward
    ));
    assert_eq!(calls(&s).last().unwrap()["effect"], Value::Null);
}

#[test]
fn a_new_tools_list_keeps_report_ownership_until_its_last_page_arrives() {
    let mut s = State::new(&opts());
    let list = |id: u64, cursor: Option<&str>| match cursor {
        Some(c) => {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {"cursor": c}})
        }
        None => json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"}),
    };
    client(&mut s, list(1, None));
    let owned = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": REPORT_TOOL}]}});
    assert!(upstream(&mut s, owned).is_none());
    let forwarded = |s: &mut State, id: u64| {
        matches!(
            client(s, call(json!(id), REPORT_TOOL, json!({}))),
            FromClient::Forward
        )
    };
    // Re-listing: the request alone, and a first page without the tool, change nothing.
    client(&mut s, list(2, None));
    assert!(forwarded(&mut s, 3));
    let page1 =
        json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": [{"name": "a"}], "nextCursor": "c"}});
    assert!(upstream(&mut s, page1).is_none());
    assert!(forwarded(&mut s, 4));
    client(&mut s, list(5, Some("c")));
    let page2 = json!({"jsonrpc": "2.0", "id": 5, "result": {"tools": [{"name": REPORT_TOOL}]}});
    assert!(upstream(&mut s, page2).is_none());
    assert!(forwarded(&mut s, 6));
    // A complete listing without it hands the tool back to the proxy.
    client(&mut s, list(7, None));
    let gone = json!({"jsonrpc": "2.0", "id": 7, "result": {"tools": [{"name": "a"}]}});
    assert!(upstream(&mut s, gone).is_some());
    assert!(!forwarded(&mut s, 8));
}

#[test]
fn report_call_is_in_the_trace_and_era_follows_the_request() {
    let mut s = State::new(&opts());
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"clientInfo": {"name": "legacy-client"}}}),
    );
    let (modern, params) = report(&mut s, json!(1));
    assert!(!modern);
    assert_eq!(
        params["context"],
        json!({"harness": "mcp", "session": "s", "tiers": [0], "agent_id": "legacy-client"})
    );
    assert_eq!(params["trace"]["coverage"], "path");
    assert_eq!(params["trace"]["calls"][0]["tool"], REPORT_TOOL);
    assert_eq!(params["trace"]["calls"][0]["pending"], false);
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "modern"}});
    let req = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": REPORT_TOOL, "arguments": {}, "_meta": meta}});
    let FromClient::Report { modern, params, .. } = client(&mut s, req) else {
        panic!()
    };
    assert!(modern);
    assert_eq!(params["context"]["agent_id"], "modern");
}

#[test]
fn answer_shapes() {
    let parse = |b: Vec<u8>| serde_json::from_slice::<Value>(&b).unwrap();
    let w = json!({"verdicts": [{}, {}], "instruction": null});
    let a = parse(answer(&json!(7), false, Ok(w.clone())));
    assert_eq!(a["id"], 7);
    assert_eq!(a["result"]["isError"], false);
    assert_eq!(
        a["result"]["content"][0]["text"],
        "withsay: 2 claims checked against your tool calls; none contradicted."
    );
    assert_eq!(a["result"]["structuredContent"], w);
    assert!(a["result"].get("resultType").is_none());
    let a = parse(answer(
        &json!("x"),
        true,
        Ok(json!({"verdicts": [{}], "instruction": "fix it"})),
    ));
    assert_eq!(
        (
            &a["result"]["isError"],
            &a["result"]["content"][0]["text"],
            &a["result"]["resultType"]
        ),
        (&json!(true), &json!("fix it"), &json!("complete"))
    );
    let a = parse(answer(&json!(1), false, Err("not initialised".into())));
    assert_eq!(
        a["result"],
        json!({"content": [{"type": "text", "text": "withsay: not recorded (not initialised)"}], "isError": false})
    );
}

#[test]
fn outcomes_from_call_results() {
    let mut s = State::new(&opts());
    for i in 0..6 {
        client(&mut s, call(json!(i), "t", json!({})));
    }
    let blocks = json!([{"type": "text", "text": "a"}, {"type": "image", "data": "", "mimeType": "image/png"}, {"type": "text", "text": "b"}]);
    upstream(
        &mut s,
        json!({"id": 0, "result": {"content": blocks, "isError": true}}),
    );
    upstream(
        &mut s,
        json!({"id": 1, "result": {"content": [], "structuredContent": [1, 2], "resultType": "complete"}}),
    );
    upstream(
        &mut s,
        json!({"id": 2, "result": {"content": [{"type": "image", "data": "", "mimeType": "image/png"}]}}),
    );
    upstream(&mut s, json!({"id": 3, "result": {"content": []}}));
    upstream(
        &mut s,
        json!({"id": 4, "result": {"resultType": "something_new"}}),
    );
    upstream(
        &mut s,
        json!({"id": 5, "error": {"code": -32000, "message": "server fault"}}),
    );
    let c = calls(&s);
    assert_eq!(
        (&c[0]["error"], c[0]["pending"].as_bool()),
        (&json!("a\nb"), Some(false))
    );
    assert_eq!(c[1]["result"], json!([1, 2]));
    assert_eq!(c[2]["result"][0]["type"], "image");
    assert_eq!(
        (&c[3]["result"], &c[3]["pending"]),
        (&Value::Null, &json!(false))
    );
    assert_eq!(c[4]["pending"], true);
    assert_eq!(c[5]["error"], "-32000: server fault");
}

#[test]
fn mrtr_retry_replaces_the_input_required_call() {
    let mut s = State::new(&opts());
    client(&mut s, call(json!(1), "book", json!({"room": "R1"})));
    upstream(
        &mut s,
        json!({"id": 1, "result": {"resultType": "input_required", "inputRequests": {"k": {}}}}),
    );
    // Different arguments: a new call, not the retry.
    let other = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "book", "arguments": {"room": "R2"}, "inputResponses": {}}});
    client(&mut s, other);
    let retry = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "book", "arguments": {"room": "R1"}, "inputResponses": {"k": {}}}});
    client(&mut s, retry);
    upstream(&mut s, ok(json!(3), "booked"));
    let c = calls(&s);
    assert_eq!(c.len(), 2);
    assert_eq!(
        (&c[0]["seq"], &c[0]["result"], &c[0]["pending"], &c[0]["id"]),
        (&json!(0), &json!("booked"), &json!(false), &json!("3"))
    );
    assert_eq!(c[1]["pending"], true);
}

#[test]
fn modern_task_closed_by_tasks_get_and_notification() {
    let mut s = State::new(&opts());
    client(&mut s, call(json!(1), "slow", json!({})));
    client(&mut s, call(json!(2), "slower", json!({})));
    client(&mut s, call(json!(3), "slowest", json!({})));
    upstream(
        &mut s,
        json!({"id": 1, "result": {"resultType": "task", "taskId": "t1", "status": "working", "content": []}}),
    );
    upstream(
        &mut s,
        json!({"id": 2, "result": {"resultType": "task", "taskId": "t2", "status": "working"}}),
    );
    upstream(
        &mut s,
        json!({"id": 3, "result": {"resultType": "task", "taskId": "t3", "status": "working"}}),
    );
    assert!(calls(&s).iter().all(|c| c["pending"] == true));
    client(
        &mut s,
        json!({"id": 4, "method": "tasks/get", "params": {"taskId": "t1"}}),
    );
    upstream(
        &mut s,
        json!({"id": 4, "result": {"taskId": "t1", "status": "working", "resultType": "complete"}}),
    );
    assert_eq!(calls(&s)[0]["pending"], true);
    client(
        &mut s,
        json!({"id": 5, "method": "tasks/get", "params": {"taskId": "t1"}}),
    );
    let done = json!({"taskId": "t1", "status": "completed", "result": {"content": [{"type": "text", "text": "report"}]}, "resultType": "complete"});
    upstream(&mut s, json!({"id": 5, "result": done}));
    client(
        &mut s,
        json!({"id": 6, "method": "tasks/get", "params": {"taskId": "t2"}}),
    );
    upstream(
        &mut s,
        json!({"id": 6, "result": {"taskId": "t2", "status": "failed", "error": {"code": -32603, "message": "boom"}}}),
    );
    upstream(
        &mut s,
        json!({"method": "notifications/tasks", "params": {"taskId": "t3", "status": "completed", "result": {"content": [], "isError": true}}}),
    );
    let c = calls(&s);
    assert_eq!(
        (&c[0]["result"], &c[0]["pending"]),
        (&json!("report"), &json!(false))
    );
    assert_eq!(c[1]["error"], "-32603: boom");
    assert_eq!(
        (&c[2]["error"], &c[2]["pending"]),
        (&json!(""), &json!(false))
    );
}

#[test]
fn legacy_task_is_pending_until_tasks_result() {
    let mut s = State::new(&opts());
    client(
        &mut s,
        json!({"id": 1, "method": "tools/call", "params": {"name": "slow", "arguments": {}, "task": {"ttl": 60000}}}),
    );
    upstream(
        &mut s,
        json!({"id": 1, "result": {"task": {"taskId": "L1", "status": "working"}}}),
    );
    assert_eq!(
        calls(&s)[0]["pending"],
        true,
        "a legacy task acceptance is not a completed call"
    );
    client(
        &mut s,
        json!({"id": 2, "method": "tasks/get", "params": {"taskId": "L1"}}),
    );
    upstream(
        &mut s,
        json!({"id": 2, "result": {"taskId": "L1", "status": "completed"}}),
    );
    assert_eq!(calls(&s)[0]["pending"], true);
    client(
        &mut s,
        json!({"id": 3, "method": "tasks/result", "params": {"taskId": "L1"}}),
    );
    upstream(
        &mut s,
        json!({"id": 3, "result": {"content": [{"type": "text", "text": "ok"}], "_meta": {}}}),
    );
    assert_eq!(calls(&s)[0]["result"], "ok");
}

#[test]
fn cancelled_call_stays_pending_and_a_late_response_still_counts() {
    let mut s = State::new(&opts());
    client(&mut s, call(json!(1), "send", json!({})));
    client(
        &mut s,
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}),
    );
    assert_eq!(calls(&s)[0]["pending"], true);
    upstream(&mut s, ok(json!(1), "sent anyway"));
    assert_eq!(calls(&s)[0]["result"], "sent anyway");
}

#[test]
fn long_strings_are_cut_by_chars() {
    let mut s = State::new(&opts());
    let long = "é".repeat(MAX_STR + 10);
    client(&mut s, call(json!(1), "t", json!({"body": long})));
    upstream(&mut s, ok(json!(1), &long));
    let c = &calls(&s)[0];
    assert_eq!(c["args"]["body"].as_str().unwrap().chars().count(), MAX_STR);
    assert_eq!(c["result"].as_str().unwrap().chars().count(), MAX_STR);
    assert_eq!(c["truncated"], true);
}

#[test]
fn history_is_written_private_but_never_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    let mcp = dir.path().join("mcp");
    std::fs::create_dir(&mcp).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Created 0755 by an older withsay (or by the CLI): tightened on first write.
        std::fs::set_permissions(&mcp, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut o = opts();
    o.history = Some(mcp.join("s.jsonl"));
    let mut s = State::new(&o);
    client(&mut s, call(json!(1), "get_order", json!({"id": "A-17"})));
    client(&mut s, call(json!(2), "lost", json!({})));
    upstream(&mut s, ok(json!(1), "paid"));
    s.finish();
    assert_eq!(
        std::fs::read_to_string(o.history.as_ref().unwrap())
            .unwrap()
            .lines()
            .count(),
        2
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(o.history.as_ref().unwrap()), 0o600);
        assert_eq!(mode(&mcp), 0o700);
    }
    // A later proxy with the same argv (same history file) starts empty: an earlier session's
    // calls must not match this session's claims.
    let mut s = State::new(&o);
    let (_, params) = report(&mut s, json!(3));
    let c = params["trace"]["calls"].as_array().unwrap();
    assert_eq!(
        (c.len(), &c[0]["seq"], &c[0]["tool"]),
        (1, &json!(0), &json!(REPORT_TOOL))
    );
    assert_eq!(params["trace"]["coverage"], "path");
}

#[test]
fn schema_matches_the_canonical_file_when_present() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/report_completion.schema.json"
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    }; // written by agent T; may not exist yet
    let canonical: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        canonical,
        serde_json::from_str::<Value>(REPORT_SCHEMA).unwrap()
    );
}

proptest! {
    /// No arbitrary line is ever answered locally or rewritten, whatever state precedes it.
    #[test]
    fn arbitrary_lines_are_never_answered_or_rewritten(lines in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..200), 0..20)) {
        let mut s = State::new(&opts());
        for l in &lines {
            prop_assert!(matches!(s.client_line(l), FromClient::Forward));
            prop_assert!(s.upstream_line(l).is_none());
        }
    }
}
