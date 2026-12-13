//! withsay-unlearn: withholds a subject from the channels an operator names, checks text for it, and keeps what it
//! replaced in a local vault so it can be put back (docs/design/unlearn.md). No model is changed.
//! No ledger access (as strike): the CLI records receipts from the returned values.

pub mod coverage;
pub mod eligibility;
mod files;
mod fold;
pub mod guard;
pub mod model;
mod plan;
pub mod reconcile;
pub mod vault;

pub use files::{NO_COPY, apply_files, placeholder_in, restore_files, restore_files_with, resume};
pub use fold::marker_spans;
pub use model::*;
pub use plan::{
    MAX_TAG_BYTES, act_word, actor_word, folded_words, hs, merge_plans, not_reached_json,
    placeholder, plan, plan_json, plan_warnings, reason, recovery_word, tighten, validate,
};
pub use vault::{key_from_hex, load_or_create_salt};

#[cfg(test)]
mod tests;
