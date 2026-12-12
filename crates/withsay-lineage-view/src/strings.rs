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

/// The legend of the page: (class of the mark, its word, what it means).
pub const LEGEND_TAGS: [(&str, &str, &str); 7] = [
    ("tg s", "SIGNED", "a receipt in the ledger"),
    ("tg u", "UNSIGNED", "from the local index"),
    ("tg d", "DECLARED", "stated by a caller"),
    ("tg m", "SUMMARY", "derived"),
    ("stamp s", "UNWITNESSED", "no probe read it"),
    ("stamp c", "CONTRADICTED", "a strike"),
    ("stamp c", "FOUND", "found on a tested route"),
];

pub const READ_FIRST: &str = "Read this first";
pub const READ_FIRST_TEXT: &str = "Withsay.ai changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence that nothing happened.";
pub const TRAIL: &str = "The trail";
pub const TRAIL_SUB: &str = "Five stages, left to right. Click any item to follow it.";
pub const TRAIL_SUB_STATIC: &str =
    "Five stages, left to right. The outline and the evidence follow below.";
pub const HOW_TO_READ: &str = "How to read this";
pub const HOW_LEAD: &str = "Each column is a stage. ";
pub const HOW_JS: &str = "Click an item to see what led to it and what came of it";
pub const HOW_JS_STORY: &str = ", or play the walkthrough.";
pub const HOW_STATIC: &str =
    "Read each column from top to bottom. The walkthrough is listed under Evidence.";
pub const NOTHING_HERE: &str = "Nothing recorded here.";
pub const NOT_IN_LEDGER: &str = "Not in the ledger";
pub const RECEIPT_DETAILS: &str = "Receipt details";
pub const EVIDENCE_LEAD: &str = "Each receipt is a signed entry in the ledger. Items marked unsigned come from the local index.";
pub const WALKTHROUGH: &str = "The walkthrough, as a list";
pub const TAB_TRAIL: &str = "Trail";
pub const TAB_OUTLINE: &str = "Outline";
pub const TAB_EVIDENCE: &str = "Evidence";
pub const THEME_BUTTON: &str = "Light / dark";
pub const BRAND_TAG: &str = "lineage";
pub const BRAND_LABEL: &str = "Withsay.ai lineage";

/// (stage, column title, line under it) for the trail.
pub fn trail_stage(s: Stage) -> (&'static str, &'static str) {
    match s {
        Stage::Origin => ("Started", "Session, source or claim"),
        Stage::Found => ("Turned up", "Places it was seen"),
        Stage::Action => ("Checked", "Checks and corrections"),
        Stage::Output => ("At the output", "What reached the answer"),
        Stage::Now => ("Where it stands", "Newest recorded state"),
    }
}

/// (title, line under it) for the outline.
pub fn outline_stage(s: Stage) -> (&'static str, &'static str) {
    match s {
        Stage::Origin => (
            "Where it entered",
            "The session, source or claim this started from.",
        ),
        Stage::Found => ("Where it was seen", "Places it turned up."),
        Stage::Action => (
            "What was done",
            "Checks, corrections and strikes the ledger recorded.",
        ),
        Stage::Output => (
            "At the output",
            "What the ledger recorded about blocks, injections, refusals and edits.",
        ),
        Stage::Now => (
            "Where it stands",
            "The newest recorded state, and what nothing has looked at.",
        ),
    }
}

/// Plural of a stack of look-alike items.
pub fn plural(k: NodeKind) -> String {
    match k {
        NodeKind::Occurrence => "places it was seen".into(),
        NodeKind::Verdict => "verdicts".into(),
        NodeKind::Check => "checks".into(),
        NodeKind::Use => "uses".into(),
        NodeKind::Route => "routes".into(),
        NodeKind::Claim => "claims".into(),
        NodeKind::Session => "sessions".into(),
        NodeKind::Location => "locations".into(),
        NodeKind::Source => "sources".into(),
        NodeKind::Channel => "channels".into(),
        k => format!("{}s", k.as_str()),
    }
}

/// The short line a gap takes in the trail (the outline keeps the ledger's own sentence).
pub fn gap_short(code: &str, signed_only: bool) -> Option<&'static str> {
    Some(match code {
        "block_not_recorded" => "Was the answer sent back?",
        "inject_not_recorded" => "Was the correction shown later?",
        "refusal_not_recorded" => "Was a write-back refused?",
        "store_strike_not_recorded" => "Memory-store strikes",
        "undo_result_not_recorded" => "Were the files restored?",
        "no_occurrences" if signed_only => "Local index not read",
        "no_occurrences" => "No occurrences in the local index",
        "files_not_reread" => "Files not re-read since",
        "no_check" => "No revocation check recorded",
        "never_observed" => "Route classes never seen",
        "other_ledgers" => "Other ledgers",
        "reply_not_honoured_not_recorded" => "Was the reply honoured?",
        "receipt_not_recorded" => "Receipt not in the ledger",
        "never_reached" => "Places never reached",
        _ => return None,
    })
}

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
        EdgeKind::FoundIn => "found again in",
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
