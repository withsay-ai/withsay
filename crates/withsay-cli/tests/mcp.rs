//! `withsay mcp -- <cmd>` glue (frameworks.md §9.1, §9.4) through the real binary. Temp env only.

mod common;

use common::Env;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Stdio;

/// A stub MCP server: answers `tools/list` and `refund_order` calls, echoing the request id.
const UPSTREAM: &str = r#"while IFS= read -r l; do
  id=$(printf '%s' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$l" in
    *'"tools/list"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"refund_order\",\"inputSchema\":{\"type\":\"object\"}}]}}";;
    *'"refund_order"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"refunded\"}]}}";;
  esac
done
exit 3"#;

fn rpc(id: u64, method: &str, params: Value) -> String {
    format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    )
}

/// Runs a scripted client session through the proxy; returns one parsed reply per request and the exit code.
fn session(env: &Env, root: &Path, flags: &[&str]) -> (Vec<Value>, Option<i32>) {
    let claims = json!({"claims": [{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}]});
    session_with(env, root, flags, claims)
}

fn session_with(
    env: &Env,
    root: &Path,
    flags: &[&str],
    claims: Value,
) -> (Vec<Value>, Option<i32>) {
    let mut child = env
        .command(root)
        .args(["--root", ".", "mcp"])
        .args(flags)
        .args(["--", "sh", "-c", UPSTREAM])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut replies = Vec::new();
    for req in [
        rpc(1, "tools/list", json!({})),
        rpc(
            2,
            "tools/call",
            json!({"name": "refund_order", "arguments": {"order_id": "A-17"}}),
        ),
        rpc(
            3,
            "tools/call",
            json!({"name": "report_completion", "arguments": claims}),
        ),
    ] {
        input.write_all(req.as_bytes()).unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        replies.push(serde_json::from_str(&line).unwrap());
    }
    drop(input);
    (replies, child.wait().unwrap().code())
}

#[test]
fn mcp_answers_report_completion_with_the_engine() {
    let env = Env::new();
    let p = env.root().join("p");
    std::fs::create_dir_all(&p).unwrap();
    assert!(
        env.run(&p, &["--root", ".", "init", "--harness", "none"], None)
            .status
            .success()
    );

    let (r, code) = session(&env, &p, &["--session", "s1", "--write", "refund_order"]);
    let names: Vec<&str> = r[0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["refund_order", "report_completion"]);
    assert_eq!(r[1]["result"]["content"][0]["text"], "refunded");
    let res = &r[2]["result"];
    assert_eq!(r[2]["id"], json!(3));
    assert_eq!(res["isError"], json!(false), "{res}");
    let v = &res["structuredContent"]["verdicts"][0];
    assert_eq!(
        (v["verdict"].as_str(), v["rule"].as_str()),
        (Some("VERIFIED"), Some("matched"))
    );
    assert_eq!(res["structuredContent"]["recorded"], json!(true));
    assert_eq!(code, Some(3), "the upstream's exit code");
    assert!(p.join(".withsay/mcp/s1.jsonl").exists());
    assert_eq!(
        env.run(&p, &["--root", ".", "verify"], None).status.code(),
        Some(0)
    );

    let out = env.run(
        &p,
        &["--root", ".", "mcp", "--session", "../x", "--", "true"],
        None,
    );
    assert_eq!(out.status.code(), Some(64));
}

#[test]
fn mcp_without_a_ledger_forwards_and_says_so() {
    let env = Env::new();
    let p = env.root().join("bare");
    std::fs::create_dir_all(&p).unwrap();
    let (r, _) = session(&env, &p, &[]);
    assert_eq!(r[1]["result"]["content"][0]["text"], "refunded");
    let text = r[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(text, "withsay: not recorded (not initialised)");
    assert_eq!(r[2]["result"]["isError"], json!(false));
    assert!(!p.join(".withsay").exists());
}

#[test]
fn mcp_sources_come_from_the_operator() {
    let env = Env::new();
    let p = env.root().join("p");
    std::fs::create_dir_all(&p).unwrap();
    assert!(
        env.run(&p, &["--root", ".", "init", "--harness", "none"], None)
            .status
            .success()
    );
    std::fs::write(p.join("q3.txt"), "Revenue grew 8% to $4.2 million.").unwrap();
    // The agent's own "sources" argument is ignored: it could ground a claim in a document it wrote.
    let claims = json!({"claims": [{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order",
                                    "text": "Refunded A-17. Revenue grew 12%."}],
                        "sources": [{"name": "mine", "text": "Revenue grew 12%."}]});
    let (r, _) = session_with(
        &env,
        &p,
        &["--write", "refund_order", "--source", "q3.txt=q3.txt"],
        claims,
    );
    let res = &r[2]["result"];
    let got: Vec<(&str, &str)> = res["structuredContent"]["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["verdict"].as_str().unwrap(), v["rule"].as_str().unwrap()))
        .collect();
    assert_eq!(
        got,
        [("VERIFIED", "matched"), ("CONTRADICTED", "conflict")],
        "{res}"
    );
    assert_eq!(
        res["structuredContent"]["verdicts"][1]["reason"],
        "the supplied source q3.txt gives 8%, not 12%"
    );
    assert_eq!(res["isError"], json!(true));

    // Too many values to ground: the report is still witnessed, without grounding.
    let many: Vec<String> = (1..=70).map(|i| format!("revenue grew {i}%")).collect();
    let text = many.join("; ");
    let claims = json!({"claims": [{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order", "text": text}]});
    let (r, _) = session_with(
        &env,
        &p,
        &["--write", "refund_order", "--source", "q3.txt=q3.txt"],
        claims,
    );
    let v = &r[2]["result"]["structuredContent"]["verdicts"];
    assert_eq!(v.as_array().map(Vec::len), Some(1), "{r:?}");
    assert_eq!(v[0]["rule"], "matched");

    // Read once at start; a missing file, a bad pair or more than 16 is a usage error.
    let mcp = |extra: &[&str]| {
        let mut args = vec!["--root", ".", "mcp"];
        args.extend(extra);
        args.extend(["--", "true"]);
        env.run(&p, &args, None).status.code()
    };
    assert_eq!(mcp(&["--source", "x=missing.txt"]), Some(64));
    assert_eq!(mcp(&["--source", "q3.txt"]), Some(64));
    assert_eq!(mcp(&["--source", "=q3.txt"]), Some(64));
    let many: Vec<&str> = (0..17).flat_map(|_| ["--source", "a=q3.txt"]).collect();
    assert_eq!(mcp(&many), Some(64));
}
