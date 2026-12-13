//! withsay-ledger: the signed append-only receipt log (contract §3).
//! DSSE + in-toto receipts, RFC 6962 Merkle tree, C2SP checkpoints, Ed25519 file keys, and the
//! rebuildable `index.sqlite`. No network code. The `keychain` feature is reserved (D9).

pub mod anchor;
mod checkpoint;
mod dsse;
mod index;
mod keys;
mod ledger;
pub mod merkle;
pub mod readback;
mod verify;

pub use checkpoint::{Checkpoint, note_key_id, vkey};
pub use dsse::open_unverified;
pub use dsse::{PAYLOAD_TYPE, pae, receipt_hash};
pub use index::{ErratumRow, Index, ReceiptRow};
pub use keys::{KeyError, PublicKey, Signer};
pub use ledger::{Appended, Ledger, Unresolved, Writer, display_id};
pub use merkle::*;
pub use verify::{History, VerifyFailure, VerifyReport, history, verify};

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("withsay is not initialised here (run `withsay init`)")]
    NotInitialised,
    #[error("the ledger is locked by another withsay process")]
    Locked,
    #[error("ledger is corrupt: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Key(#[from] KeyError),
    #[error("ledger io: {0}")]
    Io(String),
    #[error("ledger index: {0}")]
    Index(String),
}
