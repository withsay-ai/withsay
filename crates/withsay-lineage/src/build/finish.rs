//! Folding, ordering, rows, evidence numbering and the single rendering of every text slot.
use super::*;
use crate::fold::{self, FoldMap};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone)]
enum Ek {
    S(usize),
    L(String),
}

fn has_free(s: &str) -> bool {
    s.contains("\u{1}F")
}

impl<'a> Bld<'a> {
    /// Log lines that did not decode: evidence rows of kind `unreadable`, never skipped (at most 50).
    fn unreadable(&self) -> Vec<usize> {
        self.cx
            .fx
            .f
            .iter()
            .enumerate()
            .filter(|(_, f)| f.st.is_none())
            .map(|(p, _)| p)
            .take(50)
            .collect()
    }

    pub(super) fn unreadable_nodes(&self) -> Vec<usize> {
        self.unreadable()
    }

    fn ev_keys(&self) -> BTreeSet<Ek> {
        let mut k = BTreeSet::new();
        for (id, n) in &self.g.nodes {
            k.extend(n.ev.iter().map(|&p| Ek::S(p)));
            if n.local_time.is_some() {
                k.insert(Ek::L(id.clone()));
            }
        }
        k.extend(self.unreadable().into_iter().map(Ek::S));
        k
    }

    fn evidence_row(&self, k: &Ek, n: u32, res: &Res) -> Evidence {
        match k {
            Ek::S(p) => {
                let f = &self.cx.fx.f[*p];
                let i = f.e.index;
                let t = f.time.map(hyg);
                Evidence {
                    n,
                    class: Class::Signed,
                    index: Some(if res.redact { res.rank(i) } else { i }),
                    receipt: Some(f.e.hash.clone()),
                    kind: f.ev_kind().into(),
                    time: t.map(|t| {
                        if res.redact {
                            text::day(&t).to_string()
                        } else {
                            t
                        }
                    }),
                    time_basis: f.basis,
                    chain: self.cx.chain(i),
                }
            }
            Ek::L(id) => {
                let t = self.g.nodes.get(id).and_then(|n| n.local_time.clone());
                Evidence {
                    n,
                    class: Class::Local,
                    index: None,
                    receipt: None,
                    kind: "occurrence".into(),
                    time: t.map(|t| {
                        if res.redact {
                            text::day(&t).to_string()
                        } else {
                            t
                        }
                    }),
                    time_basis: TimeBasis::Inherited,
                    chain: Chain::Unsigned,
                }
            }
        }
    }

    fn input(&self, since: &Option<String>) -> Input {
        let cx = &self.cx;
        let o = cx.o;
        let mut rows = Vec::new();
        if let Some(l) = cx.local {
            let mut occ: Vec<&Occurrence> = l.occurrences.iter().collect();
            occ.sort_by_key(|r| {
                (
                    r.id,
                    r.claim_id.clone(),
                    r.locator.clone(),
                    r.byte_start,
                    r.byte_end,
                    r.first_seen.clone(),
                    format!("{:?}", r.stage),
                    r.derived_from,
                )
            });
            for r in occ {
                rows.extend_from_slice(
                    format!(
                        "{}\0{}\0{:?}\0{}\0{}\0{}\0{}\0{:?}\0{}\0{}\n",
                        r.id.map_or(String::new(), |i| i.to_string()),
                        r.claim_id,
                        r.artifact_kind,
                        r.locator,
                        r.byte_start.map_or(String::new(), |x| x.to_string()),
                        r.byte_end.map_or(String::new(), |x| x.to_string()),
                        r.similarity,
                        r.stage,
                        r.first_seen,
                        r.derived_from.map_or(String::new(), |x| x.to_string()),
                    )
                    .as_bytes(),
                );
            }
            let mut st: Vec<_> = l.strikes.iter().collect();
            st.sort_by(|a, b| (a.1, &a.0, a.2 as u8).cmp(&(b.1, &b.0, b.2 as u8)));
            for (e, i, s) in st {
                rows.extend_from_slice(format!("{e}\0{i}\0{s:?}\n").as_bytes());
            }
        }
        let hashes: String = cx.entries.iter().map(|e| format!("{}\n", e.hash)).collect();
        let cp = format!(
            "{}\n{}\n{}\n",
            cx.v.checkpoints,
            cx.v.unchecked_tail,
            cx.v.state.as_str()
        );
        Input {
            origin: if cx.redact {
                None
            } else {
                cx.fx
                    .f
                    .iter()
                    .find_map(|f| f.st.map(|s| hyg(&s.predicate.ledger.origin)))
            },
            entries: cx.entries.len() as u64,
            log_sha256: sha256_hex(hashes.as_bytes()),
            checkpoints_sha256: sha256_hex(cp.as_bytes()),
            local_sha256: cx.local.map(|_| sha256_hex(&rows)),
            since: since.clone(),
            signed_only: cx.local.is_none(),
            redacted: cx.redact,
            redacted_by: o.redact,
            max_nodes: o.max_nodes,
        }
    }

    fn ledger(&self) -> LedgerState {
        let v = self.cx.v;
        LedgerState {
            verify: v.state,
            failures: v
                .failures
                .iter()
                .take(20)
                .map(|f| Failure {
                    step: f.step,
                    at: hyg(&f.at),
                    message: if self.cx.redact {
                        String::new()
                    } else {
                        cut(&hyg(&f.message), 200)
                    },
                })
                .collect(),
            checkpoints: v.checkpoints,
            unchecked_tail: v.unchecked_tail,
            anchor: Anchor {
                git_remote: if v.git_remote {
                    GitRemote::NotChecked
                } else {
                    GitRemote::None
                },
                rekor: v.rekor,
            },
        }
    }

    pub(super) fn finish_overview(
        &mut self,
        s: &Subject,
        rows: Vec<(SubjectRow, String)>,
        statement: String,
        unreadable: Vec<usize>,
    ) -> Result<Doc, LineageError> {
        let redact = self.cx.redact;
        let mut ranks: Vec<u64> = rows
            .iter()
            .flat_map(|r| [r.0.first_seq, r.0.last_seq])
            .collect();
        ranks.extend(unreadable.iter().map(|&p| self.cx.idx(p)));
        ranks.sort_unstable();
        ranks.dedup();
        let mut res = Res::new(redact, ranks);
        for (r, rl) in &rows {
            res.scan(&r.id);
            res.scan(if redact { rl } else { &r.label });
        }
        let subjects = rows
            .iter()
            .map(|(r, rl)| SubjectRow {
                kind: r.kind,
                id: res.out(&r.id).unwrap_or_default(),
                label: cut(
                    &res.out(if redact { rl } else { &r.label })
                        .unwrap_or_default(),
                    80,
                ),
                status: r.status,
                statement: res.out(&r.statement).unwrap_or_default(),
                first_seq: if redact {
                    res.rank(r.first_seq)
                } else {
                    r.first_seq
                },
                last_seq: if redact {
                    res.rank(r.last_seq)
                } else {
                    r.last_seq
                },
                receipts: r.receipts,
                last_time: r.last_time.as_ref().and_then(|t| res.out(t)),
                time_basis: r.time_basis,
            })
            .collect();
        let mut keys: Vec<Ek> = unreadable.into_iter().map(Ek::S).collect();
        keys.sort();
        let evidence = keys
            .iter()
            .enumerate()
            .map(|(n, k)| self.evidence_row(k, n as u32, &res))
            .collect();
        let _ = s;
        Ok(Doc {
            schema: SCHEMA.into(),
            generator: self.cx.o.generator.clone(),
            subject: Subject {
                kind: SubjectKind::Overview,
                id: "overview".into(),
                label: "this ledger".into(),
                query: None,
            },
            input: self.input(&self.cx.o.since.clone()),
            ledger: self.ledger(),
            status: Status::Overview,
            statement: res.out(&statement).unwrap_or_default(),
            subjects,
            nodes: Vec::new(),
            edges: Vec::new(),
            evidence,
            story: Vec::new(),
            folded: Folded {
                nodes: 0,
                evidence: 0,
            },
        })
    }

    pub(super) fn finish(mut self, s: &Subject, d: Done) -> Result<Doc, LineageError> {
        let o = self.cx.o;
        let redact = self.cx.redact;
        let cmd = format!("withsay lineage {} --max-nodes 2000", hyg(&s.id));
        let ev_before = self.ev_keys().len();
        let mut fo = FoldMap::default();
        let before: BTreeMap<String, BTreeSet<usize>> = self
            .g
            .nodes
            .iter()
            .map(|(k, n)| (k.clone(), n.ev.clone()))
            .collect();
        if !o.bundle {
            if s.kind == SubjectKind::File {
                fold::other_files(&mut self.g, &mut fo, &cmd);
            }
            fold::apply(&mut self.g, o.max_nodes as usize, &cmd, &mut fo)?;
        }
        let g = &mut self.g;
        let ids: BTreeSet<String> = g.nodes.keys().cloned().collect();
        g.edges
            .retain(|(_, a, b), _| ids.contains(a) && ids.contains(b));
        // A route (and a declaration) cites every check made on it. The checks that were folded are
        // not held by the page, so their receipts are not cited from here either: `folded.evidence`
        // counts them, and the aggregate node names their index range.
        let held: BTreeSet<usize> = g
            .nodes
            .values()
            .filter(|n| !matches!(n.kind, NodeKind::Route | NodeKind::Declaration))
            .flat_map(|n| n.ev.iter().copied())
            .collect();
        let dropped: BTreeSet<usize> = fo
            .map
            .keys()
            .filter_map(|k| before.get(k))
            .flatten()
            .copied()
            .filter(|p| !held.contains(p))
            .collect();
        // §14.2 item 15: a receipt whose time is inherited or missing is drawn with the tag
        // `derived time`; a missing time reads "no time recorded", never 1970.
        for n in g.nodes.values_mut() {
            if !matches!(
                n.kind,
                NodeKind::Verdict
                    | NodeKind::Erratum
                    | NodeKind::Act
                    | NodeKind::Check
                    | NodeKind::Use
            ) {
                continue;
            }
            let Some(&p) = n.ev.iter().next() else {
                continue;
            };
            let basis = self.cx.fx.f[p].basis;
            if basis != TimeBasis::Probe {
                n.tags.push("derived time".into());
            }
            if basis == TimeBasis::None {
                n.fields.push(("time".into(), "no time recorded".into()));
            }
        }
        for n in g.nodes.values_mut() {
            if matches!(n.kind, NodeKind::Route | NodeKind::Declaration) {
                let kept: BTreeSet<usize> = n.ev.difference(&dropped).copied().collect();
                if !kept.is_empty() {
                    n.ev = kept;
                }
            }
        }
        let keys = self.ev_keys();
        let folded = Folded {
            nodes: fo.nodes,
            evidence: (ev_before - keys.len()) as u32,
        };
        // seq ---------------------------------------------------------------------------------
        let cx = &self.cx;
        let g = &self.g;
        let min_idx = |n: &ND| n.ev.iter().map(|&p| cx.idx(p)).min();
        let mut times: Vec<(&str, u64)> = g
            .nodes
            .values()
            .flat_map(|n| n.ev.iter().copied())
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .filter_map(|p| {
                let f = &cx.fx.f[p];
                (f.basis != TimeBasis::None)
                    .then(|| f.time.map(|t| (t, f.e.index)))
                    .flatten()
            })
            .collect();
        times.sort();
        let mut pmax = Vec::with_capacity(times.len());
        let mut m = 0;
        for (_, i) in &times {
            m = m.max(*i);
            pmax.push(m);
        }
        let claim_floor: BTreeMap<&str, u64> = g
            .nodes
            .values()
            .filter(|n| n.kind == NodeKind::Claim)
            .filter_map(|n| Some((n.meta.get("cid")?.as_str(), min_idx(n)?)))
            .collect();
        let any_floor = claim_floor.values().copied().min().unwrap_or(0);
        let mut seq: BTreeMap<&str, u64> = BTreeMap::new();
        for (id, n) in &g.nodes {
            if n.kind == NodeKind::Gap || n.kind == NodeKind::Aggregate {
                continue;
            }
            let v = if let Some(s) = n.seq {
                s
            } else if let Some(fs) = &n.local_time {
                let k = times.partition_point(|(t, _)| *t <= fs.as_str());
                let cand = if k == 0 { 0 } else { pmax[k - 1] };
                let floor = n
                    .meta
                    .get("claim")
                    .and_then(|c| claim_floor.get(c.as_str()))
                    .copied()
                    .unwrap_or(any_floor);
                cand.max(floor)
            } else {
                min_idx(n).unwrap_or(0)
            };
            seq.insert(id, v);
        }
        for (id, n) in &g.nodes {
            if n.kind == NodeKind::Aggregate {
                let v = n
                    .meta
                    .get("seqidx")
                    .and_then(|x| x.parse().ok())
                    .or_else(|| {
                        n.meta
                            .get("owner")
                            .and_then(|o| seq.get(o.as_str()).copied())
                    })
                    .unwrap_or(0);
                seq.insert(id, v);
            }
        }
        for (id, n) in &g.nodes {
            if n.kind == NodeKind::Gap {
                let v = match n.meta.get("owner") {
                    Some(o) => seq.get(o.as_str()).copied().unwrap_or(0),
                    None => g
                        .edges
                        .keys()
                        .filter(|(k, _, b)| *k == EdgeKind::Gap && b == id)
                        .filter_map(|(_, a, _)| seq.get(a.as_str()).copied())
                        .min()
                        .unwrap_or(0),
                };
                seq.insert(id, v);
            }
        }
        // order -------------------------------------------------------------------------------
        let mut order: Vec<&String> = g.nodes.keys().collect();
        let cl: BTreeMap<&String, String> = order.iter().map(|id| (*id, text::clear(id))).collect();
        // Ties on `seq` and stage break by label for places (a path and a byte range), not by id hash, so
        // the order does not depend on where the repository was checked out; every other node breaks by id.
        let place = |id: &String| {
            let n = &g.nodes[id];
            matches!(n.kind, NodeKind::Location | NodeKind::Occurrence)
                .then(|| n.label.as_str())
                .unwrap_or("")
        };
        order.sort_by(|a, b| {
            (seq[a.as_str()], g.nodes[*a].stage, place(a), &cl[*a]).cmp(&(
                seq[b.as_str()],
                g.nodes[*b].stage,
                place(b),
                &cl[*b],
            ))
        });
        let pos: BTreeMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        // rows: next free row in the stage column, at or below every node with an edge into it
        let n = order.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (_, a, b) in g.edges.keys() {
            let (pa, pb) = (pos[a.as_str()], pos[b.as_str()]);
            if pa != pb {
                preds[pb].push(pa);
                succs[pa].push(pb);
            }
        }
        let mut indeg: Vec<usize> = preds.iter().map(Vec::len).collect();
        let mut ready: BinaryHeap<Reverse<usize>> =
            (0..n).filter(|&i| indeg[i] == 0).map(Reverse).collect();
        let mut rows = vec![0u32; n];
        let mut placed = vec![false; n];
        let mut col = [1u32; 5];
        let mut left = n;
        while left > 0 {
            let i = match ready.pop() {
                Some(Reverse(i)) => i,
                None => (0..n).find(|&i| !placed[i]).unwrap_or(0), // a cycle: place the first unplaced node
            };
            if placed[i] {
                continue;
            }
            let st = g.nodes[order[i]].stage as usize;
            let floor = preds[i]
                .iter()
                .filter(|&&p| placed[p])
                .map(|&p| rows[p])
                .max()
                .unwrap_or(1);
            rows[i] = col[st].max(floor);
            col[st] = rows[i] + 1;
            placed[i] = true;
            left -= 1;
            for &t in &succs[i] {
                indeg[t] = indeg[t].saturating_sub(1);
                if indeg[t] == 0 && !placed[t] {
                    ready.push(Reverse(t));
                }
            }
        }
        // evidence ------------------------------------------------------------------------------
        let mut evk: Vec<Ek> = keys.into_iter().collect();
        let sortkey = |k: &Ek| match k {
            Ek::S(p) => (false, cx.idx(*p), 0u8, String::new()),
            // unsigned rows follow the order of the nodes they belong to, not their id hash
            Ek::L(id) => (
                true,
                pos.get(id.as_str()).map_or(0, |&p| p as u64),
                1u8,
                String::new(),
            ),
        };
        evk.sort_by_key(sortkey);
        let ranks: Vec<u64> = evk
            .iter()
            .filter_map(|k| {
                if let Ek::S(p) = k {
                    Some(cx.idx(*p))
                } else {
                    None
                }
            })
            .collect();
        let numbering: BTreeMap<&Ek, u32> =
            evk.iter().enumerate().map(|(i, k)| (k, i as u32)).collect();
        let mut res = Res::new(redact, ranks);
        // names, in document order
        if redact {
            for id in &order {
                let n = &g.nodes[*id];
                res.scan(id);
                res.scan(n.rlabel.as_deref().unwrap_or(&n.label));
                for (_, v) in n.fields.iter().filter(|(_, v)| !has_free(v)) {
                    res.scan(v);
                }
            }
            for (t, _) in &self.story.0 {
                if !has_free(t) {
                    res.scan(t);
                }
            }
            res.scan(&d.subject_id);
            res.scan(&d.subject_rlabel);
        }
        let out = |s: &str| res.out(s).unwrap_or_default();
        let nodes: Vec<Node> = order
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let n = &g.nodes[*id];
                let label = res
                    .out(if redact {
                        n.rlabel.as_deref().unwrap_or(&n.label)
                    } else {
                        &n.label
                    })
                    .unwrap_or_else(|| n.kind.as_str().to_string());
                let mut evid: Vec<u32> = n.ev.iter().map(|&p| numbering[&Ek::S(p)]).collect();
                if n.local_time.is_some() {
                    evid.push(numbering[&Ek::L((*id).clone())]);
                }
                evid.sort_unstable();
                evid.dedup();
                let sq = seq[id.as_str()];
                Node {
                    id: out(id),
                    kind: n.kind,
                    stage: n.stage,
                    standing: n.standing,
                    seq: if redact { res.rank(sq) } else { sq },
                    row: rows[i],
                    label: cut(&label, 80),
                    tags: n.tags.clone(),
                    fields: n
                        .fields
                        .iter()
                        .filter_map(|(k, v)| Some((k.clone(), res.out(v)?)))
                        .collect(),
                    evidence: evid,
                }
            })
            .collect();
        // edges ---------------------------------------------------------------------------------
        #[allow(clippy::type_complexity)]
        let mut es: Vec<(&(EdgeKind, String, String), &(Basis, Class))> = g.edges.iter().collect();
        es.sort_by(|a, b| {
            let k = |e: &(&(EdgeKind, String, String), &(Basis, Class))| {
                (
                    seq[e.0.1.as_str()],
                    seq[e.0.2.as_str()],
                    e.0.0.as_str(),
                    pos[e.0.1.as_str()],
                    pos[e.0.2.as_str()],
                )
            };
            k(a).cmp(&k(b))
        });
        let edges: Vec<Edge> = es
            .iter()
            .enumerate()
            .map(|(i, (k, v))| Edge {
                id: format!("e{i}"),
                kind: k.0,
                from: out(&k.1),
                to: out(&k.2),
                basis: v.0,
                class: v.1,
            })
            .collect();
        let evidence: Vec<Evidence> = evk
            .iter()
            .enumerate()
            .map(|(i, k)| self.evidence_row(k, i as u32, &res))
            .collect();
        // story -----------------------------------------------------------------------------------
        let mut story = Vec::new();
        for (t, ns) in &self.story.0 {
            let Some(text) = res.out(t) else { continue };
            let mut nn: Vec<String> = Vec::new();
            for id in ns {
                let id = fo.map.get(id).unwrap_or(id);
                if g.nodes.contains_key(id) {
                    let r = out(id);
                    if !nn.contains(&r) {
                        nn.push(r);
                    }
                }
            }
            if !nn.is_empty() {
                story.push(Step {
                    n: story.len() as u32 + 1,
                    text,
                    nodes: nn,
                });
            }
        }
        let label = if redact {
            out(&d.subject_rlabel)
        } else {
            cut(&d.subject_label, 80)
        };
        Ok(Doc {
            schema: SCHEMA.into(),
            generator: o.generator.clone(),
            subject: Subject {
                kind: s.kind,
                id: out(&d.subject_id),
                label,
                query: if redact {
                    None
                } else {
                    s.query.as_deref().map(|q| cut(&hyg(q), 200))
                },
            },
            input: self.input(&o.since),
            ledger: self.ledger(),
            status: d.status,
            statement: out(&d.statement),
            subjects: Vec::new(),
            nodes,
            edges,
            evidence,
            story,
            folded,
        })
    }
}
