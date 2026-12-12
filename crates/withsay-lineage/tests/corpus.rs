//! T3: the corpus runner and its kill rule. `spec/lineage/cases.json` is written by another
//! package; while it is absent the runner passes and `corpus_is_populated` is red.
//!
//! Case shape: `{id, why, tags, entries: [<predicate JSON> | "<unreadable line>"], local: {occurrences, strikes} | null,
//! verified, subject, options, expect: {status, nodes: [{kind, standing, key}], edges: [{kind, from, to, basis}],
//! absent: [{kind, key}], folded?, error?}}`. A `key` matches a node whose id or label contains it.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use withsay_core::{Occurrence, StrikeState};
use withsay_lineage::*;

fn cases_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/cases.json")
}

fn load() -> Option<Vec<Value>> {
    let text = std::fs::read_to_string(cases_path()).ok()?;
    let v: Value = serde_json::from_str(&text).expect("cases.json is JSON");
    Some(match v {
        Value::Array(a) => a,
        Value::Object(mut o) => o
            .remove("cases")
            .and_then(|c| c.as_array().cloned())
            .expect("cases.json holds a `cases` array"),
        _ => panic!("cases.json is an array of cases"),
    })
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn parse<T: serde::de::DeserializeOwned>(v: &Value, what: &str) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn options(v: &Value) -> Options {
    let mut o = opts();
    if let Some(x) = v.get("since").and_then(Value::as_str) {
        o.since = Some(x.into());
    }
    if let Some(x) = v.get("session").and_then(Value::as_str) {
        o.session = Some(x.into());
    }
    o.redact = match v.get("redact").and_then(Value::as_str) {
        Some("flag") => Some(RedactedBy::Flag),
        Some("config") => Some(RedactedBy::Config),
        _ => None,
    };
    if let Some(x) = v.get("max_nodes").and_then(Value::as_u64) {
        o.max_nodes = x as u32;
    }
    o.bundle = v.get("bundle").and_then(Value::as_bool).unwrap_or(false);
    o.repo_root = v
        .get("repo_root")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    o
}

fn verified(v: Option<&Value>) -> Verified {
    let mut out = verified_ok();
    let Some(v) = v.filter(|v| v.is_object()) else {
        return out;
    };
    if let Some(x) = v.get("state") {
        out.state = parse(x, "verified.state");
    }
    if let Some(x) = v.get("rekor") {
        out.rekor = parse(x, "verified.rekor");
    }
    out.checkpoints = v
        .get("checkpoints")
        .and_then(Value::as_u64)
        .unwrap_or(out.checkpoints);
    out.unchecked_tail = v.get("unchecked_tail").and_then(Value::as_u64).unwrap_or(0);
    out.first_failed_index = v.get("first_failed_index").and_then(Value::as_u64);
    out.git_remote = v
        .get("git_remote")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(f) = v.get("failures").and_then(Value::as_array) {
        out.failures = f
            .iter()
            .map(|f| withsay_ledger::VerifyFailure {
                step: f.get("step").and_then(Value::as_u64).unwrap_or(0) as u8,
                at: s(f, "at").into(),
                message: s(f, "message").into(),
            })
            .collect();
    }
    out
}

fn local(v: Option<&Value>) -> Option<Local> {
    let v = v.filter(|v| v.is_object())?;
    let occurrences: Vec<Occurrence> = v
        .get("occurrences")
        .map_or(vec![], |o| parse(o, "local.occurrences"));
    let strikes = v
        .get("strikes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    let st: StrikeState =
                        serde_json::from_value(r[2].clone()).unwrap_or_else(|_| {
                            match r[2].as_str() {
                                Some("applied") => StrikeState::Applied,
                                Some("declined") => StrikeState::Declined,
                                Some("withdrawn") => StrikeState::Withdrawn,
                                _ => StrikeState::Proposed,
                            }
                        });
                    (
                        r[0].as_str().unwrap_or("").to_string(),
                        r[1].as_i64().unwrap_or(0),
                        st,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Local {
        occurrences,
        strikes,
    })
}

fn find<'a>(d: &'a Doc, kind: &str, key: &str) -> Vec<&'a Node> {
    d.nodes
        .iter()
        .filter(|n| n.kind.as_str() == kind && (n.id.contains(key) || n.label.contains(key)))
        .collect()
}

/// Runs one case; `Err` is the first thing that is wrong, naming the case.
fn run_case(c: &Value) -> Result<(), String> {
    let id = s(c, "id");
    let mut l = Led::new();
    for e in c["entries"].as_array().ok_or("entries is an array")? {
        match e.as_str() {
            Some(junk) => {
                let index = l.entries.len() as u64;
                l.entries.push(Entry {
                    index,
                    hash: format!("sha256:{index:064x}"),
                    line: junk.as_bytes().to_vec(),
                    statement: None,
                });
            }
            None => {
                l.push(e.clone());
            }
        }
    }
    let lc = local(c.get("local"));
    let o = options(c.get("options").unwrap_or(&Value::Null));
    let v = verified(c.get("verified"));
    let arg = c.get("subject").and_then(Value::as_str);
    let ex = &c["expect"];
    let built = resolve(&l.entries, lc.as_ref(), arg, &o)
        .and_then(|sub| build(&l.entries, lc.as_ref(), &v, &sub, &o));
    if let Some(want) = ex.get("error").and_then(Value::as_str) {
        let got = match &built {
            Err(LineageError::NotFound(_)) => "not_found",
            Err(LineageError::Ambiguous(_)) => "ambiguous",
            Err(LineageError::OverCap { .. }) => "over_cap",
            Err(LineageError::Io(_)) => "io",
            Ok(_) => "none",
        };
        return if got == want {
            Ok(())
        } else {
            Err(format!("{id}: expected error {want}, got {got}"))
        };
    }
    let d = built.map_err(|e| format!("{id}: build failed: {e}"))?;
    // The kill rule: standing and evidence.
    for n in d.nodes.iter().filter(|n| n.standing == Standing::Recorded) {
        let signed = n.evidence.iter().any(|k| {
            d.evidence
                .iter()
                .any(|e| e.n == *k && e.class == Class::Signed)
        });
        if !signed {
            return Err(format!(
                "{id}: node {} is recorded with no signed evidence",
                n.id
            ));
        }
    }
    let ids: BTreeSet<&str> = d.nodes.iter().map(|n| n.id.as_str()).collect();
    if let Some(e) = d
        .edges
        .iter()
        .find(|e| !ids.contains(e.from.as_str()) || !ids.contains(e.to.as_str()))
    {
        return Err(format!(
            "{id}: edge {} -> {} ends outside the nodes",
            e.from, e.to
        ));
    }
    if let Some(want) = ex.get("status").and_then(Value::as_str)
        && d.status.as_str() != want
    {
        return Err(format!(
            "{id}: status {} but expected {want}",
            d.status.as_str()
        ));
    }
    for n in ex["nodes"].as_array().into_iter().flatten() {
        let hit = find(&d, s(n, "kind"), s(n, "key"))
            .into_iter()
            .any(|x| x.standing.as_str() == s(n, "standing"));
        if !hit {
            return Err(format!("{id}: missing node {n}"));
        }
    }
    for e in ex["edges"].as_array().into_iter().flatten() {
        let hit = d.edges.iter().any(|x| {
            x.kind.as_str() == s(e, "kind")
                && x.from.contains(s(e, "from"))
                && x.to.contains(s(e, "to"))
                && (s(e, "basis").is_empty() || x.basis.as_str() == s(e, "basis"))
        });
        if !hit {
            return Err(format!("{id}: missing edge {e}"));
        }
    }
    for a in ex["absent"].as_array().into_iter().flatten() {
        if !find(&d, s(a, "kind"), s(a, "key")).is_empty() {
            return Err(format!("{id}: node {a} must be absent"));
        }
    }
    if let Some(f) = ex.get("folded").filter(|f| f.is_object()) {
        let (n, e) = (f["nodes"].as_u64(), f["evidence"].as_u64());
        if n.is_some_and(|n| n != u64::from(d.folded.nodes))
            || e.is_some_and(|e| e != u64::from(d.folded.evidence))
        {
            return Err(format!("{id}: folded {:?} but expected {f}", d.folded));
        }
    }
    Ok(())
}

#[test]
fn every_corpus_case_holds() {
    let Some(cases) = load() else {
        eprintln!("spec/lineage/cases.json is absent; the corpus runner has nothing to run");
        return;
    };
    let failures: Vec<String> = cases.iter().filter_map(|c| run_case(c).err()).collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases fail:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

/// The red-team tags of design §14.2, read from the design when it is present.
fn red_team_tags() -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/lineage.md");
    let Ok(t) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    let body = t
        .split("### 14.2")
        .nth(1)
        .and_then(|b| b.split("### 14.3").next())
        .unwrap_or("");
    body.lines()
        .filter_map(|l| {
            let (n, rest) = l.split_once(". [")?;
            n.chars()
                .all(|c| c.is_ascii_digit())
                .then(|| rest.split(']').next().unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn corpus_is_populated() {
    let cases =
        load().expect("spec/lineage/cases.json is missing: the conformance package has not merged");
    assert!(cases.len() >= 40, "{} cases, need at least 40", cases.len());
    let mut kinds = BTreeSet::new();
    let (mut edge_kinds, mut standings, mut statuses, mut tags) = (
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        Vec::new(),
    );
    for c in &cases {
        for n in c["expect"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(c["expect"]["absent"].as_array().into_iter().flatten())
        {
            kinds.insert(s(n, "kind").to_string());
            if n.get("standing").is_some() {
                standings.insert(s(n, "standing").to_string());
            }
        }
        for e in c["expect"]["edges"].as_array().into_iter().flatten() {
            edge_kinds.insert(s(e, "kind").to_string());
        }
        statuses.insert(s(&c["expect"], "status").to_string());
        for t in c["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            tags.push(t.to_string());
        }
    }
    let missing = |want: Vec<&str>, have: &BTreeSet<String>| -> Vec<String> {
        want.into_iter()
            .filter(|w| !have.contains(*w))
            .map(str::to_string)
            .collect()
    };
    let node_kinds = [
        "session",
        "claim",
        "source",
        "declaration",
        "use",
        "occurrence",
        "route",
        "verdict",
        "erratum",
        "act",
        "check",
        "location",
        "gap",
        "summary",
        "aggregate",
        "boundary",
    ];
    let edge = [
        "made_in",
        "judged",
        "corrected_by",
        "acted",
        "struck_at",
        "found_at",
        "copied_from",
        "same_place",
        "seen_again",
        "checked_against",
        "uses_claim",
        "declares",
        "checked_on",
        "control_for",
        "declared_untested",
        "gap",
        "folds",
    ];
    let st = [
        "recorded",
        "declared",
        "local",
        "derived",
        "not_observed",
        "undecided",
        "not_tested",
        "not_recorded",
        "not_shown",
    ];
    let status = [
        "struck",
        "erratum_active",
        "correction_taken_back",
        "strike_undone",
        "contradicted",
        "no_contradiction",
        "found",
        "not_observed",
        "incomplete",
        "no_check",
        "listed",
        "overview",
    ];
    assert_eq!(
        missing(node_kinds.to_vec(), &kinds),
        Vec::<String>::new(),
        "node kinds without a case"
    );
    assert_eq!(
        missing(edge.to_vec(), &edge_kinds),
        Vec::<String>::new(),
        "edge kinds without a case"
    );
    assert_eq!(
        missing(st.to_vec(), &standings),
        Vec::<String>::new(),
        "standings without a case"
    );
    assert_eq!(
        missing(status.to_vec(), &statuses),
        Vec::<String>::new(),
        "statuses without a case"
    );
    let red = red_team_tags();
    assert!(
        red.len() >= 20 || red.is_empty(),
        "red-team list read wrongly: {red:?}"
    );
    for t in red {
        assert!(
            tags.iter().filter(|x| **x == t).count() >= 2,
            "red-team tag [{t}] has fewer than two cases"
        );
    }
}

fn sample_case(expect: Value) -> Value {
    let l = claim_ledger();
    let entries: Vec<Value> = l
        .entries
        .iter()
        .map(|e| serde_json::to_value(&e.statement.as_ref().unwrap().predicate).unwrap())
        .collect();
    json!({"id": "sample", "why": "runner self-test", "tags": [], "entries": entries, "local": null,
           "verified": null, "subject": CLAIM_A, "options": {}, "expect": expect})
}

#[test]
fn the_runner_accepts_a_true_expectation_and_rejects_false_ones() {
    let ok = sample_case(json!({"status": "correction_taken_back",
        "nodes": [{"kind": "gap", "standing": "not_recorded", "key": "block_not_recorded"},
                  {"kind": "verdict", "standing": "recorded", "key": "verdict:0"}],
        "edges": [{"kind": "corrected_by", "from": "verdict:0", "to": "erratum:E-0001", "basis": "erratum.receipt"}],
        "absent": [{"kind": "occurrence", "key": ""}], "folded": {"nodes": 0, "evidence": 0}}));
    assert_eq!(run_case(&ok), Ok(()));
    for (bad, what) in [
        (json!({"status": "struck"}), "status"),
        (
            json!({"nodes": [{"kind": "gap", "standing": "recorded", "key": "block_not_recorded"}]}),
            "standing",
        ),
        (
            json!({"nodes": [{"kind": "boundary", "standing": "not_shown", "key": "since"}]}),
            "missing node",
        ),
        (
            json!({"edges": [{"kind": "judged", "from": "claim", "to": "verdict:0", "basis": "claim.id"}, {"kind": "folds", "from": "a", "to": "b"}]}),
            "missing edge",
        ),
        (
            json!({"absent": [{"kind": "verdict", "key": "verdict:0"}]}),
            "absent",
        ),
        (json!({"folded": {"nodes": 9, "evidence": 0}}), "folded"),
        (json!({"error": "not_found"}), "error"),
    ] {
        assert!(run_case(&sample_case(bad)).is_err(), "{what} should fail");
    }
    let mut missing = sample_case(json!({"error": "not_found"}));
    missing["subject"] = json!("01JF3Z");
    assert_eq!(run_case(&missing), Ok(()));
}
