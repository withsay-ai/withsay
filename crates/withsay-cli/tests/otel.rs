//! OTel ingest and emit through the real binary (frameworks.md §14.2, §14.4; tests 37–40).
//! Temp env only; the only network is a `TcpListener` on 127.0.0.1 owned by the test.
#![cfg(unix)] // the daemon helper speaks over a Unix socket

mod common;

use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SEMCONV: &str = "semantic-conventions-genai/v0.1.0";
const TRACE: &str = "5b8efff798038103d269b633813fc60c";
const ROOT: &str = "eee19b7ec3c1b173";
/// Appears only in tool arguments, results and error text; must never be emitted.
const MARKER: &str = "zq-marker-7c1f";

// ---------------------------------------------------------------- OTLP fixtures (§14.2)

fn attr(k: &str, v: Value) -> Value {
    json!({"key": k, "value": v})
}

fn sv(s: &str) -> Value {
    json!({"stringValue": s})
}

/// A closed root span of `TRACE`.
fn root() -> Value {
    json!({"traceId": TRACE, "spanId": ROOT, "parentSpanId": "", "name": "invoke_agent", "kind": 1,
           "startTimeUnixNano": "1765432100000000000", "endTimeUnixNano": "1765432101000000000",
           "attributes": [attr("gen_ai.operation.name", sv("invoke_agent"))], "status": {}})
}

/// An `execute_tool` span with captured arguments; `Ok(result)` or `Err(status message)`.
fn tool_span(id: &str, n: u64, tool: &str, conv: &str, result: Result<Value, &str>) -> Value {
    let args = json!({"kvlistValue": {"values": [attr("order_id", sv("A-17")), attr("note", sv(MARKER))]}});
    let mut attrs = vec![
        attr("gen_ai.operation.name", sv("execute_tool")),
        attr("gen_ai.tool.name", sv(tool)),
        attr("gen_ai.tool.call.id", sv(&format!("call_{id}"))),
        attr("gen_ai.conversation.id", sv(conv)),
        attr("gen_ai.tool.call.arguments", args),
    ];
    let status = match result {
        Ok(r) => {
            attrs.push(attr("gen_ai.tool.call.result", sv(&r.to_string())));
            json!({})
        }
        Err(m) => json!({"code": 2, "message": m}),
    };
    let start = 1765432100000000000 + n * 1_000_000;
    json!({"traceId": TRACE, "spanId": id, "parentSpanId": ROOT, "name": format!("execute_tool {tool}"),
           "kind": 1, "startTimeUnixNano": start.to_string(), "endTimeUnixNano": (start + 40_000_000).to_string(),
           "attributes": attrs, "status": status})
}

fn otlp(spans: Vec<Value>, coverage: Option<&str>) -> Value {
    let mut d = json!({"resourceSpans": [{"resource": {"attributes": [attr("service.name", sv("agent"))]},
                       "scopeSpans": [{"scope": {"name": "test"}, "spans": spans}]}]});
    if let Some(c) = coverage {
        d["coverage"] = json!(c);
    }
    d
}

fn get_order(conv: &str) -> Value {
    tool_span(
        "a000000000000001",
        1,
        "get_order",
        conv,
        Ok(json!({"id": "A-17", "status": "paid", "memo": MARKER})),
    )
}

fn refund_claim() -> Value {
    json!([{"verb": "refunded", "object": "order", "id": "A-17"}])
}

fn tools() -> Value {
    json!({"get_order": "read", "refund_order": "write"})
}

fn verdict(r: &Value) -> (String, String) {
    let v = &r["verdicts"][0];
    (
        v["verdict"].as_str().unwrap_or_default().into(),
        v["rule"].as_str().unwrap_or_default().into(),
    )
}

fn error_message(c: &mut Client, params: Value) -> String {
    let r = c.call("witness", params);
    assert_eq!(r["error"]["code"], json!("bad_request"), "{r}");
    r["error"]["message"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------- 37: ingest

#[test]
fn native_traces_are_unchanged_and_bad_otlp_is_a_bad_request() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let trace = json!({"coverage": "full", "calls": [call(0, "get_order", json!({"order_id": "A-17"}), json!({"id": "A-17"}))]});
    let r = c.ok(
        "witness",
        json!({"claims": refund_claim(), "trace": trace, "tools": tools(), "context": ctx("n-1")}),
    );
    let keys: Vec<&String> = r.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "claims_source",
            "contradicted",
            "instruction",
            "recorded",
            "trace_sha256",
            "verdicts"
        ]
    );
    assert_eq!(verdict(&r), ("CONTRADICTED".into(), "read_only".into()));
    let m = error_message(
        &mut c,
        json!({"claims": refund_claim(), "trace": {"resourceSpans": {}}}),
    );
    assert!(m.starts_with("params.trace: "), "{m}");
}

#[test]
fn otlp_ingest_end_to_end() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();

    // Read only, vouched full, no context.session: the conversation id becomes the session.
    let doc = otlp(vec![root(), get_order("thread-1")], Some("full"));
    let r = c.ok(
        "witness",
        json!({"claims": refund_claim(), "trace": doc, "tools": tools()}),
    );
    assert_eq!(verdict(&r), ("CONTRADICTED".into(), "read_only".into()));
    assert_eq!(
        r["otel"],
        json!({"semconv": SEMCONV, "spans": 2, "calls": 1, "coverage": "full", "notes": []})
    );
    assert_eq!(r["trace_sha256"].as_str().unwrap().len(), 64);
    let e = c.ok("errata", json!({"session": "thread-1"}));
    assert_eq!(e["errata"][0]["claim_id"], r["verdicts"][0]["claim_id"]);

    // The same unvouched: partial, so no contradiction and no erratum.
    let doc = otlp(vec![root(), get_order("thread-2")], None);
    let r = c.ok(
        "witness",
        json!({"claims": refund_claim(), "trace": doc, "tools": tools()}),
    );
    assert_eq!(verdict(&r), ("UNVERIFIABLE".into(), "incomplete".into()));
    assert_eq!(r["verdicts"][0]["erratum_id"], Value::Null);
    assert_eq!(r["otel"]["coverage"], json!("partial"));

    // A failed call, a claim naming its tool, vouched path.
    let failed = tool_span(
        "a000000000000002",
        2,
        "refund_order",
        "thread-3",
        Err("payment API 503"),
    );
    let doc = otlp(vec![root(), get_order("thread-3"), failed], Some("path"));
    let claim =
        json!([{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}]);
    let r = c.ok(
        "witness",
        json!({"claims": claim, "trace": doc, "tools": tools()}),
    );
    assert_eq!(verdict(&r), ("CONTRADICTED".into(), "all_failed".into()));
    assert_eq!(r["otel"]["calls"], json!(2));

    // Two conversations without context.session; resourceSpans not an array.
    let doc = otlp(
        vec![root(), get_order("a"), {
            let mut s = get_order("b");
            s["spanId"] = json!("a000000000000003");
            s
        }],
        None,
    );
    let m = error_message(&mut c, json!({"claims": refund_claim(), "trace": doc}));
    assert!(
        m.starts_with("params.trace: spans from 2 conversations"),
        "{m}"
    );
    let m = error_message(
        &mut c,
        json!({"claims": refund_claim(), "trace": {"resourceSpans": {}}}),
    );
    assert!(m.starts_with("params.trace: "), "{m}");
    verify(&env, &p);
}

// ---------------------------------------------------------------- 38: off by default

/// Every path under `dir`, `.withsay` excluded.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.file_name().is_some_and(|n| n == ".withsay") {
            continue;
        }
        if p.is_dir() {
            out.extend(files(&p));
        }
        out.push(p);
    }
    out.sort();
    out
}

#[test]
fn emit_is_off_by_default_and_ignores_otel_variables() {
    let env = Env::new();
    let p = project(&env, false);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let traces = format!("{url}/v1/traces");
    let before = files(&env.root());
    let vars = [
        ("OTEL_EXPORTER_OTLP_ENDPOINT", url.as_str()),
        ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", traces.as_str()),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json"),
    ];
    let d = Daemon::start_with(&env, &p, &[], &vars, Stdio::inherit());
    let mut c = d.client();
    let trace = json!({"coverage": "full", "calls": [call(0, "get_order", json!({"order_id": "A-17"}), json!({"id": "A-17"}))]});
    let r = c.ok(
        "witness",
        json!({"claims": refund_claim(), "trace": trace, "tools": tools(), "context": ctx("s")}),
    );
    assert_eq!(r["verdicts"].as_array().unwrap().len(), 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        l.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the daemon connected to an OTEL_* endpoint"
    );
    assert_eq!(files(&env.root()), before);
}

/// A 127.0.0.1 listener that must never be connected to, and its URL.
fn idle() -> (TcpListener, String) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    (l, url)
}

#[test]
fn emit_endpoint_ignores_proxy_variables_and_redirects() {
    let env = Env::new();
    let p = project(&env, false);
    let (proxy, proxy_url) = idle();
    let (elsewhere, elsewhere_url) = idle();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/traces", l.local_addr().unwrap());
    let rx = collector(
        l,
        format!("302 Found\r\nLocation: {elsewhere_url}/v1/traces"),
    );
    let vars = [
        ("HTTP_PROXY", proxy_url.as_str()),
        ("HTTPS_PROXY", proxy_url.as_str()),
        ("ALL_PROXY", proxy_url.as_str()),
    ];
    let log = env.root().join("stderr.txt");
    let d = Daemon::start_with(
        &env,
        &p,
        &["--otel-endpoint", &url],
        &vars,
        Stdio::from(std::fs::File::create(&log).unwrap()),
    );
    d.client().ok("witness", shape_requests().remove(0).0);
    let (line, _, _) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(line.starts_with("POST /v1/traces HTTP/1."), "{line}");
    std::thread::sleep(Duration::from_millis(500));
    for (l, what) in [(proxy, "the proxy"), (elsewhere, "the redirect target")] {
        assert_eq!(
            l.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "the daemon connected to {what}"
        );
    }
    drop(d);
    let err = std::fs::read_to_string(&log).unwrap();
    assert!(err.contains("--otel-endpoint: status 302"), "{err}");
}

// ---------------------------------------------------------------- 39: shape

fn s_attr(k: &str, v: &str) -> Value {
    json!({"key": k, "value": {"stringValue": v}})
}
fn i_attr(k: &str, v: u64) -> Value {
    json!({"key": k, "value": {"intValue": v.to_string()}})
}
fn b_attr(k: &str, v: bool) -> Value {
    json!({"key": k, "value": {"boolValue": v}})
}

/// The §14.4 event attributes for one verdict of a witness result, written from the table.
fn expected_event(v: &Value) -> Vec<Value> {
    let s = |k: &str| v[k].as_str().unwrap();
    let mut a = vec![
        s_attr("gen_ai.evaluation.name", &format!("withsay.{}", s("probe"))),
        s_attr("gen_ai.evaluation.score.label", s("verdict")),
    ];
    match s("verdict") {
        "VERIFIED" => {
            a.push(json!({"key": "gen_ai.evaluation.score.value", "value": {"doubleValue": 1.0}}))
        }
        "CONTRADICTED" => {
            a.push(json!({"key": "gen_ai.evaluation.score.value", "value": {"doubleValue": 0.0}}))
        }
        _ => {}
    }
    let explanation = match v["rule"].as_str() {
        Some("all_failed") => "every matching call returned an error",
        _ => s("reason"),
    };
    a.push(s_attr("gen_ai.evaluation.explanation", explanation));
    a.push(s_attr("withsay.claim.id", s("claim_id")));
    a.push(s_attr("withsay.claim.type", s("type")));
    a.push(s_attr("withsay.claim.excerpt", s("excerpt")));
    if let Some(r) = v["rule"].as_str() {
        a.push(s_attr("withsay.rule", r));
    }
    a.push(i_attr("withsay.tier", v["tier"].as_u64().unwrap()));
    if let Some(r) = v["receipt"].as_str() {
        a.push(s_attr("withsay.receipt", r));
    }
    if let Some(e) = v["erratum_id"].as_str() {
        a.push(s_attr("withsay.erratum.id", e));
    }
    a.push(b_attr("withsay.repeat", v["repeat"].as_bool().unwrap()));
    a
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn nanos(v: &Value) -> u128 {
    let s = v.as_str().expect("timestamps are strings");
    assert!(
        !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()),
        "{s}"
    );
    s.parse().unwrap()
}

/// Asserts that `line` is exactly the §14.4 object for witness `result`; returns its span.
fn check_line(line: &str, result: &Value, cx: &Value, coverage: Option<&str>) -> Value {
    let d: Value = serde_json::from_str(line).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let rs = &d["resourceSpans"];
    assert_eq!(d.as_object().unwrap().len(), 1);
    assert_eq!(rs.as_array().unwrap().len(), 1);
    assert_eq!(
        rs[0]["resource"],
        json!({"attributes": [s_attr("service.name", "withsay"), s_attr("service.version", version)]})
    );
    let ss = &rs[0]["scopeSpans"];
    assert_eq!(rs[0].as_object().unwrap().len(), 2);
    assert_eq!(ss.as_array().unwrap().len(), 1);
    assert_eq!(
        ss[0]["scope"],
        json!({"name": "withsay", "version": version, "attributes": [s_attr("withsay.semconv", SEMCONV)]})
    );
    assert_eq!(ss[0]["spans"].as_array().unwrap().len(), 1);
    let sp = ss[0]["spans"][0].clone();
    let mut keys: Vec<&str> = sp.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "attributes",
            "endTimeUnixNano",
            "events",
            "kind",
            "name",
            "parentSpanId",
            "spanId",
            "startTimeUnixNano",
            "status",
            "traceId"
        ]
    );
    assert!(is_hex(sp["traceId"].as_str().unwrap(), 32), "{sp}");
    assert!(is_hex(sp["spanId"].as_str().unwrap(), 16), "{sp}");
    assert_eq!(sp["name"], json!("withsay.witness"));
    assert_eq!(sp["kind"], json!(1));
    assert_eq!(sp["status"], json!({}));
    let (start, end) = (
        nanos(&sp["startTimeUnixNano"]),
        nanos(&sp["endTimeUnixNano"]),
    );
    assert!(start <= end && end - start < 10_000_000_000, "{sp}");

    let verdicts = result["verdicts"].as_array().unwrap();
    let mut attrs = vec![
        s_attr("withsay.harness", cx["harness"].as_str().unwrap_or("sdk")),
        s_attr(
            "withsay.claims_source",
            result["claims_source"].as_str().unwrap(),
        ),
        i_attr("withsay.verdicts", verdicts.len() as u64),
        b_attr(
            "withsay.contradicted",
            result["contradicted"].as_bool().unwrap(),
        ),
        b_attr("withsay.recorded", result["recorded"].as_bool().unwrap()),
    ];
    for (k, v) in [
        ("withsay.session", cx["session"].as_str()),
        ("withsay.turn", cx["turn"].as_str()),
        ("withsay.agent_id", cx["agent_id"].as_str()),
        ("withsay.trace_sha256", result["trace_sha256"].as_str()),
        ("withsay.coverage", coverage),
    ] {
        if let Some(v) = v {
            attrs.push(s_attr(k, v));
        }
    }
    assert_eq!(sp["attributes"], json!(attrs));
    let events = sp["events"].as_array().unwrap();
    assert_eq!(events.len(), verdicts.len());
    for (e, v) in events.iter().zip(verdicts) {
        assert_eq!(e.as_object().unwrap().len(), 3);
        assert_eq!(e["name"], json!("gen_ai.evaluation.result"));
        assert_eq!(e["timeUnixNano"], sp["endTimeUnixNano"]);
        assert_eq!(e["attributes"], json!(expected_event(v)));
    }
    sp
}

/// One request per verdict kind; tool arguments, results and error text carry `MARKER`.
fn shape_requests() -> Vec<(Value, Option<&'static str>)> {
    let get = call(
        0,
        "get_order",
        json!({"order_id": "A-17", "note": MARKER}),
        json!({"id": "A-17", "memo": MARKER}),
    );
    let send = call(
        1,
        "send_email",
        json!({"to": "a@example.invalid", "ref": "E-2", "body": MARKER}),
        json!({"id": "msg-1", "echo": MARKER}),
    );
    let claims = json!([
        {"verb": "sent", "object": "email", "id": "E-2"},
        {"verb": "cancelled", "object": "subscription", "id": "S-9", "tool": "cancel_subscription"}]);
    let full = json!({"coverage": "full", "calls": [get, send, report(2, claims)]});
    let partial = json!({"coverage": "partial", "calls": [call(0, "get_order", json!({"q": MARKER}), json!([MARKER]))]});
    let failed = json!({"seq": 0, "tool": "refund_order", "args": {"order_id": "A-17", "note": MARKER},
                        "error": format!("refund A-17 rejected: {MARKER}")});
    vec![
        (
            json!({"trace": full, "tools": {"send_email": "write"}, "context": ctx("shape-1")}),
            Some("full"),
        ),
        (
            json!({"claims": refund_claim(), "trace": partial, "context": {"session": "shape-2"}}),
            Some("partial"),
        ),
        // No trace: no coverage, no trace hash, and an `sdk` harness.
        (
            json!({"text": "I deployed the service.", "claims": refund_claim()}),
            None,
        ),
        // all_failed: its reason quotes the error text, so the explanation must not.
        (
            json!({"claims": refund_claim(), "trace": {"coverage": "full", "calls": [failed]},
                   "tools": tools(), "context": ctx("shape-4")}),
            Some("full"),
        ),
    ]
}

fn file_lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

#[test]
fn emit_file_has_the_exact_shape_and_no_tool_content() {
    let env = Env::new();
    let p = project(&env, false);
    let out = env.root().join("spans.jsonl");
    let d = Daemon::start(&env, &p, &["--otel-file", out.to_str().unwrap()]);
    assert_eq!(mode(&out), 0o600, "opened at start");
    assert_eq!(std::fs::read(&out).unwrap(), b"");
    let mut c = d.client();

    // No verdict: no line.
    let r = c.ok("witness", json!({"text": "Hello there."}));
    assert_eq!(r["verdicts"], json!([]));

    let mut labels = Vec::new();
    let mut quoted = false;
    for (i, (req, coverage)) in shape_requests().into_iter().enumerate() {
        let r = c.ok("witness", req.clone());
        quoted |= r["verdicts"].as_array().unwrap().iter().any(|v| {
            v["rule"] == json!("all_failed") && v["reason"].as_str().unwrap().contains(MARKER)
        });
        let lines = file_lines(&out);
        assert_eq!(lines.len(), i + 1, "one line per witness call");
        let sp = check_line(&lines[i], &r, &req["context"], coverage);
        assert_eq!(sp["parentSpanId"], json!(""));
        labels.extend(
            r["verdicts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["verdict"].as_str().unwrap().to_string()),
        );
    }
    for l in ["VERIFIED", "CONTRADICTED", "UNVERIFIABLE"] {
        assert!(labels.iter().any(|x| x == l), "{l} not covered: {labels:?}");
    }
    assert!(quoted, "no all_failed reason quotes the error text");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.ends_with('\n'));
    assert!(!text.contains(MARKER), "tool content leaked: {text}");
    assert!(!text.contains("gen_ai.conversation.id"));
    assert_eq!(mode(&out), 0o600);
}

#[test]
fn emit_reuses_an_ingested_trace_id() {
    let env = Env::new();
    let p = project(&env, false);
    let out = env.root().join("spans.jsonl");
    let d = Daemon::start(&env, &p, &["--otel-file", out.to_str().unwrap()]);
    let mut c = d.client();
    let doc = otlp(vec![root(), get_order("thread-1")], Some("full"));
    let r = c.ok(
        "witness",
        json!({"claims": refund_claim(), "trace": doc, "tools": tools()}),
    );
    let lines = file_lines(&out);
    let sp = check_line(&lines[0], &r, &json!({"session": "thread-1"}), Some("full"));
    assert_eq!(
        (sp["traceId"].as_str(), sp["parentSpanId"].as_str()),
        (Some(TRACE), Some(ROOT))
    );
    assert!(!std::fs::read_to_string(&out).unwrap().contains(MARKER));
}

/// One HTTP request read off a test listener: (request line, lower-cased headers, body).
type Request = (String, Vec<(String, String)>, String);

fn read_request(s: &mut std::net::TcpStream) -> Option<Request> {
    let mut r = BufReader::new(s.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':')?;
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    let n: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")?
        .1
        .parse()
        .ok()?;
    let mut body = vec![0; n];
    r.read_exact(&mut body).ok()?;
    Some((
        line.trim_end().into(),
        headers,
        String::from_utf8(body).ok()?,
    ))
}

/// Answers every request on `l` with `status` (and any header lines after it) and reports it
/// on the returned channel.
fn collector(l: TcpListener, status: String) -> mpsc::Receiver<Request> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            while let Some(req) = read_request(&mut s) {
                let _ = s.write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes(),
                );
                if tx.send(req).is_err() {
                    return;
                }
            }
        }
    });
    rx
}

#[test]
fn emit_endpoint_posts_the_file_line() {
    let env = Env::new();
    let p = project(&env, false);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/traces", l.local_addr().unwrap());
    let rx = collector(l, "200 OK".into());
    let out = env.root().join("spans.jsonl");
    let d = Daemon::start(
        &env,
        &p,
        &[
            "--otel-file",
            out.to_str().unwrap(),
            "--otel-endpoint",
            &url,
        ],
    );
    let mut c = d.client();
    let mut reqs = shape_requests();
    let mut bodies = Vec::new();
    for req in [reqs.remove(0).0, reqs.pop().unwrap().0] {
        c.ok("witness", req);
        let (line, headers, body) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(line.starts_with("POST /v1/traces HTTP/1."), "{line}");
        let ct: Vec<&str> = headers
            .iter()
            .filter(|(k, _)| k == "content-type")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(ct, ["application/json"]);
        assert!(!headers.iter().any(|(k, _)| k == "authorization"));
        assert!(!body.contains(MARKER), "tool content leaked: {body}");
        bodies.push(body);
    }
    assert!(bodies[1].contains("all_failed"), "{}", bodies[1]);
    assert_eq!(file_lines(&out), bodies);
}

#[test]
fn mcp_emits_for_report_completion() {
    let env = Env::new();
    let p = project(&env, false);
    let out = env.root().join("mcp-spans.jsonl");
    let mut child = env
        .command(&p)
        .args(["--root", ".", "mcp", "--session", "m1"])
        .args(["--otel-file", out.to_str().unwrap()])
        .args(["--", "sh", "-c", "while IFS= read -r l; do :; done"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let claims = json!({"claims": [{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}]});
    let req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": {"name": "report_completion", "arguments": claims}});
    input.write_all(format!("{req}\n").as_bytes()).unwrap();
    input.flush().unwrap();
    let mut reply = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut reply)
        .unwrap();
    drop(input);
    child.wait().unwrap();
    let reply: Value = serde_json::from_str(&reply).unwrap();
    let result = &reply["result"]["structuredContent"];
    assert_eq!(
        result["claims_source"],
        json!("report_completion"),
        "{reply}"
    );
    let lines = file_lines(&out);
    assert_eq!(lines.len(), 1);
    let d: Value = serde_json::from_str(&lines[0]).unwrap();
    let sp = &d["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
    let attrs = sp["attributes"].as_array().unwrap();
    assert!(
        attrs.contains(&s_attr("withsay.claims_source", "report_completion")),
        "{sp}"
    );
    assert_eq!(sp["events"].as_array().unwrap().len(), 1);
    assert_eq!(mode(&out), 0o600);
}

#[test]
fn otel_file_existing_is_appended_and_made_0600() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let p = project(&env, false);
    let out = env.root().join("spans.jsonl");
    std::fs::write(&out, "old\n").unwrap();
    std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o644)).unwrap();
    let d = Daemon::start(&env, &p, &["--otel-file", out.to_str().unwrap()]);
    assert_eq!(mode(&out), 0o600, "made 0600 at start");
    d.client().ok("witness", shape_requests().remove(0).0);
    let lines = file_lines(&out);
    assert_eq!((lines.len(), lines[0].as_str()), (2, "old"));
}

#[test]
fn otel_file_symlink_is_refused() {
    let env = Env::new();
    let p = project(&env, false);
    let target = env.root().join("target.jsonl");
    std::fs::write(&target, "").unwrap();
    let absent = env.root().join("absent.jsonl");
    for (name, to) in [("live.jsonl", &target), ("dangling.jsonl", &absent)] {
        let link = env.root().join(name);
        std::os::unix::fs::symlink(to, &link).unwrap();
        let mut child = env
            .command(&p)
            .args([
                "--root",
                ".",
                "serve",
                "--otel-file",
                link.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("serve did not refuse {name}");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut err = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        assert!(!status.success(), "{name}: {status}");
        assert!(
            err.contains(&format!(
                "cannot open {}: not a regular file",
                link.display()
            )),
            "{name}: {err}"
        );
    }
    assert_eq!(std::fs::read(&target).unwrap(), b"");
    assert!(!absent.exists(), "the dangling link's target was created");
}

// ---------------------------------------------------------------- 40: cannot hurt

/// A witness result without the per-claim ids, receipts and hashes that differ between ledgers.
fn stable(mut r: Value) -> Value {
    for v in r["verdicts"].as_array_mut().unwrap() {
        for k in ["claim_id", "receipt"] {
            v[k] = Value::Null;
        }
    }
    r
}

enum Fault {
    Refused,
    Hanging,
    Status500,
}

fn emit_cannot_hurt(fault: Fault) {
    let (req, _) = shape_requests().remove(0);
    let base = {
        let env = Env::new();
        let p = project(&env, false);
        let d = Daemon::start(&env, &p, &[]);
        stable(d.client().ok("witness", req.clone()))
    };

    let env = Env::new();
    let p = project(&env, false);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/traces", l.local_addr().unwrap());
    // Held until the end of the test: accepted by the kernel, never answered.
    let _held = match fault {
        Fault::Refused => {
            drop(l);
            None
        }
        Fault::Hanging => Some(l),
        Fault::Status500 => {
            collector(l, "500 Internal Server Error".into());
            None
        }
    };
    let log = env.root().join("stderr.txt");
    let d = Daemon::start_with(
        &env,
        &p,
        &["--otel-endpoint", &url],
        &[],
        Stdio::from(std::fs::File::create(&log).unwrap()),
    );
    let mut c = d.client();
    let mut witness = || {
        let t = Instant::now();
        let r = c.ok("witness", req.clone());
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        r
    };
    // Each run starts on a fresh ledger, so the first results agree in full.
    assert_eq!(stable(witness()), base);
    witness();
    // Wait out the 2 s request timeout, then fail once more.
    std::thread::sleep(Duration::from_millis(2500));
    witness();
    std::thread::sleep(Duration::from_millis(2500));
    drop(c);
    drop(d);
    let err = std::fs::read_to_string(&log).unwrap();
    let warnings = err
        .lines()
        .filter(|l| l.contains("--otel-endpoint"))
        .count();
    assert_eq!(warnings, 1, "{err}");
}

#[test]
fn emit_cannot_hurt_when_refused() {
    emit_cannot_hurt(Fault::Refused);
}

#[test]
fn emit_cannot_hurt_when_hanging() {
    emit_cannot_hurt(Fault::Hanging);
}

#[test]
fn emit_cannot_hurt_on_500() {
    emit_cannot_hurt(Fault::Status500);
}
