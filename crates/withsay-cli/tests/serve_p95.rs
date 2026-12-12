//! `serve_p95` (frameworks.md §5.6) in its own test binary, so other tests' fsyncs do not skew it.
#![cfg(unix)] // the daemon helper speaks over a Unix socket

mod common;

use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::time::Instant;

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 * p).ceil() as usize).saturating_sub(1)]
}

/// §5.6 reference request: tiers [0], 3 structured claims (1 contradicted), 50 calls, results ≤ 2 KiB.
/// Measured without sinks, then with both sinks on and the endpoint a listener that never accepts.
#[test]
fn serve_p95() {
    measure("no sinks", &[]);
    let env = Env::new();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let file = env.root().join("spans.jsonl");
    let url = format!("http://{}/v1/traces", held.local_addr().unwrap());
    measure(
        "both sinks, endpoint held",
        &[
            "--otel-file",
            file.to_str().unwrap(),
            "--otel-endpoint",
            &url,
        ],
    );
}

fn measure(label: &str, extra: &[&str]) {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, extra);
    let mut c = d.client();
    let blob = "x".repeat(1500);
    let mut calls: Vec<Value> = (0..47)
        .map(|i| {
            call(
                i,
                &format!("get_record_{}", i % 5),
                json!({"id": format!("R-{i}")}),
                json!({"id": format!("R-{i}"), "body": blob}),
            )
        })
        .collect();
    calls.push(call(
        47,
        "refund_order",
        json!({"order_id": "A-1"}),
        json!({"ok": true}),
    ));
    calls.push(call(
        48,
        "send_email",
        json!({"to": "a@example.invalid", "ref": "E-2"}),
        json!({"id": "msg-1"}),
    ));
    calls.push(report(49, json!([
        {"verb": "refunded", "object": "order", "id": "A-1"},
        {"verb": "sent", "object": "email", "id": "E-2"},
        {"verb": "cancelled", "object": "subscription", "id": "S-9", "tool": "cancel_subscription"}])));
    let trace = json!({"coverage": "full", "calls": calls});
    let mut req = |i: usize| {
        let t = Instant::now();
        let r = c.ok(
            "witness",
            json!({"trace": trace, "context": {"session": format!("p95-{i}"), "tiers": [0]}}),
        );
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let got: Vec<&str> = r["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["verdict"].as_str().unwrap())
            .collect();
        assert_eq!(got, ["VERIFIED", "VERIFIED", "CONTRADICTED"], "{r}");
        assert_eq!(r["recorded"], json!(true));
        ms
    };
    for i in 0..20 {
        req(i);
    }
    let mut ms: Vec<f64> = (20..320).map(&mut req).collect();
    ms.sort_by(f64::total_cmp);
    let (p50, p95, p99) = (
        percentile(&ms, 0.5),
        percentile(&ms, 0.95),
        percentile(&ms, 0.99),
    );
    println!(
        "serve_p95 ({label}): p50 {p50:.1} ms, p95 {p95:.1} ms, p99 {p99:.1} ms (n = {})",
        ms.len()
    );
    let bound = if std::env::var_os("CI").is_some() {
        150.0
    } else {
        50.0
    };
    assert!(p95 < bound, "{label}: p95 {p95:.1} ms >= {bound} ms");
}
