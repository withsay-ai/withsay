//! The source-version closure (§4.6): grounding uses, declarations, checks, routes, untested routes.
use super::*;
use crate::text::vocab;

struct Chk {
    pos: usize,
    id: String,
    route: String,
    rn: String,
    rule: Option<String>,
    control: bool,
}

impl<'a> Bld<'a> {
    pub(super) fn source_doc(&mut self, s: &Subject) -> Result<Done, LineageError> {
        let sha = s.id.strip_prefix("source:").unwrap_or(&s.id).to_string();
        let ix = self.cx.ix;
        let uses: Vec<usize> = ix
            .uses
            .get(sha.as_str())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|&p| self.take(p))
            .collect();
        let revs: Vec<usize> = ix
            .revs
            .get(sha.as_str())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|&p| self.take(p))
            .collect();
        if uses.is_empty() && revs.is_empty() && self.g.excluded.is_empty() {
            return Err(LineageError::NotFound(format!("no receipt for {}", s.id)));
        }
        let (status, statement) = ix.source_status(&sha);
        let nm = hyg(source_name(ix, &sha));
        let src = format!("source:{sha}");
        let first_pos = uses
            .iter()
            .chain(&revs)
            .copied()
            .min_by_key(|&p| self.cx.idx(p));
        {
            let mut fields = vec![
                ("name".to_string(), name(Cat::Source, &nm)),
                ("sha256".into(), format!("sha256:{sha}")),
            ];
            if let Some(b) = revs
                .iter()
                .find_map(|&p| self.cx.fx.f[p].rev().and_then(|r| r.src_bytes))
            {
                fields.push(("bytes".into(), free(&b.to_string())));
            }
            let others = ix
                .versions
                .get(source_name(ix, &sha))
                .map_or(0, |v| v.iter().filter(|x| **x != sha).count());
            if others > 0 {
                fields.push((
                    crate::OTHER_VERSIONS_FIELD.into(),
                    free(&format!("{others} (not joined)")),
                ));
            }
            let n = self.nd(
                &src,
                NodeKind::Source,
                Stage::Origin,
                Standing::Recorded,
                format!("{}@{}", name(Cat::Source, &nm), short(&sha)),
            );
            n.tags = vec!["declared".into()];
            n.fields = fields;
            n.ev.extend(first_pos);
        }
        // Grounding uses, with their claims, sessions and errata.
        let mut by_claim: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
        let mut use_sessions = BTreeSet::new();
        let mut use_ids = Vec::new();
        for &p in &uses {
            let f = &self.cx.fx.f[p];
            let i = f.e.index;
            let id = format!("use:{}", idx(i));
            let v = f.verdict().map_or("UNKNOWN", vword);
            let mut label = S::fill(S::L_AT, &[v, &idx(i)]);
            if f.verdict() == Some(Verdict::Verified) && f.rule() == Some("found") {
                label = format!("{label}: {}", S::L_FOUND_IN_SOURCE);
            } else if let Some(r) = f.rule() {
                label = format!("{label}: {}", vocab(r, self.cx.redact));
            }
            let mut fields = vec![("verdict".to_string(), v.to_string())];
            if let Some(r) = f.rule() {
                fields.push(("rule".into(), vocab(r, self.cx.redact)));
            }
            fields.push(("receipt".into(), f.e.hash.clone()));
            if f.reason().is_some() {
                fields.push(("reason".into(), free(&clean(f.reason().unwrap_or("")).0)));
            }
            let mut tags = vec![v.to_string()];
            if let Some(r) = f.rule() {
                tags.push(vocab(r, self.cx.redact));
            }
            let sess = f.session();
            let cid = f.claim().map(|c| c.id.clone()).unwrap_or_default();
            let n = self.nd(&id, NodeKind::Use, Stage::Found, Standing::Recorded, label);
            n.tags = tags;
            n.fields = fields;
            n.ev.insert(p);
            n.meta.insert("idx", i.to_string());
            n.meta.insert("verdict", v.to_string());
            if let Some(s) = &sess {
                n.meta.insert("session", s.clone());
                use_sessions.insert(s.clone());
            }
            self.edge(
                EdgeKind::CheckedAgainst,
                &id,
                &src,
                Basis::InputsSourcesSha256,
                Class::Signed,
            );
            by_claim.entry(cid).or_default().push((p, id.clone()));
            use_ids.push(id);
        }
        let mut claim_nodes = Vec::new();
        for (cid, us) in &by_claim {
            let (cnode, _) = self.claim_head(cid, us[0].0);
            if cnode.is_empty() {
                continue;
            }
            for (_, uid) in us {
                self.edge(
                    EdgeKind::UsesClaim,
                    uid,
                    &cnode,
                    Basis::ClaimId,
                    Class::Signed,
                );
            }
            let mut co = CO::default();
            self.erratum_nodes(cid, &cnode, us, &mut co);
            claim_nodes.push(cnode);
        }
        // Declarations: one per `withdrawal_sha256` and `inputs.withdrawal.ref`. The hash covers the version, tenant,
        // purpose and a second-precision time, so two withholdings declared in the same second share it.
        let mut decls: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for &p in &revs {
            if let Some(r) = self.cx.fx.f[p].rev() {
                let k = (r.w_sha.to_string(), r.wref.unwrap_or_default().to_string());
                decls.entry(k).or_default().push(p);
            }
        }
        // In ledger order: the order of the hashes says nothing, and they change with the declaration time.
        let mut decls: Vec<_> = decls.into_iter().collect();
        decls.sort_by_key(|(k, ps)| (self.cx.idx(ps[0]), k.clone()));
        let mut story_checks: Vec<(String, Vec<Chk>)> = Vec::new();
        let mut untested_ids: Vec<String> = Vec::new();
        let mut untested_names: Vec<String> = Vec::new();
        let mut decl_nodes = Vec::new();
        let mut earlier: Vec<(String, String)> = Vec::new();
        for ((w, wref), ps) in &decls {
            let Some(r0) = self.cx.fx.f[ps[0]].rev() else {
                continue;
            };
            let dkey = match wref.is_empty() {
                true => hyg(w),
                false => format!("{}-{}", hyg(w), &h16(&[wref])[..8]),
            };
            let did = format!("decl:{dkey}");
            let tenant = hyg(r0.tenant);
            let eff = hyg(r0.effective);
            let mut fields = vec![
                ("tenant".to_string(), name(Cat::Tenant, &tenant)),
                ("effective".into(), time(&eff)),
            ];
            if let Some(p) = r0.purpose {
                fields.push(("purpose".into(), name(Cat::Purpose, &hyg(p))));
            }
            if let Some(b) = r0.by {
                fields.push(("by".into(), name(Cat::By, &hyg(b))));
            }
            fields.push(("withdrawal sha256".into(), sha_label(w)));
            let n = self.nd(
                &did,
                NodeKind::Declaration,
                Stage::Origin,
                Standing::Declared,
                S::fill(
                    S::L_DECLARED,
                    &[&name(Cat::Tenant, &tenant), text::day(&eff)],
                ),
            );
            n.tags = vec!["declared".into()];
            n.fields = fields;
            n.ev.insert(ps[0]);
            self.edge(
                EdgeKind::Declares,
                &did,
                &src,
                Basis::WithdrawalSourceSha256,
                Class::Declared,
            );
            decl_nodes.push((did.clone(), tenant.clone(), eff.clone()));
            let mut chks: Vec<Chk> = Vec::new();
            for &p in ps {
                let f = &self.cx.fx.f[p];
                let Some(r) = f.rev() else { continue };
                let i = f.e.index;
                let rn = hyg(r.route_name);
                let redact = self.cx.redact;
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
                let label = format!("#{} on {}: {rword}", idx(i), name(Cat::Route, &rn));
                let n = self.nd(&id, NodeKind::Check, Stage::Action, standing, label);
                n.tags = rule.iter().cloned().collect();
                n.fields = fields;
                n.ev.insert(p);
                n.meta.insert("idx", i.to_string());
                n.meta.insert("decl", dkey.clone());
                n.meta
                    .insert("route", format!("{}/{rn}", vocab(r.route_kind, redact)));
                n.meta.insert("rule", rword.clone());
                self.edge(
                    EdgeKind::CheckedOn,
                    &did,
                    &id,
                    Basis::WithdrawalSha256,
                    Class::Signed,
                );
                let rid = format!("route:{}", key(Cat::Route, &rn, &h16(&[r.route_kind, &rn])));
                {
                    let n = self.nd(
                        &rid,
                        NodeKind::Route,
                        Stage::Found,
                        Standing::Declared,
                        format!("route {}", key(Cat::Route, &rn, &rn)),
                    );
                    n.tags = vec!["declared".into()];
                    n.fields = vec![
                        ("route kind".into(), vocab(r.route_kind, redact)),
                        ("name".into(), name(Cat::Route, &rn)),
                    ];
                    n.ev.insert(p);
                }
                self.edge(
                    EdgeKind::CheckedOn,
                    &id,
                    &rid,
                    Basis::RouteKindName,
                    Class::Signed,
                );
                chks.push(Chk {
                    pos: p,
                    id,
                    route: rid,
                    rn: rn.clone(),
                    rule,
                    control: r.control,
                });
            }
            // A control check joins the withdrawn-source check of the same request.
            let positions: Vec<usize> = chks.iter().map(|c| c.pos).collect();
            for c in chks.iter().filter(|c| c.control) {
                if let Some(pw) = control_partner(self.cx.fx, &positions, c.pos)
                    && let Some(w2) = chks.iter().find(|w2| w2.pos == pw)
                {
                    let (a, b) = (c.id.clone(), w2.id.clone());
                    self.edge(
                        EdgeKind::ControlFor,
                        &a,
                        &b,
                        Basis::ControlFor,
                        Class::Signed,
                    );
                }
            }
            // Untested routes: the names in the newest receipt of the declaration.
            let newest = *ps.iter().max_by_key(|&&p| self.cx.idx(p)).unwrap_or(&ps[0]);
            if let Some(rn) = self.cx.fx.f[newest].rev() {
                for un in rn.unobserved {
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
                    n.ev.insert(newest);
                    self.edge(
                        EdgeKind::DeclaredUntested,
                        &did,
                        &rid,
                        Basis::ObservedUnobserved,
                        Class::Declared,
                    );
                    if !untested_ids.contains(&rid) {
                        untested_ids.push(rid);
                        untested_names.push(name(Cat::Route, &un));
                    }
                }
            }
            story_checks.push((did, chks));
        }
        // Earlier results that differ from the newest on the same route, whichever declaration they were taken under.
        let mut per_route: BTreeMap<&str, Vec<&Chk>> = BTreeMap::new();
        for c in story_checks
            .iter()
            .flat_map(|(_, cs)| cs)
            .filter(|c| !c.control)
        {
            per_route.entry(c.route.as_str()).or_default().push(c);
        }
        for cs in per_route.values() {
            let new = cs.iter().max_by_key(|c| self.cx.idx(c.pos)).copied();
            if let Some(new) = new {
                for c in cs
                    .iter()
                    .filter(|c| c.rule != new.rule && self.cx.idx(c.pos) < self.cx.idx(new.pos))
                {
                    let rname = self.g.nodes[&c.id].fields[1].1.clone();
                    earlier.push((
                        format!(
                            "#{} {} on {}, before #{} {}",
                            idx(self.cx.idx(c.pos)),
                            c.rule.clone().unwrap_or_default(),
                            rname,
                            idx(self.cx.idx(new.pos)),
                            new.rule.clone().unwrap_or_default()
                        ),
                        c.id.clone(),
                    ));
                }
            }
        }
        self.boundary();
        // never observed / no check
        let newest_chk = story_checks
            .iter()
            .flat_map(|(_, cs)| cs.iter())
            .max_by_key(|c| self.cx.idx(c.pos));
        if let Some(c) = newest_chk {
            let cid = c.id.clone();
            let list = self.cx.fx.f[c.pos]
                .rev()
                .map(|r| r.never.join("; "))
                .unwrap_or_default();
            let g = self.gap("never_observed", Some(&cid), Stage::Now);
            if let Some(n) = self.g.nodes.get_mut(&g) {
                n.fields
                    .push((S::NEVER_OBSERVED_FIELD.into(), free(&hyg(&list))));
            }
            untested_ids.push(g);
        } else if self.g.excluded.is_empty() || !revs.is_empty() {
            self.gap("no_check", Some(&src), Stage::Now);
        }
        let mut extra: Vec<(String, String)> = Vec::new();
        for (t, _) in earlier.iter().take(5) {
            extra.push(("earlier result that differs".into(), t.clone()));
        }
        if earlier.len() > 5 {
            extra.push((
                "earlier results that differ".into(),
                format!("+{} more", earlier.len() - 5),
            ));
        }
        if !untested_names.is_empty() {
            extra.push(("not tested".into(), untested_names.join(", ")));
        }
        let summary = self.summary(&src, &statement, extra);
        self.source_story(
            &src,
            &nm,
            &sha,
            &uses,
            &use_ids,
            &use_sessions,
            &decl_nodes,
            &story_checks,
            &untested_ids,
            &untested_names,
            &statement,
            &summary,
        );
        let _ = claim_nodes;
        Ok(Done {
            status,
            statement,
            subject_id: src.clone(),
            subject_label: source_label(ix, &sha),
            subject_rlabel: format!("{}@{}", name(Cat::Source, &nm), short(&sha)),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn source_story(
        &mut self,
        src: &str,
        nm: &str,
        sha: &str,
        uses: &[usize],
        use_ids: &[String],
        sessions: &BTreeSet<String>,
        decls: &[(String, String, String)],
        checks: &[(String, Vec<Chk>)],
        untested_ids: &[String],
        untested_names: &[String],
        statement: &str,
        summary: &str,
    ) {
        if uses.is_empty() {
            self.story
                .0
                .push((S::SY_SOURCE_NONE.into(), vec![src.to_string()]));
        } else {
            let mut ids = vec![src.to_string()];
            ids.extend(use_ids.iter().take(12).cloned());
            self.story.0.push((
                S::fill(
                    S::SY_SOURCE,
                    &[
                        &name(Cat::Source, nm),
                        short(sha),
                        &uses.len().to_string(),
                        pl(uses.len()),
                        &sessions.len().to_string(),
                        pl(sessions.len()),
                    ],
                ),
                ids,
            ));
        }
        for (did, tenant, eff) in decls {
            self.story.0.push((
                S::fill(S::SY_DECLARED, &[&name(Cat::Tenant, tenant), &time(eff)]),
                vec![did.clone()],
            ));
            let Some((_, chks)) = checks.iter().find(|(d, _)| d == did) else {
                continue;
            };
            let mut routes: BTreeMap<&str, Vec<&Chk>> = BTreeMap::new();
            for c in chks.iter().filter(|c| !c.control) {
                routes.entry(c.route.as_str()).or_default().push(c);
            }
            for (rid, mut cs) in routes {
                cs.sort_by_key(|c| self.cx.idx(c.pos));
                let Some(new) = cs.last().copied() else {
                    continue;
                };
                let rname = key(Cat::Route, &new.rn, &new.rn);
                let ni = self.cx.idx(new.pos);
                let say = |b: &Bld, c: &Chk| -> String {
                    let f = &b.cx.fx.f[c.pos];
                    if b.cx.redact || f.reason().is_none() {
                        c.rule.clone().unwrap_or_else(|| "no rule recorded".into())
                    } else {
                        let r = clean(f.reason().unwrap_or("")).0;
                        free(r.strip_suffix('.').unwrap_or(&r))
                    }
                };
                let t = S::fill(S::SY_CHECK, &[&rname, &idx(ni), &say(self, new)]);
                self.story
                    .0
                    .push((t, vec![new.id.clone(), rid.to_string()]));
                for c in cs
                    .iter()
                    .filter(|c| c.rule != new.rule && !std::ptr::eq(**c, new))
                {
                    let t = S::fill(S::SY_EARLIER, &[&idx(self.cx.idx(c.pos)), &say(self, c)]);
                    self.story.0.push((t, vec![c.id.clone()]));
                }
                let positions: Vec<usize> = chks.iter().map(|c| c.pos).collect();
                for c in chks.iter().filter(|c| c.control) {
                    if control_partner(self.cx.fx, &positions, c.pos) == Some(new.pos) {
                        let w = if c.rule.as_deref() == Some("control_found") {
                            S::L_CHECK_FOUND
                        } else {
                            S::L_CHECK_NOT_OBSERVED
                        };
                        self.story
                            .0
                            .push((S::fill(S::SY_CONTROL, &[w]), vec![c.id.clone()]));
                    }
                }
            }
        }
        if !untested_ids.is_empty() {
            let list = self
                .g
                .nodes
                .values()
                .find(|n| n.kind == NodeKind::Gap && n.fields[0].1 == "never_observed")
                .and_then(|n| n.fields.get(2))
                .map(|f| f.1.clone())
                .unwrap_or_default();
            let hide = self.cx.redact;
            let t = match (untested_names.is_empty(), hide) {
                (true, false) => S::fill(S::SY_NEVER, &[&list]),
                (true, true) => S::SY_NEVER_HIDDEN.to_string(),
                (false, false) => S::fill(S::SY_UNTESTED, &[&untested_names.join(", "), &list]),
                (false, true) => S::fill(S::SY_UNTESTED_HIDDEN, &[&untested_names.join(", ")]),
            };
            self.story.0.push((t, untested_ids.to_vec()));
        }
        self.close(statement, summary);
    }
}
