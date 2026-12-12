//! `withsay watch` and `withsay export` (frameworks.md §18 A7, A8).

mod common;

use common::{Env, lines, stdout, stop_json};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const S1: &str = "Pushed to origin/main.";
const S2: &str = "Updated `README.md`.";

fn stop(e: &Env, repo: &Path, session: &str, msg: &str) {
    let log = repo.join(".withsay/log/entries.jsonl");
    let before = lines(&log);
    let out = e.run(
        repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json(session, repo, msg)),
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(lines(&log) > before, "no receipt appended for {msg:?}");
}

/// Two sessions: s1 then s2 (the newest).
fn two_sessions() -> (Env, PathBuf) {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    stop(&e, &repo, "s1", S1);
    stop(&e, &repo, "s2", S2);
    (e, repo)
}

/// Name and size of every file under `.withsay`, to show a command wrote nothing.
fn tree(dir: &Path) -> BTreeMap<PathBuf, u64> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            out.extend(tree(&p));
        } else {
            out.insert(p.clone(), std::fs::metadata(&p).unwrap().len());
        }
    }
    out
}

#[test]
fn watch_no_follow_picks_the_newest_session_or_the_named_one() {
    let (e, repo) = two_sessions();
    let before = tree(&repo.join(".withsay"));

    let out = e.run(&repo, &["watch", "--no-follow"], None);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(
        text.starts_with("r_0002 ") && text.contains("README.md"),
        "{text}"
    );
    assert!(!text.contains("origin/main"), "{text}");

    let out = e.run(&repo, &["watch", "--no-follow", "--session", "s1"], None);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(
        text.starts_with("r_0000 ") && text.contains("CONTRADICTED"),
        "{text}"
    );
    assert!(text.contains("Pushed to origin/main"), "{text}");

    let out = e.run(&repo, &["watch", "--no-follow", "--json"], None);
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    assert_eq!(
        (
            v["index"].as_u64(),
            v["claim"]["source"]["session"].as_str()
        ),
        (Some(2), Some("s2"))
    );

    let out = e.run(&repo, &["watch", "--no-follow", "--session", "nope"], None);
    assert_eq!(
        (out.status.code(), stdout(&out).trim()),
        (Some(0), "no claims recorded")
    );
    let out = e.run(&repo, &["watch", "--no-follow", "-q"], None);
    assert_eq!((out.status.code(), stdout(&out).as_str()), (Some(0), ""));

    // No lock, no index sync, no write.
    assert_eq!(tree(&repo.join(".withsay")), before);
}

/// Kills the child if a test fails before it exits.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_exit(child: &mut Child, within: Duration) -> Option<i32> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if let Some(s) = child.try_wait().unwrap() {
            return s.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("watch did not exit within {within:?}");
}

#[cfg(unix)]
#[test]
fn watch_follows_new_receipts_and_exits_0_on_sigterm() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    let (e, repo) = two_sessions();
    let mut g = Guard(
        e.command(&repo)
            .args(["watch", "--session", "s1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let (tx, rx) = mpsc::channel();
    let reader = BufReader::new(g.0.stdout.take().unwrap());
    std::thread::spawn(move || {
        for line in reader.lines() {
            if tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(first.contains("Pushed to origin/main"), "{first}");

    stop(&e, &repo, "s1", S2);
    let next = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        next.starts_with("r_0003 ") && next.contains("README.md"),
        "{next}"
    );
    // Another session's receipt is not shown.
    stop(&e, &repo, "s2", "Committed the change.");
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());

    let pid = g.0.id().to_string();
    assert!(
        std::process::Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(wait_exit(&mut g.0, Duration::from_secs(10)), Some(0));
}

#[test]
fn watch_exits_0_when_stdout_is_closed() {
    let (e, repo) = two_sessions();
    // A session with no receipt yet: watch is in its poll loop when the receipt arrives.
    let mut g = Guard(
        e.command(&repo)
            .args(["watch", "--session", "s3"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    drop(g.0.stdout.take());
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        g.0.try_wait().unwrap().is_none(),
        "watch exited before the append"
    );
    stop(&e, &repo, "s3", S1);
    assert_eq!(wait_exit(&mut g.0, Duration::from_secs(10)), Some(0));
}

fn read_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|err| panic!("{err}: {l}")))
        .collect()
}

#[test]
fn export_writes_json_lines_filters_and_never_overwrites() {
    let (e, repo) = two_sessions();
    let log = repo.join(".withsay/log/entries.jsonl");
    let out = e.run(&repo, &["export"], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let day = std::fs::read_dir(&repo)
        .unwrap()
        .map(|d| d.unwrap().file_name().into_string().unwrap())
        .find_map(|n| {
            Some(
                n.strip_prefix("withsay-export-")?
                    .strip_suffix(".jsonl")?
                    .to_string(),
            )
        })
        .expect("default file name");
    let path = repo.join(format!("withsay-export-{day}.jsonl"));
    let all = read_lines(&path);
    assert_eq!(all.len(), lines(&log));
    assert!(
        all.iter()
            .any(|v| v["kind"] == "erratum" && v["type"] == "git.push")
    );
    assert!(all.iter().all(
        |v| v["statement"].is_object() && v["receipt"].as_str().unwrap().starts_with("sha256:")
    ));

    // Never overwrites: exit 64 and the file is unchanged.
    let before = std::fs::read(&path).unwrap();
    let again = e.run(&repo, &["export", "--redact"], None);
    assert_eq!(again.status.code(), Some(64));
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // --since compares the receipt's day.
    let since = |d: &str, name: &str| {
        let out = e.run(&repo, &["export", "--since", d, "--out", name], None);
        assert_eq!(out.status.code(), Some(0));
        read_lines(&repo.join(name)).len()
    };
    assert_eq!(since(&day, "same-day.jsonl"), all.len());
    assert_eq!(since("2999-01-01", "future.jsonl"), 0);
    for bad in ["2026-13-01", "2026-02-30", "yesterday", "2026-1-1"] {
        let out = e.run(
            &repo,
            &["export", "--since", bad, "--out", "bad.jsonl"],
            None,
        );
        assert_eq!(out.status.code(), Some(64), "{bad}");
        assert!(!repo.join("bad.jsonl").exists());
    }
}

#[test]
fn export_prints_the_summary_before_it_writes() {
    let (e, repo) = two_sessions();
    // The parent directory does not exist, so the write fails: the summary must already be out.
    let out = e.run(&repo, &["export", "--out", "missing/x.jsonl"], None);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.starts_with("withsay export: 2 receipts and 1 errata"),
        "{err}"
    );
    assert!(!repo.join("missing").exists());
    // -q does not hide what is about to be written.
    let out = e.run(&repo, &["export", "-q", "--out", "q.jsonl"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("withsay export: "));

    // The summary's counts are the file's counts.
    let out = e.run(&repo, &["export", "--json", "--out", "x.jsonl"], None);
    assert_eq!(out.status.code(), Some(0));
    let s: Value = serde_json::from_slice(&out.stderr).unwrap();
    let mut want = BTreeMap::new();
    for v in read_lines(&repo.join("x.jsonl")) {
        let col = match v["kind"].as_str().unwrap() {
            "verdict" => v["verdict"].as_str().unwrap().to_string(),
            k => k.to_string(),
        };
        *want
            .entry((v["type"].as_str().unwrap().to_string(), col))
            .or_insert(0) += 1;
    }
    let got: BTreeMap<_, _> = s["counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                (
                    c["type"].as_str().unwrap().to_string(),
                    c["verdict"].as_str().unwrap().to_string(),
                ),
                c["count"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(got, want);
    assert_eq!(
        (s["receipts"].as_u64(), s["errata"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(s["removed"].is_null());
}

#[test]
fn export_redact_drops_paths_emails_urls_branches_sessions_and_excerpts() {
    let e = Env::new();
    let repo = e.fixture();
    // A pushed branch with one more local commit, and a committed file the session leaves alone:
    // both claims below are CONTRADICTED, so their errata quote the branch, path and email.
    e.git(&repo, &["checkout", "-q", "-b", "feature-zq-private"]);
    e.git(&repo, &["push", "-q", "-u", "origin", "feature-zq-private"]);
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::write(repo.join("docs/zq-plan.md"), "plan\n").unwrap();
    e.git(&repo, &["add", "-A"]);
    e.git(&repo, &["commit", "-q", "-m", "plan"]);
    e.init(&repo);
    // Store excerpts with emails in them, so the redaction has something to remove.
    let user = e.home().join(".config/withsay");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("config.toml"), "[privacy]\nredact = []\n").unwrap();
    let session = "sess-zq81-private";
    let start = e.run(
        &repo,
        &["errata", "--inject", "claude-code"],
        Some(&common::session_start_json(session, &repo)),
    );
    assert_eq!(start.status.code(), Some(0));
    for msg in [
        "Pushed to origin/feature-zq-private.",
        "Updated `docs/zq-plan.md` for dev@example.com.",
        "Deployed to https://zq.example.invalid/ticket.",
    ] {
        stop(&e, &repo, session, msg);
    }
    let secrets = [
        "feature-zq-private",
        "docs/zq-plan.md",
        "dev@example.com",
        "https://zq.example.invalid/ticket",
        session,
        // Excerpt text.
        "Pushed to origin",
        "Updated",
        "Deployed to",
        "example.invalid",
        repo.to_str().unwrap(),
    ];

    // Unredacted, every seeded string is there, so their absence below means something.
    let out = e.run(&repo, &["export", "--out", "plain.jsonl"], None);
    assert_eq!(out.status.code(), Some(0));
    let plain = std::fs::read_to_string(repo.join("plain.jsonl")).unwrap();
    for s in &secrets[..5] {
        assert!(plain.contains(s), "{s} not in the plain export");
    }
    let plain = read_lines(&repo.join("plain.jsonl"));
    let errata: Vec<String> = plain
        .iter()
        .filter(|v| v["kind"] == "erratum")
        .map(Value::to_string)
        .collect();
    for s in ["feature-zq-private", "docs/zq-plan.md"] {
        assert!(
            errata.iter().any(|l| l.contains(s)),
            "no erratum quotes {s}: {errata:?}"
        );
    }

    let out = e.run(&repo, &["export", "--redact", "--out", "red.jsonl"], None);
    assert_eq!(out.status.code(), Some(0));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("redacted: removed") && err.contains("excerpt"),
        "{err}"
    );
    let text = std::fs::read_to_string(repo.join("red.jsonl"))
        .unwrap()
        .to_lowercase();
    for s in secrets {
        assert!(
            !text.contains(&s.to_lowercase()),
            "{s} survived --redact:\n{text}"
        );
    }
    // Every seeded value contains "zq", which no hex hash can.
    assert!(!text.contains("zq"), "{text}");
    let red = read_lines(&repo.join("red.jsonl"));
    assert_eq!(red.len(), plain.len());
    let keys = [
        "kind",
        "type",
        "verdict",
        "action",
        "rule",
        "tier",
        "probe",
        "harness",
        "date",
        "text_sha256",
        "receipt",
    ];
    for (r, p) in red.iter().zip(&plain) {
        let mut got: Vec<_> = r.as_object().unwrap().keys().map(String::as_str).collect();
        got.sort();
        let mut want = keys.to_vec();
        want.sort();
        assert_eq!(got, want);
        assert_eq!(r["receipt"], p["receipt"]);
        assert_eq!(r["harness"], "claude-code");
        assert_eq!(r["date"].as_str().unwrap().len(), 10);
        assert_eq!(r["text_sha256"].as_str().unwrap().len(), 64);
    }
}
