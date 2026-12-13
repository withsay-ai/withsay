//! The recovery vault (§7): `<dir>/drafts/P-ID.rec` and `<dir>/W-ID/{manifest.json, journal.jsonl, originals.rec,
//! subject.rec}`. Directories 0700, files 0600. A `.rec` file is a header byte (bit 0: sealed; bit 1: records carry a
//! magic and a checksum) then records `"WR" || len (u32 LE) || sha256(payload)[..4] || payload`; sealed payload is
//! `nonce (24) || XChaCha20-Poly1305 ciphertext` (U13). Files of the older header (0 plain, 1 sealed) hold
//! `len || payload` records and are still read and appended to. A torn or damaged tail (crash mid-append) is ignored
//! when reading and cut off before the next append, so a record written after it is never framed as part of it.
//!
//! Errors are text whose first word is the wire error class: `invalid_state`, `not_found` or `internal`. No error
//! holds a key, a subject, a marker or an item text.

use crate::model::{Action, Original, Plan, RecoveryMode, Subject};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const AAD: &[u8] = b"withsay-vault/1";
const SALT_FILE: &str = "withheld.salt";
const MAGIC: [u8; 2] = *b"WR";
/// Header bit: the records carry a magic and a checksum.
const CHECKED: u8 = 2;

fn io<E: std::fmt::Display>(e: E) -> String {
    format!("internal: {e}")
}

fn invalid(why: &str) -> String {
    format!("invalid_state: {why}")
}

/// A vault or draft id is used as a file name: letters, digits, `-` and `_` only.
fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err("bad_request: bad id".into())
    }
}

fn ensure_dir(p: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)
            .map_err(io)?;
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).map_err(io)
    }
    #[cfg(not(unix))]
    fs::create_dir_all(p).map_err(io)
}

fn private_options() -> OpenOptions {
    let mut o = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o
}

fn sync_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(dir).and_then(|d| d.sync_all()).map_err(io)?;
    let _ = dir;
    Ok(())
}

/// Temp file in the same directory (0600), fsync, rename, fsync the directory.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or_else(|| io("no parent"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io("no name"))?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.tmp"));
    let r = (|| {
        let mut f = private_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = r {
        let _ = fs::remove_file(&tmp);
        return Err(io(e));
    }
    sync_dir(dir)
}

/// One record of the checked framing: `"WR" || len || sha256(payload)[..4] || payload`.
fn checked_record(payload: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(&Sha256::digest(payload)[..4]);
    out.extend(payload);
    out
}

/// The payloads of the complete records at the head of `rest`, and the bytes they take. A short, mis-framed or
/// checksum-failing record ends the scan: it and everything after it is a torn or damaged tail.
fn scan_recs(rest: &[u8], checked: bool) -> (Vec<&[u8]>, usize) {
    let (pre, post) = if checked { (MAGIC.len(), 4) } else { (0, 0) };
    let mut at = 0;
    let mut out = Vec::new();
    while let Some(len) = rest.get(at + pre..at + pre + 4) {
        let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let start = at + pre + 4 + post;
        let Some(payload) = rest.get(start..start.saturating_add(len)) else {
            break;
        };
        if checked
            && (rest[at..at + pre] != MAGIC
                || Sha256::digest(payload)[..4] != rest[at + pre + 4..start])
        {
            break;
        }
        out.push(payload);
        at = start + len;
    }
    (out, at)
}

/// 64 hex characters of `unlearn.vault_key_env` to the 32 key bytes. The text is never echoed.
pub fn key_from_hex(hex: &str) -> Result<[u8; 32], String> {
    let h = hex.trim();
    if h.len() != 64 || !h.is_ascii() {
        return Err(invalid("the vault key must be 64 hex characters"));
    }
    let mut key = [0u8; 32];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)
            .map_err(|_| invalid("the vault key must be 64 hex characters"))?;
    }
    Ok(key)
}

/// The 32-byte salt of U7 in `dir/withheld.salt` (0600): read if present, else made with the OS generator. It is
/// written to a temp file and linked into place, so the file is never seen empty. An empty file (left by a version
/// that created it before it wrote it) is taken as absent: nothing can have been signed with a salt that was never
/// written, and the caller makes a salt only when the ledger holds no withholding.
pub fn load_or_create_salt(dir: &Path) -> Result<[u8; 32], String> {
    let path = dir.join(SALT_FILE);
    let read = |p: &Path| -> Result<[u8; 32], String> {
        let b = fs::read(p).map_err(io)?;
        b.try_into()
            .map_err(|_| invalid("the salt file is damaged"))
    };
    let empty = fs::metadata(&path).is_ok_and(|m| m.len() == 0);
    if path.exists() && !empty {
        return read(&path);
    }
    ensure_dir(dir)?;
    let mut salt = [0u8; 32];
    getrandom::fill(&mut salt).map_err(io)?;
    let tmp = dir.join(format!("{SALT_FILE}.tmp{}", std::process::id()));
    let mut f = private_options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)
        .map_err(io)?;
    f.write_all(&salt).and_then(|()| f.sync_all()).map_err(io)?;
    if empty {
        fs::rename(&tmp, &path).map_err(io)?;
        return Ok(salt);
    }
    // Linking fails when another process made the salt first: that one is read.
    let linked = fs::hard_link(&tmp, &path);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(salt),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read(&path),
        Err(e) => Err(io(e)),
    }
}

/// Holds the vault's lock file until dropped (closing the file releases it).
pub struct VaultLock(File);

impl Drop for VaultLock {
    fn drop(&mut self) {
        let _ = fs4::FileExt::unlock(&self.0);
    }
}

/// What `show` reads without `--content`: ids, hashes, channels, action states. No content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub w: String,
    pub draft: String,
    pub recovery: RecoveryMode,
    pub plan: Plan,
    pub actions: Vec<Action>,
    /// `bound` when the apply named the plan digest it expected, `local` when it did not; absent in a manifest
    /// written before this field existed, which reads as `local`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
}

/// One `journal.jsonl` line (§7.2). Hashes, locators and ranges only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub n: u32,
    pub step: Step,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[u64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Intent,
    Done,
    Skipped,
    Failed,
    RestoreIntent,
    Restored,
    NotRestored,
}

impl Line {
    pub fn new(n: u32, step: Step) -> Line {
        Line {
            n,
            step,
            path: None,
            range: None,
            pre: None,
            post: None,
            placeholder: None,
            why: None,
        }
    }
}

pub struct Vault {
    dir: PathBuf,
    key: Option<[u8; 32]>,
}

impl Vault {
    /// `dir` is `<WITHSAY_HOME>/vault/<h16 of ledger origin>`. `key` is the 32 bytes of the 64 hex characters in
    /// the environment variable `unlearn.vault_key_env` names; `None` writes records without sealing (U13).
    pub fn open(dir: &Path, key: Option<[u8; 32]>) -> Result<Vault, String> {
        ensure_dir(dir)?;
        Ok(Vault {
            dir: dir.to_path_buf(),
            key,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Records are sealed when a key is held.
    pub fn encrypted(&self) -> bool {
        self.key.is_some()
    }

    /// Serialises `apply`, `report` and `restore` across processes.
    pub fn lock(&self) -> Result<VaultLock, String> {
        let f = private_options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("lock"))
            .map_err(io)?;
        fs4::FileExt::lock(&f).map_err(io)?;
        Ok(VaultLock(f))
    }

    fn wdir(&self, w: &str) -> Result<PathBuf, String> {
        check_id(w)?;
        Ok(self.dir.join(w))
    }

    fn draft_path(&self, draft: &str) -> Result<PathBuf, String> {
        check_id(draft)?;
        Ok(self.dir.join("drafts").join(format!("{draft}.rec")))
    }

    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let Some(key) = &self.key else {
            return Ok(plain.to_vec());
        };
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(io)?;
        let ct = XChaCha20Poly1305::new_from_slice(&key[..])
            .map_err(|_| io("seal failed"))?
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: AAD,
                },
            )
            .map_err(|_| io("seal failed"))?;
        Ok([nonce.as_slice(), &ct].concat())
    }

    fn open_record(&self, sealed: bool, payload: &[u8]) -> Result<Vec<u8>, String> {
        if !sealed {
            return Ok(payload.to_vec());
        }
        let key = self
            .key
            .as_ref()
            .ok_or_else(|| invalid("vault key missing"))?;
        if payload.len() < 24 {
            return Err(invalid("vault record is damaged"));
        }
        let (nonce, ct) = payload.split_at(24);
        let wrong_key = || invalid("the vault key does not open this record");
        let nonce = XNonce::try_from(nonce).map_err(|_| wrong_key())?;
        XChaCha20Poly1305::new_from_slice(&key[..])
            .map_err(|_| wrong_key())?
            .decrypt(&nonce, Payload { msg: ct, aad: AAD })
            .map_err(|_| wrong_key())
    }

    /// Frames records; `header` adds the header byte, which says whether this vault seals. Always the checked framing.
    fn frame(&self, records: &[Vec<u8>], header: bool) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        if header {
            out.push(CHECKED | u8::from(self.key.is_some()));
        }
        for r in records {
            out.extend(checked_record(&self.seal(r)?));
        }
        Ok(out)
    }

    fn read_recs(&self, path: &Path) -> Result<Option<Vec<Vec<u8>>>, String> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        let Some((&head, rest)) = bytes.split_first() else {
            return Ok(Some(Vec::new()));
        };
        scan_recs(rest, head & CHECKED != 0)
            .0
            .into_iter()
            .map(|p| self.open_record(head & 1 == 1, p))
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// Appends records with one write and one fsync, durable before return. The file keeps the sealing it was started
    /// with. A torn tail is cut off first (and the cut made durable), so the records are framed where the last complete
    /// one ended.
    fn append_recs(&self, path: &Path, records: &[Vec<u8>]) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let existing = fs::read(path).ok().filter(|b| !b.is_empty());
        let fresh = existing.is_none();
        let bytes = match &existing {
            None => self.frame(records, true)?,
            Some(b) => {
                if b[0] & 1 == 1 && self.key.is_none() {
                    return Err(invalid("vault key missing"));
                }
                let good = 1 + scan_recs(&b[1..], b[0] & CHECKED != 0).1;
                if good < b.len() {
                    let f = private_options().write(true).open(path).map_err(io)?;
                    f.set_len(good as u64).map_err(io)?;
                    f.sync_all().map_err(io)?;
                }
                if b[0] & CHECKED != 0 {
                    self.frame(records, false)?
                } else {
                    let mut o = Vec::new();
                    for r in records {
                        let sealed = self.seal(r)?;
                        o.extend((sealed.len() as u32).to_le_bytes());
                        o.extend(sealed);
                    }
                    o
                }
            }
        };
        let mut f = private_options()
            .create(true)
            .append(true)
            .open(path)
            .map_err(io)?;
        f.write_all(&bytes).map_err(io)?;
        f.sync_all().map_err(io)?;
        if fresh {
            sync_dir(path.parent().ok_or_else(|| io("no parent"))?)?;
        }
        Ok(())
    }

    fn sealed_none(&self, w: &str) -> Result<bool, String> {
        Ok(self.wdir(w)?.join("sealed.none").exists())
    }

    /// `drafts/P-ID.rec`. With a subject: recovery mode. With `None`: hashes and locators only (U12).
    pub fn put_draft(&mut self, plan: &Plan, subject: Option<&Subject>) -> Result<(), String> {
        if subject.is_some() && plan.recovery == RecoveryMode::None {
            return Err(invalid("a draft made with no recovery holds no subject"));
        }
        let mut recs = vec![serde_json::to_vec(plan).map_err(io)?];
        if let Some(s) = subject {
            recs.push(serde_json::to_vec(s).map_err(io)?);
        }
        let path = self.draft_path(&plan.draft)?;
        ensure_dir(&self.dir.join("drafts"))?;
        write_atomic(&path, &self.frame(&recs, true)?)
    }

    /// The draft as put, without moving it.
    pub fn draft(&self, draft: &str) -> Result<(Plan, Option<Subject>), String> {
        let recs = self
            .read_recs(&self.draft_path(draft)?)?
            .ok_or_else(|| "not_found: no such draft".to_string())?;
        let plan = serde_json::from_slice(recs.first().ok_or_else(|| invalid("draft is damaged"))?)
            .map_err(|_| invalid("draft is damaged"))?;
        let subject = recs
            .get(1)
            .map(|r| serde_json::from_slice(r).map_err(|_| invalid("draft is damaged")))
            .transpose()?;
        Ok((plan, subject))
    }

    /// Moves the draft into the directory of withholding `w` and returns it.
    pub fn take_draft(&mut self, draft: &str, w: &str) -> Result<(Plan, Option<Subject>), String> {
        let (plan, subject) = self.draft(draft)?;
        let wdir = self.wdir(w)?;
        ensure_dir(&wdir)?;
        if plan.recovery == RecoveryMode::None {
            self.seal_none(w)?;
        } else if let Some(s) = &subject {
            let rec = self.frame(&[serde_json::to_vec(s).map_err(io)?], true)?;
            write_atomic(&wdir.join("subject.rec"), &rec)?;
        }
        if !wdir.join("manifest.json").exists() {
            let recovery = match plan.recovery {
                RecoveryMode::None => RecoveryMode::None,
                _ if self.key.is_some() => RecoveryMode::VaultEncrypted,
                _ => RecoveryMode::Vault,
            };
            self.write_manifest(&Manifest {
                w: w.to_string(),
                draft: plan.draft.clone(),
                recovery,
                actions: plan.actions.clone(),
                plan: plan.clone(),
                mode: None,
                operation_id: None,
            })?;
        }
        let _ = fs::remove_file(self.draft_path(draft)?);
        sync_dir(&self.dir.join("drafts"))?;
        Ok((plan, subject))
    }

    /// Draft ids in the vault, sorted (for `list --drafts`).
    pub fn drafts(&self) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = match fs::read_dir(self.dir.join("drafts")) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .filter_map(|e| {
                    e.file_name()
                        .to_str()
                        .and_then(|n| n.strip_suffix(".rec"))
                        .map(String::from)
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        out.sort();
        Ok(out)
    }

    /// The subject text and clear markers of `w`, `None` under no recovery.
    pub fn subject(&self, w: &str) -> Result<Option<Subject>, String> {
        let Some(recs) = self.read_recs(&self.wdir(w)?.join("subject.rec"))? else {
            return Ok(None);
        };
        recs.first()
            .map(|r| serde_json::from_slice(r).map_err(|_| invalid("subject record is damaged")))
            .transpose()
    }

    /// `W-ID/originals.rec`, per action `n`. Durable before the matching `intent` journal line (§7.2).
    pub fn put_original(&mut self, w: &str, n: u32, original: &Original) -> Result<(), String> {
        self.put_originals(w, &[(n, original)])
    }

    /// Several originals with one write and one fsync.
    pub fn put_originals(&mut self, w: &str, items: &[(u32, &Original)]) -> Result<(), String> {
        if self.sealed_none(w)? {
            return Err(invalid("this withholding keeps no copy"));
        }
        let mut recs = Vec::with_capacity(items.len());
        for (n, original) in items {
            let mut rec = n.to_le_bytes().to_vec();
            match original {
                Original::Bytes(b) => {
                    rec.push(0);
                    rec.extend(b);
                }
                item => {
                    rec.push(1);
                    rec.extend(serde_json::to_vec(item).map_err(io)?);
                }
            }
            recs.push(rec);
        }
        let wdir = self.wdir(w)?;
        ensure_dir(&wdir)?;
        self.append_recs(&wdir.join("originals.rec"), &recs)
    }

    /// `None` when no original was kept for `n` (`--no-recovery`, or an action that was never applied).
    pub fn original(&self, w: &str, n: u32) -> Result<Option<Original>, String> {
        let Some(recs) = self.read_recs(&self.wdir(w)?.join("originals.rec"))? else {
            return Ok(None);
        };
        let Some(rec) = recs
            .iter()
            .rev()
            .find(|r| r.len() >= 5 && r[..4] == n.to_le_bytes())
        else {
            return Ok(None);
        };
        Ok(Some(match rec[4] {
            0 => Original::Bytes(rec[5..].to_vec()),
            _ => serde_json::from_slice(&rec[5..]).map_err(|_| invalid("original is damaged"))?,
        }))
    }

    /// Appends one `journal.jsonl` line of §7.2 (`intent`, `done`, `restore_intent`, `restored`, `not_restored`).
    pub fn journal(&mut self, w: &str, line: &serde_json::Value) -> Result<(), String> {
        let wdir = self.wdir(w)?;
        ensure_dir(&wdir)?;
        let path = wdir.join("journal.jsonl");
        let torn = fs::read(&path)
            .map(|b| !b.is_empty() && !b.ends_with(b"\n"))
            .unwrap_or(false);
        let mut f = private_options()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(io)?;
        let text = format!("{}{line}\n", if torn { "\n" } else { "" });
        f.write_all(text.as_bytes()).map_err(io)?;
        f.sync_all().map_err(io)
    }

    /// The journal lines that parse, in order; a torn last line is ignored.
    pub fn journal_lines(&self, w: &str) -> Result<Vec<Line>, String> {
        match fs::read_to_string(self.wdir(w)?.join("journal.jsonl")) {
            Ok(s) => Ok(s
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(io(e)),
        }
    }

    /// Several journal lines with one write and one fsync.
    pub(crate) fn journal_batch(&mut self, w: &str, lines: &[Line]) -> Result<(), String> {
        let wdir = self.wdir(w)?;
        ensure_dir(&wdir)?;
        let path = wdir.join("journal.jsonl");
        let torn = fs::read(&path)
            .map(|b| !b.is_empty() && !b.ends_with(b"\n"))
            .unwrap_or(false);
        let mut text = String::from(if torn { "\n" } else { "" });
        for l in lines {
            text += &format!("{}\n", serde_json::to_value(l).map_err(io)?);
        }
        let mut f = private_options()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(io)?;
        f.write_all(text.as_bytes()).map_err(io)?;
        f.sync_all().map_err(io)
    }

    /// Marks `w` as made with no recovery: no `subject.rec` and no `originals.rec` are written (U12).
    pub fn seal_none(&mut self, w: &str) -> Result<(), String> {
        let wdir = self.wdir(w)?;
        ensure_dir(&wdir)?;
        write_atomic(&wdir.join("sealed.none"), b"")
    }

    pub fn manifest(&self, w: &str) -> Result<Manifest, String> {
        let b = fs::read(self.wdir(w)?.join("manifest.json"))
            .map_err(|_| "not_found: no such withholding".to_string())?;
        serde_json::from_slice(&b).map_err(|_| invalid("manifest is damaged"))
    }

    pub fn write_manifest(&mut self, m: &Manifest) -> Result<(), String> {
        let wdir = self.wdir(&m.w)?;
        ensure_dir(&wdir)?;
        let b = serde_json::to_vec_pretty(m).map_err(io)?;
        write_atomic(&wdir.join("manifest.json"), &b)
    }

    /// Reads one record file's header without a key: does opening it need one?
    pub fn needs_key(&self, w: &str) -> bool {
        self.wdir(w)
            .ok()
            .and_then(|d| {
                let mut b = [0u8; 1];
                File::open(d.join("originals.rec"))
                    .ok()?
                    .read_exact(&mut b)
                    .ok()?;
                Some(b[0] & 1 == 1 && self.key.is_none())
            })
            .unwrap_or(false)
    }
}
