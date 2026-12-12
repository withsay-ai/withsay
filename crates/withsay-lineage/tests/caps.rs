//! T10 (library half): the §6.3 caps. What folds is counted and drawn as an aggregate; a
//! CONTRADICTED verdict and a leak check are never folded; a cap that cannot be met is an error.
mod common;
use common::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Instant;
use withsay_lineage::*;

fn repeat(l: &mut Led, k: usize, verdict: &str) {
    l.verdict(
        claim(
            &format!("R{k:025}"),
            "git.push",
            "pushed to origin/main",
            "claude-code",
            &format!("sess-c{k}"),
        ),
        Some(probe(
            "git.remote_ref",
            json!({}),
            json!({}),
            "2026-12-12T08:00:00Z",
        )),
        verdict,
        "r",
    );
}

fn repeats_ledger(n: usize, every: usize) -> Led {
    let mut l = claim_ledger();
    for k in 0..n {
        repeat(
            &mut l,
            k,
            if k % every == 7 {
                "CONTRADICTED"
            } else {
                "VERIFIED"
            },
        );
    }
    l
}

fn capped(max: u32) -> Options {
    let mut o = opts();
    o.max_nodes = max;
    o
}

fn contradicted(d: &Doc) -> BTreeSet<String> {
    d.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Verdict && n.tags.iter().any(|t| t == "CONTRADICTED"))
        .map(|n| n.id.clone())
        .collect()
}

fn aggregates(d: &Doc) -> Vec<&Node> {
    d.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Aggregate)
        .collect()
}

fn members(n: &Node) -> u32 {
    n.fields
        .iter()
        .find(|f| f.0 == "members")
        .map_or(0, |f| f.1.parse().unwrap())
}

#[test]
fn three_thousand_repeats_fold_and_every_contradicted_verdict_stays() {
    let l = repeats_ledger(3000, 500);
    let all = doc(&l, None, CLAIM_A, &capped(100_000));
    let small = doc(&l, None, CLAIM_A, &opts());
    assert!(small.nodes.len() <= 400, "{} nodes", small.nodes.len());
    assert!(all.nodes.len() > 3000);
    // Every CONTRADICTED verdict of the full picture is drawn.
    assert_eq!(contradicted(&small), contradicted(&all));
    assert!(contradicted(&small).len() >= 7);
    // The fold is visible and honest: an aggregate, standing not_shown, with its count.
    let ag = aggregates(&small);
    assert!(!ag.is_empty());
    for a in &ag {
        assert_eq!(a.standing, Standing::NotShown);
        assert!(
            a.fields
                .iter()
                .any(|f| f.0 == "show alone" && f.1.starts_with("withsay lineage claim:"))
        );
    }
    // Nothing is lost silently: drawn nodes, less aggregates, plus folded members is the full picture.
    let n = small.nodes.len() as u32 - ag.len() as u32;
    assert_eq!(n + small.folded.nodes, all.nodes.len() as u32);
    assert_eq!(
        ag.iter().map(|a| members(a)).sum::<u32>(),
        small.folded.nodes
    );
    assert_eq!(
        small.evidence.len() as u32 + small.folded.evidence,
        all.evidence.len() as u32
    );
    // Every aggregate is tied to what it stands beside by a `folds` edge.
    for a in &ag {
        assert!(
            small
                .edges
                .iter()
                .any(|e| e.kind == EdgeKind::Folds && e.from == a.id)
        );
    }
    // The summary, the erratum and the acts of the claim are all still drawn.
    for k in [NodeKind::Summary, NodeKind::Erratum, NodeKind::Act] {
        assert!(small.nodes.iter().any(|n| n.kind == k), "{k:?}");
    }
    assert!(small.evidence.len() <= 2000);
}

#[test]
fn five_thousand_occurrences_fold_into_an_unsigned_aggregate() {
    let l = claim_ledger();
    let occs = (0..5000)
        .map(|i| {
            occ(
                i + 1,
                CLAIM_A,
                &format!("notes/n{i:04}.md"),
                40,
                61,
                "2026-12-10T09:31:00Z",
            )
        })
        .collect();
    let local = Local {
        occurrences: occs,
        strikes: vec![],
    };
    let all = doc(&l, Some(&local), CLAIM_A, &capped(100_000));
    let small = doc(&l, Some(&local), CLAIM_A, &opts());
    assert!(small.nodes.len() <= 400);
    assert_eq!(
        all.nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Occurrence)
            .count(),
        5000
    );
    let ag: Vec<_> = aggregates(&small);
    let occ_ag = ag
        .iter()
        .find(|a| a.id.contains("occurrence"))
        .expect("occurrence aggregate");
    assert!(occ_ag.tags.iter().any(|t| t == "unsigned"));
    assert!(
        occ_ag
            .fields
            .iter()
            .any(|f| f.0 == "standing counts" && f.1.starts_with("local:"))
    );
    let kept = small
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Occurrence)
        .count() as u32;
    assert_eq!(kept + members(occ_ag), 5000);
    // The verdict that makes this claim a correction case is not folded away by the occurrence cap.
    assert!(small.nodes.iter().any(|n| n.id == "verdict:0"));
}

#[test]
fn leaks_are_never_folded_whatever_the_cap() {
    let mut l = Led::new();
    for i in 0..300 {
        l.ground(
            &format!("C{i:025}"),
            &format!("fact number {i}"),
            &format!("s{i}"),
            &[("pricing-agreement", SRC_SHA)],
            "VERIFIED",
            "2026-12-09T14:00:02Z",
        );
    }
    let un = ["vector-index:quotes"];
    for i in 0..200 {
        let rule = if i % 70 == 3 {
            "leak_marker"
        } else {
            "not_observed"
        };
        l.revoke(
            false,
            W1,
            &format!("store:r{}", i % 4),
            rule,
            &format!("2026-12-10T10:{:02}:00Z", i % 60),
            &un,
            SRC_SHA,
        );
        l.revoke(
            true,
            W1,
            &format!("store:r{}", i % 4),
            "control_found",
            &format!("2026-12-10T10:{:02}:00Z", i % 60),
            &un,
            SRC_SHA,
        );
    }
    let arg = format!("sha256:{}", &SRC_SHA[..12]);
    let all = doc(&l, None, &arg, &capped(100_000));
    let leaks = |d: &Doc| -> BTreeSet<String> {
        d.nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Check && n.tags.iter().any(|t| t.starts_with("leak")))
            .map(|n| n.id.clone())
            .collect()
    };
    assert_eq!(leaks(&all).len(), 3);
    for max in [400, 200, 120] {
        let d = doc(&l, None, &arg, &capped(max));
        assert!(
            d.nodes.len() <= max as usize,
            "max {max}: {} nodes",
            d.nodes.len()
        );
        assert_eq!(leaks(&d), leaks(&all), "max {max}");
        assert!(d.nodes.iter().any(|n| n.kind == NodeKind::Summary));
        assert_eq!(d.status, all.status, "a cap never changes the status");
        assert!(d.folded.nodes > 0);
        let total = |d: &Doc| {
            let aggs = d
                .nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Aggregate)
                .count() as u32;
            (
                d.nodes.len() as u32 - aggs + d.folded.nodes,
                d.evidence.len() as u32 + d.folded.evidence,
            )
        };
        assert_eq!(
            total(&d),
            total(&all),
            "max {max}: held plus folded is the uncapped total"
        );
    }
}

#[test]
fn a_cap_that_cannot_be_met_is_an_error_not_a_silent_cut() {
    let l = repeats_ledger(300, 8); // 37 CONTRADICTED verdicts that may not fold
    let s = resolve(&l.entries, None, Some(CLAIM_A), &opts()).unwrap();
    for max in [10, 40] {
        let o = capped(max);
        match build(&l.entries, None, &verified_ok(), &s, &o) {
            Err(LineageError::OverCap { kept }) => assert!(kept > max, "kept {kept} for cap {max}"),
            other => panic!(
                "expected OverCap for {max}, got {:?}",
                other.map(|d| d.nodes.len())
            ),
        }
    }
}

/// 100,000 unsigned in-memory entries: every subject builds inside the §9/§14 budget (2 s for a
/// subject document, in release), with a wide margin so the test is not flaky. Run once with
/// `cargo test -p withsay-lineage --release --test caps -- --ignored scale`.
#[test]
#[ignore = "slow in debug; run with --release --ignored"]
fn scale_hundred_thousand_entries_build_within_budget() {
    let mut l = Led::new();
    for k in 0..100_000usize {
        let cid = format!("C{:025}", k % 2000);
        let verdict = if k % 5000 == 17 {
            "CONTRADICTED"
        } else {
            "VERIFIED"
        };
        l.verdict(
            claim(
                &cid,
                "git.push",
                "pushed to origin/main",
                "claude-code",
                &format!("sess-{k}"),
            ),
            Some(probe(
                "git.remote_ref",
                json!({}),
                json!({}),
                "2026-12-12T08:00:00Z",
            )),
            verdict,
            "r",
        );
    }
    let budget = if cfg!(debug_assertions) { 60.0 } else { 6.0 };
    for arg in [Some(format!("C{:025}", 0)), None] {
        let t = Instant::now();
        let o = opts();
        let s = resolve(&l.entries, None, arg.as_deref(), &o).unwrap();
        let d = build(&l.entries, None, &verified_ok(), &s, &o).unwrap();
        let secs = t.elapsed().as_secs_f64();
        println!(
            "{:?}: {secs:.3}s, {} nodes, {} subjects",
            s.kind,
            d.nodes.len(),
            d.subjects.len()
        );
        assert!(secs < budget, "{:?} took {secs:.2}s", s.kind);
        assert!(d.nodes.len() <= 500 || d.subjects.len() <= 500);
        assert_eq!(d.input.entries, 100_000);
    }
}
