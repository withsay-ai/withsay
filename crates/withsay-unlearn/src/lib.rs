//! withsay-unlearn: withholds a subject from the channels an operator names, checks text for it, and keeps what it
//! replaced in a local vault so it can be put back (docs/design/unlearn.md). No model is changed.
//! No ledger access (as strike): the CLI records receipts from the returned values.
//!
//! Phase 0: signatures frozen, bodies `todo!()`. The types are in [`model`] and are final.

// Stub bodies ignore their arguments until the core package fills them in; that package removes this line.
#![allow(unused_variables)]

use std::path::Path;

// Dependencies the bodies will use; named here so the build stays quiet until they do. The core package removes these.
use chacha20poly1305 as _;
use fs4 as _;
use withsay_strike as _;
use withsay_trace as _;

pub mod model;
pub use model::*;

/// `SHA-256(salt || 0x00 || s)`, lower-case hex. `s` is already folded where §3.1 says so.
pub fn hs(salt: &[u8; 32], s: &str) -> String {
    todo!()
}

/// `[withheld W-0042 #3]`: holds nothing of the subject (U8).
pub fn placeholder(id: &str, n: u32) -> String {
    todo!()
}

/// The `bad_request` text of §5, or `Ok`; reuses `withsay_tier0::revoke::fold`.
pub fn validate(subject: &Subject) -> Result<(), String> {
    todo!()
}

/// Pure and deterministic (U27): same inputs and salt, same plan bytes and `plan_sha256`.
pub fn plan(
    subject: &Subject,
    files: &[withsay_core::Occurrence],
    stores: &[(Channel, Vec<StoreItem>, bool)],
    extra: &[(Channel, String)],
    opts: &PlanOpts,
    salt: &[u8; 32],
) -> Plan {
    todo!()
}

/// Matches by salted window hashes (§8): needs no clear text, so it works under `--no-recovery`.
pub mod guard {
    use crate::model::{ActiveMarker, Sighting};

    /// The hits, and whether a text was cut at the bound (`truncated`).
    pub fn scan(texts: &[&str], active: &[ActiveMarker], salt: &[u8; 32]) -> (Vec<Sighting>, bool) {
        todo!()
    }
}

/// The recovery vault (§7): `open(dir, key)`, `put_draft`, `take_draft`, `put_original`, `original`, `journal`,
/// `seal_none` are the core package's to add.
pub mod vault {
    pub struct Vault;
}

pub fn apply_files(
    w: &str,
    plan: &Plan,
    root: &Path,
    vault: &mut vault::Vault,
    recovery: RecoveryMode,
) -> Vec<Action> {
    todo!()
}

pub fn resume(w: &str, root: &Path, vault: &mut vault::Vault) -> Vec<Action> {
    todo!()
}

pub fn restore_files(
    w: &str,
    root: &Path,
    vault: &mut vault::Vault,
    only: Option<&[String]>,
) -> Vec<Action> {
    todo!()
}

/// The §6 `reason` templates, 200 characters at most.
pub fn reason(rule: Rule, channel: &Channel, counts: &Counts, why: Option<&str>) -> String {
    todo!()
}
