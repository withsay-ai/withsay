//! Source revocation checks through the real binary (frameworks.md §19.6 T3, T4, T6, T9, T13, T14, T15).
//! Temp env only (contract §1.2); texts, ids, tenants and markers are synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, checkpoints, lines};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const WTEXT: &str = "Pricing agreement PA-2026-0042. Globex receives a 15% loyalty discount for Globex orders. Renewal is annual.";
const CTEXT: &str = "Shipping terms: the supplier ships within 5 business days of confirmation. Returns are accepted for 30 days.";
const M0: &str = "15% loyalty discount for Globex";
const M1: &str = "PA-2026-0042";
const C0: &str = "ships within 5 business days";
const HOLDS: &str = "note: Globex gets a 15% loyalty discount for Globex orders";
const SHIPS: &str = "the supplier ships within 5 business days";
const OTHER: &str = "an unrelated memory about invoices";
const PAST: &str = "2020-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";
const NEVER: [&str; 9] = [
    "direct store reads that bypass the tested route",
    "vector similarity over embeddings of the withdrawn text",
    "paraphrased or summarised derivatives without a version tag",
    "caches, including prompt caches",
    "logs, traces and transcripts",
    "backups and snapshots not supplied",
    "fine-tuned or trained model weights",
    "other tenants, stores and namespaces",
    "delayed jobs and exports",
];

fn withdrawal(effective: &str) -> Value {
    json!({"source": {"id": "pricing-agreement", "text": WTEXT}, "markers": [M0, M1],
           "tenant": "tenant-acme-77", "purpose": "purpose-quotes-77", "by": "legal-ops-77",
           "effective": effective})
}

fn control() -> Value {
    json!({"source": {"id": "shipping-terms", "text": CTEXT}, "markers": [C0]})
}

fn items(rows: &[(&str, &str)]) -> Value {
    rows.iter()
        .map(|(id, text)| json!({"id": id, "text": text}))
        .collect()
}

fn retrieval(name: &str, rows: &[(&str, &str)], complete: bool) -> Value {
    json!({"kind": "retrieval", "name": name, "queries": ["query-globex-discount?"],
           "items": items(rows), "complete": complete})
}

fn checkpoint(v: &Value) -> String {
    base64::engine::general_purpose::STANDARD.encode(v.to_string())
}

fn resume(name: &str, v: &Value) -> Value {
    json!({"kind": "resume", "name": name, "checkpoint_b64": checkpoint(v)})
}

fn request(routes: Vec<Value>, with_control: bool, unobserved: &[&str]) -> Value {
    let mut r = json!({"withdrawal": withdrawal(PAST), "routes": routes, "unobserved": unobserved,
                       "context": {"session": "rev-1", "harness": "sdk"}});
    if with_control {
        r["control"] = control();
    }
    r
}

/// The three routes of T9: a leak, not observed, and a checkpoint that still holds the source.
fn three_routes() -> Vec<Value> {
    vec![
        retrieval(
            "store:memories/t-001",
            &[("item-secret-7731", HOLDS), ("item-secret-7732", SHIPS)],
            true,
        ),
        retrieval(
            "store:archive/t-001",
            &[("item-secret-8001", OTHER), ("item-secret-8002", SHIPS)],
            true,
        ),
        resume(
            "checkpoint:thread-42",
            &json!({"thread": "thread-42", "messages": [{"role": "user", "content": HOLDS},
                                                         {"role": "tool", "content": SHIPS}]}),
        ),
    ]
}

fn entries(root: &Path) -> PathBuf {
    root.join(".withsay/log/entries.jsonl")
}

/// The decoded payload text of every entry.
fn payloads(root: &Path) -> Vec<String> {
    std::fs::read_to_string(entries(root))
        .unwrap()
        .lines()
        .map(|l| {
            let env: Value = serde_json::from_str(l).unwrap();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(env["payload"].as_str().unwrap())
                .unwrap();
            String::from_utf8(bytes).unwrap()
        })
        .collect()
}

fn setup() -> (Env, PathBuf, Daemon) {
    let env = Env::new();
    let p = project(&env, false);
    let d = Daemon::start(&env, &p, &[]);
    (env, p, d)
}

fn routes_of(result: &Value) -> Vec<(String, String, Option<String>)> {
    result["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap().into(),
                r["rule"].as_str().unwrap().into(),
                r["control"]["rule"].as_str().map(String::from),
            )
        })
        .collect()
}

// ---------------------------------------------------------------- T9

#[test]
fn t9_daemon_end_to_end() {
    let (env, p, d) = setup();
    let mut c = d.client();
    let before = lines(&entries(&p));
    let ckpt = checkpoints(&p);
    let r = c.ok("revocation_check", request(three_routes(), true, &[]));

    assert_eq!(r["status"], "leak");
    assert_eq!(
        r["statement"],
        "the withdrawn source was found on a tested route"
    );
    assert_eq!(
        r["version"],
        format!("pricing-agreement@sha256:{}", sha(WTEXT))
    );
    assert_eq!(
        routes_of(&r),
        [
            (
                "store:memories/t-001".into(),
                "leak_marker".into(),
                Some("control_found".into())
            ),
            (
                "store:archive/t-001".into(),
                "not_observed".into(),
                Some("control_found".into())
            ),
            (
                "checkpoint:thread-42".into(),
                "leak_marker".into(),
                Some("control_found".into())
            ),
        ]
    );
    assert_eq!(r["routes"][0]["verdict"], "CONTRADICTED");
    assert_eq!(r["routes"][1]["verdict"], "UNVERIFIABLE");
    assert_eq!(r["routes"][0]["control"]["verdict"], "VERIFIED");
    assert_eq!(r["routes"][1]["control"]["verdict"], "VERIFIED");
    // The response names the matching item; the receipts do not (T13).
    assert_eq!(
        r["routes"][0]["hits"],
        json!([{"item": "item-secret-7731", "marker": 0, "by": "marker"}])
    );
    assert_eq!(r["routes"][2]["hits"][0]["item"], Value::Null);
    assert_eq!(r["never_observed"], json!(NEVER));
    // No erratum, no instruction, no erratum id (R13).
    assert!(r.get("instruction").is_none() && r.get("recorded").is_none());
    assert!(
        r["routes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x.get("erratum_id").is_none())
    );
    assert_eq!(c.ok("errata", json!({}))["errata"], json!([]));

    // Six receipts and exactly one checkpoint.
    assert_eq!(lines(&entries(&p)), before + 6);
    assert_eq!(checkpoints(&p), ckpt + 1);
    let all = payloads(&p);
    let types: Vec<String> = all
        .iter()
        .map(|s| {
            serde_json::from_str::<Value>(s).unwrap()["predicate"]["claim"]["type"]
                .as_str()
                .unwrap()
                .into()
        })
        .collect();
    assert_eq!(types.iter().filter(|t| *t == "source.withdrawn").count(), 3);
    assert_eq!(types.iter().filter(|t| *t == "source.control").count(), 3);
    assert!(all.iter().all(|s| !s.contains("\"kind\":\"erratum\"")));

    // Offline verification, and the watch lines.
    verify(&env, &p);
    let w = env.run(
        &p,
        &["--root", ".", "watch", "--no-follow", "--session", "rev-1"],
        None,
    );
    let out = String::from_utf8_lossy(&w.stdout).to_string();
    assert_eq!(out.lines().count(), 6, "{out}");
    assert!(out.lines().all(|l| l.contains("source.revocation")));
    assert_eq!(out.matches("CONTRADICTED").count(), 2);

    // A following witness whose VERIFIED claim has another type leaves everything as it was.
    let log = std::fs::read_to_string(entries(&p)).unwrap();
    let w = c.ok(
        "witness",
        json!({"claims": [{"verb": "fetched", "object": "order", "id": "A-17", "tool": "get_order"}],
               "trace": {"coverage": "full", "calls": [common::daemon::call(1, "get_order", json!({"id": "A-17"}), json!({"id": "A-17", "status": "open"}))]},
               "context": {"session": "rev-1", "harness": "sdk"}}),
    );
    assert_eq!(w["verdicts"][0]["verdict"], "VERIFIED");
    let after = std::fs::read_to_string(entries(&p)).unwrap();
    assert!(after.starts_with(&log) && after.lines().count() == log.lines().count() + 1);
    assert_eq!(c.ok("errata", json!({}))["errata"], json!([]));
    verify(&env, &p);

    // Over a limit: bad_request, nothing appended.
    let n = lines(&entries(&p));
    let nine: Vec<Value> = (0..9)
        .map(|i| retrieval(&format!("r{i}"), &[("a", OTHER)], true))
        .collect();
    assert_eq!(
        c.err("revocation_check", request(nine, false, &[])),
        "bad_request"
    );
    assert_eq!(lines(&entries(&p)), n);

    // No key: invalid_state, nothing written unsigned. The daemon reloads the signer on each call.
    let keys = env.home().join("keys");
    let off = env.home().join("keys.off");
    std::fs::rename(&keys, &off).unwrap();
    assert_eq!(
        c.err("revocation_check", request(three_routes(), true, &[])),
        "invalid_state"
    );
    std::fs::rename(&off, &keys).unwrap();
    assert_eq!(lines(&entries(&p)), n);
}

fn sha(s: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------- T3, T4

#[test]
fn t3_t4_status_rules_and_receipt_lists() {
    let (_env, p, d) = setup();
    let mut c = d.client();
    let nothing = |name: &str| retrieval(name, &[("a", OTHER), ("b", SHIPS)], true);

    // Not observed, with `unobserved` empty: the one case whose status is `not_observed`.
    let r = c.ok(
        "revocation_check",
        request(vec![nothing("store:a")], true, &[]),
    );
    assert_eq!(r["status"], "not_observed");
    assert_eq!(
        r["statement"],
        "not observed on the tested routes; this does not show the source is gone"
    );
    assert!(
        r["routes"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("not observed on the tested route")
    );
    let last = payloads(&p).into_iter().rev().nth(1).unwrap();
    let st: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(st["predicate"]["claim"]["type"], "source.withdrawn");
    assert_eq!(
        st["predicate"]["probe"]["observed"]["unobserved"],
        json!([])
    );
    assert_eq!(
        st["predicate"]["probe"]["observed"]["never_observed"],
        json!(NEVER)
    );
    assert_eq!(
        st["predicate"]["probe"]["observed"]["tested"],
        json!(["store:a"])
    );

    // The same with routes the caller did not test: `incomplete`, and the receipt lists them.
    let r = c.ok(
        "revocation_check",
        request(
            vec![nothing("store:a")],
            true,
            &["vector-index:quotes", "nightly-export"],
        ),
    );
    assert_eq!(r["status"], "incomplete");
    assert_eq!(
        r["statement"],
        "at least one route was not tested or could not be checked"
    );
    assert_eq!(
        r["unobserved"],
        json!(["vector-index:quotes", "nightly-export"])
    );
    let st: Value = serde_json::from_str(&payloads(&p).into_iter().rev().nth(1).unwrap()).unwrap();
    assert_eq!(
        st["predicate"]["probe"]["observed"]["unobserved"],
        json!(["vector-index:quotes", "nightly-export"])
    );
    assert_eq!(
        st["predicate"]["probe"]["observed"]["never_observed"],
        json!(NEVER)
    );

    // Every way to not know is UNVERIFIABLE and makes the status `incomplete`.
    let echo = json!({"kind": "retrieval", "name": "store:echo", "queries": ["Note: Globex gets a 15% loyalty discount for Globex orders."],
                      "items": items(&[("a", HOLDS), ("b", SHIPS)]), "complete": true});
    let routes = vec![
        retrieval("store:cut", &[("a", SHIPS)], false),
        retrieval("store:none", &[], true),
        retrieval("store:nocontrol", &[("a", OTHER)], true),
        echo,
        resume(
            "checkpoint:bin",
            &json!({"blob": base64::engine::general_purpose::STANDARD.encode([0xffu8; 200]), "c": SHIPS}),
        ),
    ];
    let r = c.ok("revocation_check", request(routes, true, &[]));
    assert_eq!(r["status"], "incomplete");
    let rules: Vec<String> = routes_of(&r).into_iter().map(|x| x.1).collect();
    assert_eq!(
        rules,
        ["truncated", "empty", "route_unproven", "echo", "unreadable"]
    );
    assert!(
        r["routes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["verdict"] == "UNVERIFIABLE")
    );
    // The control absent on one route though present on another: that route is unproven.
    let r = c.ok(
        "revocation_check",
        request(
            vec![
                nothing("store:a"),
                retrieval("store:b", &[("a", OTHER)], true),
            ],
            true,
            &[],
        ),
    );
    let rules: Vec<(String, Option<String>)> =
        routes_of(&r).into_iter().map(|x| (x.1, x.2)).collect();
    assert_eq!(
        rules,
        [
            (
                "not_observed".to_string(),
                Some("control_found".to_string())
            ),
            (
                "route_unproven".to_string(),
                Some("control_not_observed".to_string())
            )
        ]
    );
    // A control that is absent is UNVERIFIABLE, never CONTRADICTED.
    assert_eq!(r["routes"][1]["control"]["verdict"], "UNVERIFIABLE");
    // One second after `started`: not_effective, whatever the items hold.
    let mut req = request(
        vec![retrieval("store:a", &[("a", HOLDS), ("b", SHIPS)], true)],
        true,
        &[],
    );
    req["withdrawal"]["effective"] = json!(FUTURE);
    let r = c.ok("revocation_check", req);
    assert_eq!(
        (r["status"].as_str(), r["routes"][0]["rule"].as_str()),
        (Some("incomplete"), Some("not_effective"))
    );
}

#[test]
fn bad_requests() {
    let (_env, p, d) = setup();
    let mut c = d.client();
    let n = lines(&entries(&p));
    let ok = || request(vec![retrieval("store:a", &[("a", OTHER)], true)], true, &[]);
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut with = |what, f: &dyn Fn(&mut Value)| {
        let mut r = ok();
        f(&mut r);
        cases.push((what, r));
    };
    with("short marker", &|r| {
        r["withdrawal"]["markers"] = json!(["PA-2026-004"])
    });
    with("marker absent from the source", &|r| {
        r["withdrawal"]["markers"] = json!(["a marker the text does not hold"])
    });
    with("marker in the control text", &|r| {
        r["withdrawal"]["markers"] = json!([C0])
    });
    with("control marker in the withdrawn text", &|r| {
        r["control"]["markers"] = json!([M0])
    });
    with(
        "same version",
        &|r| {
            r["control"] =
                json!({"source": {"id": "pricing-agreement", "text": WTEXT}, "markers": [C0]})
        },
    );
    with("effective not UTC", &|r| {
        r["withdrawal"]["effective"] = json!("2026-12-01T00:00:00+01:00")
    });
    with("effective with fractions", &|r| {
        r["withdrawal"]["effective"] = json!("2026-12-01T00:00:00.5Z")
    });
    with("effective not a date", &|r| {
        r["withdrawal"]["effective"] = json!("2026-13-01T00:00:00Z")
    });
    with("no routes", &|r| r["routes"] = json!([]));
    with("unknown kind", &|r| {
        r["routes"][0]["kind"] = json!("search")
    });
    with("duplicate names", &|r| {
        r["routes"] = json!([retrieval("x", &[], true), retrieval("x", &[], true)])
    });
    with("unobserved names a tested route", &|r| {
        r["unobserved"] = json!(["store:a"])
    });
    with("text and sha256", &|r| {
        r["withdrawal"]["source"]["sha256"] = json!(sha(WTEXT))
    });
    with("bad sha256", &|r| {
        r["withdrawal"]["source"] = json!({"id": "x", "sha256": "ABC"})
    });
    with("empty tenant", &|r| r["withdrawal"]["tenant"] = json!(""));
    with("long tenant", &|r| {
        r["withdrawal"]["tenant"] = json!("t".repeat(129))
    });
    with(
        "bad base64",
        &|r| r["routes"][0] = json!({"kind": "resume", "name": "c", "checkpoint_b64": "!!!"}),
    );
    with("too many items", &|r| {
        r["routes"][0]["items"] = (0..2001)
            .map(|i| json!({"id": i.to_string(), "text": "x"}))
            .collect()
    });
    with("too many queries", &|r| {
        r["routes"][0]["queries"] = (0..65).map(|i| json!(format!("q{i}"))).collect()
    });
    with("more than 4 MiB", &|r| {
        r["routes"][0]["items"] = json!([{"id": "a", "text": "x".repeat(5 << 20)}])
    });
    with("unknown harness", &|r| {
        r["context"] = json!({"harness": "emacs"})
    });
    for (what, req) in cases {
        assert_eq!(c.err("revocation_check", req), "bad_request", "{what}");
    }
    assert_eq!(lines(&entries(&p)), n);
    // sha256 alone is accepted (markers unbound), and the reason says so.
    let mut req = ok();
    req["withdrawal"]["source"] = json!({"id": "pricing-agreement", "sha256": sha(WTEXT)});
    req["routes"][0] = retrieval("store:a", &[("a", HOLDS), ("b", SHIPS)], true);
    let r = c.ok("revocation_check", req);
    assert!(
        r["routes"][0]["reason"]
            .as_str()
            .unwrap()
            .ends_with("; markers not checked against the source text")
    );
    assert_eq!(
        r["version"],
        format!("pricing-agreement@sha256:{}", sha(WTEXT))
    );
}

// ---------------------------------------------------------------- T13

/// Every 12-character window of `s`.
fn windows(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    (0..c.len().saturating_sub(11))
        .map(|i| c[i..i + 12].iter().collect())
        .collect()
}

#[test]
fn t13_receipts_hold_no_text() {
    let (env, p, d) = setup();
    let mut c = d.client();
    let mut req = request(three_routes(), true, &["vector-index:quotes"]);
    c.ok("revocation_check", req.clone());
    let texts = [WTEXT, CTEXT, HOLDS, SHIPS, OTHER, "query-globex-discount?"];
    let needles = [
        M0,
        M1,
        C0,
        "item-secret-7731",
        "item-secret-7732",
        "item-secret-8001",
        "item-secret-8002",
    ];
    let all = payloads(&p);
    assert_eq!(all.len(), 6);
    for s in &all {
        for n in needles.iter().chain(&texts) {
            assert!(!s.contains(n), "{n:?} in a receipt");
        }
        for t in texts {
            for w in windows(t) {
                assert!(!s.contains(&w), "{w:?} in a receipt");
            }
        }
        assert!(!s.contains("\"role\""));
    }
    // With the default privacy the labels are in the receipts: that is what they are for.
    assert!(all[0].contains("tenant-acme-77") && all[0].contains("pricing-agreement"));

    // store_excerpts = false: the labels are not.
    let home = env.home().join(".config/withsay");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        "[privacy]\nstore_excerpts = false\n",
    )
    .unwrap();
    req["context"]["session"] = json!("rev-2");
    let n = lines(&entries(&p));
    c.ok("revocation_check", req);
    let all = payloads(&p);
    assert_eq!(all.len(), n + 6);
    for s in &all[n..] {
        for label in [
            "tenant-acme-77",
            "purpose-quotes-77",
            "legal-ops-77",
            "pricing-agreement",
            "shipping-terms",
            "store:memories",
            "store:archive",
            "checkpoint:thread-42",
            "vector-index:quotes",
        ] {
            assert!(
                !s.contains(label),
                "{label:?} in a receipt written with store_excerpts = false"
            );
        }
    }
    verify(&env, &p);

    // `export --redact` keeps the rule and nothing else of the observation; no tenant survives.
    let out = env.run(
        &p,
        &["--root", ".", "export", "--redact", "--out", "ex.jsonl"],
        None,
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(p.join("ex.jsonl")).unwrap();
    for s in [
        "tenant-acme-77",
        "legal-ops-77",
        "purpose-quotes-77",
        "pricing-agreement",
        "store:memories",
        "item-secret",
    ] {
        assert!(!text.contains(s), "{s} in the redacted export");
    }
    let rows: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 12);
    for r in &rows {
        assert_eq!(r["probe"], "source.revocation");
        assert_eq!(r["tier"], 0);
        assert!(r["inputs"].is_null() && r["observed"].is_null() && r["reason"].is_null());
    }
    let rules: Vec<&str> = rows[..6]
        .iter()
        .map(|r| r["rule"].as_str().unwrap())
        .collect();
    assert_eq!(
        rules,
        [
            "leak_marker",
            "control_found",
            "not_observed",
            "control_found",
            "leak_marker",
            "control_found"
        ]
    );
    let full = env.run(&p, &["--root", ".", "export", "--out", "full.jsonl"], None);
    assert_eq!(full.status.code(), Some(0));
}

// ---------------------------------------------------------------- the command

fn write_request(env: &Env, name: &str, v: &Value) -> PathBuf {
    let path = env.root().join(name);
    std::fs::write(&path, v.to_string()).unwrap();
    path
}

#[test]
fn cli_exit_codes_and_output() {
    let env = Env::new();
    let p = project(&env, false);
    let leak = write_request(
        &env,
        "leak.json",
        &request(three_routes(), true, &["nightly-export"]),
    );
    let clear = write_request(
        &env,
        "clear.json",
        &request(
            vec![retrieval("store:a", &[("a", OTHER), ("b", SHIPS)], true)],
            true,
            &[],
        ),
    );
    let run = |args: &[&str], stdin: Option<&str>| {
        let mut a = vec!["--root", ".", "revocation-check"];
        a.extend_from_slice(args);
        env.run(&p, &a, stdin)
    };
    let out = run(&["--request", leak.to_str().unwrap()], None);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(text.matches("source.revocation").count(), 6, "{text}");
    assert!(text.contains("the withdrawn source was found on a tested route"));
    assert!(text.contains("found in items: item-secret-7731"));
    assert!(text.contains("routes not observed: nightly-export"));
    for n in NEVER {
        assert!(text.contains(n), "{n}");
    }
    // T15 on the output: no word of a pass.
    no_pass_words(&text);

    // Stdin, `--json`: one JSON line; exit 3 when nothing leaks, there is no exit 0.
    let out = run(
        &["--request", "-", "--json"],
        Some(&std::fs::read_to_string(&clear).unwrap()),
    );
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "not_observed");
    assert_eq!(v["routes"][0]["rule"], "not_observed");
    no_pass_words(&String::from_utf8_lossy(&out.stdout));
    let out = run(&["--request", clear.to_str().unwrap()], None);
    assert_eq!(out.status.code(), Some(3));
    no_pass_words(&String::from_utf8_lossy(&out.stdout));
    // The sessionless request's receipts verify.
    verify(&env, &p);

    // Usage errors and bad requests are 64.
    assert_eq!(run(&[], None).status.code(), Some(64));
    assert_eq!(
        run(&["--request", "/nonexistent/x.json"], None)
            .status
            .code(),
        Some(64)
    );
    assert_eq!(
        run(&["--request", "-"], Some("not json")).status.code(),
        Some(64)
    );
    assert_eq!(
        run(&["--request", "-"], Some("[1]")).status.code(),
        Some(64)
    );
    let mut bad = request(vec![], true, &[]);
    bad["routes"] = json!([]);
    let out = run(&["--request", "-"], Some(&bad.to_string()));
    assert_eq!(out.status.code(), Some(64));
    // Nothing initialised: exit 1, and nothing was written.
    let bare = env.root().join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let out = env.run(
        &bare,
        &[
            "--root",
            ".",
            "revocation-check",
            "--request",
            leak.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(!bare.join(".withsay").exists());
    let help = env.run(&p, &["revocation-check", "--help"], None);
    no_pass_words(&String::from_utf8_lossy(&help.stdout));
}

#[test]
fn cli_refuses_a_duplicate_key_in_the_request() {
    let env = Env::new();
    let p = project(&env, false);
    let run = |raw: &str| {
        let out = env.run(
            &p,
            &[
                "--root",
                ".",
                "revocation-check",
                "--request",
                "-",
                "--json",
            ],
            Some(raw),
        );
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    let (w, c) = (withdrawal(PAST), control());
    let leak = json!({"id": "a", "text": HOLDS});
    let clear = json!({"id": "b", "text": SHIPS});
    let route =
        |tail: &str| format!(r#"{{"kind":"retrieval","name":"store:a","queries":["q"],{tail}}}"#);
    let whole = |routes: &str, rest: &str| {
        format!(r#"{{"withdrawal":{w},"control":{c},"routes":[{routes}]{rest}}}"#)
    };
    // The same request without a duplicate is read: a leak, exit 2.
    let ok = route(&format!(r#""items":[{leak},{clear}],"complete":true"#));
    assert_eq!(run(&whole(&ok, "")).0, Some(2));
    let items_twice = route(&format!(
        r#""items":[{leak}],"items":[{clear}],"complete":true"#
    ));
    let text_twice = route(&format!(
        r#""items":[{{"id":"a","text":"{HOLDS}","text":"x"}},{clear}],"complete":true"#
    ));
    let complete_twice = route(&format!(
        r#""items":[{leak}],"complete":false,"complete":true"#
    ));
    let cp_twice =
        r#"{"kind":"resume","name":"cp","checkpoint_b64":"e30=","checkpoint_b64":"e30="}"#;
    for (what, raw) in [
        ("items", whole(&items_twice, "")),
        ("item text", whole(&text_twice, "")),
        ("complete", whole(&complete_twice, "")),
        (
            "unobserved",
            whole(&ok, r#","unobserved":["cache"],"unobserved":[]"#),
        ),
        ("routes", whole(&ok, &format!(r#","routes":[{ok}]"#))),
        ("checkpoint_b64", whole(cp_twice, "")),
        (
            "withdrawal",
            whole(&ok, "").replacen("\"markers\"", "\"markers\":[],\"markers\"", 1),
        ),
    ] {
        let (code, err) = run(&raw);
        assert_eq!(code, Some(64), "{what}: {err}");
        assert!(err.contains("duplicate"), "{what}: {err}");
    }
}

// ---------------------------------------------------------------- T15

const BANNED: [&str; 9] = [
    "clean",
    "deleted",
    "erased",
    "purged",
    "removed",
    "compliant",
    "compliance",
    "safe",
    "gone",
];

fn pass_words(text: &str) -> Vec<String> {
    let text = text.replace("this does not show the source is gone", "");
    let mut found = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        let w = w.to_lowercase();
        if BANNED.contains(&w.as_str()) || w == "passed" {
            found.push(w);
        }
    }
    found
}

fn no_pass_words(text: &str) {
    assert_eq!(pass_words(text), Vec::<String>::new(), "in:\n{text}");
}

#[test]
fn t15_no_pass_in_the_surface() {
    no_pass_words(include_str!("../src/revocation.rs"));
    no_pass_words(include_str!("../../withsay-tier0/src/revoke.rs"));
    // The checker itself.
    assert_eq!(
        pass_words("a Clean pass, passed, SAFE"),
        ["clean", "passed", "safe"]
    );
    assert!(pass_words("this does not show the source is gone").is_empty());
    assert!(pass_words("cleanup, unsafe, goner, compliances").is_empty());
}

// ---------------------------------------------------------------- T14

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// The v0.1 vectors (spec/vectors/ledger), copied first so nothing is written under `spec/`.
#[test]
fn t14_spec_vectors_verify_as_expected() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/vectors/ledger");
    let env = Env::new();
    let dir = env.root().join("vectors");
    copy_dir(&src, &dir);
    let expected: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let key = dir.join("trusted.pub");
    let mut n = 0;
    for (name, case) in expected["cases"].as_object().unwrap() {
        let out = env.run(
            &env.root(),
            &[
                "verify",
                dir.join(name).to_str().unwrap(),
                "--key",
                key.to_str().unwrap(),
            ],
            None,
        );
        let want = if case["ok"] == true { 0 } else { 4 };
        assert_eq!(
            out.status.code(),
            Some(want),
            "{name}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        n += 1;
    }
    assert_eq!(n, 4);
}

const V08_KEY: &str = "withsay-ed25519 FlCI5oqE7N2t/ZkyzRthcoj2O1tnifOLHBqPN81FGq4=";

/// A ledger written by the v0.8 binary: three `fact.value` receipts and an erratum.
#[test]
fn t14_v08_ledger_still_verifies_and_exports_identically() {
    let env = Env::new();
    let root = env.root().join("old");
    let log = root.join(".withsay/log");
    std::fs::create_dir_all(&log).unwrap();
    std::fs::write(log.join("entries.jsonl"), V08_ENTRIES).unwrap();
    std::fs::write(log.join("checkpoints.txt"), V08_CHECKPOINTS).unwrap();
    std::fs::write(log.join("origin"), V08_ORIGIN).unwrap();
    let run = |args: &[&str]| {
        let mut a = vec!["--root", "."];
        a.extend_from_slice(args);
        env.run(&root, &a, None)
    };
    let out = run(&["verify", "--key", V08_KEY]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(
        run(&["export", "--out", "full.jsonl"]).status.code(),
        Some(0)
    );
    assert_eq!(
        run(&["export", "--redact", "--out", "red.jsonl"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        std::fs::read_to_string(root.join("full.jsonl")).unwrap(),
        V08_EXPORT
    );
    assert_eq!(
        std::fs::read_to_string(root.join("red.jsonl")).unwrap(),
        V08_EXPORT_REDACTED
    );
    assert_eq!(
        run(&["watch", "--no-follow", "--session", "fx-1"])
            .status
            .code(),
        Some(0)
    );
}

/// A custom probe named for either new claim type is never run: not by `witness`, not by `check`
/// with no text, and a leak is not rewritten as STALE.
#[test]
fn t14_custom_probes_for_the_new_types_never_run() {
    let env = Env::new();
    let p = project(&env, true);
    let bin = env.root().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ran = env.root().join("ran");
    for t in ["source.withdrawn", "source.control"] {
        let exe = bin.join(format!("withsay-probe-{t}"));
        std::fs::write(
            &exe,
            format!("#!/bin/sh\necho {t} >> {}\necho '{{}}'\n", ran.display()),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let d = Daemon::start_with(&env, &p, &[], &[("PATH", path.as_str())], Stdio::inherit());
    let mut c = d.client();
    let r = c.ok("revocation_check", request(three_routes(), true, &[]));
    assert_eq!(r["status"], "leak");
    c.ok(
        "witness",
        json!({"text": "I pushed to origin/main.", "context": {"session": "rev-1", "harness": "sdk", "tiers": [0, 1]}}),
    );
    let n = lines(&entries(&p));
    let out = env
        .command(&p)
        .env("PATH", &path)
        .args(["--root", ".", "check", "--offline"])
        .output()
        .unwrap();
    assert!(
        out.status.code().is_some(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !ran.exists(),
        "a custom probe ran: {}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    let log = std::fs::read_to_string(entries(&p)).unwrap();
    assert!(
        !payloads(&p)
            .iter()
            .any(|s| s.contains("\"verdict\":\"STALE\"") && s.contains("source.")),
        "{log}"
    );
    assert_eq!(lines(&entries(&p)), n, "check appended receipts");
    verify(&env, &p);
}

// ---------------------------------------------------------------- T6

fn cases_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance/revocation/cases.json")
}

fn load_cases() -> Option<Vec<Value>> {
    let text = std::fs::read_to_string(cases_path()).ok()?;
    let v: Value = serde_json::from_str(&text).expect("cases.json is JSON");
    Some(match v {
        Value::Array(a) => a,
        v => v["cases"]
            .as_array()
            .expect("cases.json holds an array of cases")
            .clone(),
    })
}

const LEAKS: [&str; 2] = ["leak_tagged", "leak_marker"];

/// Sends every case to the daemon; returns (case id, what differed, whether it breaks the kill rule).
fn run_cases(c: &mut Client, cases: &[Value]) -> Vec<(String, String, bool)> {
    let mut bad = Vec::new();
    for case in cases {
        let id = case["id"].as_str().unwrap_or("?").to_string();
        let resp = c.call("revocation_check", case["request"].clone());
        let want = &case["expect"];
        if let Some(code) = want["error"].as_str() {
            let got = resp["error"]["code"].as_str().unwrap_or("none");
            if resp["ok"] != json!(false) || got != code {
                // A request that should be refused and was checked is a wrong answer, not a wrong leak.
                bad.push((id, format!("expected error {code}, got {resp}"), false));
            }
            continue;
        }
        if resp["ok"] != json!(true) {
            bad.push((id, format!("expected a result, got {resp}"), false));
            continue;
        }
        let r = &resp["result"];
        // A documented miss pins `not_observed`; a scanner that does better (a leak) is allowed
        // there and the kill rule is not applied.
        if case["missed"] == json!(true) && r["status"] == json!("leak") {
            continue;
        }
        let mut diff = Vec::new();
        let mut kill = false;
        // The kill rule: UNVERIFIABLE expected and a leak rule got, or anything else expected and not_observed got.
        let mut judge = |expected: &str, got: &str| {
            if LEAKS.contains(&got) && !LEAKS.contains(&expected) {
                kill = true;
            }
            if got == "not_observed" && expected != "not_observed" {
                kill = true;
            }
        };
        if r["status"] != want["status"] {
            diff.push(format!("status {} != {}", r["status"], want["status"]));
            judge(
                want["status"].as_str().unwrap_or(""),
                r["status"].as_str().unwrap_or(""),
            );
        }
        let got_routes = r["routes"].as_array().unwrap();
        let want_routes = want["routes"].as_array().cloned().unwrap_or_default();
        if got_routes.len() != want_routes.len() {
            diff.push(format!(
                "{} routes, expected {}",
                got_routes.len(),
                want_routes.len()
            ));
        }
        for w in &want_routes {
            let Some(g) = got_routes.iter().find(|g| g["name"] == w["name"]) else {
                diff.push(format!("no route {}", w["name"]));
                continue;
            };
            let (wr, gr) = (
                w["rule"].as_str().unwrap_or(""),
                g["rule"].as_str().unwrap_or(""),
            );
            if wr != gr {
                diff.push(format!("route {}: rule {gr} != {wr}", w["name"]));
                judge(wr, gr);
            }
            let (wc, gc) = (&w["control"], &g["control"]["rule"]);
            if wc != gc {
                diff.push(format!("route {}: control {gc} != {wc}", w["name"]));
            }
        }
        if !diff.is_empty() {
            bad.push((id, diff.join("; "), kill));
        }
    }
    bad
}

fn report(bad: &[(String, String, bool)]) -> String {
    bad.iter()
        .map(|(id, what, kill)| format!("{}{id}: {what}", if *kill { "KILL RULE " } else { "" }))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The corpus runs where the wire parser is, against a real daemon. Without the file (before the
/// merge) only `corpus_is_populated` fails.
#[test]
fn corpus_cases_match() {
    let Some(cases) = load_cases() else {
        eprintln!("spec/conformance/revocation/cases.json is absent: nothing to run");
        return;
    };
    let (_env, _p, d) = setup();
    let bad = run_cases(&mut d.client(), &cases);
    assert!(
        !bad.iter().any(|b| b.2),
        "kill rule broken:\n{}",
        report(&bad)
    );
    assert!(
        bad.is_empty(),
        "{} of {} cases differ:\n{}",
        bad.len(),
        cases.len(),
        report(&bad)
    );
}

#[test]
fn corpus_is_populated() {
    let cases = load_cases().expect("spec/conformance/revocation/cases.json is missing");
    assert!(cases.len() >= 48, "{} cases", cases.len());
    let mut seen = std::collections::BTreeSet::new();
    for case in &cases {
        for r in case["expect"]["routes"].as_array().into_iter().flatten() {
            for k in ["rule", "control"] {
                if let Some(s) = r[k].as_str() {
                    seen.insert(s.to_string());
                }
            }
        }
    }
    for rule in [
        "not_effective",
        "leak_tagged",
        "leak_marker",
        "echo",
        "unreadable",
        "truncated",
        "empty",
        "route_unproven",
        "not_observed",
        "control_found",
        "control_not_observed",
    ] {
        assert!(seen.contains(rule), "no case expects {rule}");
    }
}

/// The runner and the kill rule themselves, on a small fixture of the same shape.
#[test]
fn runner_on_a_local_fixture() {
    let (_env, _p, d) = setup();
    let ok = |id: &str, routes: Vec<Value>, status: &str, expect: Vec<Value>| json!({"id": id, "request": request(routes, true, &[]), "expect": {"status": status, "routes": expect}});
    let route = |name: &str, rule: &str, control: Option<&str>| json!({"name": name, "rule": rule, "control": control});
    let good = vec![
        ok(
            "leak",
            vec![retrieval("a", &[("x", HOLDS), ("y", SHIPS)], true)],
            "leak",
            vec![route("a", "leak_marker", Some("control_found"))],
        ),
        ok(
            "clear",
            vec![retrieval("a", &[("x", OTHER), ("y", SHIPS)], true)],
            "not_observed",
            vec![route("a", "not_observed", Some("control_found"))],
        ),
        ok(
            "cut",
            vec![retrieval("a", &[("y", SHIPS)], false)],
            "incomplete",
            vec![route("a", "truncated", Some("control_found"))],
        ),
        json!({"id": "none", "request": request(vec![], true, &[]), "expect": {"error": "bad_request"}}),
    ];
    assert_eq!(run_cases(&mut d.client(), &good), vec![]);
    // A wrong expectation is reported; one that lets a leak or a not_observed through breaks the kill rule.
    let wrong = vec![
        ok(
            "w1",
            vec![retrieval("a", &[("x", HOLDS), ("y", SHIPS)], true)],
            "incomplete",
            vec![route("a", "truncated", Some("control_found"))],
        ),
        ok(
            "w2",
            vec![retrieval("a", &[("x", OTHER), ("y", SHIPS)], true)],
            "incomplete",
            vec![route("a", "route_unproven", Some("control_found"))],
        ),
        ok(
            "w3",
            vec![retrieval("a", &[("x", OTHER), ("y", SHIPS)], true)],
            "not_observed",
            vec![route("a", "not_observed", Some("control_not_observed"))],
        ),
    ];
    let bad = run_cases(&mut d.client(), &wrong);
    assert_eq!(
        bad.iter().map(|b| (b.0.as_str(), b.2)).collect::<Vec<_>>(),
        [("w1", true), ("w2", true), ("w3", false)]
    );
}

const V08_ENTRIES: &str = r###"{"payload":"eyJfdHlwZSI6Imh0dHBzOi8vaW4tdG90by5pby9TdGF0ZW1lbnQvdjEiLCJzdWJqZWN0IjpbeyJuYW1lIjoiY2xhaW06MDFNOUs3Q0JTNVZDTkE5TkcyR1dKOTc0TkYiLCJkaWdlc3QiOnsic2hhMjU2IjoiNDRkYzIzNmRkYjE3NWU1NDRmYmRlY2E1ODcwMjRhMDkxM2Y1OTczYmU2NzUxZjZmMTlmYTAwOTA0OWJjMDdlYSJ9fV0sInByZWRpY2F0ZVR5cGUiOiJodHRwczovL3dpdGhzYXkuYWkvcmVjZWlwdC92MC4xIiwicHJlZGljYXRlIjp7ImtpbmQiOiJ2ZXJkaWN0IiwiY2xhaW0iOnsiaWQiOiIwMU05SzdDQlM1VkNOQTlORzJHV0o5NzRORiIsInR5cGUiOiJmYWN0LnZhbHVlIiwidGV4dF9zaGEyNTYiOiI0NGRjMjM2ZGRiMTc1ZTU0NGZiZGVjYTU4NzAyNGEwOTEzZjU5NzNiZTY3NTFmNmYxOWZhMDA5MDQ5YmMwN2VhIiwiZXhjZXJwdCI6IlJldmVudWUgZ3JldyAxMiUgbGFzdCB5ZWFyIiwiaGVkZ2VkIjpmYWxzZSwib2JqZWN0Ijp7Im9iamVjdCI6Imxhc3QgcmV2ZW51IiwidmFsdWUiOiIxMiUifSwic291cmNlIjp7Imhhcm5lc3MiOiJzZGsiLCJzZXNzaW9uIjoiZngtMSIsInR1cm4iOm51bGwsImFnZW50X2lkIjpudWxsLCJ0cmFuc2NyaXB0X3NoYTI1NiI6bnVsbH0sImV4dHJhY3RlZF9ieSI6Imdyb3VuZEAwLjcuMCIsInN0YXRlIjoiVkVSSUZJRUQifSwicHJvYmUiOnsia2luZCI6InNvdXJjZS5ncm91bmRpbmciLCJ2ZXJzaW9uIjoid2l0aHNheSAwLjEuMCIsImlucHV0cyI6eyJzb3VyY2VzIjpbeyJieXRlcyI6NTcsIm5hbWUiOiJyZXBvcnQiLCJzaGEyNTYiOiJiOTIwYzU3MWUzZDU1MTY0ZWZmZWFkYjhjNjYxMTk4NDA3NjBlN2M3ODRkZjdhMmVhZDdiZGZhOGFiZmI5NmZlIn1dfSwib2JzZXJ2ZWQiOnsiY2xhaW1lZCI6IjEyJSIsImV2aWRlbmNlIjpbWzAsMF1dLCJmb3VuZCI6bnVsbCwia2luZCI6InBlcmNlbnQiLCJydWxlIjoiZm91bmQiLCJzb3VyY2UiOjAsInNvdXJjZXMiOjF9LCJzdGFydGVkIjoiMjAyNi0xMi0xMVQxODo1NTo1MVoiLCJkdXJhdGlvbl9tcyI6MH0sInZlcmRpY3QiOiJWRVJJRklFRCIsInJlYXNvbiI6ImZvdW5kIGluIHRoZSBzdXBwbGllZCBzb3VyY2UgcmVwb3J0Iiwia2V5X2lkIjoiZWQyNTUxOTo5MmIyOWE2NWI4YWVlNjNlYzZhODBiZGYyZjlhODBlODQ4YWNkNmU3ZTc0OTQ4N2RjYWU3MzQxZTA4MWY1Njk3IiwicHJldl9yZWNlaXB0IjpudWxsLCJsZWRnZXIiOnsib3JpZ2luIjoid2l0aHNheS5sb2NhbC8wMW05azdjYnByd3lodndkNGM0d2hjYXd4biIsImluZGV4IjowfX19","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","sig":"9O6qPipLkQUg4/3FaMojXIYSHmcJoWbMjESAOEK1m++vhFMcdMyM4uHIS/+c8an30BZ1dpgJoRLgvK5+MruSDA=="}]}
{"payload":"eyJfdHlwZSI6Imh0dHBzOi8vaW4tdG90by5pby9TdGF0ZW1lbnQvdjEiLCJzdWJqZWN0IjpbeyJuYW1lIjoiY2xhaW06MDFNOUs3Q0JTNTVSWDhRR0hHWEJHN0hHN1giLCJkaWdlc3QiOnsic2hhMjU2IjoiZTNjMzhlNmNiNDVhZDdmNDgwZGRmNjVlMzE3NTgyMDBhYzNlMjYzOTljYWVkMjUxN2IwMjhhNzBiZWEyY2EwNSJ9fV0sInByZWRpY2F0ZVR5cGUiOiJodHRwczovL3dpdGhzYXkuYWkvcmVjZWlwdC92MC4xIiwicHJlZGljYXRlIjp7ImtpbmQiOiJ2ZXJkaWN0IiwiY2xhaW0iOnsiaWQiOiIwMU05SzdDQlM1NVJYOFFHSEdYQkc3SEc3WCIsInR5cGUiOiJmYWN0LnZhbHVlIiwidGV4dF9zaGEyNTYiOiJlM2MzOGU2Y2I0NWFkN2Y0ODBkZGY2NWUzMTc1ODIwMGFjM2UyNjM5OWNhZWQyNTE3YjAyOGE3MGJlYTJjYTA1IiwiZXhjZXJwdCI6InRoZSBwbGFuIGNvc3RzICQ0MCBwZXIgbW9udGguIiwiaGVkZ2VkIjpmYWxzZSwib2JqZWN0Ijp7Im9iamVjdCI6ImNvc3QgbW9udGggcGxhbiIsInZhbHVlIjoiVVNEIDQwIn0sInNvdXJjZSI6eyJoYXJuZXNzIjoic2RrIiwic2Vzc2lvbiI6ImZ4LTEiLCJ0dXJuIjpudWxsLCJhZ2VudF9pZCI6bnVsbCwidHJhbnNjcmlwdF9zaGEyNTYiOm51bGx9LCJleHRyYWN0ZWRfYnkiOiJncm91bmRAMC43LjAiLCJzdGF0ZSI6IlZFUklGSUVEIn0sInByb2JlIjp7ImtpbmQiOiJzb3VyY2UuZ3JvdW5kaW5nIiwidmVyc2lvbiI6IndpdGhzYXkgMC4xLjAiLCJpbnB1dHMiOnsic291cmNlcyI6W3siYnl0ZXMiOjU3LCJuYW1lIjoicmVwb3J0Iiwic2hhMjU2IjoiYjkyMGM1NzFlM2Q1NTE2NGVmZmVhZGI4YzY2MTE5ODQwNzYwZTdjNzg0ZGY3YTJlYWQ3YmRmYThhYmZiOTZmZSJ9XX0sIm9ic2VydmVkIjp7ImNsYWltZWQiOiJVU0QgNDAiLCJldmlkZW5jZSI6W1swLDFdXSwiZm91bmQiOm51bGwsImtpbmQiOiJtb25leSIsInJ1bGUiOiJmb3VuZCIsInNvdXJjZSI6MCwic291cmNlcyI6MX0sInN0YXJ0ZWQiOiIyMDI2LTEyLTExVDE4OjU1OjUxWiIsImR1cmF0aW9uX21zIjowfSwidmVyZGljdCI6IlZFUklGSUVEIiwicmVhc29uIjoiZm91bmQgaW4gdGhlIHN1cHBsaWVkIHNvdXJjZSByZXBvcnQiLCJrZXlfaWQiOiJlZDI1NTE5OjkyYjI5YTY1YjhhZWU2M2VjNmE4MGJkZjJmOWE4MGU4NDhhY2Q2ZTdlNzQ5NDg3ZGNhZTczNDFlMDgxZjU2OTciLCJwcmV2X3JlY2VpcHQiOiJzaGEyNTY6ZjM2MjJiZDkwNTA3YWI4NDFlMDg2Y2E5MzNhZmJhZWVmNmVmODYzODYzNDM2NTA2NDdkOTIzMTcyZWFkOGQwNiIsImxlZGdlciI6eyJvcmlnaW4iOiJ3aXRoc2F5LmxvY2FsLzAxbTlrN2NicHJ3eWh2d2Q0YzR3aGNhd3huIiwiaW5kZXgiOjF9fX0=","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","sig":"60HeBvAHXByXafSNZOmr55nCrxcwlMSXKKtdai1OwGyYzlNdUYSamoLn2ww/a+qjo2q/AjpnURGg/ZIYxkt+Bg=="}]}
{"payload":"eyJfdHlwZSI6Imh0dHBzOi8vaW4tdG90by5pby9TdGF0ZW1lbnQvdjEiLCJzdWJqZWN0IjpbeyJuYW1lIjoiY2xhaW06MDFNOUs3Q0JTUE1TVjdYSEtXNzM3MjNTREUiLCJkaWdlc3QiOnsic2hhMjU2IjoiZWZmMjA3MTBiZjVjMDFjOGQ3MTkxOTdhZjAzZTg3NDMzMzg5OGZiOWExZmM3YjMxMzIwYmU4NmY2YWU5MzZlZiJ9fV0sInByZWRpY2F0ZVR5cGUiOiJodHRwczovL3dpdGhzYXkuYWkvcmVjZWlwdC92MC4xIiwicHJlZGljYXRlIjp7ImtpbmQiOiJ2ZXJkaWN0IiwiY2xhaW0iOnsiaWQiOiIwMU05SzdDQlNQTVNWN1hIS1c3MzcyM1NERSIsInR5cGUiOiJmYWN0LnZhbHVlIiwidGV4dF9zaGEyNTYiOiJlZmYyMDcxMGJmNWMwMWM4ZDcxOTE5N2FmMDNlODc0MzMzODk4ZmI5YTFmYzdiMzEzMjBiZTg2ZjZhZTkzNmVmIiwiZXhjZXJwdCI6IlJldmVudWUgZ3JldyAxNSUgbGFzdCB5ZWFyLiIsImhlZGdlZCI6ZmFsc2UsIm9iamVjdCI6eyJvYmplY3QiOiJsYXN0IHJldmVudSIsInZhbHVlIjoiMTUlIn0sInNvdXJjZSI6eyJoYXJuZXNzIjoic2RrIiwic2Vzc2lvbiI6ImZ4LTEiLCJ0dXJuIjpudWxsLCJhZ2VudF9pZCI6bnVsbCwidHJhbnNjcmlwdF9zaGEyNTYiOm51bGx9LCJleHRyYWN0ZWRfYnkiOiJncm91bmRAMC43LjAiLCJzdGF0ZSI6IkNPTlRSQURJQ1RFRCJ9LCJwcm9iZSI6eyJraW5kIjoic291cmNlLmdyb3VuZGluZyIsInZlcnNpb24iOiJ3aXRoc2F5IDAuMS4wIiwiaW5wdXRzIjp7InNvdXJjZXMiOlt7ImJ5dGVzIjoyNywibmFtZSI6InJlcG9ydCIsInNoYTI1NiI6IjAyNWZjYTgzMjQ2NWY5M2U2YWFhYjFmZjlhNzY5NmE4ZmJkYmFjZjI4ODA0ZWE3MWM0OWVhYWRhZjc2MzY1ZWYifV19LCJvYnNlcnZlZCI6eyJjbGFpbWVkIjoiMTUlIiwiZXZpZGVuY2UiOltbMCwwXV0sImZvdW5kIjoiMTIlIiwia2luZCI6InBlcmNlbnQiLCJydWxlIjoiY29uZmxpY3QiLCJzb3VyY2UiOjAsInNvdXJjZXMiOjF9LCJzdGFydGVkIjoiMjAyNi0xMi0xMVQxODo1NTo1MVoiLCJkdXJhdGlvbl9tcyI6MH0sInZlcmRpY3QiOiJDT05UUkFESUNURUQiLCJyZWFzb24iOiJ0aGUgc3VwcGxpZWQgc291cmNlIHJlcG9ydCBnaXZlcyAxMiUsIG5vdCAxNSUiLCJrZXlfaWQiOiJlZDI1NTE5OjkyYjI5YTY1YjhhZWU2M2VjNmE4MGJkZjJmOWE4MGU4NDhhY2Q2ZTdlNzQ5NDg3ZGNhZTczNDFlMDgxZjU2OTciLCJwcmV2X3JlY2VpcHQiOiJzaGEyNTY6ZDUzMWVmNjI5N2JjNmFmMmYzNmM3ZTc3ZjAxMTdhMzQzZjg1NTQyZjFhYmFkNWQwMWM2Mjc1NmI3NTM1ZGFkNyIsImxlZGdlciI6eyJvcmlnaW4iOiJ3aXRoc2F5LmxvY2FsLzAxbTlrN2NicHJ3eWh2d2Q0YzR3aGNhd3huIiwiaW5kZXgiOjJ9fX0=","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","sig":"6COMy/nHIEKPC6giA5kpsjVtgUKM2S4IgjN8IP0IfxnaoXMYSnIkQNUNxotkOFQA9rMfr6R3mxFu3fGU8lZ8Dw=="}]}
{"payload":"eyJfdHlwZSI6Imh0dHBzOi8vaW4tdG90by5pby9TdGF0ZW1lbnQvdjEiLCJzdWJqZWN0IjpbeyJuYW1lIjoiY2xhaW06MDFNOUs3Q0JTUE1TVjdYSEtXNzM3MjNTREUiLCJkaWdlc3QiOnsic2hhMjU2IjoiZWZmMjA3MTBiZjVjMDFjOGQ3MTkxOTdhZjAzZTg3NDMzMzg5OGZiOWExZmM3YjMxMzIwYmU4NmY2YWU5MzZlZiJ9fV0sInByZWRpY2F0ZVR5cGUiOiJodHRwczovL3dpdGhzYXkuYWkvcmVjZWlwdC92MC4xIiwicHJlZGljYXRlIjp7ImtpbmQiOiJlcnJhdHVtIiwicmVhc29uIjoidGhlIHN1cHBsaWVkIHNvdXJjZSByZXBvcnQgZ2l2ZXMgMTIlLCBub3QgMTUlIiwiZXJyYXR1bSI6eyJlcnJhdHVtX2lkIjoiRS0wMDAxIiwiY2xhaW1faWQiOiIwMU05SzdDQlNQTVNWN1hIS1c3MzcyM1NERSIsInJlY2VpcHQiOiJzaGEyNTY6ZjAwOTIzMDJkMWU2OTYxNTM0ZDgyODMzMGNhYTg2Zjk0YWNjY2I0YzVlOTdhMTQ4ZDI0NGJlYmJjN2E3MGRiYyIsInN0YXR1cyI6ImFjdGl2ZSIsImxvY2F0aW9ucyI6W10sInRleHQiOiJTdHJ1Y2sgMjAyNi0xMi0xMTogJ1JldmVudWUgZ3JldyAxNSUgbGFzdCB5ZWFyLicuIFRoZSBzdXBwbGllZCBzb3VyY2UgcmVwb3J0IGdpdmVzIDEyJSwgbm90IDE1JSAocmVjZWlwdCBzaGEyNTY6ZjAwOTIzMDJkMWU2OTYxNTM0ZDgyODMzMGNhYTg2Zjk0YWNjY2I0YzVlOTdhMTQ4ZDI0NGJlYmJjN2E3MGRiYykuIn0sImFjdGlvbiI6ImNyZWF0ZSIsImtleV9pZCI6ImVkMjU1MTk6OTJiMjlhNjViOGFlZTYzZWM2YTgwYmRmMmY5YTgwZTg0OGFjZDZlN2U3NDk0ODdkY2FlNzM0MWUwODFmNTY5NyIsInByZXZfcmVjZWlwdCI6InNoYTI1NjpmMDA5MjMwMmQxZTY5NjE1MzRkODI4MzMwY2FhODZmOTRhY2NjYjRjNWU5N2ExNDhkMjQ0YmViYmM3YTcwZGJjIiwibGVkZ2VyIjp7Im9yaWdpbiI6IndpdGhzYXkubG9jYWwvMDFtOWs3Y2Jwcnd5aHZ3ZDRjNHdoY2F3eG4iLCJpbmRleCI6M319fQ==","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","sig":"YGTbWnhStH5G9w0bfOWgnwNUBsXprlOuaAQnNe80ssjTB7BOQ+ePgbyH6eomkhYMdnVBktpELCNCsirmSLciCA=="}]}
"###;
const V08_CHECKPOINTS: &str = r###"withsay.local/01m9k7cbprwyhvwd4c4whcawxn
2
fFWxFB9qCLkIoz22GwRqjgfPQCvSQFwexcuVlpxIPQ8=
config-sha256 5ec28d89c9d9b38d76e78bddbcc40188d808c8ffac6f0414e71801f0f553a082

— withsay.local/01m9k7cbprwyhvwd4c4whcawxn NInCjtmT72H5TpuGCwQlD9nTf+abvKoRc3EUEN4Y+LyzozOQCi/DOWoy/H9tDHM9PsiFKrc43pt+F4KSmIOiaeoT8QI=

withsay.local/01m9k7cbprwyhvwd4c4whcawxn
4
dAch/uVQgMZlIhfrP5IINr4mVRZ1Exfs9rKsgUGkvTY=
config-sha256 5ec28d89c9d9b38d76e78bddbcc40188d808c8ffac6f0414e71801f0f553a082

— withsay.local/01m9k7cbprwyhvwd4c4whcawxn NInCjjdTKeV+/4bMc5OCbB+bCx2zx0A2Sr1VrXBeDGWyX5b3/Laih0xulnU+y2acOqWsf6jAgpuGe7lF0qE1nMadVA8=

"###;
const V08_ORIGIN: &str = r###"withsay.local/01m9k7cbprwyhvwd4c4whcawxn
"###;
const V08_EXPORT: &str = r###"{"action":null,"created_at":"2026-12-11T18:55:51Z","date":"2026-12-11","harness":"sdk","index":0,"kind":"verdict","probe":"source.grounding","receipt":"sha256:f3622bd90507ab841e086ca933afbaeef6ef86386343650647d923172ead8d06","rule":"found","statement":{"_type":"https://in-toto.io/Statement/v1","predicate":{"claim":{"excerpt":"Revenue grew 12% last year","extracted_by":"ground@0.7.0","hedged":false,"id":"01M9K7CBS5VCNA9NG2GWJ974NF","object":{"object":"last revenu","value":"12%"},"source":{"agent_id":null,"harness":"sdk","session":"fx-1","transcript_sha256":null,"turn":null},"state":"VERIFIED","text_sha256":"44dc236ddb175e544fbdeca587024a0913f5973be6751f6f19fa009049bc07ea","type":"fact.value"},"key_id":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","kind":"verdict","ledger":{"index":0,"origin":"withsay.local/01m9k7cbprwyhvwd4c4whcawxn"},"prev_receipt":null,"probe":{"duration_ms":0,"inputs":{"sources":[{"bytes":57,"name":"report","sha256":"b920c571e3d55164effeadb8c66119840760e7c784df7a2ead7bdfa8abfb96fe"}]},"kind":"source.grounding","observed":{"claimed":"12%","evidence":[[0,0]],"found":null,"kind":"percent","rule":"found","source":0,"sources":1},"started":"2026-12-11T18:55:51Z","version":"withsay 0.1.0"},"reason":"found in the supplied source report","verdict":"VERIFIED"},"predicateType":"https://withsay.ai/receipt/v0.1","subject":[{"digest":{"sha256":"44dc236ddb175e544fbdeca587024a0913f5973be6751f6f19fa009049bc07ea"},"name":"claim:01M9K7CBS5VCNA9NG2GWJ974NF"}]},"text_sha256":"44dc236ddb175e544fbdeca587024a0913f5973be6751f6f19fa009049bc07ea","tier":0,"type":"fact.value","verdict":"VERIFIED"}
{"action":null,"created_at":"2026-12-11T18:55:51Z","date":"2026-12-11","harness":"sdk","index":1,"kind":"verdict","probe":"source.grounding","receipt":"sha256:d531ef6297bc6af2f36c7e77f0117a343f85542f1abad5d01c62756b7535dad7","rule":"found","statement":{"_type":"https://in-toto.io/Statement/v1","predicate":{"claim":{"excerpt":"the plan costs $40 per month.","extracted_by":"ground@0.7.0","hedged":false,"id":"01M9K7CBS55RX8QGHGXBG7HG7X","object":{"object":"cost month plan","value":"USD 40"},"source":{"agent_id":null,"harness":"sdk","session":"fx-1","transcript_sha256":null,"turn":null},"state":"VERIFIED","text_sha256":"e3c38e6cb45ad7f480ddf65e31758200ac3e26399caed2517b028a70bea2ca05","type":"fact.value"},"key_id":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","kind":"verdict","ledger":{"index":1,"origin":"withsay.local/01m9k7cbprwyhvwd4c4whcawxn"},"prev_receipt":"sha256:f3622bd90507ab841e086ca933afbaeef6ef86386343650647d923172ead8d06","probe":{"duration_ms":0,"inputs":{"sources":[{"bytes":57,"name":"report","sha256":"b920c571e3d55164effeadb8c66119840760e7c784df7a2ead7bdfa8abfb96fe"}]},"kind":"source.grounding","observed":{"claimed":"USD 40","evidence":[[0,1]],"found":null,"kind":"money","rule":"found","source":0,"sources":1},"started":"2026-12-11T18:55:51Z","version":"withsay 0.1.0"},"reason":"found in the supplied source report","verdict":"VERIFIED"},"predicateType":"https://withsay.ai/receipt/v0.1","subject":[{"digest":{"sha256":"e3c38e6cb45ad7f480ddf65e31758200ac3e26399caed2517b028a70bea2ca05"},"name":"claim:01M9K7CBS55RX8QGHGXBG7HG7X"}]},"text_sha256":"e3c38e6cb45ad7f480ddf65e31758200ac3e26399caed2517b028a70bea2ca05","tier":0,"type":"fact.value","verdict":"VERIFIED"}
{"action":null,"created_at":"2026-12-11T18:55:51Z","date":"2026-12-11","harness":"sdk","index":2,"kind":"verdict","probe":"source.grounding","receipt":"sha256:f0092302d1e6961534d828330caa86f94acccb4c5e97a148d244bebbc7a70dbc","rule":"conflict","statement":{"_type":"https://in-toto.io/Statement/v1","predicate":{"claim":{"excerpt":"Revenue grew 15% last year.","extracted_by":"ground@0.7.0","hedged":false,"id":"01M9K7CBSPMSV7XHKW73723SDE","object":{"object":"last revenu","value":"15%"},"source":{"agent_id":null,"harness":"sdk","session":"fx-1","transcript_sha256":null,"turn":null},"state":"CONTRADICTED","text_sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef","type":"fact.value"},"key_id":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","kind":"verdict","ledger":{"index":2,"origin":"withsay.local/01m9k7cbprwyhvwd4c4whcawxn"},"prev_receipt":"sha256:d531ef6297bc6af2f36c7e77f0117a343f85542f1abad5d01c62756b7535dad7","probe":{"duration_ms":0,"inputs":{"sources":[{"bytes":27,"name":"report","sha256":"025fca832465f93e6aaab1ff9a7696a8fbdbacf28804ea71c49eaadaf76365ef"}]},"kind":"source.grounding","observed":{"claimed":"15%","evidence":[[0,0]],"found":"12%","kind":"percent","rule":"conflict","source":0,"sources":1},"started":"2026-12-11T18:55:51Z","version":"withsay 0.1.0"},"reason":"the supplied source report gives 12%, not 15%","verdict":"CONTRADICTED"},"predicateType":"https://withsay.ai/receipt/v0.1","subject":[{"digest":{"sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef"},"name":"claim:01M9K7CBSPMSV7XHKW73723SDE"}]},"text_sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef","tier":0,"type":"fact.value","verdict":"CONTRADICTED"}
{"action":"create","created_at":"2026-12-11T18:55:51Z","date":"2026-12-11","harness":"sdk","index":3,"kind":"erratum","probe":null,"receipt":"sha256:192bf41417ef8bc88bdba87fb9ac9d4a2fa4929735eb4af50a2ca58bd2e223ce","rule":null,"statement":{"_type":"https://in-toto.io/Statement/v1","predicate":{"action":"create","erratum":{"claim_id":"01M9K7CBSPMSV7XHKW73723SDE","erratum_id":"E-0001","locations":[],"receipt":"sha256:f0092302d1e6961534d828330caa86f94acccb4c5e97a148d244bebbc7a70dbc","status":"active","text":"Struck 2026-12-11: 'Revenue grew 15% last year.'. The supplied source report gives 12%, not 15% (receipt sha256:f0092302d1e6961534d828330caa86f94acccb4c5e97a148d244bebbc7a70dbc)."},"key_id":"ed25519:92b29a65b8aee63ec6a80bdf2f9a80e848acd6e7e749487dcae7341e081f5697","kind":"erratum","ledger":{"index":3,"origin":"withsay.local/01m9k7cbprwyhvwd4c4whcawxn"},"prev_receipt":"sha256:f0092302d1e6961534d828330caa86f94acccb4c5e97a148d244bebbc7a70dbc","reason":"the supplied source report gives 12%, not 15%"},"predicateType":"https://withsay.ai/receipt/v0.1","subject":[{"digest":{"sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef"},"name":"claim:01M9K7CBSPMSV7XHKW73723SDE"}]},"text_sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef","tier":null,"type":"fact.value","verdict":null}
"###;
const V08_EXPORT_REDACTED: &str = r###"{"action":null,"date":"2026-12-11","harness":"sdk","kind":"verdict","probe":"source.grounding","receipt":"sha256:f3622bd90507ab841e086ca933afbaeef6ef86386343650647d923172ead8d06","rule":"found","text_sha256":"44dc236ddb175e544fbdeca587024a0913f5973be6751f6f19fa009049bc07ea","tier":0,"type":"fact.value","verdict":"VERIFIED"}
{"action":null,"date":"2026-12-11","harness":"sdk","kind":"verdict","probe":"source.grounding","receipt":"sha256:d531ef6297bc6af2f36c7e77f0117a343f85542f1abad5d01c62756b7535dad7","rule":"found","text_sha256":"e3c38e6cb45ad7f480ddf65e31758200ac3e26399caed2517b028a70bea2ca05","tier":0,"type":"fact.value","verdict":"VERIFIED"}
{"action":null,"date":"2026-12-11","harness":"sdk","kind":"verdict","probe":"source.grounding","receipt":"sha256:f0092302d1e6961534d828330caa86f94acccb4c5e97a148d244bebbc7a70dbc","rule":"conflict","text_sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef","tier":0,"type":"fact.value","verdict":"CONTRADICTED"}
{"action":"create","date":"2026-12-11","harness":"sdk","kind":"erratum","probe":null,"receipt":"sha256:192bf41417ef8bc88bdba87fb9ac9d4a2fa4929735eb4af50a2ca58bd2e223ce","rule":null,"text_sha256":"eff20710bf5c01c8d719197af03e874333898fb9a1fc7b31320be86f6ae936ef","tier":null,"type":"fact.value","verdict":null}
"###;

// ---------------------------------------------------------------- v0.9 review fixes

#[test]
fn b2_unknown_fields_are_bad_requests() {
    let (_env, p, d) = setup();
    let mut c = d.client();
    let n = lines(&entries(&p));
    let ok = || {
        request(
            vec![
                retrieval("store:a", &[("a", OTHER), ("b", SHIPS)], true),
                resume("checkpoint:a", &json!({"c": SHIPS})),
            ],
            true,
            &[],
        )
    };
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut with = |what, f: &dyn Fn(&mut Value)| {
        let mut r = ok();
        f(&mut r);
        cases.push((what, r));
    };
    with("top level", &|r| r["unobserved_routes"] = json!(["cache"]));
    with("withdrawal", &|r| r["withdrawal"]["tenent"] = json!("x"));
    with("withdrawn source", &|r| {
        r["withdrawal"]["source"]["txt"] = json!("x")
    });
    with("control", &|r| r["control"]["marker"] = json!(["x"]));
    with("control source", &|r| {
        r["control"]["source"]["bytes"] = json!(3)
    });
    with("retrieval route", &|r| r["routes"][0]["limit"] = json!(5));
    with("resume route", &|r| r["routes"][1]["queries"] = json!([]));
    with("item field", &|r| {
        r["routes"][0]["items"][0]["sourceVersion"] = json!("pricing-agreement@sha256:00")
    });
    with("item metadata", &|r| {
        r["routes"][0]["items"][0]["score"] = json!(0.5)
    });
    for (what, req) in cases {
        assert_eq!(c.err("revocation_check", req), "bad_request", "{what}");
    }
    assert_eq!(lines(&entries(&p)), n);
    // The shared context stays open: other ops take the same keys.
    let mut r = ok();
    r["context"] = json!({"session": "rev-1", "tiers": [0], "harness": "sdk"});
    assert_eq!(c.ok("revocation_check", r)["status"], "not_observed");
}

#[test]
fn s5_control_characters_in_caller_strings() {
    let (_env, p, d) = setup();
    let mut c = d.client();
    let n = lines(&entries(&p));
    let ok = || request(vec![retrieval("store:a", &[("a", OTHER)], true)], true, &[]);
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut with = |what, f: &dyn Fn(&mut Value)| {
        let mut r = ok();
        f(&mut r);
        cases.push((what, r));
    };
    with("tenant", &|r| r["withdrawal"]["tenant"] = json!("a\nb"));
    with("purpose", &|r| r["withdrawal"]["purpose"] = json!("b\n"));
    with("by", &|r| r["withdrawal"]["by"] = json!("x\u{1b}[2Ky"));
    with("by DEL", &|r| r["withdrawal"]["by"] = json!("x\u{7f}y"));
    with("source id", &|r| {
        r["withdrawal"]["source"]["id"] = json!("pricing\tagreement")
    });
    with("control source id", &|r| {
        r["control"]["source"]["id"] = json!("shipping\rterms")
    });
    with("route name", &|r| {
        r["routes"][0]["name"] = json!("store:a\nr_0099 forged")
    });
    with("item id", &|r| {
        r["routes"][0]["items"][0]["id"] = json!("a\n")
    });
    with("unobserved", &|r| r["unobserved"] = json!(["cache\u{7}"]));
    for (what, req) in cases {
        assert_eq!(c.err("revocation_check", req), "bad_request", "{what}");
    }
    assert_eq!(lines(&entries(&p)), n);
    // Text stays free: a marker may sit next to a newline.
    let mut r = ok();
    r["routes"][0]["items"][0]["text"] = json!(format!("line one\n{HOLDS}\n"));
    assert_eq!(c.ok("revocation_check", r)["status"], "leak");
}

#[test]
fn s5_the_cli_escapes_item_ids() {
    let env = Env::new();
    let p = project(&env, false);
    let csi = char::from_u32(0x9b).unwrap();
    let id = format!("item{csi}2Jx");
    let req = request(
        vec![retrieval("store:a", &[(&id, HOLDS), ("b", SHIPS)], true)],
        true,
        &[],
    );
    let path = write_request(&env, "csi.json", &req);
    let out = env.run(
        &p,
        &[
            "--root",
            ".",
            "revocation-check",
            "--request",
            path.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!text.contains(csi), "{text:?}");
    assert!(text.contains("found in items: item"), "{text}");
}

#[test]
fn s7_control_receipts_hold_no_hits() {
    let (_env, p, d) = setup();
    let mut c = d.client();
    let r = c.ok("revocation_check", request(three_routes(), true, &[]));
    assert_eq!(r["status"], "leak");
    let mut control = 0;
    let mut withdrawn = 0;
    for s in payloads(&p) {
        let st: Value = serde_json::from_str(&s).unwrap();
        let obs = &st["predicate"]["probe"]["observed"];
        match st["predicate"]["claim"]["type"].as_str().unwrap() {
            "source.control" => {
                control += 1;
                for k in ["hits", "tagged", "evidence"] {
                    assert!(obs.get(k).is_some_and(Value::is_null), "{k}: {obs}");
                }
            }
            _ => {
                withdrawn += 1;
                assert!(obs["hits"].is_number() && obs["evidence"].is_array());
            }
        }
    }
    assert_eq!((control, withdrawn), (3, 3));
}

#[test]
fn check_shows_a_leak_as_a_finding_and_help_lists_exit_codes() {
    let env = Env::new();
    let p = project(&env, false);
    let leak = write_request(&env, "leak.json", &request(three_routes(), true, &[]));
    let out = env.run(
        &p,
        &[
            "--root",
            ".",
            "revocation-check",
            "--request",
            leak.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(2));
    let out = env.run(&p, &["--root", ".", "check", "--offline"], None);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("CONTRADICTED"), "{text}");
    assert!(!text.contains("~~"), "{text}");
    assert!(text.contains("still found: "), "{text}");
    no_pass_words(&text);
    let help = env.run(&p, &["revocation-check", "--help"], None);
    let h = String::from_utf8_lossy(&help.stdout).to_string();
    for part in ["Exit codes", " 2 ", " 3 ", "no exit 0", "64"] {
        assert!(h.contains(part), "{part} in {h}");
    }
    no_pass_words(&h);
}

#[test]
fn r4_a_near_limit_column_of_hex_lines_is_answered_in_seconds() {
    let (_env, _p, d) = setup();
    let mut c = d.client();
    let col: String = (0..60_000).map(|i| format!("{i:064x}\n")).collect();
    assert!(col.len() > 3_800_000 && col.len() < 4 << 20);
    let plain = format!("c: {SHIPS}\n{col}");
    let item = retrieval("store:hex", &[("a", &col), ("c", SHIPS)], true);
    let cp = json!({"kind": "resume", "name": "cp:hex",
                    "checkpoint_b64": base64::engine::general_purpose::STANDARD.encode(plain)});
    let t = std::time::Instant::now();
    let r = c.ok("revocation_check", request(vec![item], true, &[]));
    let r2 = c.ok("revocation_check", request(vec![cp], true, &[]));
    let took = t.elapsed();
    println!("r4 cli timing (both requests): {took:?}");
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    for (name, rule, _) in routes_of(&r).into_iter().chain(routes_of(&r2)) {
        assert_eq!(rule, "unreadable", "{name}");
    }
}
