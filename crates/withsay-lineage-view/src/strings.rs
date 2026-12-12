//! Every user-facing string constant of this crate, in one place so the wording test can list them (T12).
use withsay_lineage::{Chain, Class, EdgeKind, NodeKind, Stage, Standing, Status, TimeBasis};

pub const TITLE: &str = "Lineage";
pub const SUBTITLE: &str = "what this ledger recorded";
pub const UNSIGNED: &str = "This page is an unsigned rendering of one ledger and can be edited after it is made. These commands check the ledger and the evidence bundle:";
pub const UNSIGNED_SHORT: &str = "Unsigned rendering.";
pub const COMMANDS: [&str; 3] = [
    "withsay verify",
    "withsay lineage SUBJECT --bundle DIR",
    "withsay lineage --check-bundle DIR",
];
pub const EMPTY_GRAPH: &str =
    "This document draws no graph. Its subjects are listed in the table below.";
pub const NO_TIME: &str = "no time recorded";
pub const DERIVED_TIME: &str = "derived time";
pub const FAIL_BAR: &str =
    "Verification failed. Receipts at or after the first failure are drawn as not verified.";
pub const NOT_RUN_BAR: &str =
    "Verification was not run. No receipt on this page is drawn as verified.";
pub const REDACT_NOTE: &str = "Labels are enum values, ordinals and hashes only. A redacted hash still lets a holder confirm a guessed short text.";
pub const SIGNED_ONLY: &str = "signed evidence only; the local index was not read";
pub const LEGEND_TITLE: &str = "Legend";
pub const OUTLINE: &str = "Outline";
pub const GRAPH: &str = "Graph";
pub const STORY: &str = "Story";
pub const EVIDENCE: &str = "Evidence";
pub const EDGES: &str = "Edges";
pub const SUBJECTS: &str = "Subjects";
pub const DETAILS: &str = "Details";
pub const FOOTER_LABEL: &str = "Ledger fingerprints";

pub const LEGEND: [(Standing, &str); 8] = [
    (Standing::Recorded, "solid: recorded (signed)"),
    (Standing::Declared, "double: declared"),
    (Standing::Local, "dashed: unsigned"),
    (Standing::NotObserved, "dotted: not observed"),
    (Standing::Undecided, "dots: checked, nothing decided"),
    (Standing::NotTested, "hatch: not tested"),
    (Standing::NotRecorded, "brackets: not recorded"),
    (Standing::NotShown, "stack: not shown"),
];
pub const LEGEND_ALARM: &str = "heavy outline: CONTRADICTED, or found on a tested route";

pub fn standing_words(s: Standing) -> &'static str {
    match s {
        Standing::Recorded => "recorded (signed)",
        Standing::Declared => "declared",
        Standing::Local => "unsigned (local index)",
        Standing::Derived => "derived summary",
        Standing::NotObserved => "not observed",
        Standing::Undecided => "checked, nothing decided",
        Standing::NotTested => "not tested",
        Standing::NotRecorded => "not recorded",
        Standing::NotShown => "not shown",
    }
}

pub fn stage_words(s: Stage) -> &'static str {
    match s {
        Stage::Origin => "origin",
        Stage::Found => "found",
        Stage::Action => "action",
        Stage::Output => "output",
        Stage::Now => "now",
    }
}

pub fn stage_question(s: Stage) -> &'static str {
    match s {
        Stage::Origin => "where did it enter?",
        Stage::Found => "where was it seen?",
        Stage::Action => "what was done?",
        Stage::Output => "recorded on output side",
        Stage::Now => "last recorded, not observed",
    }
}

pub fn kind_words(k: NodeKind) -> &'static str {
    k.as_str()
}

pub fn class_words(c: Class) -> &'static str {
    match c {
        Class::Signed => "signed",
        Class::Declared => "declared",
        Class::Local => "unsigned (local)",
        Class::None => "none",
    }
}

pub fn chain_words(c: Chain) -> &'static str {
    match c {
        Chain::Ok => "chain verified",
        Chain::UncheckedTail => "after last checkpoint",
        Chain::Failed => "verification failed",
        Chain::NotRun => "not verified",
        Chain::Unsigned => "unsigned",
    }
}

/// The tag shown on a node when its chain is not `ok`.
pub fn chain_tag(c: Chain) -> Option<&'static str> {
    match c {
        Chain::UncheckedTail => Some("after last checkpoint"),
        Chain::Failed => Some("verification failed"),
        Chain::NotRun => Some("not verified"),
        Chain::Ok | Chain::Unsigned => None,
    }
}

pub fn edge_phrase(k: EdgeKind) -> &'static str {
    match k {
        EdgeKind::MadeIn => "made in",
        EdgeKind::Judged => "judged by",
        EdgeKind::CorrectedBy => "corrected by",
        EdgeKind::Acted => "acted through",
        EdgeKind::StruckAt => "struck at",
        EdgeKind::FoundAt => "found at",
        EdgeKind::CopiedFrom => "copied from",
        EdgeKind::SamePlace => "same place as",
        EdgeKind::SeenAgain => "same text hash seen again in",
        EdgeKind::CheckedAgainst => "checked against",
        EdgeKind::UsesClaim => "uses claim",
        EdgeKind::Declares => "declares",
        EdgeKind::CheckedOn => "checked on",
        EdgeKind::ControlFor => "control for",
        EdgeKind::DeclaredUntested => "declared not tested on",
        EdgeKind::Gap => "has a gap",
        EdgeKind::Folds => "folds",
    }
}

pub fn status_words(s: Status) -> String {
    s.as_str().replace('_', " ")
}

pub fn basis_words(b: TimeBasis) -> &'static str {
    match b {
        TimeBasis::Probe => "probe time",
        TimeBasis::Inherited => "inherited time",
        TimeBasis::None => "no time",
    }
}

/// The short tag line text for a standing (§9.2 "Tag text").
pub fn standing_tag(s: Standing) -> Option<&'static str> {
    match s {
        Standing::Recorded => None,
        Standing::Declared => Some("declared"),
        Standing::Local => Some("unsigned"),
        Standing::Derived => Some("summary"),
        Standing::NotObserved => Some("not observed"),
        Standing::Undecided => Some("checked, nothing decided"),
        Standing::NotTested => Some("not tested"),
        Standing::NotRecorded => Some("not recorded"),
        Standing::NotShown => None,
    }
}
