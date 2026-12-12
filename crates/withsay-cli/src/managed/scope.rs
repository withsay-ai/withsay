//! Scopes: one directory per customer scope under one scope root, and the checks that keep a command inside it.
//!
//! A scope holds `.withsay/` (its ledger), `home/` (what `WITHSAY_HOME` points at, so its vault), `keys/`,
//! `custody.json` and `operators.json`. These checks stop a command that resolves a path outside the scope
//! directory (a `..` in a name, a symlink). They do not separate operating-system users: every scope of one root
//! belongs to the same user, and a process running as that user can read all of them.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// The scope root, canonical, holding `registry.json` and one directory per scope.
pub struct Root {
    pub dir: PathBuf,
}

/// One registered scope. `dir` is canonical and a direct child of the root.
pub struct Scope {
    pub name: String,
    pub dir: PathBuf,
}

/// Lower-case letters, digits, `-` and `_`; the first is a letter or digit; at most 48 characters.
pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

pub fn private_dir(p: &Path) -> Result<(), String> {
    fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(())
}

/// Writes through a temporary file and a rename, owner-only on Unix.
pub fn private_write(p: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let e = |e: std::io::Error| format!("{}: {e}", p.display());
    let mut f = opts.open(&tmp).map_err(e)?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(e)?;
    fs::rename(&tmp, p).map_err(e)
}

impl Root {
    /// `create`: make the directory (owner-only) when it does not exist.
    pub fn open(dir: &Path, create: bool) -> Result<Root, String> {
        if create {
            private_dir(dir)?;
        }
        let dir = dir
            .canonicalize()
            .map_err(|e| format!("scope root {}: {e}", dir.display()))?;
        Ok(Root { dir })
    }

    fn registry(&self) -> PathBuf {
        self.dir.join("registry.json")
    }

    fn map(&self) -> Result<serde_json::Map<String, Value>, String> {
        let text = match fs::read_to_string(self.registry()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(e) => return Err(format!("registry.json: {e}")),
        };
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("registry.json: {e}"))?;
        v["scopes"]
            .as_object()
            .cloned()
            .ok_or_else(|| "registry.json: no \"scopes\" object".into())
    }

    fn write_map(&self, map: &serde_json::Map<String, Value>) -> Result<(), String> {
        let text =
            serde_json::to_string_pretty(&json!({"scopes": map})).map_err(|e| e.to_string())?;
        private_write(&self.registry(), text.as_bytes())
    }

    /// Takes a scope out of the registry and discards its directory. Used when `create` fails half way.
    pub fn discard(&self, name: &str) {
        if let Ok(mut map) = self.map() {
            map.remove(name);
            let _ = self.write_map(&map);
        }
        if valid_name(name) {
            let _ = fs::remove_dir_all(self.dir.join(name));
        }
    }

    pub fn names(&self) -> Result<Vec<String>, String> {
        Ok(self.map()?.keys().cloned().collect())
    }

    /// Resolves a registered scope. Refuses a name that is not plain, one that is not registered, and a directory
    /// that is a symlink or does not resolve to a direct child of the root.
    pub fn scope(&self, name: &str) -> Result<Scope, String> {
        if !valid_name(name) {
            return Err(format!(
                "scope name {name:?} is not allowed (lower-case letters, digits, - and _; at most 48)"
            ));
        }
        if !self.names()?.iter().any(|n| n == name) {
            return Err(format!("scope {name:?} is not registered in this root"));
        }
        let want = self.dir.join(name);
        let meta = fs::symlink_metadata(&want).map_err(|e| format!("scope {name:?}: {e}"))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!(
                "scope {name:?} is a symlink or not a directory: refused"
            ));
        }
        let canon = want
            .canonicalize()
            .map_err(|e| format!("scope {name:?}: {e}"))?;
        if canon != want {
            return Err(format!(
                "scope {name:?} resolves outside the scope root: refused"
            ));
        }
        Ok(Scope {
            name: name.into(),
            dir: canon,
        })
    }

    /// Makes the directory (owner-only) and registers it. Refuses a name that is registered or exists.
    pub fn create(&self, name: &str) -> Result<Scope, String> {
        if !valid_name(name) {
            return Err(format!(
                "scope name {name:?} is not allowed (lower-case letters, digits, - and _; at most 48)"
            ));
        }
        let mut map = self.map()?;
        let dir = self.dir.join(name);
        if map.contains_key(name) || fs::symlink_metadata(&dir).is_ok() {
            return Err(format!("scope {name:?} already exists"));
        }
        private_dir(&dir)?;
        map.insert(name.into(), json!({"created": withsay_core::now_rfc3339()}));
        self.write_map(&map)?;
        self.scope(name)
    }
}

impl Scope {
    /// The ledger directory (what `.withsay` is to a repository).
    pub fn ledger(&self) -> Result<PathBuf, String> {
        self.file(".withsay")
    }
    pub fn keys(&self) -> Result<PathBuf, String> {
        self.file("keys")
    }

    /// `rel` under the scope, which must not leave it. An existing path is canonicalised, so a symlink that points
    /// outside is refused; a path that does not exist yet is checked through its nearest existing parent.
    pub fn file(&self, rel: &str) -> Result<PathBuf, String> {
        if Path::new(rel)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("path {rel:?} is not a plain relative path"));
        }
        let p = self.dir.join(rel);
        let mut probe = p.as_path();
        let canon = loop {
            match probe.canonicalize() {
                Ok(c) => break c,
                Err(_) => probe = probe.parent().ok_or("path has no existing parent")?,
            }
        };
        if !canon.starts_with(&self.dir) {
            return Err(format!(
                "{rel} resolves outside scope {}: refused",
                self.name
            ));
        }
        Ok(p)
    }

    pub fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        let p = self.file(rel)?;
        fs::read(&p).map_err(|e| format!("{rel}: {e}"))
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let p = self.file(rel)?;
        private_write(&p, bytes)
    }

    /// The variables that point ordinary `withsay` commands at this scope.
    pub fn env(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("WITHSAY_ROOT", self.dir.clone()),
            ("WITHSAY_HOME", self.dir.join("home")),
            ("WITHSAY_KEY_DIR", self.dir.join("keys")),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("acme-1") && valid_name("a_b"));
        for bad in ["", "..", "a/b", "A", ".x", "-x", "a b", &"a".repeat(49)] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn create_resolve_and_refuse_a_symlink() {
        let t = tempfile::tempdir().unwrap();
        let root = Root::open(&t.path().join("root"), true).unwrap();
        let s = root.create("alpha").unwrap();
        assert_eq!(root.scope("alpha").unwrap().dir, s.dir);
        assert!(root.create("alpha").is_err());
        assert!(root.scope("beta").is_err());
        assert!(root.scope("../alpha").is_err());
        assert!(s.file("../x").is_err() && s.file("/etc").is_err());
        #[cfg(unix)]
        {
            let elsewhere = t.path().join("elsewhere");
            fs::create_dir(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, s.dir.join("link")).unwrap();
            assert!(s.file("link").is_err());
            assert!(s.file("link/inner").is_err());
            // A registered name whose directory is a symlink is refused.
            std::os::unix::fs::symlink(&elsewhere, root.dir.join("gamma")).unwrap();
            fs::write(
                root.dir.join("registry.json"),
                r#"{"scopes":{"alpha":{},"gamma":{}}}"#,
            )
            .unwrap();
            assert!(root.scope("gamma").is_err());
        }
    }
}
