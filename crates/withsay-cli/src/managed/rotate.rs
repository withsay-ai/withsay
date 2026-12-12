//! Key rotation for a scope that keeps its key in a file.
//!
//! The order is: the new key is written to `keys/pending/`; the old key signs a `key_rotation` entry naming the new
//! one, and a checkpoint; the old key files are moved to `keys/retired/`; the new key files take their place. A stop
//! between the steps is finished by running `rotate` again: a pending key that the ledger already names is moved in,
//! one it does not name is discarded and the rotation starts over.

use super::custody;
use super::log::{self, Head};
use super::scope::{Scope, private_dir};
use std::fs;
use withsay_ledger::{PublicKey, Signer, open_unverified};

pub struct Rotated {
    pub old_key_id: String,
    pub new_key_id: String,
    /// None when this run only finished an earlier one.
    pub entry: Option<u64>,
}

pub fn rotate(scope: &Scope) -> Result<Rotated, String> {
    let old = custody::load(scope)?;
    if old.kind() != "key-file" {
        return Err("this scope signs with an external command: rotate the key on the signer's side, \
            then record the rotation with an entry signed by the old key; withsay does not do that for an external signer"
            .into());
    }
    let keys = scope.keys()?;
    let pending = scope.file("keys/pending")?;
    let old_pub = old.public();
    let mut entry = None;
    if pending.exists() {
        let p = PublicKey::load(&pending.join("key.pub")).ok();
        let named = p.is_some_and(|p| {
            Head::read(scope).is_ok_and(|h| {
                h.lines.iter().any(|l| {
                    open_unverified(l).is_some_and(|s| s.predicate.new_key == Some(p.to_line()))
                })
            })
        });
        if !named {
            fs::remove_dir_all(&pending).map_err(|e| e.to_string())?;
        }
    }
    if !pending.exists() {
        Signer::generate()
            .save(&pending)
            .map_err(|e| format!("keys/pending: {e}"))?;
        private_dir(&pending)?;
        let new_pub = PublicKey::load(&pending.join("key.pub")).map_err(|e| e.to_string())?;
        entry = Some(log::append_rotation(scope, &*old, &new_pub)?);
        log::checkpoint(scope, &*old)?;
    }
    let new_pub = PublicKey::load(&pending.join("key.pub")).map_err(|e| e.to_string())?;
    let retired = keys.join("retired");
    private_dir(&retired)?;
    let tag = old_pub.key_id().replace(':', "-");
    let mv = |from: std::path::PathBuf, to: std::path::PathBuf| {
        fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))
    };
    // After an interrupted run the old files may already be in retired/.
    if keys.join("key").exists() && PublicKey::load(&keys.join("key.pub")).ok() == Some(old_pub) {
        mv(keys.join("key"), retired.join(format!("{tag}.key")))?;
        mv(keys.join("key.pub"), retired.join(format!("{tag}.pub")))?;
    }
    mv(pending.join("key"), keys.join("key"))?;
    mv(pending.join("key.pub"), keys.join("key.pub"))?;
    fs::remove_dir(&pending).map_err(|e| e.to_string())?;
    // The new custody must load: owner-only, and the key pinned in key.pub.
    custody::load(scope)?;
    Ok(Rotated {
        old_key_id: old_pub.key_id(),
        new_key_id: new_pub.key_id(),
        entry,
    })
}
