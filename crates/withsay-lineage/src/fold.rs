//! §6.3 caps: what is folded becomes an `aggregate` node with counts, never a silent omission.
//! A CONTRADICTED verdict, a leak check, an erratum, an act, a gap and the summary are never members.
use crate::LineageError;
use crate::build::{G, ND, h16};
use crate::model::*;
use crate::strings as S;
use crate::text::{clear, free, idx};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct FoldMap {
    /// member id -> aggregate id
    pub map: BTreeMap<String, String>,
    pub nodes: u32,
}

fn num(n: &ND, k: &str) -> u64 {
    n.meta.get(k).and_then(|x| x.parse().ok()).unwrap_or(0)
}

fn contradicted(n: &ND) -> bool {
    n.meta.get("verdict").is_some_and(|v| v == "CONTRADICTED")
}

fn sorted_ids(g: &G, pred: impl Fn(&ND) -> bool) -> Vec<String> {
    let mut v: Vec<String> = g
        .nodes
        .iter()
        .filter(|(_, n)| pred(n))
        .map(|(id, _)| id.clone())
        .collect();
    v.sort_by_key(|id| clear(id));
    v
}

#[allow(clippy::too_many_arguments)] // internal; each argument is one part of the §6.3 aggregate
fn aggregate(
    g: &mut G,
    f: &mut FoldMap,
    members: Vec<String>,
    stage: Stage,
    rule: &str,
    noun: &str,
    sibling: Option<String>,
    cmd: &str,
    tags: &[&str],
) {
    if members.is_empty() {
        return;
    }
    let clear_ids: Vec<String> = members.iter().map(|m| clear(m)).collect();
    let refs: Vec<&str> = clear_ids.iter().map(String::as_str).collect();
    let id = format!("agg:{}:{rule}:{}", stage.as_str(), h16(&refs));
    let mut standings: BTreeMap<&str, usize> = BTreeMap::new();
    let mut verdicts: BTreeMap<String, usize> = BTreeMap::new();
    let mut idxs: Vec<u64> = Vec::new();
    let mut all_local = true;
    for m in &members {
        if let Some(n) = g.nodes.get(m) {
            *standings.entry(n.standing.as_str()).or_insert(0) += 1;
            if let Some(v) = n.meta.get("verdict") {
                *verdicts.entry(v.clone()).or_insert(0) += 1;
            }
            if n.meta.contains_key("idx") {
                idxs.push(num(n, "idx"));
            }
            all_local &= n.standing == Standing::Local;
        }
    }
    let join = |m: &BTreeMap<&str, usize>| {
        m.iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut fields = vec![
        ("members".to_string(), members.len().to_string()),
        ("standing counts".into(), join(&standings)),
    ];
    if !verdicts.is_empty() {
        let v: BTreeMap<&str, usize> = verdicts.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        fields.push(("verdicts".into(), join(&v)));
    }
    let ranges = match (idxs.iter().min(), idxs.iter().max()) {
        (Some(a), Some(b)) => format!("#{}-#{}", idx(*a), idx(*b)),
        _ => "none (unsigned rows)".into(),
    };
    fields.push(("index ranges".into(), free(&ranges)));
    fields.push(("show alone".into(), free(cmd)));
    let mut t = vec!["not shown".to_string()];
    if all_local {
        t.push("unsigned".into());
    }
    t.extend(tags.iter().map(|s| (*s).to_string()));
    let class = if all_local {
        Class::Local
    } else {
        Class::Signed
    };
    for m in &members {
        g.nodes.remove(m);
    }
    let set: BTreeSet<&String> = members.iter().collect();
    g.edges
        .retain(|(_, a, b), _| !set.contains(a) && !set.contains(b));
    g.nodes.insert(
        id.clone(),
        ND {
            kind: NodeKind::Aggregate,
            stage,
            standing: Standing::NotShown,
            label: S::fill(S::L_AGG, &[&members.len().to_string(), noun]),
            rlabel: None,
            tags: t,
            fields,
            ev: BTreeSet::new(),
            local_time: None,
            seq: None,
            meta: {
                let mut m = BTreeMap::from([("owner", sibling.clone().unwrap_or_default())]);
                if let Some(i) = idxs.iter().min() {
                    m.insert("seqidx", i.to_string());
                }
                m
            },
        },
    );
    if let Some(s) = sibling.filter(|s| g.nodes.contains_key(s)) {
        g.edges
            .insert((EdgeKind::Folds, id.clone(), s), (Basis::Members, class));
    }
    f.nodes += members.len() as u32;
    for m in members {
        f.map.insert(m, id.clone());
    }
}

fn claim_node(g: &G, cid: Option<&String>) -> Option<String> {
    g.nodes
        .iter()
        .find(|(_, n)| {
            n.kind == NodeKind::Claim && cid.is_none_or(|c| n.meta.get("cid") == Some(c))
        })
        .map(|(id, _)| id.clone())
}

/// File subjects: occurrences and locations at other paths fold into one aggregate per claim (§4.6).
pub(crate) fn other_files(g: &mut G, f: &mut FoldMap, cmd: &str) {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in sorted_ids(g, |n| n.meta.contains_key("other_file")) {
        let c = g.nodes[&id].meta.get("claim").cloned().unwrap_or_default();
        by.entry(c).or_default().push(id);
    }
    for (c, members) in by {
        let sib = claim_node(g, Some(&c));
        aggregate(
            g,
            f,
            members,
            Stage::Found,
            "other_files",
            "places in other files",
            sib,
            cmd,
            &[],
        );
    }
}

/// A claim and a session that only the folded uses reached are not held either; they count as folded.
fn prune_unused_origins(g: &mut G, f: &mut FoldMap) {
    let agg = g
        .nodes
        .iter()
        .find(|(id, _)| id.starts_with("agg:found:use_cap:"))
        .map(|(id, _)| id.clone());
    let Some(agg) = agg else { return };
    for kind in [NodeKind::Claim, NodeKind::Session] {
        let dead: Vec<String> =
            g.nodes
                .iter()
                .filter(|(id, n)| {
                    // A claim whose only edge left is its `made_in`; a session with no edge left.
                    n.kind == kind
                        && g.edges.keys().filter(|(_, a, b)| a == *id || b == *id).all(
                            |(k, a, _)| {
                                kind == NodeKind::Claim && *k == EdgeKind::MadeIn && a == *id
                            },
                        )
                })
                .map(|(id, _)| id.clone())
                .collect();
        for id in dead {
            g.nodes.remove(&id);
            g.edges.retain(|(_, a, b), _| *a != id && *b != id);
            f.nodes += 1;
            f.map.insert(id, agg.clone());
        }
    }
}

pub(crate) fn apply(g: &mut G, max: usize, cmd: &str, f: &mut FoldMap) -> Result<(), LineageError> {
    // 1. occurrences of one claim in one artifact kind beyond the first 12 (by id)
    if g.nodes.len() > max {
        let mut by: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for id in sorted_ids(g, |n| n.kind == NodeKind::Occurrence) {
            let n = &g.nodes[&id];
            let k = (
                n.meta.get("claim").cloned().unwrap_or_default(),
                n.meta.get("akind").cloned().unwrap_or_default(),
            );
            by.entry(k).or_default().push(id);
        }
        for (_, ids) in by {
            if ids.len() > 12 {
                let sib = ids.get(11).cloned();
                aggregate(
                    g,
                    f,
                    ids[12..].to_vec(),
                    Stage::Found,
                    "occurrence_cap",
                    "occurrences",
                    sib,
                    cmd,
                    &[],
                );
            }
        }
    }
    // 2. repeats in later sessions beyond the 8 newest
    if g.nodes.len() > max {
        let mut ids = sorted_ids(g, |n| {
            n.kind == NodeKind::Verdict && n.stage == Stage::Output
        });
        ids.sort_by_key(|id| std::cmp::Reverse(num(&g.nodes[id], "idx")));
        let kept: Vec<&String> = ids.iter().take(8).collect();
        let sib = kept.last().map(|s| (*s).clone());
        let rest: Vec<String> = ids
            .iter()
            .skip(8)
            .filter(|id| !contradicted(&g.nodes[*id]))
            .cloned()
            .collect();
        aggregate(
            g,
            f,
            rest,
            Stage::Output,
            "seen_again_cap",
            "later verdicts",
            sib,
            cmd,
            &["same text hash"],
        );
    }
    // 3. grounding uses beyond the 20 newest, per session
    if g.nodes.len() > max {
        let mut ids = sorted_ids(g, |n| n.kind == NodeKind::Use);
        ids.sort_by_key(|id| std::cmp::Reverse(num(&g.nodes[id], "idx")));
        let sib = ids.get(19).cloned().or_else(|| {
            g.nodes
                .iter()
                .find(|(_, n)| n.kind == NodeKind::Source)
                .map(|(i, _)| i.clone())
        });
        let rest: Vec<&String> = ids
            .iter()
            .skip(20)
            .filter(|id| !contradicted(&g.nodes[*id]))
            .collect();
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for id in &rest {
            let s = g.nodes[*id]
                .meta
                .get("session")
                .cloned()
                .unwrap_or_default();
            by.entry(s).or_default().push((*id).clone());
        }
        // One node per session, as written; when that still does not fit, one node for all of them.
        if g.nodes.len() - rest.len() + by.len() > max {
            by = BTreeMap::from([(String::new(), rest.iter().map(|s| (*s).clone()).collect())]);
        }
        for (_, m) in by {
            aggregate(
                g,
                f,
                m,
                Stage::Found,
                "use_cap",
                "grounding checks",
                sib.clone(),
                cmd,
                &[],
            );
        }
        prune_unused_origins(g, f);
    }
    // 4. checks of one declaration on one route beyond the 5 newest, one node per rule; leaks stay
    if g.nodes.len() > max {
        let mut by: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for id in sorted_ids(g, |n| n.kind == NodeKind::Check) {
            let n = &g.nodes[&id];
            by.entry((
                n.meta.get("decl").cloned().unwrap_or_default(),
                n.meta.get("route").cloned().unwrap_or_default(),
            ))
            .or_default()
            .push(id);
        }
        for ((decl, _), mut ids) in by {
            ids.sort_by_key(|id| std::cmp::Reverse(num(&g.nodes[id], "idx")));
            let mut per_rule: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for id in ids.iter().skip(5) {
                let rule = g.nodes[id].meta.get("rule").cloned().unwrap_or_default();
                if rule == "leak_tagged" || rule == "leak_marker" {
                    continue;
                }
                per_rule.entry(rule).or_default().push(id.clone());
            }
            for (_, m) in per_rule {
                aggregate(
                    g,
                    f,
                    m,
                    Stage::Action,
                    "check_cap",
                    "earlier checks",
                    Some(format!("decl:{decl}")),
                    cmd,
                    &[],
                );
            }
        }
    }
    // 5. the oldest verdicts that are not CONTRADICTED
    if g.nodes.len() > max {
        let mut cands = sorted_ids(g, |n| n.kind == NodeKind::Verdict && !contradicted(n));
        cands.sort_by_key(|id| num(&g.nodes[id], "idx"));
        let mut k = 0;
        while k < cands.len() {
            k += 1;
            let stages: BTreeSet<Stage> = cands[..k].iter().map(|c| g.nodes[c].stage).collect();
            if g.nodes.len() - k + stages.len() <= max {
                break;
            }
        }
        let sib = claim_node(g, None);
        let mut by: BTreeMap<Stage, Vec<String>> = BTreeMap::new();
        for c in &cands[..k] {
            by.entry(g.nodes[c].stage).or_default().push(c.clone());
        }
        for (st, m) in by {
            aggregate(
                g,
                f,
                m,
                st,
                "verdict_chain_cap",
                "earlier verdicts",
                sib.clone(),
                cmd,
                &[],
            );
        }
    }
    if g.nodes.len() > max {
        return Err(LineageError::OverCap {
            kept: g.nodes.len() as u32,
        });
    }
    Ok(())
}
