//! withsay-unlearn: withholds a subject from the channels an operator names, checks text for it, and keeps what it
//! replaced in a local vault so it can be put back (docs/design/unlearn.md). No model is changed.
//! No ledger access (as strike): the CLI records receipts from the returned values.

mod files;
mod fold;
pub mod guard;
pub mod model;
mod plan;
pub mod vault;

pub use files::{NO_COPY, apply_files, restore_files, resume};
pub use model::*;
pub use plan::{folded_words, hs, placeholder, plan, reason, tighten, validate};
pub use vault::{key_from_hex, load_or_create_salt};

#[cfg(test)]
mod tests;
