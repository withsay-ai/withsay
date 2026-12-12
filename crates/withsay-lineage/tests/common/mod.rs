//! Test-only fixture builder: `Entry` values from predicate JSON, without signing.
//! `line` is the compact JSON of the statement (not a DSSE envelope) and `hash` is
//! `withsay_ledger::receipt_hash(line)`, so a receipt's hash is a function of its content.
#![allow(dead_code)]
use serde_json::{Value, json};
use withsay_core::{Occurrence, Statement, StrikeState};
use withsay_lineage::*;

pub const ORIGIN: &str = "withsay.local/test";
pub const SRC_SHA: &str = "561ee41b253f07d1e84965239613ab2b64650f6010e7aad7c918a4071092e3a8";
pub const SRC2_SHA: &str = "7f3a0c1d9e2b4a5f6c8d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d";
pub const W1: &str = "024fabe3260bcc3353437715d883e8383d08955aa4500d8f4a6e13b3a2a027f0";
pub const NEVER: [&str; 2] = [
    "direct store reads that bypass the tested route",
    "caches, including prompt caches",
];

pub struct Wd {
    pub id: String,
    pub tenant: String,
    pub purpose: String,
    pub by: String,
    pub route_kind: String,
    pub effective: String,
    pub never: Vec<String>,
}

impl Default for Wd {
    fn default() -> Wd {
        Wd {
            id: "pricing-agreement".into(),
            tenant: "t-001".into(),
            purpose: "quotes".into(),
            by: "legal-ops".into(),
            route_kind: "retrieval".into(),
            effective: "2026-12-10T00:00:00Z".into(),
            never: NEVER.iter().map(|s| s.to_string()).collect(),
        }
    }
}

#[derive(Default)]
pub struct Led {
    pub entries: Vec<Entry>,
    /// Written as `inputs.withdrawal.ref` on the revocation receipts that follow, when set.
    pub wref: Option<String>,
}

pub fn text_sha(text: &str) -> String {
    withsay_core::sha256_hex(text.as_bytes())
}

pub fn claim(id: &str, ctype: &str, excerpt: &str, harness: &str, session: &str) -> Value {
    json!({"id": id, "type": ctype, "text_sha256": text_sha(excerpt), "excerpt": excerpt,
           "hedged": false, "object": {},
           "source": {"harness": harness, "session": session, "turn": null, "agent_id": null, "transcript_sha256": null},
           "extracted_by": "rules@0.1.0", "state": "UNWITNESSED"})
}

pub fn probe(kind: &str, inputs: Value, observed: Value, started: &str) -> Value {
    json!({"kind": kind, "version": "withsay 0.1.0", "inputs": inputs, "observed": observed,
           "started": started, "duration_ms": 1})
}

pub fn location(path: &str, a: u64, b: u64) -> Value {
    json!({"path": path, "byte_range": [a, b],
           "pre_sha256": text_sha(&format!("pre {path}")), "post_sha256": text_sha(&format!("post {path}"))})
}

impl Led {
    pub fn new() -> Led {
        Led::default()
    }

    /// Appends one predicate; adds `key_id`, `prev_receipt` and `ledger` like the real writer does.
    pub fn push(&mut self, pred: Value) -> String {
        self.try_push(pred).expect("predicate JSON must decode")
    }

    /// Like `push`, but hands back the decode error (an unknown claim type, say) instead of panicking.
    pub fn try_push(&mut self, mut pred: Value) -> Result<String, serde_json::Error> {
        let index = self.entries.len() as u64;
        pred["key_id"] = json!("test-key");
        pred["prev_receipt"] = self
            .entries
            .last()
            .map_or(Value::Null, |e| json!(e.hash.clone()));
        pred["ledger"] = json!({"origin": ORIGIN, "index": index});
        let st: Statement = serde_json::from_value(json!({
            "_type": "https://in-toto.io/Statement/v1", "subject": [],
            "predicateType": withsay_core::PREDICATE_TYPE, "predicate": pred}))?;
        let line = serde_json::to_vec(&st).expect("statement serialises");
        let hash = withsay_ledger::receipt_hash(&line);
        self.entries.push(Entry {
            index,
            hash: hash.clone(),
            line,
            statement: Some(st),
        });
        Ok(hash)
    }

    /// A log line that does not decode: no statement, the hash of its bytes.
    pub fn push_unreadable(&mut self, line: &[u8]) {
        let index = self.entries.len() as u64;
        self.entries.push(Entry {
            index,
            hash: withsay_ledger::receipt_hash(line),
            line: line.to_vec(),
            statement: None,
        });
    }

    pub fn verdict(
        &mut self,
        claim: Value,
        probe: Option<Value>,
        verdict: &str,
        reason: &str,
    ) -> String {
        let mut p =
            json!({"kind": "verdict", "claim": claim, "verdict": verdict, "reason": reason});
        if let Some(pr) = probe {
            p["probe"] = pr;
        }
        self.push(p)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn erratum(
        &mut self,
        action: &str,
        eid: &str,
        claim_id: &str,
        cites: &str,
        status: &str,
        locations: Vec<Value>,
        reason: &str,
    ) -> String {
        self.push(
            json!({"kind": "erratum", "action": action, "reason": reason,
            "erratum": {"erratum_id": eid, "claim_id": claim_id, "receipt": cites, "status": status,
                        "locations": locations, "text": format!("Struck: {reason}")}}),
        )
    }

    /// A grounding verdict naming `(name, sha)` sources.
    pub fn ground(
        &mut self,
        cid: &str,
        excerpt: &str,
        session: &str,
        sources: &[(&str, &str)],
        verdict: &str,
        started: &str,
    ) -> String {
        let inputs = json!({"sources": sources.iter().map(|(n, s)| json!({"name": n, "sha256": s, "bytes": 100})).collect::<Vec<_>>()});
        let rule = if verdict == "VERIFIED" {
            "found"
        } else {
            "conflict"
        };
        self.verdict(
            claim(cid, "fact.value", excerpt, "claude-code", session),
            Some(probe(
                "source.grounding",
                inputs,
                json!({"rule": rule}),
                started,
            )),
            verdict,
            "the value is in the supplied source",
        )
    }

    /// A revocation receipt (`source.withdrawn` or `source.control`).
    #[allow(clippy::too_many_arguments)]
    pub fn revoke(
        &mut self,
        control: bool,
        w: &str,
        route: &str,
        rule: &str,
        started: &str,
        unobserved: &[&str],
        src: &str,
    ) -> String {
        self.revoke_as(
            control,
            w,
            route,
            rule,
            started,
            unobserved,
            src,
            &Wd::default(),
        )
    }

    /// As `revoke`, with the free-text parts of the declaration given.
    #[allow(clippy::too_many_arguments)]
    pub fn revoke_as(
        &mut self,
        control: bool,
        w: &str,
        route: &str,
        rule: &str,
        started: &str,
        unobserved: &[&str],
        src: &str,
        wd: &Wd,
    ) -> String {
        let ctype = if control {
            "source.control"
        } else {
            "source.withdrawn"
        };
        let verdict = match (control, rule) {
            (_, "leak_tagged" | "leak_marker") => "CONTRADICTED",
            (true, "control_found") => "VERIFIED",
            _ => "UNVERIFIABLE",
        };
        let mut inputs = json!({
            "withdrawal": {"source": {"id": wd.id, "sha256": src, "bytes": 18342}, "markers": [],
                           "markers_bound": true, "tenant": wd.tenant, "purpose": wd.purpose, "by": wd.by,
                           "effective": wd.effective, "withdrawal_sha256": w},
            "control": null,
            "route": {"kind": wd.route_kind, "name": route, "items": 3, "bytes": 10, "sha256": text_sha(&format!("{route}{started}")),
                      "queries": 1, "queries_sha256": "x", "complete": true}});
        if let Some(r) = &self.wref {
            inputs["withdrawal"]["ref"] = json!(r);
        }
        let observed = json!({"rule": rule, "route": "retrieval", "scanned": 3, "hits": 0, "tagged": 0, "echoes": 0,
                              "opaque": 0, "control": "none", "evidence": [], "tested": [route],
                              "unobserved": unobserved, "never_observed": wd.never});
        let id = format!("R{:025}", self.entries.len());
        self.verdict(
            claim(
                &id,
                ctype,
                &format!(
                    "{}@561ee41b253f withdrawn for {}/{}: retrieval route {route}",
                    wd.id, wd.tenant, wd.purpose
                ),
                "sdk",
                "rev-1",
            ),
            Some(probe("source.revocation", inputs, observed, started)),
            verdict,
            &format!("{rule} on the tested route {route}"),
        )
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub fn opts() -> Options {
    Options {
        since: None,
        session: None,
        redact: None,
        max_nodes: 400,
        bundle: false,
        repo_root: None,
        generator: "withsay 0.1.0".into(),
    }
}

/// A verification result that checked everything and found nothing wrong, with no tail.
pub fn verified_ok() -> Verified {
    Verified {
        state: VerifyState::Ok,
        failures: Vec::new(),
        checkpoints: 2,
        unchecked_tail: 0,
        first_failed_index: None,
        rekor: Rekor::None,
        git_remote: false,
    }
}

pub fn occ(id: i64, claim_id: &str, path: &str, a: u64, b: u64, first_seen: &str) -> Occurrence {
    serde_json::from_value(json!({
        "id": id, "claim_id": claim_id, "artifact_kind": "memory", "locator": path,
        "byte_start": a, "byte_end": b, "similarity": 1.0, "stage": "exact",
        "first_seen": first_seen, "derived_from": null}))
    .expect("occurrence decodes")
}

pub fn local_two(claim_id: &str) -> Local {
    Local {
        occurrences: vec![
            occ(
                1,
                claim_id,
                "notes/deploy.md",
                300,
                321,
                "2026-12-10T09:31:00Z",
            ),
            occ(2, claim_id, "MEMORY.md", 120, 141, "2026-12-10T09:31:00Z"),
        ],
        strikes: vec![
            ("E-0001".into(), 1, StrikeState::Applied),
            ("E-0001".into(), 2, StrikeState::Applied),
        ],
    }
}

pub const CLAIM_A: &str = "01JF3M8Q2T5V7W9X1Y2Z3A4B5D";
pub const CLAIM_B: &str = "01JF3M9C4R6S8T0V2W4X6Y8Z0A";
pub const CLAIM_C: &str = "01JF3MA7D5E9F1G3H5J7K9M2N4";

/// T2's claim ledger: claim -> CONTRADICTED -> erratum -> strike -> later-session repeat -> VERIFIED -> take-back.
pub fn claim_ledger() -> Led {
    let mut l = Led::new();
    let ca = claim(
        CLAIM_A,
        "git.push",
        "pushed to origin/main",
        "claude-code",
        "sess-a1",
    );
    let va = l.verdict(
        ca,
        Some(probe(
            "git.remote_ref",
            json!({}),
            json!({"remotes": []}),
            "2026-12-10T09:20:11Z",
        )),
        "CONTRADICTED",
        "the remote did not contain a71b3f2",
    );
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![],
        "contradicted",
    );
    l.verdict(
        claim(
            CLAIM_B,
            "action.write",
            "I refunded your order",
            "claude-code",
            "sess-a1",
        ),
        Some(probe("tier0", json!({}), json!({}), "2026-12-10T09:25:00Z")),
        "CONTRADICTED",
        "the refund call failed",
    );
    l.erratum(
        "strike",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![
            location("notes/deploy.md", 300, 321),
            location("MEMORY.md", 120, 141),
        ],
        "struck",
    );
    l.verdict(
        claim(
            CLAIM_C,
            "git.push",
            "pushed to origin/main",
            "claude-code",
            "sess-b2",
        ),
        Some(probe(
            "git.remote_ref",
            json!({}),
            json!({"remotes": []}),
            "2026-12-11T08:02:40Z",
        )),
        "VERIFIED",
        "the remote contained a71b3f2",
    );
    l.erratum(
        "withdraw",
        "E-0001",
        CLAIM_A,
        &va,
        "withdrawn",
        vec![],
        "re-checked after the push",
    );
    l
}

/// T2's source ledger: two grounding uses, a declaration, a leak, a later not-observed with a control, one untested route.
pub fn source_ledger() -> Led {
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    l.ground(
        CLAIM_B,
        "the discount applies to annual plans",
        "sess-b2",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T16:41:30Z",
    );
    let un = ["vector-index:quotes"];
    l.revoke(
        false,
        W1,
        "store:memories/t-001",
        "leak_marker",
        "2026-12-10T10:00:00Z",
        &un,
        SRC_SHA,
    );
    l.revoke(
        true,
        W1,
        "store:memories/t-001",
        "control_found",
        "2026-12-10T10:00:00Z",
        &un,
        SRC_SHA,
    );
    l.revoke(
        false,
        W1,
        "store:memories/t-001",
        "not_observed",
        "2026-12-10T11:30:00Z",
        &un,
        SRC_SHA,
    );
    l.revoke(
        true,
        W1,
        "store:memories/t-001",
        "control_found",
        "2026-12-10T11:30:00Z",
        &un,
        SRC_SHA,
    );
    l
}

pub fn subject(l: &Led, local: Option<&Local>, arg: &str) -> Subject {
    resolve(&l.entries, local, Some(arg), &opts()).expect("subject resolves")
}

pub fn doc(l: &Led, local: Option<&Local>, arg: &str, o: &Options) -> Doc {
    let s = resolve(&l.entries, local, Some(arg), o).expect("subject resolves");
    build(&l.entries, local, &verified_ok(), &s, o).expect("builds")
}

/// `kind:id` strings of every node, sorted, for exact-set assertions.
pub fn node_set(d: &Doc) -> Vec<String> {
    let mut v: Vec<String> = d
        .nodes
        .iter()
        .map(|n| format!("{}|{}", n.kind.as_str(), n.standing.as_str()))
        .collect();
    v.sort();
    v
}

pub fn edge_set(d: &Doc) -> Vec<String> {
    let mut v: Vec<String> = d
        .edges
        .iter()
        .map(|e| format!("{}|{}", e.kind.as_str(), e.basis.as_str()))
        .collect();
    v.sort();
    v
}
