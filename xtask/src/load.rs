//! `cargo xtask load`: a release `withsay serve` under concurrent `witness` calls (frameworks.md §21.5).
//! Every level gets its own throwaway home, ledger and daemon; the caller's withsay setup is never read.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: cargo xtask load [--clients 1,10,50] [--requests N] --out FILE";
const TIMINGS: [&str; 4] = ["queue_ms", "check_ms", "record_ms", "encode_ms"];

pub fn run(args: &[String]) -> Result<(), String> {
    let (mut clients, mut requests, mut out) = (vec![1, 10, 50], 500usize, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        let count = |v: &str| v.parse::<usize>().ok().filter(|n| *n > 0).ok_or(USAGE);
        match flag.as_str() {
            "--clients" => clients = value.split(',').map(count).collect::<Result<_, _>>()?,
            "--requests" => requests = count(value)?,
            "--out" => out = Some(PathBuf::from(value)),
            _ => return Err(USAGE.into()),
        }
    }
    let out = out.ok_or(USAGE)?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "--release", "-p", "withsay-cli"])
        .status()
        .map_err(|e| format!("cargo build: {e}"))?;
    if !built.success() {
        return Err("cargo build failed".into());
    }
    // This program is <target>/debug/xtask, so the release binary is beside its directory.
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = me
        .parent()
        .and_then(Path::parent)
        .ok_or("cannot find the target directory")?
        .join(format!("release/withsay{}", std::env::consts::EXE_SUFFIX));

    let mut levels = Vec::new();
    for n in clients {
        let dir = std::env::temp_dir().join(format!("withsay-load-{}-{n}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let level = level(&exe, &dir, n, requests);
        let _ = std::fs::remove_dir_all(&dir);
        let level = level?;
        println!("{level}");
        levels.push(level);
    }
    let report = json!({
        "op": "witness (one structured claim, one write call, recorded)",
        "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
        "cpus": std::thread::available_parallelism().map_or(0, |n| n.get()),
        "requests_per_level": requests, "levels": levels,
    });
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&out, text + "\n").map_err(|e| format!("{}: {e}", out.display()))
}

/// The binary with every path it could read or write inside `dir`.
fn withsay(exe: &Path, dir: &Path) -> Command {
    let mut c = Command::new(exe);
    c.env_clear().current_dir(dir).args(["--root", "."]);
    for keep in ["PATH", "SYSTEMROOT"] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    for (name, path) in [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "home/.config"),
        ("WITHSAY_HOME", "home/.config/withsay"),
        ("WITHSAY_KEY_DIR", "keys"),
        ("WITHSAY_SYSTEM_CONFIG", "no-system.toml"),
        ("CLAUDE_CONFIG_DIR", "home/.claude"),
        ("CODEX_HOME", "home/.codex"),
    ] {
        c.env(name, dir.join(path));
    }
    c
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn level(exe: &Path, dir: &Path, clients: usize, requests: usize) -> Result<Value, String> {
    std::fs::create_dir(dir.join("home")).map_err(|e| e.to_string())?;
    let init = withsay(exe, dir)
        .args(["init", "--harness", "none"])
        .output()
        .map_err(|e| format!("init: {e}"))?;
    if !init.status.success() {
        return Err(format!("init: {}", String::from_utf8_lossy(&init.stderr)));
    }
    let _daemon = Daemon(
        withsay(exe, dir)
            .args(["serve", "--tcp"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("serve: {e}"))?,
    );
    let info = dir.join(".withsay/run/serve.json");
    let start = Instant::now();
    let info: Value = loop {
        if let Ok(v) = std::fs::read(&info)
            && let Ok(v) = serde_json::from_slice(&v)
        {
            break v;
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Err("the daemon did not start".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let addr = info["addr"].as_str().ok_or("serve.json: no addr")?;
    let token = info["token"].as_str().ok_or("serve.json: no token")?;

    let from = Instant::now();
    let results: Vec<Result<Vec<(f64, Value)>, String>> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..clients)
            .map(|c| {
                // The requests are shared out; the first clients take the remainder.
                let mine = requests / clients + usize::from(c < requests % clients);
                scope.spawn(move || client(addr, token, c, mine))
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap_or_else(|_| Err("a client panicked".into())))
            .collect()
    });
    let elapsed = from.elapsed().as_secs_f64();

    let mut samples: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut failed: BTreeMap<String, usize> = BTreeMap::new();
    for result in results {
        for (ms, reply) in result? {
            let ok = &reply["result"];
            if ok["recorded"] != json!(true) {
                let why = reply["error"]["code"].as_str().unwrap_or("not_recorded");
                *failed.entry(why.to_string()).or_default() += 1;
                continue;
            }
            samples.entry("latency_ms").or_default().push(ms);
            for k in TIMINGS {
                let v = ok["timing"][k].as_f64().ok_or("a reply without timing")?;
                samples.entry(k).or_default().push(v);
            }
        }
    }
    let answered = samples.get("latency_ms").map_or(0, Vec::len);
    let mut level = Map::new();
    level.insert("clients".into(), json!(clients));
    level.insert("recorded".into(), json!(answered));
    level.insert("failed".into(), json!(failed));
    level.insert(
        "requests_per_s".into(),
        json!(round(answered as f64 / elapsed)),
    );
    for (name, mut values) in samples {
        values.sort_by(f64::total_cmp);
        let p = |q| round(percentile(&values, q));
        level.insert(
            name.into(),
            json!({"p50": p(50), "p95": p(95), "p99": p(99), "max": p(100)}),
        );
    }
    Ok(Value::Object(level))
}

/// One connection sending `n` requests one after another: (round trip in ms, reply).
fn client(addr: &str, token: &str, id: usize, n: usize) -> Result<Vec<(f64, Value)>, String> {
    let io = |e: std::io::Error| format!("client {id}: {e}");
    let stream = TcpStream::connect(addr).map_err(io)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(io)?;
    let mut reader = BufReader::new(stream.try_clone().map_err(io)?);
    let mut writer = stream;
    let claims =
        json!([{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}]);
    let trace = json!({"coverage": "full", "calls": [
        {"seq": 0, "tool": "refund_order", "args": {"order_id": "A-17"},
         "result": {"order_id": "A-17", "status": "ok"}},
        {"seq": 1, "tool": "report_completion", "args": {"claims": claims}, "result": {"recorded": true}},
    ]});
    let line = json!({"v": 1, "id": id, "token": token, "op": "witness", "params": {
        "trace": trace, "context": {"harness": "sdk", "session": format!("load-{id}"), "timing": true}}})
    .to_string()
        + "\n";
    (0..n)
        .map(|_| {
            let from = Instant::now();
            writer.write_all(line.as_bytes()).map_err(io)?;
            let mut reply = String::new();
            reader.read_line(&mut reply).map_err(io)?;
            let ms = from.elapsed().as_secs_f64() * 1000.0;
            let reply = serde_json::from_str(&reply).map_err(|e| format!("client {id}: {e}"))?;
            Ok((ms, reply))
        })
        .collect()
}

/// Nearest rank over sorted values.
fn percentile(sorted: &[f64], q: usize) -> f64 {
    let rank = (sorted.len() * q).div_ceil(100).max(1);
    sorted.get(rank - 1).copied().unwrap_or(0.0)
}

fn round(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let v: Vec<f64> = (1..=10).map(f64::from).collect();
        assert_eq!(percentile(&v, 50), 5.0);
        assert_eq!(percentile(&v, 95), 10.0);
        assert_eq!(percentile(&v, 100), 10.0);
        assert_eq!(percentile(&[7.0], 1), 7.0);
        assert_eq!(percentile(&[], 50), 0.0);
    }
}
