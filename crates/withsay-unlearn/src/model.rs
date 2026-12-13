//! The types every part of the withholding feature shares (docs/design/unlearn.md §9).
//!
//! Frozen in phase 0: the packages that build against this file may not edit it. serde is snake_case
//! throughout. Values with a text form on the wire (`FoundBy`) serialise as that text.

use serde::{Deserialize, Serialize};
use std::fmt;
use withsay_core::{ClaimType, Verdict};

/// The probe kind of every receipt this feature signs.
pub const KIND: &str = "subject.withholding";

/// Printed once per result, verbatim, on every surface (§1).
pub const HEADER: &str = "Withsay changes no model. A withholding acts on the channels listed below and on nothing else.";

/// Printed and signed with every result, in this order; the same strings in Rust, Python and TypeScript (§3.4).
pub const NOT_REACHED: [&str; 12] = [
    "trained or fine-tuned model weights",
    "provider-side logs, retention and abuse-monitoring copies",
    "provider and harness prompt caches",
    "context already sent to a model in a running session",
    "answers already delivered",
    "paraphrased, summarised or translated derivatives without a tag or a declared link",
    "embeddings outside the registered channels",
    "stores, files and namespaces not given to the plan",
    "backups, snapshots, replicas and git history",
    "logs, traces and exports written before the withholding",
    "other machines, clones and tenants",
    "anything a person remembers or copied by hand",
];

/// §6: the rule that decided one receipt. `FoundInOutput` to `DeliveryReported` belong to `subject.withheld`, the
/// last five to `subject.restored`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    FoundInOutput,
    Declared,
    NotReached,
    Failed,
    Skipped,
    AppliedReported,
    Applied,
    Released,
    /// What the host says it did with a reply to a sighting. Declared by the host, never observed.
    DeliveryReported,
    RestoredIdentical,
    RestoredSpan,
    RestoredReported,
    RestoredNewId,
    NotRestored,
    /// §21.1: a write whose outcome nobody knows, and how it was settled later. The `Restore*` and
    /// `RestoredReconciled` rules belong to `subject.restored`.
    OutcomeUnknown,
    RestoreUnknown,
    AppliedReconciled,
    RestoredReconciled,
    ReconciledDeclared,
    RestoreDeclared,
    /// §21.2: a restore left an action as it was because another active hold still covers its original.
    StillWithheld,
}

impl Rule {
    /// No rule of `subject.withheld` maps to VERIFIED (U4); only a byte-identical restore does.
    pub fn verdict(&self) -> Verdict {
        match self {
            Rule::FoundInOutput => Verdict::Contradicted,
            Rule::RestoredIdentical => Verdict::Verified,
            _ => Verdict::Unverifiable,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Rule::FoundInOutput => "found_in_output",
            Rule::Declared => "declared",
            Rule::NotReached => "not_reached",
            Rule::Failed => "failed",
            Rule::Skipped => "skipped",
            Rule::AppliedReported => "applied_reported",
            Rule::Applied => "applied",
            Rule::Released => "released",
            Rule::DeliveryReported => "delivery_reported",
            Rule::RestoredIdentical => "restored_identical",
            Rule::RestoredSpan => "restored_span",
            Rule::RestoredReported => "restored_reported",
            Rule::RestoredNewId => "restored_new_id",
            Rule::NotRestored => "not_restored",
            Rule::OutcomeUnknown => "outcome_unknown",
            Rule::RestoreUnknown => "restore_unknown",
            Rule::AppliedReconciled => "applied_reconciled",
            Rule::RestoredReconciled => "restored_reconciled",
            Rule::ReconciledDeclared => "reconciled_declared",
            Rule::RestoreDeclared => "restore_declared",
            Rule::StillWithheld => "still_withheld",
        }
    }

    /// The claim type a receipt with this rule carries.
    pub fn claim_type(&self) -> ClaimType {
        match self {
            Rule::RestoredIdentical
            | Rule::RestoredSpan
            | Rule::RestoredReported
            | Rule::RestoredNewId
            | Rule::NotRestored
            | Rule::RestoreUnknown
            | Rule::RestoredReconciled
            | Rule::RestoreDeclared
            | Rule::StillWithheld => ClaimType::SubjectRestored,
            _ => ClaimType::SubjectWithheld,
        }
    }
}

fn default_scope() -> String {
    "local".into()
}

/// §3.1. `text` (up to 4 MiB) or `sha256`; markers are the caller's, never derived (U5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub id: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub markers: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub purpose: Option<String>,
    #[serde(default)]
    pub derived: Vec<String>,
    /// §21.3: the scope of the hold, declared by the host. Only its salted hash is ever kept, so it is never written.
    #[serde(default, skip_serializing)]
    pub guard_scope: Option<String>,
}

/// `h = SHA-256(salt || 0x00 || folded marker)`, lower-case hex; `words` and `chars` count the folded marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerHash {
    pub h: String,
    pub words: u32,
    pub chars: u32,
}

/// §3.2: the closed list of channel kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    File,
    Instructions,
    Store,
    Vector,
    Context,
    ToolResult,
    Output,
    Transcript,
    Checkpoint,
    Log,
    Ledger,
    History,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ChannelKind::File => "file",
            ChannelKind::Instructions => "instructions",
            ChannelKind::Store => "store",
            ChannelKind::Vector => "vector",
            ChannelKind::Context => "context",
            ChannelKind::ToolResult => "tool_result",
            ChannelKind::Output => "output",
            ChannelKind::Transcript => "transcript",
            ChannelKind::Checkpoint => "checkpoint",
            ChannelKind::Log => "log",
            ChannelKind::Ledger => "ledger",
            ChannelKind::History => "history",
        }
    }
}

/// `kind:name`, name 1 to 100 characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Channel {
    pub kind: ChannelKind,
    pub name: String,
}

impl Channel {
    /// The `kind:name` text form used in results and in `reason` strings.
    pub fn label(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.name)
    }
}

/// How an occurrence was found (U24). `Near` carries the similarity in thousandths: no floats.
/// Text form on the wire: `marker:0`, `tag`, `declared`, `near:812`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum FoundBy {
    Marker(u32),
    Tag,
    Declared,
    Near(u32),
}

impl fmt::Display for FoundBy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FoundBy::Marker(i) => write!(f, "marker:{i}"),
            FoundBy::Tag => f.write_str("tag"),
            FoundBy::Declared => f.write_str("declared"),
            FoundBy::Near(m) => write!(f, "near:{m}"),
        }
    }
}

impl From<FoundBy> for String {
    fn from(f: FoundBy) -> String {
        f.to_string()
    }
}

impl TryFrom<String> for FoundBy {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        let num = |t: &str| t.parse::<u32>().map_err(|_| format!("bad found_by {s:?}"));
        match s.split_once(':') {
            None if s == "tag" => Ok(FoundBy::Tag),
            None if s == "declared" => Ok(FoundBy::Declared),
            Some(("marker", n)) => num(n).map(FoundBy::Marker),
            Some(("near", n)) => num(n).map(FoundBy::Near),
            _ => Err(format!("bad found_by {s:?}")),
        }
    }
}

/// One place the subject was found. `pre` is the plain SHA-256 of a file, or the salted hash `hs` of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occurrence {
    pub n: u32,
    pub channel: Channel,
    pub locator: String,
    pub range: Option<[u64; 2]>,
    pub pre: String,
    pub found_by: FoundBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Placeholder,
    Delete,
    Advise,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Daemon,
    Caller,
    Adapter,
}

/// §3.3: `planned -> intent -> applied | skipped(why) | failed(why)`, then
/// `restored | restored_new_id | not_restored(why)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionState {
    Planned,
    Intent,
    Applied,
    Skipped(String),
    Failed(String),
    Restored,
    RestoredNewId,
    NotRestored(String),
    /// §21.1: the write was sent and nobody knows whether it happened. It counts as held until it is reconciled.
    Unknown {
        phase: Phase,
        why: String,
    },
}

/// Which write an unknown outcome belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Apply,
    Restore,
}

/// One act on one occurrence. `placeholder` is `[withheld W-0042 #n]`; `post` is the hash after the write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub n: u32,
    pub occurrence: u32,
    pub act: Act,
    pub actor: Actor,
    pub placeholder: String,
    pub state: ActionState,
    pub post: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryMode {
    Vault,
    VaultEncrypted,
    None,
}

/// What `plan` returns and the draft stores. Holds salted hashes, never a store item's text (§5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub draft: String,
    pub plan_sha256: String,
    pub recovery: RecoveryMode,
    pub subject_hs: String,
    pub markers: Vec<MarkerHash>,
    pub occurrences: Vec<Occurrence>,
    pub actions: Vec<Action>,
    pub not_reached: Vec<(Channel, String)>,
    pub sessions: Vec<String>,
}

impl Plan {
    /// The channels found and not reached, each once, with every reason given for it, in the order first listed.
    /// `not_reached` holds one entry per (channel, reason), so its length counts entries, not channels.
    pub fn unreached_channels(&self) -> Vec<(&Channel, Vec<&str>)> {
        let mut out: Vec<(&Channel, Vec<&str>)> = Vec::new();
        for (c, why) in &self.not_reached {
            match out.iter_mut().find(|(o, _)| *o == c) {
                Some((_, ws)) => ws.push(why),
                None => out.push((c, vec![why])),
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Original {
    Bytes(Vec<u8>),
    Item {
        text: String,
        metadata: serde_json::Value,
        vector: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    pub mode: RecoveryMode,
    pub original: Original,
}

/// §1 and §3.3: computed from the actions, never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The plan held no action: the declaration and the guard stand, nothing was written anywhere.
    NoActions,
    Applied,
    PartlyApplied,
    Restored,
    PartlyRestored,
    Released,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withholding {
    pub id: String,
    pub draft: String,
    pub state: State,
    pub recovery: RecoveryMode,
    pub actions: Vec<Action>,
    pub sightings: u32,
    pub salt_present: bool,
}

/// The CLI builds these from index rows; the guard matches against them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveMarker {
    pub id: String,
    pub marker: u32,
    pub words: u32,
    pub h: [u8; 32],
}

/// `status` is one of §1's four words: `found`, `not_observed`, `incomplete`, `needs_attention`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub id: String,
    pub status: String,
    pub routes: Vec<(String, withsay_tier0::revoke::Rule)>,
    pub sightings: u32,
    pub unobserved: Vec<String>,
}

/// `range` is in bytes of the text as sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sighting {
    pub text: u32,
    pub id: String,
    pub marker: u32,
    pub range: [u64; 2],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub source_version: Option<String>,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

/// `scope_file` of the plan request: replace the matched span, or the whole file (U9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeFile {
    #[default]
    Span,
    Whole,
}

/// The pure `plan` function's options. Not named in §9's type list; fields follow §4 and §5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanOpts {
    /// Occurrence numbers (`n`) found only by MinHash that the caller asks to act on (`--also`).
    pub also: Vec<u32>,
    pub scope_file: ScopeFile,
    pub recovery: RecoveryMode,
    /// `extend`: keep this draft id and return the whole plan with a new `plan_sha256`.
    pub draft: Option<String>,
    /// Per-channel `mode` of the plan request (U10): the channels whose act is `Delete`. Any channel not listed gets
    /// `Placeholder`. Whether a channel may be deleted (`can`) is checked by the caller of `plan`, as `bad_request`.
    #[serde(default)]
    pub delete: Vec<Channel>,
}

/// §6 `observed.readback`: the daemon compared what the connector read back with the placeholder or original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readback {
    Match,
    Differs,
    #[default]
    None,
}

impl Readback {
    pub fn as_str(&self) -> &'static str {
        match self {
            Readback::Match => "match",
            Readback::Differs => "differs",
            Readback::None => "none",
        }
    }
}

/// The numbers the §6 `reason` templates fill in. Not named in §9's type list.
/// `scope`, `planned`, `channels`, `unreached`: declared; `applied` of `occurrences`: placeholder written;
/// `items` and `readback`: a caller's report.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Counts {
    /// The subject's scope (R4's `tenant`), for the `declared` reason.
    pub scope: String,
    pub planned: u32,
    pub channels: u32,
    pub unreached: u32,
    pub occurrences: u32,
    pub applied: u32,
    pub skipped: u32,
    pub failed: u32,
    pub pending: u32,
    pub items: u32,
    pub readback: Readback,
    /// The reply a sighting got: `block`, `report`, `refused`, `replaced`, or (a Stop hook, text sent again after a
    /// block) `delivered_after_block`.
    pub reply: Option<String>,
    /// The session of a sighting.
    pub session: Option<String>,
    /// A delivery report: `acted_on`, `not_acted_on` or `not_known`, and the ledger index of the sighting it names.
    pub outcome: Option<String>,
    pub sighting_index: Option<u64>,
}
