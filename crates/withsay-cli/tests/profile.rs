//! P-O14: the defaults profile through a real daemon. `health.profile` names it; `strict` turns on
//! `require_plan_digest`; every layer combination is covered. Temp env only; the text is synthetic.
#![cfg(unix)]

mod common;

use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::process::Stdio;

const M0: &str = "15% loyalty discount for Globex";
const SUBJECT: &str =
    "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year.";

fn plan_req() -> Value {
    json!({"subject": {"id": "globex-pricing", "text": SUBJECT, "markers": [M0], "tags": [], "scope": "t-001",
           "purpose": null, "derived": []},
           "channels": [], "paths": ["notes/**"], "also": [], "scope_file": "span",
           "recovery": "vault", "extend": null, "context": {"session": "ops-1", "harness": "sdk"}})
}

/// Writes the layers, starts a daemon with `vars`, and returns `(health.profile, apply without a digest refused,
/// apply with the digest applied)`.
fn run(user: &str, repo: &str, vars: &[(&str, &str)]) -> (String, bool, bool) {
    let env = Env::new();
    let root = project(&env, false);
    std::fs::create_dir_all(root.join("notes")).unwrap();
    std::fs::write(root.join("notes/a.md"), format!("before. {M0} after.\n")).unwrap();
    if !user.is_empty() {
        let cfg = env.home().join(".config/withsay/config.toml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(cfg, user).unwrap();
    }
    if !repo.is_empty() {
        std::fs::write(root.join(".withsay/config.toml"), repo).unwrap();
    }
    let d = Daemon::start_with(&env, &root, &[], vars, Stdio::inherit());
    let mut c = d.client();
    let profile = c.ok("health", json!({}))["profile"]
        .as_str()
        .unwrap()
        .to_string();
    let plan = c.ok("unlearn_plan", plan_req());
    let draft = plan["draft"].as_str().unwrap();
    let unbound = c.call(
        "unlearn_apply",
        json!({"draft": draft, "resume": false, "items": []}),
    );
    let refused = unbound["error"]["code"] == "invalid_state";
    if !refused {
        // Applied without a digest, so there is no second apply to try.
        assert_eq!(unbound["result"]["mode"], json!("local"), "{unbound}");
        return (profile, false, false);
    }
    let bound = c.call(
        "unlearn_apply",
        json!({"draft": draft, "resume": false, "items": [],
               "expected_plan_sha256": plan["plan_sha256"]}),
    );
    (profile, true, bound["result"]["mode"] == json!("bound"))
}

const STRICT: &str = "profile = \"strict\"\n";
const STANDARD: &str = "profile = \"standard\"\n";

#[test]
fn standard_is_the_default_and_applies_without_a_digest() {
    assert_eq!(run("", "", &[]), ("standard".into(), false, false));
    assert_eq!(run(STANDARD, "", &[]), ("standard".into(), false, false));
}

#[test]
fn strict_from_the_user_config_the_environment_or_the_repository_requires_the_digest() {
    let strict = ("strict".to_string(), true, true);
    assert_eq!(run(STRICT, "", &[]), strict);
    assert_eq!(run("", "", &[("WITHSAY_PROFILE", "strict")]), strict);
    assert_eq!(run("", STRICT, &[]), strict);
}

#[test]
fn a_repository_never_lowers_strict_but_the_environment_may_set_either_value() {
    let strict = ("strict".to_string(), true, true);
    assert_eq!(run(STRICT, STANDARD, &[]), strict);
    assert_eq!(
        run(STRICT, "", &[("WITHSAY_PROFILE", "standard")]),
        ("standard".into(), false, false)
    );
}

#[test]
fn the_explicit_key_alone_leaves_the_profile_at_standard() {
    assert_eq!(
        run("[policy.unlearn]\nrequire_plan_digest = true\n", "", &[]),
        ("standard".into(), true, true)
    );
}
