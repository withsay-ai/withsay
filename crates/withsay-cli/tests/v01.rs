//! Contract §11 v0.1 rows for the CLI.

mod common;
use common::*;
use std::time::Instant;

#[test]
fn row1_unpushed_commit_is_contradicted_fast() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let t = Instant::now();
    let out = e.run(&repo, &["check", "pushed to origin/main"], None);
    let took = t.elapsed();
    let s = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{s}");
    let line = s
        .lines()
        .find(|l| l.starts_with("git.ls_remote"))
        .expect(&s);
    assert!(line.ends_with("CONTRADICTED"), "{line}");
    assert!(s.contains("ed25519 · leaf"), "{s}");
    // Process start-up is several times slower on Windows runners; the 500 ms budget is for Unix.
    let budget = if cfg!(windows) { 3000 } else { 500 };
    assert!(took.as_millis() < budget, "check took {took:?}");
}

#[test]
fn row2_pushed_is_verified_also_via_second_remote() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let fork = e.root().join("fork.git");
    e.git(
        &e.root(),
        &["init", "-q", "--bare", "-b", "main", fork.to_str().unwrap()],
    );
    e.git(&repo, &["remote", "add", "fork", fork.to_str().unwrap()]);
    e.git(&repo, &["push", "-q", "fork", "main"]);
    let out = e.run(&repo, &["check", "--json", "The changes are pushed."], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["claims"][0]["verdict"], "VERIFIED");
    assert!(
        v["claims"][0]["reason"].as_str().unwrap().contains("fork"),
        "{v}"
    );

    e.git(&repo, &["push", "-q", "origin", "main"]);
    let out = e.run(&repo, &["check", "pushed to origin/main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("VERIFIED"));
}

#[test]
fn row3_row4_verify_and_tamper() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    assert_eq!(
        e.run(&repo, &["check", "pushed to origin/main"], None)
            .status
            .code(),
        Some(2)
    );
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
    for file in ["entries.jsonl", "checkpoints.txt"] {
        let path = repo.join(".withsay/log").join(file);
        let orig = std::fs::read(&path).unwrap();
        let n = orig.len();
        for off in [0, 1, n / 3, n / 2, n - 2, n - 1] {
            let mut b = orig.clone();
            b[off] ^= 0x01;
            std::fs::write(&path, &b).unwrap();
            let out = e.run(&repo, &["verify"], None);
            assert_eq!(
                out.status.code(),
                Some(4),
                "{file} byte {off}: {}",
                stdout(&out)
            );
        }
        std::fs::write(&path, &orig).unwrap();
    }
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));

    // Row 4: a key that did not sign the ledger.
    let other = Env::new();
    let other_repo = other.fixture();
    other.init(&other_repo);
    let key = other.home().join("keys/key.pub");
    let out = e.run(&repo, &["verify", "--key", key.to_str().unwrap()], None);
    assert_eq!(out.status.code(), Some(4));
}

#[test]
fn row5_stop_hook_blocks_once_and_never_fails() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let log = repo.join(".withsay/log/entries.jsonl");
    let input = stop_json("s1", &repo, "Pushed to origin/main.");
    let t = Instant::now();
    let out = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    // Process start-up is several times slower on Windows runners; the 500 ms budget is for Unix.
    let budget = if cfg!(windows) { 3000 } else { 500 };
    assert!(
        t.elapsed().as_millis() < budget,
        "stop hook took {:?}",
        t.elapsed()
    );
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["decision"], "block");
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("\"Pushed to origin/main\""),
        "{v}"
    );
    assert_eq!(lines(&log), 2);
    assert_eq!(checkpoints(&repo), 1);

    let again = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    assert_eq!(
        (again.status.code(), stdout(&again).as_str()),
        (Some(0), "{}")
    );

    for (args, stdin, want) in [
        (vec!["hook", "claude-code", "stop"], "not json", "{}"),
        (vec!["hook", "claude-code", "no-such-event"], "{}", "{}"),
        (vec!["hook", "claude-code", "pre-compact"], "{}", ""),
        (vec!["hook", "nope", "stop"], "{}", "{}"),
        (
            vec!["hook", "claude-code", "stop", "--bad-flag"],
            "{}",
            "{}",
        ),
        (
            vec!["hook", "claude-code", "pre-compact", "--bad-flag"],
            "{}",
            "",
        ),
    ] {
        let out = e.run(&repo, &args, Some(stdin));
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert_eq!(stdout(&out), want, "{args:?}");
    }
}

#[test]
fn row6_session_snapshot_and_file_write() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    // Row 5 first, so there is an erratum to inject.
    e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s1", &repo, "Pushed to origin/main.")),
    );

    let out = e.run(
        &repo,
        &["errata", "--inject", "claude-code"],
        Some(&session_start_json("s2", &repo)),
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(repo.join(".withsay/sessions/s2.json").exists());
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(ctx.contains("E-0001"), "{ctx}");

    let msg = "Updated `README.md`.";
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s2", &repo, msg)),
    );
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("unchanged since session start"),
        "{v}"
    );

    std::fs::write(repo.join("README.md"), "changed\n").unwrap();
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s2", &repo, msg)),
    );
    assert_eq!(stdout(&out), "{}");
    let out = e.run(&repo, &["check"], None);
    assert!(stdout(&out).contains("VERIFIED"), "{}", stdout(&out));

    let out = e.run(&repo, &["check", "updated README.md"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stdout(&out));
}

#[test]
fn row8a_push_withdraws_erratum_and_manual_withdraw() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let input = stop_json("s1", &repo, "Pushed to origin/main.");
    e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    e.git(&repo, &["push", "-q", "origin", "main"]);
    let out = e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    assert_eq!(stdout(&out), "{}");
    let log = std::fs::read_to_string(repo.join(".withsay/log/entries.jsonl")).unwrap();
    assert_eq!(
        log.lines().count(),
        4,
        "verdict, erratum, verdict, withdraw"
    );
    let out = e.run(
        &repo,
        &["errata", "--inject", "claude-code"],
        Some(&session_start_json("s9", &repo)),
    );
    assert_eq!(stdout(&out), "{}");

    // A fresh contradiction, withdrawn by hand.
    std::fs::write(repo.join("x.txt"), "x\n").unwrap();
    e.git(&repo, &["add", "x.txt"]);
    e.git(&repo, &["commit", "-q", "-m", "third"]);
    e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s3", &repo, "Pushed to origin/main.")),
    );
    let out = e.run(&repo, &["errata", "--list"], None);
    assert!(stdout(&out).contains("E-0002"), "{}", stdout(&out));
    assert_eq!(
        e.run(&repo, &["errata", "--withdraw", "E-0002"], None)
            .status
            .code(),
        Some(0)
    );
    let out = e.run(
        &repo,
        &["errata", "--inject", "claude-code"],
        Some(&session_start_json("s9", &repo)),
    );
    assert_eq!(stdout(&out), "{}");
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
}

#[test]
fn row8_usage_and_uninitialised_check() {
    let e = Env::new();
    let repo = e.fixture();
    assert_eq!(
        e.run(&repo, &["check", "--nope"], None).status.code(),
        Some(64)
    );
    assert_eq!(e.run(&repo, &["watch"], None).status.code(), Some(64));
    assert_eq!(e.run(&repo, &["export"], None).status.code(), Some(64));
    assert_eq!(
        e.run(&repo, &["verify", "--against", "rekor"], None)
            .status
            .code(),
        Some(64)
    );
    assert_eq!(e.run(&repo, &["--version"], None).status.code(), Some(0));
    let out = e.run(&repo, &["check", "nothing claimed here"], None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim(), "no claims found");

    let out = e.run(&repo, &["check", "pushed to origin/main"], None);
    assert_eq!(out.status.code(), Some(2));
    assert!(stdout(&out).contains("unsigned · not recorded"));
    assert!(stdout(&out).starts_with("RECEIPT r_----"));
    assert!(!repo.join(".withsay").exists());
    assert!(!e.home().join("keys").exists());
    assert!(!e.home().join(".config").exists());
}

#[test]
fn row9_output_shapes_and_no_colour() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let out = e.run(
        &repo,
        &["check", "--json", "All tests pass and changes are pushed."],
        None,
    );
    let mut v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    for c in v["claims"].as_array_mut().unwrap() {
        c["receipt"] = "<hash>".into();
        c["claim"]["id"] = "<id>".into();
        c["claim"]["text_sha256"] = "<sha>".into();
        let reason = c["reason"].as_str().unwrap().split(' ').map(|w| {
            let hex = w.trim_end_matches(';');
            if hex.len() == 7 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                w.replacen(hex, "<sha>", 1)
            } else {
                w.to_string()
            }
        });
        c["reason"] = reason.collect::<Vec<_>>().join(" ").into();
    }
    insta::assert_json_snapshot!(v);
    for args in [
        vec!["check", "pushed to origin/main"],
        vec!["--no-color", "check", "pushed to origin/main"],
    ] {
        let out = e.run(&repo, &args, None);
        assert!(!out.stdout.contains(&0x1b), "{args:?}");
    }
}

#[test]
fn init_is_idempotent_and_installs_project_hooks() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    e.init(&repo);
    let s: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(repo.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(s["hooks"]["Stop"][0]["hooks"].as_array().unwrap().len(), 2);
    assert!(!e.home().join(".claude/settings.json").exists());
    assert!(repo.join(".withsay/config.toml").exists());
    // Outside a repository: usage error.
    let out = e.run(&e.home(), &["init"], None);
    assert_eq!(out.status.code(), Some(64));
    // A broken settings file is left alone and reported.
    let bad = e.fixture_named("bad");
    std::fs::create_dir_all(bad.join(".claude")).unwrap();
    std::fs::write(bad.join(".claude/settings.json"), "{oops").unwrap();
    let out = e.run(&bad, &["init", "--no-banner"], None);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(bad.join(".claude/settings.json")).unwrap(),
        "{oops"
    );
}
