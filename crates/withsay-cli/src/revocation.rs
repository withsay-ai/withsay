//! The `revocation_check` op and `withsay revocation-check` (frameworks.md §19). The daemon scans
//! what the caller supplied for the withdrawn source's markers and signs one receipt per tested route.
//! Nothing is blocked or repaired: no erratum is created, and `pipeline::record` is not used.

use crate::cmd::{self, Ctx, Fail, Out};
use crate::engine::{Context, Engine, OpError, bad, internal, lock, op_err, params};
use crate::pipeline::{event_for, step};
use crate::render::{self, Line};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Read;
use std::time::Duration;
use withsay_core::{
    Claim, ClaimEvent, ClaimObject, ClaimState, ClaimType, Harness, Privacy, ProbeRecord,
    ReceiptBody, Source, VERSION, Verdict, exit, new_id, now_rfc3339, redact_excerpt, sha256_hex,
};
use withsay_ledger::Ledger;
use withsay_tier0::revoke::{
    self, Declared, Item, NEVER_OBSERVED, Outcome, Payload, Route, Rule, SourceRef,
};

const MAX_ROUTES: usize = 8;
const MAX_ITEMS: usize = 2000;
const MAX_QUERIES: usize = 64;
const MAX_UNOBSERVED: usize = 32;
const MAX_TEXT: usize = 4 << 20;
const MAX_HITS: usize = 64;
const MAX_EVIDENCE: usize = 16;

const STATEMENT_LEAK: &str = "the withdrawn source was found on a tested route";
const STATEMENT_NOT_OBSERVED: &str =
    "not observed on the tested routes; this does not show the source is gone";
const STATEMENT_INCOMPLETE: &str = "at least one route was not tested or could not be checked";

// Unknown fields are refused on every struct of this op (a misspelt `unobserved` must not read as
// an empty list), but not on the shared `Context`, which other ops read too.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    withdrawal: WithdrawalP,
    #[serde(default)]
    control: Option<ControlP>,
    routes: Vec<RouteP>,
    #[serde(default)]
    unobserved: Vec<String>,
    #[serde(default)]
    context: Option<Context>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceP {
    id: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
}

impl SourceP {
    fn as_ref(&self) -> SourceRef<'_> {
        SourceRef {
            id: &self.id,
            text: self.text.as_deref(),
            sha256: self.sha256.as_deref(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WithdrawalP {
    source: SourceP,
    markers: Vec<String>,
    tenant: String,
    #[serde(default)]
    purpose: Option<String>,
    #[serde(default)]
    by: Option<String>,
    effective: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlP {
    source: SourceP,
    markers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum RouteP {
    Retrieval {
        name: String,
        #[serde(default)]
        queries: Vec<String>,
        #[serde(default)]
        items: Vec<Item>,
        #[serde(default)]
        complete: bool,
    },
    Resume {
        name: String,
        checkpoint_b64: String,
    },
}

impl RouteP {
    fn name(&self) -> &str {
        match self {
            RouteP::Retrieval { name, .. } | RouteP::Resume { name, .. } => name,
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            RouteP::Retrieval { .. } => "retrieval",
            RouteP::Resume { .. } => "resume",
        }
    }
}

/// A caller's string for a terminal: control characters (C1 included) as escapes.
fn shown(s: &str) -> String {
    s.chars()
        .map(|c| match c.is_control() {
            true => c.escape_default().to_string(),
            false => c.to_string(),
        })
        .collect()
}

fn chars_between(s: &str, lo: usize, hi: usize) -> bool {
    (lo..=hi).contains(&s.chars().count())
}

fn lines(items: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    items.into_iter().fold(String::new(), |mut s, x| {
        s.push_str(x.as_ref());
        s.push('\n');
        s
    })
}

/// A claim's identity (R12): version, tenant, purpose and route, never normalised.
fn identity(ty: ClaimType, id: &str, sha: &str, w: &WithdrawalP, kind: &str, name: &str) -> String {
    sha256_hex(
        format!(
            "{}\n{id}\n{sha}\n{}\n{}\n{kind}\n{name}",
            ty.as_str(),
            w.tenant,
            w.purpose.as_deref().unwrap_or("")
        )
        .as_bytes(),
    )
}

/// What the check knows about one source, as a receipt holds it.
struct Src<'a> {
    id: &'a str,
    sha: String,
    bytes: Option<usize>,
}

fn source_json(s: &Src, privacy: &Privacy) -> Value {
    json!({"id": redact_excerpt(s.id, privacy), "sha256": s.sha, "bytes": s.bytes})
}

/// With a salt (a withholding's verify, unlearn.md U20) the hash is the salted `h` of the folded marker.
fn markers_json(markers: &[String], salt: Option<&[u8; 32]>) -> Value {
    markers
        .iter()
        .map(|m| {
            let (sha256, chars) = revoke::marker_digest(m);
            let sha256 = match salt {
                Some(s) => withsay_unlearn::hs(s, &revoke::fold(m)),
                None => sha256,
            };
            json!({"sha256": sha256, "chars": chars})
        })
        .collect()
}

impl Engine {
    /// §19.2. Parses, checks every limit, then (and only then) writes the receipts and one checkpoint.
    pub(crate) fn revocation_check(&self, p: &Value) -> Result<Value, OpError> {
        self.revocation_check_with(p, None)
    }

    /// `revocation_check`, optionally for a withholding: `(salt, ref)` makes every marker hash of the withdrawn
    /// source the salted one and records `ref` as `inputs.withdrawal.ref`; the third value says the caller already checked the
    /// markers against the subject text it holds (the receipt then carries no "not checked" caveat). `None` is the
    /// plain check, byte for byte.
    pub(crate) fn revocation_check_with(
        &self,
        p: &Value,
        withholding: Option<(&[u8; 32], &str, bool)>,
    ) -> Result<Value, OpError> {
        let p: Params = params(p)?;
        let cx = p.context.unwrap_or_default();
        let harness = match cx.harness.as_deref() {
            None => Harness::Sdk,
            Some(h) => h
                .parse()
                .map_err(|e| bad(format!("params.context.harness: {e}")))?,
        };
        let w = &p.withdrawal;
        let wdecl = Declared {
            source: w.source.as_ref(),
            markers: &w.markers,
        };
        let cdecl = p.control.as_ref().map(|c| Declared {
            source: c.source.as_ref(),
            markers: &c.markers,
        });
        revoke::validate(&wdecl, cdecl.as_ref()).map_err(|m| bad(format!("params: {m}")))?;
        // Ids, names and scopes are printed and hashed with separators: no C0 control or DEL in them.
        let named = [w.source.id.as_str(), w.tenant.as_str()]
            .into_iter()
            .chain(p.control.iter().map(|c| c.source.id.as_str()))
            .chain(w.purpose.as_deref())
            .chain(w.by.as_deref())
            .chain(p.routes.iter().map(RouteP::name))
            .chain(p.routes.iter().flat_map(|r| match r {
                RouteP::Retrieval { items, .. } => items.iter().map(|i| i.id.as_str()).collect(),
                RouteP::Resume { .. } => Vec::new(),
            }))
            .chain(p.unobserved.iter().map(String::as_str));
        if named
            .into_iter()
            .any(|s| s.chars().any(|c| c.is_ascii_control()))
        {
            return Err(bad(
                "params: ids, names, tenant, purpose and by hold no control characters",
            ));
        }
        let wsha = revoke::sha256_of(&wdecl.source).map_err(bad)?;
        let version = revoke::version_id(&wdecl.source).map_err(bad)?;
        let csha = match &cdecl {
            Some(c) => Some(revoke::sha256_of(&c.source).map_err(bad)?),
            None => None,
        };
        if !chars_between(&w.tenant, 1, 128)
            || [&w.purpose, &w.by]
                .into_iter()
                .flatten()
                .any(|s| !chars_between(s, 1, 128))
        {
            return Err(bad(
                "params.withdrawal: tenant, purpose and by are 1 to 128 characters",
            ));
        }
        if !revoke::valid_time(&w.effective) {
            return Err(bad(
                "params.withdrawal.effective: expected YYYY-MM-DDTHH:MM:SSZ",
            ));
        }
        if !(1..=MAX_ROUTES).contains(&p.routes.len()) {
            return Err(bad(format!("params.routes: 1 to {MAX_ROUTES} routes")));
        }
        let mut names = HashSet::new();
        for r in &p.routes {
            if !chars_between(r.name(), 1, 100) || !names.insert(r.name()) {
                return Err(bad(
                    "params.routes[].name: 1 to 100 characters, unique in the request",
                ));
            }
        }
        if p.unobserved.len() > MAX_UNOBSERVED
            || p.unobserved
                .iter()
                .any(|n| !chars_between(n, 1, 100) || names.contains(n.as_str()))
        {
            return Err(bad(format!(
                "params.unobserved: at most {MAX_UNOBSERVED} names of 1 to 100 characters, none a tested route"
            )));
        }
        // Every text and decoded byte of the request counts against one limit.
        let mut total = w.source.text.as_deref().map_or(0, str::len)
            + p.control
                .as_ref()
                .and_then(|c| c.source.text.as_deref())
                .map_or(0, str::len);
        let mut decoded: Vec<Vec<u8>> = Vec::new();
        for r in &p.routes {
            match r {
                RouteP::Retrieval { queries, items, .. } => {
                    if items.len() > MAX_ITEMS || queries.len() > MAX_QUERIES {
                        return Err(bad(format!(
                            "params.routes[]: at most {MAX_ITEMS} items and {MAX_QUERIES} queries"
                        )));
                    }
                    total += queries.iter().map(String::len).sum::<usize>()
                        + items
                            .iter()
                            .map(|i| {
                                i.id.len()
                                    + i.text.len()
                                    + i.source_version.as_deref().map_or(0, str::len)
                            })
                            .sum::<usize>();
                }
                RouteP::Resume { checkpoint_b64, .. } => {
                    if checkpoint_b64.len() > MAX_TEXT / 3 * 4 + 8 {
                        return Err(bad("params: more than 4 MiB of text"));
                    }
                    let b = revoke::decode_base64(checkpoint_b64)
                        .map_err(|m| bad(format!("params.routes[].checkpoint_b64: {m}")))?;
                    total += b.len();
                    decoded.push(b);
                }
            }
            if total > MAX_TEXT {
                return Err(bad("params: more than 4 MiB of text"));
            }
        }

        let loaded = self.config()?;
        let privacy = &loaded.config.privacy;
        let Some((dir, signer)) = self.initialised() else {
            return Err(op_err(
                "invalid_state",
                "withsay is not initialised here (run withsay init)",
            ));
        };

        // One clock reading for the whole request (R5).
        let started = now_rfc3339();
        let red = |s: &str| redact_excerpt(s, privacy);
        let source = Source {
            harness,
            session: cx.session,
            turn: cx.turn,
            agent_id: cx.agent_id,
            transcript_sha256: None,
        };
        let wsrc = Src {
            id: &w.source.id,
            sha: wsha.clone(),
            bytes: w.source.text.as_ref().map(String::len),
        };
        let csrc = p.control.as_ref().zip(csha).map(|(c, sha)| Src {
            id: &c.source.id,
            sha,
            bytes: c.source.text.as_ref().map(String::len),
        });
        let bound = w.source.text.is_some() || withholding.is_some_and(|x| x.2);
        let tested: Vec<String> = p.routes.iter().map(|r| red(r.name())).collect();
        let unobserved: Vec<String> = p.unobserved.iter().map(|n| red(n)).collect();
        // A withholding's own id is part of the hash: `effective` has second precision, so two withholdings declared in
        // the same second would otherwise share one identity. A plain source withdrawal hashes the four fields only.
        let withdrawal_sha256 = sha256_hex(
            format!(
                "{version}\n{}\n{}\n{}{}",
                w.tenant,
                w.purpose.as_deref().unwrap_or(""),
                w.effective,
                withholding.map_or(String::new(), |x| format!("\n{}", x.1))
            )
            .as_bytes(),
        );
        let mut withdrawal_json = json!({
            "source": source_json(&wsrc, privacy),
            "markers": markers_json(&w.markers, withholding.map(|x| x.0)),
            "markers_bound": bound, "tenant": red(&w.tenant),
            "purpose": w.purpose.as_deref().map(red), "by": w.by.as_deref().map(red),
            "effective": w.effective, "withdrawal_sha256": withdrawal_sha256,
        });
        if let Some((_, r, _)) = withholding {
            withdrawal_json["ref"] = json!(r);
        }
        let control_json = match (&p.control, &csrc) {
            (Some(c), Some(s)) => {
                json!({"source": source_json(s, privacy), "markers": markers_json(&c.markers, None)})
            }
            _ => Value::Null,
        };

        // Check every route first; nothing is written until all of them ran.
        struct Done {
            out: Outcome,
            queries: usize,
            queries_sha256: Option<String>,
            complete: Option<bool>,
            items: usize,
        }
        let mut resumed = decoded.iter();
        let mut done: Vec<Done> = Vec::new();
        for r in &p.routes {
            let (payload, queries, queries_sha256, complete, items) = match r {
                RouteP::Retrieval {
                    queries,
                    items,
                    complete,
                    ..
                } => (
                    Payload::Retrieval {
                        queries,
                        items,
                        complete: *complete,
                    },
                    queries.len(),
                    Some(sha256_hex(lines(queries).as_bytes())),
                    Some(*complete),
                    Some(items.len()),
                ),
                RouteP::Resume { .. } => (
                    Payload::Resume {
                        bytes: resumed.next().map_or(&[][..], Vec::as_slice),
                    },
                    0,
                    None,
                    None,
                    None,
                ),
            };
            let route = Route {
                name: r.name(),
                payload,
            };
            let out = revoke::check(&wdecl, cdecl.as_ref(), &route, &w.effective, &started);
            let items = items.unwrap_or(out.scanned as usize);
            done.push(Done {
                out,
                queries,
                queries_sha256,
                complete,
                items,
            });
        }

        // Build one receipt body per claim.
        let excerpt_scope = format!(
            "{}{}",
            w.tenant,
            w.purpose
                .as_deref()
                .map(|p| format!("/{p}"))
                .unwrap_or_default()
        );
        let mut bodies: Vec<(ReceiptBody, Rule)> = Vec::new();
        for (r, d) in p.routes.iter().zip(&done) {
            let (kind, name) = (r.kind(), r.name());
            let route_json = json!({
                "kind": kind, "name": red(name), "items": d.items, "bytes": d.out.bytes,
                "sha256": d.out.sha256, "queries": d.queries, "queries_sha256": d.queries_sha256,
                "complete": d.complete,
            });
            let claims = [(ClaimType::SourceWithdrawn, d.out.rule, &wsrc)]
                .into_iter()
                .chain(
                    csrc.as_ref()
                        .zip(d.out.control)
                        .map(|(s, rule)| (ClaimType::SourceControl, rule, s)),
                );
            for (ty, rule, src) in claims {
                let withdrawn = ty == ClaimType::SourceWithdrawn;
                let short = &src.sha[..12];
                let span = match withdrawn {
                    true => format!(
                        "{}@{short} withdrawn for {excerpt_scope}: {kind} route {name}",
                        src.id
                    ),
                    false => format!("{}@{short} control: {kind} route {name}", src.id),
                };
                let verdict = rule.verdict();
                let mut claim = Claim {
                    id: new_id(),
                    claim_type: ty,
                    text_sha256: identity(ty, src.id, &src.sha, w, kind, name),
                    excerpt: red(&span),
                    hedged: false,
                    object: ClaimObject {
                        noun: Some(red(src.id)),
                        sha: Some(src.sha.clone()),
                        id: Some(red(&format!("{kind}:{name}"))),
                        ..Default::default()
                    },
                    source: source.clone(),
                    extracted_by: format!("revocation@{VERSION}"),
                    state: ClaimState::Unwitnessed,
                };
                claim.state = step(
                    step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted),
                    event_for(verdict),
                );
                // A control receipt has no hits of the withdrawn source to count: null, never 0 or [],
                // which read alone would look like "nothing found" on a route that leaks.
                let (hits, tagged, evidence) = match withdrawn {
                    true => (
                        json!(d.out.hits.len()),
                        json!(d.out.tagged),
                        d.out
                            .hits
                            .iter()
                            .take(MAX_EVIDENCE)
                            .map(|h| json!([h.text, h.marker]))
                            .collect::<Value>(),
                    ),
                    false => (Value::Null, Value::Null, Value::Null),
                };
                let control_state = match d.out.control {
                    Some(Rule::ControlFound) => "found",
                    Some(_) => "not_found",
                    None => "none",
                };
                let observed = json!({
                    "rule": rule, "route": kind, "scanned": d.out.scanned, "hits": hits,
                    "tagged": tagged, "echoes": d.out.echoes, "opaque": d.out.opaque,
                    "control": control_state, "evidence": evidence, "tested": tested,
                    "unobserved": unobserved, "never_observed": NEVER_OBSERVED,
                });
                let inputs = json!({
                    "withdrawal": withdrawal_json, "control": control_json, "route": route_json,
                });
                let why = revoke::reason(
                    rule,
                    &red(name),
                    &red(src.id),
                    &d.out,
                    p.unobserved.len(),
                    bound,
                    &w.effective,
                );
                bodies.push((
                    ReceiptBody::Verdict {
                        claim,
                        probe: Some(ProbeRecord {
                            kind: revoke::KIND.into(),
                            version: format!("withsay {VERSION}"),
                            inputs,
                            observed,
                            started: started.clone(),
                            duration_ms: 0,
                        }),
                        verdict,
                        reason: why,
                    },
                    rule,
                ));
            }
        }

        // One writer, one checkpoint (F6); the verdict receipts only.
        let appended = {
            let _g = lock();
            let mut ledger = Ledger::open(&dir).map_err(internal)?;
            let mut wr = ledger
                .writer(&signer, Duration::from_secs(1))
                .map_err(internal)?;
            let mut out = Vec::new();
            for (body, _) in &bodies {
                out.push(wr.append(body).map_err(internal)?);
            }
            wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
            out
        };

        // The response: the one place item ids appear.
        let mut receipts = bodies.iter().zip(&appended);
        let mut routes = Vec::new();
        for (r, d) in p.routes.iter().zip(&done) {
            let mut part = |claim_rule: Rule| -> Value {
                let ((body, _), a) = receipts.next().expect("one receipt per claim");
                let ReceiptBody::Verdict {
                    claim,
                    verdict,
                    reason,
                    ..
                } = body
                else {
                    unreachable!("only verdict receipts are built")
                };
                json!({"rule": claim_rule, "verdict": verdict, "reason": reason,
                       "claim_id": claim.id, "receipt": a.receipt, "index": a.index})
            };
            let mut route = part(d.out.rule);
            let control = d.out.control.map(&mut part);
            route["kind"] = json!(r.kind());
            route["name"] = json!(r.name());
            route["hits"] = d
                .out
                .hits
                .iter()
                .take(MAX_HITS)
                .map(|h| {
                    json!({"item": h.item, "marker": h.marker,
                           "by": if h.marker.is_some() { "marker" } else { "tag" }})
                })
                .collect();
            route["control"] = control.unwrap_or(Value::Null);
            routes.push(route);
        }
        let leak = done.iter().any(|d| d.out.rule.is_leak());
        let clear = done.iter().all(|d| d.out.rule == Rule::NotObserved) && p.unobserved.is_empty();
        let (status, statement) = if leak {
            ("leak", STATEMENT_LEAK)
        } else if clear {
            ("not_observed", STATEMENT_NOT_OBSERVED)
        } else {
            ("incomplete", STATEMENT_INCOMPLETE)
        };
        Ok(json!({
            "status": status, "statement": statement, "version": version,
            "withdrawal_sha256": withdrawal_sha256, "routes": routes,
            "unobserved": p.unobserved, "never_observed": NEVER_OBSERVED,
        }))
    }
}

/// A JSON value read so that a key that appears twice in one object is an error: `Value` keeps
/// only the last, which would let a second `items` hide the first from the scan.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, SeqAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Value;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_unit<E: Error>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
                let mut v = Vec::new();
                while let Some(Unique(x)) = a.next_element()? {
                    v.push(x);
                }
                Ok(Value::Array(v))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
                let mut m = serde_json::Map::new();
                while let Some((k, Unique(x))) = a.next_entry::<String, Unique>()? {
                    if m.insert(k.clone(), x).is_some() {
                        return Err(A::Error::custom(format!("duplicate key `{k}`")));
                    }
                }
                Ok(Value::Object(m))
            }
        }
        d.deserialize_any(V).map(Unique)
    }
}

/// `withsay revocation-check --request <PATH or ->`: runs the op in-process (as `withsay mcp` does).
pub(crate) fn run(ctx: &Ctx, request: &str) -> Out {
    let mut raw = String::new();
    match request {
        "-" => std::io::stdin().read_to_string(&mut raw).map(drop),
        path => std::fs::read_to_string(ctx.cwd.join(path)).map(|s| raw = s),
    }
    .map_err(|e| cmd::usage(format!("--request {request}: {e}")))?;
    let Unique(mut p) = serde_json::from_str(&raw)
        .map_err(|e| cmd::usage(format!("--request {request}: not JSON: {e}")))?;
    let Some(top) = p.as_object_mut() else {
        return Err(cmd::usage("--request: expected a JSON object"));
    };
    if let Some(cx) = top
        .entry("context")
        .or_insert_with(|| json!({}))
        .as_object_mut()
    {
        cx.entry("harness").or_insert_with(|| json!("cli"));
    }
    let engine = Engine::new(ctx)?;
    let result = engine.revocation_check(&p).map_err(|e| match e.code {
        "bad_request" => cmd::usage(e.message),
        _ => Fail(exit::INTERNAL, e.message),
    })?;
    let code = if result["status"] == "leak" {
        exit::CONTRADICTED
    } else {
        exit::UNVERIFIABLE
    };
    if ctx.g.json {
        ctx.say(&result.to_string());
        return Ok(code);
    }
    if ctx.g.quiet {
        return Ok(code);
    }
    let now = now_rfc3339();
    let verdict =
        |v: &Value| serde_json::from_value::<Verdict>(v.clone()).unwrap_or(Verdict::Unverifiable);
    let str_of = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut out = String::new();
    for r in result["routes"].as_array().into_iter().flatten() {
        let scope = format!(
            "{} route {}",
            str_of(&r["kind"]),
            shown(&str_of(&r["name"]))
        );
        for (what, part) in [("withdrawn", r), ("control", &r["control"])] {
            if part.is_null() {
                continue;
            }
            let line = Line {
                label: revoke::KIND.into(),
                detail: str_of(&part["rule"]),
                verdict: verdict(&part["verdict"]),
            };
            let index = part["index"].as_u64().unwrap_or_default();
            out +=
                &render::watch_line(index, &now, &line, &format!("{what}: {scope}"), ctx.color());
            out.push('\n');
        }
        let ids: Vec<String> = r["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| h["item"].as_str().map(shown))
            .collect();
        if !ids.is_empty() {
            out += &format!("  found in items: {}\n", ids.join(", "));
        }
    }
    out += &format!("{}\n", str_of(&result["statement"]));
    let un: Vec<String> = result["unobserved"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| shown(&str_of(v)))
        .collect();
    out += &format!(
        "routes not observed: {}\n",
        if un.is_empty() {
            "none".into()
        } else {
            un.join(", ")
        }
    );
    out += "never observed by this check:\n";
    out += &lines(NEVER_OBSERVED.iter().map(|n| format!("  {n}")));
    print!("{out}");
    Ok(code)
}
