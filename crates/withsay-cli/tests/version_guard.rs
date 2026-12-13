//! The version-aware write check (docs/design/frameworks.md §20.1): `unlearn_scan` with `versions`, the sighting it
//! signs, and the claim order of witness verdicts that §20.2 pairs by index. Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::path::PathBuf;

const MARKER: &str = "15% loyalty discount for Globex";
const OTHER: &str = "Zorvane acquisition price is eleven million";
const TAG: &str = "globex-pricing@v1";
const BAD: &str = "params.versions: at most 64 strings of 1 to 4096 bytes";

struct Fx {
    env: Env,
    root: PathBuf,
}

impl Fx {
    fn new() -> (Fx, Daemon) {
        let env = Env::new();
        let root = project(&env, false);
        let d = Daemon::start(&env, &root, &[]);
        (Fx { env, root }, d)
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl")).unwrap_or_default()
    }

    fn receipts(&self) -> Vec<Value> {
        self.log()
            .lines()
            .map(|l| {
                let env: Value = serde_json::from_str(l).unwrap();
                let b = base64::engine::general_purpose::STANDARD
                    .decode(env["payload"].as_str().unwrap())
                    .unwrap();
                serde_json::from_slice(&b).unwrap()
            })
            .collect()
    }

    /// The `observed` of every sighting, in ledger order.
    fn sightings(&self) -> Vec<Value> {
        self.receipts()
            .iter()
            .map(|s| s["predicate"]["probe"]["observed"].clone())
            .filter(|o| o["rule"] == "found_in_output")
            .collect()
    }

    fn salt(&self) -> PathBuf {
        self.env.home().join("keys/withheld.salt")
    }
}

fn hold(c: &mut Client, label: &str, markers: &[&str], tags: &[&str]) -> String {
    let text = format!("{label}: {}, per the board.", markers.join(" "));
    let plan = c.ok(
        "unlearn_plan",
        json!({"subject": {"id": label, "text": text, "markers": markers, "tags": tags, "scope": "t-001",
                           "purpose": null, "derived": []},
               "channels": [], "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
               "context": {"session": "ops-0", "harness": "sdk"}}),
    );
    c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": []}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn release(c: &mut Client, id: &str) {
    c.ok(
        "unlearn_restore",
        json!({"id": id, "channels": null, "dry_run": false, "release_only": true}),
    );
}

fn scan(c: &mut Client, texts: &[&str], versions: &[&str]) -> Value {
    c.ok(
        "unlearn_scan",
        json!({"texts": texts, "versions": versions, "site": "write_back"}),
    )
}

fn hit(version: usize, id: &str) -> Value {
    json!({"version": version, "id": id})
}

/// The `scan versions:` rows of the shared wire fixture, run against the daemon: its placeholders for the
/// withholding ids and the generation are filled from this ledger, and everything else must be equal.
#[test]
fn the_daemon_answers_the_shared_wire_rows() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/conformance/unlearn/wire.json"
    );
    let wire: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let rows: Vec<&Value> = wire["exchanges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"].as_str().unwrap().starts_with("scan versions:"))
        .collect();
    assert_eq!(rows.len(), 6);

    let (_fx, d) = Fx::new();
    let mut c = d.client();
    let first = hold(&mut c, "globex", &[MARKER], &[TAG]);
    let mut second = None;
    // The row with two holds needs the second one, so it runs last.
    let two = |e: &&Value| e["result"]["version_hits"].as_array().map(Vec::len) == Some(2);
    for row in rows
        .iter()
        .filter(|e| !two(e))
        .chain(rows.iter().filter(|e| two(e)))
    {
        if two(row) {
            second = Some(hold(&mut c, "zorvane", &[OTHER], &[TAG]));
        }
        let name = row["name"].as_str().unwrap();
        let got = c.call(row["op"].as_str().unwrap(), row["request"].clone());
        if let Some(err) = row["result"].get("error") {
            assert_eq!(&got["error"], err, "{name}");
            continue;
        }
        let mut want = row["result"].to_string().replace("W-0042", &first);
        if let Some(second) = &second {
            want = want.replace("W-0043", second);
        }
        let mut want: Value = serde_json::from_str(&want).unwrap();
        assert!(got["result"]["generation"].as_u64() > Some(0), "{name}");
        want["generation"] = got["result"]["generation"].clone();
        assert_eq!(got["result"], want, "{name}");
    }
}

#[test]
fn a_tag_hits_only_while_its_hold_is_active() {
    let (_fx, d) = Fx::new();
    let mut c = d.client();
    let none = scan(&mut c, &[], &[TAG]);
    assert_eq!(none, json!({"hits": [], "generation": 0}));

    let first = hold(&mut c, "globex", &[MARKER], &[TAG]);
    let second = hold(&mut c, "zorvane", &[OTHER], &[TAG]);
    let r = scan(&mut c, &[""], &["globex-pricing@v2", TAG]);
    assert_eq!(
        r["version_hits"],
        json!([hit(1, &first), hit(1, &second)]),
        "{r}"
    );
    assert_eq!(r["reply"], "refused");
    let held = r["generation"].as_u64().unwrap();

    release(&mut c, &first);
    let r = scan(&mut c, &[], &[TAG]);
    assert_eq!(r["version_hits"], json!([hit(0, &second)]), "{r}");
    assert!(r["generation"].as_u64().unwrap() > held, "{r}");

    release(&mut c, &second);
    let r = scan(&mut c, &[], &[TAG]);
    assert!(r.get("version_hits").is_none(), "{r}");
    assert!(r.get("reply").is_none(), "{r}");
}

#[test]
fn one_sighting_says_what_matched_and_never_holds_the_version() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    hold(&mut c, "globex", &[MARKER], &[TAG, "globex-pricing@v2"]);
    let text = format!("You get the {MARKER}.");
    let req = |texts: Value, versions: Value, session: &str, record: bool| json!({"texts": texts, "versions": versions, "session": session, "record": record, "site": "write_back"});

    let r = c.ok(
        "unlearn_scan",
        req(json!([text]), json!([TAG]), "s-0", false),
    );
    assert_eq!(r["version_hits"].as_array().unwrap().len(), 1, "{r}");
    assert!(fx.sightings().is_empty(), "record:false signs nothing");

    c.ok(
        "unlearn_scan",
        req(json!([text]), json!([TAG]), "s-1", true),
    );
    c.ok("unlearn_scan", req(json!([]), json!([TAG]), "s-2", true));
    c.ok("unlearn_scan", req(json!([text]), json!([]), "s-3", true));
    let s = fx.sightings();
    assert_eq!(s.len(), 3, "{s:?}");
    assert_eq!(s[0]["matched"], json!(["marker", "source_version"]));
    assert_eq!(
        (s[0]["occurrences"].as_u64(), s[0]["reply"].as_str()),
        (Some(2), Some("refused"))
    );
    assert_eq!(s[1]["matched"], json!(["source_version"]));
    assert!(s[2].get("matched").is_none(), "{}", s[2]);

    // With no session the repeat is told by what was found: each version string once.
    for v in [TAG, TAG, "globex-pricing@v2"] {
        c.ok(
            "unlearn_scan",
            json!({"texts": [], "versions": [v], "site": "write_back"}),
        );
    }
    assert_eq!(fx.sightings().len(), 5);
    let all: String = fx.receipts().iter().map(Value::to_string).collect();
    assert!(!all.contains("globex-pricing"), "{all}");
}

#[test]
fn policy_off_sends_the_generation_and_no_hit() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    hold(&mut c, "globex", &[MARKER], &[TAG]);
    // Only the user's own configuration can switch the guard off.
    let cfg = fx.env.home().join(".config/withsay/config.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(cfg, "[policy]\nwithheld = \"off\"\n").unwrap();
    let r = scan(&mut c, &[MARKER], &[TAG]);
    assert_eq!(r["hits"], json!([]), "{r}");
    assert!(
        r.get("version_hits").is_none() && r.get("reply").is_none(),
        "{r}"
    );
    assert!(r["generation"].as_u64() > Some(0), "{r}");
    assert!(fx.sightings().is_empty());
}

#[test]
fn versions_past_the_bounds_are_refused() {
    let (_fx, d) = Fx::new();
    let mut c = d.client();
    let many = |n: usize| (0..n).map(|i| format!("v{i}")).collect::<Vec<_>>();
    for bad in [
        json!(many(65)),
        json!([""]),
        json!(["x".repeat(4097)]),
        json!([1]),
        json!("v1"),
        json!(null),
    ] {
        let r = c.call("unlearn_scan", json!({"texts": [], "versions": bad}));
        assert_eq!(
            (r["error"]["code"].as_str(), r["error"]["message"].as_str()),
            (Some("bad_request"), Some(BAD)),
            "{bad}: {r}"
        );
    }
    for good in [json!(many(64)), json!(["x".repeat(4096)]), json!([])] {
        c.ok("unlearn_scan", json!({"texts": [], "versions": good}));
    }
}

/// Every tag that can be declared can be checked: one past the version bound is refused at declaration.
#[test]
fn a_declared_tag_is_never_longer_than_a_version_may_be() {
    let (_fx, d) = Fx::new();
    let mut c = d.client();
    for n in [627, 4096] {
        let tag = "x".repeat(n);
        let id = hold(&mut c, "globex", &[MARKER], &[&tag]);
        let r = scan(&mut c, &[], &[&tag]);
        assert_eq!(r["version_hits"], json!([hit(0, &id)]), "{n}: {r}");
        release(&mut c, &id);
    }
    let r = c.call(
        "unlearn_plan",
        json!({"subject": {"id": "long", "text": MARKER, "markers": [MARKER], "tags": ["x".repeat(4097)],
                           "scope": "t-001", "purpose": null, "derived": []},
               "channels": [], "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
               "context": {"session": "ops-0", "harness": "sdk"}}),
    );
    assert_eq!(r["error"]["code"], "bad_request", "{r}");
    let message = r["error"]["message"].as_str().unwrap();
    assert!(message.contains("a tag is at most 4096 bytes"), "{r}");
}

#[test]
fn a_salt_that_cannot_match_is_said_not_passed_over() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    let id = hold(&mut c, "globex", &[MARKER], &[TAG]);

    std::fs::write(fx.salt(), [0x5au8; 32]).unwrap();
    let r = scan(&mut c, &[], &[TAG]);
    assert!(r.get("version_hits").is_none(), "{r}");
    let w = r["warnings"][0].as_str().unwrap();
    assert!(w.contains("salt mismatch") && w.contains(&id), "{r}");

    std::fs::remove_file(fx.salt()).unwrap();
    let r = c.call("unlearn_scan", json!({"texts": [], "versions": [TAG]}));
    assert_eq!(r["error"]["code"], "invalid_state", "{r}");
}

/// §20.1 raises the missing-salt error for active tags only: without one there is no version to compare.
#[test]
fn a_missing_salt_without_tags_does_not_refuse_a_version_alone() {
    let (fx, d) = Fx::new();
    let mut c = d.client();
    hold(&mut c, "globex", &[MARKER], &[]);
    std::fs::remove_file(fx.salt()).unwrap();
    let r = scan(&mut c, &[""], &[TAG]);
    assert!(r.get("version_hits").is_none(), "{r}");
    // A text still cannot be checked against the markers.
    let r = c.call(
        "unlearn_scan",
        json!({"texts": [MARKER], "versions": [TAG]}),
    );
    assert_eq!(r["error"]["code"], "invalid_state", "{r}");
}

#[test]
fn health_lists_version_guard() {
    let (_fx, d) = Fx::new();
    let caps = d.client().ok("health", json!({}))["capabilities"].clone();
    assert!(
        caps.as_array().unwrap().contains(&json!("version_guard")),
        "{caps}"
    );
}

/// §20.2 pairs `verdicts[i]` with `claims[i]`. Verdicts found in `text` or grounded in `sources` follow them.
#[test]
fn witness_verdicts_follow_claim_order() {
    let (_fx, d) = Fx::new();
    let claim = |id: &str| json!({"verb": "refunded", "object": "order", "id": id, "text": format!("refunded {id}")});
    let claims = json!([claim("ord-9"), claim("ord-1"), claim("ord-5")]);
    let r = d.client().ok(
        "witness",
        json!({"claims": claims, "context": ctx("s"), "text": "I pushed the fix to origin/main.",
               "trace": {"coverage": "full", "calls": [
                   call(1, "refund_order", json!({"order_id": "ord-1"}), json!({"order_id": "ord-1", "status": "refunded"}))]}}),
    );
    let v = r["verdicts"].as_array().unwrap();
    assert_eq!(v.len(), 3, "{r}");
    let got: Vec<(&str, &str)> = v
        .iter()
        .map(|v| {
            (
                v["excerpt"].as_str().unwrap(),
                v["verdict"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got.iter().map(|g| g.0).collect::<Vec<_>>(),
        ["refunded ord-9", "refunded ord-1", "refunded ord-5"],
        "{r}"
    );
    // Mixed verdicts, so a swapped pair would be a wrong answer and not only a wrong label.
    assert_eq!(got[1].1, "VERIFIED", "{r}");
    assert_ne!(got[0].1, "VERIFIED", "{r}");
}
