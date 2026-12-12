//! T4: properties over random small ledgers.
mod common;
use common::*;
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;
use withsay_core::StrikeState;
use withsay_lineage::*;

const CLAIMS: [&str; 3] = [CLAIM_A, CLAIM_B, CLAIM_C];
const TEXTS: [&str; 2] = ["pushed to origin/main", "I refunded your order"];
const SRC: [&str; 2] = [SRC_SHA, SRC2_SHA];
const RULES: [&str; 4] = ["leak_marker", "not_observed", "control_found", "found"];

#[derive(Debug, Clone)]
enum Op {
    Verdict {
        c: usize,
        s: usize,
        t: usize,
        v: u8,
    },
    Erratum {
        c: usize,
        action: u8,
        path: u8,
    },
    Ground {
        c: usize,
        s: usize,
        src: usize,
    },
    Revoke {
        control: bool,
        rule: usize,
        route: u8,
        src: usize,
    },
    Junk,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (0..3usize, 0..3usize, 0..2usize, 0..3u8).prop_map(|(c, s, t, v)| Op::Verdict { c, s, t, v }),
        2 => (0..3usize, 0..4u8, 0..3u8).prop_map(|(c, action, path)| Op::Erratum { c, action, path }),
        2 => (0..3usize, 0..3usize, 0..2usize).prop_map(|(c, s, src)| Op::Ground { c, s, src }),
        2 => (any::<bool>(), 0..4usize, 0..3u8, 0..2usize).prop_map(|(control, rule, route, src)| Op::Revoke { control, rule, route, src }),
        1 => Just(Op::Junk),
    ]
}

#[derive(Debug, Clone)]
struct Case {
    ops: Vec<Op>,
    occs: Vec<(usize, u8, u8)>,
    perm: Vec<u32>,
}

fn case() -> impl Strategy<Value = Case> {
    (
        prop::collection::vec(op(), 1..160),
        prop::collection::vec((0..3usize, 0..40u8, 0..4u8), 0..80),
        prop::collection::vec(any::<u32>(), 80),
    )
        .prop_map(|(ops, occs, perm)| Case { ops, occs, perm })
}

fn ledger(ops: &[Op]) -> Led {
    let mut l = Led::new();
    let mut last: [Option<String>; 3] = [None, None, None];
    for (i, o) in ops.iter().enumerate() {
        let t = format!("2026-12-{:02}T10:00:00Z", 1 + i % 28);
        match *o {
            Op::Verdict { c, s, t: x, v } => {
                let verdict = ["VERIFIED", "CONTRADICTED", "UNVERIFIABLE"][v as usize];
                let h = l.verdict(
                    claim(
                        CLAIMS[c],
                        "git.push",
                        TEXTS[x],
                        "claude-code",
                        &format!("sess-{s}"),
                    ),
                    Some(probe("git.remote_ref", json!({}), json!({}), &t)),
                    verdict,
                    "r",
                );
                last[c] = Some(h);
            }
            Op::Erratum { c, action, path } => {
                let Some(cites) = last[c].clone() else {
                    continue;
                };
                let (action, status) = [
                    ("create", "active"),
                    ("strike", "active"),
                    ("undo", "withdrawn"),
                    ("withdraw", "withdrawn"),
                ][action as usize];
                let locs = if action == "strike" {
                    vec![location(&format!("notes/f{path}.md"), 10, 30)]
                } else {
                    vec![]
                };
                l.erratum(
                    action,
                    &format!("E-000{c}"),
                    CLAIMS[c],
                    &cites,
                    status,
                    locs,
                    "r",
                );
            }
            Op::Ground { c, s, src } => {
                l.ground(
                    &format!("G{i:025}"),
                    TEXTS[c % 2],
                    &format!("sess-{s}"),
                    &[("doc", SRC[src])],
                    "VERIFIED",
                    &t,
                );
            }
            Op::Revoke {
                control,
                rule,
                route,
                src,
            } => {
                l.revoke(
                    control,
                    W1,
                    &format!("store:r{route}"),
                    RULES[rule],
                    &t,
                    &["other:x"],
                    SRC[src],
                );
            }
            Op::Junk => {
                let index = l.entries.len() as u64;
                l.entries.push(Entry {
                    index,
                    hash: format!("sha256:{index:064x}"),
                    line: b"junk".to_vec(),
                    statement: None,
                });
            }
        }
    }
    l
}

/// The same rows in the generated order, or permuted by `c.perm` (ids travel with their rows).
fn local(c: &Case, permute: bool) -> Local {
    let mut rows: Vec<(u32, i64, usize, u8, u8)> = c
        .occs
        .iter()
        .enumerate()
        .map(|(i, (cl, p, k))| {
            (
                if permute {
                    c.perm[i % c.perm.len()]
                } else {
                    i as u32
                },
                i as i64 + 1,
                *cl,
                *p,
                *k,
            )
        })
        .collect();
    rows.sort();
    let mut lc = Local {
        occurrences: vec![],
        strikes: vec![],
    };
    for (_, id, cl, p, k) in rows {
        lc.occurrences.push(occ(
            id,
            CLAIMS[cl],
            &format!("notes/f{p}.md"),
            10,
            30 + k as u64,
            "2026-12-05T09:00:00Z",
        ));
        if k == 0 {
            lc.strikes
                .push((format!("E-000{cl}"), id, StrikeState::Applied));
        }
    }
    lc
}

fn dup(e: &[Entry], skip: Option<usize>) -> Vec<Entry> {
    e.iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != skip)
        .enumerate()
        .map(|(n, (_, x))| Entry {
            index: n as u64,
            hash: x.hash.clone(),
            line: x.line.clone(),
            statement: x.statement.clone(),
        })
        .collect()
}

fn args() -> Vec<String> {
    let mut a = vec![String::new()];
    a.extend(CLAIMS.iter().map(|c| c.to_string()));
    a.extend(SRC.iter().map(|s| format!("sha256:{}", &s[..12])));
    a.push("file:notes/f0.md".into());
    a
}

fn try_build(
    e: &[Entry],
    lc: Option<&Local>,
    arg: &str,
    o: &Options,
) -> Option<Result<Doc, LineageError>> {
    let s = resolve(e, lc, Some(arg), o).ok()?;
    Some(build(e, lc, &verified_ok(), &s, o))
}

/// Index of the first receipt that carries claim `cid`: the origin that "a later session" is measured from.
fn first_of(e: &[Entry], cid: &str) -> Option<usize> {
    e.iter().position(|x| {
        x.statement.as_ref().is_some_and(|s| {
            serde_json::to_value(&s.predicate).is_ok_and(|p| p["claim"]["id"] == cid)
        })
    })
}

fn cfg() -> ProptestConfig {
    ProptestConfig {
        cases: 48,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn contradicted(d: &Doc) -> BTreeSet<String> {
    d.nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Verdict | NodeKind::Check))
        .filter(|n| {
            n.tags
                .iter()
                .any(|t| t == "CONTRADICTED" || t.starts_with("leak"))
        })
        .map(|n| n.id.clone())
        .collect()
}

proptest! {
    #![proptest_config(cfg())]

    #[test]
    fn build_is_deterministic_and_ignores_local_row_order(c in case()) {
        let l = ledger(&c.ops);
        let (a, b) = (local(&c, false), local(&c, true));
        for arg in args() {
            let o = opts();
            let x = try_build(&l.entries, Some(&a), &arg, &o);
            let y = try_build(&l.entries, Some(&a), &arg, &o);
            let z = try_build(&l.entries, Some(&b), &arg, &o);
            if let (Some(Ok(x)), Some(Ok(y)), Some(Ok(z))) = (x, y, z) {
                prop_assert_eq!(to_json(&x), to_json(&y));
                prop_assert_eq!(to_dot(&x), to_dot(&y));
                // `input.local_sha256` hashes the rows as given; the picture itself must not move.
                prop_assert_eq!(to_json(&x), to_json(&z));
            }
        }
    }

    #[test]
    fn edges_end_at_nodes_recorded_nodes_cite_signed_input_lines(c in case()) {
        let l = ledger(&c.ops);
        let lc = local(&c, false);
        let hashes: BTreeSet<&str> = l.entries.iter().map(|e| e.hash.as_str()).collect();
        for arg in args() {
            let Some(Ok(d)) = try_build(&l.entries, Some(&lc), &arg, &opts()) else { continue };
            let ids: BTreeSet<&str> = d.nodes.iter().map(|n| n.id.as_str()).collect();
            prop_assert_eq!(ids.len(), d.nodes.len(), "node ids are unique");
            for e in &d.edges {
                prop_assert!(ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()), "{} -> {}", e.from, e.to);
            }
            for n in d.nodes.iter().filter(|n| n.standing == Standing::Recorded) {
                let signed: Vec<&Evidence> = n
                    .evidence
                    .iter()
                    .filter_map(|k| d.evidence.iter().find(|v| v.n == *k))
                    .filter(|v| v.class == Class::Signed)
                    .collect();
                prop_assert!(!signed.is_empty(), "{} is recorded with no signed evidence", n.id);
                for v in signed {
                    let h = v.receipt.as_deref().unwrap_or("");
                    prop_assert!(hashes.contains(h), "{} cites a hash that is no input line", n.id);
                }
            }
            for n in d.nodes.iter().filter(|n| n.standing == Standing::Local) {
                prop_assert!(n.tags.iter().any(|t| t == "unsigned"), "{}", n.id);
            }
            let again: Doc = serde_json::from_str(&to_json(&d)).unwrap();
            prop_assert_eq!(again, d);
        }
    }

    #[test]
    fn removing_a_receipt_never_adds_recorded_nodes_or_signed_edges(c in case(), cut in any::<prop::sample::Index>()) {
        let l = ledger(&c.ops);
        prop_assume!(!l.entries.is_empty());
        let skip = cut.index(l.entries.len());
        // Removing a claim's first verdict moves its origin, so what counts as a "later session"
        // moves with it; every other removal can only take nodes away.
        prop_assume!(CLAIMS.iter().all(|c| first_of(&l.entries, c) != Some(skip)));
        let reduced = dup(&l.entries, Some(skip));
        let full = dup(&l.entries, None);
        for arg in args() {
            let mut o = opts();
            o.bundle = true; // no fold or window can mask an added node
            let (Some(Ok(a)), Some(Ok(b))) = (try_build(&full, None, &arg, &o), try_build(&reduced, None, &arg, &o)) else { continue };
            let rec = |d: &Doc| d.nodes.iter().filter(|n| n.standing == Standing::Recorded).count();
            let sig = |d: &Doc| d.edges.iter().filter(|e| e.class == Class::Signed).count();
            let rn = |d: &Doc| d.nodes.iter().filter(|n| n.standing == Standing::Recorded).map(|n| format!("{} {}", n.id, n.label)).collect::<Vec<_>>();
            prop_assert!(rec(&b) <= rec(&a), "{arg} skip {skip}/{}: {} > {}\nfull {:#?}\nreduced {:#?}", l.entries.len(), rec(&b), rec(&a), rn(&a), rn(&b));
            prop_assert!(sig(&b) <= sig(&a), "{arg}: {} > {}", sig(&b), sig(&a));
        }
    }

    #[test]
    fn caps_keep_contradicted_and_leaks_and_lose_nothing(c in case(), max in 50u32..120) {
        let l = ledger(&c.ops);
        let lc = local(&c, false);
        for arg in args().into_iter().filter(|a| !a.is_empty()) {
            let mut big = opts();
            big.max_nodes = 100_000;
            let Some(Ok(all)) = try_build(&l.entries, Some(&lc), &arg, &big) else { continue };
            let mut o = opts();
            o.max_nodes = max;
            match try_build(&l.entries, Some(&lc), &arg, &o) {
                Some(Ok(d)) => {
                    prop_assert!(d.nodes.len() <= max as usize);
                    prop_assert_eq!(contradicted(&d), contradicted(&all));
                    // Held plus folded is the same total whatever the cap (a file subject folds other files at any cap).
                    let total = |d: &Doc| {
                        let aggs = d.nodes.iter().filter(|n| n.kind == NodeKind::Aggregate).count() as u32;
                        (d.nodes.len() as u32 - aggs + d.folded.nodes, d.evidence.len() as u32 + d.folded.evidence)
                    };
                    prop_assert_eq!(total(&d), total(&all));
                    prop_assert_eq!(d.status, all.status);
                }
                Some(Err(LineageError::OverCap { kept })) => prop_assert!(kept > max),
                other => prop_assert!(false, "unexpected {:?}", other.map(|r| r.map(|d| d.nodes.len()))),
            }
        }
    }
}
