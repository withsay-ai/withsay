//! T2: hand-built ledgers with exact node and edge expectations, plus the window, signed-only,
//! unreadable-line and chain-state cases.
mod common;
use common::*;
use std::collections::BTreeSet;
use withsay_lineage::*;

fn ids(d: &Doc, kind: NodeKind) -> Vec<&str> {
    d.nodes
        .iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.id.as_str())
        .collect()
}

fn node<'a>(d: &'a Doc, id: &str) -> &'a Node {
    d.nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn edges(d: &Doc, kind: EdgeKind) -> Vec<(&str, &str, Basis, Class)> {
    d.edges
        .iter()
        .filter(|e| e.kind == kind)
        .map(|e| (e.from.as_str(), e.to.as_str(), e.basis, e.class))
        .collect()
}

fn field<'a>(n: &'a Node, k: &str) -> &'a str {
    n.fields
        .iter()
        .find(|f| f.0 == k)
        .map_or("", |f| f.1.as_str())
}

fn gap_text(d: &Doc, code: &str) -> String {
    let n = d
        .nodes
        .iter()
        .find(|n| n.id.starts_with(&format!("gap:{code}")))
        .expect("gap drawn");
    assert_eq!(
        (n.kind, n.standing.as_str().starts_with("not_")),
        (NodeKind::Gap, true)
    );
    field(n, "text").to_string()
}

#[test]
fn claim_closure_without_the_index() {
    let l = claim_ledger();
    let d = doc(&l, None, CLAIM_A, &opts());
    let cn = format!("claim:{CLAIM_A}");
    assert_eq!(
        (d.status, d.subject.kind),
        (Status::CorrectionTakenBack, SubjectKind::Claim)
    );
    assert_eq!(
        d.statement,
        "correction taken back at #5; the receipt gives the reason"
    );
    assert_eq!(ids(&d, NodeKind::Claim), [cn.as_str()]);
    assert_eq!(ids(&d, NodeKind::Session), ["session:claude-code:sess-a1"]);
    assert_eq!(ids(&d, NodeKind::Verdict), ["verdict:0", "verdict:4"]);
    assert_eq!(ids(&d, NodeKind::Erratum), ["erratum:E-0001"]);
    assert_eq!(ids(&d, NodeKind::Act), ["act:3", "act:5"]);
    assert_eq!(ids(&d, NodeKind::Location).len(), 2);
    assert!(ids(&d, NodeKind::Occurrence).is_empty());
    // Claim B is unrelated: nothing of it is drawn.
    assert!(
        d.nodes
            .iter()
            .all(|n| !n.id.contains(CLAIM_B) && n.id != "verdict:2")
    );

    // Every recorded standing node cites at least one signed evidence row.
    for n in &d.nodes {
        if n.standing == Standing::Recorded {
            assert!(
                !n.evidence.is_empty(),
                "{} is recorded without evidence",
                n.id
            );
        }
    }
    // The output-side gaps are fixed text, never inferred.
    for (code, text) in GAP_TEXT {
        if [
            "block_not_recorded",
            "inject_not_recorded",
            "refusal_not_recorded",
            "store_strike_not_recorded",
            "files_not_reread",
            "other_ledgers",
        ]
        .contains(&code)
        {
            assert_eq!(gap_text(&d, code), text, "{code}");
        }
    }
    assert_eq!(gap_text(&d, "no_occurrences"), strings::NO_OCC_SIGNED_ONLY);
    assert!(d.input.signed_only);

    assert_eq!(
        edges(&d, EdgeKind::Judged),
        [(cn.as_str(), "verdict:0", Basis::ClaimId, Class::Signed)]
    );
    assert_eq!(
        edges(&d, EdgeKind::MadeIn),
        [(
            cn.as_str(),
            "session:claude-code:sess-a1",
            Basis::ClaimSourceSession,
            Class::Declared
        )]
    );
    assert_eq!(
        edges(&d, EdgeKind::CorrectedBy),
        [(
            "verdict:0",
            "erratum:E-0001",
            Basis::ErratumReceipt,
            Class::Signed
        )]
    );
    assert_eq!(
        edges(&d, EdgeKind::SeenAgain),
        [(
            "verdict:0",
            "verdict:4",
            Basis::ClaimTextHash,
            Class::Signed
        )]
    );
    let acted = edges(&d, EdgeKind::Acted);
    assert_eq!(acted.len(), 2);
    assert!(
        acted
            .iter()
            .all(|e| e.0 == "erratum:E-0001" && e.2 == Basis::ErratumId && e.3 == Class::Signed)
    );
    let struck = edges(&d, EdgeKind::StruckAt);
    assert_eq!(struck.len(), 2);
    assert!(
        struck
            .iter()
            .all(|e| e.0 == "act:3" && e.2 == Basis::Locations && e.3 == Class::Signed)
    );
    assert!(edges(&d, EdgeKind::FoundAt).is_empty() && edges(&d, EdgeKind::SamePlace).is_empty());
    for e in edges(&d, EdgeKind::Gap) {
        assert_eq!((e.2, e.3), (Basis::None, Class::None));
    }
    // Every edge ends at a node that is drawn.
    let have: BTreeSet<&str> = d.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(
        d.edges
            .iter()
            .all(|e| have.contains(e.from.as_str()) && have.contains(e.to.as_str()))
    );
    assert_eq!(
        d.folded,
        Folded {
            nodes: 0,
            evidence: 0
        }
    );
}

#[test]
fn claim_closure_with_the_index_draws_unsigned_rows_dashed() {
    let l = claim_ledger();
    let local = local_two(CLAIM_A);
    let d = doc(&l, Some(&local), CLAIM_A, &opts());
    assert!(!d.input.signed_only);
    let occs = ids(&d, NodeKind::Occurrence);
    assert_eq!(occs.len(), 2);
    for o in occs {
        let n = node(&d, o);
        assert_eq!(n.standing, Standing::Local);
        assert!(n.tags.iter().any(|t| t == "unsigned"));
        assert!(n.evidence.iter().all(|&e| {
            d.evidence
                .iter()
                .any(|v| v.n == e && v.class == Class::Local)
        }));
    }
    let found = edges(&d, EdgeKind::FoundAt);
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .all(|e| e.2 == Basis::OccurrenceClaimId && e.3 == Class::Local)
    );
    let same = edges(&d, EdgeKind::SamePlace);
    assert_eq!(same.len(), 2);
    assert!(
        same.iter()
            .all(|e| e.2 == Basis::PathLocator && e.3 == Class::Local)
    );
    // The unsigned list was not re-read; the gap says so and no occurrence gap is drawn.
    assert!(
        d.nodes
            .iter()
            .all(|n| !n.id.starts_with("gap:no_occurrences"))
    );
    assert!(
        d.story
            .iter()
            .any(|s| s.text.contains("unsigned and was not re-read"))
    );
}

#[test]
fn contradicted_claim_without_an_erratum() {
    let l = claim_ledger();
    let d = doc(&l, None, CLAIM_B, &opts());
    assert_eq!(d.status, Status::Contradicted);
    assert_eq!(d.statement, "contradicted; no erratum recorded");
    assert!(ids(&d, NodeKind::Erratum).is_empty() && ids(&d, NodeKind::Act).is_empty());
    assert_eq!(ids(&d, NodeKind::Verdict), ["verdict:2"]);
    assert_eq!(node(&d, "verdict:2").standing, Standing::Recorded);
}

#[test]
fn erratum_argument_draws_the_same_picture_as_the_claim() {
    let l = claim_ledger();
    let a = to_json(&doc(&l, None, CLAIM_A, &opts()));
    let b = doc(&l, None, "E-0001", &opts());
    assert_eq!(b.subject.id, format!("claim:{CLAIM_A}"));
    assert_eq!(b.nodes, doc(&l, None, CLAIM_A, &opts()).nodes);
    assert_ne!(a, to_json(&b), "the query differs");
}

#[test]
fn source_closure_draws_the_leak_and_the_later_not_observed() {
    let l = source_ledger();
    let d = doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts());
    assert_eq!(d.status, Status::Incomplete);
    let checks: Vec<(&str, &str)> = ids(&d, NodeKind::Check)
        .into_iter()
        .map(|c| (c, node(&d, c).tags[0].as_str()))
        .collect();
    assert_eq!(
        checks,
        [
            ("check:2", "leak_marker"),
            ("check:3", "control_found"),
            ("check:4", "not_observed"),
            ("check:5", "control_found")
        ]
    );
    // The later not_observed does not hide the earlier leak.
    assert_eq!(node(&d, "check:4").standing, Standing::NotObserved);
    assert_eq!(node(&d, "check:2").standing, Standing::Recorded);
    assert_eq!(ids(&d, NodeKind::Use), ["use:0", "use:1"]);
    assert_eq!(ids(&d, NodeKind::Declaration).len(), 1);
    assert_eq!(edges(&d, EdgeKind::UsesClaim).len(), 2);
    let cf = edges(&d, EdgeKind::ControlFor);
    assert_eq!(
        cf.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>(),
        [("check:3", "check:2"), ("check:5", "check:4")]
    );
    assert!(
        cf.iter()
            .all(|e| e.2 == Basis::ControlFor && e.3 == Class::Signed)
    );
    // A route declared untested is drawn as not tested, not as passed.
    let untested = edges(&d, EdgeKind::DeclaredUntested);
    assert_eq!(untested.len(), 1);
    assert_eq!(
        (untested[0].2, untested[0].3),
        (Basis::ObservedUnobserved, Class::Declared)
    );
    assert_eq!(node(&d, untested[0].1).standing, Standing::NotTested);
    // The check's blind spots are a fixed-text gap.
    assert_eq!(
        gap_text(&d, "never_observed"),
        "Route classes this check never sees."
    );
    assert!(d.nodes.iter().all(|n| !n.id.starts_with("gap:no_check")));
    // The declaration is declared standing and says who it is from only as declared.
    assert!(
        d.nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Declaration)
            .all(|n| n.standing == Standing::Declared)
    );
}

#[test]
fn source_with_a_declaration_and_no_check_draws_the_no_check_gap() {
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    let d = doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts());
    assert_eq!(d.status, Status::NoCheck);
    assert_eq!(
        gap_text(&d, "no_check"),
        "No revocation check is recorded for this source version."
    );
    assert!(ids(&d, NodeKind::Check).is_empty());
}

#[test]
fn since_window_draws_a_boundary_not_an_absence() {
    let l = claim_ledger();
    let mut o = opts();
    o.since = Some("2026-12-11".into());
    let d = doc(&l, None, CLAIM_A, &o);
    let b = node(&d, "boundary:since");
    assert_eq!(
        (b.kind, b.standing, b.stage),
        (NodeKind::Boundary, Standing::NotShown, Stage::Origin)
    );
    assert_eq!(field(b, "count"), "3");
    assert_eq!(d.input.since.as_deref(), Some("2026-12-11"));
    // The status and statement still come from the whole ledger.
    assert_eq!(d.status, Status::CorrectionTakenBack);
    // A timestamp is read as its day.
    o.since = Some("2026-12-11T09:00:00Z".into());
    assert_eq!(
        node(&doc(&l, None, CLAIM_A, &o), "boundary:since").label,
        b.label
    );
    // A window that holds everything draws no boundary.
    o.since = Some("2026-12-01".into());
    let d = doc(&l, None, CLAIM_A, &o);
    assert!(d.nodes.iter().all(|n| n.kind != NodeKind::Boundary));
}

#[test]
fn bundle_option_skips_the_window() {
    let l = claim_ledger();
    let mut o = opts();
    o.since = Some("2026-12-11".into());
    o.bundle = true;
    let d = doc(&l, None, CLAIM_A, &o);
    assert!(d.nodes.iter().all(|n| n.kind != NodeKind::Boundary));
    assert_eq!(ids(&d, NodeKind::Verdict).len(), 2);
}

#[test]
fn an_unreadable_line_is_evidence_not_a_skip() {
    let mut l = claim_ledger();
    l.entries.insert(
        2,
        Entry {
            index: 2,
            hash: "sha256:feed".into(),
            line: b"junk".to_vec(),
            statement: None,
        },
    );
    for (i, e) in l.entries.iter_mut().enumerate() {
        e.index = i as u64;
    }
    let d = doc(&l, None, "", &opts());
    assert!(
        d.evidence
            .iter()
            .any(|e| e.kind == "unreadable" && e.index == Some(2))
    );
    assert_eq!(d.input.entries, l.len() as u64);
}

#[test]
fn chain_states_follow_the_verification_result() {
    let l = claim_ledger();
    let s = subject(&l, None, CLAIM_A);
    let chains = |v: &Verified| -> Vec<(Option<u64>, Chain)> {
        let d = build(&l.entries, None, v, &s, &opts()).unwrap();
        d.evidence.iter().map(|e| (e.index, e.chain)).collect()
    };
    assert!(chains(&verified_ok()).iter().all(|c| c.1 == Chain::Ok));

    let mut v = verified_ok();
    v.state = VerifyState::Failed;
    v.first_failed_index = Some(3);
    assert!(chains(&v).iter().all(|(i, c)| *c
        == if i.unwrap() < 3 {
            Chain::Ok
        } else {
            Chain::Failed
        }));
    // A failure with no index marks every row failed.
    v.first_failed_index = None;
    assert!(chains(&v).iter().all(|c| c.1 == Chain::Failed));

    let mut v = verified_ok();
    v.unchecked_tail = 2; // entries 4 and 5 follow the last checkpoint
    assert!(chains(&v).iter().all(|(i, c)| *c
        == if i.unwrap() < 4 {
            Chain::Ok
        } else {
            Chain::UncheckedTail
        }));

    let mut v = verified_ok();
    v.state = VerifyState::NotRun;
    assert!(chains(&v).iter().all(|c| c.1 == Chain::NotRun));
    // A local row is never signed, whatever the chain says.
    let local = local_two(CLAIM_A);
    let d = build(&l.entries, Some(&local), &v, &s, &opts()).unwrap();
    assert!(
        d.evidence
            .iter()
            .filter(|e| e.class == Class::Local)
            .all(|e| e.chain == Chain::Unsigned && e.index.is_none())
    );
}

#[test]
fn overview_lists_contradicted_claims_and_declared_sources() {
    let mut l = claim_ledger();
    let src = source_ledger();
    for e in src.entries {
        l.push(serde_json::to_value(e.statement.unwrap().predicate).unwrap());
    }
    let d = doc(&l, None, "", &opts());
    assert_eq!(
        (d.status, d.subject.kind),
        (Status::Overview, SubjectKind::Overview)
    );
    assert!(
        d.subjects
            .iter()
            .any(|r| r.kind == SubjectKind::Claim && r.id == format!("claim:{CLAIM_A}"))
    );
    assert!(d.subjects.iter().any(|r| r.kind == SubjectKind::Source));
    // Revocation claims are not claims of the model.
    assert!(
        d.subjects
            .iter()
            .all(|r| !(r.kind == SubjectKind::Claim && r.id.contains("R0000")))
    );
    assert!(
        d.subjects
            .windows(2)
            .all(|w| w[0].last_seq >= w[1].last_seq),
        "newest activity first"
    );
}

#[test]
fn file_subject_names_the_claims_that_touch_the_path() {
    let l = claim_ledger();
    let local = local_two(CLAIM_A);
    let d = doc(&l, Some(&local), "file:notes/deploy.md", &opts());
    assert_eq!(
        (d.subject.kind, d.status),
        (SubjectKind::File, Status::Listed)
    );
    assert!(d.nodes.iter().any(|n| n.id == format!("claim:{CLAIM_A}")));
    assert!(d.nodes.iter().all(|n| !n.id.contains(CLAIM_B)));
    assert!(d.statement.starts_with("1 claim"), "{}", d.statement);
}

/// Two declarations of one source, each checking the same route: the route's newest check decides, not the declaration's.
fn two_declarations(older: &str, newer: &str) -> Doc {
    const W2: &str = "9a1bd3c2e4f5061728394a5b6c7d8e9f00112233445566778899aabbccddeeff";
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    let r = "store:memories/t-001";
    l.revoke(false, W1, r, older, "2026-12-10T10:00:00Z", &[], SRC_SHA);
    l.revoke(false, W2, r, newer, "2026-12-10T11:30:00Z", &[], SRC_SHA);
    doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts())
}

#[test]
fn the_newest_check_of_a_route_decides_across_declarations() {
    // An earlier leak, then a not-observed check of the same route under a later declaration: not found.
    let d = two_declarations("leak_marker", "not_observed");
    assert_eq!(d.status, Status::NotObserved);
    assert!(!d.statement.starts_with("found"), "{}", d.statement);
    assert!(
        d.nodes.iter().any(|n| n
            .fields
            .iter()
            .any(|(k, v)| k == "earlier result that differs" && v.contains("leak_marker"))),
        "the earlier leak stays in view as history"
    );
    // The reverse: the newest check found it, an older one did not.
    assert_eq!(
        two_declarations("not_observed", "leak_marker").status,
        Status::Found
    );
}

const SAME_SECOND: &str = "2026-12-10T10:00:00Z";

/// Two requests on one route that start in the same second: each request writes a withdrawn receipt, then its control.
fn same_second_ledger() -> Led {
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    let r = "store:memories/t-001";
    for (control, rule) in [
        (false, "leak_marker"),
        (true, "control_found"),
        (false, "not_observed"),
        (true, "control_found"),
    ] {
        l.revoke(control, W1, r, rule, SAME_SECOND, &[], SRC_SHA);
    }
    l
}

#[test]
fn same_second_checks_of_one_route_each_join_their_own_control() {
    let l = same_second_ledger();
    let d = doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts());
    // Receipts 1 to 4 are, in order: withdrawn, control, withdrawn, control.
    let mut got: Vec<(&str, &str)> = edges(&d, EdgeKind::ControlFor)
        .iter()
        .map(|e| (e.0, e.1))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [("check:2", "check:1"), ("check:4", "check:3")],
        "one control for each withdrawn check, no cross join"
    );
}

#[test]
fn the_same_ledger_builds_to_the_same_bytes_every_time() {
    let l = same_second_ledger();
    let arg = format!("sha256:{}", &SRC_SHA[..12]);
    let first = to_json(&doc(&l, None, &arg, &opts()));
    for _ in 0..8 {
        assert_eq!(first, to_json(&doc(&l, None, &arg, &opts())));
    }
}

#[test]
fn two_withholdings_declared_in_one_second_stay_two_declarations() {
    // `withdrawal_sha256` has second precision: two withholdings declared together share it; their refs differ.
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    for (wref, rule) in [("W-0001", "leak_marker"), ("W-0002", "not_observed")] {
        l.wref = Some(wref.into());
        l.revoke(
            false,
            W1,
            "store:memories/t-001",
            rule,
            SAME_SECOND,
            &[],
            SRC_SHA,
        );
    }
    let d = doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts());
    assert_eq!(ids(&d, NodeKind::Declaration).len(), 2);
}

#[test]
fn every_newest_check_not_observed_with_one_route_never_tested_is_not_found() {
    // Two routes leaked once, then each read not_observed at its newest check; a third route was never tested.
    let mut l = Led::new();
    l.ground(
        CLAIM_C,
        "loyalty discount is 15%",
        "sess-a1",
        &[("pricing-agreement", SRC_SHA)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    let un = ["crm-export"];
    for (route, rule, at) in [
        ("store:a", "leak_marker", "2026-12-10T10:00:00Z"),
        ("store:b", "leak_tagged", "2026-12-10T10:00:00Z"),
        ("store:a", "not_observed", "2026-12-10T11:00:00Z"),
        ("store:b", "not_observed", "2026-12-10T11:00:00Z"),
    ] {
        l.revoke(false, W1, route, rule, at, &un, SRC_SHA);
    }
    let d = doc(&l, None, &format!("sha256:{}", &SRC_SHA[..12]), &opts());
    assert_eq!(d.status, Status::Incomplete, "{}", d.statement);
    assert!(!d.statement.starts_with("found"), "{}", d.statement);
}
