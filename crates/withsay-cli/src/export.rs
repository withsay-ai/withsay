//! `withsay export` (frameworks.md §18 A8): one JSON line per log entry (receipts and errata).
//! The summary goes to stderr before the file is created. `--redact` builds each line from an
//! allowlist of enum values, the day and hashes, so nothing else can reach the file.

use crate::cmd::{Ctx, Out, internal, usage};
use crate::render::verdict_word;
use crate::watch::{Entry, Tail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::PathBuf;
use withsay_core::{
    ClaimType, GroundRule, Harness, PredicateKind, Privacy, TraceRule, exit, now_rfc3339,
    redact_excerpt,
};

/// Probe kinds decided at tier 0 (by trace or source); every other probe is tier 1.
const TIER0: [&str; 4] = [
    withsay_tier0::KIND,
    withsay_tier0::ground::KIND,
    withsay_tier0::revoke::KIND,
    withsay_unlearn::KIND,
];

/// What `--redact` leaves out of every line, as the summary lists it.
const REMOVED: &[&str] = &[
    "index",
    "time of day",
    "claim id",
    "excerpt",
    "object (nouns, values, paths, URLs, refs, remotes, ids)",
    "session, turn, agent id, transcript hash",
    "hedged, extracted_by, state",
    "reason",
    "probe version, inputs, observations (all but rule), duration",
    "erratum id, text, locations and cited receipt",
    "key id, new key, previous receipt, ledger origin, subject name",
    "any kept value matching the email or secrets patterns",
];

pub(crate) fn run(ctx: &Ctx, redact: bool, since: Option<String>, out: Option<PathBuf>) -> Out {
    if let Some(s) = since.as_deref().filter(|s| !is_day(s)) {
        return Err(usage(format!("--since {s:?}: expected YYYY-MM-DD")));
    }
    let entries = Tail::open(ctx)?.read()?;
    let name =
        out.unwrap_or_else(|| format!("withsay-export-{}.jsonl", &now_rfc3339()[..10]).into());
    let path = ctx.cwd.join(&name);
    if path.exists() {
        return Err(usage(format!(
            "{} exists; export never overwrites",
            name.display()
        )));
    }

    // claim id → (type, harness), so an erratum line names its claim's type.
    let mut claims: HashMap<String, (ClaimType, Harness)> = HashMap::new();
    let mut lines = String::new();
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let (mut first, mut last): (Option<String>, Option<String>) = (None, None);
    let (mut receipts, mut errata) = (0, 0);
    for e in &entries {
        if let Some(c) = e.st.as_ref().and_then(|s| s.predicate.claim.as_ref()) {
            claims.insert(c.id.clone(), (c.claim_type, c.source.harness));
        }
        let day = e.created_at.get(..10).unwrap_or_default();
        if since.as_deref().is_some_and(|s| day < s) {
            continue;
        }
        let mut v = record(e, &claims);
        let key = (
            v["type"].as_str().unwrap_or("-").to_string(),
            match v["kind"].as_str() {
                Some("verdict") => v["verdict"].as_str().unwrap_or("-").to_string(),
                Some("erratum") => "erratum".into(),
                Some("key_rotation") => "key rotation".into(),
                _ => "unreadable".into(),
            },
        );
        *counts.entry(key).or_default() += 1;
        if v["kind"] == "erratum" {
            errata += 1;
        } else {
            receipts += 1;
        }
        first.get_or_insert_with(|| day.to_string());
        last = Some(day.to_string());
        if !redact {
            v["index"] = json!(e.index);
            v["created_at"] = json!(e.created_at);
            v["statement"] = json!(e.st);
        }
        lines += &v.to_string();
        lines.push('\n');
    }

    // The summary is printed before the file exists (A8's privacy boundary), even with -q.
    eprint!(
        "{}",
        summary(
            ctx.g.json,
            &name,
            receipts,
            errata,
            (&first, &last),
            &counts,
            redact
        )
    );
    let mut f = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(usage(format!(
                "{} exists; export never overwrites",
                name.display()
            )));
        }
        Err(e) => return Err(internal(format!("{}: {e}", name.display()))),
    };
    f.write_all(lines.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(internal)?;
    Ok(exit::OK)
}

/// The allowlisted fields of one entry; every value is an enum name, a day or a hash.
fn record(e: &Entry, claims: &HashMap<String, (ClaimType, Harness)>) -> Value {
    let p = e.st.as_ref().map(|s| &s.predicate);
    let claim = p.and_then(|p| {
        p.claim
            .as_ref()
            .map(|c| (c.claim_type, c.source.harness))
            .or_else(|| claims.get(&p.erratum.as_ref()?.claim_id).copied())
    });
    let probe = p.and_then(|p| p.probe.as_ref());
    let tier0 = probe.is_some_and(|x| TIER0.contains(&x.kind.as_str()));
    // Only tier-0 observations carry a rule; Custom observations are arbitrary JSON.
    let rule = probe
        .filter(|_| tier0)
        .and_then(|x| x.observed.get("rule"))
        .filter(|r| {
            serde_json::from_value::<TraceRule>((*r).clone()).is_ok()
                || serde_json::from_value::<GroundRule>((*r).clone()).is_ok()
                || serde_json::from_value::<withsay_tier0::revoke::Rule>((*r).clone()).is_ok()
                || serde_json::from_value::<withsay_unlearn::Rule>((*r).clone()).is_ok()
        });
    let text_sha256 =
        e.st.as_ref()
            .filter(|_| p.is_some_and(|p| p.kind != PredicateKind::KeyRotation))
            .and_then(|s| s.subject.first()?.digest.get("sha256"))
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let day = e.created_at.get(..10).filter(|d| is_day(d));
    json!({
        "kind": p.map(|p| p.kind),
        "type": claim.map(|c| c.0.as_str()),
        "verdict": p.and_then(|p| p.verdict).map(verdict_word),
        "action": p.and_then(|p| p.action),
        "rule": rule,
        "tier": probe.map(|_| if tier0 { 0 } else { 1 }),
        "probe": probe.map(|x| x.kind.as_str()).filter(|k| plain(k)),
        "harness": claim.map(|c| c.1.as_str()),
        "date": day,
        "text_sha256": text_sha256,
        "receipt": e.hash,
    })
}

/// A short name with no email or secret in it (the redaction patterns of `[privacy]`).
fn plain(s: &str) -> bool {
    let patterns = Privacy {
        store_excerpts: true,
        excerpt_max: usize::MAX,
        redact: vec!["secrets".into(), "emails".into()],
    };
    s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && redact_excerpt(s, &patterns) == s
}

fn summary(
    json: bool,
    name: &std::path::Path,
    receipts: usize,
    errata: usize,
    (first, last): (&Option<String>, &Option<String>),
    counts: &BTreeMap<(String, String), usize>,
    redact: bool,
) -> String {
    if json {
        let counts: Vec<_> = counts
            .iter()
            .map(|((t, v), n)| json!({"type": t, "verdict": v, "count": n}))
            .collect();
        let removed = redact.then_some(REMOVED);
        return json!({"out": name, "receipts": receipts, "errata": errata, "from": first,
                      "to": last, "counts": counts, "redacted": redact, "removed": removed})
        .to_string()
            + "\n";
    }
    let mut s = format!(
        "withsay export: {receipts} receipts and {errata} errata to {}\n",
        name.display()
    );
    if let (Some(a), Some(b)) = (first, last) {
        s += &format!("dates: {a} to {b}\n");
    }
    for ((t, v), n) in counts {
        s += &format!("  {t:<14} {v:<14} {n}\n");
    }
    if redact {
        s += &format!("redacted: removed {}\n", REMOVED.join("; "));
    }
    s
}

/// `YYYY-MM-DD`, a real calendar day.
fn is_day(s: &str) -> bool {
    let num = |r: std::ops::Range<usize>| {
        s.get(r)
            .filter(|x| x.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|x| x.parse::<u32>().ok())
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    s.len() == 10
        && &s[4..5] == "-"
        && &s[7..8] == "-"
        && (1..=12).contains(&m)
        && (1..=days[m as usize - 1]).contains(&d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        for ok in ["2026-12-11", "2024-02-29", "2000-02-29", "1970-01-01"] {
            assert!(is_day(ok), "{ok}");
        }
        for bad in [
            "2026-13-01",
            "2026-02-29",
            "1900-02-29",
            "2026-1-01",
            "2026/12/11",
            "2026-12-1x",
            "2026-12-110",
            "",
            "yesterday",
            "2026-00-10",
            "2026-04-31",
        ] {
            assert!(!is_day(bad), "{bad}");
        }
    }

    #[test]
    fn plain_names() {
        assert!(plain("git.ref") && plain("trace.consistency"));
        for bad in [
            "dev@example.com",
            "/tmp/x",
            "ghp_abc",
            "a b",
            "https://x.invalid",
        ] {
            assert!(!plain(bad), "{bad}");
        }
    }
}
