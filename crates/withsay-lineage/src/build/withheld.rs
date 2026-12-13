//! The withholding closure (unlearn design section 12): the declaration, the channels where the subject was found,
//! the action on each, the guard's sightings with their replies, the restores, the verify checks that name it,
//! and what was not reached. Every join is on `inputs.withholding.id` or `inputs.withdrawal.ref`.
use super::*;
use crate::facts::bare;
use crate::text::{vocab, wvocab};

/// The words a rule is drawn with. A rule this build does not know is drawn as its own hygiene-cleaned word.
fn act_word(rule: &str) -> Option<&'static str> {
    Some(match rule {
        "applied" => "placeholder written",
        "applied_reported" => "placeholder reported by the caller",
        "skipped" => "not acted on",
        "failed" => "action failed",
        "released" => "guard and notice stopped",
        "restored_identical" => "restored byte-identical",
        "restored_reported" => "restore reported by the caller",
        "restored_new_id" => "restored under a new id",
        "not_restored" => "not restored",
        "outcome_unknown" => "outcome unknown",
        "restore_unknown" => "restore outcome unknown",
        "applied_reconciled" => "placeholder shown by a later read",
        "restored_reconciled" => "restore shown by a later read",
        "reconciled_declared" => "outcome declared by the operator",
        "restore_declared" => "restore outcome declared by the operator",
        "still_withheld" => "still withheld by another hold",
        _ => return None,
    })
}

/// What a sighting's channel is called in a sentence (the reason templates of design section 6).
fn site_word(kind: &str, name: &str) -> Option<&'static str> {
    Some(match (kind, name) {
        ("output", "answer") => "an answer",
        ("output", "subagent") => "a sub-agent answer",
        ("output", "write_back") => "a write",
        ("context", "request") => "a model request",
        ("tool_result", "result") => "a tool result",
        _ => return None,
    })
}

fn chan_id(kind: &str, name: &str) -> String {
    let h = h16(&[kind, name]);
    format!("chan:{}", key(Cat::Channel, &h, &h))
}

impl<'a> Bld<'a> {
    pub(super) fn withheld_doc(&mut self, s: &Subject) -> Result<Done, LineageError> {
        let wid =
            s.id.strip_prefix("withholding:")
                .unwrap_or(&s.id)
                .to_string();
        let ix = self.cx.ix;
        let fx = self.cx.fx;
        let redact = self.cx.redact;
        let v = ix.wh_view(&wid);
        let mut all: Vec<usize> = ix.whs.get(wid.as_str()).cloned().unwrap_or_default();
        all.extend(v.checks.iter().copied());
        all.sort_unstable();
        all.dedup();
        let kept: BTreeSet<usize> = all.iter().copied().filter(|&p| self.take(p)).collect();
        if kept.is_empty() && self.g.excluded.is_empty() {
            return Err(LineageError::NotFound(format!("no receipt for {}", s.id)));
        }
        let (status, statement) = ix.wh_status(&wid);
        let hw = hyg(&wid);
        let wslot = key(Cat::Withholding, &hw, &hw);
        let wnode = format!("withholding:{wslot}");
        let head = v
            .declared
            .first()
            .copied()
            .or_else(|| ix.whs.get(wid.as_str()).and_then(|x| x.first().copied()));
        let w0 = head.and_then(|p| fx.f[p].wh());
        let label = hyg(w0.as_ref().map_or("", |w| w.label));
        let first_kept = kept.iter().next().copied();
        // The withholding: declared when its declaration is in the ledger; otherwise drawn as not recorded.
        let declared = v.declared.first().copied().filter(|p| kept.contains(p));
        {
            let mut fields = vec![
                ("withholding".to_string(), wslot.clone()),
                ("subject".into(), name(Cat::Subject, &label)),
            ];
            if let Some(w) = &w0 {
                fields.push(("scope".into(), name(Cat::Tenant, &hyg(w.scope))));
                if let Some(p) = w.purpose {
                    fields.push(("purpose".into(), name(Cat::Purpose, &hyg(p))));
                }
                fields.push(("recovery".into(), wvocab(w.recovery, redact)));
                if let Some(h) = w.sha {
                    fields.push(("origin sha256".into(), sha_label(h)));
                } else if let Some(h) = w.hs {
                    fields.push(("subject hash (salted)".into(), hyg(h)));
                }
                if let Some(b) = w.bytes {
                    fields.push(("bytes".into(), free(&b.to_string())));
                }
                if let Some(m) = w.markers {
                    fields.push(("markers".into(), m.to_string()));
                }
                if !w.draft.is_empty() {
                    fields.push(("draft".into(), free(&hyg(w.draft))));
                }
            }
            if let Some(p) = declared {
                fields.push(("receipt".into(), fx.f[p].e.hash.clone()));
            }
            let (standing, tag) = if !v.declared.is_empty() {
                (Standing::Declared, "declared")
            } else {
                (Standing::NotRecorded, "declaration not recorded")
            };
            let n = self.nd(
                &wnode,
                NodeKind::Withholding,
                Stage::Origin,
                standing,
                S::fill(S::L_WH, &[&wslot]),
            );
            n.rlabel = Some(S::fill(S::L_WH, &[&wslot]));
            n.tags = vec![tag.into()];
            n.fields = fields;
            n.ev.extend(declared.or(first_kept));
        }
        // A document subject: the source version it names (the hash is the plain join key).
        let src = w0
            .as_ref()
            .and_then(|w| w.sha)
            .map(bare)
            .map(str::to_string);
        if let Some(sha) = &src {
            let id = format!("source:{sha}");
            let nm = hyg(&label);
            let n = self.nd(
                &id,
                NodeKind::Source,
                Stage::Origin,
                Standing::Recorded,
                format!("{}@{}", name(Cat::Source, &nm), short(sha)),
            );
            n.tags = vec!["declared".into()];
            n.fields = vec![
                ("name".into(), name(Cat::Source, &nm)),
                ("sha256".into(), format!("sha256:{sha}")),
            ];
            n.ev.extend(declared.or(first_kept));
            self.edge(
                EdgeKind::Declares,
                &wnode,
                &id,
                Basis::WithholdingSubjectSha256,
                Class::Declared,
            );
        }

        // Channels, with the actions and restores on each.
        let mut story_ch: Vec<(usize, String, String, Vec<String>)> = Vec::new();
        let mut file_like = false;
        let mut keys: Vec<(&(String, String), usize)> = v
            .chans
            .iter()
            .map(|(k, c)| {
                let first = c
                    .acts
                    .iter()
                    .chain(&c.nr)
                    .chain(&c.restores)
                    .copied()
                    .min()
                    .unwrap_or(0);
                (k, first)
            })
            .collect();
        keys.sort_by_key(|(k, f)| (*f, (*k).clone()));
        for (k, _) in &keys {
            let c = &v.chans[*k];
            let (kind, nm) = (&k.0, &k.1);
            let mine: Vec<usize> = c
                .acts
                .iter()
                .chain(&c.nr)
                .chain(&c.restores)
                .copied()
                .filter(|p| kept.contains(p))
                .collect();
            let Some(&first) = mine.iter().min() else {
                continue;
            };
            file_like |= matches!(kind.as_str(), "file" | "instructions");
            let id = chan_id(kind, nm);
            let acted = c.acts.iter().chain(&c.restores).any(|p| kept.contains(p));
            let occ = fx.f[*mine.iter().max().unwrap_or(&first)]
                .wh()
                .map_or(0, |w| w.n[0]);
            let n = self.nd(
                &id,
                NodeKind::Channel,
                Stage::Found,
                if acted {
                    Standing::Recorded
                } else {
                    Standing::NotTested
                },
                S::fill(
                    S::L_WH_CHANNEL,
                    &[&wvocab(kind, redact), &name(Cat::Channel, &hyg(nm))],
                ),
            );
            n.rlabel = Some(S::fill(
                S::L_WH_CHANNEL,
                &[&wvocab(kind, redact), &name(Cat::Channel, &hyg(nm))],
            ));
            n.tags = vec![if acted {
                wvocab(kind, redact)
            } else {
                S::L_WH_NOT_REACHED.to_string()
            }];
            n.fields = vec![
                ("kind".into(), wvocab(kind, redact)),
                ("name".into(), name(Cat::Channel, &hyg(nm))),
                ("occurrences".into(), occ.to_string()),
            ];
            n.ev.insert(first);
            self.edge(
                EdgeKind::FoundAt,
                &wnode,
                &id,
                Basis::WithholdingId,
                Class::Signed,
            );
            // One action node per action or restore receipt.
            let mut ids = vec![id.clone()];
            for &p in c
                .acts
                .iter()
                .chain(&c.restores)
                .filter(|p| kept.contains(p))
            {
                let act = self.act_node(p);
                self.edge(
                    EdgeKind::Acted,
                    &id,
                    &act,
                    Basis::ChannelKindName,
                    Class::Signed,
                );
                ids.push(act);
            }
            let newest = *mine.iter().max().unwrap_or(&first);
            story_ch.push((newest, kind.clone(), nm.clone(), ids));
        }
        // Channels the declaration names as found and not reached, with no receipt of their own.
        for (kind, nm) in &v.declared_only {
            let Some(p) = declared else { continue };
            let id = chan_id(kind, nm);
            if self.g.nodes.contains_key(&id) {
                continue;
            }
            let n = self.nd(
                &id,
                NodeKind::Channel,
                Stage::Found,
                Standing::NotTested,
                S::fill(
                    S::L_WH_CHANNEL,
                    &[&wvocab(kind, redact), &name(Cat::Channel, &hyg(nm))],
                ),
            );
            n.rlabel = Some(S::fill(
                S::L_WH_CHANNEL,
                &[&wvocab(kind, redact), &name(Cat::Channel, &hyg(nm))],
            ));
            n.tags = vec![S::L_WH_NOT_REACHED.to_string()];
            n.fields = vec![
                ("kind".into(), wvocab(kind, redact)),
                ("name".into(), name(Cat::Channel, &hyg(nm))),
            ];
            n.ev.insert(p);
            self.edge(
                EdgeKind::FoundAt,
                &wnode,
                &id,
                Basis::WithholdingId,
                Class::Signed,
            );
        }
        // The release stops the guard for the whole withholding.
        let mut released_ids = Vec::new();
        for &p in v.released.iter().filter(|p| kept.contains(p)) {
            let act = self.act_node(p);
            self.edge(
                EdgeKind::Acted,
                &wnode,
                &act,
                Basis::WithholdingId,
                Class::Signed,
            );
            released_ids.push((p, act));
        }
        for &p in v.other.iter().filter(|p| kept.contains(p)) {
            let act = self.act_node(p);
            self.edge(
                EdgeKind::Acted,
                &wnode,
                &act,
                Basis::WithholdingId,
                Class::Signed,
            );
        }
        // The host's reports, newest last, by the sighting they name. A report whose sighting is not in the ledger draws nothing.
        let mut reports: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &p in v.reports.iter().filter(|p| kept.contains(p)) {
            if let Some(d) = fx.f[p].wh().and_then(|w| w.delivery) {
                reports
                    .entry(bare(d.sighting).to_string())
                    .or_default()
                    .push(p);
            }
        }
        let outcome_of = |p: usize| fx.f[p].wh().and_then(|w| w.delivery).map(|d| d.outcome);
        // Sightings: the leak path, from the withholding to what the guard matched.
        let mut sights: Vec<(usize, String, String, bool)> = Vec::new();
        for &p in v.sightings.iter().filter(|p| kept.contains(p)) {
            let f = &fx.f[p];
            let Some(w) = f.wh() else { continue };
            let i = f.e.index;
            let (ck, cn) = w.channel.unwrap_or(("", ""));
            let site = site_word(ck, cn).map_or_else(
                || format!("{} {}", wvocab(ck, redact), name(Cat::Channel, &hyg(cn))),
                str::to_string,
            );
            let id = format!("sight:{}", idx(i));
            let mut fields = vec![(
                "channel".to_string(),
                format!("{} {}", wvocab(ck, redact), name(Cat::Channel, &hyg(cn))),
            )];
            if let Some(sess) = f.session() {
                fields.push(("session".into(), name(Cat::Session, &sess)));
            }
            if let Some(t) = f.claim().and_then(|c| c.source.turn.as_deref()) {
                fields.push(("turn".into(), free(&hyg(t))));
            }
            if let Some(r) = w.reply {
                fields.push(("reply".into(), wvocab(r, redact)));
            }
            fields.push(("matches".into(), w.n[0].to_string()));
            fields.push(("verdict".into(), "CONTRADICTED".into()));
            fields.push(("receipt".into(), f.e.hash.clone()));
            if f.reason().is_some() {
                fields.push(("reason".into(), free(&clean(f.reason().unwrap_or("")).0)));
            }
            let reply = w.reply.map_or(String::new(), |r| wvocab(r, redact));
            let n = self.nd(
                &id,
                NodeKind::Sighting,
                Stage::Output,
                Standing::Recorded,
                S::fill(S::L_WH_SIGHT, &[&site, &idx(i)]),
            );
            n.tags = vec!["CONTRADICTED".into(), wvocab(w.rule, redact)];
            n.fields = fields;
            n.ev.insert(p);
            n.meta.insert("idx", i.to_string());
            self.edge(
                EdgeKind::FoundIn,
                &wnode,
                &id,
                Basis::WithholdingId,
                Class::Signed,
            );
            // The host's newest report that it acted on the reply, or did not, is the ledger's statement of it; not_known is not.
            let stated = reports
                .get(bare(&f.e.hash))
                .and_then(|r| r.last())
                .and_then(|&r| outcome_of(r))
                .is_some_and(|o| matches!(o, "acted_on" | "not_acted_on"));
            if !stated {
                self.gap("reply_not_honoured_not_recorded", Some(&id), Stage::Output);
            }
            sights.push((p, id.clone(), format!("{site}\u{4}{reply}"), stated));
        }
        // What the host said about each sighting: an `act` node from the sighting, the host's word and not the ledger's.
        let mut report_steps: Vec<(usize, String, String)> = Vec::new();
        for (hash, ps) in &reports {
            let Some((sp, sid, _, _)) = sights
                .iter()
                .find(|(sp, ..)| bare(&fx.f[*sp].e.hash) == hash.as_str())
            else {
                continue;
            };
            let Some(&p) = ps.iter().max_by_key(|&&p| self.cx.idx(p)) else {
                continue;
            };
            let f = &fx.f[p];
            let Some(d) = f.wh().and_then(|w| w.delivery) else {
                continue;
            };
            let i = f.e.index;
            let said = match d.outcome {
                "acted_on" => "acted on",
                "not_acted_on" => "did not act on",
                _ => "does not know about",
            };
            let id = format!("act:{}", idx(i));
            let reply = f.wh().and_then(|w| w.reply).unwrap_or("");
            let mut fields = vec![
                ("rule".to_string(), wvocab("delivery_reported", redact)),
                ("outcome".into(), wvocab(d.outcome, redact)),
                ("reply".into(), wvocab(reply, redact)),
            ];
            let who: Vec<String> = [d.harness, d.agent]
                .iter()
                .flatten()
                .map(|s| hyg(s))
                .collect();
            if !who.is_empty() {
                fields.push(("reporter".into(), free(&who.join(" / "))));
            }
            if let Some(n) = d.note {
                fields.push(("note".into(), free(&hyg(n))));
            }
            if let Some(v) = f.verdict() {
                fields.push(("verdict".into(), vword(v).into()));
            }
            fields.push(("recorded as".into(), S::WH_DECLARED_BY_HOST.into()));
            fields.push(("receipt".into(), f.e.hash.clone()));
            if f.reason().is_some() {
                fields.push(("reason".into(), free(&clean(f.reason().unwrap_or("")).0)));
            }
            let earlier: Vec<String> = ps
                .iter()
                .filter(|&&q| q != p)
                .map(|&q| format!("#{}", self.cx.idx(q)))
                .collect();
            if !earlier.is_empty() {
                fields.push(("earlier reports".into(), earlier.join(", ")));
            }
            let n = self.nd(
                &id,
                NodeKind::Act,
                Stage::Output,
                Standing::Declared,
                S::fill(S::L_WH_HOST, &[said, &idx(i)]),
            );
            n.tags = vec![wvocab("delivery_reported", redact), S::L_WH_REPORTED.into()];
            n.fields = fields;
            // The earlier reports it names are cited too, so a bundle keeps them and the page rebuilds from it.
            n.ev.extend(ps.iter().copied());
            n.meta.insert("idx", i.to_string());
            let sid = sid.clone();
            self.edge(
                EdgeKind::Acted,
                &sid,
                &id,
                Basis::DeliverySighting,
                Class::Declared,
            );
            report_steps.push((
                p,
                id,
                S::fill(
                    S::SY_WH_HOST,
                    &[
                        &idx(i),
                        said,
                        &wvocab(reply, redact),
                        &idx(self.cx.idx(*sp)),
                    ],
                ),
            ));
        }
        // Verify checks that name this withholding (`inputs.withdrawal.ref`).
        let mut check_ids: Vec<(usize, String)> = Vec::new();
        for &p in v.checks.iter().filter(|p| kept.contains(p)) {
            let f = &fx.f[p];
            let Some(r) = f.rev() else { continue };
            let i = f.e.index;
            let rn = hyg(r.route_name);
            let rule = r.rule.map(|x| vocab(x, redact));
            let id = format!("check:{}", idx(i));
            let standing = match r.rule {
                Some("not_observed") => Standing::NotObserved,
                Some("control_found") => Standing::Recorded,
                x if is_leak(x) => Standing::Recorded,
                _ => Standing::Undecided,
            };
            let rword = rule.clone().unwrap_or_else(|| "no rule recorded".into());
            let mut fields = vec![
                ("rule".to_string(), rword.clone()),
                ("route".into(), name(Cat::Route, &rn)),
                ("route kind".into(), vocab(r.route_kind, redact)),
            ];
            if f.reason().is_some() {
                fields.push(("reason".into(), free(&clean(f.reason().unwrap_or("")).0)));
            }
            fields.push(("receipt".into(), f.e.hash.clone()));
            let n = self.nd(
                &id,
                NodeKind::Check,
                Stage::Action,
                standing,
                format!("#{} on {}: {rword}", idx(i), name(Cat::Route, &rn)),
            );
            n.tags = rule.iter().cloned().collect();
            n.fields = fields;
            n.ev.insert(p);
            n.meta.insert("idx", i.to_string());
            n.meta.insert("decl", r.w_sha.to_string());
            n.meta
                .insert("route", format!("{}/{rn}", vocab(r.route_kind, redact)));
            n.meta.insert("rule", rword);
            self.edge(
                EdgeKind::CheckedOn,
                &wnode,
                &id,
                Basis::WithdrawalRef,
                Class::Signed,
            );
            check_ids.push((p, id));
        }
        let positions: Vec<usize> = check_ids.iter().map(|(p, _)| *p).collect();
        for (pc, c) in &check_ids {
            if let Some(pw) = control_partner(fx, &positions, *pc)
                && let Some((_, w)) = check_ids.iter().find(|(p, _)| *p == pw)
            {
                self.edge(EdgeKind::ControlFor, c, w, Basis::ControlFor, Class::Signed);
            }
        }
        // Routes the newest check says were not tested, and the route classes it never sees.
        let newest_check = check_ids.iter().map(|(p, _)| *p).max();
        if let Some(p) = newest_check
            && let Some(r) = fx.f[p].rev()
        {
            for un in &r.unobserved {
                let un = hyg(un);
                let rid = format!("route:{}", key(Cat::Route, &un, &h16(&["untested", &un])));
                let n = self.nd(
                    &rid,
                    NodeKind::Route,
                    Stage::Now,
                    Standing::NotTested,
                    format!("{} (not tested)", name(Cat::Route, &un)),
                );
                n.tags = vec!["declared".into(), "not tested".into()];
                n.fields = vec![
                    ("name".into(), name(Cat::Route, &un)),
                    ("note".into(), S::L_NOT_TESTED.into()),
                ];
                n.ev.insert(p);
                self.edge(
                    EdgeKind::DeclaredUntested,
                    &wnode,
                    &rid,
                    Basis::ObservedUnobserved,
                    Class::Declared,
                );
            }
            let cid = format!("check:{}", idx(fx.f[p].e.index));
            let g = self.gap("never_observed", Some(&cid), Stage::Now);
            let list = r.never.join("; ");
            if let Some(n) = self.g.nodes.get_mut(&g) {
                n.fields
                    .push((S::NEVER_OBSERVED_FIELD.into(), free(&hyg(&list))));
            }
        }
        // What the ledger holds no receipt for, and what this withholding never reaches.
        let missing = ix.wh_missing(&v);
        if !missing.is_empty() {
            let g = self.gap("receipt_not_recorded", Some(&wnode), Stage::Found);
            if let Some(n) = self.g.nodes.get_mut(&g) {
                n.fields.push(("missing".into(), missing.join("; ")));
            }
        }
        let never_list = kept
            .iter()
            .rev()
            .find_map(|&p| fx.f[p].wh().filter(|w| !w.never.is_empty()))
            .map(|w| w.never.join("; "))
            .unwrap_or_default();
        let ng = self.gap("never_reached", Some(&wnode), Stage::Now);
        if let Some(n) = self.g.nodes.get_mut(&ng) {
            n.fields
                .push((S::NEVER_REACHED_FIELD.into(), free(&hyg(&never_list))));
        }
        if file_like {
            self.files_gap(&wnode);
        }
        self.boundary();
        let summary = self.summary(&wnode, &statement, Vec::new());

        // The story.
        if declared.is_some() {
            let mut ids = vec![wnode.clone()];
            ids.extend(src.as_ref().map(|s| format!("source:{s}")));
            self.story.0.push((
                S::fill(
                    S::SY_WH_DECLARED,
                    &[
                        &name(Cat::Subject, &label),
                        &name(Cat::Tenant, &hyg(w0.as_ref().map_or("", |w| w.scope))),
                    ],
                ),
                ids,
            ));
            if let Some(sha) = &src {
                self.story.0.push((
                    S::fill(S::SY_WH_DOC, &[&format!("sha256:{sha}")]),
                    vec![format!("source:{sha}")],
                ));
            }
        } else {
            self.story
                .0
                .push((S::SY_WH_DECLARED_NONE.into(), vec![wnode.clone()]));
        }
        let say = |b: &Bld, p: usize| -> String {
            let f = &b.cx.fx.f[p];
            let rule = f.wh().map_or("", |w| w.rule);
            if b.cx.redact || f.reason().is_none() {
                act_word(rule).map_or_else(|| wvocab(rule, true), str::to_string)
            } else {
                let r = clean(f.reason().unwrap_or("")).0;
                free(r.strip_suffix('.').unwrap_or(&r))
            }
        };
        let mut steps: Vec<(u64, String, Vec<String>)> = Vec::new();
        for (p, kind, nm, ids) in &story_ch {
            let t = S::fill(
                S::SY_WH_CHANNEL,
                &[
                    &format!("{} {}", wvocab(kind, redact), name(Cat::Channel, &hyg(nm))),
                    &say(self, *p),
                    &idx(self.cx.idx(*p)),
                ],
            );
            steps.push((self.cx.idx(*p), t, ids.clone()));
        }
        for (p, act) in &released_ids {
            steps.push((
                self.cx.idx(*p),
                S::fill(S::SY_WH_RELEASED, &[&idx(self.cx.idx(*p))]),
                vec![act.clone()],
            ));
        }
        for (p, id, both, stated) in &sights {
            let (site, reply) = both.split_once('\u{4}').unwrap_or((both, ""));
            let reply = if reply.is_empty() {
                "not recorded"
            } else {
                reply
            };
            let mut nodes = vec![id.clone()];
            if !stated {
                nodes.push(format!("gap:reply_not_honoured_not_recorded:{id}"));
            }
            steps.push((
                self.cx.idx(*p),
                S::fill(
                    if *stated {
                        S::SY_WH_SIGHT_STATED
                    } else {
                        S::SY_WH_SIGHT
                    },
                    &[&idx(self.cx.idx(*p)), site, reply],
                ),
                nodes,
            ));
        }
        for (p, id, text) in report_steps {
            steps.push((self.cx.idx(p), text, vec![id]));
        }
        // The newest check on each route, as a source's story tells it.
        let mut newest: BTreeMap<String, usize> = BTreeMap::new();
        for (p, id) in &check_ids {
            if fx.f[*p].rev().is_some_and(|r| !r.control) {
                let route = self.g.nodes[id]
                    .meta
                    .get("route")
                    .cloned()
                    .unwrap_or_default();
                let e = newest.entry(route).or_insert(*p);
                if self.cx.idx(*p) >= self.cx.idx(*e) {
                    *e = *p;
                }
            }
        }
        for (_, p) in newest {
            let Some(r) = fx.f[p].rev() else { continue };
            let rname = key(Cat::Route, &hyg(r.route_name), &hyg(r.route_name));
            let say_c = if redact || fx.f[p].reason().is_none() {
                r.rule
                    .map_or("no rule recorded".into(), |x| vocab(x, redact))
            } else {
                let t = clean(fx.f[p].reason().unwrap_or("")).0;
                free(t.strip_suffix('.').unwrap_or(&t))
            };
            steps.push((
                self.cx.idx(p),
                S::fill(S::SY_CHECK, &[&rname, &idx(self.cx.idx(p)), &say_c]),
                vec![format!("check:{}", idx(self.cx.idx(p)))],
            ));
        }
        steps.sort_by_key(|(i, _, _)| *i);
        self.story
            .0
            .extend(steps.into_iter().map(|(_, t, n)| (t, n)));
        let t = if redact {
            S::SY_WH_NEVER_HIDDEN.to_string()
        } else {
            S::fill(S::SY_WH_NEVER, &[&free(&hyg(&never_list))])
        };
        self.story.0.push((t, vec![ng]));
        self.close(&statement, &summary);
        Ok(Done {
            status,
            statement,
            subject_id: wnode,
            subject_label: cut(&label, 80),
            subject_rlabel: S::fill(S::L_WH, &[&wslot]),
        })
    }

    /// One `act` node for an action, restore or release receipt.
    fn act_node(&mut self, p: usize) -> String {
        let fx = self.cx.fx;
        let redact = self.cx.redact;
        let f = &fx.f[p];
        let i = f.e.index;
        let id = format!("act:{}", idx(i));
        let w = f.wh();
        let rule = w.as_ref().map_or("", |w| w.rule);
        let word = act_word(rule).map_or_else(|| wvocab(rule, redact), str::to_string);
        let reported = rule.ends_with("_reported") || rule.ends_with("_reconciled");
        let mut fields = vec![("rule".to_string(), wvocab(rule, redact))];
        if let Some(w) = &w {
            if let Some((ck, cn)) = w.channel {
                fields.push((
                    "channel".into(),
                    format!("{} {}", wvocab(ck, redact), name(Cat::Channel, &hyg(cn))),
                ));
            }
            for (k, n) in ["occurrences", "applied", "skipped", "failed", "pending"]
                .iter()
                .zip(w.n)
            {
                if n > 0 {
                    fields.push(((*k).to_string(), n.to_string()));
                }
            }
            if let Some((act, actor)) = w.act {
                fields.push(("action".into(), wvocab(act, redact)));
                fields.push(("by".into(), wvocab(actor, redact)));
            }
            for (k, h) in [("pre sha256", w.pre), ("post sha256", w.post)] {
                if let Some(h) = h {
                    fields.push((k.into(), hyg(h)));
                }
            }
        }
        if let Some(v) = f.verdict() {
            fields.push(("verdict".into(), vword(v).into()));
        }
        fields.push(("receipt".into(), f.e.hash.clone()));
        if f.reason().is_some() {
            fields.push(("reason".into(), free(&clean(f.reason().unwrap_or("")).0)));
        }
        let n = self.nd(
            &id,
            NodeKind::Act,
            Stage::Action,
            if reported {
                Standing::Declared
            } else {
                Standing::Recorded
            },
            S::fill(S::L_WH_ACT, &[&word, &idx(i)]),
        );
        n.tags = vec![wvocab(rule, redact)];
        if reported {
            n.tags.push(S::L_WH_REPORTED.into());
        }
        n.fields = fields;
        n.ev.insert(p);
        n.meta.insert("idx", i.to_string());
        id
    }
}
