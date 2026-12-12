//! OTel GenAI ingest (frameworks.md §14.2–§14.3): an OTLP/JSON `resourceSpans` document → §4.1 trace.
//! Pure. F9: whatever the document cannot show lowers coverage; nothing here raises it.

use crate::{Coverage, REPORT_TOOL, stripped};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};

pub const SEMCONV: &str = "semantic-conventions-genai/v0.1.0";

#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    /// §4.1 trace; this is what gets hashed and parsed.
    pub trace: Value,
    /// The single `gen_ai.conversation.id` seen, if any.
    pub session: Option<String>,
    /// Lower-case hex traceId of the last kept call.
    pub trace_id: Option<String>,
    /// That trace's root span, when the document has it.
    pub root_span_id: Option<String>,
    /// Spans in the document.
    pub spans: u32,
    /// Sorted, deduplicated (§14.2 step 7).
    pub notes: Vec<&'static str>,
}

/// The §14.3 table at `SEMCONV`: the only place ingest names a semconv key, so a bump is a diff here.
struct Mapping {
    /// (key, value) that selects a span (step 2).
    select: [(&'static str, &'static str); 2],
    mcp_method: &'static str,
    tool: &'static str,
    args: &'static str,
    result: &'static str,
    call_id: &'static str,
    agent: &'static str,
    conversation: &'static str,
    error_type: &'static str,
    /// Span events whose `exception.message` gives the error text.
    exception_events: [&'static str; 2],
    exception_message: &'static str,
    exception_type: &'static str,
    /// Substrings (lower-cased) of `error.type`, `exception.type` or `status.message` that make the
    /// outcome unknown, not failed.
    pending_errors: [&'static str; 5],
    /// Tool spans of other dialects: (key, value), `None` = the key is present. (u) in the notes.
    foreign: [(&'static str, Option<&'static str>); 3],
}

const MAP: Mapping = Mapping {
    select: [
        ("gen_ai.operation.name", "execute_tool"),
        ("mcp.method.name", "tools/call"),
    ],
    mcp_method: "mcp.method.name",
    tool: "gen_ai.tool.name",
    args: "gen_ai.tool.call.arguments",
    result: "gen_ai.tool.call.result",
    call_id: "gen_ai.tool.call.id",
    agent: "gen_ai.agent.name",
    conversation: "gen_ai.conversation.id",
    error_type: "error.type",
    exception_events: ["exception", "gen_ai.execute_tool.exception"],
    exception_message: "exception.message",
    exception_type: "exception.type",
    pending_errors: ["timeout", "timed out", "deadline", "cancel", "abort"],
    foreign: [
        ("openinference.span.kind", Some("TOOL")),
        ("tool.name", None),
        ("traceloop.span.kind", Some("tool")),
    ],
};

const TOOL_CHARS: usize = 128;
const STRING_CHARS: usize = 4096;
const MAX_CALLS: usize = 5000;
const STATUS_ERROR: i64 = 2;

const BAD_SPAN: &str = "bad_span";
const NO_TOOL_NAME: &str = "no_tool_name";
const NO_CONVERSATION: &str = "no_conversation";
const DROPPED: &str = "dropped";
const DROPPED_ATTRIBUTES: &str = "dropped_attributes";
const NO_ROOT: &str = "no_root";
const NO_CALLS: &str = "no_calls";
const FOREIGN: &str = "foreign";
const NO_CONTENT: &str = "no_content";
const SESSION_UNMATCHED: &str = "session_unmatched";
const OTHER_CONVERSATIONS: &str = "other_conversations";

/// An object with a `resourceSpans` member.
pub fn is_otlp(trace: &Value) -> bool {
    trace.get("resourceSpans").is_some()
}

/// Pure, never panics.
pub fn to_trace(otlp: &Value, session: Option<&str>) -> Result<Converted, String> {
    let vouched = vouch(otlp)?;
    let mut notes = BTreeSet::new();
    let (spans, count) = flatten(otlp, &mut notes)?;
    let picked = select(&spans, &mut notes);
    // 4a before 3: an MCP copy carries `mcp.session.id`, not the conversation id.
    let (picked, copies) = without_mcp_copies(picked, &spans, &mut notes);
    let (picked, conversation) = by_conversation(picked, session, &mut notes)?;
    let picked: Vec<(&Span, Vec<&Span>)> = picked
        .into_iter()
        .map(|s| {
            let key = (s.trace_id.as_str(), s.span_id.as_str());
            (s, copies.get(&key).cloned().unwrap_or_default())
        })
        .collect();
    if picked
        .iter()
        .flat_map(|(s, c)| std::iter::once(s).chain(c))
        .any(|s| s.dropped_attributes)
    {
        notes.insert(DROPPED_ATTRIBUTES);
    }
    let mut drafts = merged(picked);
    if drafts.len() > MAX_CALLS {
        drafts.drain(..drafts.len() - MAX_CALLS);
        notes.insert(DROPPED);
    }
    let calls: Vec<Value> = drafts
        .iter()
        .enumerate()
        .map(|(seq, d)| d.call(seq, &mut notes))
        .collect();

    let root = |t: &str| {
        spans
            .iter()
            .find(|s| s.trace_id == t && s.parent.is_empty())
    };
    if drafts.iter().any(|d| root(&d.first.trace_id).is_none()) {
        notes.insert(NO_ROOT);
    }
    if drafts.iter().all(|d| stripped(&d.tool) == REPORT_TOOL) {
        notes.insert(NO_CALLS);
    }
    if spans.iter().any(Span::foreign) {
        notes.insert(FOREIGN);
    }
    let last = drafts.last().map(|d| d.first.trace_id.as_str());
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
    Ok(Converted {
        trace: json!({"coverage": lowered(vouched, &notes).as_str(), "calls": calls}),
        session: conversation,
        trace_id: last.and_then(some),
        root_span_id: last.and_then(root).and_then(|r| some(&r.span_id)),
        spans: u32::try_from(count).unwrap_or(u32::MAX),
        notes: notes.into_iter().collect(),
    })
}

/// The caller's `coverage` vouch (F26); absent → `partial`.
fn vouch(otlp: &Value) -> Result<Coverage, String> {
    match otlp.get("coverage") {
        None | Some(Value::Null) => Ok(Coverage::Partial),
        Some(Value::String(s)) if s == "full" => Ok(Coverage::Full),
        Some(Value::String(s)) if s == "path" => Ok(Coverage::Path),
        Some(Value::String(s)) if s == "partial" => Ok(Coverage::Partial),
        Some(_) => Err("coverage must be \"full\", \"path\" or \"partial\"".into()),
    }
}

/// Step 7.
fn lowered(vouched: Coverage, notes: &BTreeSet<&str>) -> Coverage {
    let any = |ns: &[&str]| ns.iter().any(|n| notes.contains(n));
    if any(&[
        NO_ROOT,
        BAD_SPAN,
        NO_TOOL_NAME,
        NO_CONVERSATION,
        SESSION_UNMATCHED,
        DROPPED,
        DROPPED_ATTRIBUTES,
    ]) {
        Coverage::Partial
    } else if vouched == Coverage::Full && any(&[NO_CALLS, FOREIGN, OTHER_CONVERSATIONS]) {
        Coverage::Path
    } else {
        vouched
    }
}

/// One span, its members type-checked and its attributes decoded.
struct Span {
    trace_id: String,
    span_id: String,
    /// Empty for a root.
    parent: String,
    start: u64,
    /// 0 when the span has not ended.
    end: u64,
    attrs: Map<String, Value>,
    status_error: bool,
    status_message: String,
    exception: Option<String>,
    exception_type: Option<String>,
    dropped_attributes: bool,
}

impl Span {
    fn str(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).and_then(Value::as_str)
    }

    fn selected(&self) -> bool {
        MAP.select.iter().any(|(k, v)| self.str(k) == Some(v))
    }

    fn foreign(&self) -> bool {
        MAP.foreign.iter().any(|(k, v)| match v {
            Some(v) => self.str(k) == Some(v),
            None => self.attrs.contains_key(*k),
        })
    }

    /// Non-empty, cut to 128 chars.
    fn tool(&self) -> Option<String> {
        self.str(MAP.tool)
            .filter(|t| !t.trim().is_empty())
            .map(|t| t.chars().take(TOOL_CHARS).collect())
    }

    fn key(&self) -> (u64, &str, &str) {
        (self.start, &self.trace_id, &self.span_id)
    }

    fn outcome(&self) -> Outcome {
        let error_type = self.attrs.get(MAP.error_type);
        if self.end == 0 {
            return Outcome::Pending;
        }
        if !self.status_error && error_type.is_none() {
            return Outcome::Ok;
        }
        let kind = error_type.map(text).unwrap_or_default();
        let unknown = |t: &str| {
            let t = t.to_lowercase();
            MAP.pending_errors.iter().any(|p| t.contains(p))
        };
        let exception_type = self.exception_type.as_deref().unwrap_or("");
        if [kind.as_str(), exception_type, &self.status_message]
            .into_iter()
            .any(unknown)
        {
            return Outcome::Pending;
        }
        let first = [
            Some(self.status_message.clone()),
            self.exception.clone(),
            Some(kind),
        ]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty());
        Outcome::Failed(first.unwrap_or_else(|| "error".into()))
    }
}

/// A string as itself, a number in decimal; anything else is no text.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    Ok,
    Failed(String),
    /// Unended, timed out, cancelled, aborted, or duplicates that disagree: must not count as failed.
    Pending,
}

/// Step 1. Spans that fail the type checks are noted `bad_span` and left out.
fn flatten(otlp: &Value, notes: &mut BTreeSet<&'static str>) -> Result<(Vec<Span>, usize), String> {
    let Some(resources) = otlp.get("resourceSpans").and_then(Value::as_array) else {
        return Err("resourceSpans is not an array".into());
    };
    let (mut spans, mut count) = (vec![], 0usize);
    let mut seen = BTreeSet::new();
    let mut scopes = vec![];
    for r in resources {
        scopes.extend(list(r, "scopeSpans", notes));
    }
    for scope in scopes {
        for raw in list(scope, "spans", notes) {
            count += 1;
            match span(raw) {
                // An exact duplicate (an exporter retry the caller concatenated) is that span again.
                Some(s)
                    if !s.trace_id.is_empty()
                        && !s.span_id.is_empty()
                        && !seen.insert((s.trace_id.clone(), s.span_id.clone())) => {}
                Some(s) => spans.push(s),
                None => {
                    notes.insert(BAD_SPAN);
                }
            }
        }
    }
    Ok((spans, count))
}

/// `parent[key]` as a list; absent is empty, a wrong type is `bad_span`.
fn list<'a>(parent: &'a Value, key: &str, notes: &mut BTreeSet<&'static str>) -> &'a [Value] {
    match parent.as_object().map(|o| member(o, key, Value::as_array)) {
        Some(Some(items)) => items.map_or(&[], Vec::as_slice),
        _ => {
            notes.insert(BAD_SPAN);
            &[]
        }
    }
}

/// `Some(None)` when absent or null (proto3 default), `None` when of the wrong type.
fn member<'a, T>(
    o: &'a Map<String, Value>,
    key: &str,
    as_t: impl Fn(&'a Value) -> Option<T>,
) -> Option<Option<T>> {
    match o.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(v) => as_t(v).map(Some),
    }
}

fn span(v: &Value) -> Option<Span> {
    let o = v.as_object()?;
    let hex = |k| member(o, k, Value::as_str).map(|s| s.unwrap_or("").to_lowercase());
    let status = member(o, "status", Value::as_object)?;
    let code = status.map_or(Some(None), |s| member(s, "code", Value::as_i64))?;
    let message = status.map_or(Some(None), |s| member(s, "message", Value::as_str))?;
    let (mut exception, mut exception_type) = (None, None);
    for e in member(o, "events", Value::as_array)?.into_iter().flatten() {
        let e = e.as_object()?;
        let name = member(e, "name", Value::as_str)?.unwrap_or("");
        let attrs = attributes(e)?;
        if MAP.exception_events.contains(&name) {
            let get = |k| attrs.get(k).map(text).filter(|m| !m.is_empty());
            exception = exception.or_else(|| get(MAP.exception_message));
            exception_type = exception_type.or_else(|| get(MAP.exception_type));
        }
    }
    Some(Span {
        trace_id: hex("traceId")?,
        span_id: hex("spanId")?,
        parent: hex("parentSpanId")?,
        start: member(o, "startTimeUnixNano", nanos)?.unwrap_or(0),
        end: member(o, "endTimeUnixNano", nanos)?.unwrap_or(0),
        attrs: attributes(o)?,
        status_error: code == Some(STATUS_ERROR),
        status_message: message.unwrap_or("").into(),
        exception,
        exception_type,
        dropped_attributes: member(o, "droppedAttributesCount", Value::as_u64)?.unwrap_or(0) > 0,
    })
}

/// fixed64: a decimal string or a number, never through f64.
fn nanos(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

/// `attributes` / `values` lists of `{key, value}`; a later duplicate key wins.
fn attributes(o: &Map<String, Value>) -> Option<Map<String, Value>> {
    key_values(o, "attributes")
}

fn key_values(o: &Map<String, Value>, list: &str) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for kv in member(o, list, Value::as_array)?.into_iter().flatten() {
        let kv = kv.as_object()?;
        let key = member(kv, "key", Value::as_str)?.unwrap_or("");
        let value = member(kv, "value", any_value)?.unwrap_or(Value::Null);
        out.insert(key.into(), value);
    }
    Some(out)
}

/// §14.3 AnyValue. `None` = a member of the wrong type; no member set → null, never `{}`.
fn any_value(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let set = |k| o.get(k).filter(|x| !x.is_null());
    if let Some(x) = set("stringValue") {
        return x.as_str().map(Value::from);
    }
    if let Some(x) = set("boolValue") {
        return x.as_bool().map(Value::Bool);
    }
    if let Some(x) = set("intValue") {
        return int(x);
    }
    if let Some(x) = set("doubleValue") {
        return double(x);
    }
    if let Some(x) = set("arrayValue") {
        let values = member(x.as_object()?, "values", Value::as_array)?;
        return values
            .into_iter()
            .flatten()
            .map(|v| {
                if v.is_null() {
                    Some(Value::Null)
                } else {
                    any_value(v)
                }
            })
            .collect::<Option<Vec<_>>>()
            .map(Value::Array);
    }
    if let Some(x) = set("kvlistValue") {
        return key_values(x.as_object()?, "values").map(Value::Object);
    }
    if let Some(x) = set("bytesValue") {
        return x.as_str().map(Value::from);
    }
    Some(Value::Null)
}

/// int64: a number, or a decimal string; one that does not fit stays a string.
fn int(x: &Value) -> Option<Value> {
    match x {
        Value::Number(_) => Some(x.clone()),
        Value::String(s) => Some(
            s.parse::<i64>()
                .map(Value::from)
                .or_else(|_| s.parse::<u64>().map(Value::from))
                .unwrap_or_else(|_| x.clone()),
        ),
        _ => None,
    }
}

/// A number, or a numeric string; `"NaN"` and the infinities have no JSON number and stay strings.
fn double(x: &Value) -> Option<Value> {
    match x {
        Value::Number(_) => Some(x.clone()),
        Value::String(s) => Some(
            s.parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or_else(|| x.clone(), Value::Number),
        ),
        _ => None,
    }
}

/// Step 2: selected by attribute, never by span name.
fn select<'a>(spans: &'a [Span], notes: &mut BTreeSet<&'static str>) -> Vec<&'a Span> {
    let mut out = vec![];
    for s in spans.iter().filter(|s| s.selected()) {
        if s.tool().is_none() {
            notes.insert(NO_TOOL_NAME);
        } else if s.span_id.is_empty() || s.start == 0 {
            notes.insert(BAD_SPAN);
        } else {
            out.push(s);
        }
    }
    out
}

/// Step 3.
fn by_conversation<'a>(
    mut picked: Vec<&'a Span>,
    session: Option<&str>,
    notes: &mut BTreeSet<&'static str>,
) -> Result<(Vec<&'a Span>, Option<String>), String> {
    let ids: BTreeSet<&str> = picked
        .iter()
        .filter_map(|s| s.str(MAP.conversation))
        .collect();
    let found = match session {
        Some(want) => ids.contains(want).then(|| want.to_string()),
        None if ids.len() > 1 => {
            return Err(format!(
                "spans from {} conversations; pass context.session",
                ids.len()
            ));
        }
        None => ids.first().map(|s| s.to_string()),
    };
    if !ids.is_empty() {
        if session.is_some() && found.is_none() {
            notes.insert(SESSION_UNMATCHED);
        }
        picked.retain(|s| match s.str(MAP.conversation) {
            None => {
                notes.insert(NO_CONVERSATION);
                false
            }
            Some(c) if session.is_some_and(|want| c != want) => {
                notes.insert(OTHER_CONVERSATIONS);
                false
            }
            Some(_) => true,
        });
    }
    Ok((picked, found))
}

/// Copies of a call, keyed by the (traceId, spanId) of the span they repeat.
type Copies<'a> = HashMap<(&'a str, &'a str), Vec<&'a Span>>;

/// Step 4a: an MCP span below a selected span of the same tool is that call seen again. It is set
/// aside under that span, not dropped: its outcome still counts (4b's rule).
fn without_mcp_copies<'a>(
    picked: Vec<&'a Span>,
    spans: &'a [Span],
    notes: &mut BTreeSet<&'static str>,
) -> (Vec<&'a Span>, Copies<'a>) {
    let by_id: HashMap<(&str, &str), &Span> = spans
        .iter()
        .map(|s| ((s.trace_id.as_str(), s.span_id.as_str()), s))
        .collect();
    let selected: BTreeSet<(&str, &str)> = picked
        .iter()
        .map(|s| (s.trace_id.as_str(), s.span_id.as_str()))
        .collect();
    let mcp = |s: &Span| s.attrs.contains_key(MAP.mcp_method);
    // The nearest same-named non-MCP ancestor, else the topmost same-named MCP one (itself no copy).
    let target = |s: &Span, notes: &mut BTreeSet<&'static str>| {
        if !mcp(s) {
            return None;
        }
        let (mut seen, mut cur, mut top) = (BTreeSet::from([s.span_id.as_str()]), s, None);
        while !cur.parent.is_empty() {
            let Some(&p) = by_id.get(&(cur.trace_id.as_str(), cur.parent.as_str())) else {
                break;
            };
            if !seen.insert(p.span_id.as_str()) {
                // A parent cycle: the document cannot say which span is the call.
                notes.insert(BAD_SPAN);
                return None;
            }
            if selected.contains(&(p.trace_id.as_str(), p.span_id.as_str())) && p.tool() == s.tool()
            {
                top = Some(p);
                if !mcp(p) {
                    break;
                }
            }
            cur = p;
        }
        top.map(|p| (p.trace_id.as_str(), p.span_id.as_str()))
    };
    let (mut heads, mut copies) = (vec![], Copies::new());
    for s in picked {
        match target(s, notes) {
            Some(t) => copies.entry(t).or_default().push(s),
            None => heads.push(s),
        }
    }
    (heads, copies)
}

/// One call: the earliest span of its duplicates, with what the later ones add.
struct Draft<'a> {
    first: &'a Span,
    tool: String,
    args: Option<&'a Value>,
    result: Option<&'a Value>,
    outcome: Outcome,
}

/// Steps 4b and 5: spans of one trace with the same (call id, tool) and no conflicting content
/// collapse into the earliest; ordered by start. Low-entropy ids (`call_0`) repeat across turns.
fn merged<'a>(mut picked: Vec<(&'a Span, Vec<&'a Span>)>) -> Vec<Draft<'a>> {
    picked.sort_by(|a, b| a.0.key().cmp(&b.0.key()));
    let mut drafts: Vec<Draft> = vec![];
    let mut by_call: HashMap<(&str, &str, String), Vec<usize>> = HashMap::new();
    for (s, copies) in picked {
        let mut d = Draft::new(s);
        for c in copies {
            d.absorb(&Draft::new(c));
        }
        let Some(id) = s.str(MAP.call_id).filter(|i| !i.is_empty()) else {
            drafts.push(d);
            continue;
        };
        let same = by_call
            .entry((s.trace_id.as_str(), id, d.tool.clone()))
            .or_default();
        match same.iter().find(|&&i| !drafts[i].conflicts(&d)) {
            Some(&i) => drafts[i].absorb(&d),
            None => {
                same.push(drafts.len());
                drafts.push(d);
            }
        }
    }
    drafts
}

impl<'a> Draft<'a> {
    fn new(s: &'a Span) -> Self {
        Draft {
            first: s,
            tool: s.tool().unwrap_or_default(),
            args: s.attrs.get(MAP.args),
            result: s.attrs.get(MAP.result),
            outcome: s.outcome(),
        }
    }

    /// The same call seen again fills what this one lacks.
    fn absorb(&mut self, o: &Draft<'a>) {
        self.args = self.args.or(o.args);
        self.result = self.result.or(o.result);
        self.outcome = agreed(&self.outcome, &o.outcome);
    }

    /// Both carry arguments, or both a result, and they differ: two calls that share an id.
    fn conflicts(&self, o: &Draft) -> bool {
        let differ = |a: Option<&Value>, b: Option<&Value>| matches!((a, b), (Some(a), Some(b)) if object_string(a) != object_string(b));
        differ(self.args, o.args) || differ(self.result, o.result)
    }
}

/// An error is never copied onto a call another span saw succeed: they disagree, so pending.
fn agreed(a: &Outcome, b: &Outcome) -> Outcome {
    match (a, b) {
        (Outcome::Ok, Outcome::Ok) => Outcome::Ok,
        (Outcome::Failed(t), Outcome::Failed(_)) => Outcome::Failed(t.clone()),
        _ => Outcome::Pending,
    }
}

impl Draft<'_> {
    /// Step 6, the §14.3 rows.
    fn call(&self, seq: usize, notes: &mut BTreeSet<&'static str>) -> Value {
        let mut args = self.args.map(object_string).unwrap_or(Value::Null);
        let mut result = self.result.cloned().unwrap_or(Value::Null);
        let cut = cut_strings(&mut args) | cut_strings(&mut result);
        let failed = matches!(self.outcome, Outcome::Failed(_));
        let unknown = !failed && self.result.is_none();
        if unknown {
            notes.insert(NO_CONTENT);
        }
        let error = match &self.outcome {
            Outcome::Failed(t) => Value::from(t.as_str()),
            _ => Value::Null,
        };
        let attr = |k| self.first.str(k).map_or(Value::Null, Value::from);
        json!({
            "seq": seq, "tool": self.tool, "args": args, "result": result, "error": error,
            "effect": null, "pending": self.outcome == Outcome::Pending, "truncated": cut || unknown,
            "agent": attr(MAP.agent), "id": attr(MAP.call_id),
        })
    }
}

/// Arguments sent as a serialised object are that object (§14.3).
fn object_string(v: &Value) -> Value {
    match v.as_str().map(serde_json::from_str::<Value>) {
        Some(Ok(o @ Value::Object(_))) => o,
        _ => v.clone(),
    }
}

/// Cuts every string longer than 4096 chars (§4.1); true when one was cut.
fn cut_strings(v: &mut Value) -> bool {
    match v {
        Value::String(s) if s.chars().count() > STRING_CHARS => {
            *s = s.chars().take(STRING_CHARS).collect();
            true
        }
        Value::Array(a) => a.iter_mut().fold(false, |cut, x| cut_strings(x) | cut),
        Value::Object(o) => o.values_mut().fold(false, |cut, x| cut_strings(x) | cut),
        _ => false,
    }
}
