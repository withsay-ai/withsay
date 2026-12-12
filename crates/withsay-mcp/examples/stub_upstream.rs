//! A fake upstream MCP server for tests (frameworks.md §9.4, §11.4).
//!
//! `stub_upstream <scenario.json>` replays the upstream side of a `spec/conformance/mcp` scenario:
//! `upstream` lines are written to stdout, `upstream_stderr` to stderr, each `expect_upstream` reads
//! one stdin line and compares bytes (exit 97 on mismatch), `client_eof` expects stdin EOF and
//! `upstream_exit` exits. After the last step any further stdin line is an error (exit 98).
//! `stub_upstream --echo` copies stdin to stdout line by line.

use std::io::{BufRead, Write};
use std::process::exit;

fn main() {
    let arg = std::env::args()
        .nth(1)
        .expect("usage: stub_upstream <scenario.json> | --echo");
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let mut line = Vec::new();
    let mut next = |line: &mut Vec<u8>| {
        line.clear();
        input.read_until(b'\n', line).expect("read stdin")
    };
    if arg == "--echo" {
        while next(&mut line) > 0 {
            out.write_all(&line)
                .and_then(|()| out.flush())
                .expect("write stdout");
        }
        return;
    }
    let text = std::fs::read_to_string(&arg).expect("read scenario");
    let scenario: serde_json::Value = serde_json::from_str(&text).expect("scenario JSON");
    for step in scenario["steps"].as_array().expect("steps") {
        if let Some(l) = step["upstream"].as_str() {
            writeln!(out, "{l}")
                .and_then(|()| out.flush())
                .expect("write stdout");
        } else if let Some(l) = step["upstream_stderr"].as_str() {
            eprintln!("{l}");
        } else if let Some(want) = step["expect_upstream"].as_str() {
            next(&mut line);
            if line != format!("{want}\n").as_bytes() {
                eprintln!(
                    "stub_upstream: expected {want:?}\n               got      {:?}",
                    String::from_utf8_lossy(&line)
                );
                exit(97);
            }
        } else if step.get("client_eof").is_some() {
            expect_eof(next(&mut line), &line);
        } else if let Some(code) = step["upstream_exit"].as_i64() {
            exit(code as i32);
        }
    }
    expect_eof(next(&mut line), &line);
}

fn expect_eof(n: usize, line: &[u8]) {
    if n > 0 {
        eprintln!(
            "stub_upstream: unexpected line {:?}",
            String::from_utf8_lossy(line)
        );
        exit(98);
    }
}
