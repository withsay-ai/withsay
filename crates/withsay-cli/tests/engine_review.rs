//! v0.4 review regressions for `engine::witness` through a real daemon (findings 7 and 10). Temp env only.
#![cfg(unix)] // the daemon helper speaks over a Unix socket

mod common;

use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::path::Path;
use withsay_ledger::Ledger;

fn refund_claim() -> Value {
    json!([{"verb": "refunded", "object": "order", "id": "A-17"}])
}

fn read_only() -> Value {
    json!({"coverage": "full", "calls": [
        call(0, "get_order", json!({"order_id": "A-17"}), json!({"id": "A-17"})),
        report(1, refund_claim())]})
}

fn refunded() -> Value {
    json!({"coverage": "full", "calls": [
        call(0, "refund_order", json!({"order_id": "A-17"}), json!({"ok": true})),
        report(1, refund_claim())]})
}

fn active(c: &mut Client, session: Option<&str>) -> Vec<Value> {
    c.ok("errata", json!({ "session": session }))["errata"]
        .as_array()
        .unwrap()
        .clone()
}

/// Review 7 (F15): a VERIFIED in one session never withdraws another session's erratum.
#[test]
fn review7_verified_withdraws_only_its_own_sessions_erratum() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let w = |c: &mut Client, trace: Value, s: &str| {
        c.ok("witness", json!({"trace": trace, "context": ctx(s)}))["verdicts"][0]["verdict"]
            .as_str()
            .unwrap()
            .to_string()
    };

    assert_eq!(w(&mut c, read_only(), "tenant-a"), "CONTRADICTED");
    assert_eq!(w(&mut c, refunded(), "tenant-b"), "VERIFIED");
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 1);

    // Positive: B's own erratum is withdrawn by B's VERIFIED; A's stays.
    assert_eq!(w(&mut c, read_only(), "tenant-b"), "CONTRADICTED");
    assert_eq!(active(&mut c, None).len(), 2);
    assert_eq!(w(&mut c, refunded(), "tenant-b"), "VERIFIED");
    assert_eq!(active(&mut c, Some("tenant-b")).len(), 0);
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 1);

    // Same text active in two sessions, A's older: A's repeat cites A's erratum, and A's VERIFIED
    // withdraws A's, not the newer one from C.
    let erratum = |c: &mut Client, s: &str| {
        c.ok("witness", json!({"trace": read_only(), "context": ctx(s)}))["verdicts"][0]["erratum_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let a_id = active(&mut c, Some("tenant-a"))[0]["erratum_id"]
        .as_str()
        .unwrap()
        .to_string();
    let c_id = erratum(&mut c, "tenant-c");
    assert_ne!(c_id, a_id);
    assert_eq!(
        erratum(&mut c, "tenant-a"),
        a_id,
        "a repeat cites its own session's erratum"
    );
    assert_eq!(w(&mut c, refunded(), "tenant-a"), "VERIFIED");
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 0);
    assert_eq!(active(&mut c, Some("tenant-c")).len(), 1);
    // A repeats with its own erratum withdrawn: it must not cite C's.
    let again = c.ok(
        "witness",
        json!({"trace": read_only(), "context": ctx("tenant-a")}),
    );
    assert_eq!(again["verdicts"][0]["verdict"], "CONTRADICTED");
    assert_ne!(again["verdicts"][0]["erratum_id"], json!(c_id));
    drop(d);
    verify(&env, &p);
}

fn ledger_claim(p: &Path, id: &str) -> withsay_ledger::ReceiptRow {
    Ledger::open(&p.join(".withsay"))
        .unwrap()
        .index()
        .claim(id)
        .unwrap()
        .unwrap()
}

/// Review 10 (§2.4 rule 4): object fields and the tool's error text are stored like the excerpt.
#[test]
fn review10_receipts_redact_and_cap_object_fields_and_errors() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();

    // An email id still matches the raw trace, but is not stored in plain text.
    let email = "jane.doe@example.com";
    let claims =
        json!([{"verb": "emailed", "object": "customer", "id": email, "tool": "send_email"}]);
    let trace = json!({"coverage": "full", "calls": [
        call(0, "send_email", json!({"to": email}), json!({"ok": true})),
        report(1, claims)]});
    let r = c.ok("witness", json!({"trace": trace, "context": ctx("s")}));
    let v = &r["verdicts"][0];
    assert_eq!(
        (v["verdict"].as_str(), v["rule"].as_str()),
        (Some("VERIFIED"), Some("matched"))
    );
    let row = ledger_claim(&p, v["claim_id"].as_str().unwrap());
    let stored = serde_json::to_string(&row.claim).unwrap();
    assert!(!stored.contains("jane.doe"), "{stored}");

    // A 50,000-char id, verb and tool are capped.
    let long = "x".repeat(50_000);
    let claims =
        json!([{"verb": format!("refunded {long}"), "object": "order", "id": long, "tool": long}]);
    let r = c.ok(
        "witness",
        json!({"claims": claims, "trace": {"coverage": "partial", "calls": []}}),
    );
    let row = ledger_claim(&p, r["verdicts"][0]["claim_id"].as_str().unwrap());
    let o = row.claim.unwrap().object;
    for f in [o.id, o.verb, o.tool] {
        assert!(f.unwrap().chars().count() <= 200);
    }

    // A secret in the tool's error text reaches neither the receipt nor the errata block.
    let secret = "sk-live-4eC39HqLyjWDarjtT1zdp7dc";
    let trace = json!({"coverage": "full", "calls": [
        {"seq": 0, "tool": "refund_order", "args": {"order_id": "A-17"}, "error": format!("bad key {secret}")},
        report(1, refund_claim())]});
    let r = c.ok("witness", json!({"trace": trace, "context": ctx("s")}));
    let v = &r["verdicts"][0];
    assert_eq!(v["rule"], "all_failed");
    assert!(!v["reason"].as_str().unwrap().contains("sk-live"), "{v}");
    assert!(!r["instruction"].as_str().unwrap().contains("sk-live"));
    let row = ledger_claim(&p, v["claim_id"].as_str().unwrap());
    assert!(
        !serde_json::to_string(&row.observed)
            .unwrap()
            .contains("sk-live")
    );
    assert!(!row.reason.unwrap().contains("sk-live"));
    assert!(
        !c.ok("errata", json!({}))["text"]
            .as_str()
            .unwrap()
            .contains("sk-live")
    );

    // MAX_CLAIMS holds for claims read from report_completion too.
    let many: Vec<Value> = (0..65)
        .map(|i| json!({"verb": "refunded", "object": "order", "id": format!("A-{i}")}))
        .collect();
    let trace = json!({"coverage": "full", "calls": [report(0, json!(many))]});
    assert_eq!(c.err("witness", json!({"trace": trace})), "bad_request");
    drop(d);
    verify(&env, &p);
}

/// `.withsay/mcp/` holds tool arguments and results: private like the files in it.
#[test]
fn mcp_history_dir_is_private() {
    let env = Env::new();
    let p = project(&env, false);
    let _ = env.run(
        &p,
        &["--root", ".", "mcp", "--session", "s1", "--", "true"],
        Some(""),
    );
    assert_eq!(mode(&p.join(".withsay/mcp")), 0o700);
}

// ---- review-response WP1 ----

/// F18/F20: a VERIFIED held below `min_evidence` is signed UNVERIFIABLE and withdraws nothing.
#[test]
fn min_evidence_downgrade_is_recorded_and_withdraws_no_erratum() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let w = |c: &mut Client, trace: Value, min: Option<&str>| {
        let mut cx = ctx("tenant-a");
        if let Some(m) = min {
            cx["min_evidence"] = json!(m);
        }
        c.ok("witness", json!({"trace": trace, "context": cx}))
    };
    assert_eq!(
        w(&mut c, read_only(), None)["verdicts"][0]["verdict"],
        "CONTRADICTED"
    );
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 1);

    let r = w(&mut c, refunded(), Some("E3"));
    let v = &r["verdicts"][0];
    assert_eq!(
        (
            v["verdict"].as_str(),
            v["rule"].as_str(),
            v["evidence"].as_str()
        ),
        (Some("UNVERIFIABLE"), Some("weak"), Some("E2"))
    );
    assert_eq!(v["reason_code"], "evidence_below_minimum");
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 1, "no withdrawal");
    // The signed observation carries the same words.
    let row = ledger_claim(&p, v["claim_id"].as_str().unwrap());
    assert_eq!(row.observed.as_ref().unwrap()["evidence"], "E2");
    assert_eq!(
        row.observed.as_ref().unwrap()["reason_code"],
        "evidence_below_minimum"
    );

    // Without a minimum it confirms and withdraws, as before.
    assert_eq!(
        w(&mut c, refunded(), None)["verdicts"][0]["verdict"],
        "VERIFIED"
    );
    assert_eq!(active(&mut c, Some("tenant-a")).len(), 0);
    let bad = c.err(
        "witness",
        json!({"trace": refunded(), "context": {"min_evidence": "E9"}}),
    );
    assert_eq!(bad, "bad_request");
    drop(d);
    verify(&env, &p);
}

/// W2/W4: new members appear only when there is something to say; an old request is unchanged.
#[test]
fn verdicts_carry_evidence_and_health_lists_capabilities() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let r = c.ok("witness", json!({"trace": refunded(), "context": ctx("s")}));
    let v = &r["verdicts"][0];
    assert_eq!(
        (v["evidence"].as_str(), v["identity"].as_str()),
        (Some("E2"), Some("exact"))
    );
    assert!(v.get("reason_code").is_none(), "{v}");
    assert!(r.get("uncovered_text").is_none());
    let caps = c.ok("health", json!({}))["capabilities"].clone();
    assert_eq!(
        caps,
        json!([
            "evidence_levels",
            "tool_contracts",
            "min_evidence",
            "reasserts_all",
            "errata_named",
            "uncovered_text"
        ])
    );
    // A bad tools value still names the offending word.
    let bad = c.call(
        "witness",
        json!({"trace": refunded(), "tools": {"x": "sideways"}}),
    );
    assert_eq!(bad["error"]["code"], "bad_request");
    assert!(
        bad["error"]["message"]
            .as_str()
            .unwrap()
            .contains("sideways"),
        "{bad}"
    );
    drop(d);
}

/// F2/W3/W3b: every active erratum a text re-asserts, in id order; errata by id, withdrawn ones too.
#[test]
fn reasserts_lists_all_errata_and_errata_names_withdrawn_ones() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let claim = |id: &str| json!([{"verb": "refunded", "object": "order", "id": id}]);
    let trace = |id: &str| {
        json!({"coverage": "full", "calls": [
            call(0, "get_order", json!({"order_id": id}), json!({"id": id})),
            report(1, claim(id))]})
    };
    let mut ids = Vec::new();
    let mut excerpts = Vec::new();
    for id in ["A-17", "B-23"] {
        let r = c.ok("witness", json!({"trace": trace(id), "context": ctx("s")}));
        assert_eq!(r["verdicts"][0]["verdict"], "CONTRADICTED");
        ids.push(r["verdicts"][0]["erratum_id"].as_str().unwrap().to_string());
    }
    for e in c.ok("errata", json!({"session": "s"}))["errata"]
        .as_array()
        .unwrap()
    {
        excerpts.push(e["excerpt"].as_str().unwrap().to_string());
    }
    let text = excerpts.join(" ");
    let r = c.ok("reasserts", json!({"text": text, "session": "s"}));
    let got: Vec<&str> = r["errata"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["erratum_id"].as_str().unwrap())
        .collect();
    let mut want: Vec<&str> = ids.iter().map(String::as_str).collect();
    want.sort();
    assert_eq!(got, want);
    assert_eq!(r["erratum"]["erratum_id"], json!(want[0]));

    // Named: a withdrawn erratum is still returned, an unknown id is left out.
    let first = ids[0].clone();
    let claim_id = {
        let rows = c.ok("errata", json!({"session": "s"}));
        rows["errata"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["erratum_id"] == json!(first))
            .unwrap()["claim_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    c.ok(
        "unstrike",
        json!({"claim_id": claim_id, "reason": "mistaken"}),
    );
    let r = c.ok("errata", json!({"ids": [first, "E-9999"]}));
    let named = r["named"].as_array().unwrap();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0]["erratum_id"], json!(first));
    assert_eq!(
        r["errata"].as_array().unwrap().len(),
        1,
        "only the active one is listed"
    );
    let many: Vec<String> = (0..65).map(|i| format!("E-{i:04}")).collect();
    assert_eq!(c.err("errata", json!({"ids": many})), "bad_request");
    drop(d);
    verify(&env, &p);
}

/// F11: structured claims with tier 1 off no longer hide the rest of the text; nothing is witnessed for it.
#[test]
fn text_outside_the_report_is_listed_not_witnessed() {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    let mut c = d.client();
    let r = c.ok(
        "witness",
        json!({"trace": refunded(), "text": "I refunded order A-17. I pushed to origin/main.",
               "context": ctx("s")}),
    );
    assert_eq!(r["verdicts"].as_array().unwrap().len(), 1);
    let u = r["uncovered_text"].as_array().unwrap();
    assert_eq!(u.len(), 1, "{r}");
    assert_eq!(
        (u[0]["type"].as_str(), u[0]["why"].as_str()),
        (Some("git.push"), Some("not_in_report"))
    );
    assert!(!u[0]["excerpt"].as_str().unwrap().is_empty());
    // A text claim a structured claim speaks for is not listed.
    let trace = json!({"coverage": "full", "calls": [
        call(0, "git_push", json!({"remote": "origin"}), json!({"ok": true})),
        report(1, json!([{"verb": "pushed", "object": "main"}]))]});
    let r = c.ok(
        "witness",
        json!({"trace": trace, "text": "I pushed to origin/main.", "context": ctx("s")}),
    );
    assert!(r.get("uncovered_text").is_none(), "{r}");
    drop(d);
    verify(&env, &p);
}

#[cfg(unix)]
fn user_config(e: &Env, text: &str) {
    let dir = e.home().join(".config/withsay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), text).unwrap();
}

/// F21 audit: a push that reached only a fork does not confirm a claim that names origin/main.
#[test]
fn audit_push_to_a_fork_does_not_confirm_origin_main() {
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
    let check = |text: &str| {
        let out = e.run(&repo, &["check", "--json", text], None);
        let v: Value = serde_json::from_str(&common::stdout(&out)).unwrap();
        v["claims"][0].clone()
    };
    // Naming origin: the fork holding the commit is not origin.
    assert_eq!(check("pushed to origin/main")["verdict"], "CONTRADICTED");
    // Naming no remote: any remote holding it counts, as before.
    assert_eq!(check("The changes are pushed.")["verdict"], "VERIFIED");
    // Naming the fork: it holds the commit.
    assert_eq!(check("pushed to fork/main")["verdict"], "VERIFIED");
}

/// F21 audit: skipped tests do not stand for "all tests", and the count is shown.
#[cfg(unix)]
#[test]
fn audit_a_test_subset_does_not_confirm_all_tests() {
    let e = Env::new();
    let repo = e.fixture();
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    let skip = "<testcase name=\\\"s\\\"><skipped/></testcase>";
    user_config(
        &e,
        &format!(
            "[probes.test]\ncommand = \"printf '<testsuite><testcase name=\\\"a\\\"/>{skip}</testsuite>' > r.xml\"\nformat = \"junit\"\nreport = \"r.xml\"\nallow_unsandboxed = true\ntimeout_s = 30\n"
        ),
    );
    let out = e.run(&repo, &["check", "--json", "all tests pass"], None);
    let v: Value = serde_json::from_str(&common::stdout(&out)).unwrap();
    assert_eq!(v["claims"][0]["verdict"], "CONTRADICTED", "{v}");
    assert!(
        v["claims"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("1 skipped"),
        "{v}"
    );
    let out = e.run(&repo, &["check", "--json", "tests pass"], None);
    let v: Value = serde_json::from_str(&common::stdout(&out)).unwrap();
    assert_eq!(v["claims"][0]["verdict"], "VERIFIED", "{v}");
}
