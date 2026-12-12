//! Lineage graph builder (design `docs/design/lineage.md` §4–§8). Phase 0: signatures and stubs.
// Phase 0 stubs have unused parameters; the graph package removes this with the stubs.
#![allow(unused_variables)]

pub mod model;

pub use model::*;
use std::path::{Path, PathBuf};

pub struct Entry {
    pub index: u64,
    pub hash: String,
    pub line: Vec<u8>,
    pub statement: Option<withsay_core::Statement>,
}

pub struct Local {
    pub occurrences: Vec<withsay_core::Occurrence>,
    pub strikes: Vec<(String, i64, withsay_core::StrikeState)>,
}

pub struct Options {
    pub since: Option<String>,
    pub session: Option<String>,
    pub redact: Option<RedactedBy>,
    pub max_nodes: u32,
    pub bundle: bool,
    pub repo_root: Option<PathBuf>,
    pub generator: String,
}

pub struct Verified {
    pub state: VerifyState,
    pub failures: Vec<withsay_ledger::VerifyFailure>,
    pub checkpoints: u64,
    pub unchecked_tail: u64,
    pub first_failed_index: Option<u64>,
    pub rekor: Rekor,
    pub git_remote: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum LineageError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("ambiguous: {0:?}")]
    Ambiguous(Vec<String>),
    #[error("cannot fit the cap: {kept} nodes must be kept")]
    OverCap { kept: u32 },
    #[error("{0}")]
    Io(String),
}

/// Statements are dropped outside the closure later.
pub fn read_log(path: &Path) -> Result<Vec<Entry>, LineageError> {
    todo!()
}

pub fn resolve(
    entries: &[Entry],
    local: Option<&Local>,
    arg: Option<&str>,
    o: &Options,
) -> Result<Subject, LineageError> {
    todo!()
}

/// Claim ids whose index rows the CLI should read.
pub fn needs_local(entries: &[Entry], s: &Subject) -> Vec<String> {
    todo!()
}

pub fn build(
    entries: &[Entry],
    local: Option<&Local>,
    v: &Verified,
    s: &Subject,
    o: &Options,
) -> Result<Doc, LineageError> {
    todo!()
}

/// §5 bytes.
pub fn to_json(doc: &Doc) -> String {
    todo!()
}

pub fn to_dot(doc: &Doc) -> String {
    todo!()
}

/// §4.3 gap texts, verbatim, in table order.
pub const GAP_TEXT: [(&str, &str); 10] = [
    (
        "block_not_recorded",
        "Whether a hook or adapter sent this answer back is not recorded in the ledger.",
    ),
    (
        "inject_not_recorded",
        "Whether this erratum was shown to a later session is not recorded in the ledger.",
    ),
    (
        "refusal_not_recorded",
        "Whether a write-back of this text was refused is not recorded in the ledger.",
    ),
    (
        "store_strike_not_recorded",
        "Strikes inside a memory store are kept in the store's own metadata, not in this ledger.",
    ),
    (
        "undo_result_not_recorded",
        "Whether each file was restored is not recorded.",
    ),
    (
        "no_occurrences",
        "No occurrences in the local index; this does not show the text is nowhere else.",
    ),
    (
        "files_not_reread",
        "Files were not re-read; they may have changed since.",
    ),
    (
        "no_check",
        "No revocation check is recorded for this source version.",
    ),
    ("never_observed", "Route classes this check never sees."),
    (
        "other_ledgers",
        "Other ledger roots, machines and tenants are not part of this picture.",
    ),
];

/// §3, the static header sentence.
pub const HEADER: &str = "Withsay changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence of absence.";
