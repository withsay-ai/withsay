//! End to end through `withsay_mcp::run` with the `stub_upstream` example as the upstream server:
//! the spec/conformance/mcp scenarios M1–M8 (§11.4), byte-identical forwarding, and process-level
//! behaviour (exit code, stderr pass-through) through the `proxy` example.

use proptest::prelude::*;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use withsay_mcp::{Options, run};

/// Example binaries live in `<profile>/examples/`, an ancestor of the test binary in both cargo
/// layouts (`deps/` and the newer `build/<pkg>/<hash>/`). Plain `cargo test` builds them.
fn example(name: &str) -> PathBuf {
    let file = format!("examples/{name}{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            panic!(
                "{file} not found above {}: run plain `cargo test -p withsay-mcp`",
                exe.display()
            )
        })
}

fn scenario(name: &str) -> (PathBuf, Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/conformance/mcp")
        .join(format!("{name}.json"));
    let v = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    (path, v)
}

/// Every member of `want` is in `got`; arrays must have equal length.
fn subset(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| subset(v, x))),
        (Value::Array(w), Value::Array(g)) => {
            w.len() == g.len() && w.iter().zip(g).all(|(a, b)| subset(a, b))
        }
        _ => want == got,
    }
}

#[derive(Default, Clone)]
struct FakeWitness {
    returns: Arc<Mutex<VecDeque<Value>>>,
    seen: Arc<Mutex<Vec<Value>>>,
}

/// Plays the client side of the steps; returns the exit code the scenario expects.
fn drive(
    id: &str,
    steps: &[Value],
    client_in: impl Write,
    client_out: &mut impl BufRead,
    w: &FakeWitness,
) -> i32 {
    let mut cin = Some(client_in);
    let mut code = 0;
    for (i, step) in steps.iter().enumerate() {
        let (kind, arg) = step.as_object().unwrap().iter().next().unwrap();
        match kind.as_str() {
            "client" => {
                let c = cin.as_mut().unwrap();
                c.write_all(format!("{}\n", arg.as_str().unwrap()).as_bytes())
                    .and_then(|()| c.flush())
                    .unwrap();
            }
            "expect_client" => {
                let mut line = Vec::new();
                client_out.read_until(b'\n', &mut line).unwrap();
                let line = String::from_utf8(line).unwrap();
                match arg {
                    Value::String(want) => assert_eq!(
                        line,
                        format!("{want}\n"),
                        "{id} step {i}: not byte-identical"
                    ),
                    _ => {
                        let got: Value = serde_json::from_str(&line)
                            .unwrap_or_else(|e| panic!("{id} step {i}: {e}: {line:?}"));
                        assert!(
                            subset(&arg["json"], &got),
                            "{id} step {i}:\nwant {}\ngot  {got}",
                            arg["json"]
                        );
                    }
                }
            }
            "witness_returns" => w.returns.lock().unwrap().push_back(arg.clone()),
            "expect_witness" => {
                let seen = w.seen.lock().unwrap();
                let got = seen
                    .last()
                    .unwrap_or_else(|| panic!("{id} step {i}: witness not called"));
                assert!(subset(arg, got), "{id} step {i}:\nwant {arg}\ngot  {got}");
            }
            "client_eof" => cin = None,
            "upstream_exit" => code = arg.as_i64().unwrap() as i32,
            "upstream" | "expect_upstream" | "upstream_stderr" => {} // the stub plays these
            other => panic!("{id}: unknown step {other}"),
        }
    }
    code
}

fn options(path: &std::path::Path, args: &Value) -> Options {
    let mut o = Options {
        upstream: vec![
            example("stub_upstream").display().to_string(),
            path.display().to_string(),
        ],
        session: "mcp-test".into(),
        ..Options::default()
    };
    let args: Vec<&str> = args
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    for pair in args.chunks(2) {
        match pair {
            ["--read", t] => o.read.push(t.to_string()),
            ["--write", t] => o.write.push(t.to_string()),
            _ => panic!("unsupported scenario args {pair:?}"),
        }
    }
    o
}

fn in_process(name: &str) {
    let (path, s) = scenario(name);
    let opts = options(&path, &s["args"]);
    let (cin_r, cin_w) = std::io::pipe().unwrap();
    let (cout_r, cout_w) = std::io::pipe().unwrap();
    let w = FakeWitness::default();
    let w2 = w.clone();
    let proxy = std::thread::spawn(move || {
        let mut witness = move |p: Value| {
            w2.seen.lock().unwrap().push(p);
            w2.returns
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "no witness_returns step".to_string())
        };
        run(&opts, cin_r, cout_w, &mut witness)
    });
    let mut cout = BufReader::new(cout_r);
    let want = drive(name, s["steps"].as_array().unwrap(), cin_w, &mut cout, &w);
    let mut rest = Vec::new();
    cout.read_to_end(&mut rest).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&rest),
        "",
        "{name}: the proxy originated extra lines"
    );
    // The stub exits 97/98 when the upstream side saw a wrong or extra line.
    assert_eq!(proxy.join().unwrap().unwrap(), want, "{name}: exit code");
}

#[test]
fn m1_pass_through() {
    in_process("M1");
}
#[test]
fn m2_tools_list() {
    in_process("M2");
}
#[test]
fn m3_write_ok() {
    in_process("M3");
}
#[test]
fn m4_tool_error_then_retry() {
    in_process("M4");
}
#[test]
fn m5_jsonrpc_error() {
    in_process("M5");
}
#[test]
fn m6_no_matching_call() {
    in_process("M6");
}
#[test]
fn m7_pending_outcomes() {
    in_process("M7");
}
#[test]
fn m8_lifecycle() {
    in_process("M8");
}

/// M8 as a process: exit code and upstream stderr through the `proxy` example.
#[test]
fn m8_process_exit_code_and_stderr() {
    let (path, s) = scenario("M8");
    let mut child = Command::new(example("proxy"))
        .arg("--")
        .arg(example("stub_upstream"))
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let want = drive(
        "M8",
        s["steps"].as_array().unwrap(),
        child.stdin.take().unwrap(),
        &mut out,
        &FakeWitness::default(),
    );
    let status = child.wait().unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(status.code(), Some(want));
    assert!(
        err.contains("stub: upstream stderr line"),
        "stderr: {err:?}"
    );
}

/// The upstream exiting ends the proxy even while the client stays silent.
#[test]
fn upstream_exit_returns_while_client_is_idle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exit.json");
    std::fs::write(&path, r#"{"steps":[{"upstream":"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{}}"},{"upstream_exit":5}]}"#).unwrap();
    let opts = options(&path, &serde_json::json!([]));
    let (cin_r, _cin_w) = std::io::pipe().unwrap(); // held open: the client never closes
    let mut out = Vec::new();
    let code = run(&opts, cin_r, &mut out, &mut |_| Err("unused".into())).unwrap();
    assert_eq!(code, 5);
    assert!(out.starts_with(b"{\"jsonrpc\""));
}

/// An upstream that ignores stdin EOF is killed after the 2 s grace and reported as 1.
#[cfg(unix)]
#[test]
fn upstream_ignoring_eof_is_killed() {
    let opts = Options {
        upstream: vec!["sleep".into(), "30".into()],
        ..Options::default()
    };
    let t = std::time::Instant::now();
    let code = run(&opts, std::io::empty(), std::io::sink(), &mut |_| {
        Err(String::new())
    })
    .unwrap();
    assert_eq!(code, 1);
    assert!(t.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn missing_upstream_is_an_error() {
    let opts = Options {
        upstream: vec!["/nonexistent/withsay-mcp-upstream".into()],
        ..Options::default()
    };
    assert!(
        run(&opts, std::io::empty(), std::io::sink(), &mut |_| Err(
            String::new()
        ))
        .is_err()
    );
    assert!(
        run(
            &Options::default(),
            std::io::empty(),
            std::io::sink(),
            &mut |_| Err(String::new())
        )
        .is_err()
    );
}

/// Client bytes through the proxy to an echoing upstream and back.
fn echo(input: Vec<u8>) -> Vec<u8> {
    let opts = Options {
        upstream: vec![
            example("stub_upstream").display().to_string(),
            "--echo".into(),
        ],
        ..Options::default()
    };
    let (cin_r, mut cin_w) = std::io::pipe().unwrap();
    let (mut cout_r, cout_w) = std::io::pipe().unwrap();
    let proxy =
        std::thread::spawn(move || run(&opts, cin_r, cout_w, &mut |_| Err("unused".into())));
    // Written concurrently: a large line must not deadlock against the unread output pipe.
    let writer = std::thread::spawn(move || cin_w.write_all(&input).unwrap());
    let mut out = Vec::new();
    cout_r.read_to_end(&mut out).unwrap();
    writer.join().unwrap();
    assert_eq!(proxy.join().unwrap().unwrap(), 0);
    out
}

#[test]
fn awkward_lines_are_forwarded_byte_identical() {
    let mut input = Vec::new();
    for l in [
        &b"\r"[..],
        b"",
        b"\xff\xfe not utf-8",
        b"[1,2]",
        b"{\"a\":1,\"a\":2}",
        b"{\"method\":\"tools/list\",\"id\":1.0}",
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"x\"}\r",
    ] {
        input.extend_from_slice(l);
        input.push(b'\n');
    }
    input.extend(std::iter::repeat_n(b'x', 1 << 20));
    input.extend_from_slice(b"\n{\"unterminated\":true}");
    assert!(echo(input.clone()) == input);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn arbitrary_lines_round_trip_byte_identical(lines in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..300), 0..20)) {
        let mut input = Vec::new();
        for l in &lines {
            input.extend(l.iter().filter(|&&b| b != b'\n'));
            input.push(b'\n');
        }
        prop_assert_eq!(echo(input.clone()), input);
    }
}

/// `--withhold`: the text blocks of a `tools/call` result come back with each matched span replaced; the other
/// blocks, the other results and an unmatched result are as the upstream sent them.
#[test]
fn withhold_replaces_matched_spans_in_text_results() {
    let call = |id: u32, name: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{{}}}}}}"#
        )
    };
    let hit = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"rate: SECRET-RATE, and SECRET-RATE again"},{"type":"image","data":"SECRET-RATE"},{"type":"text","text":"plain"}]}}"#;
    let miss =
        r#"{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"nothing here"}]}}"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scenario.json");
    let steps = serde_json::json!([
        {"expect_upstream": call(1, "get_note")}, {"upstream": hit},
        {"expect_upstream": call(2, "get_other")}, {"upstream": miss},
        {"client_eof": true}
    ]);
    std::fs::write(&path, serde_json::json!({"steps": steps}).to_string()).unwrap();
    let opts = Options {
        upstream: vec![
            example("stub_upstream").display().to_string(),
            path.display().to_string(),
        ],
        session: "mcp-withhold".into(),
        withhold: true,
        ..Options::default()
    };
    let (cin_r, mut cin_w) = std::io::pipe().unwrap();
    let (cout_r, cout_w) = std::io::pipe().unwrap();
    let proxy = std::thread::spawn(move || {
        let mut witness = |_: Value| Err("unused".to_string());
        let mut scan = |texts: &[String]| -> Result<Vec<withsay_mcp::Span>, String> {
            Ok(texts
                .iter()
                .enumerate()
                .flat_map(|(i, t)| {
                    t.match_indices("SECRET-RATE")
                        .map(move |(s, m)| withsay_mcp::Span {
                            text: i,
                            range: (s, s + m.len()),
                            id: "W-0042".into(),
                        })
                })
                .collect())
        };
        withsay_mcp::run_with_scan(&opts, cin_r, cout_w, &mut witness, Some(&mut scan))
    });
    let mut out = BufReader::new(cout_r);
    let mut read = || {
        let mut l = String::new();
        out.read_line(&mut l).unwrap();
        serde_json::from_str::<Value>(&l).unwrap()
    };
    for line in [call(1, "get_note"), call(2, "get_other")] {
        writeln!(cin_w, "{line}").unwrap();
    }
    let a = read();
    assert_eq!(
        a["result"]["content"][0]["text"],
        "rate: [withheld W-0042], and [withheld W-0042] again"
    );
    assert_eq!(
        a["result"]["content"][1]["data"], "SECRET-RATE",
        "only text blocks are rewritten"
    );
    assert_eq!(a["result"]["content"][2]["text"], "plain");
    assert_eq!(read(), serde_json::from_str::<Value>(miss).unwrap());
    drop(cin_w);
    assert_eq!(proxy.join().unwrap().unwrap(), 0);
}
