//! The ops of `withsay serve` (frameworks.md §5.4–5.5), also run in-process by `withsay mcp` (§9).

use crate::cmd::{self, Ctx, Fail, Out};
use crate::otel::{self, Sinks, Span};
use crate::pipeline::{self, Witnessed, probe_claim, step, withsay_dir};
use crate::render::{self, Blocked};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant, SystemTime};
use withsay_core::{
    Claim, ClaimEvent, ClaimObject, ClaimState, ClaimType, Config, Cost, ErratumStatus, Flags,
    Harness, Loaded, Observation, Observed, Paths, Privacy, ProbeCtx, ProbeRecord, ReceiptBody,
    Source, StrikePolicy, Verdict, decide, exit, new_id, now_rfc3339, parse_rfc3339, reason,
    redact_excerpt, sha256_hex,
};
use withsay_extract::Extracted;
use withsay_ledger::{
    ErratumRow, Index, Ledger, LedgerError, ReceiptRow, Signer, Unresolved, display_id,
};
use withsay_tier0::{
    Effect, Evidence, Extra, KIND, StructuredClaim, ToolDecl, Trace, ground, otel::to_trace, revoke,
};

/// Every ledger access of this process holds this, then the ledger's own file lock (F6).
static LEDGER: Mutex<()> = Mutex::new(());

/// Time spent waiting for `LEDGER`, in microseconds; `waits` counts only acquisitions that had to wait.
static ACQUIRED: AtomicU64 = AtomicU64::new(0);
static WAITS: AtomicU64 = AtomicU64::new(0);
static WAIT_US: AtomicU64 = AtomicU64::new(0);
static WAIT_MAX_US: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The time this thread's request spent waiting for the ledger lock: `timing.queue_ms` (§21.5).
    static QUEUED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

pub(crate) fn lock() -> MutexGuard<'static, ()> {
    ACQUIRED.fetch_add(1, Ordering::Relaxed);
    // A handler that panicked under the lock left no partial state the next one depends on.
    match LEDGER.try_lock() {
        Ok(g) => return g,
        Err(TryLockError::Poisoned(e)) => return e.into_inner(),
        Err(TryLockError::WouldBlock) => {}
    }
    let from = Instant::now();
    let g = LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    QUEUED.set(QUEUED.get() + from.elapsed());
    let us = from.elapsed().as_micros() as u64;
    WAITS.fetch_add(1, Ordering::Relaxed);
    WAIT_US.fetch_add(us, Ordering::Relaxed);
    WAIT_MAX_US.fetch_max(us, Ordering::Relaxed);
    g
}

/// The `health` member `ledger_wait_ms`: how long handlers of this process waited for the ledger lock since it
/// started. `count` is the acquisitions that had to wait, `total` and `max` are milliseconds, `acquired` is all.
fn ledger_wait() -> Value {
    let ms = |us: &AtomicU64| us.load(Ordering::Relaxed) as f64 / 1000.0;
    json!({
        "count": WAITS.load(Ordering::Relaxed),
        "total": ms(&WAIT_US),
        "max": ms(&WAIT_MAX_US),
        "acquired": ACQUIRED.load(Ordering::Relaxed),
    })
}

const MAX_CALLS: usize = 5000;
const MAX_CLAIMS: usize = 64;
/// §16.2 limits on `sources`.
const MAX_SOURCES: usize = 16;
const MAX_SOURCE_BYTES: usize = 4 << 20;

#[derive(Debug)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
}

pub fn op_err(code: &'static str, message: impl std::fmt::Display) -> OpError {
    let mut message = message.to_string();
    if message.chars().count() > 200 {
        message = message.chars().take(199).collect::<String>() + "…";
    }
    OpError { code, message }
}

pub(crate) fn bad(m: impl std::fmt::Display) -> OpError {
    op_err("bad_request", m)
}
pub(crate) fn internal(m: impl std::fmt::Display) -> OpError {
    op_err("internal", m)
}
fn fail(f: Fail) -> OpError {
    internal(f.1)
}

pub(crate) fn params<T: for<'de> Deserialize<'de>>(p: &Value) -> Result<T, OpError> {
    serde_json::from_value(p.clone()).map_err(|e| bad(format!("params: {e}")))
}

pub struct Engine {
    pub ctx: Ctx,
    pub paths: Paths,
    /// §14.4 sinks; None unless `--otel-file` / `--otel-endpoint` was given.
    pub otel: Option<Sinks>,
    /// What `health.load.unresolved` has read of the ledger so far.
    unresolved: Mutex<Unresolved>,
}

#[derive(Deserialize)]
struct WitnessParams {
    claims: Option<Vec<StructuredClaim>>,
    text: Option<String>,
    trace: Option<Value>,
    tools: Option<BTreeMap<String, ToolDecl>>,
    /// §16.2: documents the app supplied, for source grounding.
    #[serde(default)]
    sources: Option<Vec<SourceDoc>>,
    /// §17 G14: the trace's string results become sources too.
    #[serde(default)]
    trace_sources: bool,
    /// Text for the output guard only (unlearn.md §8): no claim is extracted from it. `text` is guarded too.
    #[serde(default)]
    guard_text: Option<String>,
    #[serde(default)]
    context: Option<Context>,
}

#[derive(Deserialize)]
struct SourceDoc {
    name: Option<String>,
    text: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct Context {
    pub(crate) harness: Option<String>,
    pub(crate) session: Option<String>,
    pub(crate) turn: Option<String>,
    pub(crate) agent_id: Option<String>,
    /// unlearn.md §21.3: the scope the output guard matches under.
    scope: Option<String>,
    /// Ask for `timing` in the reply (§21.5).
    pub(crate) timing: Option<bool>,
    tiers: Option<Vec<u8>>,
    /// "E1" to "E4": a VERIFIED below this level is not a confirmation.
    min_evidence: Option<String>,
    /// §21.2: "observational" (the default) or "receipt_required".
    evidence: Option<String>,
    /// §21.2: the host's name for the run; read under `receipt_required` only.
    operation: Option<String>,
}

#[derive(Deserialize)]
struct ReceiptGetParams {
    receipts: Vec<String>,
}

#[derive(Deserialize)]
struct DeliveryAckParams {
    operation: String,
    response_sha256: String,
    sink: String,
    outcome: String,
}

/// §21.2: 1 to 64 of `A-Za-z0-9._-`.
fn operation_ok(o: &str) -> bool {
    (1..=64).contains(&o.len())
        && o.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Deserialize)]
struct ClaimParam {
    claim_id: String,
}

#[derive(Deserialize, Default)]
struct ErrataParams {
    session: Option<String>,
    #[serde(default)]
    snapshot: bool,
    /// W3b: errata to return by id, active or withdrawn.
    #[serde(default)]
    ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ReassertsParams {
    text: String,
    session: Option<String>,
}

#[derive(Deserialize)]
struct StrikeParams {
    claim_id: String,
    receipt: Option<String>,
    #[serde(default)]
    apply: bool,
}

#[derive(Deserialize)]
struct UnstrikeParams {
    claim_id: String,
    reason: String,
}

/// Every string in a call's arguments: the agent's own words (G14).
fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

/// How a claim was decided: its tier-0 or grounding rule (None at tier 1), tier, and what a tier-0 trace
/// or a tier-1 probe says about the evidence behind it.
#[derive(Default)]
struct How {
    rule: Option<&'static str>,
    tier: u8,
    evidence: Option<String>,
    identity: Option<String>,
    reason_code: Option<String>,
}

/// §2.2 item 2: a VERIFIED from a probe that reads a remote system of record is E3; a local probe's is E2.
/// Anything else a probe says is not support for the claim: E0.
fn probe_evidence(kind: &str, v: Verdict) -> Evidence {
    match (v, kind) {
        (Verdict::Verified, "git.ls_remote" | "github.pull" | "github.checks") => Evidence::E3,
        (Verdict::Verified, _) => Evidence::E2,
        _ => Evidence::E0,
    }
}

impl Engine {
    pub fn new(ctx: &Ctx) -> Result<Engine, Fail> {
        Ok(Engine {
            paths: ctx.paths()?,
            ctx: Ctx {
                g: ctx.g.clone(),
                env: ctx.env.clone(),
                cwd: ctx.cwd.clone(),
            },
            otel: None,
            unresolved: Mutex::default(),
        })
    }

    /// `.withsay` with a log and a loadable key.
    pub fn initialised(&self) -> Option<(PathBuf, Signer)> {
        let dir = withsay_dir(&self.paths)?;
        Some((dir, Signer::load(&self.paths.key_dir).ok()?))
    }

    fn root(&self) -> Result<&PathBuf, OpError> {
        self.paths
            .repo_root
            .as_ref()
            .ok_or_else(|| internal("no ledger root"))
    }

    fn is_git(&self) -> bool {
        self.paths
            .repo_root
            .as_ref()
            .is_some_and(|r| r.join(".git").exists())
    }

    pub(crate) fn config(&self) -> Result<Loaded, OpError> {
        Config::load(&self.paths, &self.ctx.env, &Flags::default()).map_err(internal)
    }

    fn ledger(&self) -> Result<(PathBuf, Ledger), OpError> {
        let dir = withsay_dir(&self.paths)
            .ok_or_else(|| internal("withsay is not initialised here (run withsay init)"))?;
        let ledger = Ledger::open(&dir).map_err(internal)?;
        Ok((dir, ledger))
    }

    pub fn handle(&self, op: &str, p: &Value) -> Result<Value, OpError> {
        match op {
            "witness" => self.witness(p),
            "errata" => self.errata(p),
            "reasserts" => self.reasserts(p),
            "strike" => self.strike(p),
            "unstrike" => self.unstrike(p),
            "trace" => self.trace(p),
            "receipt_get" => self.receipt_get(p),
            "delivery_ack" => self.delivery_ack(p),
            "health" => self.health(),
            "revocation_check" => self.revocation_check(p),
            "unlearn_plan" => self.unlearn_plan(p),
            "unlearn_apply" => self.unlearn_apply(p),
            "unlearn_report" => self.unlearn_report(p),
            "unlearn_reconcile" => self.unlearn_reconcile(p),
            "unlearn_verify" => self.unlearn_verify(p),
            "unlearn_restore" => self.unlearn_restore(p),
            "unlearn_show" => self.unlearn_show(p),
            "unlearn_scan" => self.unlearn_scan(p),
            "delivery_report" => self.unlearn_delivery_report(p),
            _ => Err(op_err("unknown_op", format!("unknown op {op:?}"))),
        }
    }

    // ------------------------------------------------------------ witness (§5.4)

    pub fn witness(&self, p: &Value) -> Result<Value, OpError> {
        QUEUED.set(Duration::ZERO);
        let start = SystemTime::now();
        let (result, span) = self.witness_result(p, start)?;
        if let Some(o) = &self.otel {
            o.emit(&result, &span);
        }
        Ok(result)
    }

    fn witness_result(&self, p: &Value, start: SystemTime) -> Result<(Value, Span), OpError> {
        let began = Instant::now();
        let p: WitnessParams = params(p)?;
        if p.claims.is_none() && p.text.is_none() && p.trace.is_none() {
            return Err(bad("params: one of claims, text, trace is required"));
        }
        let cx = p.context.unwrap_or_default();
        if cx
            .scope
            .as_deref()
            .is_some_and(|s| !(1..=128).contains(&s.len()))
        {
            return Err(bad("params.context.scope: 1 to 128 bytes"));
        }
        let harness = match cx.harness.as_deref() {
            None => Harness::Sdk,
            Some(h) => h
                .parse()
                .map_err(|e| bad(format!("params.context.harness: {e}")))?,
        };
        let tiers = cx.tiers.unwrap_or_else(|| vec![0]);
        if tiers.iter().any(|t| *t > 1) {
            return Err(bad("params.context.tiers: only 0 and 1 exist"));
        }
        let tier1 = tiers.contains(&1);
        let required = match cx.evidence.as_deref() {
            None | Some("observational") => false,
            Some("receipt_required") => true,
            Some(_) => {
                return Err(bad(
                    "params.context.evidence: observational or receipt_required",
                ));
            }
        };
        let operation = cx.operation.filter(|_| required);
        if operation.as_deref().is_some_and(|o| !operation_ok(o)) {
            return Err(bad("params.context.operation: 1 to 64 of A-Za-z0-9._-"));
        }
        let sources = p.sources.unwrap_or_default();
        if !sources.is_empty() && p.text.is_none() {
            return Err(bad("params.sources: needs params.text"));
        }
        if sources.len() > MAX_SOURCES {
            return Err(bad(format!("params.sources: more than {MAX_SOURCES}")));
        }
        if sources.iter().map(|s| s.text.len()).sum::<usize>() > MAX_SOURCE_BYTES {
            return Err(bad("params.sources: more than 4 MiB of text"));
        }
        let names: Vec<String> = sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                s.name
                    .clone()
                    .unwrap_or_else(|| format!("source-{}", i + 1))
            })
            .collect();
        if names
            .iter()
            .any(|n| n.is_empty() || n.chars().count() > 128)
        {
            return Err(bad("params.sources[].name: 1 to 128 characters"));
        }
        // §14.2: an OTLP document is converted first; everything below sees only the §4.1 trace.
        let (raw, converted) = match p.trace {
            Some(t) if withsay_tier0::otel::is_otlp(&t) => {
                let mut c = to_trace(&t, cx.session.as_deref())
                    .map_err(|m| bad(format!("params.trace: {m}")))?;
                (Some(c.trace.take()), Some(c))
            }
            t => (t, None),
        };
        // serde_json without preserve_order: object keys serialise sorted.
        let trace_sha = raw
            .as_ref()
            .map(|t| sha256_hex(&serde_json::to_vec(t).unwrap_or_default()));
        let traced = raw.is_some();
        let trace: Trace = serde_json::from_value(raw.unwrap_or_else(|| json!({})))
            .map_err(|e| bad(format!("params.trace: {e}")))?;
        if trace.calls.len() > MAX_CALLS {
            return Err(bad(format!("params.trace.calls: more than {MAX_CALLS}")));
        }
        let (tools, contracts) = withsay_tier0::split_tools(p.tools.unwrap_or_default());
        let min_evidence = match cx.min_evidence.as_deref() {
            None => None,
            Some(e) => Some(
                Evidence::parse(e)
                    .ok_or_else(|| bad("params.context.min_evidence: E1, E2, E3 or E4"))?,
            ),
        };
        // §17 G14: each result the agent saw is a source, after the app's, within the same limits. A string result of
        // a read may verify a value, and contradict one only when the trace is complete: nothing truncated or pending
        // and every result the agent saw such a read, uncut. One that may hold the agent's own words (a tool that is
        // not a read, a line echoing its arguments, a result that is not a string) only blocks a contradiction.
        // A write's result may only echo what the agent wrote: it is never a source.
        let seen = |c: &withsay_tier0::Call| {
            c.error.is_none()
                && !withsay_tier0::is_report(c)
                && withsay_tier0::effect_of(c, &tools) != Effect::Write
        };
        let mut own: Vec<&str> = Vec::new();
        // (name, text, cut, echo)
        let from_trace: Vec<(String, String, bool, bool)> =
            match (p.trace_sources && traced, &p.text) {
                (true, Some(_)) => trace
                    .calls
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        strings(&c.args, &mut own);
                        if !seen(c) {
                            return None;
                        }
                        let name = format!("trace:{}#{i}", c.tool);
                        // The name is capped as an app source's is; the index stays at its end.
                        let keep = name.chars().count().saturating_sub(128);
                        let name = match keep {
                            0 => name,
                            k => {
                                format!("trace:{}#{i}", c.tool.chars().skip(k).collect::<String>())
                            }
                        };
                        let read = withsay_tier0::effect_of(c, &tools) == Effect::Read;
                        match c.result.as_str() {
                            Some(r) => Some((
                                name,
                                r.to_string(),
                                c.truncated || ground::looks_cut(r),
                                !read || ground::echoes(r, &own),
                            )),
                            // shortcut: only its string leaves are indexed; a numeric leaf ({"growth": 12}) is not seen,
                            // so it keeps the trace partial but cannot block an app source's conflict.
                            None => {
                                let mut leaves = Vec::new();
                                strings(&c.result, &mut leaves);
                                (!leaves.is_empty())
                                    .then(|| (name, leaves.join("\n"), c.truncated, true))
                            }
                        }
                    })
                    .collect(),
                _ => Vec::new(),
            };
        if sources.len() + from_trace.len() > MAX_SOURCES {
            return Err(bad(format!(
                "params.trace_sources: with the trace's results, more than {MAX_SOURCES} sources"
            )));
        }
        if sources.iter().map(|s| s.text.len()).sum::<usize>()
            + from_trace.iter().map(|t| t.1.len()).sum::<usize>()
            > MAX_SOURCE_BYTES
        {
            return Err(bad(
                "params.trace_sources: with the trace's results, more than 4 MiB of text",
            ));
        }
        // Complete: every call the agent saw a result of is a source, and none is cut.
        let complete = trace.coverage == withsay_tier0::Coverage::Full
            && !trace.calls.iter().any(|c| c.truncated || c.pending)
            && from_trace.iter().filter(|t| !t.2 && !t.3).count()
                == trace.calls.iter().filter(|c| seen(c)).count();
        let sha = trace_sha.clone().unwrap_or_default();
        let source = Source {
            harness,
            session: cx
                .session
                .or_else(|| converted.as_ref().and_then(|c| c.session.clone())),
            turn: cx.turn,
            agent_id: cx.agent_id,
            transcript_sha256: trace_sha.clone(),
        };
        let loaded = self.config()?;
        let config = &loaded.config;

        let (structured, mut claims_source, before) = match p.claims {
            Some(c) => (c, "explicit", None),
            None => match withsay_tier0::reported(&trace) {
                Some((c, seq)) => (c, "report_completion", Some(seq)),
                None => (Vec::new(), "none", None),
            },
        };
        if structured.len() > MAX_CLAIMS {
            let what = match before {
                None => "params.claims",
                Some(_) => "report_completion claims",
            };
            return Err(bad(format!("{what}: more than {MAX_CLAIMS}")));
        }
        if structured.is_empty() {
            claims_source = "none"; // becomes "text" below when the text yields claims
        }
        let mut ws: Vec<Witnessed> = Vec::new();
        let mut how: Vec<How> = Vec::new();
        let mut uncovered_text: Vec<Value> = Vec::new();
        for c in &structured {
            let claim = withsay_tier0::to_claim(c, &source, &config.privacy);
            let extra = Extra {
                contracts: &contracts,
                min_evidence,
                distinct: withsay_tier0::wants_distinct(c),
            };
            let obs =
                withsay_tier0::observe_with(&claim, &trace, &tools, &extra, before, false, &sha);
            let (w, h) = tier0(
                extracted(claim, c.text.as_deref().unwrap_or("")),
                obs,
                &config.privacy,
            );
            ws.push(w);
            how.push(h);
        }

        // F11: the report does not cover the whole text. With tier 1 off the text claims are only listed.
        if let Some(text) = p.text.as_deref()
            && !structured.is_empty()
            && !tier1
        {
            uncovered_text = withsay_extract::extract(text, &source, &config.privacy)
                .into_iter()
                .filter(|e| !covered(&structured, e.claim.claim_type))
                .take(MAX_CLAIMS)
                .map(|e| {
                    json!({"type": e.claim.claim_type.as_str(), "excerpt": e.claim.excerpt, "why": "not_in_report"})
                })
                .collect();
        }

        if let Some(text) = p.text.as_deref()
            && (structured.is_empty() || tier1)
        {
            let found = withsay_extract::extract(text, &source, &config.privacy);
            if structured.is_empty() && !found.is_empty() {
                claims_source = "text";
            }
            let probes = if tier1 && self.is_git() {
                withsay_probe::registry(config, &self.ctx.env)
            } else {
                Vec::new()
            };
            let root = self.root()?;
            let dir = withsay_dir(&self.paths);
            // Tier 1 runs the fast probes only, inside the hook's 1.2 s probe budget (§10.2 HookSync).
            let deadline = Instant::now() + Duration::from_millis(1200);
            for ex in found {
                match withsay_probe::select(&probes, &ex.claim) {
                    Some(pr) if pr.cost() == Cost::Slow => {}
                    Some(pr) => {
                        let ctx = ProbeCtx {
                            repo_root: root,
                            withsay_dir: dir.as_deref(),
                            config,
                            session: source.session.as_deref(),
                            offline: false,
                            deadline,
                        };
                        let mut r = probe_claim(Some(pr), &ex.claim, &ctx);
                        let level = probe_evidence(pr.kind(), r.verdict);
                        // A VERIFIED below the asked-for level is no confirmation (decided before it is recorded).
                        let below = r.verdict == Verdict::Verified
                            && min_evidence.is_some_and(|min| level < min);
                        if below {
                            r.verdict = Verdict::Unverifiable;
                            r.reason = format!(
                                "the evidence is {}, below the minimum asked for",
                                level.as_str()
                            );
                            r.state = step(
                                step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted),
                                pipeline::event_for(r.verdict),
                            );
                        }
                        let mut ex = ex;
                        ex.claim.state = r.state;
                        ws.push(witnessed(
                            ex,
                            Some(pr.kind().into()),
                            r.verdict,
                            r.reason,
                            r.probe,
                        ));
                        how.push(How {
                            tier: 1,
                            evidence: Some(level.as_str().into()),
                            reason_code: below.then(|| "evidence_below_minimum".into()),
                            ..How::default()
                        });
                    }
                    None => {
                        let extra = Extra {
                            contracts: &contracts,
                            min_evidence,
                            distinct: false,
                        };
                        let obs = withsay_tier0::observe_with(
                            &ex.claim, &trace, &tools, &extra, None, true, &sha,
                        );
                        let (w, h) = tier0(ex, obs, &config.privacy);
                        ws.push(w);
                        how.push(h);
                    }
                }
            }
        }

        // §16.2 step 3b: source grounding, whenever sources are supplied.
        let docs: Vec<ground::Doc> = sources
            .iter()
            .zip(&names)
            .map(|(s, name)| ground::Doc {
                name,
                text: &s.text,
                origin: ground::Origin::App,
            })
            .chain(
                from_trace
                    .iter()
                    .map(|(name, text, cut, echo)| ground::Doc {
                        name,
                        text,
                        origin: match echo {
                            true => ground::Origin::Echo,
                            false => ground::Origin::Trace {
                                conflicts: complete,
                                cut: *cut,
                            },
                        },
                    }),
            )
            .collect();
        if let (false, Some(text)) = (docs.is_empty(), p.text.as_deref()) {
            let found = ground::claims(text);
            if found.len() > MAX_CLAIMS {
                return Err(bad(format!(
                    "text: more than {MAX_CLAIMS} groundable values"
                )));
            }
            if claims_source == "none" && !found.is_empty() {
                claims_source = "text";
            }
            let ix = ground::index(&docs);
            let inputs = ground::inputs(&docs, &config.privacy);
            for g in &found {
                let claim = ground::to_claim(g, &source, &config.privacy);
                let obs = ground::observe(g, &ix, &inputs);
                let (w, h) = tier0(extracted(claim, &g.excerpt), obs, &config.privacy);
                ws.push(w);
                how.push(h);
            }
        }

        if let Some(operation) = &operation {
            for w in &mut ws {
                if let Some(o) = w.probe.as_mut().and_then(|p| p.observed.as_object_mut()) {
                    o.insert("operation".into(), json!(operation));
                }
            }
        }
        let (queued, from) = (QUEUED.get(), Instant::now());
        // Nothing to record is not a failure to record.
        let failed = match ws.is_empty() {
            true => None,
            false => self.record(&loaded, &source, &mut ws, required).err(),
        };
        let recording = from.elapsed().saturating_sub(QUEUED.get() - queued);
        let recorded = !ws.is_empty() && failed.is_none();
        let blocked: Vec<Blocked> = ws
            .iter()
            .filter(|w| config.policy.block_stop_on.contains(&w.verdict))
            .map(|w| Blocked {
                excerpt: w.extracted.claim.excerpt.clone(),
                reason: w.reason.clone(),
                index: w.appended.as_ref().map(|a| a.index),
            })
            .collect();
        let verdicts: Vec<Value> = ws.iter().zip(&how).map(verdict_json).collect();
        let mut result = json!({
            "verdicts": verdicts,
            "contradicted": ws.iter().any(|w| w.verdict == Verdict::Contradicted),
            "instruction": (!blocked.is_empty()).then(|| render::block_reason(&blocked)),
            "recorded": recorded,
            "claims_source": claims_source,
            "trace_sha256": trace_sha,
        });
        if let (true, Some(kind)) = (required, failed) {
            result["record_error"] = json!(kind);
        }
        if !uncovered_text.is_empty() {
            result["uncovered_text"] = json!(uncovered_text);
        }
        if let Some(c) = &converted {
            result["otel"] = json!({
                "semconv": withsay_tier0::otel::SEMCONV, "spans": c.spans,
                "calls": trace.calls.len(), "coverage": trace.coverage.as_str(), "notes": c.notes,
            });
        }
        if let Some(text) = p.text.as_deref().or(p.guard_text.as_deref()) {
            self.witness_guard(&loaded, &source, text, cx.scope.as_deref(), &mut result);
        }
        if cx.timing == Some(true) {
            // `check_ms` is everything that was neither waiting for the ledger nor writing it.
            let queued = QUEUED.get();
            let check = began.elapsed().saturating_sub(queued + recording);
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            result["timing"] = json!({
                "queue_ms": ms(queued), "check_ms": ms(check), "record_ms": ms(recording),
            });
        }
        let span = Span {
            start,
            harness: harness.as_str(),
            session: source.session,
            turn: source.turn,
            agent_id: source.agent_id,
            coverage: traced.then(|| trace.coverage.as_str()),
            trace_id: converted.as_ref().and_then(|c| c.trace_id.clone()),
            parent: converted.and_then(|c| c.root_span_id),
        };
        Ok((result, span))
    }

    /// §5.4 step 5. Any failure (not initialised, lock busy, io) leaves the verdicts unrecorded; the error is its
    /// kind, the reply's `record_error` (§21.2).
    fn record(
        &self,
        loaded: &Loaded,
        source: &Source,
        ws: &mut [Witnessed],
        replay: bool,
    ) -> Result<(), &'static str> {
        let dir = withsay_dir(&self.paths).ok_or("not_initialised")?;
        let signer = Signer::load(&self.paths.key_dir).map_err(|_| "key")?;
        let _g = lock();
        Ledger::open(&dir)
            .and_then(|mut ledger| {
                pipeline::record(
                    &mut ledger,
                    &signer,
                    Duration::from_secs(1),
                    &loaded.config_sha256,
                    source.session.as_deref(),
                    ws,
                    &may_withdraw,
                    replay,
                )
            })
            .map_err(|e| {
                eprintln!("withsay serve: not recorded: {e}");
                match e {
                    LedgerError::NotInitialised => "not_initialised",
                    LedgerError::Locked => "locked",
                    LedgerError::Corrupt(_) => "corrupt",
                    LedgerError::Key(_) => "key",
                    LedgerError::Io(_) => "io",
                    LedgerError::Index(_) => "index",
                }
            })
    }

    /// §21.2: what each asked-for verdict receipt says.
    fn receipt_get(&self, p: &Value) -> Result<Value, OpError> {
        let p: ReceiptGetParams = params(p)?;
        if p.receipts.len() > MAX_CLAIMS {
            return Err(bad(format!("params.receipts: more than {MAX_CLAIMS}")));
        }
        let _g = lock();
        let (_, ledger) = self.ledger()?;
        let rows = ledger.verdicts_by_receipt(&p.receipts).map_err(internal)?;
        let receipts: serde_json::Map<String, Value> = rows
            .into_iter()
            .filter_map(|r| {
                let c = r.claim?;
                let observed = |k: &str| r.observed.as_ref().and_then(|o| o.get(k));
                let v = json!({
                    "index": r.index, "claim_sha256": c.text_sha256, "session": c.source.session,
                    "operation": observed("operation"), "trace_sha256": c.source.transcript_sha256,
                    "recorded_at": r.created_at, "verdict": r.verdict, "evidence": observed("evidence"),
                });
                Some((r.hash, v))
            })
            .collect();
        let missing: Vec<&String> = p
            .receipts
            .iter()
            .filter(|h| !receipts.contains_key(*h))
            .collect();
        Ok(json!({"receipts": receipts, "missing": missing}))
    }

    /// §21.3: signs what a host reports about the delivery of one `receipt_required` operation.
    fn delivery_ack(&self, p: &Value) -> Result<Value, OpError> {
        let p: DeliveryAckParams = params(p)?;
        if !operation_ok(&p.operation) {
            return Err(bad("params.operation: 1 to 64 of A-Za-z0-9._-"));
        }
        let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if p.response_sha256.len() != 64 || !p.response_sha256.bytes().all(hex) {
            return Err(bad("params.response_sha256: 64 lowercase hex digits"));
        }
        if p.sink.is_empty() || p.sink.chars().count() > 128 {
            return Err(bad("params.sink: 1 to 128 characters"));
        }
        if !["delivered", "failed", "mismatch"].contains(&p.outcome.as_str()) {
            return Err(bad("params.outcome: delivered, failed or mismatch"));
        }
        let loaded = self.config()?;
        let (_, signer) = self
            .initialised()
            .ok_or_else(|| internal("withsay is not initialised here (run withsay init)"))?;
        let _g = lock();
        let (_, mut ledger) = self.ledger()?;
        let mut wr = ledger
            .writer(&signer, Duration::from_secs(1))
            .map_err(internal)?;
        // What makes two acknowledgements the same one.
        let key = json!([p.operation, p.sink, p.response_sha256, p.outcome]);
        let key = sha256_hex(key.to_string().as_bytes());
        let reply = |index: u64, receipt: &str| json!({"receipt": receipt, "index": index, "display": display_id(index)});
        let signed = wr.of_operation(&p.operation).map_err(internal)?;
        let same = signed.iter().find(|(_, _, s)| {
            s.probe
                .as_ref()
                .is_some_and(|x| x.observed["rule"] == "delivery_acked")
                && s.claim.as_ref().is_some_and(|c| c.text_sha256 == key)
        });
        if let Some((index, receipt, _)) = same {
            let mut r = reply(*index, receipt);
            r["replayed"] = json!(true);
            return Ok(r);
        }
        // As a delivery report does, the receipt takes the probe kind of the one it speaks about.
        let (earliest, kind) = signed
            .iter()
            .find_map(|(_, _, s)| Some((s.claim.as_ref()?, s.probe.as_ref()?.kind.clone())))
            .ok_or_else(|| {
                op_err(
                    "invalid_state",
                    "no receipt was recorded for this operation",
                )
            })?;
        let privacy = &loaded.config.privacy;
        let sink = redact_excerpt(&p.sink, privacy);
        let claim = Claim {
            id: new_id(),
            claim_type: earliest.claim_type,
            text_sha256: key,
            excerpt: redact_excerpt(&format!("delivery {} to {}", p.outcome, p.sink), privacy),
            hedged: false,
            object: ClaimObject::default(),
            source: earliest.source.clone(),
            extracted_by: format!("delivery@{}", withsay_core::VERSION),
            state: step(
                step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted),
                pipeline::event_for(Verdict::Unverifiable),
            ),
        };
        let probe = ProbeRecord {
            kind,
            version: format!("withsay {}", withsay_core::VERSION),
            inputs: json!({"operation": p.operation}),
            observed: json!({
                "rule": "delivery_acked", "operation": p.operation, "response_sha256": p.response_sha256,
                "sink": sink, "outcome": p.outcome, "reported": "by the host; not observed",
            }),
            started: now_rfc3339(),
            duration_ms: 0,
        };
        let a = wr
            .append(&ReceiptBody::Verdict {
                claim,
                probe: Some(probe),
                verdict: Verdict::Unverifiable,
                reason: "delivery reported by the host; not observed".into(),
            })
            .map_err(internal)?;
        wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
        Ok(reply(a.index, &a.receipt))
    }

    // ------------------------------------------------------------ errata, reasserts

    /// Active errata, newest first; with a session, only those whose claim came from it.
    fn errata_in_scope(
        &self,
        ledger: &Ledger,
        session: Option<&str>,
    ) -> Result<Vec<ErratumRow>, OpError> {
        let rows = ledger.index().active_errata().map_err(internal)?;
        let Some(s) = session else { return Ok(rows) };
        let mut out = Vec::new();
        for r in rows {
            let row = ledger
                .index()
                .claim(&r.erratum.claim_id)
                .map_err(internal)?;
            if row
                .and_then(|r| r.claim)
                .and_then(|c| c.source.session)
                .as_deref()
                == Some(s)
            {
                out.push(r);
            }
        }
        Ok(out)
    }

    fn errata(&self, p: &Value) -> Result<Value, OpError> {
        let p: ErrataParams = params(p)?;
        if p.snapshot
            && let (Some(s), Some(dir), true) =
                (&p.session, withsay_dir(&self.paths), self.is_git())
            && withsay_probe::snapshot::load(&dir, s).is_err()
        {
            // D13 parity; a snapshot failure only leaves file claims UNVERIFIABLE.
            let _ = withsay_probe::snapshot::take(self.root()?, &dir, s);
        }
        let _g = lock();
        let (_, ledger) = self.ledger()?;
        let rows = self.errata_in_scope(&ledger, p.session.as_deref())?;
        let privacy = self.config()?.config.privacy;
        let mut out = json!({
            "errata": rows.iter().map(erratum_json).collect::<Vec<_>>(),
            "text": render::errata_text(&cmd::erratum_lines(&rows), Some(1500)),
        });
        // Only when a withholding is active: a result without one is as it was.
        let notices = crate::unlearn::notices(ledger.index(), &privacy);
        if !notices.is_empty() {
            out["notices"] = json!(notices);
        }
        if let Some(ids) = &p.ids {
            if ids.len() > MAX_CLAIMS {
                return Err(bad(format!("params.ids: more than {MAX_CLAIMS}")));
            }
            let mut named = Vec::new();
            for id in ids {
                if let Some(r) = ledger.index().erratum(id).map_err(internal)? {
                    named.push(erratum_json(&r));
                }
            }
            out["named"] = json!(named);
        }
        Ok(out)
    }

    fn reasserts(&self, p: &Value) -> Result<Value, OpError> {
        let p: ReassertsParams = params(p)?;
        let _g = lock();
        let (_, ledger) = self.ledger()?;
        let rows: Vec<ErratumRow> = self
            .errata_in_scope(&ledger, p.session.as_deref())?
            .into_iter()
            .filter(|e| !e.excerpt.starts_with("sha256:"))
            .collect();
        let needles: Vec<&str> = rows.iter().map(|e| e.excerpt.as_str()).collect();
        let mut hits: Vec<&ErratumRow> = withsay_trace::reasserts_all(&p.text, &needles)
            .into_iter()
            .map(|i| &rows[i])
            .collect();
        hits.sort_by(|a, b| a.erratum.erratum_id.cmp(&b.erratum.erratum_id));
        let errata: Vec<Value> = hits.iter().map(|r| erratum_json(r)).collect();
        let mut out = json!({ "erratum": errata.first() });
        // W3: only when something is re-asserted, so a reply without a hit is as it was.
        if !errata.is_empty() {
            out["errata"] = json!(errata);
        }
        Ok(out)
    }

    // ------------------------------------------------------------ strike, unstrike, trace

    fn strike(&self, p: &Value) -> Result<Value, OpError> {
        let p: StrikeParams = params(p)?;
        let loaded = self.config()?;
        let policy = loaded.config.policy.strike;
        if policy == StrikePolicy::Off {
            return Err(op_err("invalid_state", "policy.strike is off"));
        }
        let _g = lock();
        let (dir, mut ledger) = self.ledger()?;
        let (row, claim) = claim_row(&ledger, &p.claim_id)?;
        if row.verdict != Some(Verdict::Contradicted) {
            return Err(op_err(
                "invalid_state",
                "only a CONTRADICTED claim can be struck",
            ));
        }
        let erow = ledger
            .index()
            .erratum_for_claim(&claim.id)
            .map_err(internal)?
            .filter(|e| e.erratum.status == ErratumStatus::Active)
            .ok_or_else(|| op_err("invalid_state", "the claim has no active erratum"))?;
        if p.receipt
            .as_ref()
            .is_some_and(|r| *r != erow.erratum.receipt)
        {
            return Err(op_err(
                "invalid_state",
                "receipt is not the erratum's cited receipt",
            ));
        }
        let sp = cmd::plan_strike(
            &self.ctx,
            &self.paths,
            &loaded.config,
            &dir,
            &ledger,
            claim,
            erow,
        )
        .map_err(fail)?;
        let plans: Vec<Value> = sp.plans.iter().map(plan_json).collect();
        if !p.apply && policy != StrikePolicy::Auto {
            return Ok(
                json!({"erratum_id": sp.eid, "applied": false, "plans": plans,
                             "locations": [], "receipt": null}),
            );
        }
        let s = cmd::apply_strike(&self.ctx, &self.paths, &loaded, &dir, &mut ledger, &sp)
            .map_err(fail)?;
        Ok(
            json!({"erratum_id": sp.eid, "applied": true, "plans": plans,
                  "locations": s.locations, "receipt": s.receipt}),
        )
    }

    fn unstrike(&self, p: &Value) -> Result<Value, OpError> {
        let p: UnstrikeParams = params(p)?;
        let loaded = self.config()?;
        let _g = lock();
        let (dir, mut ledger) = self.ledger()?;
        let (_, claim) = claim_row(&ledger, &p.claim_id)?;
        let erow = ledger
            .index()
            .erratum_for_claim(&claim.id)
            .map_err(internal)?
            .ok_or_else(|| op_err("not_found", format!("no erratum for claim {}", claim.id)))?;
        if erow.erratum.status != ErratumStatus::Active {
            return Err(op_err(
                "invalid_state",
                format!("{} is already withdrawn", erow.erratum.erratum_id),
            ));
        }
        let (undo, a) =
            cmd::withdraw_erratum(&self.paths, &loaded, &dir, &mut ledger, &erow, &p.reason)
                .map_err(fail)?;
        let undo = undo.unwrap_or_default();
        let restored: Vec<String> = undo
            .restored
            .iter()
            .chain(&undo.identical)
            .map(|p| p.display().to_string())
            .collect();
        let not_restored: Vec<Value> = undo
            .not_restored
            .iter()
            .map(|(p, why)| json!({"path": p.display().to_string(), "why": why}))
            .collect();
        Ok(
            json!({"erratum_id": erow.erratum.erratum_id, "restored": restored,
                  "not_restored": not_restored, "receipt": a.receipt}),
        )
    }

    fn trace(&self, p: &Value) -> Result<Value, OpError> {
        let p: ClaimParam = params(p)?;
        let loaded = self.config()?;
        let _g = lock();
        let (dir, ledger) = self.ledger()?;
        let (_, claim) = claim_row(&ledger, &p.claim_id)?;
        let (occs, _) = cmd::trace_claim(
            &self.ctx,
            &self.paths,
            &loaded.config,
            &dir,
            &ledger,
            &claim,
        )
        .map_err(fail)?;
        Ok(json!({"occurrences": occs, "editable": cmd::editable(&occs)}))
    }

    fn health(&self) -> Result<Value, OpError> {
        let (_, signer) = self
            .initialised()
            .ok_or_else(|| internal("withsay is not initialised here (run withsay init)"))?;
        let profile = self.config()?.config.profile.as_str(); // read before the ledger lock is taken
        let mut seen = self.unresolved.lock().unwrap_or_else(|e| e.into_inner());
        let _g = lock();
        let (_, ledger) = self.ledger()?;
        // §21.5: counts and an age, never a name. A decision is unresolved while the newest receipt of one of
        // the claims of its operation (§21.2) says UNVERIFIABLE.
        let (unresolved, since) = ledger.unresolved(&mut seen).map_err(internal)?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let age = since
            .and_then(|t| parse_rfc3339(&t))
            .map(|t| (now - t).max(0));
        let (connections, pending) = crate::serve::connections();
        let mut capabilities = vec![
            "evidence_levels",
            "tool_contracts",
            "min_evidence",
            "reasserts_all",
            "errata_named",
            "uncovered_text",
            "delivery_report",
            "version_guard",
            "receipt_required",
            "status_contract",
            "delivery_ack",
            "request_bounds",
        ];
        capabilities.extend_from_slice(crate::unlearn::CAPABILITIES);
        Ok(json!({
            "version": withsay_core::VERSION,
            "protocol": 1,
            "root": self.root()?.display().to_string(),
            "origin": ledger.origin().trim(),
            "ledger_size": ledger.size(),
            "key_id": signer.public().key_id(),
            "tiers": if self.is_git() { vec![0, 1] } else { vec![0] },
            "capabilities": capabilities,
            "ledger_wait_ms": ledger_wait(),
            "profile": profile,
            "load": {
                "connections": connections,
                "pending": pending,
                "unresolved": {"count": unresolved, "oldest_age_s": age},
            },
        }))
    }
}

/// F12: a tier-0 VERIFIED withdraws only an erratum whose cited receipt is itself tier 0, and
/// (F15) whose claim came from the same session: another session's trace says nothing about it.
fn may_withdraw(index: &Index, w: &Witnessed, row: &ErratumRow) -> bool {
    // F12 / G8: a tier-0 or grounding VERIFIED withdraws only an erratum its own kind raised, in its session.
    let kind = match w.probe.as_ref().map(|p| p.kind.as_str()) {
        // §19 R13: a revocation check never withdraws an erratum, whatever its verdict.
        Some(revoke::KIND | withsay_unlearn::KIND) => return false,
        Some(k @ (KIND | ground::KIND)) => k,
        _ => return true,
    };
    index
        .claim(&row.erratum.claim_id)
        .ok()
        .flatten()
        .is_some_and(|r| {
            r.hash == row.erratum.receipt
                && r.probe_kind.as_deref() == Some(kind)
                && r.claim
                    .is_some_and(|c| c.source.session == w.extracted.claim.source.session)
        })
}

fn claim_row(ledger: &Ledger, id: &str) -> Result<(ReceiptRow, Claim), OpError> {
    let nf = || op_err("not_found", format!("no claim {id}"));
    match ledger.index().claim(id) {
        Ok(Some(r)) => {
            let c = r.claim.clone().ok_or_else(nf)?;
            Ok((r, c))
        }
        Ok(None) => Err(nf()),
        // The index reports an ambiguous prefix only as text.
        Err(LedgerError::Index(m)) if m.contains("ambiguous") => Err(op_err("not_found", m)),
        Err(e) => Err(internal(e)),
    }
}

fn extracted(claim: Claim, sentence: &str) -> Extracted {
    Extracted {
        claim,
        sentence: 0,
        sentence_text: sentence.into(),
        rule: "report",
    }
}

fn witnessed(
    extracted: Extracted,
    probe_kind: Option<String>,
    verdict: Verdict,
    reason: String,
    probe: Option<ProbeRecord>,
) -> Witnessed {
    Witnessed {
        extracted,
        probe_kind,
        verdict,
        reason,
        appended: None,
        erratum_id: None,
        repeat: false,
        replayed: false,
        probe,
    }
}

fn tier0(mut ex: Extracted, mut obs: Observation, privacy: &Privacy) -> (Witnessed, How) {
    // §2.4 rule 4: matching used the raw fields; what is stored is redacted and capped like the excerpt.
    let red = |f: &mut Option<String>| {
        if let Some(s) = f {
            *s = redact_excerpt(s, privacy);
        }
    };
    let o = &mut ex.claim.object;
    for f in [
        &mut o.verb,
        &mut o.noun,
        &mut o.id,
        &mut o.tool,
        &mut o.value,
    ] {
        red(f);
    }
    match &mut obs.observed {
        Observed::Trace { tool, error, .. } => {
            red(tool);
            red(error);
        }
        Observed::Ground { claimed, found, .. } => {
            *claimed = redact_excerpt(claimed, privacy);
            red(found);
        }
        _ => {}
    }
    let obs = &obs;
    let v = decide(&ex.claim, obs);
    let why = reason(&ex.claim, obs, v);
    let pending = step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted);
    ex.claim.state = step(pending, pipeline::event_for(v));
    let how = match &obs.observed {
        Observed::Trace {
            rule,
            evidence,
            identity,
            reason_code,
            ..
        } => How {
            rule: Some(rule.as_str()),
            evidence: evidence.clone(),
            identity: identity.clone(),
            reason_code: reason_code.clone(),
            ..How::default()
        },
        Observed::Ground { rule, .. } => How {
            rule: Some(rule.as_str()),
            ..How::default()
        },
        _ => How::default(),
    };
    let w = witnessed(
        ex,
        Some(obs.kind.clone()),
        v,
        why,
        Some(ProbeRecord::from(obs)),
    );
    (w, how)
}

fn verdict_json((w, h): (&Witnessed, &How)) -> Value {
    let c = &w.extracted.claim;
    let a = w.appended.as_ref();
    let mut v = json!({
        "claim_id": c.id, "type": c.claim_type.as_str(), "excerpt": c.excerpt,
        "verdict": w.verdict, "reason": w.reason, "rule": h.rule,
        "tier": h.tier, "probe": w.probe_kind,
        "receipt": a.map(|a| &a.receipt), "index": a.map(|a| a.index),
        "display": a.map(|a| display_id(a.index)),
        "erratum_id": w.erratum_id, "repeat": w.repeat,
    });
    if w.replayed {
        v["replayed"] = json!(true);
    }
    // W2: left out, not null, when there is nothing to say.
    for (k, f) in [
        ("evidence", &h.evidence),
        ("identity", &h.identity),
        ("reason_code", &h.reason_code),
    ] {
        if let Some(f) = f {
            v[k] = json!(f);
        }
    }
    v
}

/// F11: a text claim a structured claim of a compatible type speaks for: the same action named by its verb.
fn covered(structured: &[StructuredClaim], ty: ClaimType) -> bool {
    let stems: &[&str] = match ty {
        ClaimType::GitCommit => &["commit"],
        ClaimType::GitPush => &["push"],
        ClaimType::FileWrite => &[
            "write", "wrote", "written", "update", "edit", "save", "create", "modify", "append",
            "replace", "rename", "move", "upload",
        ],
        ClaimType::TestPass => &["test", "tested", "testing", "run", "ran", "running"],
        ClaimType::PrOpen => &["open", "create", "submit"],
        ClaimType::PrMerge => &["merge"],
        ClaimType::PkgPublish => &["publish", "upload"],
        ClaimType::DeployLive => &["deploy", "publish", "trigger"],
        _ => &[],
    };
    // `verb_class` gives an unclassified verb back as the lower-cased word (`tested`, `ran`, `wrote`).
    structured
        .iter()
        .any(|s| stems.contains(&withsay_tier0::verb_class(&s.verb).1.as_str()))
}

fn erratum_json(r: &ErratumRow) -> Value {
    json!({
        "erratum_id": r.erratum.erratum_id, "claim_id": r.erratum.claim_id,
        "excerpt": r.excerpt, "reason": r.reason, "date": r.date,
        "receipt": r.erratum.receipt, "display": display_id(r.receipt_index),
        "text": r.erratum.text,
    })
}

fn plan_json(p: &withsay_strike::Plan) -> Value {
    use withsay_strike::Plan;
    let (kind, locator) = match p {
        Plan::Edit(e) => ("edit", e.path.display().to_string()),
        Plan::GitNote { commit, .. } => ("git_note", commit.clone()),
        Plan::PrComment { slug, number, .. } => ("pr_comment", format!("{slug}#{number}")),
        Plan::InjectOnly { occurrence } => ("inject_only", occurrence.locator.clone()),
        Plan::Skipped { occurrence, .. } => ("skipped", occurrence.locator.clone()),
    };
    json!({"kind": kind, "locator": locator, "preview": withsay_strike::preview(p)})
}

// ---------------------------------------------------------------- `withsay mcp` (§9)

/// §17 G13: `--source NAME=PATH`, read once, within §16.2's limits; anything else is a usage error.
fn mcp_sources(args: &[String]) -> Result<Vec<(String, String)>, Fail> {
    if args.len() > MAX_SOURCES {
        return Err(cmd::usage(format!("--source: more than {MAX_SOURCES}")));
    }
    let mut out = Vec::new();
    for a in args {
        let Some((name, path)) = a.split_once('=') else {
            return Err(cmd::usage(format!("--source {a}: expected NAME=PATH")));
        };
        if name.is_empty() || name.chars().count() > 128 || path.is_empty() {
            return Err(cmd::usage(format!(
                "--source {a}: NAME is 1 to 128 characters"
            )));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| cmd::usage(format!("--source {name}: {path}: {e}")))?;
        out.push((name.to_string(), text));
    }
    if out.iter().map(|s| s.1.len()).sum::<usize>() > MAX_SOURCE_BYTES {
        return Err(cmd::usage("--source: more than 4 MiB of text"));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub fn mcp(
    ctx: &Ctx,
    session: Option<String>,
    read: Vec<String>,
    write: Vec<String>,
    sources: &[String],
    withhold: bool,
    otel: &otel::Args,
    upstream: Vec<String>,
) -> Out {
    let session = match session {
        // It names a file under .withsay/mcp/.
        Some(s)
            if s.is_empty()
                || s.len() > 128
                || s.starts_with('.')
                || s.contains(['/', '\\', '\0']) =>
        {
            return Err(cmd::usage("--session must be a plain name"));
        }
        Some(s) => s,
        None => format!("mcp-{}", &sha256_hex(upstream.join("\0").as_bytes())[..16]),
    };
    let sources = mcp_sources(sources)?;
    let mut engine = Engine::new(ctx)?;
    engine.otel = Sinks::open(otel)?;
    let init = engine.initialised().map(|(dir, _)| dir);
    let history = match &init {
        Some(dir) => {
            let d = dir.join("mcp");
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            // Private: the history holds tool arguments and results.
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(&d).map_err(cmd::internal)?;
            Some(d.join(format!("{session}.jsonl")))
        }
        None => {
            eprintln!("withsay mcp: not initialised here; forwarding only");
            None
        }
    };
    let opts = withsay_mcp::Options {
        upstream,
        session,
        history,
        read,
        write,
        sources,
        withhold,
    };
    let mut witness = |params: Value| -> Result<Value, String> {
        if init.is_none() {
            return Err("not initialised".into());
        }
        // §17 G13: grounding the report's sentences must never cost the report its tier-0 check.
        engine
            .witness(&params)
            .or_else(|e| match params.as_object() {
                Some(o) if o.contains_key("sources") => {
                    let mut plain = o.clone();
                    plain.remove("sources");
                    plain.remove("text");
                    engine.witness(&Value::Object(plain)).map_err(|e| e.message)
                }
                _ => Err(e.message),
            })
    };
    // `--withhold` (U17): the unlearn_scan op, site tool_result; the proxy puts the placeholder over the spans.
    let scan_session = opts.session.clone();
    let mut scan = |texts: &[String]| -> Result<Vec<withsay_mcp::Span>, String> {
        if init.is_none() {
            return Err("not initialised".into());
        }
        let r = engine
            .unlearn_scan(&json!({"texts": texts, "session": scan_session, "site": "tool_result"}))
            .map_err(|e| e.message)?;
        Ok(r["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| {
                Some(withsay_mcp::Span {
                    text: h["text"].as_u64()? as usize,
                    range: (
                        h["range"][0].as_u64()? as usize,
                        h["range"][1].as_u64()? as usize,
                    ),
                    id: h["id"].as_str()?.to_owned(),
                })
            })
            .collect())
    };
    let res = withsay_mcp::run_with_scan(
        &opts,
        std::io::stdin(),
        std::io::stdout(),
        &mut witness,
        Some(&mut scan),
    )
    .map_err(|e| Fail(exit::INTERNAL, format!("mcp: {e}")));
    if let Some(o) = engine.otel.take() {
        o.finish(Duration::from_secs(1));
    }
    res
}

#[cfg(test)]
mod wait_tests {
    use super::*;

    #[test]
    fn a_blocked_acquisition_is_counted_and_timed() {
        let held = lock();
        let n = |k: &str| ledger_wait()[k].as_f64().unwrap();
        let (count, total, acquired) = (n("count"), n("total"), n("acquired"));
        let waiter = std::thread::spawn(|| drop(lock()));
        std::thread::sleep(Duration::from_millis(60));
        drop(held);
        waiter.join().unwrap();
        // Other tests of this process may wait too, so only lower bounds hold.
        assert!(n("count") >= count + 1.0);
        assert!(n("total") >= total + 50.0, "{}", ledger_wait());
        assert!(n("max") >= 50.0 && n("max") <= n("total"));
        assert!(n("acquired") >= acquired + 1.0);
    }
}
