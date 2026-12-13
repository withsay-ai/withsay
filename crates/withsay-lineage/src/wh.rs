//! A withholding's receipts, joined on `inputs.withholding.id`, and its status (unlearn design section 12).
//! Lineage reads only the ledger here: no vault, no content.
use crate::idx::Idx;
use crate::model::Status;
use crate::strings as S;
use std::collections::{BTreeMap, BTreeSet};

/// The receipts of one withholding on one channel, as positions in index order.
#[derive(Default)]
pub(crate) struct Chan {
    /// `applied`, `applied_reported`, `skipped`, `failed`, and the outcomes of §21.1 for a write.
    pub acts: Vec<usize>,
    /// `restored_identical`, `restored_reported`, `restored_new_id`, `not_restored`, and the outcomes of §21.1.
    pub restores: Vec<usize>,
    /// `not_reached`.
    pub nr: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct WhView {
    pub declared: Vec<usize>,
    pub released: Vec<usize>,
    pub chans: BTreeMap<(String, String), Chan>,
    pub sightings: Vec<usize>,
    /// `delivery_reported`: what the host says it did with a reply. Never counted as a sighting or an apply.
    pub reports: Vec<usize>,
    /// Revocation receipts whose `inputs.withdrawal.ref` names this withholding.
    pub checks: Vec<usize>,
    /// Receipts of this withholding whose rule this build does not know: drawn, never skipped.
    pub other: Vec<usize>,
    /// Channels the declaration names as found and not reached that have no receipt of their own.
    pub declared_only: Vec<(String, String)>,
    /// Channels with a restore receipt and no action receipt.
    pub restore_alone: Vec<(String, String)>,
    /// (channels that have an action receipt, channels the declaration says were planned).
    pub short: Option<(u64, u64)>,
}

fn lead_number(s: &str) -> Option<u64> {
    let d: String = s.chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok()
}

fn pl(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

impl<'a> Idx<'a> {
    fn rule(&self, p: usize) -> &'a str {
        self.fx.f[p].wh().map_or("", |w| w.rule)
    }

    /// The newest word on a write says the placeholder is there. A declaration says which way by its count.
    fn says_applied(&self, p: usize) -> bool {
        match self.rule(p) {
            "applied" | "applied_reported" | "applied_reconciled" => true,
            "reconciled_declared" => self.fx.f[p].wh().is_some_and(|w| w.n[1] > 0),
            _ => false,
        }
    }

    /// A restore receipt that says something was put back.
    fn says_back(&self, p: usize) -> bool {
        match self.rule(p) {
            "not_restored" | "restore_unknown" | "still_withheld" => false,
            "restore_declared" => self.fx.f[p].wh().is_some_and(|w| w.n[1] > 0),
            _ => true,
        }
    }

    pub fn wh_view(&self, id: &str) -> WhView {
        let mut v = WhView::default();
        for &p in self.whs.get(id).map_or(&[][..], |x| x.as_slice()) {
            let Some(w) = self.fx.f[p].wh() else { continue };
            let key = w.channel.map(|(k, n)| (k.to_string(), n.to_string()));
            match (w.rule, key) {
                ("declared", _) => v.declared.push(p),
                ("released", _) => v.released.push(p),
                ("found_in_output", _) => v.sightings.push(p),
                ("delivery_reported", _) => v.reports.push(p),
                (
                    "applied"
                    | "applied_reported"
                    | "skipped"
                    | "failed"
                    | "outcome_unknown"
                    | "applied_reconciled"
                    | "reconciled_declared",
                    Some(k),
                ) => v.chans.entry(k).or_default().acts.push(p),
                ("not_reached", Some(k)) => v.chans.entry(k).or_default().nr.push(p),
                (
                    "restored_identical"
                    | "restored_reported"
                    | "restored_new_id"
                    | "not_restored"
                    | "restore_unknown"
                    | "restored_reconciled"
                    | "restore_declared"
                    | "still_withheld",
                    Some(k),
                ) => v.chans.entry(k).or_default().restores.push(p),
                _ => v.other.push(p),
            }
        }
        v.checks = self.wrefs.get(id).cloned().unwrap_or_default();
        if let Some(&d) = v.declared.first() {
            for name in self.fx.f[d].wh().map(|w| w.not_reached).unwrap_or_default() {
                let Some((k, n)) = name.split_once(':') else {
                    continue;
                };
                let key = (k.to_string(), n.to_string());
                if v.chans.get(&key).is_none_or(|c| c.nr.is_empty()) {
                    v.declared_only.push(key);
                }
            }
            // The declaration's reason names how many channels were planned: "<a> actions planned on <c> channels".
            let planned = self.fx.f[d]
                .reason()
                .and_then(|r| r.split(" planned on ").nth(1))
                .and_then(lead_number);
            let have = v.chans.values().filter(|c| !c.acts.is_empty()).count() as u64;
            if let Some(c) = planned.filter(|c| *c > have) {
                v.short = Some((have, c));
            }
        }
        v.restore_alone = v
            .chans
            .iter()
            .filter(|(_, c)| !c.restores.is_empty() && c.acts.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        v
    }

    /// What the ledger holds no receipt for, as a short phrase; empty when nothing is missing.
    pub fn wh_missing(&self, v: &WhView) -> Vec<String> {
        let mut out = Vec::new();
        if v.declared.is_empty() {
            out.push("its declaration".to_string());
        }
        if let Some((have, planned)) = v.short {
            out.push(format!("{} of {planned} planned channels", planned - have));
        }
        if !v.declared_only.is_empty() {
            let n = v.declared_only.len() as u64;
            out.push(format!("{n} channel{} found and not reached", pl(n)));
        }
        if !v.restore_alone.is_empty() {
            let n = v.restore_alone.len() as u64;
            out.push(format!("the action before {n} restore{}", pl(n)));
        }
        out
    }

    /// §12: the first status that applies. `released` is the newest receipt's word; a sighting or a leaking
    /// check newer than the newest apply is `found_again` unless the withholding is restored or released.
    pub fn wh_status(&self, id: &str) -> (Status, String) {
        let v = self.wh_view(id);
        let idx = |p: usize| self.index(p);
        let held = |c: &Chan| c.acts.last().is_some_and(|&p| self.says_applied(p));
        let acted: Vec<&Chan> = v.chans.values().filter(|c| !c.acts.is_empty()).collect();
        let n_held = acted.iter().filter(|c| held(c)).count() as u64;
        let n_reported = acted
            .iter()
            .filter(|c| {
                c.acts
                    .last()
                    .is_some_and(|&p| self.rule(p) == "applied_reported")
            })
            .count() as u64;
        let restored_after_act = |c: &Chan| {
            c.restores
                .last()
                .zip(c.acts.last())
                .is_some_and(|(r, a)| idx(*r) > idx(*a))
        };
        let n_restored = acted
            .iter()
            .filter(|c| {
                restored_after_act(c) && c.restores.last().is_some_and(|&p| self.says_back(p))
            })
            .count() as u64;
        let n_back = acted
            .iter()
            .filter(|c| {
                restored_after_act(c)
                    && c.restores
                        .last()
                        .is_some_and(|&p| self.rule(p) == "restored_identical")
            })
            .count() as u64;
        let n_not_restored = acted
            .iter()
            .filter(|c| {
                restored_after_act(c) && c.restores.last().is_some_and(|&p| !self.says_back(p))
            })
            .count() as u64;
        let n_acted = acted.len() as u64;
        let nr_only = v
            .chans
            .values()
            .filter(|c| c.acts.is_empty() && !c.nr.is_empty())
            .count() as u64
            + v.declared_only.len() as u64;
        let n_failed = acted.iter().filter(|c| !held(c)).count() as u64;
        let newest_apply = v
            .chans
            .values()
            .flat_map(|c| c.acts.iter().copied())
            .filter(|&p| self.says_applied(p))
            .map(idx)
            .max();
        let after = |i: u64| newest_apply.is_none_or(|a| i > a);
        let n_sight = v.sightings.iter().filter(|&&p| after(idx(p))).count() as u64;
        let mut newest: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for &p in &v.checks {
            let Some(r) = self.fx.f[p].rev() else {
                continue;
            };
            if r.control {
                continue;
            }
            let e = newest.entry((r.route_kind, r.route_name)).or_insert(p);
            if idx(p) >= idx(*e) {
                *e = p;
            }
        }
        let n_leak = newest
            .values()
            .filter(|&&p| {
                after(idx(p))
                    && matches!(
                        self.fx.f[p].rev().and_then(|r| r.rule),
                        Some("leak_tagged" | "leak_marker")
                    )
            })
            .count() as u64;
        let last_other = v
            .chans
            .values()
            .flat_map(|c| c.acts.iter().chain(&c.restores).chain(&c.nr))
            .chain(&v.sightings)
            .chain(&v.declared)
            .map(|&p| idx(p))
            .max();
        let released_now = v
            .released
            .last()
            .is_some_and(|&p| last_other.is_none_or(|o| idx(p) > o));
        let base = if released_now {
            Status::Released
        } else if n_acted > 0 && n_restored == n_acted {
            Status::Restored
        } else if n_restored > 0 || n_not_restored > 0 {
            Status::RestoredPartly
        } else if n_held > 0 && (n_failed > 0 || nr_only > 0) {
            Status::WithheldPartly
        } else if n_held > 0 {
            Status::Withheld
        } else {
            Status::Declared
        };
        let rep = if n_reported > 0 {
            format!(", {n_reported} reported by the caller")
        } else {
            String::new()
        };
        let n_found = n_acted + nr_only;
        if n_sight + n_leak > 0 && !matches!(base, Status::Released | Status::Restored) {
            return (
                Status::FoundAgain,
                S::fill(
                    S::ST_WH_FOUND_AGAIN,
                    &[
                        &n_sight.to_string(),
                        pl(n_sight),
                        &n_leak.to_string(),
                        pl(n_leak),
                    ],
                ),
            );
        }
        let missing = self.wh_missing(&v);
        if !missing.is_empty() {
            return (
                Status::Unverifiable,
                S::fill(S::ST_WH_UNVERIFIABLE, &[&missing.join("; ")]),
            );
        }
        let st = match base {
            Status::Released => S::ST_WH_RELEASED.to_string(),
            Status::Restored => S::fill(
                S::ST_WH_RESTORED,
                &[&n_restored.to_string(), pl(n_restored), &n_back.to_string()],
            ),
            Status::RestoredPartly => S::fill(
                S::ST_WH_RESTORED_PARTLY,
                &[&n_restored.to_string(), &n_acted.to_string()],
            ),
            Status::WithheldPartly => S::fill(
                S::ST_WH_WITHHELD_PARTLY,
                &[&n_held.to_string(), &n_found.to_string(), &rep],
            ),
            Status::Withheld => {
                S::fill(S::ST_WH_WITHHELD, &[&n_held.to_string(), pl(n_held), &rep])
            }
            _ => S::ST_WH_DECLARED.to_string(),
        };
        (base, st)
    }

    /// Every withholding id with a receipt, for the overview.
    pub fn wh_ids(&self) -> BTreeSet<&'a str> {
        self.whs.keys().copied().collect()
    }
}
