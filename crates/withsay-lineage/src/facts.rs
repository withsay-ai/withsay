//! One pass over the entries: time, and typed access to the fields lineage reads.
//! Everything is borrowed from the entries; JSON is read by pointer and never trusted for shape.
use crate::model::TimeBasis;
use crate::{Entry, text};
use serde_json::Value;
use withsay_core::{Claim, ClaimType, ErratumAction, PredicateKind, Statement, Verdict};

pub(crate) const REVOCATION: &str = "source.revocation";
pub(crate) const GROUNDING: &str = "source.grounding";
pub(crate) const WITHHOLDING: &str = "subject.withholding";

pub(crate) struct Fact<'a> {
    pub e: &'a Entry,
    pub st: Option<&'a Statement>,
    pub time: Option<&'a str>,
    pub basis: TimeBasis,
}

pub(crate) struct Facts<'a> {
    pub f: Vec<Fact<'a>>,
}

/// One `source.grounding` input.
pub(crate) struct Src<'a> {
    pub name: &'a str,
    pub sha: &'a str,
}

/// The fields of a `source.revocation` receipt that lineage joins on.
pub(crate) struct Rev<'a> {
    pub control: bool,
    pub w_sha: &'a str,
    pub src_id: &'a str,
    pub src_sha: &'a str,
    pub src_bytes: Option<u64>,
    pub tenant: &'a str,
    pub purpose: Option<&'a str>,
    pub by: Option<&'a str>,
    pub effective: &'a str,
    pub route_kind: &'a str,
    pub route_name: &'a str,
    pub route_sha: &'a str,
    pub started: &'a str,
    pub rule: Option<&'a str>,
    pub unobserved: Vec<&'a str>,
    pub never: Vec<&'a str>,
    /// `inputs.withdrawal.ref`: the withholding a verify receipt belongs to.
    pub wref: Option<&'a str>,
}

/// The fields of a `subject.withheld` or `subject.restored` receipt that lineage joins on (unlearn design section 6).
pub(crate) struct Wh<'a> {
    pub id: &'a str,
    pub rule: &'a str,
    /// `inputs.channel`; absent on the declaration and the release.
    pub channel: Option<(&'a str, &'a str)>,
    pub label: &'a str,
    pub sha: Option<&'a str>,
    pub hs: Option<&'a str>,
    pub bytes: Option<u64>,
    pub scope: &'a str,
    pub purpose: Option<&'a str>,
    pub recovery: &'a str,
    pub draft: &'a str,
    pub markers: Option<usize>,
    pub act: Option<(&'a str, &'a str)>,
    /// occurrences, applied, skipped, failed, pending
    pub n: [u64; 5],
    pub reply: Option<&'a str>,
    pub pre: Option<&'a str>,
    pub post: Option<&'a str>,
    pub not_reached: Vec<&'a str>,
    pub never: Vec<&'a str>,
    /// `inputs.delivery` of a delivery report.
    pub delivery: Option<Delivery<'a>>,
}

/// What a host said about a sighting: its word, not an observation.
pub(crate) struct Delivery<'a> {
    pub sighting: &'a str,
    pub outcome: &'a str,
    pub harness: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub note: Option<&'a str>,
}

fn s<'a>(v: &'a Value, p: &str) -> Option<&'a str> {
    v.pointer(p).and_then(Value::as_str)
}

fn list<'a>(v: &'a Value, p: &str) -> Vec<&'a str> {
    v.pointer(p)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

impl<'a> Facts<'a> {
    /// `created_at` as the index derives it: probe start, else the previous readable receipt's time.
    pub fn new(entries: &'a [Entry]) -> Facts<'a> {
        let mut prev: Option<&'a str> = None;
        let mut f = Vec::with_capacity(entries.len());
        for e in entries {
            let st = e.statement.as_ref();
            let (time, basis) = match st {
                None => (None, TimeBasis::None),
                Some(st) => {
                    let t = match st.predicate.probe.as_ref() {
                        Some(p) => Some((p.started.as_str(), TimeBasis::Probe)),
                        None => prev.map(|t| (t, TimeBasis::Inherited)),
                    };
                    prev = t.map(|x| x.0).or(prev);
                    match t {
                        Some((t, b)) => (Some(t), b),
                        None => (None, TimeBasis::None),
                    }
                }
            };
            f.push(Fact { e, st, time, basis });
        }
        Facts { f }
    }
}

impl<'a> Fact<'a> {
    pub fn claim(&self) -> Option<&'a Claim> {
        self.st.and_then(|s| s.predicate.claim.as_ref())
    }

    pub fn is_verdict(&self) -> bool {
        self.st
            .is_some_and(|s| s.predicate.kind == PredicateKind::Verdict)
            && self.claim().is_some()
    }

    pub fn verdict(&self) -> Option<Verdict> {
        self.st.and_then(|s| s.predicate.verdict)
    }

    pub fn reason(&self) -> Option<&'a str> {
        self.st.and_then(|s| s.predicate.reason.as_deref())
    }

    pub fn probe_kind(&self) -> Option<&'a str> {
        self.st
            .and_then(|s| s.predicate.probe.as_ref())
            .map(|p| p.kind.as_str())
    }

    pub fn rule(&self) -> Option<&'a str> {
        let p = self.st?.predicate.probe.as_ref()?;
        s(&p.observed, "/rule")
    }

    pub fn action(&self) -> Option<ErratumAction> {
        let p = &self.st?.predicate;
        (p.kind == PredicateKind::Erratum && p.erratum.is_some())
            .then_some(p.action)
            .flatten()
    }

    pub fn erratum(&self) -> Option<&'a withsay_core::Erratum> {
        self.st.and_then(|s| s.predicate.erratum.as_ref())
    }

    /// The evidence `kind` column.
    pub fn ev_kind(&self) -> &'static str {
        let Some(st) = self.st else {
            return "unreadable";
        };
        match st.predicate.kind {
            PredicateKind::KeyRotation => "key_rotation",
            PredicateKind::Erratum => match st.predicate.action {
                Some(ErratumAction::Strike) => "strike",
                Some(ErratumAction::Undo) => "undo",
                Some(ErratumAction::Withdraw) => "withdraw",
                _ => "erratum",
            },
            PredicateKind::Verdict => {
                if self.probe_kind() == Some(REVOCATION) {
                    "revocation"
                } else if self.probe_kind() == Some(WITHHOLDING) {
                    "withholding"
                } else {
                    "verdict"
                }
            }
        }
    }

    /// `inputs.sources[]` of a grounding receipt.
    pub fn ground_sources(&self) -> Vec<Src<'a>> {
        if !self.is_verdict() || self.probe_kind() != Some(GROUNDING) {
            return Vec::new();
        }
        let Some(p) = self.st.and_then(|s| s.predicate.probe.as_ref()) else {
            return Vec::new();
        };
        p.inputs
            .get("sources")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        Some(Src {
                            name: x.get("name").and_then(Value::as_str).unwrap_or(""),
                            sha: x.get("sha256").and_then(Value::as_str)?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn rev(&self) -> Option<Rev<'a>> {
        if !self.is_verdict() || self.probe_kind() != Some(REVOCATION) {
            return None;
        }
        let c = self.claim()?;
        let control = match c.claim_type {
            ClaimType::SourceWithdrawn => false,
            ClaimType::SourceControl => true,
            _ => return None,
        };
        let p = self.st?.predicate.probe.as_ref()?;
        let i = &p.inputs;
        let w = |k: &str| s(i, &format!("/withdrawal/{k}"));
        Some(Rev {
            control,
            w_sha: w("withdrawal_sha256")?,
            src_id: s(i, "/withdrawal/source/id").unwrap_or(""),
            src_sha: s(i, "/withdrawal/source/sha256")?,
            src_bytes: i
                .pointer("/withdrawal/source/bytes")
                .and_then(Value::as_u64),
            tenant: w("tenant").unwrap_or(""),
            purpose: w("purpose"),
            by: w("by"),
            effective: w("effective").unwrap_or(""),
            route_kind: s(i, "/route/kind").unwrap_or(""),
            route_name: s(i, "/route/name").unwrap_or(""),
            route_sha: s(i, "/route/sha256").unwrap_or(""),
            started: p.started.as_str(),
            rule: s(&p.observed, "/rule"),
            unobserved: list(&p.observed, "/unobserved"),
            never: list(&p.observed, "/never_observed"),
            wref: s(i, "/withdrawal/ref"),
        })
    }

    pub fn wh(&self) -> Option<Wh<'a>> {
        if !self.is_verdict() || self.probe_kind() != Some(WITHHOLDING) {
            return None;
        }
        if !matches!(
            self.claim()?.claim_type,
            ClaimType::SubjectWithheld | ClaimType::SubjectRestored
        ) {
            return None;
        }
        let p = self.st?.predicate.probe.as_ref()?;
        let (i, o) = (&p.inputs, &p.observed);
        let n = |k: &str| o.get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Wh {
            id: s(i, "/withholding/id")?,
            rule: s(o, "/rule")?,
            channel: s(i, "/channel/kind").zip(s(i, "/channel/name")),
            label: s(i, "/withholding/subject/id").unwrap_or(""),
            sha: s(i, "/withholding/subject/sha256"),
            hs: s(i, "/withholding/subject/hs"),
            bytes: i
                .pointer("/withholding/subject/bytes")
                .and_then(Value::as_u64),
            scope: s(i, "/withholding/scope").unwrap_or(""),
            purpose: s(i, "/withholding/purpose"),
            recovery: s(i, "/withholding/recovery").unwrap_or(""),
            draft: s(i, "/withholding/draft").unwrap_or(""),
            markers: i
                .pointer("/withholding/markers")
                .and_then(Value::as_array)
                .map(Vec::len),
            act: s(i, "/action/act").zip(s(i, "/action/actor")),
            n: [
                n("occurrences"),
                n("applied"),
                n("skipped"),
                n("failed"),
                n("pending"),
            ],
            reply: s(o, "/reply"),
            pre: s(o, "/pre_sha256"),
            post: s(o, "/post_sha256"),
            not_reached: list(o, "/not_reached"),
            never: list(o, "/never"),
            delivery: s(i, "/delivery/sighting").map(|sighting| Delivery {
                sighting,
                outcome: s(i, "/delivery/outcome").unwrap_or(""),
                harness: s(i, "/delivery/reporter/harness"),
                agent: s(i, "/delivery/reporter/agent"),
                note: s(i, "/delivery/note"),
            }),
        })
    }

    /// The session a claim belongs to: `<harness>:<session>`.
    pub fn session(&self) -> Option<String> {
        let c = self.claim()?;
        c.source
            .session
            .as_ref()
            .map(|s| format!("{}:{}", c.source.harness.as_str(), text::hyg(s)))
    }
}

/// `sha256:<hex>`, whether or not the stored value already has the prefix.
pub(crate) fn sha_label(h: &str) -> String {
    let h = h.strip_prefix("sha256:").unwrap_or(h);
    format!("sha256:{}", text::hyg(h))
}

pub(crate) fn bare(h: &str) -> &str {
    h.strip_prefix("sha256:").unwrap_or(h)
}
