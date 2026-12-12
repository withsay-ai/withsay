//! Operators and incomplete operations.
//!
//! An operation is incomplete when `withsay unlearn list` reports a withholding of the scope in the state
//! `partly_applied`: it was declared and has not been applied in full, restored or released. `operators.json` names
//! a person for each one. withsay does not know who that person is; the name is a label the operator writes.

use super::scope::Scope;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

pub struct Open {
    pub id: String,
    pub state: String,
    pub declared: String,
    pub age_s: Option<u64>,
    pub operator: Option<String>,
}

pub fn valid_op(id: &str) -> bool {
    id.strip_prefix("W-")
        .is_some_and(|d| !d.is_empty() && d.len() <= 12 && d.bytes().all(|b| b.is_ascii_digit()))
}

pub fn valid_operator(n: &str) -> bool {
    !n.trim().is_empty() && n.chars().count() <= 64 && !n.chars().any(char::is_control)
}

fn operators(scope: &Scope) -> Result<BTreeMap<String, String>, String> {
    let bytes = match scope.file("operators.json").map(std::fs::read) {
        Ok(Ok(b)) => b,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Ok(Err(e)) => return Err(format!("operators.json: {e}")),
        Err(e) => return Err(e),
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("operators.json: {e}"))?;
    serde_json::from_value(v["operators"].clone()).map_err(|e| format!("operators.json: {e}"))
}

pub fn assign(scope: &Scope, op: &str, name: &str) -> Result<(), String> {
    if !valid_op(op) {
        return Err(format!("operation {op:?}: expected W- and digits"));
    }
    if !valid_operator(name) {
        return Err("operator name: 1 to 64 characters, no control characters".into());
    }
    let mut m = operators(scope)?;
    m.insert(op.into(), name.trim().into());
    scope.write(
        "operators.json",
        serde_json::to_string_pretty(&json!({"operators": m}))
            .map_err(|e| e.to_string())?
            .as_bytes(),
    )
}

/// Seconds since the epoch of `YYYY-MM-DDTHH:MM:SSZ`.
pub fn epoch(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[19] != b'Z' || b[10] != b'T' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, se) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Days from civil (proleptic Gregorian).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + h * 3600 + mi * 60 + se).ok()
}

pub fn age_text(secs: u64) -> String {
    format!(
        "{}d {}h {}m",
        secs / 86400,
        secs % 86400 / 3600,
        secs % 3600 / 60
    )
}

/// The incomplete operations of a scope. Runs `withsay --json unlearn list` against the scope and reads its answer;
/// when that cannot be read the error says so, and nothing is reported as complete.
pub fn incomplete(scope: &Scope, exe: &PathBuf) -> Result<Vec<Open>, String> {
    let mut c = Command::new(exe);
    c.args(["--json", "unlearn", "list"])
        .current_dir(&scope.dir);
    for (k, v) in scope.env() {
        c.env(k, v);
    }
    let out = c.output().map_err(|e| format!("unlearn list: {e}"))?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        format!(
            "unlearn list gave no JSON (exit {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })?;
    let rows = v["withholdings"]
        .as_array()
        .ok_or("unlearn list: no withholdings array in its answer")?;
    let ops = operators(scope)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(rows
        .iter()
        .filter(|r| r["state"] == "partly_applied")
        .map(|r| {
            let id = r["id"].as_str().unwrap_or_default().to_string();
            let declared = r["declared"].as_str().unwrap_or_default().to_string();
            Open {
                operator: ops.get(&id).cloned(),
                age_s: epoch(&declared).map(|t| now.saturating_sub(t)),
                state: "partly_applied".into(),
                id,
                declared,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_ids() {
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2000-03-01T00:00:01Z"), Some(951_868_801));
        assert_eq!(epoch("2026-12-12T00:00:00Z"), Some(1_797_033_600));
        assert_eq!(epoch("2026-12-12 00:00:00"), None);
        assert_eq!(age_text(90_061), "1d 1h 1m");
        assert!(valid_op("W-0001") && !valid_op("W-") && !valid_op("P-1") && !valid_op("W-1a"));
        assert!(valid_operator("alice") && !valid_operator(" ") && !valid_operator("a\nb"));
    }
}
