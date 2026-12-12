//! OTel emit (frameworks.md §14.4): one OTLP/JSON `withsay.witness` span per witness call, to a
//! file and/or a collector. Off unless a flag names a sink; `OTEL_*` is never read (F28).
//! Nothing here may change, fail or delay a witness result: every error drops the span.

use crate::cmd::{Fail, usage};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use withsay_core::{VERSION, exit};

const QUEUE: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(2);

/// The one endpoint warning of this process (a full queue or a failed request).
static WARNED: AtomicBool = AtomicBool::new(false);

#[derive(clap::Args, Clone, Default)]
pub struct Args {
    /// Append one OTLP/JSON line per witness call to PATH (a regular file, kept 0600).
    #[arg(long, value_name = "PATH")]
    pub otel_file: Option<PathBuf>,
    /// POST each witness span as OTLP/JSON to URL, used verbatim (give the full …/v1/traces).
    #[arg(long, value_name = "URL")]
    pub otel_endpoint: Option<String>,
}

/// What the request knew that the result does not carry.
pub struct Span {
    pub start: SystemTime,
    pub harness: &'static str,
    pub session: Option<String>,
    pub turn: Option<String>,
    pub agent_id: Option<String>,
    /// The trace's coverage, when a trace was given.
    pub coverage: Option<&'static str>,
    /// An ingested OTLP document's trace id and root span (§14.4 `traceId`, `parentSpanId`).
    pub trace_id: Option<String>,
    pub parent: Option<String>,
}

pub struct Sinks {
    /// None once a write failed: the file sink is off for the rest of the process.
    file: Option<Mutex<Option<File>>>,
    http: Option<Http>,
    /// The `--otel-file` path as given, so a withholding plan can list the file as a log channel.
    path: Option<PathBuf>,
}

struct Http {
    tx: SyncSender<String>,
    /// Mutex only for `Sync`: the engine is shared across connection threads.
    done: Mutex<Receiver<()>>,
}

impl Sinks {
    /// None when no flag is given: then nothing is opened and the hook does nothing.
    pub fn open(a: &Args) -> Result<Option<Sinks>, Fail> {
        if let Some(u) = &a.otel_endpoint
            && !(u.starts_with("http://") || u.starts_with("https://"))
        {
            return Err(usage(format!(
                "--otel-endpoint needs an http:// or https:// URL, got {u}"
            )));
        }
        let file = match &a.otel_file {
            Some(p) => Some(Mutex::new(Some(append(p).map_err(|e| {
                Fail(exit::INTERNAL, format!("cannot open {}: {e}", p.display()))
            })?))),
            None => None,
        };
        let http = a.otel_endpoint.clone().map(sender);
        let path = a.otel_file.clone();
        Ok((file.is_some() || http.is_some()).then_some(Sinks { file, http, path }))
    }

    /// The `--otel-file` path, when one was given.
    pub fn file_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The §14.4 hook: `result` is the finished witness result, left untouched.
    pub fn emit(&self, result: &Value, span: &Span) {
        let Some(body) = traces_data(result, span) else {
            return;
        };
        if let Some(m) = &self.file {
            let mut f = m.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(file) = f.as_mut()
                && let Err(e) = file.write_all(format!("{body}\n").as_bytes())
            {
                eprintln!("withsay: --otel-file: {e}; not writing it again");
                *f = None;
            }
        }
        if let Some(h) = &self.http
            && h.tx.try_send(body).is_err()
        {
            warn("queue full, span dropped");
        }
    }

    /// Lets the sender drain for at most `wait` (`withsay mcp` at exit, §14.4).
    pub fn finish(self, wait: Duration) {
        if let Some(h) = self.http {
            drop(h.tx);
            let done = h.done.into_inner().unwrap_or_else(PoisonError::into_inner);
            let _ = done.recv_timeout(wait);
        }
    }
}

/// A symlink (even dangling) or a FIFO is refused before opening; an existing file is made 0600.
fn append(p: &Path) -> std::io::Result<File> {
    let refused = || std::io::Error::other("not a regular file (symlinks are refused)");
    if std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(refused());
    }
    let mut o = std::fs::OpenOptions::new();
    o.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // The path must still name the very file opened: a symlink swapped in meanwhile is refused.
        let (l, m) = (std::fs::symlink_metadata(p)?, f.metadata()?);
        if !l.file_type().is_file() || (l.dev(), l.ino()) != (m.dev(), m.ino()) {
            return Err(refused());
        }
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(f)
}

fn sender(url: String) -> Http {
    let (tx, rx) = sync_channel::<String>(QUEUE);
    let (done_tx, done) = sync_channel(1);
    std::thread::spawn(move || {
        // The URL is used verbatim: no proxy from the environment, no redirect followed.
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .proxy(None)
            .max_redirects(0)
            .build()
            .new_agent();
        for body in rx {
            // Any non-2xx status (a 3xx too) is a failure; the response body is never read.
            match agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send(body.as_str())
            {
                Ok(r) if !r.status().is_success() => warn(&format!("status {}", r.status())),
                Ok(_) => {}
                Err(e) => warn(&e.to_string()),
            }
        }
        let _ = done_tx.send(());
    });
    Http {
        tx,
        done: Mutex::new(done),
    }
}

fn warn(why: &str) {
    if !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!("withsay: --otel-endpoint: {why}; dropping spans (not reported again)");
    }
}

fn nanos(t: SystemTime) -> String {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string()
}

fn random_hex(bytes: usize) -> Option<String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// An id from the caller's document is reused only in OTLP's own form.
fn hex_id(s: Option<&String>, len: usize) -> Option<String> {
    s.filter(|s| s.len() == len && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
        .cloned()
}

fn str_attr(k: &str, v: &str) -> Value {
    json!({"key": k, "value": {"stringValue": v}})
}
fn bool_attr(k: &str, v: bool) -> Value {
    json!({"key": k, "value": {"boolValue": v}})
}
fn int_attr(k: &str, v: u64) -> Value {
    json!({"key": k, "value": {"intValue": v.to_string()}})
}
fn double_attr(k: &str, v: f64) -> Value {
    json!({"key": k, "value": {"doubleValue": v}})
}

/// The §14.4 `TracesData`, serialised; None when there is no verdict (or no randomness).
/// Built from the result's own values only: never tool arguments, results or the trace.
fn traces_data(result: &Value, span: &Span) -> Option<String> {
    let verdicts = result["verdicts"].as_array().filter(|v| !v.is_empty())?;
    let end = nanos(SystemTime::now());
    let (trace_id, parent) = match hex_id(span.trace_id.as_ref(), 32) {
        Some(t) => (t, hex_id(span.parent.as_ref(), 16).unwrap_or_default()),
        None => (random_hex(16)?, String::new()),
    };
    let s = |k: &str| result[k].as_str().unwrap_or_default();
    let b = |k: &str| result[k].as_bool().unwrap_or_default();
    let mut attrs = vec![
        str_attr("withsay.harness", span.harness),
        str_attr("withsay.claims_source", s("claims_source")),
        int_attr("withsay.verdicts", verdicts.len() as u64),
        bool_attr("withsay.contradicted", b("contradicted")),
        bool_attr("withsay.recorded", b("recorded")),
    ];
    let known = [
        ("withsay.session", span.session.as_deref()),
        ("withsay.turn", span.turn.as_deref()),
        ("withsay.agent_id", span.agent_id.as_deref()),
        ("withsay.trace_sha256", result["trace_sha256"].as_str()),
        ("withsay.coverage", span.coverage),
    ];
    attrs.extend(known.iter().filter_map(|(k, v)| v.map(|v| str_attr(k, v))));
    let events: Vec<Value> = verdicts.iter().map(|v| event(v, &end)).collect();
    let data = json!({"resourceSpans": [{
        "resource": {"attributes": [str_attr("service.name", "withsay"), str_attr("service.version", VERSION)]},
        "scopeSpans": [{
            "scope": {"name": "withsay", "version": VERSION,
                      "attributes": [str_attr("withsay.semconv", withsay_tier0::otel::SEMCONV)]},
            "spans": [{
                "traceId": trace_id, "spanId": random_hex(8)?, "parentSpanId": parent,
                "name": "withsay.witness", "kind": 1,
                "startTimeUnixNano": nanos(span.start), "endTimeUnixNano": end,
                "attributes": attrs, "events": events,
                // A contradicted claim is not a failed operation.
                "status": {},
            }],
        }],
    }]});
    Some(data.to_string())
}

/// One `gen_ai.evaluation.result` span event for one verdict of the result (F29).
fn event(v: &Value, time: &str) -> Value {
    let s = |k: &str| v[k].as_str().unwrap_or_default();
    let label = s("verdict");
    let mut a = vec![
        str_attr(
            "gen_ai.evaluation.name",
            &v["probe"]
                .as_str()
                .map_or("withsay".into(), |p| format!("withsay.{p}")),
        ),
        str_attr("gen_ai.evaluation.score.label", label),
    ];
    // Unverifiable and stale are not scores.
    match label {
        "VERIFIED" => a.push(double_attr("gen_ai.evaluation.score.value", 1.0)),
        "CONTRADICTED" => a.push(double_attr("gen_ai.evaluation.score.value", 0.0)),
        _ => {}
    }
    // An all_failed reason quotes the tool's error text, which may echo its arguments (§14.4).
    let explanation = match v["rule"].as_str() {
        Some("all_failed") => "every matching call returned an error",
        _ => s("reason"),
    };
    a.push(str_attr("gen_ai.evaluation.explanation", explanation));
    a.push(str_attr("withsay.claim.id", s("claim_id")));
    a.push(str_attr("withsay.claim.type", s("type")));
    a.push(str_attr("withsay.claim.excerpt", s("excerpt")));
    if let Some(r) = v["rule"].as_str() {
        a.push(str_attr("withsay.rule", r));
    }
    a.push(int_attr(
        "withsay.tier",
        v["tier"].as_u64().unwrap_or_default(),
    ));
    if let Some(r) = v["receipt"].as_str() {
        a.push(str_attr("withsay.receipt", r));
    }
    if let Some(e) = v["erratum_id"].as_str() {
        a.push(str_attr("withsay.erratum.id", e));
    }
    a.push(bool_attr(
        "withsay.repeat",
        v["repeat"].as_bool().unwrap_or_default(),
    ));
    json!({"timeUnixNano": time, "name": "gen_ai.evaluation.result", "attributes": a})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span() -> Span {
        Span {
            start: UNIX_EPOCH + Duration::from_secs(1),
            harness: "sdk",
            session: Some("s".into()),
            turn: None,
            agent_id: None,
            coverage: None,
            trace_id: Some("5B8EFFF798038103D269B633813FC60C".into()),
            parent: Some("eee19b7ec3c1b173".into()),
        }
    }

    #[test]
    fn no_verdict_no_span_and_foreign_ids_are_not_reused() {
        assert_eq!(traces_data(&json!({"verdicts": []}), &span()), None);
        let r = json!({"verdicts": [{"verdict": "STALE", "probe": null, "tier": 1}]});
        let d: Value = serde_json::from_str(&traces_data(&r, &span()).unwrap()).unwrap();
        let sp = &d["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        // Upper case is not OTLP's form: a fresh id, and then no parent.
        assert_ne!(sp["traceId"], json!("5B8EFFF798038103D269B633813FC60C"));
        assert_eq!(sp["parentSpanId"], json!(""));
        assert_eq!(sp["startTimeUnixNano"], json!("1000000000"));
        let ev = &sp["events"][0]["attributes"];
        assert_eq!(ev[0]["value"]["stringValue"], json!("withsay"));
        assert!(!ev.to_string().contains("score.value"));
    }
}
