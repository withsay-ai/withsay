//! Joins over the whole ledger (BTreeMaps only, built in one pass) and the §4.7 statuses.
use crate::facts::{Facts, bare};
use crate::model::Status;
use crate::strings as S;
use crate::text;
use std::collections::{BTreeMap, BTreeSet};
use withsay_core::{ClaimType, ErratumAction, Verdict};

pub(crate) struct Idx<'a> {
    pub fx: &'a Facts<'a>,
    /// claim id -> positions of its verdict receipts, in index order.
    pub verdicts: BTreeMap<&'a str, Vec<usize>>,
    /// erratum id -> positions of its receipts, in index order.
    pub errata: BTreeMap<&'a str, Vec<usize>>,
    /// claim id -> erratum ids.
    pub errata_of: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// source sha (bare hex) -> positions of grounding verdicts that name it.
    pub uses: BTreeMap<&'a str, Vec<usize>>,
    /// withdrawn source sha (bare hex) -> positions of revocation receipts.
    pub revs: BTreeMap<&'a str, Vec<usize>>,
    /// source sha -> every name it was supplied under.
    pub names: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// source name -> every sha seen under it.
    pub versions: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// (claim type, text hash) -> verdict positions.
    pub same_text: BTreeMap<(ClaimType, &'a str), Vec<usize>>,
    /// withholding id -> positions of its `subject.withheld` and `subject.restored` receipts, in index order.
    pub whs: BTreeMap<&'a str, Vec<usize>>,
    /// withholding id -> positions of the revocation receipts whose `inputs.withdrawal.ref` names it.
    pub wrefs: BTreeMap<&'a str, Vec<usize>>,
}

pub(crate) struct ErrState {
    pub active: bool,
    pub strike_open: bool,
    pub taken_by: Option<ErratumAction>,
    pub taken_at: u64,
    pub n_locs: usize,
    pub newest: u64,
}

impl<'a> Idx<'a> {
    pub fn new(fx: &'a Facts<'a>) -> Idx<'a> {
        let mut ix = Idx {
            fx,
            verdicts: BTreeMap::new(),
            errata: BTreeMap::new(),
            errata_of: BTreeMap::new(),
            uses: BTreeMap::new(),
            revs: BTreeMap::new(),
            names: BTreeMap::new(),
            versions: BTreeMap::new(),
            same_text: BTreeMap::new(),
            whs: BTreeMap::new(),
            wrefs: BTreeMap::new(),
        };
        for (pos, f) in fx.f.iter().enumerate() {
            if let Some(w) = f.wh() {
                ix.whs.entry(w.id).or_default().push(pos);
            }
            if let Some(w) = f.rev().and_then(|r| r.wref) {
                ix.wrefs.entry(w).or_default().push(pos);
            }
            if let Some(c) = f.claim().filter(|_| f.is_verdict()) {
                ix.verdicts.entry(c.id.as_str()).or_default().push(pos);
                ix.same_text
                    .entry((c.claim_type, c.text_sha256.as_str()))
                    .or_default()
                    .push(pos);
            }
            if let (Some(e), Some(_)) = (f.erratum(), f.action()) {
                ix.errata
                    .entry(e.erratum_id.as_str())
                    .or_default()
                    .push(pos);
                ix.errata_of
                    .entry(e.claim_id.as_str())
                    .or_default()
                    .insert(e.erratum_id.as_str());
            }
            for s in f.ground_sources() {
                ix.uses.entry(bare(s.sha)).or_default().push(pos);
                ix.names.entry(bare(s.sha)).or_default().insert(s.name);
                ix.versions.entry(s.name).or_default().insert(bare(s.sha));
            }
            if let Some(r) = f.rev() {
                ix.revs.entry(bare(r.src_sha)).or_default().push(pos);
                ix.names
                    .entry(bare(r.src_sha))
                    .or_default()
                    .insert(r.src_id);
                ix.versions
                    .entry(r.src_id)
                    .or_default()
                    .insert(bare(r.src_sha));
            }
        }
        ix
    }

    pub fn index(&self, pos: usize) -> u64 {
        self.fx.f[pos].e.index
    }

    pub fn errata_state(&self, eid: &str) -> Option<ErrState> {
        let ps = self.errata.get(eid)?;
        let mut st = ErrState {
            active: true,
            strike_open: false,
            taken_by: None,
            taken_at: 0,
            n_locs: 0,
            newest: 0,
        };
        for &p in ps {
            let f = &self.fx.f[p];
            st.newest = f.e.index;
            match f.action() {
                Some(ErratumAction::Create) => st.active = true,
                Some(ErratumAction::Strike) => {
                    st.active = true;
                    st.strike_open = true;
                    st.n_locs = f.erratum().map_or(0, |e| e.locations.len());
                }
                Some(a @ (ErratumAction::Undo | ErratumAction::Withdraw)) => {
                    st.active = false;
                    st.strike_open = false;
                    st.taken_by = Some(a);
                    st.taken_at = f.e.index;
                }
                None => {}
            }
        }
        Some(st)
    }

    /// The erratum whose newest receipt is newest, for a claim.
    pub fn newest_erratum(&self, cid: &str) -> Option<(&'a str, ErrState)> {
        self.errata_of
            .get(cid)?
            .iter()
            .filter_map(|e| Some((*e, self.errata_state(e)?)))
            .max_by_key(|(_, s)| s.newest)
    }

    pub fn contradicted(&self, cid: &str) -> bool {
        self.verdicts.get(cid).is_some_and(|v| {
            v.iter()
                .any(|&p| self.fx.f[p].verdict() == Some(Verdict::Contradicted))
        })
    }

    /// §4.7 for a claim: the status and the (slotted) statement.
    pub fn claim_status(&self, cid: &str) -> (Status, String) {
        if let Some((_, e)) = self.newest_erratum(cid) {
            if e.active && e.strike_open {
                return (
                    Status::Struck,
                    S::fill(S::ST_STRUCK, &[&e.n_locs.to_string()]),
                );
            }
            if e.active {
                return (Status::ErratumActive, S::ST_ERRATUM_ACTIVE.into());
            }
            if e.taken_by == Some(ErratumAction::Withdraw) {
                return (
                    Status::CorrectionTakenBack,
                    S::fill(S::ST_TAKEN_BACK, &[&text::idx(e.taken_at)]),
                );
            }
            return (Status::StrikeUndone, S::ST_UNDONE.into());
        }
        if self.contradicted(cid) {
            (Status::Contradicted, S::ST_CONTRADICTED.into())
        } else {
            (Status::NoContradiction, S::ST_NO_CONTRADICTION.into())
        }
    }

    /// Newest check per (route kind, route name); each declaration's newest receipt.
    pub fn newest_checks(&self, sha: &str) -> NewestChecks {
        let mut out = NewestChecks::default();
        for &p in self.revs.get(sha).map_or(&[][..], |v| v.as_slice()) {
            let f = &self.fx.f[p];
            let Some(r) = f.rev() else { continue };
            // A declaration is its hash and its withholding ref: two declared in one second share the hash.
            let dk = format!("{}\0{}", r.w_sha, r.wref.unwrap_or_default());
            let d = out.decl_newest.entry(dk).or_insert(p);
            if self.index(p) >= self.index(*d) {
                *d = p;
            }
            if r.control {
                continue;
            }
            // The newest check of a route decides it, whichever declaration it was taken under.
            let k = (r.route_kind.to_string(), r.route_name.to_string());
            let e = out.route_newest.entry(k).or_insert(p);
            if self.index(p) >= self.index(*e) {
                *e = p;
            }
        }
        out
    }

    /// §4.7 for a source version.
    pub fn source_status(&self, sha: &str) -> (Status, String) {
        let nc = self.newest_checks(sha);
        if nc.route_newest.is_empty() {
            return (Status::NoCheck, S::ST_NO_CHECK.into());
        }
        let rule_of = |p: usize| self.fx.f[p].rev().and_then(|r| r.rule);
        let leak = |r: Option<&str>| matches!(r, Some("leak_tagged" | "leak_marker"));
        if nc.route_newest.values().any(|&p| leak(rule_of(p))) {
            return (Status::Found, S::ST_FOUND.into());
        }
        let all_no = nc
            .route_newest
            .values()
            .all(|&p| rule_of(p) == Some("not_observed"));
        let untested = nc
            .decl_newest
            .values()
            .any(|&p| self.fx.f[p].rev().is_some_and(|r| !r.unobserved.is_empty()));
        if all_no && !untested {
            (Status::NotObserved, S::ST_NOT_OBSERVED.into())
        } else {
            (Status::Incomplete, S::ST_INCOMPLETE.into())
        }
    }
}

#[derive(Default)]
pub(crate) struct NewestChecks {
    pub route_newest: BTreeMap<(String, String), usize>,
    pub decl_newest: BTreeMap<String, usize>,
}
