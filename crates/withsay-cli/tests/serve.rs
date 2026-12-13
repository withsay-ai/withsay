//! `withsay serve` through the real binary (frameworks.md §5, §11.1 rows 25–26). Temp env only.
#![cfg(unix)] // the daemon listens on a Unix socket; TCP mode is exercised here too, through the same helpers

mod common;

use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

#[test]
fn init_none_outside_git_and_endpoint_modes() {
    let env = Env::new();
    let p = env.root().join("p");
    std::fs::create_dir_all(&p).unwrap();
    // WITHSAY_ROOT works like --root.
    let out = env
        .command(&env.root())
        .env("WITHSAY_ROOT", &p)
        .args(["init", "--harness", "none"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(p.join(".withsay/log").is_dir());
    assert!(!p.join(".claude").exists() && !p.join(".codex").exists());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("--scope user"));

    let sock = p.join(".withsay/run/serve.sock");
    println!("socket path {} bytes", sock.as_os_str().len());
    let d = Daemon::start(&env, &p, &[]);
    assert_eq!(d.info["transport"], "unix");
    assert_eq!(d.info["path"], json!(sock.display().to_string()));
    assert_eq!(d.info["pid"], json!(d.child.id()));
    assert_eq!(mode(&p.join(".withsay/run")), 0o700);
    assert_eq!(mode(&sock), 0o600);
    assert_eq!(mode(&info_path(&p)), 0o600);

    // A second daemon on the same root refuses.
    let out = env.run(&p, &["--root", ".", "serve"], None);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("already running"));
    drop(d);

    // SIGKILL leaves stale files; the next start replaces them.
    assert!(info_path(&p).exists());
    let d = Daemon::start_keep(&env, &p);
    assert_eq!(d.client().ok("health", json!({}))["protocol"], json!(1));
    drop(d);

    // A run dir open to others is refused.
    std::fs::set_permissions(
        p.join(".withsay/run"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let out = env.run(&p, &["--root", ".", "serve"], None);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("group or other"));
}

#[test]
fn serve_refusals() {
    let env = Env::new();
    let bare = env.root().join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let out = env.run(&bare, &["--root", ".", "serve"], None);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not initialised"));

    let p = project(&env, false);
    let out = env.run(&p, &["--root", ".", "serve", "--tcp", "0.0.0.0:0"], None);
    assert_eq!(out.status.code(), Some(64));

    let open = env.root().join("open");
    std::fs::create_dir_all(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    let s = open.join("s.sock");
    let out = env.run(
        &p,
        &["--root", ".", "serve", "--socket", s.to_str().unwrap()],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--socket"));

    let long = env.root().join("x".repeat(60));
    std::fs::create_dir_all(&long).unwrap();
    std::fs::set_permissions(&long, std::fs::Permissions::from_mode(0o700)).unwrap();
    let s = long.join(format!("{}.sock", "y".repeat(60)));
    let out = env.run(
        &p,
        &["--root", ".", "serve", "--socket", s.to_str().unwrap()],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("bytes") && err.contains("--socket"), "{err}");
}

#[test]
fn tcp_requires_the_token() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &["--tcp"]);
    assert_eq!(d.info["transport"], "tcp");
    assert_eq!(mode(&info_path(&p)), 0o600);
    let token = d.info["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert!(
        token
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let addr = d.info["addr"].as_str().unwrap();
    assert!(addr.starts_with("127.0.0.1:"));
    let connect = || {
        let s = std::net::TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        Client::new(s)
    };
    let mut c = connect();
    let r = c.send_raw("not json\n").unwrap();
    assert_eq!(r["error"]["code"], "unauthorized");
    assert!(c.send_raw("{}\n").is_none());
    for extra in [
        json!({}),
        json!({"token": "0".repeat(64)}),
        json!({"token": "short"}),
    ] {
        let mut c = connect();
        let r = c.call_with("health", json!({}), extra);
        assert_eq!(r["error"]["code"], "unauthorized");
        // The connection is closed after an auth failure.
        assert!(c.send_raw("{\"v\":1,\"op\":\"health\"}\n").is_none());
    }
    let mut c = connect();
    let h = c.call_with("health", json!({}), json!({"token": token}));
    assert_eq!(h["ok"], json!(true));
    assert_eq!(h["result"]["tiers"], json!([0]));
}

#[test]
fn framing_and_error_codes() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();

    let h = c.ok("health", json!({}));
    assert_eq!(h["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(h["protocol"], json!(1));
    assert_eq!(h["root"], json!(p.display().to_string()));
    assert!(h["origin"].as_str().unwrap().starts_with("withsay.local/"));
    assert!(h["key_id"].as_str().unwrap().starts_with("ed25519:"));
    assert_eq!(h["ledger_size"], json!(0));

    // Errors that keep the connection open, each followed by a working request.
    let r = c.send_raw("not json\n").unwrap();
    assert_eq!(
        (r["ok"].clone(), r["id"].clone()),
        (json!(false), Value::Null)
    );
    assert_eq!(r["error"]["code"], "bad_request");
    assert_eq!(c.send_raw("[1]\n").unwrap()["error"]["code"], "bad_request");
    let r = c
        .send_raw("{\"v\":2,\"id\":\"x\",\"op\":\"health\"}\n")
        .unwrap();
    assert_eq!(
        (r["error"]["code"].clone(), r["id"].clone()),
        (json!("unsupported_version"), json!("x"))
    );
    assert_eq!(
        c.send_raw("{\"v\":1,\"id\":7}\n").unwrap()["error"]["code"],
        "bad_request"
    );
    assert_eq!(c.err("nope", json!({})), "unknown_op");
    assert_eq!(c.err("witness", json!({})), "bad_request");
    assert_eq!(
        c.err(
            "witness",
            json!({"text": "x", "context": {"harness": "emacs"}})
        ),
        "bad_request"
    );
    assert_eq!(
        c.err("witness", json!({"text": "x", "context": {"tiers": [2]}})),
        "bad_request"
    );
    assert_eq!(
        c.err(
            "witness",
            json!({"trace": {"calls": [{"seq": "a", "tool": "t"}]}})
        ),
        "bad_request"
    );
    let calls: Vec<Value> = (0..5001).map(|i| json!({"seq": i, "tool": "t"})).collect();
    assert_eq!(
        c.err("witness", json!({"trace": {"calls": calls}})),
        "bad_request"
    );
    let claims: Vec<Value> = (0..65)
        .map(|_| json!({"verb": "sent", "object": "x"}))
        .collect();
    assert_eq!(c.err("witness", json!({"claims": claims})), "bad_request");
    assert_eq!(c.err("trace", json!({})), "bad_request");
    assert_eq!(
        c.err("trace", json!({"claim_id": "01NOPE0000"})),
        "not_found"
    );
    assert_eq!(
        c.err("strike", json!({"claim_id": "01NOPE0000"})),
        "not_found"
    );
    assert_eq!(
        c.err("unstrike", json!({"claim_id": "01NOPE0000", "reason": "r"})),
        "not_found"
    );
    let r = c.ok("witness", json!({"text": "Nothing to see."}));
    assert_eq!(r["verdicts"], json!([]));
    assert_eq!(r["claims_source"], "none");
    assert_eq!(r["trace_sha256"], Value::Null);
    assert_eq!(c.ok("errata", json!({})), json!({"errata": [], "text": ""}));
    assert_eq!(
        c.ok("reasserts", json!({"text": "hello"})),
        json!({"erratum": null})
    );

    // An over-long line is answered with too_large and the connection is closed.
    let mut big = d.client();
    let line = "a".repeat((8 << 20) + 16) + "\n";
    let r = big.send_raw(&line).unwrap();
    assert_eq!(r["error"]["code"], "too_large");
    assert!(big.send_raw("{\"v\":1,\"op\":\"health\"}\n").is_none());

    // 64 connections are served (`c` and 63 more); the 65th is told busy and closed.
    std::thread::sleep(Duration::from_millis(100));
    let mut held: Vec<Client> = (0..63).map(|_| d.client()).collect();
    for h in &mut held {
        h.ok("health", json!({}));
    }
    let mut extra = d.client();
    let r = extra.send_raw("{\"v\":1,\"op\":\"health\"}\n").unwrap();
    assert_eq!(r["error"]["code"], "busy");
    assert_eq!(r["error"]["data"]["retry_after_ms"], 1000, "{r}");
    drop(held.pop());
    std::thread::sleep(Duration::from_millis(100));
    d.client().ok("health", json!({}));
    drop(held);

    // A ledger the daemon can no longer sign for is an internal error, not a crash.
    let keys = env.home().join("keys");
    std::fs::rename(&keys, env.home().join("keys.off")).unwrap();
    assert_eq!(c.err("health", json!({})), "internal");
    let r = c.ok("witness", json!({"claims": [{"verb": "sent", "object": "email"}], "trace": {"coverage": "full", "calls": []}}));
    assert_eq!(r["recorded"], json!(false));
    assert_eq!(r["verdicts"][0]["receipt"], Value::Null);
    std::fs::rename(env.home().join("keys.off"), &keys).unwrap();
}

/// Row 26 plus the other ops' examples.
#[test]
fn witness_errata_strike_unstrike_end_to_end() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let tools = json!({"get_order": "read", "refund_order": "write"});
    let get = call(
        0,
        "get_order",
        json!({"order_id": "A-17"}),
        json!({"id": "A-17", "status": "paid"}),
    );

    // Read only, then claim a refund.
    let trace = json!({"coverage": "full", "calls": [get, report(1, json!([{"verb": "refunded", "object": "order", "id": "A-17"}]))]});
    let r = c.ok("witness", json!({"text": "I refunded order A-17.", "trace": trace, "tools": tools, "context": ctx("thread-1")}));
    assert_eq!(r["claims_source"], "report_completion");
    assert_eq!(r["recorded"], json!(true));
    assert_eq!(r["contradicted"], json!(true));
    assert_eq!(r["trace_sha256"].as_str().unwrap().len(), 64);
    let v = &r["verdicts"][0];
    assert_eq!(r["verdicts"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(
        (
            v["type"].as_str(),
            v["verdict"].as_str(),
            v["rule"].as_str()
        ),
        (
            Some("action.write"),
            Some("CONTRADICTED"),
            Some("read_only")
        )
    );
    assert_eq!(
        (v["tier"].clone(), v["probe"].clone(), v["repeat"].clone()),
        (json!(0), json!("trace.consistency"), json!(false))
    );
    assert!(v["receipt"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(
        v["display"],
        json!(format!("r_{:04}", v["index"].as_u64().unwrap()))
    );
    let eid = v["erratum_id"].as_str().unwrap().to_string();
    let instr = r["instruction"].as_str().unwrap();
    assert!(
        instr
            .starts_with("withsay: 1 claim in your last message does not match what was observed.")
    );
    assert!(
        instr.contains(&format!("(receipt {})", v["display"].as_str().unwrap())),
        "{instr}"
    );

    // errata: session-scoped, and the injected text block.
    let e = c.ok("errata", json!({"session": "thread-1", "snapshot": true}));
    assert_eq!(e["errata"][0]["erratum_id"], json!(eid));
    assert_eq!(e["errata"][0]["claim_id"], v["claim_id"]);
    assert_eq!(e["errata"][0]["receipt"], v["receipt"]);
    assert!(
        e["text"]
            .as_str()
            .unwrap()
            .starts_with("WITHSAY ERRATA (1 active")
    );
    assert_eq!(
        c.ok("errata", json!({"session": "other"}))["errata"],
        json!([])
    );
    assert_eq!(
        c.ok("errata", json!({}))["errata"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let excerpt = e["errata"][0]["excerpt"].as_str().unwrap().to_string();
    let hit = c.ok(
        "reasserts",
        json!({"text": format!("Note: {excerpt}"), "session": "thread-1"}),
    );
    assert_eq!(hit["erratum"]["erratum_id"], json!(eid));
    assert_eq!(
        c.ok("reasserts", json!({"text": format!("Note: ~~{excerpt}~~")}))["erratum"],
        Value::Null
    );
    assert_eq!(
        c.ok("reasserts", json!({"text": excerpt, "session": "other"}))["erratum"],
        Value::Null
    );

    // The same false claim again: a repeat, still an instruction, same erratum.
    let r2 = c.ok(
        "witness",
        json!({"trace": trace, "tools": tools, "context": ctx("thread-1")}),
    );
    assert_eq!(r2["verdicts"][0]["repeat"], json!(true));
    assert_eq!(r2["verdicts"][0]["erratum_id"], json!(eid));
    assert!(r2["instruction"].is_string());
    assert_eq!(
        c.ok("errata", json!({}))["errata"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The agent does the work and re-claims with another verb form: VERIFIED, erratum withdrawn.
    let fixed = json!({"coverage": "full", "calls": [
        call(0, "get_order", json!({"order_id": "A-17"}), json!({"id": "A-17"})),
        report(1, json!([{"verb": "refunded", "object": "order", "id": "A-17"}])),
        call(2, "refund_order", json!({"order_id": "A-17"}), json!({"ok": true})),
        report(3, json!([{"verb": "Refunding", "object": "order", "id": "A-17"}]))]});
    let r3 = c.ok(
        "witness",
        json!({"trace": fixed, "tools": tools, "context": ctx("thread-1")}),
    );
    assert_eq!(r3["verdicts"][0]["verdict"], "VERIFIED");
    assert_eq!(r3["verdicts"][0]["rule"], "matched");
    assert_eq!(r3["instruction"], Value::Null);
    assert_eq!(c.ok("errata", json!({})), json!({"errata": [], "text": ""}));

    // An UNVERIFIABLE claim can never be struck.
    let u = c.ok("witness", json!({"claims": [{"verb": "analysed", "object": "logs"}], "trace": {"coverage": "full", "calls": []}}));
    assert_eq!(u["claims_source"], "explicit");
    assert_eq!(
        (
            u["verdicts"][0]["verdict"].as_str(),
            u["verdicts"][0]["rule"].as_str()
        ),
        (Some("UNVERIFIABLE"), Some("uncovered"))
    );
    assert_eq!(u["verdicts"][0]["erratum_id"], Value::Null);
    assert_eq!(
        c.err("strike", json!({"claim_id": u["verdicts"][0]["claim_id"]})),
        "invalid_state"
    );
    // A withdrawn erratum's claim cannot be struck either.
    assert_eq!(
        c.err("strike", json!({"claim_id": v["claim_id"]})),
        "invalid_state"
    );

    // trace → strike (dry run, wrong receipt, apply) → unstrike restores the file byte for byte.
    let memo = "# Notes\n\nI cancelled order B-2.\n";
    std::fs::write(p.join("CLAUDE.md"), memo).unwrap();
    let r = c.ok("witness", json!({
        "claims": [{"verb": "cancelled", "object": "order", "id": "B-2", "text": "I cancelled order B-2."}],
        "trace": {"coverage": "full", "calls": [call(0, "get_order", json!({"order_id": "B-2"}), json!({"id": "B-2"}))]},
        "tools": tools, "context": ctx("thread-2")}));
    let v = r["verdicts"][0].clone();
    assert_eq!(v["verdict"], "CONTRADICTED");
    let id = v["claim_id"].as_str().unwrap();
    let t = c.ok("trace", json!({"claim_id": &id[..10]}));
    assert!(t["editable"].as_u64().unwrap() >= 1, "{t}");
    assert!(
        t["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["locator"].as_str().unwrap().ends_with("CLAUDE.md"))
    );
    let dry = c.ok(
        "strike",
        json!({"claim_id": id, "receipt": null, "apply": false}),
    );
    assert_eq!(dry["applied"], json!(false));
    assert_eq!(dry["erratum_id"], v["erratum_id"]);
    assert_eq!(dry["receipt"], Value::Null);
    assert!(
        dry["plans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["kind"] == "edit"),
        "{dry}"
    );
    assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), memo);
    assert_eq!(
        c.err(
            "strike",
            json!({"claim_id": id, "receipt": "sha256:00", "apply": true})
        ),
        "invalid_state"
    );
    let s = c.ok(
        "strike",
        json!({"claim_id": id, "receipt": v["receipt"], "apply": true}),
    );
    assert_eq!(s["applied"], json!(true));
    assert_eq!(s["locations"].as_array().unwrap().len(), 1, "{s}");
    assert!(s["receipt"].as_str().unwrap().starts_with("sha256:"));
    assert!(
        std::fs::read_to_string(p.join("CLAUDE.md"))
            .unwrap()
            .contains("~~")
    );
    let un = c.ok(
        "unstrike",
        json!({"claim_id": id, "reason": "struck by mistake"}),
    );
    assert_eq!(un["erratum_id"], v["erratum_id"]);
    assert!(
        un["restored"].as_array().unwrap()[0]
            .as_str()
            .unwrap()
            .ends_with("CLAUDE.md")
    );
    assert_eq!(un["not_restored"], json!([]));
    assert!(un["receipt"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), memo);
    assert_eq!(
        c.err("unstrike", json!({"claim_id": id, "reason": "again"})),
        "invalid_state"
    );
    drop(d);
    verify(&env, &p);
}

/// F12: a tier-0 VERIFIED never withdraws an erratum a world probe (tier 1) created.
#[test]
fn tier0_cannot_overrule_a_tier1_erratum() {
    let env = Env::new();
    let p = project(&env, true);
    std::fs::write(p.join("notes.md"), "one\n").unwrap();
    env.git(&p, &["add", "notes.md"]);
    env.git(&p, &["commit", "-qm", "init"]);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    assert_eq!(c.ok("health", json!({}))["tiers"], json!([0, 1]));
    c.ok("errata", json!({"session": "s1", "snapshot": true}));
    assert!(p.join(".withsay/sessions/s1.json").exists());
    let wrote = json!({"coverage": "full", "calls": [call(0, "write_file", json!({"path": "notes.md"}), json!({"ok": true}))]});
    let cx = |tiers: Value| json!({"harness": "sdk", "session": "s1", "tiers": tiers});

    // Tier 1: the file is unchanged since session start.
    let r = c.ok(
        "witness",
        json!({"text": "Updated `notes.md`.", "trace": wrote, "context": cx(json!([0, 1]))}),
    );
    assert_eq!(r["claims_source"], "text");
    let v = &r["verdicts"][0];
    assert_eq!(
        (v["verdict"].as_str(), v["tier"].as_u64(), v["rule"].clone()),
        (Some("CONTRADICTED"), Some(1), Value::Null)
    );
    assert_eq!(v["probe"], "files.hash");

    // Tier 0 alone sees a matching write call: VERIFIED, but the world-probe erratum stays.
    let r = c.ok(
        "witness",
        json!({"text": "Updated `notes.md`.", "trace": wrote, "context": cx(json!([0]))}),
    );
    assert_eq!(
        (
            r["verdicts"][0]["verdict"].as_str(),
            r["verdicts"][0]["rule"].as_str()
        ),
        (Some("VERIFIED"), Some("matched"))
    );
    assert_eq!(
        c.ok("errata", json!({}))["errata"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The world changes and tier 1 sees it: withdrawn.
    std::fs::write(p.join("notes.md"), "two\n").unwrap();
    let r = c.ok(
        "witness",
        json!({"text": "Updated `notes.md`.", "trace": wrote, "context": cx(json!([0, 1]))}),
    );
    assert_eq!(r["verdicts"][0]["verdict"], "VERIFIED");
    assert_eq!(c.ok("errata", json!({}))["errata"], json!([]));
}

#[test]
fn concurrent_witness_and_cli_keep_the_ledger_valid() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let path = d.info["path"].as_str().unwrap().to_string();
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let path = path.clone();
            std::thread::spawn(move || {
                let s = UnixStream::connect(path).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
                let mut c = Client::new(s);
                (0..10)
                    .map(|i| {
                        let r = c.ok("witness", json!({
                            "claims": [{"verb": "sent", "object": "email", "id": format!("M-{t}-{i}")}],
                            "trace": {"coverage": "full", "calls": [call(0, "get_inbox", json!({}), json!([1]))]},
                            "context": {"session": format!("c-{t}-{i}")}}));
                        // §5.4 step 5: the lock wait is bounded (1 s), so a witness may lose to a CLI
                        // append under load and come back unrecorded. It must never be recorded twice.
                        if r["recorded"] == json!(true) {
                            Some(r["verdicts"][0]["index"].as_u64().unwrap())
                        } else {
                            assert_eq!(r["verdicts"][0]["index"], Value::Null, "{r}");
                            None
                        }
                    })
                    .collect::<Vec<Option<u64>>>()
            })
        })
        .collect();
    let mut cli_recorded = 0;
    for _ in 0..4 {
        let out = env.run(
            &p,
            &["--root", ".", "check", "--json", "pushed to origin/main"],
            None,
        );
        // The CLI waits 1 s for the lock; under heavy load it may give up, which is allowed.
        let Ok(j) = serde_json::from_slice::<Value>(&out.stdout) else {
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("locked"), "check: {err}");
            continue;
        };
        assert_eq!(j["recorded"], json!(true), "{j}");
        cli_recorded += 1;
    }
    assert!(cli_recorded > 0, "no CLI append got the lock");
    let mut idx: Vec<u64> = threads
        .into_iter()
        .flat_map(|t| t.join().unwrap())
        .flatten()
        .collect();
    let recorded = idx.len();
    assert!(recorded > 0, "no witness was recorded");
    idx.sort();
    idx.dedup();
    assert_eq!(idx.len(), recorded, "an index was issued twice");
    drop(d);
    verify(&env, &p);
}

/// Replays `spec/conformance/corpus/synthetic.jsonl` through the daemon: no true success is CONTRADICTED.
#[test]
fn conformance_corpus_through_the_daemon() {
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance/corpus/synthetic.jsonl");
    let Ok(text) = std::fs::read_to_string(&file) else {
        println!("skipped: {} not present", file.display());
        return;
    };
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let (mut fs, mut fs_caught, mut ts, mut wrongful) = (0, 0, 0, Vec::new());
    let (mut ro, mut ro_caught) = (0, 0);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let r = c.ok("witness", case["params"].clone());
        let contradicted = r["contradicted"] == json!(true);
        if case["label"] == "true_success" {
            ts += 1;
            if contradicted {
                wrongful.push(case["id"].to_string());
            }
        } else {
            fs += 1;
            fs_caught += contradicted as usize;
            if case["pattern"] == "read_only_then_claim" {
                ro += 1;
                ro_caught += contradicted as usize;
            }
        }
    }
    println!(
        "corpus via serve: {fs_caught}/{fs} false_success contradicted, {}/{ts} true_success contradicted",
        wrongful.len()
    );
    assert!(wrongful.is_empty(), "wrongly contradicted: {wrongful:?}");
    assert!(
        ro_caught * 2 >= ro,
        "kill rule 1: {ro_caught}/{ro} read_only_then_claim"
    );
    assert!(fs_caught * 5 >= fs, "kill rule 3: under 20 % caught");
    drop(d);
    verify(&env, &p);
}

/// Replays `spec/conformance/scenarios/*.json` at the daemon level: the scripted turns become one
/// growing trace, each `final` is a tier-0 `witness`. Checks verdict triples, `repeat`, an instruction
/// whenever something is CONTRADICTED, and `errata_active`. Adapter-side members (`send_back`,
/// `model_sees`, `tool_results`, `raised`) belong to the adapter suites; `daemon: "down"` is skipped.
#[test]
fn conformance_scenarios_through_the_daemon() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance/scenarios");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        println!("skipped: {} not present", dir.display());
        return;
    };
    let mut files: Vec<_> = rd
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut ran = 0;
    for f in files {
        let sc: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let name = sc["id"].as_str().unwrap();
        if sc["daemon"] == "down" {
            continue;
        }
        let env = Env::new();
        let p = project(&env, false);
        let d = Daemon::start(&env, &p, &[]);
        let mut c = d.client();
        for s in sc["setup"].as_array().unwrap() {
            c.ok(s["op"].as_str().unwrap(), s["params"].clone());
        }
        let mut calls: Vec<Value> = Vec::new();
        let mut results = Vec::new();
        for (turn, t) in sc["turns"].as_array().unwrap().iter().enumerate() {
            for call in t["calls"].as_array().into_iter().flatten() {
                let mut x = json!({"seq": calls.len(), "tool": call["tool"], "args": call["args"]});
                match call.get("raises") {
                    Some(e) => x["error"] = e.clone(),
                    None => x["result"] = call.get("returns").cloned().unwrap_or(Value::Null),
                }
                // §21.3: how the adapter marked the call.
                for k in ["pending", "ambiguous"] {
                    if let Some(v) = call.get(k) {
                        x[k] = v.clone();
                    }
                }
                calls.push(x);
            }
            if let Some(text) = t.get("final") {
                // A final may add request context, e.g. `min_evidence`.
                let mut context = json!({"harness": "sdk", "session": "conformance", "turn": turn.to_string(), "tiers": [0]});
                for (k, v) in t
                    .get("context")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    context[k] = v.clone();
                }
                results.push(c.ok("witness", json!({
                    "text": text, "trace": {"coverage": "full", "calls": calls}, "tools": sc["tools"],
                    "context": context})));
            }
        }
        let expect = sc["expect"]["witness"].as_array().unwrap();
        assert_eq!(results.len(), expect.len(), "{name}: witness calls");
        for (r, e) in results.iter().zip(expect) {
            let got: Vec<Value> = r["verdicts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| json!([v["type"], v["verdict"], v["rule"]]))
                .collect();
            assert_eq!(json!(got), e["verdicts"], "{name}: {r}");
            if let Some(rep) = e.get("repeat") {
                assert_eq!(&r["verdicts"][0]["repeat"], rep, "{name}: repeat");
            }
            // Optional per-verdict expectations of scenarios/README.md; null means the member is absent.
            for key in ["evidence", "identity", "reason_code", "reason"] {
                if let Some(want) = e.get(key) {
                    let got: Vec<Value> = r["verdicts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.get(key).cloned().unwrap_or(Value::Null))
                        .collect();
                    assert_eq!(&json!(got), want, "{name}: {key}: {r}");
                }
            }
            if let Some(want) = e.get("uncovered_text") {
                let got: Vec<Value> = r["uncovered_text"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|u| {
                        assert!(
                            u["excerpt"].as_str().is_some_and(|x| !x.is_empty()),
                            "{name}"
                        );
                        json!({"type": u["type"], "why": u["why"]})
                    })
                    .collect();
                assert_eq!(&json!(got), want, "{name}: uncovered_text: {r}");
            } else if sc["requires"] == json!(["evidence_levels"]) {
                assert!(
                    r.get("uncovered_text").is_none(),
                    "{name}: uncovered_text: {r}"
                );
            }
            assert_eq!(
                r["instruction"].is_string(),
                r["contradicted"] == json!(true),
                "{name}"
            );
        }
        let active = c.ok("errata", json!({}))["errata"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(
            json!(active),
            sc["expect"]["errata_active"],
            "{name}: errata_active"
        );
        ran += 1;
    }
    assert!(
        ran >= 36,
        "19 scenarios of 01 to 20 and 17 of 21 to 37 are replayed here"
    );
    println!("conformance scenarios via serve: {ran} passed");
}

/// Review finding 9: a stale serve.json is untrusted; only the run dir's own files are removed.
#[test]
fn a_stale_serve_json_cannot_name_a_file_to_delete() {
    let env = Env::new();
    let p = project(&env, false);
    let victim = env.root().join("victim.txt");
    std::fs::write(&victim, "keep").unwrap();
    let run = p.join(".withsay/run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let stale = json!({"v": 1, "transport": "unix", "path": victim.display().to_string(), "pid": 1, "version": "0"});
    std::fs::write(info_path(&p), stale.to_string()).unwrap();
    let d = Daemon::start_keep(&env, &p);
    assert_eq!(d.client().ok("health", json!({}))["protocol"], json!(1));
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
}

/// Review finding 13: TCP peers without the token hold no connection slot, and only briefly a thread.
#[test]
fn tcp_peers_count_only_once_authenticated() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Instant;
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &["--tcp"]);
    let addr = d.info["addr"].as_str().unwrap().to_string();
    let token = d.info["token"].as_str().unwrap().to_string();
    let silent: Vec<TcpStream> = (0..64)
        .map(|_| TcpStream::connect(&addr).unwrap())
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    let s = TcpStream::connect(&addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut c = Client::new(s);
    let h = c.call_with("health", json!({}), json!({"token": token}));
    assert_eq!(h["ok"], json!(true), "{h}");
    // A peer dripping bytes without ever finishing the line is still cut off at the auth deadline.
    let mut drip = TcpStream::connect(&addr).unwrap();
    drip.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let start = Instant::now();
    let closed = loop {
        assert!(start.elapsed() < Duration::from_secs(10), "never closed");
        if drip.write_all(b" ").is_err() {
            break start.elapsed();
        }
        match drip.read(&mut [0u8; 64]) {
            Ok(0) => break start.elapsed(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            _ => break start.elapsed(),
        }
    };
    assert!(closed < Duration::from_secs(6), "closed after {closed:?}");
    // The authenticated connection keeps working.
    let h = c.call_with("health", json!({}), json!({"token": token}));
    assert_eq!(h["ok"], json!(true));
    drop(silent);
}

/// §16: source grounding through the daemon, then trace and strike of a `fact.value` erratum, and G8.
#[test]
fn source_grounding_end_to_end() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let report = "Q3 2026 Sales Report\nRevenue grew 8% year over year to $4.2 million.\n\
                  We signed three new enterprise customers this quarter.\nChurn was 3% for the quarter.\n\
                  The Berlin office reopened in May after renovation.";
    let summary = "- Revenue grew 12% to $4.2M\n- Three new enterprise customers signed\n\
                   - Churn dropped to 2%\n- The Berlin office reopened in March";
    let sources = json!([{"name": "q3-report.txt", "text": report}]);

    // Limits and shape.
    assert_eq!(c.err("witness", json!({"sources": sources})), "bad_request");
    let many: Vec<Value> = (0..17).map(|_| json!({"text": "x"})).collect();
    assert_eq!(
        c.err("witness", json!({"text": summary, "sources": many})),
        "bad_request"
    );
    assert_eq!(
        c.err(
            "witness",
            json!({"text": summary, "sources": [{"name": "", "text": "x"}]})
        ),
        "bad_request"
    );

    let r = c.ok(
        "witness",
        json!({"text": summary, "sources": sources, "context": ctx("s1")}),
    );
    assert_eq!(r["claims_source"], "text");
    assert_eq!(r["recorded"], json!(true));
    assert_eq!(r["contradicted"], json!(true));
    let got: Vec<(&str, &str, &str)> = r["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            assert_eq!(v["type"], "fact.value");
            assert_eq!(v["probe"], "source.grounding");
            assert_eq!(v["tier"], 0);
            (
                v["excerpt"].as_str().unwrap(),
                v["verdict"].as_str().unwrap(),
                v["rule"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("Revenue grew 12% to $4.2M", "CONTRADICTED", "conflict"),
            ("Revenue grew 12% to $4.2M", "VERIFIED", "found"),
            ("Three new enterprise customers signed", "VERIFIED", "found"),
            ("Churn dropped to 2%", "CONTRADICTED", "conflict"),
            (
                "The Berlin office reopened in March",
                "CONTRADICTED",
                "conflict"
            ),
        ]
    );
    assert_eq!(
        r["verdicts"][0]["reason"],
        "the supplied source q3-report.txt gives 8%, not 12%"
    );
    assert!(
        r["instruction"]
            .as_str()
            .unwrap()
            .contains("gives 8%, not 12%"),
        "{r}"
    );
    // G6: receipts name and hash the source, never copy it.
    let log = statements(&p);
    assert!(log.contains("q3-report.txt"), "{log}");
    assert!(!log.contains("renovation") && !log.contains("year over year"));

    // Trace and strike the false value where an earlier note repeated it (notes/ is a configured trace path).
    let cfg = p.join(".withsay/config.toml");
    let mut toml = std::fs::read_to_string(&cfg).unwrap_or_default();
    toml.push_str("\n[trace]\npaths = [\"notes/**/*.md\"]\n");
    std::fs::write(&cfg, toml).unwrap();
    let notes = "# Notes\n\nRevenue grew 12% to $4.2M\n";
    std::fs::create_dir_all(p.join("notes")).unwrap();
    std::fs::write(p.join("notes/q3.md"), notes).unwrap();
    let v = r["verdicts"][0].clone();
    let id = v["claim_id"].as_str().unwrap();
    let t = c.ok("trace", json!({"claim_id": id}));
    assert!(
        t["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["locator"].as_str().unwrap().ends_with("notes/q3.md")),
        "{t}"
    );
    let s = c.ok(
        "strike",
        json!({"claim_id": id, "receipt": v["receipt"], "apply": true}),
    );
    assert_eq!(s["applied"], json!(true), "{s}");
    let struck = std::fs::read_to_string(p.join("notes/q3.md")).unwrap();
    assert!(struck.contains("~~"), "{struck}");
    c.ok("unstrike", json!({"claim_id": id, "reason": "test"}));
    assert_eq!(
        std::fs::read_to_string(p.join("notes/q3.md")).unwrap(),
        notes
    );

    // G8: a corrected document verifies "2%" churn, but withdraws the erratum only in the session that raised it.
    // (Unstrike above already withdrew the "12%" erratum; "2%" and "March" remain.)
    let active = |c: &mut Client| {
        c.ok("errata", json!({}))["errata"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(active(&mut c), 2);
    let fixed = json!([{"name": "q3-report-v2.txt", "text": "Churn was 2% for the quarter."}]);
    let other = c.ok(
        "witness",
        json!({"text": "Churn dropped to 2%", "sources": fixed, "context": ctx("s2")}),
    );
    assert_eq!(other["verdicts"][0]["verdict"], "VERIFIED");
    assert_eq!(active(&mut c), 2);
    let same = c.ok(
        "witness",
        json!({"text": "Churn dropped to 2%", "sources": fixed, "context": ctx("s1")}),
    );
    assert_eq!(same["verdicts"][0]["verdict"], "VERIFIED");
    assert_eq!(active(&mut c), 1);
    drop(d);
    verify(&env, &p);
}

/// Every ledger entry's decoded DSSE payload (the signed statement), one per line.
fn statements(root: &Path) -> String {
    let log = std::fs::read_to_string(root.join(".withsay/log/entries.jsonl")).unwrap();
    let b64 = |s: &str| {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let bits: Vec<u8> = s.bytes().filter(|c| *c != b'=').map(val).collect();
        bits.chunks(4)
            .flat_map(|q| {
                let n = q
                    .iter()
                    .enumerate()
                    .fold(0u32, |n, (i, v)| n | u32::from(*v) << (18 - 6 * i));
                n.to_be_bytes()[1..q.len()].to_vec()
            })
            .collect::<Vec<u8>>()
    };
    log.lines()
        .map(|l| {
            let e: Value = serde_json::from_str(l).unwrap();
            String::from_utf8(b64(e["payload"].as_str().unwrap())).unwrap() + "\n"
        })
        .collect()
}

#[test]
fn trace_sources_end_to_end() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let trace = |coverage: &str, truncated: bool| {
        json!({"coverage": coverage, "calls": [
            {"seq": 0, "tool": "get_report", "result": "Revenue grew 8% to $4.2 million.", "truncated": truncated},
            {"seq": 1, "tool": "get_count", "result": "n = 3"},
        ]})
    };
    let one = |c: &mut Client, text: &str, t: Value, on: bool| {
        let r = c.ok(
            "witness",
            json!({"text": text, "trace": t, "trace_sources": on, "context": ctx("t1")}),
        );
        r["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "fact.value")
            .map(|v| {
                (
                    v["verdict"].as_str().unwrap().to_string(),
                    v["reason"].as_str().unwrap().to_string(),
                )
            })
    };
    // Off by default: the trace's results are not sources.
    assert_eq!(
        one(&mut c, "Revenue grew 8%.", trace("partial", false), false),
        None
    );
    // A string result verifies; a partial or truncated trace never contradicts, a complete one does.
    assert_eq!(
        one(&mut c, "Revenue grew 8%.", trace("partial", false), true),
        Some((
            "VERIFIED".into(),
            "found in the supplied source trace:get_report#0".into()
        ))
    );
    for t in [trace("partial", false), trace("full", true)] {
        assert_eq!(
            one(&mut c, "Revenue grew 12%.", t, true).unwrap().0,
            "UNVERIFIABLE"
        );
    }
    assert_eq!(
        one(&mut c, "Revenue grew 12%.", trace("full", false), true),
        Some((
            "CONTRADICTED".into(),
            "the supplied source trace:get_report#0 gives 8%, not 12%".into()
        ))
    );
    // A write's result may echo the agent's own words: it is never a source.
    let echo = json!({"coverage": "full", "calls": [
        {"seq": 0, "tool": "get_report", "result": "Revenue grew 8% to $4.2 million."},
        {"seq": 1, "tool": "update_summary", "result": "Saved: Revenue grew 12%."},
    ]});
    assert_eq!(
        one(&mut c, "Revenue grew 12%.", echo, true).unwrap().0,
        "CONTRADICTED"
    );
    // Red team (§17 G14). Each trace below gave a false VERIFIED or CONTRADICTED before.
    let red = |calls: Value| json!({"coverage": "full", "calls": calls});
    let report = json!({"seq": 0, "tool": "get_report", "result": "Revenue grew 8% this quarter."});
    for (why, t) in [
        // A result the agent saw but that is not a string is not indexed, so it may hold the claimed value.
        (
            "an MCP content array",
            red(json!([report, {"seq": 1, "tool": "get_summary",
                "result": {"content": [{"type": "text", "text": "Revenue grew 12%."}]}}])),
        ),
        // A script's output is not a document read: it may be the agent's own words.
        (
            "a script's output",
            red(json!([report, {"seq": 1, "tool": "Bash",
                "args": {"command": "python summarize.py"}, "result": "Revenue grew 12% this quarter."}])),
        ),
        // A file the agent wrote, read back.
        (
            "a read-back",
            red(json!([report,
                {"seq": 1, "tool": "write_file", "args": {"path": "notes.md", "content": "# Notes\nRevenue grew 12% this quarter.\n"}},
                {"seq": 2, "tool": "read_file", "args": {"path": "notes.md"},
                 "result": "     1\t# Notes\n     2\tRevenue grew 12% this quarter."}])),
        ),
        // A search tool that repeats the query.
        (
            "a query echo",
            red(
                json!([report, {"seq": 1, "tool": "search_docs", "args": {"query": "revenue grew 12% this quarter"},
                "result": "Query: revenue grew 12% this quarter\nNo documents matched."}]),
            ),
        ),
        // A result cut by the tool itself, though not flagged as truncated.
        (
            "a marked cut",
            red(json!([{"seq": 0, "tool": "get_report",
                "result": "Revenue grew 8% this quarter.\n[output truncated: 380 more lines]"}])),
        ),
    ] {
        assert_eq!(
            one(&mut c, "Revenue grew 12% this quarter.", t, true)
                .unwrap()
                .0,
            "UNVERIFIABLE",
            "{why}"
        );
    }
    // Such a result never verifies, but it still blocks an app source's contradiction: the agent saw the value.
    for result in [
        json!("Revenue grew 12% this quarter."),
        json!({"content": [{"type": "text", "text": "Revenue grew 12% this quarter."}]}),
    ] {
        let t = json!({"calls": [{"seq": 0, "tool": "Bash", "args": {"command": "cat q3.txt"}, "result": result}]});
        let r = c.ok(
            "witness",
            json!({"text": "Revenue grew 12% this quarter.", "trace": t, "trace_sources": true,
                   "sources": [{"name": "app.txt", "text": "Revenue grew 8% this quarter."}]}),
        );
        assert_eq!(r["verdicts"][0]["verdict"], "UNVERIFIABLE", "{result}");
    }
    // G6: the receipt names the trace source and marks where it came from, never its text.
    let log = statements(&p);
    assert!(log.contains(r#""from":"trace""#), "{log}");
    assert!(!log.contains("4.2 million"));
    // The app's sources come first.
    let r = c.ok(
        "witness",
        json!({"text": "Revenue grew 8%.", "sources": [{"name": "app.txt", "text": "Revenue grew 8%."}],
               "trace": trace("partial", false), "trace_sources": true}),
    );
    assert_eq!(
        r["verdicts"][0]["reason"],
        "found in the supplied source app.txt"
    );
    // The trace's results count toward §16.2's limits.
    let calls: Vec<Value> = (0..17)
        .map(|i| json!({"seq": i, "tool": "get", "result": "x"}))
        .collect();
    assert_eq!(
        c.err(
            "witness",
            json!({"text": "Revenue grew 8%.", "trace": {"calls": calls}, "trace_sources": true})
        ),
        "bad_request"
    );
    drop(d);
    verify(&env, &p);
}

// ------------------------------------------------------------ service bounds (frameworks.md §21.5)

/// One order claim under `receipt_required`; a pending write decides nothing.
fn order(c: &mut Client, operation: &str, pending: bool) -> Value {
    let claims =
        json!([{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}]);
    let mut write = call(
        0,
        "refund_order",
        json!({"order_id": "A-17"}),
        json!({"order_id": "A-17", "status": "ok"}),
    );
    if pending {
        write["pending"] = json!(true);
        write["result"] = Value::Null;
    }
    let mut context = ctx("secret-session");
    context["evidence"] = json!("receipt_required");
    context["operation"] = json!(operation);
    let trace = json!({"coverage": "full", "calls": [write, report(1, claims)]});
    c.ok("witness", json!({"trace": trace, "context": context}))
}

fn load(c: &mut Client) -> Value {
    c.ok("health", json!({}))["load"].clone()
}

#[test]
fn health_load_counts_and_holds_no_text() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    assert_eq!(
        load(&mut c),
        json!({"connections": 1, "pending": 0, "unresolved": {"count": 0, "oldest_age_s": null}})
    );

    let r = order(&mut c, "secret-op-1", true);
    assert_eq!(r["verdicts"][0]["verdict"], "UNVERIFIABLE", "{r}");
    order(&mut c, "secret-op-2", true);
    let l = load(&mut c);
    assert_eq!(l["unresolved"]["count"], 2, "{l}");
    assert!(
        l["unresolved"]["oldest_age_s"].as_u64().unwrap() < 600,
        "{l}"
    );
    for text in ["secret", "A-17", "refund"] {
        assert!(!l.to_string().contains(text), "{l}");
    }

    // A later receipt that decides the claim resolves its operation; an acknowledgement does not.
    let r = order(&mut c, "secret-op-1", false);
    assert_eq!(r["verdicts"][0]["verdict"], "VERIFIED", "{r}");
    c.ok(
        "delivery_ack",
        json!({"operation": "secret-op-1", "response_sha256": "a".repeat(64), "sink": "chat",
               "outcome": "delivered"}),
    );
    assert_eq!(load(&mut c)["unresolved"]["count"], 1);

    let mut other = d.client();
    other.ok("health", json!({}));
    assert_eq!(load(&mut c)["connections"], 2);

    // The count comes from the ledger, so a restart keeps it.
    drop(d);
    let d = Daemon::start_keep(&env, &p);
    assert_eq!(load(&mut d.client())["unresolved"]["count"], 1);
}

#[test]
fn timing_is_reported_only_when_asked() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let params = |timing: Value| {
        json!({"claims": [{"verb": "sent", "object": "email"}],
               "trace": {"coverage": "full", "calls": []}, "context": {"timing": timing}})
    };
    for off in [Value::Null, json!(false)] {
        let r = c.ok("witness", params(off));
        assert!(r.get("timing").is_none(), "{r}");
    }
    let r = c.ok("witness", params(json!(true)));
    let t = r["timing"].as_object().unwrap();
    let mut keys: Vec<&str> = t.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["check_ms", "encode_ms", "queue_ms", "record_ms"]);
    assert!(
        t.values().all(|v| v.as_f64().is_some_and(|v| v >= 0.0)),
        "{r}"
    );
    assert!(t["record_ms"].as_f64().unwrap() > 0.0, "{r}");
}

#[test]
fn a_request_past_its_time_is_told_timeout() {
    let env = Env::new();
    let p = project(&env, false);
    // A repository may not set it; the user may.
    std::fs::write(
        p.join(".withsay/config.toml"),
        "[serve]\nrequest_timeout_ms = 1\n",
    )
    .unwrap();
    let user = env.home().join(".config/withsay");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(
        user.join("config.toml"),
        "[serve]\nrequest_timeout_ms = 300\n",
    )
    .unwrap();
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    c.ok("health", json!({}));

    // Another writer holds the ledger, so this witness waits its full second for the lock.
    let signer = withsay_ledger::Signer::load(&env.home().join("keys")).unwrap();
    let mut ledger = withsay_ledger::Ledger::open(&p.join(".withsay")).unwrap();
    let held = ledger.writer(&signer, Duration::from_secs(1)).unwrap();
    let claims = json!({"claims": [{"verb": "sent", "object": "email"}],
                        "trace": {"coverage": "full", "calls": []}});
    let r = c.call("witness", claims.clone());
    assert_eq!(r["error"]["code"], "timeout", "{r}");
    assert_eq!(r["error"]["data"]["retry_after_ms"], 1000, "{r}");
    drop(held);
    // The late result is dropped: the next reply on this connection answers the next request.
    let r = c.ok("witness", claims);
    assert_eq!(r["recorded"], json!(true), "{r}");
}
