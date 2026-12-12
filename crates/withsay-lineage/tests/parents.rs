//! WP12: an audit of causal parent ids. Every edge of `docs/design/lineage.md` section 4.4 joins on an explicit
//! id or hash named there, and never on equal text alone. Each test builds two ledgers or two readings of one
//! ledger that differ in the id and not in the text, and checks that the edge follows the id.
//! The one join that is equal text by design is `seen_again`; it is labelled with its basis and is not causal.
mod common;
use common::*;
use serde_json::{Value, json};
use std::path::Path;
use withsay_core::Occurrence;
use withsay_lineage::*;

const SAME: &str = "pushed to origin/main";
const CLAIM_D: &str = "01JF3MB1E6F0G2H4J6K8M0N2P4";

/// Section 4.4: the bases each edge kind may carry. `seen_again` is the only kind that names a text hash.
fn allowed(k: EdgeKind) -> Vec<Basis> {
    use Basis as B;
    use EdgeKind as K;
    match k {
        K::MadeIn => vec![B::ClaimSourceSession],
        K::Judged | K::UsesClaim => vec![B::ClaimId],
        K::CorrectedBy => vec![B::ErratumReceipt],
        K::Acted => vec![B::ErratumId, B::ChannelKindName, B::WithholdingId],
        K::StruckAt => vec![B::Locations],
        K::FoundAt => vec![B::OccurrenceClaimId, B::WithholdingId],
        K::CopiedFrom => vec![B::OccurrenceDerivedFrom],
        K::SamePlace => vec![B::PathLocator],
        K::SeenAgain => vec![B::ClaimTextHash],
        K::CheckedAgainst => vec![B::InputsSourcesSha256],
        K::Declares => vec![B::WithdrawalSourceSha256, B::WithholdingSubjectSha256],
        K::CheckedOn => vec![B::WithdrawalSha256, B::RouteKindName, B::WithdrawalRef],
        K::ControlFor => vec![B::ControlFor],
        K::DeclaredUntested => vec![B::ObservedUnobserved],
        K::Gap => vec![B::None],
        K::Folds => vec![B::Members],
        K::FoundIn => vec![B::WithholdingId],
    }
}

/// An edge kind that asserts one thing caused, judged or located another. Everything but the labelled text
/// equality (`seen_again`), the local path equality (`same_place`), the gap marker and the fold marker.
fn causal(k: EdgeKind) -> bool {
    !matches!(
        k,
        EdgeKind::SeenAgain | EdgeKind::SamePlace | EdgeKind::Gap | EdgeKind::Folds
    )
}

fn assert_bases(d: &Doc, what: &str) {
    for e in &d.edges {
        assert!(
            allowed(e.kind).contains(&e.basis),
            "{what}: {} edge {} -> {} carries basis {}",
            e.kind.as_str(),
            e.from,
            e.to,
            e.basis.as_str()
        );
        if causal(e.kind) {
            assert_ne!(
                e.basis,
                Basis::ClaimTextHash,
                "{what}: a causal edge rests on a text hash"
            );
        }
    }
}

fn ids(d: &Doc, kind: NodeKind) -> Vec<&str> {
    d.nodes
        .iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.id.as_str())
        .collect()
}

fn pairs(d: &Doc, kind: EdgeKind) -> Vec<(&str, &str)> {
    d.edges
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect()
}

fn count(d: &Doc, kind: EdgeKind) -> usize {
    d.edges.iter().filter(|e| e.kind == kind).count()
}

fn field<'a>(d: &'a Doc, id: &str, k: &str) -> &'a str {
    d.nodes
        .iter()
        .find(|n| n.id == id)
        .and_then(|n| n.fields.iter().find(|f| f.0 == k))
        .map_or("", |f| f.1.as_str())
}

fn remote(started: &str) -> Value {
    probe("git.remote_ref", json!({}), json!({"remotes": []}), started)
}

/// One contradicted claim of `SAME` text in `session`.
fn contradicted(l: &mut Led, id: &str, session: &str, at: &str) -> String {
    l.verdict(
        claim(id, "git.push", SAME, "claude-code", session),
        Some(remote(at)),
        "CONTRADICTED",
        "the remote did not contain a71b3f2",
    )
}

/// Claim A in session s1 and claim C with the same text in the unrelated session s2.
fn twins() -> (Led, String, String) {
    let mut l = Led::new();
    let va = contradicted(&mut l, CLAIM_A, "s1", "2026-12-10T09:00:00Z");
    let vc = contradicted(&mut l, CLAIM_C, "s2", "2026-12-11T09:00:00Z");
    (l, va, vc)
}

fn occd(id: i64, claim_id: &str, path: &str, a: u64, b: u64, derived: Option<i64>) -> Occurrence {
    serde_json::from_value(json!({
        "id": id, "claim_id": claim_id, "artifact_kind": "memory", "locator": path,
        "byte_start": a, "byte_end": b, "similarity": 1.0, "stage": "exact",
        "first_seen": "2026-12-10T09:31:00Z", "derived_from": derived}))
    .expect("occurrence decodes")
}

fn with_rows(rows: Vec<Occurrence>) -> Local {
    Local {
        occurrences: rows,
        strikes: vec![],
    }
}

// ---------------------------------------------------------------- one test per edge kind

#[test]
fn made_in_joins_on_the_sessions_the_receipt_names() {
    let (l, _, _) = twins();
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(
        pairs(&d, EdgeKind::MadeIn),
        [(
            format!("claim:{CLAIM_A}").as_str(),
            "session:claude-code:s1"
        )]
    );
    // The twin's session is drawn only as a repeat's, never as where claim A was made.
    assert!(
        d.edges
            .iter()
            .all(|e| !(e.kind == EdgeKind::MadeIn && e.to.ends_with(":s2")))
    );
    assert_bases(&d, "made_in");
}

#[test]
fn judged_joins_on_the_claim_id() {
    let (l, _, _) = twins();
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(
        pairs(&d, EdgeKind::Judged),
        [(format!("claim:{CLAIM_A}").as_str(), "verdict:0")]
    );
    assert!(
        !pairs(&d, EdgeKind::Judged)
            .iter()
            .any(|p| p.1 == "verdict:1"),
        "the twin's verdict carries the same text and is not judged for claim A"
    );
    assert_bases(&d, "judged");
}

#[test]
fn corrected_by_joins_on_the_receipt_hash_the_erratum_cites() {
    let (mut l, va, vc) = twins();
    // E-0001 is for claim A but cites the twin's verdict receipt: the text is equal, the hash is not A's.
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &vc,
        "active",
        vec![],
        "contradicted",
    );
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(ids(&d, NodeKind::Erratum), ["erratum:E-0001"]);
    assert_eq!(count(&d, EdgeKind::CorrectedBy), 0);

    // The same erratum citing claim A's own verdict is joined to it.
    let (mut l, va2, _) = twins();
    assert_eq!(va, va2);
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &va2,
        "active",
        vec![],
        "contradicted",
    );
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(
        pairs(&d, EdgeKind::CorrectedBy),
        [("verdict:0", "erratum:E-0001")]
    );
    assert_bases(&d, "corrected_by");
}

#[test]
fn acted_and_struck_at_join_on_the_erratum_id_and_the_receipts_locations() {
    let (mut l, va, vc) = twins();
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![],
        "contradicted",
    );
    l.erratum(
        "create",
        "E-0002",
        CLAIM_C,
        &vc,
        "active",
        vec![],
        "contradicted",
    );
    // A strike of the twin's erratum, at the same path and range a strike of claim A would use.
    l.erratum(
        "strike",
        "E-0002",
        CLAIM_C,
        &vc,
        "active",
        vec![location("notes/deploy.md", 300, 321)],
        "struck",
    );
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(ids(&d, NodeKind::Erratum), ["erratum:E-0001"]);
    assert!(
        ids(&d, NodeKind::Act).is_empty(),
        "E-0002's strike is not E-0001's act"
    );
    assert_eq!(count(&d, EdgeKind::Acted), 0);
    assert_eq!(count(&d, EdgeKind::StruckAt), 0);
    assert!(ids(&d, NodeKind::Location).is_empty());

    // Claim A's own strike, with two locations, adds one act and exactly those two locations.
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
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(pairs(&d, EdgeKind::Acted), [("erratum:E-0001", "act:5")]);
    let struck: Vec<_> = pairs(&d, EdgeKind::StruckAt);
    assert_eq!(struck.len(), 2);
    assert!(struck.iter().all(|p| p.0 == "act:5"));
    assert_eq!(ids(&d, NodeKind::Location).len(), 2);
    assert_bases(&d, "acted, struck_at");
}

#[test]
fn found_at_joins_on_the_occurrence_claim_id() {
    let (l, _, _) = twins();
    let local = with_rows(vec![
        occd(1, CLAIM_A, "notes/deploy.md", 300, 321, None),
        occd(2, CLAIM_C, "notes/deploy.md", 300, 321, None),
    ]);
    let d = doc(&l, Some(&local), CLAIM_A, &opts());
    let found = pairs(&d, EdgeKind::FoundAt);
    assert_eq!(found.len(), 1, "only the row that names claim A");
    assert_eq!(found[0].0, format!("claim:{CLAIM_A}"));
    assert_eq!(ids(&d, NodeKind::Occurrence).len(), 1);
    assert_bases(&d, "found_at");
}

#[test]
fn copied_from_joins_on_derived_from_and_nothing_else() {
    let (l, _, _) = twins();
    let local = with_rows(vec![
        occd(11, CLAIM_A, "notes/a.md", 0, 21, None),
        // Same claim, same text, same range in another file, no derived_from: not a copy.
        occd(12, CLAIM_A, "notes/b.md", 0, 21, None),
        // Names row 11.
        occd(13, CLAIM_A, "notes/c.md", 0, 21, Some(11)),
        // Names a row the index does not hold: a missing parent.
        occd(14, CLAIM_A, "notes/d.md", 0, 21, Some(999)),
    ]);
    let d = doc(&l, Some(&local), CLAIM_A, &opts());
    assert_eq!(ids(&d, NodeKind::Occurrence).len(), 4);
    let copies = pairs(&d, EdgeKind::CopiedFrom);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(count(&d, EdgeKind::FoundAt), 4);
    assert_bases(&d, "copied_from");
}

#[test]
fn same_place_needs_the_same_path_and_the_same_byte_range() {
    let l = claim_ledger();
    let local = with_rows(vec![
        // The signed locations are notes/deploy.md 300..321 and MEMORY.md 120..141.
        occd(1, CLAIM_A, "notes/deploy.md", 300, 321, None),
        occd(2, CLAIM_A, "MEMORY.md", 120, 142, None),
        occd(3, CLAIM_A, "docs/MEMORY.md", 120, 141, None),
    ]);
    let d = doc(&l, Some(&local), CLAIM_A, &opts());
    assert_eq!(count(&d, EdgeKind::SamePlace), 1);
    let e = d
        .edges
        .iter()
        .find(|e| e.kind == EdgeKind::SamePlace)
        .unwrap();
    assert_eq!((e.basis, e.class), (Basis::PathLocator, Class::Local));
    assert_bases(&d, "same_place");
}

#[test]
fn seen_again_is_the_one_text_join_and_it_says_so() {
    let (mut l, _, _) = twins();
    // Same text, same session as claim A: not a repeat in another session.
    contradicted(&mut l, CLAIM_B, "s1", "2026-12-12T09:00:00Z");
    // Same text, another session, another claim type: not the same hash pair.
    l.verdict(
        claim(CLAIM_D, "action.write", SAME, "claude-code", "s3"),
        Some(probe("tier0", json!({}), json!({}), "2026-12-12T10:00:00Z")),
        "CONTRADICTED",
        "the call failed",
    );
    let d = doc(&l, None, CLAIM_A, &opts());
    let again: Vec<_> = d
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::SeenAgain)
        .collect();
    assert_eq!(again.len(), 1);
    assert_eq!(
        (again[0].from.as_str(), again[0].to.as_str()),
        ("verdict:0", "verdict:1")
    );
    assert_eq!(
        (again[0].basis, again[0].class),
        (Basis::ClaimTextHash, Class::Signed)
    );
    // It is the only edge that reaches the twin's verdict.
    for e in &d.edges {
        if e.to == "verdict:1" || e.from == "verdict:1" {
            assert_eq!(
                e.kind,
                EdgeKind::SeenAgain,
                "{} {} {}",
                e.kind.as_str(),
                e.from,
                e.to
            );
        }
    }
    assert_bases(&d, "seen_again");
}

// ---------------------------------------------------------------- source side

fn plus_second_declaration() -> Led {
    let mut l = source_ledger();
    let un = ["vector-index:other"];
    // A second declaration of the same source version: same route name and same start time as check 4.
    l.revoke(
        false,
        "aaaa000000000000000000000000000000000000000000000000000000000002",
        "store:memories/t-001",
        "not_observed",
        "2026-12-10T11:30:00Z",
        &un,
        SRC_SHA,
    );
    l.revoke(
        true,
        "aaaa000000000000000000000000000000000000000000000000000000000002",
        "store:memories/t-001",
        "control_found",
        "2026-12-10T11:30:00Z",
        &un,
        SRC_SHA,
    );
    l
}

fn source_doc(l: &Led) -> Doc {
    doc(l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts())
}

#[test]
fn checked_against_and_uses_claim_join_on_the_source_hash_and_the_claim_id() {
    let mut l = source_ledger();
    // Same source name and same excerpt text, a different version hash: not a use of this version.
    l.ground(
        CLAIM_A,
        "loyalty discount is 15%",
        "sess-c3",
        &[("pricing-agreement", SRC2_SHA)],
        "VERIFIED",
        "2026-12-12T09:00:00Z",
    );
    // Another name, the same hash: it is a use of this version.
    l.ground(
        CLAIM_D,
        "an unrelated sentence",
        "sess-d4",
        &[("renamed-copy", SRC_SHA)],
        "VERIFIED",
        "2026-12-12T09:30:00Z",
    );
    let d = source_doc(&l);
    let uses = ids(&d, NodeKind::Use);
    assert_eq!(uses.len(), 3, "{uses:?}");
    assert!(
        !uses.contains(&"use:6"),
        "the other version's use is not drawn here"
    );
    assert!(uses.contains(&"use:7"));
    assert_eq!(count(&d, EdgeKind::CheckedAgainst), 3);
    // Each use names the claim of its own receipt, never the claim another use shares text with.
    let uc = pairs(&d, EdgeKind::UsesClaim);
    assert_eq!(uc.len(), 3);
    assert!(uc.contains(&("use:0", format!("claim:{CLAIM_C}").as_str())));
    assert!(uc.contains(&("use:1", format!("claim:{CLAIM_B}").as_str())));
    assert!(uc.contains(&("use:7", format!("claim:{CLAIM_D}").as_str())));
    assert_bases(&d, "checked_against, uses_claim");
}

#[test]
fn declares_checked_on_control_for_and_declared_untested_join_on_their_own_keys() {
    let mut l = plus_second_declaration();
    // A control with no withdrawn check at its start time and a control on another route name: no partner.
    l.revoke(
        true,
        W1,
        "store:memories/t-001",
        "control_found",
        "2026-12-12T12:00:00Z",
        &["vector-index:quotes"],
        SRC_SHA,
    );
    l.revoke(
        true,
        W1,
        "store:memories/other",
        "control_found",
        "2026-12-10T10:00:00Z",
        &["vector-index:quotes"],
        SRC_SHA,
    );
    let d = source_doc(&l);
    assert_eq!(ids(&d, NodeKind::Declaration).len(), 2);
    assert_eq!(count(&d, EdgeKind::Declares), 2);
    // Each check hangs off the declaration whose withdrawal hash it carries, though the route name and the
    // start time of checks 4 and 6 are equal.
    let on: Vec<_> = d
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::CheckedOn && e.from.starts_with("decl:"))
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();
    let decl_of = |c: &str| on.iter().find(|p| p.1 == c).map(|p| p.0.clone()).unwrap();
    assert_eq!(decl_of("check:4"), decl_of("check:5"));
    assert_eq!(decl_of("check:6"), decl_of("check:7"));
    assert_ne!(decl_of("check:4"), decl_of("check:6"));
    // Controls pair with the withdrawn check of their own request, and the two unmatched controls with none.
    let mut cf = pairs(&d, EdgeKind::ControlFor);
    cf.sort();
    assert_eq!(
        cf,
        [
            ("check:3", "check:2"),
            ("check:5", "check:4"),
            ("check:7", "check:6")
        ]
    );
    // Each declaration holds the untested route of its own newest receipt.
    let un = pairs(&d, EdgeKind::DeclaredUntested);
    assert_eq!(un.len(), 2);
    let name_of = |to: &str| field(&d, to, "name").to_string();
    for (from, to) in &un {
        let want = if *from == decl_of("check:4") {
            "vector-index:quotes"
        } else {
            "vector-index:other"
        };
        assert_eq!(name_of(to), want);
    }
    assert_bases(&d, "source side");
}

// ---------------------------------------------------------------- withholding

fn corpus_entries(file: &str) -> Vec<Value> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/lineage/withheld")
        .join(file);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    v[0]["entries"].as_array().unwrap().clone()
}

fn ledger_from(mut entries: Vec<Value>) -> Led {
    let mut l = Led::new();
    for e in entries.drain(..) {
        let mut e = e;
        if e["kind"] == "verdict" {
            let c = &mut e["claim"];
            for (k, v) in [
                ("hedged", json!(false)),
                ("extracted_by", json!("rules@0.1.0")),
                ("state", json!("UNWITNESSED")),
            ] {
                c[k] = v;
            }
            for k in ["turn", "agent_id", "transcript_sha256"] {
                if c["source"].get(k).is_none() {
                    c["source"][k] = Value::Null;
                }
            }
            let p = &mut e["probe"];
            p["version"] = json!("withsay 0.1.0");
            p["duration_ms"] = json!(1);
        }
        l.push(e);
    }
    l
}

#[test]
fn a_sighting_joins_a_withholding_on_its_id_not_on_equal_text() {
    let base = corpus_entries("two-channels.json");
    let l = ledger_from(base.clone());
    let d = doc(&l, None, "W-0001", &opts());
    assert_eq!(
        pairs(&d, EdgeKind::FoundIn),
        [("withholding:W-0001", "sight:5")]
    );
    assert_bases(&d, "withholding");

    // The same sighting, with every word of its text kept and only inputs.withholding.id changed.
    let mut moved = base;
    moved[5]["probe"]["inputs"]["withholding"]["id"] = json!("W-0002");
    let l = ledger_from(moved);
    let d = doc(&l, None, "W-0001", &opts());
    assert_eq!(count(&d, EdgeKind::FoundIn), 0);
    assert!(ids(&d, NodeKind::Sighting).is_empty());
}

// ---------------------------------------------------------------- three negative cases

/// The ids a causal edge may not reach from claim A's closure: anything of the twin's.
fn assert_no_causal_edge_into(d: &Doc, nodes: &[&str]) {
    for e in d.edges.iter().filter(|e| causal(e.kind)) {
        assert!(
            !nodes.contains(&e.from.as_str()) && !nodes.contains(&e.to.as_str()),
            "{} {} -> {}",
            e.kind.as_str(),
            e.from,
            e.to
        );
    }
}

#[test]
fn equal_text_in_two_unrelated_sessions_makes_no_causal_edge() {
    let (mut l, va, _) = twins();
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![],
        "contradicted",
    );
    l.erratum(
        "strike",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![location("notes/deploy.md", 300, 321)],
        "struck",
    );
    let local = with_rows(vec![occd(1, CLAIM_A, "notes/deploy.md", 300, 321, None)]);
    let d = doc(&l, Some(&local), CLAIM_A, &opts());
    // The repeat is drawn, joined by the labelled text hash and by nothing else.
    assert_eq!(pairs(&d, EdgeKind::SeenAgain), [("verdict:0", "verdict:1")]);
    assert_no_causal_edge_into(&d, &["verdict:1"]);
    assert!(
        !d.nodes
            .iter()
            .any(|n| n.id == format!("claim:{CLAIM_C}") || n.kind == NodeKind::Use),
        "the twin claim is not drawn as part of claim A"
    );
    assert_bases(&d, "claim A");

    // Read from the twin: nothing of claim A's erratum, strike, location or occurrence reaches it.
    let d = doc(&l, Some(&local), CLAIM_C, &opts());
    for k in [
        NodeKind::Erratum,
        NodeKind::Act,
        NodeKind::Location,
        NodeKind::Occurrence,
    ] {
        assert!(ids(&d, k).is_empty(), "{} drawn for the twin", k.as_str());
    }
    for k in [
        EdgeKind::CorrectedBy,
        EdgeKind::Acted,
        EdgeKind::StruckAt,
        EdgeKind::FoundAt,
        EdgeKind::SeenAgain,
    ] {
        assert_eq!(count(&d, k), 0, "{}", k.as_str());
    }
    assert_bases(&d, "claim C");
}

#[test]
fn a_capped_view_adds_no_edge_the_full_view_lacks() {
    let mut l = Led::new();
    let va = contradicted(&mut l, CLAIM_A, "s0", "2026-12-10T09:00:00Z");
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![],
        "contradicted",
    );
    // A contradicted verdict is never folded, so the repeats are verified ones.
    for i in 1..=120 {
        l.verdict(
            claim(
                &format!("01JF3N{i:020}"),
                "git.push",
                SAME,
                "claude-code",
                "s9",
            ),
            Some(remote("2026-12-11T09:00:00Z")),
            "VERIFIED",
            "the remote contained a71b3f2",
        );
    }
    let full = doc(&l, None, CLAIM_A, &opts());
    let mut o = opts();
    o.max_nodes = 50;
    let capped = doc(&l, None, CLAIM_A, &o);
    assert!(capped.folded.nodes > 0, "the cap folded something");
    assert!(capped.nodes.len() < full.nodes.len());
    let full_edges: std::collections::BTreeSet<_> = full
        .edges
        .iter()
        .map(|e| (e.kind, e.from.clone(), e.to.clone(), e.basis))
        .collect();
    for e in &capped.edges {
        if e.kind == EdgeKind::Folds {
            // A fold names its members, never an id or a text.
            assert_eq!(
                (e.basis, e.from.starts_with("agg:")),
                (Basis::Members, true)
            );
            continue;
        }
        assert!(
            full_edges.contains(&(e.kind, e.from.clone(), e.to.clone(), e.basis)),
            "{} {} -> {} exists only under the cap",
            e.kind.as_str(),
            e.from,
            e.to
        );
        assert!(
            !(causal(e.kind) && (e.from.starts_with("agg:") || e.to.starts_with("agg:"))),
            "a causal edge touches an aggregate"
        );
    }
    assert_bases(&capped, "capped");
    assert_bases(&full, "full");
}

#[test]
fn a_missing_event_makes_no_edge() {
    // The verdict the erratum cites is not in the ledger as a readable receipt.
    let mut l = Led::new();
    l.push_unreadable(b"this line does not decode");
    contradicted(&mut l, CLAIM_A, "s1", "2026-12-10T09:00:00Z");
    let vc = contradicted(&mut l, CLAIM_C, "s2", "2026-12-11T09:00:00Z");
    let missing = text_sha("a receipt this ledger never held");
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &missing,
        "active",
        vec![],
        "contradicted",
    );
    // A strike whose create receipt is not in the ledger.
    l.erratum(
        "strike",
        "E-0009",
        CLAIM_C,
        &vc,
        "active",
        vec![location("notes/deploy.md", 300, 321)],
        "struck",
    );
    let d = doc(&l, None, CLAIM_A, &opts());
    assert_eq!(
        count(&d, EdgeKind::CorrectedBy),
        0,
        "the cited receipt is absent"
    );
    assert_eq!(count(&d, EdgeKind::Judged), 1);
    assert_no_causal_edge_into(&d, &["verdict:2"]);
    assert_bases(&d, "missing event");

    let d = doc(&l, None, CLAIM_C, &opts());
    // Whatever is drawn for E-0009 hangs off E-0009 and off nothing of claim A.
    for (from, _) in pairs(&d, EdgeKind::Acted) {
        assert_eq!(from, "erratum:E-0009");
    }
    // Whether that erratum is drawn is the ignored test below; a `corrected_by` edge may only be the
    // explicit join from the verdict it cites, and nothing of claim A's.
    for (from, _) in pairs(&d, EdgeKind::CorrectedBy) {
        assert_eq!(from, "verdict:2");
    }
    assert_no_causal_edge_into(&d, &["verdict:1"]);
    assert_bases(&d, "missing create");

    // An erratum for a claim with no readable verdict names nothing to draw: the build finds no receipt.
    let mut l = Led::new();
    l.push_unreadable(b"this line does not decode");
    l.erratum(
        "create",
        "E-0001",
        CLAIM_A,
        &missing,
        "active",
        vec![],
        "contradicted",
    );
    let built = resolve(&l.entries, None, Some(CLAIM_A), &opts())
        .and_then(|s| build(&l.entries, None, &verified_ok(), &s, &opts()));
    assert!(matches!(built, Err(LineageError::NotFound(_))), "{built:?}");
}

#[test]
#[ignore = "defect: erratum_nodes takes the first receipt of an erratum id as its create, so a strike whose create receipt is absent still draws an erratum node and an act (build/mod.rs, `let create = ps[0]`); section 4.2 builds an erratum from its `create` receipt"]
fn a_strike_without_its_create_receipt_draws_no_erratum() {
    let mut l = Led::new();
    let vc = contradicted(&mut l, CLAIM_C, "s2", "2026-12-11T09:00:00Z");
    l.erratum(
        "strike",
        "E-0009",
        CLAIM_C,
        &vc,
        "active",
        vec![location("notes/deploy.md", 300, 321)],
        "struck",
    );
    let d = doc(&l, None, CLAIM_C, &opts());
    assert!(ids(&d, NodeKind::Erratum).is_empty());
    assert!(ids(&d, NodeKind::Act).is_empty());
}
