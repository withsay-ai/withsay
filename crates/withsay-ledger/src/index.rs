//! `index.sqlite` (contract §3.7, D3): all DDL and SQL of the product live here.
use crate::LedgerError;
use crate::dsse::{open_unverified, receipt_hash};
use crate::merkle::{Hash, leaf_hash};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use withsay_core::{
    ArtifactKind, Claim, ClaimType, Erratum, ErratumAction, Occurrence, PredicateKind, Stage,
    StrikeState, Verdict,
};

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS claim (
  id TEXT PRIMARY KEY, type TEXT NOT NULL, text_sha256 TEXT NOT NULL,
  state TEXT NOT NULL, session TEXT, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS occurrence (
  id INTEGER PRIMARY KEY, claim_id TEXT NOT NULL REFERENCES claim(id),
  artifact_kind TEXT NOT NULL,
  locator TEXT NOT NULL,
  byte_start INTEGER, byte_end INTEGER,
  similarity REAL NOT NULL, stage TEXT NOT NULL,
  first_seen TEXT NOT NULL,
  derived_from INTEGER REFERENCES occurrence(id)
);
CREATE INDEX IF NOT EXISTS occurrence_claim ON occurrence(claim_id);
CREATE TABLE IF NOT EXISTS receipt (
  idx INTEGER PRIMARY KEY, hash TEXT NOT NULL UNIQUE, kind TEXT NOT NULL,
  claim_id TEXT, verdict TEXT, reason TEXT, probe_kind TEXT, observed TEXT,
  claim_json TEXT, erratum_id TEXT, action TEXT, created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS receipt_claim ON receipt(claim_id);
CREATE TABLE IF NOT EXISTS erratum (
  id TEXT PRIMARY KEY, claim_id TEXT NOT NULL, receipt TEXT NOT NULL,
  status TEXT NOT NULL, json TEXT NOT NULL, updated_idx INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS strike (
  id INTEGER PRIMARY KEY, erratum_id TEXT NOT NULL, occurrence_id INTEGER NOT NULL REFERENCES occurrence(id),
  state TEXT NOT NULL, updated_at TEXT NOT NULL, UNIQUE(erratum_id, occurrence_id)
);
CREATE TABLE IF NOT EXISTS withheld_marker (
  id TEXT NOT NULL, marker INTEGER NOT NULL, words INTEGER NOT NULL, chars INTEGER NOT NULL, h TEXT NOT NULL,
  PRIMARY KEY (id, marker)
);
CREATE TABLE IF NOT EXISTS withheld_tag (id TEXT NOT NULL, h TEXT NOT NULL, PRIMARY KEY (id, h));
CREATE TABLE IF NOT EXISTS leaf (idx INTEGER PRIMARY KEY, hash BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT OR IGNORE INTO meta VALUES ('schema', '1');
";

/// Apart from `SCHEMA` so that an older table can be dropped and made again in one transaction.
const WITHHOLDING: &str = "
CREATE TABLE IF NOT EXISTS withholding (
  id TEXT PRIMARY KEY, draft TEXT NOT NULL, label TEXT NOT NULL, scope TEXT NOT NULL, recovery TEXT NOT NULL,
  declared_idx INTEGER NOT NULL, declared_at TEXT NOT NULL, active INTEGER NOT NULL,
  sightings INTEGER NOT NULL DEFAULT 0, last_verify TEXT, last_verify_at TEXT, scope_h TEXT
);
";

/// Fallback `created_at` for the very first receipt when it has no probe: the append time is
/// not in the log, so a wall-clock value would not survive a rebuild.
const EPOCH: &str = "1970-01-01T00:00:00Z";

#[derive(Debug, Clone, PartialEq)]
pub struct ReceiptRow {
    pub index: u64,
    pub hash: String,
    pub kind: PredicateKind,
    pub claim: Option<Claim>,
    pub verdict: Option<Verdict>,
    pub reason: Option<String>,
    pub probe_kind: Option<String>,
    pub observed: Option<serde_json::Value>,
    pub erratum_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErratumRow {
    pub erratum: Erratum,
    pub excerpt: String,
    pub reason: String,
    pub date: String,
    pub receipt_index: u64,
}

/// One withholding as the index derived it from its receipts (U6).
#[derive(Debug, Clone, PartialEq)]
pub struct WithholdingRow {
    pub id: String,
    pub draft: String,
    pub label: String,
    pub scope: String,
    pub recovery: String,
    pub declared_idx: u64,
    pub declared_at: String,
    /// Declared and not yet released or fully restored: the guard matches its markers.
    pub active: bool,
    pub sightings: u32,
    /// `found`, `not_observed` or `incomplete`, from the newest verify.
    pub last_verify: Option<String>,
}

/// One marker of a withholding: its salted hash and word count, never its text.
#[derive(Debug, Clone, PartialEq)]
pub struct WithheldMarkerRow {
    pub id: String,
    pub marker: u32,
    pub words: u32,
    pub chars: u32,
    pub h: String,
}

const WCOLS: &str = "SELECT id, draft, label, scope, recovery, declared_idx, declared_at, active, sightings, last_verify FROM withholding";

fn withholding_row(r: &Row) -> rusqlite::Result<WithholdingRow> {
    Ok(WithholdingRow {
        id: r.get(0)?,
        draft: r.get(1)?,
        label: r.get(2)?,
        scope: r.get(3)?,
        recovery: r.get(4)?,
        declared_idx: r.get(5)?,
        declared_at: r.get(6)?,
        active: r.get::<_, i64>(7)? != 0,
        sightings: r.get(8)?,
        last_verify: r.get(9)?,
    })
}

fn marker_row(r: &Row) -> rusqlite::Result<WithheldMarkerRow> {
    Ok(WithheldMarkerRow {
        id: r.get(0)?,
        marker: r.get(1)?,
        words: r.get(2)?,
        chars: r.get(3)?,
        h: r.get(4)?,
    })
}

pub struct Index {
    conn: Connection,
}

impl From<rusqlite::Error> for LedgerError {
    fn from(e: rusqlite::Error) -> Self {
        LedgerError::Index(e.to_string())
    }
}

fn io(e: std::io::Error) -> LedgerError {
    LedgerError::Io(e.to_string())
}

/// serde name of a unit enum variant, e.g. `Verdict::Contradicted` → "CONTRADICTED".
fn name<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn parse<T: DeserializeOwned>(s: &str) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(s.into())).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    })
}

fn json<T: DeserializeOwned>(s: Option<String>) -> rusqlite::Result<Option<T>> {
    s.map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
        })
}

const RCOLS: &str = "r.idx, r.hash, r.kind, r.claim_json, r.verdict, r.reason, r.probe_kind, r.observed, r.erratum_id, r.created_at";

fn receipt_row(r: &Row) -> rusqlite::Result<ReceiptRow> {
    Ok(ReceiptRow {
        index: r.get(0)?,
        hash: r.get(1)?,
        kind: parse(&r.get::<_, String>(2)?)?,
        claim: json(r.get(3)?)?,
        verdict: r
            .get::<_, Option<String>>(4)?
            .map(|v| parse(&v))
            .transpose()?,
        reason: r.get(5)?,
        probe_kind: r.get(6)?,
        observed: json(r.get(7)?)?,
        erratum_id: r.get(8)?,
        created_at: r.get(9)?,
    })
}

const ECOLS: &str = "SELECT e.json, r.claim_json, r.reason, r.created_at, r.idx FROM erratum e JOIN receipt r ON r.hash = e.receipt";

fn erratum_row(r: &Row) -> rusqlite::Result<ErratumRow> {
    let claim: Option<Claim> = json(r.get(1)?)?;
    let created: String = r.get(3)?;
    Ok(ErratumRow {
        erratum: json(r.get(0)?)?.expect("json is NOT NULL"),
        excerpt: claim.map(|c| c.excerpt).unwrap_or_default(),
        reason: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        date: created.get(..10).unwrap_or(&created).to_string(),
        receipt_index: r.get(4)?,
    })
}

/// Index one log entry. Unparseable entries still get a leaf so roots stay right.
fn ingest(c: &Connection, idx: u64, entry: &[u8]) -> rusqlite::Result<()> {
    let hash = receipt_hash(entry);
    c.execute(
        "INSERT INTO leaf (idx, hash) VALUES (?1, ?2)",
        (idx, &leaf_hash(entry)[..]),
    )?;
    set_meta(c, "last_hash", &hash)?;
    let Some(st) = open_unverified(entry) else {
        return Ok(());
    };
    let p = st.predicate;
    let prev: Option<String> = c
        .query_row(
            "SELECT created_at FROM receipt ORDER BY idx DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let created = p
        .probe
        .as_ref()
        .map(|x| x.started.clone())
        .or(prev)
        .unwrap_or_else(|| EPOCH.into());
    let claim_id = p
        .claim
        .as_ref()
        .map(|c| c.id.clone())
        .or_else(|| p.erratum.as_ref().map(|e| e.claim_id.clone()));
    c.execute(
        "INSERT INTO receipt VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        rusqlite::params![
            idx,
            hash,
            name(&p.kind),
            claim_id,
            p.verdict.map(|v| name(&v)),
            p.reason,
            p.probe.as_ref().map(|x| x.kind.clone()),
            p.probe.as_ref().map(|x| x.observed.to_string()),
            p.claim
                .as_ref()
                .map(|c| serde_json::to_string(c).unwrap_or_default()),
            p.erratum.as_ref().map(|e| e.erratum_id.clone()),
            p.action.map(|a| name(&a)),
            created,
        ],
    )?;
    if let (PredicateKind::Verdict, Some(cl)) = (p.kind, &p.claim) {
        c.execute(
            "INSERT INTO claim VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(id) DO UPDATE SET state = excluded.state",
            (&cl.id, cl.claim_type.as_str(), &cl.text_sha256, name(&cl.state), &cl.source.session, &created),
        )?;
    }
    if let Some(probe) = &p.probe {
        withholding_rows(c, idx, probe, &created)?;
    }
    if let (PredicateKind::Erratum, Some(e)) = (p.kind, &p.erratum) {
        c.execute(
            "INSERT OR REPLACE INTO erratum VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (
                &e.erratum_id,
                &e.claim_id,
                &e.receipt,
                name(&e.status),
                serde_json::to_string(e).unwrap_or_default(),
                idx,
            ),
        )?;
        if p.action == Some(ErratumAction::Create) {
            c.execute(
                "INSERT INTO meta VALUES ('errata_created', '1')
                 ON CONFLICT(key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
                [],
            )?;
        }
    }
    Ok(())
}

/// The probe kind of a withholding receipt (unlearn.md §6) and of a revocation receipt (a verify carries its `ref`).
const WITHHOLDING_KIND: &str = "subject.withholding";
const REVOCATION_KIND: &str = "source.revocation";

/// Severity of a verify's status, so the receipts of one request fold into the worst.
fn verify_rank(s: &str) -> u8 {
    match s {
        "found" => 2,
        "incomplete" => 1,
        _ => 0,
    }
}

/// U6: the registry of withholdings is derived from receipts, in the same transaction that stores them. A withholding
/// is active from its `declared` receipt until a `released` receipt or a restore receipt with `remaining: 0`.
fn withholding_rows(
    c: &Connection,
    idx: u64,
    probe: &withsay_core::ProbeRecord,
    created: &str,
) -> rusqlite::Result<()> {
    let id = probe
        .inputs
        .pointer("/withholding/id")
        .and_then(|v| v.as_str());
    match (probe.kind.as_str(), id) {
        (WITHHOLDING_KIND, Some(id)) => {
            let rule = probe
                .observed
                .get("rule")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let s = |p: &str| {
                probe
                    .inputs
                    .pointer(p)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            match rule {
                "declared" => {
                    c.execute(
                        "INSERT OR IGNORE INTO withholding
                         (id, draft, label, scope, recovery, declared_idx, declared_at, active, scope_h)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8)",
                        (
                            id,
                            s("/withholding/draft"),
                            s("/withholding/subject/id"),
                            s("/withholding/scope"),
                            s("/withholding/recovery"),
                            idx,
                            created,
                            probe
                                .inputs
                                .pointer("/withholding/scope_h")
                                .and_then(|v| v.as_str()),
                        ),
                    )?;
                    let markers = probe.inputs.pointer("/withholding/markers");
                    for (i, m) in markers
                        .and_then(|m| m.as_array())
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        let n = |k: &str| m.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
                        c.execute(
                            "INSERT OR IGNORE INTO withheld_marker VALUES (?1, ?2, ?3, ?4, ?5)",
                            (
                                id,
                                i as i64,
                                n("words"),
                                n("chars"),
                                m.get("h").and_then(|v| v.as_str()).unwrap_or(""),
                            ),
                        )?;
                    }
                    let tags = probe.inputs.pointer("/withholding/tags");
                    for h in tags
                        .and_then(|t| t.as_array())
                        .into_iter()
                        .flatten()
                        .filter_map(|h| h.as_str())
                    {
                        c.execute(
                            "INSERT OR IGNORE INTO withheld_tag VALUES (?1, ?2)",
                            (id, h),
                        )?;
                    }
                    set_guard_generation(c, idx)?;
                }
                "found_in_output" => {
                    c.execute(
                        "UPDATE withholding SET sightings = sightings + 1 WHERE id = ?1",
                        [id],
                    )?;
                }
                "released" => {
                    c.execute("UPDATE withholding SET active = 0 WHERE id = ?1", [id])?;
                    set_guard_generation(c, idx)?;
                }
                "restored_identical"
                | "restored_span"
                | "restored_reported"
                | "restored_new_id"
                | "not_restored"
                | "restored_reconciled"
                | "restore_declared"
                    if probe.observed.get("remaining").and_then(|v| v.as_u64()) == Some(0) =>
                {
                    c.execute("UPDATE withholding SET active = 0 WHERE id = ?1", [id])?;
                    set_guard_generation(c, idx)?;
                }
                _ => {}
            }
        }
        (REVOCATION_KIND, _) => {
            let Some(w) = probe
                .inputs
                .pointer("/withdrawal/ref")
                .and_then(|v| v.as_str())
            else {
                return Ok(());
            };
            let rule = probe
                .observed
                .get("rule")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let status = match rule {
                "leak_tagged" | "leak_marker" => "found",
                "not_observed" | "control_found" => "not_observed",
                _ => "incomplete",
            };
            // A control receipt says nothing about the withdrawn source; one clock reading names the request.
            if rule.starts_with("control_") {
                return Ok(());
            }
            let unobserved = probe
                .observed
                .get("unobserved")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty());
            let status = if status == "not_observed" && unobserved {
                "incomplete"
            } else {
                status
            };
            let prev: Option<(Option<String>, Option<String>)> = c
                .query_row(
                    "SELECT last_verify, last_verify_at FROM withholding WHERE id = ?1",
                    [w],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((last, at)) = prev else {
                return Ok(());
            };
            let same = at.as_deref() == Some(probe.started.as_str());
            let keep = same
                && last
                    .as_deref()
                    .is_some_and(|l| verify_rank(l) > verify_rank(status));
            if !keep {
                c.execute(
                    "UPDATE withholding SET last_verify = ?2, last_verify_at = ?3 WHERE id = ?1",
                    (w, status, &probe.started),
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn set_meta(c: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    c.execute("INSERT OR REPLACE INTO meta VALUES (?1, ?2)", (key, value))?;
    Ok(())
}

fn get_meta(c: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

/// §20.1: the ledger index, plus one, of the newest receipt that changed which withholdings are active.
fn set_guard_generation(c: &Connection, idx: u64) -> rusqlite::Result<()> {
    set_meta(c, "guard_generation", &(idx + 1).to_string())
}

fn size_of(c: &Connection) -> rusqlite::Result<u64> {
    c.query_row("SELECT COALESCE(MAX(idx) + 1, 0) FROM leaf", [], |r| {
        r.get(0)
    })
}

/// What a writer needs, read once under the lock.
pub(crate) struct Head {
    pub size: u64,
    pub last_hash: Option<String>,
    pub errata_created: u64,
    pub log_bytes: u64,
}

impl Index {
    pub(crate) fn open(path: &Path) -> Result<Index, LedgerError> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(WITHHOLDING)?;
        // Schema 2 added `withheld_tag`, schema 3 adds `withholding.scope_h`, both derived from receipts an older
        // index has already read: drop that table and forget the log position, so that the next `sync` rebuilds. One
        // transaction, and asked again inside it: the number never moves without the rest.
        if get_meta(&conn, "schema")?.as_deref() != Some("3") {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if get_meta(&tx, "schema")?.as_deref() != Some("3") {
                tx.execute_batch("DROP TABLE withholding")?;
                tx.execute_batch(WITHHOLDING)?;
                tx.execute_batch(
                    "DELETE FROM meta WHERE key = 'log_bytes';
                     UPDATE meta SET value = '3' WHERE key = 'schema';",
                )?;
            }
            tx.commit()?;
        }
        Ok(Index { conn })
    }

    pub(crate) fn head(&self) -> Result<Head, LedgerError> {
        let num = |k: &str| -> Result<u64, LedgerError> {
            Ok(get_meta(&self.conn, k)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0))
        };
        Ok(Head {
            size: size_of(&self.conn)?,
            last_hash: get_meta(&self.conn, "last_hash")?,
            errata_created: num("errata_created")?,
            log_bytes: num("log_bytes")?,
        })
    }

    pub(crate) fn leaves(&self) -> Result<Vec<Hash>, LedgerError> {
        let mut st = self.conn.prepare("SELECT hash FROM leaf ORDER BY idx")?;
        let rows = st.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        rows.map(|h| {
            h?.try_into()
                .map_err(|_| LedgerError::Index("leaf hash is not 32 bytes".into()))
        })
        .collect()
    }

    /// Brings the index up to the log: indexes the missing tail, or rebuilds when the
    /// recorded length does not fit the file. Only complete lines are indexed.
    pub(crate) fn sync(&mut self, log: &Path) -> Result<(), LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut f = std::fs::File::open(log).map_err(io)?;
        let len = f.metadata().map_err(io)?.len();
        let done: Option<u64> = get_meta(&tx, "log_bytes")?.and_then(|v| v.parse().ok());
        let mut at_line_start = |b: u64| -> Result<bool, LedgerError> {
            if b == 0 {
                return Ok(true);
            }
            let mut byte = [0u8];
            f.seek(SeekFrom::Start(b - 1)).map_err(io)?;
            f.read_exact(&mut byte).map_err(io)?;
            Ok(byte[0] == b'\n')
        };
        let mut rebuilt = false;
        let start = match done {
            Some(b) if b == len => return Ok(tx.commit()?),
            Some(b) if b < len && at_line_start(b)? => b,
            _ => {
                rebuilt = true;
                tx.execute_batch(
                    // occurrence rows reference claim ids that are re-inserted below (FKs are on in bundled SQLite).
                    "PRAGMA defer_foreign_keys = ON;
                     DELETE FROM claim; DELETE FROM receipt; DELETE FROM erratum; DELETE FROM leaf;
                     DELETE FROM withholding; DELETE FROM withheld_marker; DELETE FROM withheld_tag;
                     DELETE FROM meta WHERE key <> 'schema';",
                )?;
                0
            }
        };
        let mut tail = Vec::new();
        f.seek(SeekFrom::Start(start)).map_err(io)?;
        f.read_to_end(&mut tail).map_err(io)?;
        let complete = tail.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
        let lines = tail[..complete].split_inclusive(|&b| b == b'\n');
        for (idx, line) in (size_of(&tx)?..).zip(lines) {
            ingest(&tx, idx, &line[..line.len() - 1])?;
        }
        if rebuilt {
            // A log cut short (crash before fsync) loses claims; their derived rows go with them.
            tx.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS lost AS SELECT id FROM occurrence WHERE 0;
                 DELETE FROM lost;
                 INSERT INTO lost SELECT id FROM occurrence WHERE claim_id NOT IN (SELECT id FROM claim);
                 DELETE FROM strike WHERE occurrence_id IN (SELECT id FROM lost);
                 UPDATE occurrence SET derived_from = NULL WHERE derived_from IN (SELECT id FROM lost);
                 DELETE FROM occurrence WHERE id IN (SELECT id FROM lost);",
            )?;
        }
        set_meta(&tx, "log_bytes", &(start + complete as u64).to_string())?;
        Ok(tx.commit()?)
    }

    pub(crate) fn rebuild(&mut self, log: &Path) -> Result<(), LedgerError> {
        self.conn
            .execute("DELETE FROM meta WHERE key = 'log_bytes'", [])?;
        self.sync(log)
    }

    /// Indexes the line the writer just appended at `offset`; falls back to `sync`
    /// when a lock-free reader got there first or the index lags.
    pub(crate) fn record(
        &mut self,
        offset: u64,
        entry: &[u8],
        idx: u64,
        log: &Path,
    ) -> Result<(), LedgerError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done: Option<u64> = get_meta(&tx, "log_bytes")?.and_then(|v| v.parse().ok());
        if done == Some(offset) && size_of(&tx)? == idx {
            ingest(&tx, idx, entry)?;
            set_meta(
                &tx,
                "log_bytes",
                &(offset + entry.len() as u64 + 1).to_string(),
            )?;
            return Ok(tx.commit()?);
        }
        drop(tx);
        self.sync(log)
    }

    pub(crate) fn size(&self) -> Result<u64, LedgerError> {
        Ok(size_of(&self.conn)?)
    }

    /// Exact id or a unique prefix of ≥ 8 characters. Latest verdict receipt of that claim.
    pub fn claim(&self, id_or_prefix: &str) -> Result<Option<ReceiptRow>, LedgerError> {
        let mut ids: Vec<String> = self
            .conn
            .prepare("SELECT id FROM claim WHERE id = ?1 OR (length(?1) >= 8 AND substr(id, 1, length(?1)) = ?1) LIMIT 2")?
            .query_map([id_or_prefix], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if let Some(i) = ids.iter().position(|i| i == id_or_prefix) {
            ids = vec![ids.swap_remove(i)];
        }
        match ids.as_slice() {
            [] => Ok(None),
            [id] => Ok(self
                .conn
                .query_row(
                    &format!("SELECT {RCOLS} FROM receipt r WHERE r.claim_id = ?1 AND r.kind = 'verdict' ORDER BY r.idx DESC LIMIT 1"),
                    [id],
                    receipt_row,
                )
                .optional()?),
            _ => Err(LedgerError::Index(format!("claim id prefix {id_or_prefix} is ambiguous"))),
        }
    }

    pub fn last_session(&self) -> Result<Option<String>, LedgerError> {
        Ok(self
            .conn
            .query_row(
                "SELECT c.session FROM receipt r JOIN claim c ON c.id = r.claim_id
                 WHERE r.kind = 'verdict' AND c.session IS NOT NULL ORDER BY r.idx DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Latest verdict receipt per claim of that session (None = claims with no session), in index order.
    pub fn session_claims(&self, session: Option<&str>) -> Result<Vec<ReceiptRow>, LedgerError> {
        let sql = format!(
            "SELECT {RCOLS} FROM receipt r JOIN claim c ON c.id = r.claim_id
             WHERE r.kind = 'verdict' AND c.session IS ?1
               AND r.idx = (SELECT MAX(idx) FROM receipt WHERE claim_id = r.claim_id AND kind = 'verdict')
             ORDER BY r.idx"
        );
        let rows = self
            .conn
            .prepare(&sql)?
            .query_map([session], receipt_row)?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// True if this session already has a CONTRADICTED receipt for the same (type, text_sha256).
    pub fn already_contradicted(
        &self,
        session: &str,
        claim_type: ClaimType,
        text_sha256: &str,
    ) -> Result<bool, LedgerError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM receipt r JOIN claim c ON c.id = r.claim_id
                 WHERE c.session = ?1 AND c.type = ?2 AND c.text_sha256 = ?3
                   AND r.kind = 'verdict' AND r.verdict = 'CONTRADICTED' LIMIT 1",
                (session, claim_type.as_str(), text_sha256),
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// True if a claim with no session already has a CONTRADICTED receipt for the same (type, text_sha256).
    pub fn already_contradicted_unsessioned(
        &self,
        claim_type: ClaimType,
        text_sha256: &str,
    ) -> Result<bool, LedgerError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM receipt r JOIN claim c ON c.id = r.claim_id
                 WHERE c.session IS NULL AND c.type = ?1 AND c.text_sha256 = ?2
                   AND r.kind = 'verdict' AND r.verdict = 'CONTRADICTED' LIMIT 1",
                (claim_type.as_str(), text_sha256),
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn erratum(&self, erratum_id: &str) -> Result<Option<ErratumRow>, LedgerError> {
        Ok(self
            .conn
            .query_row(
                &format!("{ECOLS} WHERE e.id = ?1"),
                [erratum_id],
                erratum_row,
            )
            .optional()?)
    }

    pub fn erratum_for_claim(&self, claim_id: &str) -> Result<Option<ErratumRow>, LedgerError> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "{ECOLS} WHERE e.claim_id = ?1 ORDER BY r.idx DESC, e.updated_idx DESC LIMIT 1"
                ),
                [claim_id],
                erratum_row,
            )
            .optional()?)
    }

    /// Newest active erratum whose claim has this type and text hash.
    pub fn active_erratum_for_text(
        &self,
        claim_type: ClaimType,
        text_sha256: &str,
        session: Option<&str>,
    ) -> Result<Option<ErratumRow>, LedgerError> {
        // The same text may be active in several sessions: the caller's own session wins (None
        // matches claims without one), then the newest.
        Ok(self
            .conn
            .query_row(
                &format!(
                    "{ECOLS} JOIN claim c ON c.id = e.claim_id
                     WHERE e.status = 'active' AND c.type = ?1 AND c.text_sha256 = ?2
                     ORDER BY (c.session IS ?3) DESC, r.idx DESC, e.updated_idx DESC LIMIT 1"
                ),
                (claim_type.as_str(), text_sha256, session),
                erratum_row,
            )
            .optional()?)
    }

    /// Status active, newest first.
    pub fn active_errata(&self) -> Result<Vec<ErratumRow>, LedgerError> {
        let rows = self
            .conn
            .prepare(&format!(
                "{ECOLS} WHERE e.status = 'active' ORDER BY r.idx DESC, e.updated_idx DESC"
            ))?
            .query_map([], erratum_row)?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    // [v0.3]

    /// Upsert keyed on (artifact_kind, locator, byte_start, byte_end): existing rows keep their id;
    /// rows no longer found are deleted unless a strike row references them.
    pub fn put_occurrences(
        &self,
        claim_id: &str,
        occs: &[Occurrence],
    ) -> Result<Vec<Occurrence>, LedgerError> {
        let tx = self.conn.unchecked_transaction()?;
        let mut out = Vec::with_capacity(occs.len());
        for o in occs {
            let key = (
                claim_id,
                name(&o.artifact_kind),
                &o.locator,
                o.byte_start,
                o.byte_end,
            );
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT id FROM occurrence WHERE claim_id = ?1 AND artifact_kind = ?2 AND locator = ?3
                       AND byte_start IS ?4 AND byte_end IS ?5",
                    key.clone(),
                    |r| r.get(0),
                )
                .optional()?;
            let id = match existing {
                Some(id) => {
                    tx.execute(
                        "UPDATE occurrence SET similarity = ?2, stage = ?3, derived_from = ?4 WHERE id = ?1",
                        (id, o.similarity, name(&o.stage), o.derived_from),
                    )?;
                    id
                }
                None => {
                    tx.execute(
                        "INSERT INTO occurrence (claim_id, artifact_kind, locator, byte_start, byte_end,
                           similarity, stage, first_seen, derived_from) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        (key.0, key.1, key.2, key.3, key.4, o.similarity, name(&o.stage), &o.first_seen, o.derived_from),
                    )?;
                    tx.last_insert_rowid()
                }
            };
            out.push(Occurrence {
                id: Some(id),
                claim_id: claim_id.to_string(),
                ..o.clone()
            });
        }
        let kept: Vec<i64> = out.iter().filter_map(|o| o.id).collect();
        let all: Vec<i64> = tx
            .prepare("SELECT id FROM occurrence WHERE claim_id = ?1 AND id NOT IN (SELECT occurrence_id FROM strike)")?
            .query_map([claim_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in all.into_iter().filter(|id| !kept.contains(id)) {
            tx.execute("DELETE FROM occurrence WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn occurrences(&self, claim_id: &str) -> Result<Vec<Occurrence>, LedgerError> {
        let rows = self
            .conn
            .prepare(
                "SELECT id, claim_id, artifact_kind, locator, byte_start, byte_end, similarity, stage, first_seen, derived_from
                 FROM occurrence WHERE claim_id = ?1 ORDER BY id",
            )?
            .query_map([claim_id], |r| {
                Ok(Occurrence {
                    id: r.get(0)?,
                    claim_id: r.get(1)?,
                    artifact_kind: parse::<ArtifactKind>(&r.get::<_, String>(2)?)?,
                    locator: r.get(3)?,
                    byte_start: r.get(4)?,
                    byte_end: r.get(5)?,
                    similarity: r.get(6)?,
                    stage: parse::<Stage>(&r.get::<_, String>(7)?)?,
                    first_seen: r.get(8)?,
                    derived_from: r.get(9)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The index the next appended receipt will get. Read under a writer, it is the number the receipt is stored at.
    pub fn next_index(&self) -> Result<u64, LedgerError> {
        Ok(size_of(&self.conn)?)
    }

    /// Every claim's stored excerpt with the index of its receipt, oldest first (the plan's `ledger` channel scan).
    pub fn claim_excerpts(&self) -> Result<Vec<(u64, String)>, LedgerError> {
        let rows = self
            .conn
            .prepare(
                "SELECT idx, claim_json FROM receipt WHERE claim_json IS NOT NULL ORDER BY idx",
            )?
            .query_map([], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(i, j)| Some((i, serde_json::from_str::<Claim>(&j).ok()?.excerpt)))
            .collect())
    }

    /// U6: withholdings, newest first.
    pub fn withholdings(&self) -> Result<Vec<WithholdingRow>, LedgerError> {
        Ok(self
            .conn
            .prepare(&format!("{WCOLS} ORDER BY declared_idx DESC"))?
            .query_map([], withholding_row)?
            .collect::<Result<_, _>>()?)
    }

    pub fn withholding(&self, id: &str) -> Result<Option<WithholdingRow>, LedgerError> {
        Ok(self
            .conn
            .query_row(&format!("{WCOLS} WHERE id = ?1"), [id], withholding_row)
            .optional()?)
    }

    /// The latest withholding made from this draft, if any. The same plan has the same draft id (U27), so a draft
    /// that was restored and planned again names several.
    pub fn withholding_of_draft(&self, draft: &str) -> Result<Option<WithholdingRow>, LedgerError> {
        Ok(self
            .conn
            .query_row(
                &format!("{WCOLS} WHERE draft = ?1 ORDER BY declared_idx DESC LIMIT 1"),
                [draft],
                withholding_row,
            )
            .optional()?)
    }

    /// Markers of every active withholding, in (id, marker) order: all the guard matches against.
    pub fn active_markers(&self) -> Result<Vec<WithheldMarkerRow>, LedgerError> {
        Ok(self
            .conn
            .prepare(
                "SELECT m.id, m.marker, m.words, m.chars, m.h FROM withheld_marker m
                 JOIN withholding w ON w.id = m.id WHERE w.active = 1 ORDER BY m.id, m.marker",
            )?
            .query_map([], marker_row)?
            .collect::<Result<_, _>>()?)
    }

    /// `(id, salted tag hash)` of every active withholding, in that order (§20.1).
    pub fn active_tags(&self) -> Result<Vec<(String, String)>, LedgerError> {
        Ok(self
            .conn
            .prepare(
                "SELECT t.id, t.h FROM withheld_tag t
                 JOIN withholding w ON w.id = t.id WHERE w.active = 1 ORDER BY t.id, t.h",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// `(id, salted scope hash)` of every withholding declared with a `guard_scope` (unlearn design §21.3), active or
    /// not.
    pub fn scope_hashes(&self) -> Result<Vec<(String, String)>, LedgerError> {
        Ok(self
            .conn
            .prepare("SELECT id, scope_h FROM withholding WHERE scope_h IS NOT NULL ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// (Ledger index + 1) of the newest receipt that changed the active set; 0 when there is none (§20.1).
    pub fn guard_generation(&self) -> Result<u64, LedgerError> {
        Ok(get_meta(&self.conn, "guard_generation")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0))
    }

    /// The salt check value each active withholding was declared with (`None`: declared before it existed), in id
    /// order. Read from the declaration receipt's `observed`.
    pub fn salt_checks(&self) -> Result<Vec<(String, Option<String>)>, LedgerError> {
        let rows = self
            .conn
            .prepare(
                "SELECT w.id, r.observed FROM withholding w JOIN receipt r ON r.idx = w.declared_idx
                 WHERE w.active = 1 ORDER BY w.id",
            )?
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, o)| {
                let check = o
                    .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
                    .and_then(|v| v.get("salt_check")?.as_str().map(String::from));
                (id, check)
            })
            .collect())
    }

    pub fn markers_of(&self, id: &str) -> Result<Vec<WithheldMarkerRow>, LedgerError> {
        Ok(self
            .conn
            .prepare("SELECT id, marker, words, chars, h FROM withheld_marker WHERE id = ?1 ORDER BY marker")?
            .query_map([id], marker_row)?
            .collect::<Result<_, _>>()?)
    }

    pub fn set_strike(
        &self,
        erratum_id: &str,
        occurrence_id: i64,
        state: StrikeState,
    ) -> Result<(), LedgerError> {
        self.conn.execute(
            "INSERT INTO strike (erratum_id, occurrence_id, state, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(erratum_id, occurrence_id) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at",
            (erratum_id, occurrence_id, name(&state), withsay_core::now_rfc3339()),
        )?;
        Ok(())
    }

    pub fn strikes(&self, erratum_id: &str) -> Result<Vec<(i64, StrikeState)>, LedgerError> {
        let rows = self
            .conn
            .prepare("SELECT occurrence_id, state FROM strike WHERE erratum_id = ?1 ORDER BY occurrence_id")?
            .query_map([erratum_id], |r| Ok((r.get(0)?, parse(&r.get::<_, String>(1)?)?)))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod withholding_tests {
    use crate::{Ledger, Signer};
    use std::time::Duration;
    use withsay_core::{Claim, ProbeRecord, ReceiptBody, Verdict};

    fn receipt(
        kind: &str,
        inputs: serde_json::Value,
        observed: serde_json::Value,
        started: &str,
    ) -> ReceiptBody {
        let ty = if kind == "source.revocation" {
            "source.withdrawn"
        } else {
            "subject.withheld"
        };
        let claim: Claim = serde_json::from_value(serde_json::json!({
            "id": format!("c{}", started.len() + inputs.to_string().len()), "type": ty, "text_sha256": "ab", "excerpt": "x",
            "hedged": false, "object": {}, "extracted_by": "t@0",
            "source": {"harness": "sdk", "session": null, "turn": null, "agent_id": null, "transcript_sha256": null},
            "state": "UNVERIFIABLE"
        }))
        .unwrap();
        ReceiptBody::Verdict {
            claim,
            probe: Some(ProbeRecord {
                kind: kind.into(),
                version: "t".into(),
                inputs,
                observed,
                started: started.into(),
                duration_ms: 0,
            }),
            verdict: Verdict::Unverifiable,
            reason: "r".into(),
        }
    }

    fn w(rule: &str, extra: serde_json::Value) -> ReceiptBody {
        let mut obs = serde_json::json!({"rule": rule});
        obs.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        receipt(
            "subject.withholding",
            serde_json::json!({"withholding": {"id": "W-0000", "draft": "P-1", "subject": {"id": "lbl"}, "scope": "s",
                "recovery": "vault", "markers": [{"h": "ab", "words": 3, "chars": 15}, {"h": "cd", "words": 4, "chars": 20}]}}),
            obs,
            "2026-12-11T00:00:00Z",
        )
    }

    fn verify(rule: &str, started: &str) -> ReceiptBody {
        receipt(
            "source.revocation",
            serde_json::json!({"withdrawal": {"ref": "W-0000"}}),
            serde_json::json!({"rule": rule, "unobserved": []}),
            started,
        )
    }

    /// §21.3: a schema-2 index has no `scope_h` column; opening it drops the table and rebuilds it from the log.
    #[test]
    fn a_schema_2_index_is_rebuilt_with_the_scope_of_each_hold() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join(".withsay");
        Ledger::init(&dir).unwrap();
        let signer = Signer::from_seed([7; 32]);
        let mut l = Ledger::open(&dir).unwrap();
        {
            let mut wr = l.writer(&signer, Duration::from_millis(200)).unwrap();
            for (id, scope) in [("W-0000", Some("5c0e")), ("W-0001", None)] {
                let mut inputs = serde_json::json!({"withholding": {"id": id, "draft": "P-1",
                    "subject": {"id": "lbl"}, "scope": "s", "recovery": "vault"}});
                if let Some(h) = scope {
                    inputs["withholding"]["scope_h"] = h.into();
                }
                wr.append(&receipt(
                    "subject.withholding",
                    inputs,
                    serde_json::json!({"rule": "declared"}),
                    "2026-12-13T00:00:00Z",
                ))
                .unwrap();
            }
        }
        let want = [("W-0000".to_string(), "5c0e".to_string())];
        assert_eq!(l.index().scope_hashes().unwrap(), want);
        drop(l);
        // The table and the schema number as schema 2 wrote them.
        rusqlite::Connection::open(dir.join("index.sqlite"))
            .unwrap()
            .execute_batch(
                "DROP TABLE withholding;
                 CREATE TABLE withholding (
                   id TEXT PRIMARY KEY, draft TEXT NOT NULL, label TEXT NOT NULL, scope TEXT NOT NULL,
                   recovery TEXT NOT NULL, declared_idx INTEGER NOT NULL, declared_at TEXT NOT NULL,
                   active INTEGER NOT NULL, sightings INTEGER NOT NULL DEFAULT 0, last_verify TEXT,
                   last_verify_at TEXT
                 );
                 UPDATE meta SET value = '2' WHERE key = 'schema';",
            )
            .unwrap();
        let mut l = Ledger::open(&dir).unwrap();
        let check = |l: &Ledger| {
            assert_eq!(l.index().scope_hashes().unwrap(), want);
            assert_eq!(l.index().withholdings().unwrap().len(), 2);
        };
        check(&l);
        l.rebuild_index().unwrap();
        check(&l);
    }

    #[test]
    fn registry_follows_receipts_and_rebuilds() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join(".withsay");
        Ledger::init(&dir).unwrap();
        let signer = Signer::from_seed([7; 32]);
        let mut l = Ledger::open(&dir).unwrap();
        {
            let mut wr = l.writer(&signer, Duration::from_millis(200)).unwrap();
            assert_eq!(wr.index().next_index().unwrap(), 0);
            wr.append(&w("declared", serde_json::json!({}))).unwrap();
            assert_eq!(wr.index().next_index().unwrap(), 1);
            assert_eq!(wr.index().active_markers().unwrap().len(), 2);
            wr.append(&w("found_in_output", serde_json::json!({})))
                .unwrap();
            wr.append(&verify("not_observed", "2026-12-11T01:00:00Z"))
                .unwrap();
            wr.append(&verify("leak_marker", "2026-12-11T01:00:00Z"))
                .unwrap();
            wr.append(&verify("not_observed", "2026-12-11T01:00:00Z"))
                .unwrap();
        }
        let check = |l: &Ledger| {
            let rows = l.index().withholdings().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (rows[0].id.as_str(), rows[0].sightings, rows[0].declared_idx),
                ("W-0000", 1, 0)
            );
            // The worst result of one request stands; a later request replaces it.
            assert_eq!(rows[0].last_verify.as_deref(), Some("found"));
            assert!(rows[0].active);
            assert_eq!(l.index().markers_of("W-0000").unwrap().len(), 2);
        };
        check(&l);
        l.rebuild_index().unwrap();
        check(&l);
        let mut wr = l.writer(&signer, Duration::from_millis(200)).unwrap();
        wr.append(&verify("not_observed", "2026-12-11T02:00:00Z"))
            .unwrap();
        wr.append(&w(
            "restored_identical",
            serde_json::json!({"remaining": 1}),
        ))
        .unwrap();
        assert!(wr.index().withholding("W-0000").unwrap().unwrap().active);
        assert_eq!(
            wr.index()
                .withholding("W-0000")
                .unwrap()
                .unwrap()
                .last_verify
                .as_deref(),
            Some("not_observed")
        );
        wr.append(&w(
            "restored_identical",
            serde_json::json!({"remaining": 0}),
        ))
        .unwrap();
        assert!(!wr.index().withholding("W-0000").unwrap().unwrap().active);
        assert!(wr.index().active_markers().unwrap().is_empty());
    }
}
