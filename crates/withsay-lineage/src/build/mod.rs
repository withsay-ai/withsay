//! The graph builder (§4, §5, §6). Pure: no I/O, no clock, `BTreeMap` only.
//!
//! Shape: `Bld` collects drafts (`G`) whose texts are slots (see `text`), `fold` applies the §6.3 caps,
//! and `finish` orders, lays out rows, numbers the evidence and renders every slot once.
use crate::facts::{Facts, sha_label};
use crate::idx::Idx;
use crate::model::*;
use crate::resolve::{claim_label, file_claims, norm_path, short, source_label, source_name};
use crate::strings as S;
use crate::text::{self, Cat, Res, clean, cut, free, hyg, idx, key, name, time};
use crate::{Doc, Entry, GAP_TEXT, LineageError, Local, Options, Verified, WITHHELD_GAP_TEXT};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use withsay_core::{ErratumAction, Occurrence, StrikeState, Verdict, sha256_hex};

mod finish;
mod source;
mod withheld;

pub(crate) struct ND {
    pub kind: NodeKind,
    pub stage: Stage,
    pub standing: Standing,
    pub label: String,
    pub rlabel: Option<String>,
    pub tags: Vec<String>,
    pub fields: Vec<(String, String)>,
    pub ev: BTreeSet<usize>,
    pub local_time: Option<String>,
    pub seq: Option<u64>,
    pub meta: BTreeMap<&'static str, String>,
}

#[derive(Default)]
pub(crate) struct G {
    pub nodes: BTreeMap<String, ND>,
    pub edges: BTreeMap<(EdgeKind, String, String), (Basis, Class)>,
    pub excluded: BTreeSet<usize>,
}

struct Story(Vec<(String, Vec<String>)>);

struct Cx<'a> {
    ix: &'a Idx<'a>,
    fx: &'a Facts<'a>,
    entries: &'a [Entry],
    local: Option<&'a Local>,
    occs: BTreeMap<&'a str, Vec<&'a Occurrence>>,
    occ_by_id: BTreeMap<i64, &'a Occurrence>,
    strikes: BTreeMap<i64, Vec<(&'a str, StrikeState)>>,
    v: &'a Verified,
    o: &'a Options,
    root: Option<&'a Path>,
    tail_from: Option<u64>,
    redact: bool,
}

pub(crate) fn vword(v: Verdict) -> &'static str {
    match v {
        Verdict::Verified => "VERIFIED",
        Verdict::Contradicted => "CONTRADICTED",
        Verdict::Unverifiable => "UNVERIFIABLE",
        Verdict::Stale => "STALE",
    }
}

/// The withdrawn-source check a control check belongs to: of the non-control receipts of the same route (kind, name,
/// output hash) and the same probe start, the nearest earlier one in the ledger, else the nearest later one. One
/// request writes a route's withdrawn receipt and then its control receipt, so the nearest earlier match is its own;
/// a start time alone is not unique to a request, two checks of one route can start in the same second.
pub(crate) fn control_partner(fx: &Facts, checks: &[usize], control: usize) -> Option<usize> {
    let rc = fx.f[control].rev().filter(|r| r.control)?;
    let at = fx.f[control].e.index;
    let same: Vec<usize> = checks
        .iter()
        .copied()
        .filter(|&w| {
            fx.f[w].rev().is_some_and(|rw| {
                !rw.control
                    && (rw.route_kind, rw.route_name, rw.route_sha, rw.started)
                        == (rc.route_kind, rc.route_name, rc.route_sha, rc.started)
            })
        })
        .collect();
    let index = |w: &usize| fx.f[*w].e.index;
    same.iter()
        .filter(|w| index(w) < at)
        .max_by_key(|w| index(w))
        .or_else(|| {
            same.iter()
                .filter(|w| index(w) > at)
                .min_by_key(|w| index(w))
        })
        .copied()
}

pub(crate) fn h16(parts: &[&str]) -> String {
    sha256_hex(parts.join("\0").as_bytes())[..16].to_string()
}

fn pl(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn state_word(s: StrikeState) -> &'static str {
    match s {
        StrikeState::Proposed => "proposed",
        StrikeState::Applied => "applied",
        StrikeState::Declined => "declined",
        StrikeState::Withdrawn => "taken back",
    }
}

fn is_leak(r: Option<&str>) -> bool {
    matches!(r, Some("leak_tagged" | "leak_marker"))
}

impl<'a> Cx<'a> {
    fn chain(&self, i: u64) -> Chain {
        match self.v.state {
            VerifyState::NotRun => Chain::NotRun,
            st => {
                let failed =
                    st == VerifyState::Failed && self.v.first_failed_index.is_none_or(|f| i >= f);
                if failed {
                    Chain::Failed
                } else if self.tail_from.is_some_and(|t| i >= t) {
                    Chain::UncheckedTail
                } else {
                    Chain::Ok
                }
            }
        }
    }

    fn idx(&self, pos: usize) -> u64 {
        self.fx.f[pos].e.index
    }
}

struct Bld<'a> {
    cx: Cx<'a>,
    g: G,
    story: Story,
}

struct Done {
    status: Status,
    statement: String,
    subject_id: String,
    subject_label: String,
    subject_rlabel: String,
}

impl<'a> Bld<'a> {
    fn nd(
        &mut self,
        id: &str,
        kind: NodeKind,
        stage: Stage,
        standing: Standing,
        label: String,
    ) -> &mut ND {
        self.g.nodes.entry(id.to_string()).or_insert(ND {
            kind,
            stage,
            standing,
            label,
            rlabel: None,
            tags: Vec::new(),
            fields: Vec::new(),
            ev: BTreeSet::new(),
            local_time: None,
            seq: None,
            meta: BTreeMap::new(),
        })
    }

    fn edge(&mut self, kind: EdgeKind, from: &str, to: &str, basis: Basis, class: Class) {
        self.g
            .edges
            .insert((kind, from.to_string(), to.to_string()), (basis, class));
    }

    /// Window: a receipt older than `--since` is not drawn and is counted in the boundary node.
    fn take(&mut self, pos: usize) -> bool {
        let o = self.cx.o;
        if o.bundle {
            return true;
        }
        let Some(since) = o.since.as_deref() else {
            return true;
        };
        let since = since.get(..10).unwrap_or(since); // a day; a full timestamp is cut to its day
        let f = &self.cx.fx.f[pos];
        let out = f.time.is_some_and(|t| text::day(t) < since);
        if out {
            self.g.excluded.insert(pos);
        }
        !out
    }

    fn gap(&mut self, code: &str, owner: Option<&str>, stage: Stage) -> String {
        let id = match owner {
            Some(o) => format!("gap:{code}:{o}"),
            None => format!("gap:{code}"),
        };
        let txt = GAP_TEXT
            .iter()
            .chain(&WITHHELD_GAP_TEXT)
            .find(|g| g.0 == code)
            .map_or("", |g| g.1);
        let untested = matches!(code, "never_observed" | "never_reached");
        let standing = if untested {
            Standing::NotTested
        } else {
            Standing::NotRecorded
        };
        let label = format!("[ {} ]", code.replace('_', " "));
        let n = self.nd(&id, NodeKind::Gap, stage, standing, label);
        n.tags = vec![
            if untested {
                "not tested"
            } else {
                "not recorded"
            }
            .to_string(),
        ];
        n.fields = vec![("code".into(), code.into()), ("text".into(), txt.into())];
        if let Some(o) = owner {
            // Owners are node ids; the gap edge is drawn owner -> gap.
            n.meta.insert("owner", o.to_string());
            self.edge(EdgeKind::Gap, o, &id, Basis::None, Class::None);
        }
        id
    }

    // ---- claim closure ------------------------------------------------------------------------

    fn verdict_node(&mut self, pos: usize, stage: Stage, later: bool) -> String {
        let f = &self.cx.fx.f[pos];
        let i = f.e.index;
        let id = format!("verdict:{}", idx(i));
        let v = f.verdict().map_or("UNKNOWN", vword);
        let (reason, _) = clean(f.reason().unwrap_or(""));
        let mut fields = vec![("verdict".to_string(), v.to_string())];
        if let Some(r) = f.rule() {
            fields.push(("rule".into(), hyg(r)));
        }
        fields.push(("receipt".into(), f.e.hash.clone()));
        if let Some(p) = f.probe_kind() {
            fields.push(("probe".into(), free(&hyg(p))));
        }
        if later && let Some(s) = f.session() {
            fields.push(("session".into(), name(Cat::Session, &s)));
        }
        if f.reason().is_some() {
            fields.push(("reason".into(), free(&reason)));
        }
        let mut tags = vec![v.to_string()];
        if later {
            tags.push("same text hash".into());
        }
        let label = S::fill(if later { S::L_LATER } else { S::L_AT }, &[v, &idx(i)]);
        let n = self.nd(&id, NodeKind::Verdict, stage, Standing::Recorded, label);
        n.tags = tags;
        n.fields = fields;
        n.ev.insert(pos);
        n.meta.insert("idx", i.to_string());
        n.meta.insert("verdict", v.to_string());
        if let Some(s) = f.session() {
            n.meta.insert("session", s);
        }
        id
    }

    /// The claim node, its session and the block gap. `first` is the first verdict drawn for it.
    fn claim_head(&mut self, cid: &str, first: usize) -> (String, Option<String>) {
        let f = &self.cx.fx.f[first];
        let Some(c) = f.claim() else {
            return (String::new(), None);
        };
        let id = format!("claim:{}", key(Cat::Claim, &hyg(cid), &hyg(cid)));
        let (ex, hashed) = clean(&c.excerpt);
        let label = cut(&ex, 80);
        let mut fields = vec![
            ("type".to_string(), c.claim_type.as_str().to_string()),
            ("text hash".into(), sha_label(&c.text_sha256)),
            ("excerpt".into(), free(&ex)),
            ("claim id".into(), free(&hyg(cid))),
        ];
        let mut tags = vec![c.claim_type.as_str().to_string()];
        if hashed {
            tags.push("stored as a hash".into());
            fields[2].1 = free("stored as a hash");
        }
        let n = self.nd(
            &id,
            NodeKind::Claim,
            Stage::Origin,
            Standing::Recorded,
            label,
        );
        n.rlabel = Some(name(Cat::Claim, &hyg(cid)));
        n.tags = tags;
        n.fields = fields;
        n.ev.insert(first);
        n.meta.insert("cid", cid.to_string());
        let session = f.session().map(|s| {
            let sid = format!("session:{}", key(Cat::Session, &s, &s));
            let harness = c.source.harness.as_str();
            let sess = hyg(c.source.session.as_deref().unwrap_or(""));
            let label = format!("{harness} session {}", key(Cat::Session, &s, &sess));
            let n = self.nd(
                &sid,
                NodeKind::Session,
                Stage::Origin,
                Standing::Declared,
                label,
            );
            n.rlabel = Some(format!(
                "{harness} session {}",
                key(Cat::Session, &s, &sess)
            ));
            n.tags = vec!["declared".into()];
            n.fields = vec![
                ("harness".into(), harness.to_string()),
                ("session".into(), free(&sess)),
            ];
            n.ev.insert(first);
            sid
        });
        if let Some(s) = &session {
            self.edge(
                EdgeKind::MadeIn,
                &id,
                s,
                Basis::ClaimSourceSession,
                Class::Declared,
            );
        }
        if self.cx.ix.contradicted(cid) {
            self.gap("block_not_recorded", Some(&id), Stage::Output);
        }
        (id, session)
    }

    fn erratum_nodes(
        &mut self,
        cid: &str,
        claim_node: &str,
        vnodes: &[(usize, String)],
        co: &mut CO,
    ) {
        let eids: Vec<&str> = self
            .cx
            .ix
            .errata_of
            .get(cid)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        for eid in eids {
            let Some(ps) = self.cx.ix.errata.get(eid).cloned() else {
                continue;
            };
            let Some(st) = self.cx.ix.errata_state(eid) else {
                continue;
            };
            let word = if st.active {
                S::L_ACTIVE
            } else if st.taken_by == Some(ErratumAction::Withdraw) {
                S::L_TAKEN_BACK_WORD
            } else {
                S::L_UNDONE_WORD
            };
            let h = hyg(eid);
            let eslot = key(Cat::Erratum, &h, &h);
            let enode = format!("erratum:{eslot}");
            // Section 4.2: an erratum is built from its `create` receipt; without one there is nothing to draw.
            let Some(&create) = ps
                .iter()
                .find(|&&i| matches!(self.cx.fx.f[i].action(), Some(ErratumAction::Create)))
            else {
                continue;
            };
            if self.take(create) {
                let f = &self.cx.fx.f[create];
                let cites = f.erratum().map_or(String::new(), |e| sha_label(&e.receipt));
                let newest =
                    self.cx.fx.f[*ps.last().unwrap_or(&create)]
                        .action()
                        .map_or("create", |a| match a {
                            ErratumAction::Create => "create",
                            ErratumAction::Strike => "strike",
                            ErratumAction::Undo => "undo",
                            ErratumAction::Withdraw => "withdraw",
                        });
                let n = self.nd(
                    &enode,
                    NodeKind::Erratum,
                    Stage::Action,
                    Standing::Recorded,
                    format!("erratum {eslot} {word}"),
                );
                n.tags = vec![newest.into(), word.into()];
                n.fields = vec![
                    ("status".into(), word.into()),
                    ("cites".into(), cites),
                    ("erratum id".into(), free(&h)),
                ];
                n.ev.insert(create);
                if let Some(e) = self.cx.fx.f[create].erratum()
                    && let Some((_, vid)) = vnodes
                        .iter()
                        .find(|(p, _)| self.cx.fx.f[*p].e.hash == e.receipt)
                {
                    let vid = vid.clone();
                    self.edge(
                        EdgeKind::CorrectedBy,
                        &vid,
                        &enode,
                        Basis::ErratumReceipt,
                        Class::Signed,
                    );
                }
                for code in [
                    "inject_not_recorded",
                    "refusal_not_recorded",
                    "store_strike_not_recorded",
                ] {
                    self.gap(code, Some(&enode), Stage::Output);
                }
                co.errata.push((enode.clone(), eslot.clone(), st.active));
            } else {
                continue;
            }
            let _ = claim_node;
            // Acts: one node per strike, undo and withdraw receipt.
            let mut prev: Option<usize> = None;
            for &p in &ps {
                let this_prev = prev;
                prev = Some(p);
                let Some(a) = self.cx.fx.f[p].action() else {
                    continue;
                };
                if a == ErratumAction::Create || !self.take(p) {
                    continue;
                }
                let i = self.cx.idx(p);
                let act = format!("act:{}", idx(i));
                let f = &self.cx.fx.f[p];
                match a {
                    ErratumAction::Strike => {
                        // A strike lists the whole record after it, so only what the strike before it
                        // did not already hold is new; after an undo every location is a fresh one.
                        let prior: Vec<_> = this_prev
                            .filter(|&q| self.cx.fx.f[q].action() == Some(ErratumAction::Strike))
                            .and_then(|q| self.cx.fx.f[q].erratum())
                            .map(|e| e.locations.clone())
                            .unwrap_or_default();
                        let locs: Vec<_> = f
                            .erratum()
                            .map(|e| e.locations.clone())
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|l| !prior.contains(l))
                            .collect();
                        let n = self.nd(
                            &act,
                            NodeKind::Act,
                            Stage::Action,
                            Standing::Recorded,
                            S::fill(S::L_STRUCK, &[&locs.len().to_string()]),
                        );
                        n.tags = vec!["strike".into()];
                        n.fields = vec![
                            ("locations".into(), locs.len().to_string()),
                            ("receipt".into(), f.e.hash.clone()),
                        ];
                        n.ev.insert(p);
                        let mut ids = Vec::new();
                        for l in &locs {
                            ids.push(self.location_node(&act, p, l, cid));
                        }
                        co.strikes.push((act.clone(), ids));
                    }
                    ErratumAction::Undo => {
                        let n = self.nd(
                            &act,
                            NodeKind::Act,
                            Stage::Action,
                            Standing::Recorded,
                            S::L_UNDO.into(),
                        );
                        n.tags = vec!["undo".into()];
                        n.fields = vec![("receipt".into(), f.e.hash.clone())];
                        n.ev.insert(p);
                        let g = self.gap("undo_result_not_recorded", Some(&act), Stage::Output);
                        co.undos.push((act.clone(), g));
                    }
                    ErratumAction::Withdraw => {
                        let reason = clean(f.reason().unwrap_or("")).0;
                        let n = self.nd(
                            &act,
                            NodeKind::Act,
                            Stage::Action,
                            Standing::Recorded,
                            S::fill(S::L_TAKEN_BACK, &[&idx(i)]),
                        );
                        n.tags = vec!["withdraw".into()];
                        n.fields = vec![
                            ("reason".into(), free(&reason)),
                            ("receipt".into(), f.e.hash.clone()),
                        ];
                        n.ev.insert(p);
                        co.takes.push((act.clone(), i, reason));
                    }
                    ErratumAction::Create => {}
                }
                self.edge(
                    EdgeKind::Acted,
                    &enode,
                    &act,
                    Basis::ErratumId,
                    Class::Signed,
                );
            }
        }
    }

    fn location_node(
        &mut self,
        act: &str,
        pos: usize,
        l: &withsay_core::Location,
        cid: &str,
    ) -> String {
        let i = self.cx.idx(pos).to_string();
        let path = hyg(&norm_path(&l.path, self.cx.root));
        let range = l.byte_range.map(|r| format!("{}-{}", r[0], r[1]));
        let h = h16(&[&i, &path, range.as_deref().unwrap_or("")]);
        let id = format!("loc:{}", key(Cat::Loc, &h, &h));
        let label = match &range {
            Some(r) => format!("{} bytes {r}", name(Cat::File, &path)),
            None => name(Cat::File, &path),
        };
        let mut fields = vec![("path".to_string(), name(Cat::File, &path))];
        if let Some(r) = &range {
            fields.push(("byte range".into(), free(r)));
        }
        if let Some(h) = &l.pre_sha256 {
            fields.push(("pre sha256".into(), sha_label(h)));
        }
        if let Some(h) = &l.post_sha256 {
            fields.push(("post sha256".into(), sha_label(h)));
        }
        let n = self.nd(
            &id,
            NodeKind::Location,
            Stage::Output,
            Standing::Recorded,
            label,
        );
        n.rlabel = Some(name(Cat::File, &path));
        n.tags = vec!["strike".into()];
        n.fields = fields;
        n.ev.insert(pos);
        n.meta.insert("path", path);
        n.meta.insert("claim", cid.to_string());
        if let Some(r) = range {
            n.meta.insert("range", r);
        }
        self.edge(
            EdgeKind::StruckAt,
            act,
            &id,
            Basis::Locations,
            Class::Signed,
        );
        id
    }

    fn occurrence_node(&mut self, o: &Occurrence) -> String {
        let loc = hyg(&norm_path(&o.locator, self.cx.root));
        let range = match (o.byte_start, o.byte_end) {
            (Some(a), Some(b)) => Some(format!("{a}-{b}")),
            _ => None,
        };
        let kind = serde_json::to_value(o.artifact_kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let st = serde_json::to_value(o.stage)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let h = h16(&[
            &o.claim_id,
            &kind,
            &o.locator,
            &o.byte_start.map_or(String::new(), |x| x.to_string()),
            &o.byte_end.map_or(String::new(), |x| x.to_string()),
        ]);
        let id = format!("occ:{}", key(Cat::Occ, &h, &h));
        let label = match &range {
            Some(r) => format!("{} bytes {r}", name(Cat::File, &loc)),
            None => name(Cat::File, &loc),
        };
        let mut fields = vec![
            ("artifact kind".to_string(), kind.clone()),
            ("locator".into(), name(Cat::File, &loc)),
        ];
        if let Some(r) = &range {
            fields.push(("byte range".into(), free(r)));
        }
        fields.push(("stage".into(), st));
        fields.push(("first seen".into(), time(&hyg(&o.first_seen))));
        fields.push(("placed".into(), S::L_UNSIGNED_CLOCK.into()));
        if let Some(rows) = o.id.and_then(|i| self.cx.strikes.get(&i)) {
            let words: Vec<_> = rows.iter().map(|(_, s)| state_word(*s)).collect();
            fields.push(("strike state".into(), words.join(", ")));
        }
        let fs = hyg(&o.first_seen);
        let n = self.nd(
            &id,
            NodeKind::Occurrence,
            Stage::Found,
            Standing::Local,
            label,
        );
        n.rlabel = Some(name(Cat::File, &loc));
        n.tags = vec![kind.clone(), "unsigned".into()];
        n.fields = fields;
        n.local_time = Some(fs);
        n.meta.insert("claim", o.claim_id.clone());
        n.meta.insert("akind", kind);
        n.meta.insert("path", loc);
        if let Some(r) = range {
            n.meta.insert("range", r);
        }
        id
    }

    fn files_gap(&mut self, from: &str) {
        let g = self.gap("files_not_reread", None, Stage::Output);
        self.edge(EdgeKind::Gap, from, &g, Basis::None, Class::None);
    }

    /// One claim: its verdicts, session, errata, acts, locations, occurrences and later repeats.
    fn claim(&mut self, cid: &str) -> Option<CO> {
        let all: Vec<usize> = self.cx.ix.verdicts.get(cid).cloned().unwrap_or_default();
        let vpos: Vec<usize> = all.iter().copied().filter(|&p| self.take(p)).collect();
        let mut co = CO::default();
        if vpos.is_empty() {
            // The origin is outside the window: the claim's erratum receipts still count in the boundary.
            let eids = self.cx.ix.errata_of.get(cid).cloned().unwrap_or_default();
            for p in eids.iter().flat_map(|e| self.cx.ix.errata.get(e)).flatten() {
                self.take(*p);
            }
        }
        let Some(&first) = vpos.first() else {
            // A repeat of the claim's text inside the window is still drawn, without the edge back
            // to an origin the window cuts away.
            if let Some(&origin) = all.first() {
                self.seen_again(cid, origin, false, &mut co);
            }
            return (!co.seen.is_empty()).then_some(co);
        };
        let (cnode, session) = self.claim_head(cid, first);
        co.claim = cnode.clone();
        co.session = session;
        co.contradicted = self.cx.ix.contradicted(cid);
        let mut vnodes = Vec::new();
        for &p in &vpos {
            let id = self.verdict_node(p, Stage::Action, false);
            self.edge(EdgeKind::Judged, &cnode, &id, Basis::ClaimId, Class::Signed);
            vnodes.push((p, id));
        }
        co.story_v = vpos
            .iter()
            .copied()
            .find(|&p| self.cx.fx.f[p].verdict() == Some(Verdict::Contradicted))
            .unwrap_or(first);
        co.verdicts = vnodes.clone();
        self.erratum_nodes(cid, &cnode, &vnodes, &mut co);
        self.occurrences(cid, &cnode, &mut co);
        self.same_places();
        self.seen_again(cid, first, true, &mut co);
        Some(co)
    }

    fn occurrences(&mut self, cid: &str, cnode: &str, co: &mut CO) {
        let rows: Vec<&Occurrence> = self.cx.occs.get(cid).cloned().unwrap_or_default();
        if self.cx.local.is_none() {
            let g = self.gap("no_occurrences", Some(cnode), Stage::Now);
            if let Some(n) = self.g.nodes.get_mut(&g) {
                n.fields[1].1 = S::NO_OCC_SIGNED_ONLY.into();
            }
            co.no_occ = Some(g);
            return;
        }
        if rows.is_empty() {
            co.no_occ = Some(self.gap("no_occurrences", Some(cnode), Stage::Now));
            return;
        }
        for o in rows {
            let id = self.occurrence_node(o);
            self.edge(
                EdgeKind::FoundAt,
                cnode,
                &id,
                Basis::OccurrenceClaimId,
                Class::Local,
            );
            self.files_gap(&id);
            if let Some(parent) = o
                .derived_from
                .and_then(|d| self.cx.occ_by_id.get(&d).copied())
            {
                let pid = self.occurrence_node(parent);
                self.files_gap(&pid);
                self.edge(
                    EdgeKind::CopiedFrom,
                    &id,
                    &pid,
                    Basis::OccurrenceDerivedFrom,
                    Class::Local,
                );
            }
            let kind = self.g.nodes[&id]
                .meta
                .get("akind")
                .cloned()
                .unwrap_or_default();
            co.occs.push(id);
            co.occ_kinds.insert(kind);
        }
    }

    /// `same_place`: an occurrence drawn at the path and byte range of a signed location.
    fn same_places(&mut self) {
        let locs: Vec<(String, String, Option<String>)> = self
            .g
            .nodes
            .iter()
            .filter(|(_, n)| n.kind == NodeKind::Location)
            .map(|(id, n)| {
                (
                    id.clone(),
                    n.meta["path"].clone(),
                    n.meta.get("range").cloned(),
                )
            })
            .collect();
        let occs: Vec<(String, String, Option<String>)> = self
            .g
            .nodes
            .iter()
            .filter(|(_, n)| n.kind == NodeKind::Occurrence)
            .map(|(id, n)| {
                (
                    id.clone(),
                    n.meta["path"].clone(),
                    n.meta.get("range").cloned(),
                )
            })
            .collect();
        for (lid, lp, lr) in &locs {
            self.files_gap(lid);
            for (oid, op, or) in &occs {
                if lp == op && lr == or {
                    self.edge(
                        EdgeKind::SamePlace,
                        oid,
                        lid,
                        Basis::PathLocator,
                        Class::Local,
                    );
                }
            }
        }
    }

    fn seen_again(&mut self, cid: &str, first: usize, origin_drawn: bool, co: &mut CO) {
        let Some(c) = self.cx.fx.f[first].claim() else {
            return;
        };
        let mine = self.cx.fx.f[first].session();
        let first_idx = self.cx.idx(first);
        let Some(ps) = self
            .cx
            .ix
            .same_text
            .get(&(c.claim_type, c.text_sha256.as_str()))
        else {
            return;
        };
        let ps = ps.clone();
        let first_id = format!("verdict:{}", idx(first_idx));
        for p in ps {
            let f = &self.cx.fx.f[p];
            let other_claim = f.claim().is_some_and(|x| x.id != cid);
            if f.e.index <= first_idx || !other_claim || f.session() == mine || !self.take(p) {
                continue;
            }
            let sess = f.session();
            let v = f.verdict().map_or("UNKNOWN", vword);
            let id = self.verdict_node(p, Stage::Output, true);
            if origin_drawn {
                self.edge(
                    EdgeKind::SeenAgain,
                    &first_id,
                    &id,
                    Basis::ClaimTextHash,
                    Class::Signed,
                );
            }
            *co.seen_counts.entry(v).or_insert(0) += 1;
            if let Some(s) = sess {
                co.seen_sessions.insert(s);
            }
            co.seen.push(id);
        }
    }

    fn claim_story(&mut self, co: &CO, statement: &str, summary: &str) {
        let f = &self.cx.fx.f[co.story_v];
        let Some(c) = f.claim() else { return };
        let harness = c.source.harness.display();
        let (ex, hashed) = clean(&c.excerpt);
        let mut nodes: Vec<String> = co.session.iter().cloned().collect();
        nodes.push(co.claim.clone());
        let t = if self.cx.redact || hashed {
            S::fill(S::SY_CLAIM_HIDDEN, &[harness, c.claim_type.as_str()])
        } else {
            S::fill(S::SY_CLAIM, &[harness, &free(&ex)])
        };
        self.story.0.push((t, nodes));
        let v = f.verdict().map_or("UNKNOWN", vword);
        let vid = co
            .verdicts
            .iter()
            .find(|(p, _)| *p == co.story_v)
            .map(|x| x.1.clone());
        let i = idx(f.e.index);
        let t = if self.cx.redact || f.reason().is_none() {
            S::fill(S::SY_VERDICT_HIDDEN, &[v, &i])
        } else {
            let r = clean(f.reason().unwrap_or("")).0;
            let r = r.strip_suffix('.').unwrap_or(&r).to_string();
            let pk = hyg(f.probe_kind().unwrap_or("a probe"));
            S::fill(S::SY_VERDICT, &[&pk, v, &free(&r), &i])
        };
        self.story.0.push((t, vid.into_iter().collect()));
        for (enode, eslot, active) in &co.errata {
            let w = if *active { "active" } else { "taken back" };
            self.story
                .0
                .push((S::fill(S::SY_ERRATUM, &[eslot, w]), vec![enode.clone()]));
        }
        if co.contradicted {
            let g = format!("gap:block_not_recorded:{}", co.claim);
            self.story.0.push((S::SY_BLOCK.into(), vec![g]));
        }
        if !co.occs.is_empty() {
            let n = co.occs.len().to_string();
            let kinds = co.occ_kinds.iter().cloned().collect::<Vec<_>>().join(", ");
            let mut ids: Vec<String> = co.occs.clone();
            ids.truncate(12);
            self.story
                .0
                .push((S::fill(S::SY_OCC, &[&n, pl(co.occs.len()), &kinds]), ids));
        } else if let Some(g) = &co.no_occ {
            let t = self.g.nodes[g].fields[1].1.clone();
            self.story.0.push((t, vec![g.clone()]));
        }
        for (act, locs) in &co.strikes {
            let mut ids = vec![act.clone()];
            ids.extend(locs.iter().take(12).cloned());
            self.story
                .0
                .push((S::fill(S::SY_STRIKE, &[&locs.len().to_string()]), ids));
        }
        for (act, g) in &co.undos {
            self.story
                .0
                .push((S::SY_UNDO.into(), vec![act.clone(), g.clone()]));
        }
        if !co.seen.is_empty() {
            let counts = co
                .seen_counts
                .iter()
                .map(|(v, n)| format!("{n} {v}"))
                .collect::<Vec<_>>()
                .join(", ");
            let n = co.seen_sessions.len().max(1);
            let mut ids = co.seen.clone();
            ids.truncate(12);
            self.story
                .0
                .push((S::fill(S::SY_SEEN, &[&n.to_string(), pl(n), &counts]), ids));
        }
        for (act, i, reason) in &co.takes {
            let t = if self.cx.redact || reason.is_empty() {
                S::fill(S::SY_TAKEN_BACK_HIDDEN, &[&idx(*i)])
            } else {
                S::fill(S::SY_TAKEN_BACK, &[&idx(*i), &free(reason)])
            };
            self.story.0.push((t, vec![act.clone()]));
        }
        self.close(statement, summary);
    }

    fn close(&mut self, statement: &str, summary: &str) {
        self.story.0.push((
            S::fill(S::SY_CLOSE, &[statement]),
            vec![summary.to_string(), "gap:other_ledgers".to_string()],
        ));
    }

    // ---- summary ------------------------------------------------------------------------------

    /// The `now` node: statement, newest evidence, what differs, what was not recorded.
    fn summary(
        &mut self,
        subject_id: &str,
        statement: &str,
        extra: Vec<(String, String)>,
    ) -> String {
        let id = format!("now:{subject_id}");
        let newest = self
            .g
            .nodes
            .values()
            .flat_map(|n| n.ev.iter().copied())
            .max_by_key(|&p| self.cx.idx(p));
        let mut fields = Vec::new();
        let mut seq = 0;
        if let Some(p) = newest {
            let i = self.cx.idx(p);
            seq = i;
            fields.push((
                "newest evidence".to_string(),
                format!("#{} ({})", idx(i), self.cx.chain(i).as_str()),
            ));
        }
        fields.extend(extra);
        let short_of = |code: &str| match code {
            "block_not_recorded" => Some("block"),
            "inject_not_recorded" => Some("injection"),
            "refusal_not_recorded" => Some("refusal"),
            "store_strike_not_recorded" => Some("store strike"),
            "undo_result_not_recorded" => Some("undo result"),
            "no_occurrences" => Some("occurrences"),
            "files_not_reread" => Some("file contents"),
            "no_check" => Some("revocation check"),
            "reply_not_honoured_not_recorded" => Some("reply"),
            "receipt_not_recorded" => Some("receipt"),
            _ => None,
        };
        let mut seen = Vec::new();
        for n in self.g.nodes.values().filter(|n| n.kind == NodeKind::Gap) {
            if let Some(s) = short_of(&n.fields[0].1)
                && !seen.contains(&s)
            {
                seen.push(s);
            }
        }
        // Table order of the gaps, not map order.
        let order = [
            "block",
            "injection",
            "refusal",
            "store strike",
            "undo result",
            "occurrences",
            "file contents",
            "revocation check",
            "reply",
            "receipt",
        ];
        seen.sort_by_key(|s| order.iter().position(|o| o == s));
        if !seen.is_empty() {
            fields.push(("not recorded".into(), seen.join(", ")));
        }
        let unreadable = self.cx.fx.f.iter().filter(|f| f.st.is_none()).count();
        if unreadable > 0 {
            fields.push(("unreadable entries".into(), unreadable.to_string()));
        }
        let n = self.nd(
            &id,
            NodeKind::Summary,
            Stage::Now,
            Standing::Derived,
            statement.to_string(),
        );
        n.tags = vec!["summary".into()];
        n.fields = fields;
        n.seq = Some(seq);
        if let Some(p) = newest {
            n.ev.insert(p);
        }
        let other = self.gap("other_ledgers", None, Stage::Now);
        self.edge(EdgeKind::Gap, &id, &other, Basis::None, Class::None);
        id
    }

    fn boundary(&mut self) {
        let n = self.g.excluded.len();
        if n == 0 {
            return;
        }
        let since = self.cx.o.since.clone().unwrap_or_default();
        let node = self.nd(
            "boundary:since",
            NodeKind::Boundary,
            Stage::Origin,
            Standing::NotShown,
            S::fill(S::L_BOUNDARY, &[&n.to_string()]),
        );
        node.tags = vec!["not shown".into()];
        node.fields = vec![
            ("count".into(), n.to_string()),
            ("since".into(), hyg(&since)),
        ];
        node.seq = Some(0);
    }
}

#[derive(Default)]
struct CO {
    claim: String,
    session: Option<String>,
    contradicted: bool,
    story_v: usize,
    verdicts: Vec<(usize, String)>,
    /// (erratum node, erratum slot, active)
    errata: Vec<(String, String, bool)>,
    occs: Vec<String>,
    occ_kinds: BTreeSet<String>,
    no_occ: Option<String>,
    strikes: Vec<(String, Vec<String>)>,
    undos: Vec<(String, String)>,
    takes: Vec<(String, u64, String)>,
    seen: Vec<String>,
    seen_sessions: BTreeSet<String>,
    seen_counts: BTreeMap<&'static str, usize>,
}

pub(crate) fn build(
    entries: &[Entry],
    local: Option<&Local>,
    v: &Verified,
    s: &Subject,
    o: &Options,
) -> Result<Doc, LineageError> {
    let fx = Facts::new(entries);
    let ix = Idx::new(&fx);
    let mut rows: Vec<&Occurrence> = local
        .map(|l| l.occurrences.iter().collect())
        .unwrap_or_default();
    rows.sort_by_key(|r| occ_key(r));
    let mut occs: BTreeMap<&str, Vec<&Occurrence>> = BTreeMap::new();
    let mut occ_by_id = BTreeMap::new();
    for r in &rows {
        occs.entry(r.claim_id.as_str()).or_default().push(r);
        if let Some(i) = r.id {
            occ_by_id.insert(i, *r);
        }
    }
    let mut strikes: BTreeMap<i64, Vec<(&str, StrikeState)>> = BTreeMap::new();
    if let Some(l) = local {
        let mut st: Vec<_> = l.strikes.iter().collect();
        st.sort_by(|a, b| (a.1, &a.0, a.2 as u8).cmp(&(b.1, &b.0, b.2 as u8)));
        for (e, oid, state) in st {
            strikes.entry(*oid).or_default().push((e.as_str(), *state));
        }
    }
    let n = entries.len() as u64;
    let tail_from = (v.unchecked_tail > 0 && v.unchecked_tail <= n)
        .then(|| entries[(n - v.unchecked_tail) as usize].index);
    let cx = Cx {
        ix: &ix,
        fx: &fx,
        entries,
        local,
        occs,
        occ_by_id,
        strikes,
        v,
        o,
        root: o.repo_root.as_deref(),
        tail_from,
        redact: o.redact.is_some(),
    };
    let mut b = Bld {
        cx,
        g: G::default(),
        story: Story(Vec::new()),
    };
    let done = match s.kind {
        SubjectKind::Claim => b.claim_doc(s)?,
        SubjectKind::Source => b.source_doc(s)?,
        SubjectKind::File => b.file_doc(s)?,
        SubjectKind::Withholding => b.withheld_doc(s)?,
        SubjectKind::Overview => return b.overview_doc(s),
    };
    b.finish(s, done)
}

fn occ_key(r: &Occurrence) -> impl Ord + use<> {
    (
        r.id,
        r.claim_id.clone(),
        format!("{:?}", r.artifact_kind),
        r.locator.clone(),
        r.byte_start,
        r.byte_end,
        r.first_seen.clone(),
        format!("{:?}", r.stage),
        r.derived_from,
    )
}

impl<'a> Bld<'a> {
    fn claim_doc(&mut self, s: &Subject) -> Result<Done, LineageError> {
        let cid = s.id.strip_prefix("claim:").unwrap_or(&s.id).to_string();
        let (status, statement) = self.cx.ix.claim_status(&cid);
        let co = self
            .claim(&cid)
            .or_else(|| (!self.g.excluded.is_empty()).then(CO::default));
        let Some(co) = co else {
            return Err(LineageError::NotFound(format!("no receipt for {}", s.id)));
        };
        self.boundary();
        let sid = format!("claim:{}", key(Cat::Claim, &hyg(&cid), &hyg(&cid)));
        let summary = self.summary(&sid, &statement, Vec::new());
        if !co.claim.is_empty() {
            self.claim_story(&co, &statement, &summary);
        } else {
            self.close(&statement, &summary);
        }
        let label = claim_label(self.cx.ix, &cid);
        Ok(Done {
            status,
            statement,
            subject_id: sid,
            subject_label: label,
            subject_rlabel: name(Cat::Claim, &hyg(&cid)),
        })
    }

    fn file_doc(&mut self, s: &Subject) -> Result<Done, LineageError> {
        let path = s.id.strip_prefix("file:").unwrap_or(&s.id).to_string();
        let claims = file_claims(self.cx.ix, self.cx.local, &path, self.cx.root);
        let mut cos = Vec::new();
        for c in &claims {
            if let Some(co) = self.claim(c) {
                cos.push(co);
            }
        }
        let n = claims.len().to_string();
        let statement = S::fill(S::ST_LISTED, &[&n]);
        self.boundary();
        let hp = hyg(&path);
        let sid = format!("file:{}", key(Cat::File, &hp, &hp));
        let summary = self.summary(&sid, &statement, Vec::new());
        let nodes: Vec<String> = cos.iter().map(|c| c.claim.clone()).collect();
        if !nodes.is_empty() {
            self.story.0.push((S::fill(S::SY_FILE, &[&n]), nodes));
        }
        self.close(&statement, &summary);
        self.mark_other_files(&path);
        Ok(Done {
            status: Status::Listed,
            statement,
            subject_id: sid,
            subject_label: cut(&hp, 80),
            subject_rlabel: name(Cat::File, &hp),
        })
    }

    /// File subjects keep the occurrences and locations at the path and fold the rest per claim.
    fn mark_other_files(&mut self, path: &str) {
        let hp = hyg(path);
        for n in self.g.nodes.values_mut() {
            if matches!(n.kind, NodeKind::Occurrence | NodeKind::Location)
                && n.meta.get("path").is_some_and(|p| *p != hp)
            {
                n.meta.insert("other_file", "1".into());
            }
        }
    }

    fn overview_doc(&mut self, s: &Subject) -> Result<Doc, LineageError> {
        let ix = self.cx.ix;
        let o = self.cx.o;
        let mut rows: Vec<(SubjectRow, String)> = Vec::new();
        let session_ok = |ps: &[usize]| -> bool {
            match o.session.as_deref() {
                None => true,
                Some(want) => ps.iter().any(|&p| {
                    self.cx.fx.f[p]
                        .claim()
                        .and_then(|c| c.source.session.as_deref())
                        == Some(want)
                }),
            }
        };
        let row_time = |last: usize| {
            let f = &self.cx.fx.f[last];
            (f.time.map(|t| time(&hyg(t))), f.basis)
        };
        let mut push = |kind: SubjectKind,
                        id: String,
                        label: String,
                        rlabel: String,
                        st: (Status, String),
                        ps: Vec<usize>| {
            if ps.is_empty() {
                return;
            }
            let first = ps.iter().map(|&p| ix.index(p)).min().unwrap_or(0);
            let last = *ps.iter().max_by_key(|&&p| ix.index(p)).unwrap_or(&ps[0]);
            let (last_time, basis) = row_time(last);
            rows.push((
                SubjectRow {
                    kind,
                    id,
                    label,
                    status: st.0,
                    statement: st.1,
                    first_seq: first,
                    last_seq: ix.index(last),
                    receipts: ps.len() as u64,
                    last_time,
                    time_basis: basis,
                },
                rlabel,
            ));
        };
        for (cid, vs) in &ix.verdicts {
            let is_check = vs
                .first()
                .and_then(|&p| self.cx.fx.f[p].claim())
                .is_some_and(|c| {
                    matches!(
                        c.claim_type,
                        withsay_core::ClaimType::SourceWithdrawn
                            | withsay_core::ClaimType::SourceControl
                            | withsay_core::ClaimType::SubjectWithheld
                            | withsay_core::ClaimType::SubjectRestored
                    )
                });
            if is_check || !ix.contradicted(cid) || !session_ok(vs) {
                continue;
            }
            let mut ps = vs.clone();
            for e in ix.errata_of.get(cid).into_iter().flatten() {
                ps.extend(ix.errata.get(e).into_iter().flatten().copied());
            }
            let h = hyg(cid);
            push(
                SubjectKind::Claim,
                format!("claim:{}", key(Cat::Claim, &h, &h)),
                free(&claim_label(ix, cid)),
                name(Cat::Claim, &h),
                ix.claim_status(cid),
                ps,
            );
        }
        let declared: BTreeSet<&str> = ix
            .revs
            .iter()
            .filter(|(_, ps)| {
                // A check that names a withholding belongs to that withholding, not to a source row.
                ps.iter().any(|&p| {
                    self.cx.fx.f[p]
                        .rev()
                        .is_some_and(|r| !r.control && r.wref.is_none())
                })
            })
            .map(|(k, _)| *k)
            .collect();
        for sha in declared {
            let mut ps: Vec<usize> = ix.revs[sha].clone();
            let uses = ix.uses.get(sha).cloned().unwrap_or_default();
            if !session_ok(&uses) && o.session.is_some() {
                continue;
            }
            ps.extend(uses);
            let name_raw = source_name(ix, sha);
            let label = format!("{}@{}", name(Cat::Source, &hyg(name_raw)), short(sha));
            push(
                SubjectKind::Source,
                format!("source:{sha}"),
                label.clone(),
                label,
                ix.source_status(sha),
                ps,
            );
        }
        for wid in ix.wh_ids() {
            let ps = ix.whs[wid].clone();
            if !session_ok(&ps) {
                continue;
            }
            let h = hyg(wid);
            let lbl = ps
                .iter()
                .find_map(|&p| {
                    self.cx.fx.f[p]
                        .wh()
                        .map(|w| w.label)
                        .filter(|l| !l.is_empty())
                })
                .unwrap_or("");
            let lbl = name(Cat::Subject, &hyg(lbl));
            push(
                SubjectKind::Withholding,
                format!("withholding:{}", key(Cat::Withholding, &h, &h)),
                lbl.clone(),
                lbl,
                ix.wh_status(wid),
                ps,
            );
        }
        rows.sort_by(|a, b| {
            (std::cmp::Reverse(a.0.last_seq), text::clear(&a.0.id))
                .cmp(&(std::cmp::Reverse(b.0.last_seq), text::clear(&b.0.id)))
        });
        let nc = rows
            .iter()
            .filter(|r| r.0.kind == SubjectKind::Claim)
            .count();
        let nw = rows
            .iter()
            .filter(|r| r.0.kind == SubjectKind::Withholding)
            .count();
        let ns = rows.len() - nc - nw;
        let mut statement = S::fill(
            S::ST_OVERVIEW,
            &[
                &rows.len().to_string(),
                pl(rows.len()),
                &nc.to_string(),
                pl(nc),
                &ns.to_string(),
                pl(ns),
            ],
        );
        if nw > 0 {
            statement += &S::fill(S::ST_OVERVIEW_WH, &[&nw.to_string(), pl(nw)]);
        }
        let unreadable = self.unreadable_nodes();
        self.finish_overview(s, rows, statement, unreadable)
    }
}
