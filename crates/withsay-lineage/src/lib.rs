//! Lineage graph builder (design `docs/design/lineage.md` §4–§8). Reads a ledger log and draws one subject as a `withsay-lineage/1` document.

mod build;
mod dot;
mod facts;
mod fold;
mod idx;
pub mod model;
mod resolve;
pub mod strings;
mod text;
mod wh;

pub use model::*;
use std::io::{BufRead, BufReader};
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
    #[error(
        "{kept} nodes cannot be folded under the cap; narrow with --since or raise --max-nodes"
    )]
    OverCap { kept: u32 },
    #[error("{0}")]
    Io(String),
}

/// Reads `log/entries.jsonl`: one `Entry` per line, in line order. A line that does not decode keeps
/// `statement: None` (it becomes an `unreadable` evidence row, never a skipped line). Statements are
/// kept for every entry here; callers that need less memory drop them outside the closure later.
pub fn read_log(path: &Path) -> Result<Vec<Entry>, LineageError> {
    let f = std::fs::File::open(path)
        .map_err(|e| LineageError::Io(format!("cannot read the log: {e}")))?;
    let mut r = BufReader::new(f);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = r
            .read_until(b'\n', &mut buf)
            .map_err(|e| LineageError::Io(format!("cannot read the log: {e}")))?;
        if n == 0 {
            break;
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
        }
        out.push(Entry {
            index: out.len() as u64,
            hash: withsay_ledger::receipt_hash(&buf),
            statement: withsay_ledger::open_unverified(&buf),
            line: buf.clone(),
        });
    }
    Ok(out)
}

/// Picks the subject of `arg` (§4.6); `None` is the overview.
pub fn resolve(
    entries: &[Entry],
    local: Option<&Local>,
    arg: Option<&str>,
    o: &Options,
) -> Result<Subject, LineageError> {
    resolve::resolve(entries, local, arg, o)
}

/// Claim ids whose index rows the CLI should read.
pub fn needs_local(entries: &[Entry], s: &Subject) -> Vec<String> {
    resolve::needs_local(entries, s)
}

/// Builds the document. Pure: no I/O, no clock; it does not verify (the caller passes `Verified`).
pub fn build(
    entries: &[Entry],
    local: Option<&Local>,
    v: &Verified,
    s: &Subject,
    o: &Options,
) -> Result<Doc, LineageError> {
    build::build(entries, local, v, s, o)
}

/// §5 bytes: compact JSON, keys in model order, one trailing newline.
pub fn to_json(doc: &Doc) -> String {
    let mut s = serde_json::to_string(doc).unwrap_or_default();
    s.push('\n');
    s
}

/// A plain Graphviz rendering: quoted labels only, no HTML-like labels.
pub fn to_dot(doc: &Doc) -> String {
    dot::to_dot(doc)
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

/// The gap texts of a withholding (unlearn design section 12), verbatim.
/// The field of a source node that counts other versions of the same name. It reads receipts outside the subject's
/// own, so a rebuild from a bundle (the subject's receipts only) cannot reproduce it.
pub const OTHER_VERSIONS_FIELD: &str = "other versions with this id";

pub const WITHHELD_GAP_TEXT: [(&str, &str); 3] = [
    (
        "reply_not_honoured_not_recorded",
        "Whether the harness honoured the reply is not recorded in the ledger.",
    ),
    (
        "receipt_not_recorded",
        "The ledger holds no receipt for this part of the withholding, so it cannot be verified from here.",
    ),
    ("never_reached", "Places this withholding never reaches."),
];

/// §3, the static header sentence.
pub const HEADER: &str = "Withsay changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence of absence.";
