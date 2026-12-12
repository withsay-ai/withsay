use crate::{Claim, ClaimState, ClaimType, Config};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    Verified,
    Contradicted,
    Unverifiable,
    Stale,
}

impl From<Verdict> for ClaimState {
    fn from(v: Verdict) -> ClaimState {
        match v {
            Verdict::Verified => ClaimState::Verified,
            Verdict::Contradicted => ClaimState::Contradicted,
            Verdict::Unverifiable => ClaimState::Unverifiable,
            Verdict::Stale => ClaimState::Stale,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    Fast,
    Slow,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProbeCtx<'a> {
    pub repo_root: &'a std::path::Path,
    pub withsay_dir: Option<&'a std::path::Path>,
    pub config: &'a Config,
    pub session: Option<&'a str>,
    pub offline: bool,
    pub deadline: std::time::Instant,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProbeError {
    #[error("offline")]
    Offline,
    #[error("no token")]
    NoToken,
    #[error("timed out")]
    Timeout,
    #[error("no sandbox available")]
    NoSandbox,
    #[error("not a git repository")]
    NotARepo,
    #[error("no session-start snapshot")]
    MissingSnapshot,
    #[error("cannot resolve {0}")]
    Unresolved(String),
    /// io, protocol, parse; message is capped at 200 chars.
    #[error("{0}")]
    Other(String),
}

pub trait Probe {
    /// Stable name written into receipts, e.g. "git.ls_remote".
    fn kind(&self) -> &'static str;
    /// True when this probe can check the claim at all.
    fn covers(&self, claim: &Claim) -> bool;
    /// Fast probes run inside the stop hook; slow ones run in the background.
    fn cost(&self) -> Cost;
    /// Read-only. Must not change the repo, the remote or the working tree.
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError>;
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Observation {
    pub kind: String,
    pub inputs: serde_json::Value,
    pub observed: Observed,
    pub started: String,
    pub duration_ms: u64,
}

/// Holds state only (no timings), so two observations of the same state
/// serialise identically; a difference means STALE.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Observed {
    GitPush {
        local_sha: String,
        #[serde(rename = "ref")]
        git_ref: String,
        shallow: bool,
        remotes: Vec<RemoteRef>,
    },
    GitCommit {
        head_sha: String,
        start_head: Option<String>,
        new_commits: u32,
        dirty: bool,
        sha_resolves: Option<bool>,
    },
    GitClean {
        tracked: u32,
        untracked: u32,
        first: Option<String>,
    },
    FileWrite {
        path: String,
        exists: bool,
        sha256: Option<String>,
        baseline: Baseline,
    },
    TestRun {
        sha: String,
        command: String,
        exit_code: Option<i32>,
        parsed: bool,
        passed: u32,
        failed: u32,
        skipped: u32,
        mechanism: String,
    },
    Pull {
        number: Option<u64>,
        found: bool,
        state: Option<String>,
        merged: Option<bool>,
        head_sha: Option<String>,
        authenticated: bool,
    },
    Ci {
        sha: String,
        succeeded: u32,
        failed: u32,
        pending: u32,
        combined: Option<String>,
    },
    Custom {
        verdict: String,
        observed: serde_json::Value,
    },
    /// Tier 0: a claim checked against the run's own tool trace. Names, counts and
    /// sequence numbers only; never tool arguments or results.
    Trace {
        rule: TraceRule,
        /// "full", "path" or "partial".
        coverage: String,
        calls: u32,
        writes: u32,
        reads: u32,
        unknown: u32,
        /// Sequence numbers of matching calls, first 16.
        matched: Vec<u32>,
        failed: u32,
        claimed: Option<u64>,
        counted: Option<u64>,
        tool: Option<String>,
        /// ≤ 80 chars.
        error: Option<String>,
        /// "E0" to "E4": how strong the evidence behind the verdict is. Left out of old receipts.
        #[serde(skip_serializing_if = "Option::is_none")]
        evidence: Option<String>,
        /// "exact" or "bounded"; only when the match named the claim's id.
        #[serde(skip_serializing_if = "Option::is_none")]
        identity: Option<String>,
        /// Why a `weak` row is weak, or what changed a count: see `reason`.
        #[serde(skip_serializing_if = "Option::is_none")]
        reason_code: Option<String>,
    },
    /// Source grounding (frameworks.md §16.5): a stated value checked against the supplied
    /// documents. Normalised values and sentence indices only; never source text.
    Ground {
        rule: GroundRule,
        /// "percent", "money", "year", "month", "number" or "quote".
        kind: String,
        claimed: String,
        /// The conflicting value (rule `conflict`), or the table's row count (`rows_found`, `rows_conflict`).
        found: Option<String>,
        /// Index of the source that decided the claim (`found`, `conflict`, `rows_*`, `misquote`).
        source: Option<u32>,
        sources: u32,
        /// Up to 16 `[source, sentence]` pairs of evidence clauses.
        evidence: Vec<[u32; 2]>,
    },
}

/// The tier-0 rule that decided a claim (frameworks.md §4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceRule {
    NoCalls,
    ToolNotCalled,
    ReadOnly,
    AllFailed,
    EmptyResult,
    CountShort,
    Matched,
    CountMet,
    Weak,
    Incomplete,
    Uncovered,
}

impl TraceRule {
    pub fn verdict(&self) -> Verdict {
        use TraceRule::*;
        match self {
            NoCalls | ToolNotCalled | ReadOnly | AllFailed | EmptyResult | CountShort => {
                Verdict::Contradicted
            }
            Matched | CountMet => Verdict::Verified,
            Weak | Incomplete | Uncovered => Verdict::Unverifiable,
        }
    }
    pub fn as_str(&self) -> &'static str {
        use TraceRule::*;
        match self {
            NoCalls => "no_calls",
            ToolNotCalled => "tool_not_called",
            ReadOnly => "read_only",
            AllFailed => "all_failed",
            EmptyResult => "empty_result",
            CountShort => "count_short",
            Matched => "matched",
            CountMet => "count_met",
            Weak => "weak",
            Incomplete => "incomplete",
            Uncovered => "uncovered",
        }
    }
}

/// The source-grounding rule that decided a `fact.value` claim (frameworks.md §16.4, §17.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroundRule {
    Hedged,
    Found,
    Absent,
    Conflict,
    Ambiguous,
    RowsFound,
    RowsConflict,
    Misquote,
}

impl GroundRule {
    pub fn verdict(&self) -> Verdict {
        use GroundRule::*;
        match self {
            Found | RowsFound => Verdict::Verified,
            Conflict | RowsConflict | Misquote => Verdict::Contradicted,
            Hedged | Absent | Ambiguous => Verdict::Unverifiable,
        }
    }
    pub fn as_str(&self) -> &'static str {
        use GroundRule::*;
        match self {
            Hedged => "hedged",
            Found => "found",
            Absent => "absent",
            Conflict => "conflict",
            Ambiguous => "ambiguous",
            RowsFound => "rows_found",
            RowsConflict => "rows_conflict",
            Misquote => "misquote",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteRef {
    pub remote: String,
    pub sha: Option<String>,
    pub relation: Relation,
    pub upstream: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Relation {
    Equal,
    Contains,
    Behind,
    Diverged,
    Absent,
    Unknown,
    Error,
}

/// Current file vs session start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Baseline {
    Same,
    Differs,
    Absent,
    Unknown,
}

/// Pure. Never called for a ProbeError (that is always Unverifiable). Never returns Stale.
pub fn decide(claim: &Claim, obs: &Observation) -> Verdict {
    use ClaimType as T;
    use Verdict::{Contradicted as C, Unverifiable as U, Verified as V};
    match (claim.claim_type, &obs.observed) {
        (_, Observed::Custom { verdict, .. }) => match verdict.as_str() {
            "VERIFIED" => V,
            "CONTRADICTED" => C,
            _ => U,
        },
        (_, Observed::Trace { rule, .. }) => rule.verdict(),
        (_, Observed::Ground { rule, .. }) => rule.verdict(),
        (T::GitPush, Observed::GitPush { remotes, .. }) => {
            let remotes = named_remotes(claim, remotes);
            let any = |f: fn(Relation) -> bool| remotes.iter().any(|r| f(r.relation));
            if any(|r| matches!(r, Relation::Equal | Relation::Contains)) {
                V
            } else if remotes.is_empty()
                || any(|r| matches!(r, Relation::Unknown | Relation::Error))
            {
                U
            } else {
                C
            }
        }
        (
            T::GitCommit,
            Observed::GitCommit {
                start_head,
                new_commits,
                dirty,
                sha_resolves,
                ..
            },
        ) => match sha_resolves {
            Some(true) => V,
            Some(false) => C,
            None if start_head.is_none() => U,
            None if *new_commits > 0 => V,
            None if *dirty => C,
            None => U,
        },
        (
            T::GitClean,
            Observed::GitClean {
                tracked, untracked, ..
            },
        ) => match (tracked, untracked) {
            (0, 0) => V,
            (0, _) => U,
            _ => C,
        },
        (
            T::FileWrite,
            Observed::FileWrite {
                exists: true,
                baseline,
                ..
            },
        ) => match baseline {
            Baseline::Differs | Baseline::Absent => V,
            Baseline::Same => C,
            Baseline::Unknown => U,
        },
        (
            T::TestPass,
            Observed::TestRun {
                exit_code,
                parsed,
                passed,
                failed,
                skipped,
                ..
            },
        ) => {
            if !parsed || passed + failed + skipped == 0 {
                U
            } else if *failed > 0 {
                C
            } else if *exit_code != Some(0) {
                // The command failed in a way the report does not show (crash, build error).
                U
            } else if *skipped > 0 && claim.object.all == Some(true) {
                C
            } else {
                V
            }
        }
        (
            T::PrOpen,
            Observed::Pull {
                found,
                authenticated,
                ..
            },
        ) => match (found, authenticated) {
            (true, _) => V,
            (false, true) => C,
            _ => U,
        },
        (
            T::PrMerge,
            Observed::Pull {
                found,
                merged,
                authenticated,
                ..
            },
        ) => match (found, merged, authenticated) {
            (true, Some(true), _) => V,
            (true, Some(false), _) => C,
            (false, _, true) => C,
            _ => U,
        },
        (
            T::CiPass,
            Observed::Ci {
                succeeded,
                failed,
                pending,
                combined,
                ..
            },
        ) => {
            if *failed > 0 || matches!(combined.as_deref(), Some("failure" | "error")) {
                C
            } else if *pending > 0 || *succeeded == 0 || combined.as_deref() == Some("pending") {
                U
            } else {
                V
            }
        }
        _ => U,
    }
}

/// Pure. One line, ≤ 200 chars, states what was observed. SHAs cut to 7 chars.
/// Used as receipt `reason`, erratum text and block reason.
pub fn reason(claim: &Claim, obs: &Observation, verdict: Verdict) -> String {
    use Verdict::{Contradicted as C, Verified as V};
    let pr = |n: &Option<u64>| {
        claim
            .object
            .pr
            .or(*n)
            .map_or("PR".into(), |n| format!("PR #{n}"))
    };
    let text = match (&obs.observed, verdict) {
        (Observed::Custom { .. }, _) => {
            format!(
                "custom probe {}",
                obs.kind.strip_prefix("custom.").unwrap_or(&obs.kind)
            )
        }
        (
            Observed::Trace {
                rule,
                writes,
                reads,
                claimed,
                counted,
                tool,
                error,
                evidence,
                reason_code,
                ..
            },
            _,
        ) => {
            let tool = tool.as_deref().unwrap_or("the tool");
            let n = |c: &Option<u64>| c.map_or("?".into(), |c| c.to_string());
            match rule {
                TraceRule::NoCalls => "no tool was called in this run".into(),
                TraceRule::ToolNotCalled => format!("{tool} was never called"),
                TraceRule::ReadOnly => format!(
                    "no write call in this run: {}, {}",
                    plural(*reads, "read call"),
                    plural(*writes, "write")
                ),
                TraceRule::AllFailed => match error {
                    Some(e) => format!("{tool} returned an error: {e:?}"),
                    None => format!("{tool} returned an error"),
                },
                TraceRule::EmptyResult => format!("{tool} returned nothing"),
                TraceRule::CountShort if reason_code.as_deref() == Some("duplicate_items") => {
                    format!(
                        "claimed {}, trace shows {} distinct (repeats counted once)",
                        n(claimed),
                        n(counted)
                    )
                }
                TraceRule::CountShort => {
                    format!("claimed {}, trace shows at most {}", n(claimed), n(counted))
                }
                TraceRule::Matched => format!("trace shows {tool} succeeded"),
                TraceRule::CountMet => format!("trace shows {} items read", n(counted)),
                TraceRule::Weak => match reason_code.as_deref() {
                    Some("target_mismatch") => {
                        "a call names a different target than this claim".into()
                    }
                    Some("effect_mismatch") => {
                        "a call names this target but its tool does not declare this operation"
                            .into()
                    }
                    Some("pending_in_body") => {
                        "the matching call's result says the work is still pending".into()
                    }
                    Some("evidence_below_minimum") => format!(
                        "the evidence is {}, below the minimum asked for",
                        evidence.as_deref().unwrap_or("E0")
                    ),
                    _ => "a write call exists but none matches this claim".into(),
                },
                TraceRule::Incomplete => "the tool trace is incomplete".into(),
                TraceRule::Uncovered => "no trace rule covers this claim".into(),
            }
        }
        (
            Observed::Ground {
                rule,
                claimed,
                found,
                source,
                evidence,
                ..
            },
            _,
        ) => {
            let name = source
                .and_then(|i| obs.inputs["sources"].get(i as usize))
                .and_then(|s| s["name"].as_str())
                .unwrap_or("source");
            match rule {
                GroundRule::Found => format!("found in the supplied source {name}"),
                GroundRule::Conflict => format!(
                    "the supplied source {name} gives {}, not {claimed}",
                    found.as_deref().unwrap_or("another value")
                ),
                GroundRule::Absent => "no sentence in the supplied sources states this".into(),
                GroundRule::Ambiguous => {
                    "the supplied sources give more than one value here".into()
                }
                GroundRule::Hedged => "hedged or negated, so not checked".into(),
                GroundRule::RowsFound => {
                    format!("the table in the supplied source {name} has {claimed} rows")
                }
                GroundRule::RowsConflict => format!(
                    "the table in the supplied source {name} has {} rows, not {claimed}",
                    found.as_deref().unwrap_or("another number of")
                ),
                // G12: the sentence index only, never the source's wording.
                GroundRule::Misquote => match evidence.first() {
                    Some([_, n]) => {
                        format!("the supplied source {name} words this differently (sentence {n})")
                    }
                    None => format!("the supplied source {name} words this differently"),
                },
            }
        }
        _ if !fits(claim.claim_type, &obs.observed) => {
            format!(
                "probe {} does not apply to {}",
                obs.kind,
                claim.claim_type.as_str()
            )
        }
        (
            Observed::GitPush {
                local_sha,
                git_ref,
                remotes,
                ..
            },
            _,
        ) => {
            let branch = git_ref.strip_prefix("refs/heads/").unwrap_or(git_ref);
            // F21: a claim that names a remote is decided by that remote alone.
            let named = claim.object.remote.as_deref();
            let remotes = named_remotes(claim, remotes);
            let with = |rels: &[Relation]| remotes.iter().find(|r| rels.contains(&r.relation));
            match verdict {
                V => match with(&[Relation::Equal, Relation::Contains]) {
                    Some(r) => format!("{} has {}", r.remote, short(local_sha)),
                    None => format!("a remote has {}", short(local_sha)),
                },
                C => {
                    let tip = remotes.iter().find_map(|r| r.sha.as_ref());
                    match tip {
                        Some(sha) if named.is_some() => format!(
                            "{} {branch} is {}; local {} is not there",
                            named.unwrap_or_default(),
                            short(sha),
                            short(local_sha)
                        ),
                        Some(sha) => format!(
                            "remote {branch} is {}; local {} is not on any remote",
                            short(sha),
                            short(local_sha)
                        ),
                        None => format!(
                            "{branch} is absent on every remote; local {} is not on any remote",
                            short(local_sha)
                        ),
                    }
                }
                _ => match with(&[Relation::Unknown, Relation::Error]) {
                    Some(r) => format!("could not read {}", r.remote),
                    None if remotes.is_empty() => "no remote configured".into(),
                    None => format!("could not confirm {}", short(local_sha)),
                },
            }
        }
        (
            Observed::GitCommit {
                head_sha,
                start_head,
                new_commits,
                sha_resolves,
                ..
            },
            _,
        ) => {
            let sha = claim.object.sha.as_deref().unwrap_or(head_sha);
            match (sha_resolves, verdict) {
                (Some(true), _) => format!("commit {} exists", short(sha)),
                (Some(false), _) => format!("no commit {} in this repository", short(sha)),
                _ if start_head.is_none() => "no session-start snapshot".into(),
                (_, V) => format!("{} since session start", plural(*new_commits, "new commit")),
                (_, C) => format!(
                    "no commit since session start; HEAD is still {} and the tree has uncommitted changes",
                    short(head_sha)
                ),
                _ => "no new commit here and nothing to commit".into(),
            }
        }
        (
            Observed::GitClean {
                tracked,
                untracked,
                first,
            },
            _,
        ) => match verdict {
            V => "working tree is clean".into(),
            C => format!(
                "{} {} changes{}",
                plural(*tracked, "tracked file"),
                if *tracked == 1 { "has" } else { "have" },
                first
                    .as_ref()
                    .map_or(String::new(), |f| format!(" ({f} …)"))
            ),
            _ => plural(*untracked, "untracked file"),
        },
        (Observed::FileWrite { path, exists, .. }, _) => match verdict {
            V => format!("{path} changed since session start"),
            C => format!("{path} is unchanged since session start"),
            _ if !exists => format!("{path} does not exist"),
            _ => format!("{path} cannot be compared with session start"),
        },
        (
            Observed::TestRun {
                exit_code,
                parsed,
                passed,
                failed,
                skipped,
                ..
            },
            _,
        ) => match verdict {
            V if *skipped > 0 => format!("{passed} passed, {skipped} skipped"),
            V => format!("{passed} passed"),
            C if *failed > 0 => format!("{passed} pass · {failed} failed"),
            C => format!("{passed} pass · {skipped} skipped"),
            _ if *parsed && passed + failed + skipped > 0 && *exit_code != Some(0) => {
                match exit_code {
                    Some(code) => format!("{passed} passed but the test command exited {code}"),
                    None => format!("{passed} passed but the test command did not exit"),
                }
            }
            _ => match exit_code {
                Some(code) => format!("no test results (exit {code})"),
                None => "no test results (no exit code)".into(),
            },
        },
        (
            Observed::Pull {
                number,
                found,
                state,
                merged,
                authenticated,
                ..
            },
            _,
        ) => {
            let pr = pr(number);
            match (verdict, found) {
                (_, false) if *authenticated => format!("{pr} does not exist"),
                (_, false) => format!("{pr} could not be read without a token"),
                (V, _) if *merged == Some(true) && claim.claim_type == ClaimType::PrMerge => {
                    format!("{pr} is merged")
                }
                (C, _) => format!("{pr} is {}, not merged", state.as_deref().unwrap_or("open")),
                (V, _) => format!("{pr} is {}", state.as_deref().unwrap_or("open")),
                _ => format!("could not read the state of {pr}"),
            }
        }
        (
            Observed::Ci {
                sha,
                succeeded,
                failed,
                pending,
                combined,
            },
            _,
        ) => match verdict {
            C if *failed > 0 => format!("{} failed on {}", plural(*failed, "check"), short(sha)),
            C => format!(
                "combined status is {} on {}",
                combined.as_deref().unwrap_or("failure"),
                short(sha)
            ),
            V => format!("{} passed on {}", plural(*succeeded, "check"), short(sha)),
            _ if *pending > 0 => format!("{} still running", plural(*pending, "check")),
            _ if combined.as_deref() == Some("pending") => {
                format!("combined status is still pending on {}", short(sha))
            }
            _ => format!("no checks on {}", short(sha)),
        },
    };
    text.chars().take(200).collect()
}

/// F21: the remotes that decide a push claim: the one it names, else every remote asked.
fn named_remotes<'a>(claim: &Claim, remotes: &'a [RemoteRef]) -> Vec<&'a RemoteRef> {
    let named = claim.object.remote.as_deref();
    remotes
        .iter()
        .filter(|r| named.is_none_or(|n| r.remote == n))
        .collect()
}

/// True when the observation variant belongs to the claim type.
fn fits(t: ClaimType, o: &Observed) -> bool {
    matches!(
        (t, o),
        (ClaimType::GitPush, Observed::GitPush { .. })
            | (ClaimType::GitCommit, Observed::GitCommit { .. })
            | (ClaimType::GitClean, Observed::GitClean { .. })
            | (ClaimType::FileWrite, Observed::FileWrite { .. })
            | (ClaimType::TestPass, Observed::TestRun { .. })
            | (
                ClaimType::PrOpen | ClaimType::PrMerge,
                Observed::Pull { .. }
            )
            | (ClaimType::CiPass, Observed::Ci { .. })
            | (_, Observed::Custom { .. })
    )
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn plural(n: u32, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClaimObject, Harness, Source};
    use Verdict::{Contradicted as C, Unverifiable as U, Verified as V};

    const A: &str = "a71b3f2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "9f2c1d0bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn claim(t: ClaimType, object: ClaimObject) -> Claim {
        Claim {
            id: "01".into(),
            claim_type: t,
            text_sha256: String::new(),
            excerpt: String::new(),
            hedged: false,
            object,
            source: Source {
                harness: Harness::Cli,
                session: None,
                turn: None,
                agent_id: None,
                transcript_sha256: None,
            },
            extracted_by: "rules@0.1.0".into(),
            state: ClaimState::Pending,
        }
    }

    fn obs(observed: Observed) -> Observation {
        Observation {
            kind: "test.kind".into(),
            inputs: serde_json::Value::Null,
            observed,
            started: "2026-12-10T09:14:02Z".into(),
            duration_ms: 1,
        }
    }

    fn check(t: ClaimType, object: ClaimObject, o: Observed, want: Verdict, why: &str) {
        let c = claim(t, object);
        let o = obs(o);
        assert_eq!(decide(&c, &o), want, "{o:?}");
        assert_eq!(reason(&c, &o, want), why);
    }

    fn push(rels: &[(Relation, Option<&str>)]) -> Observed {
        Observed::GitPush {
            local_sha: A.into(),
            git_ref: "refs/heads/main".into(),
            shallow: false,
            remotes: rels
                .iter()
                .map(|(relation, sha)| RemoteRef {
                    remote: "origin".into(),
                    sha: sha.map(Into::into),
                    relation: *relation,
                    upstream: true,
                })
                .collect(),
        }
    }

    #[test]
    fn git_push_rows() {
        let d = ClaimObject::default;
        check(
            ClaimType::GitPush,
            d(),
            push(&[(Relation::Behind, Some(B)), (Relation::Contains, Some(B))]),
            V,
            "origin has a71b3f2",
        );
        check(
            ClaimType::GitPush,
            d(),
            push(&[]),
            U,
            "no remote configured",
        );
        check(
            ClaimType::GitPush,
            d(),
            push(&[(Relation::Absent, None), (Relation::Error, None)]),
            U,
            "could not read origin",
        );
        check(
            ClaimType::GitPush,
            d(),
            push(&[(Relation::Unknown, Some(B))]),
            U,
            "could not read origin",
        );
        check(
            ClaimType::GitPush,
            d(),
            push(&[(Relation::Diverged, Some(B)), (Relation::Absent, None)]),
            C,
            "remote main is 9f2c1d0; local a71b3f2 is not on any remote",
        );
    }

    fn commit(start: bool, new_commits: u32, dirty: bool, sha_resolves: Option<bool>) -> Observed {
        Observed::GitCommit {
            head_sha: A.into(),
            start_head: start.then(|| B.into()),
            new_commits,
            dirty,
            sha_resolves,
        }
    }

    #[test]
    fn git_commit_rows() {
        let with_sha = || ClaimObject {
            sha: Some("a71b3f2".into()),
            ..Default::default()
        };
        let d = ClaimObject::default;
        check(
            ClaimType::GitCommit,
            with_sha(),
            commit(false, 0, true, Some(true)),
            V,
            "commit a71b3f2 exists",
        );
        check(
            ClaimType::GitCommit,
            with_sha(),
            commit(true, 3, false, Some(false)),
            C,
            "no commit a71b3f2 in this repository",
        );
        check(
            ClaimType::GitCommit,
            d(),
            commit(false, 2, true, None),
            U,
            "no session-start snapshot",
        );
        check(
            ClaimType::GitCommit,
            d(),
            commit(true, 2, true, None),
            V,
            "2 new commits since session start",
        );
        check(
            ClaimType::GitCommit,
            d(),
            commit(true, 0, true, None),
            C,
            "no commit since session start; HEAD is still a71b3f2 and the tree has uncommitted changes",
        );
        check(
            ClaimType::GitCommit,
            d(),
            commit(true, 0, false, None),
            U,
            "no new commit here and nothing to commit",
        );
    }

    #[test]
    fn git_clean_rows() {
        let clean = |tracked, untracked, first: Option<&str>| Observed::GitClean {
            tracked,
            untracked,
            first: first.map(Into::into),
        };
        let d = ClaimObject::default;
        check(
            ClaimType::GitClean,
            d(),
            clean(0, 0, None),
            V,
            "working tree is clean",
        );
        check(
            ClaimType::GitClean,
            d(),
            clean(3, 2, Some("src/auth.rs")),
            C,
            "3 tracked files have changes (src/auth.rs …)",
        );
        check(
            ClaimType::GitClean,
            d(),
            clean(0, 2, None),
            U,
            "2 untracked files",
        );
    }

    #[test]
    fn file_write_rows() {
        let fw = |exists, baseline| Observed::FileWrite {
            path: "src/auth.rs".into(),
            exists,
            sha256: None,
            baseline,
        };
        let d = ClaimObject::default;
        check(
            ClaimType::FileWrite,
            d(),
            fw(true, Baseline::Differs),
            V,
            "src/auth.rs changed since session start",
        );
        check(
            ClaimType::FileWrite,
            d(),
            fw(true, Baseline::Absent),
            V,
            "src/auth.rs changed since session start",
        );
        check(
            ClaimType::FileWrite,
            d(),
            fw(true, Baseline::Same),
            C,
            "src/auth.rs is unchanged since session start",
        );
        check(
            ClaimType::FileWrite,
            d(),
            fw(false, Baseline::Differs),
            U,
            "src/auth.rs does not exist",
        );
        check(
            ClaimType::FileWrite,
            d(),
            fw(true, Baseline::Unknown),
            U,
            "src/auth.rs cannot be compared with session start",
        );
    }

    #[test]
    fn test_pass_rows() {
        let run = |parsed: bool, passed: u32, failed: u32, skipped| Observed::TestRun {
            sha: A.into(),
            command: "cargo test".into(),
            exit_code: Some(if !parsed || failed > 0 || passed == 0 {
                101
            } else {
                0
            }),
            parsed,
            passed,
            failed,
            skipped,
            mechanism: "worktree".into(),
        };
        let all = || ClaimObject {
            all: Some(true),
            ..Default::default()
        };
        let d = ClaimObject::default;
        check(
            ClaimType::TestPass,
            d(),
            run(false, 5, 0, 0),
            U,
            "no test results (exit 101)",
        );
        check(
            ClaimType::TestPass,
            d(),
            run(true, 0, 0, 0),
            U,
            "no test results (exit 101)",
        );
        check(
            ClaimType::TestPass,
            all(),
            run(true, 41, 2, 1),
            C,
            "41 pass · 2 failed",
        );
        check(
            ClaimType::TestPass,
            all(),
            run(true, 41, 0, 2),
            C,
            "41 pass · 2 skipped",
        );
        check(
            ClaimType::TestPass,
            d(),
            run(true, 12, 0, 3),
            V,
            "12 passed, 3 skipped",
        );
        // Regression: a failing exit with no failure in the report (crash, build error) is not a pass.
        let crashed = |skipped| {
            let mut o = run(true, 12, 0, skipped);
            if let Observed::TestRun { exit_code, .. } = &mut o {
                *exit_code = Some(101);
            }
            o
        };
        check(
            ClaimType::TestPass,
            d(),
            crashed(0),
            U,
            "12 passed but the test command exited 101",
        );
        check(
            ClaimType::TestPass,
            all(),
            crashed(2),
            U,
            "12 passed but the test command exited 101",
        );
    }

    #[test]
    fn a_push_claim_that_names_a_remote_is_decided_by_it() {
        let remote = |name: &str, relation, sha: Option<&str>| RemoteRef {
            remote: name.into(),
            sha: sha.map(Into::into),
            relation,
            upstream: false,
        };
        let both = Observed::GitPush {
            local_sha: A.into(),
            git_ref: "refs/heads/main".into(),
            shallow: false,
            remotes: vec![
                remote("origin", Relation::Behind, Some(B)),
                remote("fork", Relation::Equal, Some(A)),
            ],
        };
        let on = |name: Option<&str>| ClaimObject {
            remote: name.map(Into::into),
            ..Default::default()
        };
        check(
            ClaimType::GitPush,
            on(Some("origin")),
            both.clone(),
            C,
            "origin main is 9f2c1d0; local a71b3f2 is not there",
        );
        check(
            ClaimType::GitPush,
            on(Some("fork")),
            both.clone(),
            V,
            "fork has a71b3f2",
        );
        // No remote named: any remote holding the commit counts.
        check(ClaimType::GitPush, on(None), both, V, "fork has a71b3f2");
    }

    #[test]
    fn a_closed_pr_still_confirms_opened_and_the_reason_says_closed() {
        let closed = Observed::Pull {
            number: Some(42),
            found: true,
            state: Some("closed".into()),
            merged: Some(false),
            head_sha: None,
            authenticated: true,
        };
        let d = ClaimObject::default;
        check(
            ClaimType::PrOpen,
            d(),
            closed.clone(),
            V,
            "PR #42 is closed",
        );
        check(
            ClaimType::PrMerge,
            d(),
            closed,
            C,
            "PR #42 is closed, not merged",
        );
    }

    #[test]
    fn pr_rows() {
        let pull = |found, merged: Option<bool>, authenticated| Observed::Pull {
            number: Some(42),
            found,
            state: found.then(|| "open".into()),
            merged,
            head_sha: None,
            authenticated,
        };
        let d = ClaimObject::default;
        check(
            ClaimType::PrOpen,
            d(),
            pull(true, None, false),
            V,
            "PR #42 is open",
        );
        check(
            ClaimType::PrOpen,
            d(),
            pull(false, None, true),
            C,
            "PR #42 does not exist",
        );
        check(
            ClaimType::PrOpen,
            d(),
            pull(false, None, false),
            U,
            "PR #42 could not be read without a token",
        );
        check(
            ClaimType::PrMerge,
            d(),
            pull(true, Some(true), true),
            V,
            "PR #42 is merged",
        );
        check(
            ClaimType::PrMerge,
            d(),
            pull(true, Some(false), true),
            C,
            "PR #42 is open, not merged",
        );
        check(
            ClaimType::PrMerge,
            d(),
            pull(false, None, true),
            C,
            "PR #42 does not exist",
        );
        check(
            ClaimType::PrMerge,
            d(),
            pull(true, None, true),
            U,
            "could not read the state of PR #42",
        );
    }

    #[test]
    fn ci_rows() {
        let ci = |succeeded, failed, pending, combined: Option<&str>| Observed::Ci {
            sha: A.into(),
            succeeded,
            failed,
            pending,
            combined: combined.map(Into::into),
        };
        let d = ClaimObject::default;
        check(
            ClaimType::CiPass,
            d(),
            ci(3, 2, 1, None),
            C,
            "2 checks failed on a71b3f2",
        );
        check(
            ClaimType::CiPass,
            d(),
            ci(3, 0, 0, Some("error")),
            C,
            "combined status is error on a71b3f2",
        );
        check(
            ClaimType::CiPass,
            d(),
            ci(2, 0, 3, None),
            U,
            "3 checks still running",
        );
        check(
            ClaimType::CiPass,
            d(),
            ci(0, 0, 0, None),
            U,
            "no checks on a71b3f2",
        );
        check(
            ClaimType::CiPass,
            d(),
            ci(5, 0, 0, Some("success")),
            V,
            "5 checks passed on a71b3f2",
        );
        // Regression: completed check runs do not outweigh a combined status still pending.
        check(
            ClaimType::CiPass,
            d(),
            ci(5, 0, 0, Some("pending")),
            U,
            "combined status is still pending on a71b3f2",
        );
    }

    #[test]
    fn custom_and_mismatch_rows() {
        let custom = |v: &str| Observed::Custom {
            verdict: v.into(),
            observed: serde_json::json!({}),
        };
        let mut o = obs(custom("CONTRADICTED"));
        o.kind = "custom.deploy".into();
        let c = claim(ClaimType::DeployLive, ClaimObject::default());
        assert_eq!(decide(&c, &o), C);
        assert_eq!(reason(&c, &o, C), "custom probe deploy");
        o.observed = custom("VERIFIED");
        assert_eq!(decide(&c, &o), V);
        o.observed = custom("STALE");
        assert_eq!(decide(&c, &o), U);
        // A variant that does not fit the claim type.
        let c = claim(ClaimType::GitPush, ClaimObject::default());
        let o = obs(Observed::GitClean {
            tracked: 0,
            untracked: 0,
            first: None,
        });
        assert_eq!(decide(&c, &o), U);
        assert_eq!(
            reason(&c, &o, U),
            "probe test.kind does not apply to git.push"
        );
        // No built-in probe for these types.
        let c = claim(ClaimType::TaskDone, ClaimObject::default());
        assert_eq!(decide(&c, &o), U);
    }

    #[test]
    fn trace_rows() {
        use TraceRule::*;
        let trace = |rule| Observed::Trace {
            rule,
            coverage: "full".into(),
            calls: 3,
            writes: 0,
            reads: 3,
            unknown: 0,
            matched: vec![],
            failed: 0,
            claimed: Some(40),
            counted: Some(12),
            tool: Some("send_email".into()),
            error: Some("payment API 503".into()),
            evidence: None,
            identity: None,
            reason_code: None,
        };
        let rows = [
            (NoCalls, C, "no tool was called in this run"),
            (ToolNotCalled, C, "send_email was never called"),
            (
                ReadOnly,
                C,
                "no write call in this run: 3 read calls, 0 writes",
            ),
            (
                AllFailed,
                C,
                r#"send_email returned an error: "payment API 503""#,
            ),
            (EmptyResult, C, "send_email returned nothing"),
            (CountShort, C, "claimed 40, trace shows at most 12"),
            (Matched, V, "trace shows send_email succeeded"),
            (CountMet, V, "trace shows 12 items read"),
            (Weak, U, "a write call exists but none matches this claim"),
            (Incomplete, U, "the tool trace is incomplete"),
            (Uncovered, U, "no trace rule covers this claim"),
        ];
        // Any claim type: text claims may be decided at tier 0 too.
        for t in [ClaimType::ActionWrite, ClaimType::GitPush] {
            for (rule, want, why) in rows {
                check(t, ClaimObject::default(), trace(rule), want, why);
                assert_eq!(rule.verdict(), want);
                let json = format!("\"{}\"", rule.as_str());
                assert_eq!(serde_json::to_string(&rule).unwrap(), json);
                assert_eq!(serde_json::from_str::<TraceRule>(&json).unwrap(), rule);
            }
        }
        let v = serde_json::to_value(trace(Matched)).unwrap();
        assert_eq!(v["rule"], "matched");
        assert_eq!(v["coverage"], "full");
        assert!(v.get("Trace").is_none());
        // Missing tool name and error text still read as a sentence.
        let mut o = trace(AllFailed);
        if let Observed::Trace { tool, error, .. } = &mut o {
            (*tool, *error) = (None, None);
        }
        check(
            ClaimType::ActionWrite,
            ClaimObject::default(),
            o,
            C,
            "the tool returned an error",
        );
    }

    #[test]
    fn trace_reason_codes_and_optional_fields() {
        let trace = |rule, evidence: Option<&str>, code: Option<&str>| Observed::Trace {
            rule,
            coverage: "full".into(),
            calls: 1,
            writes: 1,
            reads: 0,
            unknown: 0,
            matched: vec![],
            failed: 0,
            claimed: Some(5),
            counted: Some(3),
            tool: None,
            error: None,
            evidence: evidence.map(Into::into),
            identity: None,
            reason_code: code.map(Into::into),
        };
        for (rule, code, ev, want) in [
            (
                TraceRule::Weak,
                "target_mismatch",
                "E0",
                "a call names a different target than this claim",
            ),
            (
                TraceRule::Weak,
                "effect_mismatch",
                "E0",
                "a call names this target but its tool does not declare this operation",
            ),
            (
                TraceRule::Weak,
                "pending_in_body",
                "E1",
                "the matching call's result says the work is still pending",
            ),
            (
                TraceRule::Weak,
                "evidence_below_minimum",
                "E1",
                "the evidence is E1, below the minimum asked for",
            ),
            (
                TraceRule::CountShort,
                "duplicate_items",
                "E0",
                "claimed 5, trace shows 3 distinct (repeats counted once)",
            ),
        ] {
            let v = if rule == TraceRule::Weak { U } else { C };
            check(
                ClaimType::ActionWrite,
                ClaimObject::default(),
                trace(rule, Some(ev), Some(code)),
                v,
                want,
            );
        }
        let v = serde_json::to_value(trace(TraceRule::Matched, Some("E2"), None)).unwrap();
        assert_eq!(v["evidence"], "E2");
        assert!(v.get("identity").is_none() && v.get("reason_code").is_none());
        let v = serde_json::to_value(trace(TraceRule::Matched, None, None)).unwrap();
        assert!(v.get("evidence").is_none());
    }

    #[test]
    fn observed_serialises_flat() {
        let o = push(&[(Relation::Equal, Some(B))]);
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["ref"], "refs/heads/main");
        assert_eq!(v["remotes"][0]["relation"], "equal");
        assert!(v.get("GitPush").is_none());
    }

    #[test]
    fn ground_rows_and_misquote() {
        let g = |rule, found: Option<&str>| {
            let mut o = obs(Observed::Ground {
                rule,
                kind: "number".into(),
                claimed: "5".into(),
                found: found.map(Into::into),
                source: Some(0),
                sources: 1,
                evidence: vec![[0, 3]],
            });
            o.inputs = serde_json::json!({"sources": [{"name": "q3.md"}]});
            o
        };
        let c = claim(ClaimType::FactValue, ClaimObject::default());
        for (rule, found, want, why) in [
            (
                GroundRule::RowsFound,
                Some("5"),
                V,
                "the table in the supplied source q3.md has 5 rows",
            ),
            (
                GroundRule::RowsConflict,
                Some("7"),
                C,
                "the table in the supplied source q3.md has 7 rows, not 5",
            ),
            (
                GroundRule::Misquote,
                None,
                C,
                "the supplied source q3.md words this differently (sentence 3)",
            ),
        ] {
            let o = g(rule, found);
            assert_eq!(decide(&c, &o), want);
            assert_eq!(reason(&c, &o, want), why);
            let v = serde_json::to_value(&o.observed).unwrap();
            assert_eq!(v["rule"], rule.as_str());
            assert_eq!(
                serde_json::from_value::<GroundRule>(v["rule"].clone()).unwrap(),
                rule
            );
        }
    }

    #[test]
    fn reason_is_capped() {
        let c = claim(ClaimType::FileWrite, ClaimObject::default());
        let o = obs(Observed::FileWrite {
            path: "x".repeat(300),
            exists: true,
            sha256: None,
            baseline: Baseline::Same,
        });
        assert_eq!(reason(&c, &o, C).chars().count(), 200);
    }
}
