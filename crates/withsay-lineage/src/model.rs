//! The `withsay-lineage/1` document (design `docs/design/lineage.md` §4, §5, §8).
//! Phase 0 writes this file; the graph, view and CLI packages may not change it.
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "withsay-lineage/1";

/// A closed, snake_case-serialised enum with an `as_str` that matches the serde name.
macro_rules! closed {
    ($(#[$m:meta])* $name:ident { $($v:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $s)] $v),+
        }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }
        }
    };
}

closed!(SubjectKind { Claim = "claim", Source = "source", File = "file", Overview = "overview", Withholding = "withholding" });

// §4.2 (16 kinds)
closed!(NodeKind {
    Session = "session", Claim = "claim", Source = "source", Declaration = "declaration", Use = "use",
    Occurrence = "occurrence", Route = "route", Verdict = "verdict", Erratum = "erratum", Act = "act",
    Check = "check", Location = "location", Gap = "gap", Summary = "summary", Aggregate = "aggregate",
    Boundary = "boundary", Withholding = "withholding", Channel = "channel", Sighting = "sighting",
});

// §4.1 (5 stages, in column order)
closed!(Stage { Origin = "origin", Found = "found", Action = "action", Output = "output", Now = "now" });

// §4.5 (9 standings)
closed!(Standing {
    Recorded = "recorded", Declared = "declared", Local = "local", Derived = "derived",
    NotObserved = "not_observed", Undecided = "undecided", NotTested = "not_tested",
    NotRecorded = "not_recorded", NotShown = "not_shown",
});

// §4.4 (17 kinds)
closed!(EdgeKind {
    MadeIn = "made_in", Judged = "judged", CorrectedBy = "corrected_by", Acted = "acted",
    StruckAt = "struck_at", FoundAt = "found_at", CopiedFrom = "copied_from", SamePlace = "same_place",
    SeenAgain = "seen_again", CheckedAgainst = "checked_against", UsesClaim = "uses_claim",
    Declares = "declares", CheckedOn = "checked_on", ControlFor = "control_for",
    DeclaredUntested = "declared_untested", Gap = "gap", Folds = "folds", FoundIn = "found_in",
});

// §4.4 `basis`: one variant per distinct equality, serialised as the dotted string.
closed!(Basis {
    ClaimSourceSession = "claim.source.session",
    ClaimId = "claim.id",
    ErratumReceipt = "erratum.receipt",
    ErratumId = "erratum.erratum_id",
    Locations = "locations[]",
    OccurrenceClaimId = "occurrence.claim_id",
    OccurrenceDerivedFrom = "occurrence.derived_from",
    PathLocator = "path=locator+byte_range",
    ClaimTextHash = "claim.type+claim.text_sha256",
    InputsSourcesSha256 = "inputs.sources[].sha256",
    WithdrawalSourceSha256 = "inputs.withdrawal.source.sha256",
    WithdrawalSha256 = "withdrawal_sha256",
    RouteKindName = "inputs.route.kind+inputs.route.name",
    ControlFor = "withdrawal_sha256+inputs.route.sha256+probe.started",
    ObservedUnobserved = "observed.unobserved[]",
    WithholdingId = "inputs.withholding.id",
    DeliverySighting = "inputs.delivery.sighting",
    ChannelKindName = "inputs.channel.kind+inputs.channel.name",
    WithholdingSubjectSha256 = "inputs.withholding.subject.sha256",
    WithdrawalRef = "inputs.withdrawal.ref",
    None = "none",
    Members = "members",
});

closed!(Class { Signed = "signed", Declared = "declared", Local = "local", None = "none" });
closed!(RedactedBy { Flag = "flag", Config = "config" });
closed!(TimeBasis { Probe = "probe", Inherited = "inherited", None = "none" });
closed!(Chain { Ok = "ok", UncheckedTail = "unchecked_tail", Failed = "failed", NotRun = "not_run", Unsigned = "unsigned" });

// §4.7 plus the overview document.
closed!(Status {
    Struck = "struck", ErratumActive = "erratum_active", CorrectionTakenBack = "correction_taken_back",
    StrikeUndone = "strike_undone", Contradicted = "contradicted", NoContradiction = "no_contradiction",
    Found = "found", NotObserved = "not_observed", Incomplete = "incomplete", NoCheck = "no_check",
    Listed = "listed", Overview = "overview",
    // Withholdings (unlearn design section 12), the statuses of a `withholding` subject.
    FoundAgain = "found_again", Unverifiable = "unverifiable", Released = "released",
    RestoredPartly = "restored_partly", Restored = "restored", WithheldPartly = "withheld_partly",
    Withheld = "withheld", Declared = "declared",
});

// §5 `ledger.*`
closed!(VerifyState { Ok = "ok", Failed = "failed", NotRun = "not_run" });
closed!(Rekor { None = "none", StoredOk = "stored_ok", StoredFailed = "stored_failed" });
closed!(GitRemote { NotChecked = "not_checked", None = "none" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doc {
    pub schema: String,
    pub generator: String,
    pub subject: Subject,
    pub input: Input,
    pub ledger: LedgerState,
    pub status: Status,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subjects: Vec<SubjectRow>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub evidence: Vec<Evidence>,
    pub story: Vec<Step>,
    pub folded: Folded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub kind: SubjectKind,
    pub id: String,
    pub label: String,
    /// The argument as typed; omitted when redacted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Ledger origin; `null` when redacted (§6.4 drops it).
    pub origin: Option<String>,
    pub entries: u64,
    pub log_sha256: String,
    pub checkpoints_sha256: String,
    /// `null` with `--signed-only`.
    pub local_sha256: Option<String>,
    pub since: Option<String>,
    pub signed_only: bool,
    pub redacted: bool,
    pub redacted_by: Option<RedactedBy>,
    pub max_nodes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub step: u8,
    pub at: String,
    /// Empty when redacted (the step number stays).
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub git_remote: GitRemote,
    pub rekor: Rekor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerState {
    pub verify: VerifyState,
    pub failures: Vec<Failure>,
    pub checkpoints: u64,
    pub unchecked_tail: u64,
    pub anchor: Anchor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectRow {
    pub kind: SubjectKind,
    pub id: String,
    pub label: String,
    pub status: Status,
    pub statement: String,
    pub first_seq: u64,
    pub last_seq: u64,
    pub receipts: u64,
    pub last_time: Option<String>,
    pub time_basis: TimeBasis,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub stage: Stage,
    pub standing: Standing,
    pub seq: u64,
    pub row: u32,
    pub label: String,
    pub tags: Vec<String>,
    pub fields: Vec<(String, String)>,
    pub evidence: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub id: String,
    pub kind: EdgeKind,
    pub from: String,
    pub to: String,
    pub basis: Basis,
    pub class: Class,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub n: u32,
    pub class: Class,
    pub index: Option<u64>,
    pub receipt: Option<String>,
    pub kind: String,
    pub time: Option<String>,
    pub time_basis: TimeBasis,
    pub chain: Chain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub n: u32,
    pub text: String,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folded {
    pub nodes: u32,
    pub evidence: u32,
}
