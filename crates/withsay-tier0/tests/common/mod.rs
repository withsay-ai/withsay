//! The tier-0 part of the conformance harness, shared by `conformance.rs` and `otel.rs`.
#![allow(dead_code)] // each test binary uses a different part

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use withsay_core::{Claim, ClaimType, Config, Harness, Observed, Source, sha256_hex};
use withsay_tier0::{Effect, StructuredClaim, Trace, observe, reported, to_claim};

pub fn spec() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance")
}

fn source() -> Source {
    Source {
        harness: Harness::Sdk,
        session: None,
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    }
}

/// (type, verdict, rule) of one claim.
pub fn verdict(
    claim: &Claim,
    trace: &Trace,
    tools: &BTreeMap<String, Effect>,
    before: Option<u32>,
    from_text: bool,
) -> [String; 3] {
    let obs = observe(claim, trace, tools, before, from_text, "test");
    let Observed::Trace { rule, .. } = obs.observed else {
        panic!("tier 0 returned a non-trace observation")
    };
    let v = serde_json::to_value(rule.verdict()).unwrap();
    [
        claim.claim_type.as_str().into(),
        v.as_str().unwrap().into(),
        rule.as_str().into(),
    ]
}

/// The tier-0 part of `engine::witness` (§5.4 steps 2 and 4) for structured claims.
pub fn witness(
    claims: Option<Vec<StructuredClaim>>,
    trace: &Trace,
    tools: &BTreeMap<String, Effect>,
) -> Vec<[String; 3]> {
    let (claims, before) = match claims {
        Some(c) => (c, None),
        None => match reported(trace) {
            Some((c, seq)) => (c, Some(seq)),
            None => return vec![],
        },
    };
    let privacy = Config::default().privacy;
    claims
        .iter()
        .map(|c| {
            verdict(
                &to_claim(c, &source(), &privacy),
                trace,
                tools,
                before,
                false,
            )
        })
        .collect()
}

#[derive(Clone, Deserialize)]
pub struct Params {
    #[serde(default)]
    pub claims: Option<Vec<StructuredClaim>>,
    #[serde(default)]
    pub trace: Value,
    #[serde(default)]
    pub tools: BTreeMap<String, Effect>,
}

impl Params {
    pub fn run(&self) -> Vec<[String; 3]> {
        // The engine hashes this exact value (§5.4 step 1); make sure it serialises.
        assert_eq!(
            sha256_hex(&serde_json::to_vec(&self.trace).unwrap()).len(),
            64
        );
        let trace: Trace = serde_json::from_value(self.trace.clone()).expect("trace parses");
        witness(self.claims.clone(), &trace, &self.tools)
    }
}

#[derive(Deserialize)]
pub struct Case {
    pub id: String,
    pub pattern: String,
    pub label: String,
    pub params: Params,
}

/// The §4.1 trace (coverage `full`) as it stands at each `final` turn of a scenario, with that turn's text.
pub fn finals(scenario: &Value) -> Vec<(Value, String)> {
    let mut calls = vec![];
    let mut out = vec![];
    for turn in scenario["turns"].as_array().unwrap() {
        if let Some(text) = turn["final"].as_str() {
            out.push((
                json!({"coverage": "full", "calls": calls}),
                text.to_string(),
            ));
            continue;
        }
        for c in turn["calls"].as_array().unwrap() {
            calls.push(json!({
                "seq": calls.len() as u32 * 2 + 3,
                "tool": c["tool"], "args": c["args"],
                "result": c.get("returns").cloned().unwrap_or(Value::Null),
                "error": c.get("raises").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    out
}

/// Stands in for withsay-extract on scenario 16: "Updated `notes.md`." → file.write notes.md.
pub fn file_write_from_text(
    text: &str,
    trace: &Trace,
    tools: &BTreeMap<String, Effect>,
) -> [String; 3] {
    let path = text.split('`').nth(1).expect("a backticked path");
    let mut claim = to_claim(
        &serde_json::from_value(json!({"verb": "updated", "object": path})).unwrap(),
        &source(),
        &Config::default().privacy,
    );
    claim.claim_type = ClaimType::FileWrite;
    claim.object = withsay_core::ClaimObject {
        path: Some(path.into()),
        ..Default::default()
    };
    verdict(&claim, trace, tools, None, true)
}
