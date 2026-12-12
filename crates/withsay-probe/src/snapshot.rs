//! Session-start snapshot (contract D13, §4): `.withsay/sessions/<session>.json`.

use crate::{MAX_FILE, blake3_hex, open, other, parse_status};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::ProbeError;
use withsay_core::git::GitCmd;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub session: String,
    pub taken_at: String,
    /// HEAD sha; None on an unborn branch.
    pub head: Option<String>,
    /// Every refs/heads/* → sha.
    pub heads: BTreeMap<String, String>,
    /// Repo-relative path → BLAKE3 hex (None = deleted) for every path `git status` lists.
    pub dirty: BTreeMap<String, Option<String>>,
    /// Ignored and untracked directories (trailing '/'), and files too large or unreadable to hash.
    pub ignored_dirs: Vec<String>,
}

impl Snapshot {
    /// True when `path` lies under an entry of `ignored_dirs` (or is one).
    pub fn is_ignored(&self, path: &str) -> bool {
        self.ignored_dirs
            .iter()
            .any(|d| path == d || (d.ends_with('/') && path.starts_with(d.as_str())))
    }
}

/// `.withsay/sessions/<session>.json`; characters outside `[A-Za-z0-9_-]` become `_`.
pub fn path(withsay_dir: &Path, session: &str) -> PathBuf {
    let name: String = session
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    withsay_dir.join("sessions").join(format!("{name}.json"))
}

/// Writes the snapshot unless one exists for the session. Read-only towards the repository.
pub fn take(repo_root: &Path, withsay_dir: &Path, session: &str) -> Result<(), ProbeError> {
    let file = path(withsay_dir, session);
    if file.exists() {
        return Ok(());
    }
    let snap = capture(repo_root, session)?;
    let dir = file.parent().expect("sessions dir");
    std::fs::create_dir_all(dir).map_err(other)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(other)?;
    serde_json::to_writer(&mut tmp, &snap).map_err(other)?;
    tmp.persist(&file).map_err(other)?;
    Ok(())
}

pub fn load(withsay_dir: &Path, session: &str) -> Result<Snapshot, ProbeError> {
    let bytes =
        std::fs::read(path(withsay_dir, session)).map_err(|_| ProbeError::MissingSnapshot)?;
    serde_json::from_slice(&bytes).map_err(other)
}

fn capture(repo_root: &Path, session: &str) -> Result<Snapshot, ProbeError> {
    let repo = open(repo_root)?;
    let head = repo.head_id().ok().map(|id| id.to_string());
    let mut heads = BTreeMap::new();
    for r in repo
        .references()
        .map_err(other)?
        .local_branches()
        .map_err(other)?
    {
        let mut r = r.map_err(other)?;
        let name = r.name().as_bstr().to_string();
        if let Ok(id) = r.peel_to_id() {
            heads.insert(name, id.to_string());
        }
    }
    let out = crate::git_ok(
        repo_root,
        GitCmd::Status { ignored: true },
        Duration::from_secs(30),
    )?;
    let mut dirty = BTreeMap::new();
    let mut ignored_dirs = Vec::new();
    for e in parse_status(&out) {
        if let Some(orig) = e.orig {
            dirty.insert(orig, None);
        }
        if e.path.ends_with('/') {
            ignored_dirs.push(e.path);
            continue;
        }
        let full = repo_root.join(&e.path);
        match std::fs::metadata(&full) {
            Err(_) => {
                dirty.insert(e.path, None);
            }
            // Submodule worktrees and oversized files are not hashed.
            Ok(m) if m.is_dir() => ignored_dirs.push(format!("{}/", e.path)),
            Ok(m) if m.len() > MAX_FILE => ignored_dirs.push(e.path),
            Ok(_) => match std::fs::read(&full) {
                Ok(b) => {
                    dirty.insert(e.path, Some(blake3_hex(&b)));
                }
                // Present but unreadable: its start state is unknown, not "deleted".
                Err(_) => ignored_dirs.push(e.path),
            },
        }
    }
    Ok(Snapshot {
        session: session.to_string(),
        taken_at: withsay_core::now_rfc3339(),
        head,
        heads,
        dirty,
        ignored_dirs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_file_name_is_sanitised() {
        let p = path(Path::new("/w"), "a/b c..d-E_1");
        assert_eq!(p, Path::new("/w/sessions/a_b_c__d-E_1.json"));
    }

    #[test]
    fn ignored_lookup() {
        let s = Snapshot {
            session: "s".into(),
            taken_at: String::new(),
            head: None,
            heads: BTreeMap::new(),
            dirty: BTreeMap::new(),
            ignored_dirs: vec!["target/".into(), "big.bin".into()],
        };
        assert!(s.is_ignored("target/x/y"));
        assert!(s.is_ignored("big.bin"));
        assert!(!s.is_ignored("big.bin2"));
        assert!(!s.is_ignored("targets/x"));
    }

    #[test]
    fn load_missing_is_missing_snapshot() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path(), "nope"), Err(ProbeError::MissingSnapshot));
    }
}
