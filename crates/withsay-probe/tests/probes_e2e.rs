//! End to end: tests.rerun (acceptance 11/12), the custom probe protocol (§4.2),
//! the GitHub ETag cache (acceptance 14) and `gitread::commit_messages`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use withsay_core::{
    Claim, ClaimObject, ClaimState, ClaimType, Config, Env, Harness, ProbeCtx, ProbeError, Source,
    TestFormat, Verdict, decide, reason,
};
use withsay_probe::{github, gitread, registry, select};

/// Isolate every git process (ours, the probe's, gix's) from the user's git config, once.
fn setup() {
    static EMPTY: OnceLock<tempfile::TempDir> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty-gitconfig");
        std::fs::write(&empty, "").unwrap();
        let empty = empty.to_str().unwrap();
        for (k, v) in [
            ("GIT_CONFIG_GLOBAL", empty),
            ("GIT_CONFIG_SYSTEM", empty),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "F"),
            ("GIT_AUTHOR_EMAIL", "f@example.invalid"),
            ("GIT_COMMITTER_NAME", "F"),
            ("GIT_COMMITTER_EMAIL", "f@example.invalid"),
        ] {
            // SAFETY: set once under OnceLock before any git process of this binary starts.
            unsafe { std::env::set_var(k, v) };
        }
        dir
    });
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_at(dir, args, None)
}

fn git_at(dir: &Path, args: &[&str], date: Option<&str>) -> String {
    setup();
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    if let Some(d) = date {
        cmd.env("GIT_COMMITTER_DATE", d).env("GIT_AUTHOR_DATE", d);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn claim(t: ClaimType, all: bool) -> Claim {
    Claim {
        id: "01TEST".into(),
        claim_type: t,
        text_sha256: String::new(),
        excerpt: String::new(),
        hedged: false,
        object: ClaimObject {
            all: all.then_some(true),
            ..Default::default()
        },
        source: Source {
            harness: Harness::Cli,
            session: None,
            turn: None,
            agent_id: None,
            transcript_sha256: None,
        },
        extracted_by: "rules@0.1.0".into(),
        state: ClaimState::Pending,
    }
}

fn ctx<'a>(repo: &'a Path, config: &'a Config, secs: u64) -> ProbeCtx<'a> {
    ProbeCtx {
        repo_root: repo,
        withsay_dir: None,
        config,
        session: None,
        offline: true,
        deadline: Instant::now() + Duration::from_secs(secs),
    }
}

#[test]
fn rerun_counts_skips_and_leaves_the_live_tree_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("tracked.txt"), "v1\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let escaped = tmp.path().join("escaped");
    let mut config = Config::default();
    config.probes.test.command = Some(format!(
        "echo x > '{}'; echo changed > tracked.txt; \
         printf '<testsuite><testcase name=\"a\"/><testcase name=\"b\"><skipped/></testcase>\
         <testcase name=\"c\"><skipped/></testcase></testsuite>' > report.xml",
        escaped.display()
    ));
    config.probes.test.format = TestFormat::Junit;
    config.probes.test.report = Some("report.xml".into());
    config.probes.test.timeout_s = 60;
    let probes = registry(&config, &Env::default());
    let all = claim(ClaimType::TestPass, true);
    let probe = select(&probes, &all).unwrap();
    assert_eq!(probe.kind(), "tests.rerun");
    let before = git(&repo, &["status", "--porcelain"]);
    let result = probe.observe(&all, &ctx(&repo, &config, 120));

    if withsay_sandbox::detect() == withsay_sandbox::Mechanism::None {
        assert_eq!(result.unwrap_err(), ProbeError::NoSandbox);
    } else {
        let obs = result.unwrap();
        assert_eq!(decide(&all, &obs), Verdict::Contradicted);
        assert!(reason(&all, &obs, Verdict::Contradicted).contains("2 skipped"));
        let some = claim(ClaimType::TestPass, false);
        assert_eq!(decide(&some, &obs), Verdict::Verified);
        assert!(
            !escaped.exists(),
            "sandbox let the command write outside the worktree"
        );
    }
    assert_eq!(git(&repo, &["status", "--porcelain"]), before);
    assert_eq!(git(&repo, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn rerun_with_uncommitted_changes_is_unverifiable() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("tracked.txt"), "v1\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    // The agent's fix is not committed: re-running HEAD would test the old code.
    std::fs::write(repo.join("tracked.txt"), "v2\n").unwrap();
    let mut config = Config::default();
    config.probes.test.command =
        Some("printf '<testsuite><testcase name=\"a\"/></testsuite>' > report.xml".into());
    config.probes.test.report = Some("report.xml".into());
    config.probes.test.allow_unsandboxed = true;
    let probes = registry(&config, &Env::default());
    let c = claim(ClaimType::TestPass, false);
    let err = select(&probes, &c)
        .unwrap()
        .observe(&c, &ctx(&repo, &config, 60))
        .unwrap_err();
    assert!(matches!(err, ProbeError::Unresolved(_)), "{err:?}");
    assert_eq!(git(&repo, &["worktree", "list"]).lines().count(), 1);
}

#[cfg(unix)]
#[test]
fn custom_probe_protocol() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = |name: &str, body: &str| {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    // Answers only when it was handed the claim, and only from the repo root.
    script(
        "withsay-probe-deploy.live",
        r#"read line; case "$line" in *'"type":"deploy.live"'*) [ -f marker ] && echo '{"verdict":"CONTRADICTED","observed":{"v":1}}';; esac"#,
    );
    script("withsay-probe-pkg.publish", "exec sleep 30");
    script(
        "withsay-probe-task.done",
        "echo '{\"verdict\":\"VERIFIED\"}'; exit 3",
    );
    std::fs::write(tmp.path().join("marker"), "").unwrap();
    let mut env = Env::default();
    env.0.insert("PATH".into(), bin.display().to_string());
    let config = Config::default();
    let probes = registry(&config, &env);

    let deploy = claim(ClaimType::DeployLive, false);
    let obs = select(&probes, &deploy)
        .unwrap()
        .observe(&deploy, &ctx(tmp.path(), &config, 2))
        .unwrap();
    assert_eq!(obs.kind, "custom.deploy.live");
    assert_eq!(decide(&deploy, &obs), Verdict::Contradicted);

    let slow = claim(ClaimType::PkgPublish, false);
    let start = Instant::now();
    let err = select(&probes, &slow)
        .unwrap()
        .observe(&slow, &ctx(tmp.path(), &config, 2))
        .unwrap_err();
    assert_eq!(err, ProbeError::Timeout);
    assert!(start.elapsed() < Duration::from_secs(5));

    let failing = claim(ClaimType::TaskDone, false);
    let err = select(&probes, &failing)
        .unwrap()
        .observe(&failing, &ctx(tmp.path(), &config, 2))
        .unwrap_err();
    assert!(matches!(err, ProbeError::Other(_)));

    // A built-in cover wins over a custom probe of the same type.
    script(
        "withsay-probe-git.push",
        "echo '{\"verdict\":\"VERIFIED\"}'",
    );
    let probes = registry(&config, &env);
    assert_eq!(
        select(&probes, &claim(ClaimType::GitPush, false))
            .unwrap()
            .kind(),
        "git.ls_remote"
    );
}

#[test]
fn github_etag_cache_and_bare_404() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (i, stream) in listener.incoming().take(3).enumerate() {
            let mut stream = stream.unwrap();
            let mut head = String::new();
            let mut reader = BufReader::new(&stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line.to_ascii_lowercase());
            }
            let reply = match i {
                0 => {
                    "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Type: application/json\r\nContent-Length: 7\r\nConnection: close\r\n\r\n{\"n\":1}"
                }
                1 => "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
                _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            };
            stream.write_all(reply.as_bytes()).unwrap();
            seen.push(head);
        }
        seen
    });
    let tmp = tempfile::tempdir().unwrap();
    let config = Config::default();
    let mut c = ctx(tmp.path(), &config, 10);
    c.offline = false;
    c.withsay_dir = Some(tmp.path());
    let mut env = Env::default();
    env.0.insert(
        "WITHSAY_GITHUB_API".into(),
        format!("http://127.0.0.1:{port}/"),
    );
    env.0.insert("GITHUB_TOKEN".into(), "stub-token".into());

    let first = github::get("/repos/o/r/pulls/1", &c, &env).unwrap();
    let second = github::get("/repos/o/r/pulls/1", &c, &env).unwrap();
    assert_eq!(first, (200, serde_json::json!({"n": 1}), true));
    assert_eq!(second, first);
    let missing = github::get("/repos/o/r/pulls/2", &c, &env).unwrap();
    assert_eq!(missing, (404, serde_json::Value::Null, true));

    let seen = server.join().unwrap();
    assert!(
        seen[0].starts_with("get /repos/o/r/pulls/1 "),
        "{}",
        seen[0]
    );
    assert!(!seen[0].contains("if-none-match"));
    assert!(seen[1].contains("if-none-match: \"v1\""), "{}", seen[1]);
    assert!(seen[1].contains("authorization: bearer stub-token"));

    c.offline = true;
    assert_eq!(
        github::get("/x", &c, &env).unwrap_err(),
        ProbeError::Offline
    );
}

#[test]
fn commit_messages_are_newest_first_and_include_from() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    let mut shas = Vec::new();
    for (i, date) in [
        "2026-01-01T00:00:00Z",
        "2026-01-02T00:00:00Z",
        "2026-01-03T00:00:00Z",
    ]
    .into_iter()
    .enumerate()
    {
        let msg = format!("c{i}");
        git_at(
            repo,
            &["commit", "-q", "--allow-empty", "-m", &msg],
            Some(date),
        );
        shas.push(git(repo, &["rev-parse", "HEAD"]).trim().to_string());
    }
    let all = gitread::commit_messages(repo, None).unwrap();
    let msgs: Vec<&str> = all.iter().map(|(_, m, _)| m.trim()).collect();
    assert_eq!(msgs, ["c2", "c1", "c0"]);
    assert_eq!(all[0].0, shas[2]);
    assert_eq!(all[0].2, "2026-01-03T00:00:00Z");
    let since = gitread::commit_messages(repo, Some(&shas[1])).unwrap();
    assert_eq!(
        since.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
        [&shas[2], &shas[1]]
    );
    assert_eq!(gitread::current_branch(repo).as_deref(), Some("main"));
}
