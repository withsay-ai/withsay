//! The append-only log, its single-writer lock and checkpoints (contract §3.1, §3.6).
use crate::LedgerError;
use crate::checkpoint::Checkpoint;
use crate::dsse::{STATEMENT_TYPE, open_unverified, receipt_hash, seal};
use crate::index::{Index, ReceiptRow};
use crate::keys::{PublicKey, Signer};
use crate::merkle::root;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use withsay_core::{
    ErratumAction, LedgerRef, PREDICATE_TYPE, Predicate, PredicateKind, ReceiptBody, Statement,
    Subject, Verdict, sha256_hex,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appended {
    pub index: u64,
    pub receipt: String,
    pub erratum_id: Option<String>,
}

/// "r_0142".
pub fn display_id(index: u64) -> String {
    format!("r_{index:04}")
}

fn io(e: std::io::Error) -> LedgerError {
    LedgerError::Io(e.to_string())
}

pub(crate) fn entries_path(dir: &Path) -> PathBuf {
    dir.join("log/entries.jsonl")
}

pub(crate) fn checkpoints_path(dir: &Path) -> PathBuf {
    dir.join("log/checkpoints.txt")
}

/// Reads `log/origin`: exactly one non-empty line.
pub(crate) fn read_origin(dir: &Path) -> Result<String, LedgerError> {
    let text = match fs::read_to_string(dir.join("log/origin")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LedgerError::NotInitialised);
        }
        Err(e) => return Err(io(e)),
    };
    match text.strip_suffix('\n') {
        Some(o) if !o.is_empty() && !o.contains(['\n', ' ']) => Ok(o.to_string()),
        _ => Err(LedgerError::Corrupt("log/origin is malformed".into())),
    }
}

pub struct Ledger {
    dir: PathBuf,
    origin: String,
    index: Index,
}

impl Ledger {
    /// Creates .withsay/{.gitignore,lock,log/origin,log/entries.jsonl,log/checkpoints.txt,journal/,sessions/}.
    /// Idempotent; never overwrites origin. Does not create config.toml or keys.
    pub fn init(withsay_dir: &Path) -> Result<(), LedgerError> {
        for d in ["log", "journal", "sessions"] {
            fs::create_dir_all(withsay_dir.join(d)).map_err(io)?;
        }
        let create_new = |rel: &str, content: String| -> Result<(), LedgerError> {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(withsay_dir.join(rel))
            {
                Ok(mut f) => f
                    .write_all(content.as_bytes())
                    .and_then(|_| f.sync_all())
                    .map_err(io),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(e) => Err(io(e)),
            }
        };
        create_new(".gitignore", "*\n".into())?;
        create_new("lock", String::new())?;
        create_new("log/entries.jsonl", String::new())?;
        create_new("log/checkpoints.txt", String::new())?;
        create_new(
            "log/origin",
            format!("withsay.local/{}\n", withsay_core::new_id().to_lowercase()),
        )
    }

    /// Read handle. Needs no key and no lock. Brings index.sqlite up to date.
    pub fn open(withsay_dir: &Path) -> Result<Ledger, LedgerError> {
        // Origin first: opening SQLite would create index.sqlite in a non-initialised dir.
        let origin = read_origin(withsay_dir)?;
        let mut index = Index::open(&withsay_dir.join("index.sqlite"))?;
        index.sync(&entries_path(withsay_dir))?;
        Ok(Ledger {
            dir: withsay_dir.to_path_buf(),
            origin,
            index,
        })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn size(&self) -> u64 {
        self.index.size().unwrap_or(0)
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    /// The verdict rows with these receipt hashes (frameworks.md §21.2 `receipt_get`). A hash that is unknown, or
    /// that of another kind of receipt, has no row.
    // shortcut: reads the whole log, newest line first; use an `Index` lookup by `receipt.hash` when there is one.
    pub fn verdicts_by_receipt(&self, hashes: &[String]) -> Result<Vec<ReceiptRow>, LedgerError> {
        let mut wanted: HashSet<&str> = hashes.iter().map(String::as_str).collect();
        let log = std::fs::read(entries_path(&self.dir)).map_err(io)?;
        let mut rows = Vec::new();
        for line in log.rsplit(|b| *b == b'\n') {
            if wanted.is_empty() {
                break;
            }
            let hash = receipt_hash(line);
            if !wanted.remove(hash.as_str()) {
                continue;
            }
            let claim = open_unverified(line).and_then(|st| st.predicate.claim);
            if let Some(claim) = claim
                && let Some(row) = self.index.claim(&claim.id)?
                && row.hash == hash
            {
                rows.push(row);
            }
        }
        Ok(rows)
    }

    /// How the last checkpoint stands against the entries held, without checking a signature (`verify` does that).
    /// `Ok(n)`: `n` entries follow the last checkpoint (0 when it covers all of them). `Err`: the log is shorter than
    /// the checkpoint says, or no readable checkpoint covers the entries: entries were taken out, or the checkpoints
    /// were damaged.
    pub fn coverage(&self) -> Result<u64, String> {
        let entries = self.size();
        let cps = fs::read(checkpoints_path(&self.dir))
            .map_err(|e| e.to_string())
            .and_then(|b| String::from_utf8(b).map_err(|_| "not UTF-8".to_string()))
            .and_then(|t| Checkpoint::parse_all(&t).map_err(|e| e.to_string()))
            .map_err(|e| format!("log/checkpoints.txt cannot be read: {e}"))?;
        match cps.last() {
            None if entries > 0 => Err(format!(
                "the log holds {entries} entries and no checkpoint covers any of them"
            )),
            None => Ok(0),
            Some((cp, _, _)) if cp.size > entries => Err(format!(
                "the last checkpoint covers {} entries and the log holds {entries}: entries are missing",
                cp.size
            )),
            Some((cp, _, _)) => Ok(entries - cp.size),
        }
    }

    /// Takes the exclusive lock, polling every 5 ms up to `wait`; then LedgerError::Locked.
    pub fn writer<'a>(
        &'a mut self,
        signer: &'a Signer,
        wait: Duration,
    ) -> Result<Writer<'a>, LedgerError> {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("lock"))
            .map_err(io)?;
        let deadline = Instant::now() + wait;
        loop {
            match fs4::FileExt::try_lock(&lock) {
                Ok(()) => break,
                Err(fs4::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(fs4::TryLockError::WouldBlock) => return Err(LedgerError::Locked),
                Err(fs4::TryLockError::Error(e)) => return Err(io(e)),
            }
        }
        // Another process may have appended since `open`.
        let log_path = entries_path(&self.dir);
        self.index.sync(&log_path)?;
        let head = self.index.head()?;
        let log = OpenOptions::new()
            .append(true)
            .open(&log_path)
            .map_err(io)?;
        if log.metadata().map_err(io)?.len() != head.log_bytes {
            return Err(LedgerError::Corrupt(
                "log/entries.jsonl ends with an incomplete line".into(),
            ));
        }
        Ok(Writer {
            ledger: self,
            signer,
            _lock: lock,
            log,
            size: head.size,
            last_hash: head.last_hash,
            errata_created: head.errata_created,
            log_bytes: head.log_bytes,
            unsynced: false,
        })
    }

    /// Drops and rebuilds claim, receipt, erratum, leaf, meta from entries.jsonl. Keeps occurrence and strike rows, except those of claims no longer in the log.
    pub fn rebuild_index(&mut self) -> Result<(), LedgerError> {
        self.index.rebuild(&entries_path(&self.dir))
    }
}

/// Holds the lock; released on drop. Head state is kept in memory so a failed
/// index update cannot make the next append reuse an index or previous hash.
pub struct Writer<'a> {
    ledger: &'a mut Ledger,
    signer: &'a Signer,
    _lock: File,
    log: File,
    size: u64,
    last_hash: Option<String>,
    errata_created: u64,
    log_bytes: u64,
    /// Appended since the last fsync. One fsync per batch (§5.6): before the checkpoint, and before the
    /// lock is released, so an entry is durable before any caller reports it recorded.
    unsynced: bool,
}

impl Drop for Writer<'_> {
    fn drop(&mut self) {
        // Runs before `_lock` is released. An error here leaves an entry that a power loss may drop;
        // the index notices a shorter log on the next open and rebuilds.
        let _ = self.sync();
    }
}

/// The protected claims (frameworks.md §21.2) whose newest receipt decided nothing, as far as the log was read.
#[derive(Default)]
pub struct Unresolved {
    lines: usize,
    /// (operation, claim hash) → when the claim was first left undecided.
    open: BTreeMap<(String, String), String>,
}

impl Ledger {
    /// Reads the entries appended since `seen` was last used: how many operations hold an undecided claim, and
    /// since when the oldest one has.
    // shortcut: reads the whole file to find the new lines; keep a byte offset when that costs too much.
    pub fn unresolved(
        &self,
        seen: &mut Unresolved,
    ) -> Result<(usize, Option<String>), LedgerError> {
        let log = std::fs::read(entries_path(&self.dir)).map_err(io)?;
        // Only whole lines: a torn last line is read again once it is finished.
        let lines = || {
            log.split_inclusive(|b| *b == b'\n')
                .filter(|l| l.ends_with(b"\n"))
        };
        if lines().count() < seen.lines {
            *seen = Unresolved::default(); // the log was replaced
        }
        for line in lines().skip(seen.lines) {
            seen.lines += 1;
            let Some(p) = open_unverified(&line[..line.len() - 1]).map(|s| s.predicate) else {
                continue;
            };
            let (Some(claim), Some(probe), Some(verdict)) = (p.claim, p.probe, p.verdict) else {
                continue;
            };
            // An acknowledgement is UNVERIFIABLE by construction: it says nothing about the claim.
            let Some(operation) = probe.observed["operation"].as_str() else {
                continue;
            };
            if probe.observed["rule"] == "delivery_acked" {
                continue;
            }
            let key = (operation.to_string(), claim.text_sha256);
            match verdict {
                Verdict::Unverifiable | Verdict::Stale => {
                    seen.open.entry(key).or_insert(probe.started);
                }
                Verdict::Verified | Verdict::Contradicted => {
                    seen.open.remove(&key);
                }
            }
        }
        let operations: HashSet<&String> = seen.open.keys().map(|(o, _)| o).collect();
        Ok((operations.len(), seen.open.values().min().cloned()))
    }
}

impl Writer<'_> {
    /// The receipts whose observation names `operation` (frameworks.md §21.2), oldest first: index, hash and body.
    // shortcut: decodes the whole log; give the index an `operation` column when that costs too much.
    pub fn of_operation(
        &self,
        operation: &str,
    ) -> Result<Vec<(u64, String, Predicate)>, LedgerError> {
        let log = std::fs::read(entries_path(&self.ledger.dir)).map_err(io)?;
        Ok(log
            .split(|b| *b == b'\n')
            .filter_map(|line| {
                let p = open_unverified(line)?.predicate;
                let named = p.probe.as_ref()?.observed.get("operation")?;
                (named == operation).then(|| (p.ledger.index, receipt_hash(line), p))
            })
            .collect())
    }

    /// fsyncs the log if anything was appended since the last sync.
    pub fn sync(&mut self) -> Result<(), LedgerError> {
        if self.unsynced {
            self.log.sync_data().map_err(io)?;
            self.unsynced = false;
        }
        Ok(())
    }

    pub fn append(&mut self, body: &ReceiptBody) -> Result<Appended, LedgerError> {
        let key_id = self.signer.public().key_id();
        let mut p = Predicate {
            kind: PredicateKind::Verdict,
            claim: None,
            probe: None,
            verdict: None,
            reason: None,
            erratum: None,
            action: None,
            new_key: None,
            key_id,
            prev_receipt: self.last_hash.clone(),
            ledger: LedgerRef {
                origin: self.ledger.origin.clone(),
                index: self.size,
            },
        };
        let mut erratum_id = None;
        let subject = match body {
            ReceiptBody::Verdict {
                claim,
                probe,
                verdict,
                reason,
            } => {
                p.claim = Some(claim.clone());
                p.probe = probe.clone();
                p.verdict = Some(*verdict);
                p.reason = Some(reason.clone());
                subject(format!("claim:{}", claim.id), &claim.text_sha256)
            }
            ReceiptBody::Erratum {
                claim_id,
                text_sha256,
                action,
                erratum,
                reason,
            } => {
                let mut e = erratum.clone();
                if *action == ErratumAction::Create {
                    e.erratum_id = format!("E-{:04}", self.errata_created + 1);
                }
                erratum_id = Some(e.erratum_id.clone());
                p.kind = PredicateKind::Erratum;
                p.erratum = Some(e);
                p.action = Some(*action);
                p.reason = Some(reason.clone());
                subject(format!("claim:{claim_id}"), text_sha256)
            }
            ReceiptBody::KeyRotation { new_key } => {
                let k = PublicKey::parse_line(new_key)?;
                p.kind = PredicateKind::KeyRotation;
                p.new_key = Some(k.to_line());
                subject(format!("key:{}", k.key_id()), &sha256_hex(&k.0))
            }
        };
        let st = Statement {
            type_: STATEMENT_TYPE.into(),
            subject: vec![subject],
            predicate_type: PREDICATE_TYPE.into(),
            predicate: p,
        };
        let payload = serde_json::to_vec(&st).map_err(|e| LedgerError::Io(e.to_string()))?;
        let entry = seal(&payload, self.signer);
        let mut line = entry.clone();
        line.push(b'\n');
        self.log.write_all(&line).map_err(io)?;
        self.unsynced = true;

        let index = self.size;
        let receipt = receipt_hash(&entry);
        let log_path = entries_path(&self.ledger.dir);
        if let Err(e) = self
            .ledger
            .index
            .record(self.log_bytes, &entry, index, &log_path)
        {
            eprintln!("withsay: index update failed (rebuilt on next open): {e}");
        }
        self.size += 1;
        self.log_bytes += line.len() as u64;
        self.last_hash = Some(receipt.clone());
        if matches!(
            body,
            ReceiptBody::Erratum {
                action: ErratumAction::Create,
                ..
            }
        ) {
            self.errata_created += 1;
        }
        Ok(Appended {
            index,
            receipt,
            erratum_id,
        })
    }

    /// Signs and appends a checkpoint for the current size. No-op if nothing was appended since the last one.
    pub fn checkpoint(&mut self, config_sha256: &str) -> Result<(), LedgerError> {
        if config_sha256.len() != 64
            || !config_sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(LedgerError::Corrupt(format!(
                "config hash {config_sha256:?} is not 64 lower-case hex"
            )));
        }
        let path = checkpoints_path(&self.ledger.dir);
        let text = fs::read_to_string(&path).map_err(io)?;
        let last = Checkpoint::parse_all(&text)?.last().map_or(0, |c| c.0.size);
        if self.size <= last {
            return Ok(());
        }
        // A checkpoint must never cover entries that are not yet durable, including an earlier
        // writer's whose fsync in Drop failed unseen.
        self.log.sync_data().map_err(io)?;
        self.unsynced = false;
        // shortcut: reads every leaf and parses all checkpoints (~12 ms at 100k leaves / 10k checkpoints, release); cache subtree roots if ledgers grow past that.
        let mut leaves = self.ledger.index.leaves()?;
        if leaves.len() as u64 != self.size {
            self.ledger.index.sync(&entries_path(&self.ledger.dir))?;
            leaves = self.ledger.index.leaves()?;
            if leaves.len() as u64 != self.size {
                return Err(LedgerError::Index(
                    "leaf count does not match the log".into(),
                ));
            }
        }
        let record = Checkpoint {
            origin: self.ledger.origin.clone(),
            size: self.size,
            root: root(&leaves),
            config_sha256: config_sha256.into(),
        }
        .sign(self.signer);
        let mut f = OpenOptions::new().append(true).open(&path).map_err(io)?;
        f.write_all(record.as_bytes())
            .and_then(|_| f.sync_data())
            .map_err(io)
    }

    pub fn index(&self) -> &Index {
        &self.ledger.index
    }
}

fn subject(name: String, sha256: &str) -> Subject {
    Subject {
        name,
        digest: BTreeMap::from([("sha256".to_string(), sha256.to_string())]),
    }
}
