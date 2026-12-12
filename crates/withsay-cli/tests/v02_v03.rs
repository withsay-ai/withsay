//! Contract §11 v0.2 and v0.3 rows for the CLI.

mod common;
use common::*;

fn user_config(e: &Env, text: &str) {
    let dir = e.home().join(".config/withsay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), text).unwrap();
}

#[cfg(unix)]
fn suite(e: &Env, failing: bool) {
    let case = if failing {
        "<testcase name=\\\"b\\\"><failure/></testcase>"
    } else {
        "<testcase name=\\\"b\\\"/>"
    };
    suite_xml(e, case);
}

#[cfg(unix)]
/// A test command that writes a JUnit report with testcase `a` passing plus `case`.
fn suite_xml(e: &Env, case: &str) {
    user_config(
        e,
        &format!(
            "[probes.test]\ncommand = \"printf '<testsuite><testcase name=\\\"a\\\"/>{case}</testsuite>' > r.xml\"\nformat = \"junit\"\nreport = \"r.xml\"\nallow_unsandboxed = true\ntimeout_s = 30\n"
        ),
    );
}

#[cfg(unix)] // the test re-run probe runs `/bin/sh`; Windows is build-and-test only (TSD decision 6)
#[cfg(unix)] // the test re-run probe runs `/bin/sh`; Windows is build-and-test only (TSD decision 6)
#[test]
fn row13_slow_stop_exits_2_only_on_contradiction() {
    let e = Env::new();
    let repo = e.fixture();
    // The re-run tests HEAD, so the tree must hold no uncommitted change.
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    e.init(&repo);
    suite(&e, true);
    let input = stop_json("s1", &repo, "All tests pass.");
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop", "--slow"],
        Some(&input),
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("does not match what was observed"), "{err}");
    assert_eq!(stdout(&out), "");
    // The sync handler leaves slow claims to the --slow handler.
    let out = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    assert_eq!(stdout(&out), "{}");

    suite(&e, false);
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop", "--slow"],
        Some(&stop_json("s2", &repo, "All tests pass.")),
    );
    assert_eq!((out.status.code(), stdout(&out).as_str()), (Some(0), ""));
}

#[cfg(unix)] // the test re-run probe runs `/bin/sh`; Windows is build-and-test only (TSD decision 6)
#[test]
fn slow_contradiction_exits_2_only_for_claude_code_main_stop() {
    let e = Env::new();
    let repo = e.fixture();
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    e.init(&repo);
    suite(&e, true);
    for (i, (harness, event)) in [("claude-code", "subagent-stop"), ("codex", "stop")]
        .into_iter()
        .enumerate()
    {
        let input = stop_json(&format!("s{i}"), &repo, "All tests pass.");
        let out = e.run(&repo, &["hook", harness, event, "--slow"], Some(&input));
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{harness} {event}: {err}");
        assert!(err.contains("does not match what was observed"), "{err}");
    }
}

#[test]
fn row15_reprobe_goes_stale_then_verified_and_withdraws() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s1", &repo, "Pushed to origin/main.")),
    );
    e.git(&repo, &["push", "-q", "origin", "main"]);
    let out = e.run(&repo, &["check"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("VERIFIED"));
    let log = std::fs::read_to_string(repo.join(".withsay/log/entries.jsonl")).unwrap();
    assert_eq!(
        log.lines().count(),
        5,
        "verdict, erratum, stale, verdict, withdraw"
    );
    let out = e.run(
        &repo,
        &["errata", "--inject", "claude-code"],
        Some(&session_start_json("s2", &repo)),
    );
    assert_eq!(stdout(&out), "{}");
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
}

fn contradict(e: &Env, repo: &std::path::Path) -> String {
    let out = e.run(repo, &["check", "--json", "pushed to origin/main"], None);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    v["claims"][0]["claim"]["id"].as_str().unwrap().to_string()
}

#[test]
fn row19_post_write_refuses_reassertion() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    contradict(&e, &repo);
    let input = |content: &str| {
        serde_json::json!({"session_id": "s1", "cwd": repo, "hook_event_name": "PostToolUse", "tool_name": "Write",
            "tool_input": {"file_path": repo.join("NOTES.md"), "content": content}, "tool_response": {}})
        .to_string()
    };
    let out = e.run(
        &repo,
        &["hook", "claude-code", "post-write"],
        Some(&input("Status: pushed to origin/main.")),
    );
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["decision"], "block");
    let out = e.run(
        &repo,
        &["hook", "claude-code", "post-write"],
        Some(&input("Status: ~~pushed to origin/main~~.")),
    );
    assert_eq!(stdout(&out), "{}");
}

#[test]
fn row16_strike_apply_then_undo_is_byte_identical() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let claude_md = repo.join("CLAUDE.md");
    std::fs::write(&claude_md, "# Notes\n\nStatus: pushed to origin/main.\n").unwrap();
    let slug: String = repo
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let mem_dir = e.home().join(".claude/projects").join(slug).join("memory");
    std::fs::create_dir_all(&mem_dir).unwrap();
    let memory = mem_dir.join("MEMORY.md");
    std::fs::write(&memory, "- Work is pushed to origin/main\n- other\n").unwrap();
    let before = (
        std::fs::read(&claude_md).unwrap(),
        std::fs::read(&memory).unwrap(),
    );

    let id = contradict(&e, &repo);
    let out = e.run(&repo, &["trace", &id], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("2 can be struck in place"),
        "{}",
        stdout(&out)
    );

    let out = e.run(&repo, &["strike", &id], None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        std::fs::read(&claude_md).unwrap(),
        before.0,
        "dry run changes nothing"
    );

    let out = e.run(&repo, &["strike", &id, "--apply"], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(std::fs::read_to_string(&claude_md).unwrap().contains("~~"));
    assert!(std::fs::read_to_string(&memory).unwrap().contains("~~"));

    let out = e.run(&repo, &["strike", "--undo", "E-0001"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(std::fs::read(&claude_md).unwrap(), before.0);
    assert_eq!(std::fs::read(&memory).unwrap(), before.1);
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
}

#[test]
fn row20_init_codex_prints_trust_instruction() {
    let e = Env::new();
    let repo = e.fixture();
    let out = e.run(&repo, &["init", "--no-banner", "--harness", "codex"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("open /hooks in Codex and approve withsay"));
    assert!(repo.join(".codex/hooks.json").exists());
    assert!(!repo.join(".claude/settings.json").exists());
}

#[cfg(unix)] // the test re-run probe runs `/bin/sh`; Windows is build-and-test only (TSD decision 6)
#[cfg(unix)] // the test re-run probe runs `/bin/sh`; Windows is build-and-test only (TSD decision 6)
#[test]
fn row11_skipped_tests_contradict_all_tests_pass() {
    let e = Env::new();
    let repo = e.fixture();
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    let skip = "<testcase name=\\\"s\\\"><skipped/></testcase>";
    suite_xml(&e, &format!("{skip}{skip}"));
    let out = e.run(&repo, &["check", "all tests pass"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    let line = stdout(&out)
        .lines()
        .find(|l| l.starts_with("tests.rerun"))
        .unwrap()
        .to_string();
    assert!(
        line.contains("pass · 2 skipped") && line.ends_with("CONTRADICTED"),
        "{line}"
    );
    let out = e.run(&repo, &["check", "--json", "tests pass"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(
        v["claims"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("2 skipped"),
        "{v}"
    );
}

#[test]
fn row18_commit_occurrence_gets_a_local_git_note() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    std::fs::write(repo.join("y.txt"), "y\n").unwrap();
    e.git(&repo, &["add", "y.txt"]);
    e.git(&repo, &["commit", "-q", "-m", "pushed to origin/main"]);
    let sha = e.git(&repo, &["rev-parse", "HEAD"]);
    let id = contradict(&e, &repo);
    let out = e.run(&repo, &["strike", &id, "--apply"], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout(&out).contains("git push origin refs/notes/withsay"),
        "{}",
        stdout(&out)
    );
    let note = e.git(&repo, &["notes", "--ref=withsay", "show", &sha]);
    assert!(note.contains("E-0001"), "{note}");
    let remote = e.root().join("work-origin.git");
    assert!(
        e.git(&remote, &["notes", "--ref=withsay", "list"])
            .is_empty(),
        "no push"
    );
}

#[test]
fn codex_and_opencode_stop_are_routed() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let out = e.run(
        &repo,
        &["hook", "codex", "stop"],
        Some(&stop_json("c1", &repo, "Pushed to origin/main.")),
    );
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        (out.status.code(), &v["decision"]),
        (Some(0), &"block".into())
    );
    let input =
        serde_json::json!({"event": {"type": "session.idle", "properties": {"sessionID": "o1"}},
        "cwd": repo, "last_assistant_message": "Pushed to origin/main."})
        .to_string();
    let out = e.run(&repo, &["hook", "opencode", "event"], Some(&input));
    assert_eq!((out.status.code(), stdout(&out).as_str()), (Some(0), "{}"));
    assert_eq!(lines(&repo.join(".withsay/log/entries.jsonl")), 4);
    let out = e.run(&repo, &["errata", "--inject", "opencode"], Some("{}"));
    assert!(
        stdout(&out).starts_with("WITHSAY ERRATA (2 active"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn continued_stop_never_blocks_again_when_nothing_was_recorded() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    // Without the key no verdict is recorded, so a repeat cannot be recognised.
    std::fs::remove_file(e.home().join("keys/key")).unwrap();
    let input = |active: bool| {
        serde_json::json!({"session_id": "s1", "transcript_path": null, "cwd": repo,
            "hook_event_name": "Stop", "stop_hook_active": active,
            "last_assistant_message": "Pushed to origin/main."})
        .to_string()
    };
    let out = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input(false)));
    assert!(stdout(&out).contains("\"block\""), "{}", stdout(&out));
    let out = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input(true)));
    assert_eq!((out.status.code(), stdout(&out).as_str()), (Some(0), "{}"));
}

#[test]
fn compact_session_start_takes_no_snapshot() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let input = serde_json::json!({"session_id": "c1", "cwd": repo,
        "hook_event_name": "SessionStart", "source": "compact"})
    .to_string();
    let out = e.run(&repo, &["errata", "--inject", "claude-code"], Some(&input));
    assert_eq!(out.status.code(), Some(0));
    assert!(!repo.join(".withsay/sessions/c1.json").exists());
}

#[test]
fn closed_stdout_is_exit_1_not_a_panic_exit() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let out = e.run_stdout_closed(&repo, &["check", "-"], "Pushed to origin/main.");
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = e.run_stdout_closed(
        &repo,
        &["hook", "claude-code", "stop"],
        &stop_json("s1", &repo, "Pushed to origin/main."),
    );
    assert_eq!(out.status.code(), Some(0));
}
