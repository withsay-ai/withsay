//! A `withsay serve` daemon and a protocol client for the integration tests (temp env only).

use super::Env;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// A temp root initialised with `--harness none` (not a git repository unless `git` is set).
pub fn project(env: &Env, git: bool) -> PathBuf {
    let p = env.root().join("p");
    std::fs::create_dir_all(&p).unwrap();
    if git {
        env.git(&p, &["init", "-q", "-b", "main"]);
    }
    let out = env.run(&p, &["--root", ".", "init", "--harness", "none"], None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    p
}

pub fn info_path(root: &Path) -> PathBuf {
    root.join(".withsay/run/serve.json")
}

/// A running daemon, killed on drop so a failing test leaks nothing.
pub struct Daemon {
    pub child: Child,
    pub info: Value,
}

impl Daemon {
    pub fn start(env: &Env, root: &Path, extra: &[&str]) -> Daemon {
        Daemon::start_with(env, root, extra, &[], Stdio::inherit())
    }

    /// `start` with extra environment variables and stderr sent to `stderr`.
    pub fn start_with(
        env: &Env,
        root: &Path,
        extra: &[&str],
        vars: &[(&str, &str)],
        stderr: Stdio,
    ) -> Daemon {
        let _ = std::fs::remove_file(info_path(root));
        let child = env
            .command(root)
            .args(["--root", ".", "serve"])
            .args(extra)
            .envs(vars.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .unwrap();
        let mut d = Daemon {
            child,
            info: Value::Null,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(t) = std::fs::read_to_string(info_path(root)) {
                d.info = serde_json::from_str(&t).unwrap();
                return d;
            }
            if let Some(s) = d.child.try_wait().unwrap() {
                panic!("serve exited early: {s}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("serve never became ready");
    }

    pub fn client(&self) -> Client {
        let s = UnixStream::connect(self.info["path"].as_str().unwrap()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        Client::new(s)
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Client<S: Read + Write = UnixStream> {
    r: BufReader<S>,
    n: u64,
}

impl<S: Read + Write> Client<S> {
    pub fn new(s: S) -> Client<S> {
        Client {
            r: BufReader::new(s),
            n: 0,
        }
    }
    pub fn send_raw(&mut self, line: &str) -> Option<Value> {
        let _ = self.r.get_mut().write_all(line.as_bytes());
        let mut out = String::new();
        match self.r.read_line(&mut out) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&out).unwrap()),
        }
    }
    pub fn call_with(&mut self, op: &str, params: Value, extra: Value) -> Value {
        self.n += 1;
        let mut req = json!({"v": 1, "id": self.n.to_string(), "op": op, "params": params});
        for (k, v) in extra.as_object().unwrap() {
            req[k] = v.clone();
        }
        let resp = self.send_raw(&format!("{req}\n")).expect("no response");
        assert_eq!(resp["id"], json!(self.n.to_string()));
        assert_eq!(resp["v"], json!(1));
        resp
    }
    pub fn call(&mut self, op: &str, params: Value) -> Value {
        self.call_with(op, params, json!({}))
    }
    pub fn ok(&mut self, op: &str, params: Value) -> Value {
        let r = self.call(op, params);
        assert_eq!(r["ok"], json!(true), "{op}: {r}");
        r["result"].clone()
    }
    pub fn err(&mut self, op: &str, params: Value) -> String {
        let r = self.call(op, params);
        assert_eq!(r["ok"], json!(false), "{op}: {r}");
        r["error"]["code"].as_str().unwrap().to_string()
    }
}

pub fn call(seq: u32, tool: &str, args: Value, result: Value) -> Value {
    json!({"seq": seq, "tool": tool, "args": args, "result": result})
}

pub fn report(seq: u32, claims: Value) -> Value {
    call(
        seq,
        "report_completion",
        json!({"claims": claims}),
        Value::Null,
    )
}

pub fn ctx(session: &str) -> Value {
    json!({"harness": "langchain", "session": session, "turn": "run-9", "agent_id": "support", "tiers": [0]})
}

pub fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

pub fn verify(env: &Env, root: &Path) {
    let out = env.run(root, &["--root", ".", "verify"], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Daemon {
    /// Starts without deleting a leftover serve.json first (stale-file path).
    pub fn start_keep(env: &Env, root: &Path) -> Daemon {
        let old = std::fs::read_to_string(info_path(root)).unwrap();
        let child = env
            .command(root)
            .args(["--root", ".", "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        // Owned by a Daemon first, so a failed wait still kills it.
        let mut d = Daemon {
            child,
            info: Value::Null,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(t) = std::fs::read_to_string(info_path(root))
                && t != old
            {
                d.info = serde_json::from_str(&t).unwrap();
                return d;
            }
            assert!(
                Instant::now() < deadline,
                "serve did not replace stale files"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
