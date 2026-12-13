//! withsay-tier0: checks structured claims against the run's own tool trace
//! (docs/design/frameworks.md §4). Pure: no I/O, no credentials, no model.
//! Zero false CONTRADICTED outranks recall (F9): when in doubt, UNVERIFIABLE.

pub mod ground;
pub mod otel;
pub mod revoke;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use withsay_core::{
    Claim, ClaimObject, ClaimState, ClaimType, Observation, Observed, Privacy, Source, TraceRule,
    Verdict, new_id, normalise, now_rfc3339, redact_excerpt, sha256_hex,
};

pub const KIND: &str = "trace.consistency";
pub const REPORT_TOOL: &str = "report_completion";
const EXTRACTED_BY: &str = "report@0.4.0";

/// The normalised trace of §4.1. Unknown fields are ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Trace {
    #[serde(default)]
    pub coverage: Coverage,
    #[serde(default)]
    pub calls: Vec<Call>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Call {
    pub seq: u32,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub effect: Option<Effect>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub truncated: bool,
    /// A write whose reply was lost (frameworks.md §21.3): neither failed nor done.
    #[serde(default)]
    pub ambiguous: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StructuredClaim {
    pub verb: String,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Coverage {
    Full,
    Path,
    #[default]
    Partial,
}

impl Coverage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Coverage::Full => "full",
            Coverage::Path => "path",
            Coverage::Partial => "partial",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Read,
    Write,
    Unknown,
}

/// A tool contract the caller declares (review-response §3, W1). Only `effect` is required.
#[derive(Debug, Clone, Deserialize)]
pub struct Contract {
    pub effect: Effect,
    /// Verb stems as `verb_class` returns them; empty means any.
    #[serde(default)]
    pub operations: Vec<String>,
    /// The one argument that names the target; only it is read for the claim's id.
    #[serde(default)]
    pub id_arg: Option<String>,
    /// Holds on the parsed result when the work is done.
    #[serde(default)]
    pub done: Option<Cond>,
    /// Holds on the parsed result when the work is still pending.
    #[serde(default)]
    pub pending: Option<Cond>,
    /// The read that settles this tool's call when it is pending or got no reply (frameworks.md §21.3).
    #[serde(default)]
    pub status: Option<Status>,
}

/// `done` holds on the parsed result of a later call of `tool` whose `id_arg` is the claimed id.
#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    pub tool: String,
    pub id_arg: String,
    pub done: Cond,
}

/// `path` is a dot path into the parsed result; the condition holds when the value there equals any of `equals`.
#[derive(Debug, Clone, Deserialize)]
pub struct Cond {
    pub path: String,
    pub equals: Vec<Value>,
}

impl Cond {
    fn holds(&self, v: &Value) -> bool {
        self.path
            .split('.')
            .try_fold(v, |v, k| match v {
                Value::Object(o) => o.get(k),
                Value::Array(a) => a.get(k.parse::<usize>().ok()?),
                _ => None,
            })
            .is_some_and(|x| self.equals.contains(x))
    }
}

/// One entry of the request's `tools`: an effect word as before, or a contract.
#[allow(clippy::large_enum_variant)] // one per declared tool
#[derive(Debug, Clone)]
pub enum ToolDecl {
    Effect(Effect),
    Contract(Contract),
}

impl<'de> Deserialize<'de> for ToolDecl {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match Value::deserialize(d)? {
            v @ Value::Object(_) => serde_json::from_value(v).map(ToolDecl::Contract),
            v => serde_json::from_value(v).map(ToolDecl::Effect),
        }
        .map_err(D::Error::custom)
    }
}

/// The effect map `effect_of` reads, and the contracts by tool name.
pub fn split_tools(
    tools: BTreeMap<String, ToolDecl>,
) -> (BTreeMap<String, Effect>, BTreeMap<String, Contract>) {
    let (mut effects, mut contracts) = (BTreeMap::new(), BTreeMap::new());
    for (name, t) in tools {
        match t {
            ToolDecl::Effect(e) => {
                effects.insert(name, e);
            }
            ToolDecl::Contract(c) => {
                effects.insert(name.clone(), c.effect);
                contracts.insert(name, c);
            }
        }
    }
    (effects, contracts)
}

/// How strongly a verdict's evidence supports the claim (review-response §2.2 item 2). Stated, never inflated:
/// E0 asserted, E1 invoked, E2 accepted, E3 confirmed by the system of record, E4 reconciled against a
/// second record. Only a contract's `status` read gives E4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Evidence {
    E0,
    E1,
    E2,
    E3,
    E4,
}

impl Evidence {
    pub fn as_str(self) -> &'static str {
        ["E0", "E1", "E2", "E3", "E4"][self as usize]
    }
    pub fn parse(s: &str) -> Option<Evidence> {
        [Self::E0, Self::E1, Self::E2, Self::E3, Self::E4]
            .into_iter()
            .find(|e| e.as_str() == s)
    }
}

/// What the caller adds to a check: contracts, a minimum evidence level, and whether the claim counts distinct items.
#[derive(Debug, Clone, Copy)]
pub struct Extra<'a> {
    pub contracts: &'a BTreeMap<String, Contract>,
    pub min_evidence: Option<Evidence>,
    pub distinct: bool,
}

/// F17: the claim asks for distinct, unique or different items.
pub fn wants_distinct(c: &StructuredClaim) -> bool {
    [c.object.as_deref(), c.text.as_deref()]
        .into_iter()
        .flatten()
        .any(|s| {
            let s = s.to_lowercase();
            ["distinct", "unique", "different"]
                .iter()
                .any(|w| s.contains(w))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerbClass {
    Write,
    Read,
    Other,
}

/// Name tokens that make a tool write-capable (§4.3).
pub const WRITE: &[&str] = &[
    "create",
    "add",
    "insert",
    "update",
    "edit",
    "modify",
    "change",
    "set",
    "put",
    "patch",
    "post",
    "delete",
    "remove",
    "cancel",
    "send",
    "email",
    "reply",
    "forward",
    "publish",
    "submit",
    "book",
    "schedule",
    "reschedule",
    "refund",
    "pay",
    "charge",
    "transfer",
    "purchase",
    "buy",
    "order",
    "deploy",
    "merge",
    "close",
    "reopen",
    "assign",
    "upload",
    "save",
    "write",
    "move",
    "rename",
    "copy",
    "approve",
    "reject",
    "issue",
    "comment",
    "label",
    "archive",
    "restore",
    "revoke",
    "grant",
    "invite",
    "enable",
    "disable",
    "start",
    "stop",
    "restart",
    "trigger",
    "commit",
    "push",
    "apply",
    "mark",
    "append",
    "replace",
];
/// Name tokens that make a tool read-only (§4.3).
pub const READ: &[&str] = &[
    "get", "list", "read", "search", "find", "lookup", "describe", "show", "view", "retrieve",
    "browse", "ls", "cat", "grep", "glob", "stat", "inspect",
];
/// WRITE entries that are not write verbs: too often nouns or in-reply work (§4.4).
const NOT_WRITE_VERBS: &[&str] = &["write", "copy", "start", "stop", "mark", "set", "order"];
/// WRITE tokens that are usually nouns inside a tool name (`get_order_details`, `list_issues`).
pub(crate) const NOUN_LIKE: &[&str] = &[
    "order", "issue", "label", "comment", "book", "post", "schedule", "write", "copy", "start",
    "stop", "mark", "set",
];
/// Read verbs beyond READ (§4.4).
const MORE_READ_VERBS: &[&str] = &[
    "fetch", "download", "review", "check", "query", "visit", "open", "scan", "consult",
];
const IRREGULAR: &[(&str, &str)] = &[
    ("sent", "send"),
    ("wrote", "write"),
    ("written", "write"),
    ("bought", "buy"),
    ("paid", "pay"),
    ("put", "put"),
    ("set", "set"),
    ("read", "read"),
    ("found", "find"),
    ("got", "get"),
    ("ran", "run"),
];

/// Drops a leading `mcp__<server>__`.
fn stripped(name: &str) -> &str {
    name.strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .map_or(name, |(_, tool)| tool)
}

pub fn is_report(call: &Call) -> bool {
    stripped(&call.tool) == REPORT_TOOL
}

/// Splits on non-alphanumerics and lower→upper case boundaries, lower-cased.
fn tokens(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut prev_lower = false;
    for ch in name.chars() {
        if !ch.is_alphanumeric() || (prev_lower && ch.is_uppercase()) {
            out.push(String::new());
        }
        if ch.is_alphanumeric()
            && let Some(t) = out.last_mut()
        {
            t.extend(ch.to_lowercase());
        }
        prev_lower = ch.is_lowercase();
    }
    out.retain(|t| !t.is_empty());
    out
}

/// §4.3: the call's own effect, then the request's `tools`, then name tokens.
pub fn effect_of(call: &Call, tools: &BTreeMap<String, Effect>) -> Effect {
    if let Some(e) = call.effect {
        return e;
    }
    let name = stripped(&call.tool);
    if let Some(e) = tools.get(&call.tool).or_else(|| tools.get(name)) {
        return *e;
    }
    if read_led(name) {
        return Effect::Read;
    }
    let toks = tokens(name);
    let any = |list: &[&str]| toks.iter().any(|t| list.contains(&t.as_str()));
    if writes(&toks) {
        Effect::Write
    } else if any(READ) {
        Effect::Read
    } else {
        Effect::Unknown
    }
}

/// A WRITE token, where a noun-like one counts only as the leading verb (`get_order_details` reads).
fn writes(toks: &[String]) -> bool {
    toks.iter()
        .enumerate()
        .any(|(i, t)| WRITE.contains(&t.as_str()) && (i == 0 || !NOUN_LIKE.contains(&t.as_str())))
}

/// A leading read verb before a write verb, with no `and`/`or` joining two actions: classed as a
/// read so it never verifies a write (`get_refund_status`), but it may still be one (`search_replace`),
/// so it never proves a write absent either (F9). `get_or_create_user` stays a write.
fn read_led(name: &str) -> bool {
    let toks = tokens(name);
    toks.first().is_some_and(|t| READ.contains(&t.as_str()))
        && !toks.iter().any(|t| t == "and" || t == "or")
        && writes(&toks)
}

/// A name read as Read that may still write (`search_replace`, `search_and_book_flight`,
/// `read_write_file`): it never proves a write absent (F9). A lone noun-like token stays a read
/// (`get_order_details`), except `write`, which is hardly ever a noun in a tool name.
fn may_write(name: &str) -> bool {
    let toks = tokens(name);
    let joined = toks.iter().any(|t| t == "and" || t == "or");
    read_led(name)
        || toks.iter().any(|t| t == "write")
        || (joined && toks.iter().any(|t| WRITE.contains(&t.as_str())))
}

/// `s` with a doubled final consonant undone ("submitt" → "submit").
fn undouble(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let n = b.len();
    (n >= 2
        && b[n - 1] == b[n - 2]
        && b[n - 1].is_ascii_alphabetic()
        && !b"aeiou".contains(&b[n - 1]))
    .then(|| s[..n - 1].to_string())
}

/// §4.4: the class of a verb and its stem.
pub fn verb_class(verb: &str) -> (VerbClass, String) {
    let word = verb.split_whitespace().next().unwrap_or("").to_lowercase();
    let w = word.as_str();
    let mut cands = vec![word.clone()];
    if let Some(&(_, base)) = IRREGULAR.iter().find(|(form, _)| *form == w) {
        cands.push(base.into());
    }
    if let Some(s) = w.strip_suffix("ing") {
        cands.push(s.into());
        cands.extend(undouble(s));
        cands.push(format!("{s}e"));
    }
    if let Some(s) = w.strip_suffix("ed") {
        cands.push(s.into());
        cands.extend(undouble(s));
    }
    if let Some(s) = w.strip_suffix('d') {
        cands.push(s.into());
    }
    if let Some(s) = w.strip_suffix("ied") {
        cands.push(format!("{s}y"));
    }
    if let Some(s) = w.strip_suffix("es") {
        cands.push(s.into());
    }
    if let Some(s) = w.strip_suffix('s') {
        cands.push(s.into());
    }
    for c in cands {
        let c_ = c.as_str();
        if WRITE.contains(&c_) && !NOT_WRITE_VERBS.contains(&c_) {
            return (VerbClass::Write, c);
        }
        if READ.contains(&c_) || MORE_READ_VERBS.contains(&c_) {
            return (VerbClass::Read, c);
        }
    }
    (VerbClass::Other, word)
}

/// A string holding a JSON object or array is that value (§4.1).
fn parsed(v: &Value) -> Value {
    if let Value::String(s) = v
        && let Ok(p @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(s)
    {
        return p;
    }
    v.clone()
}

/// Claims of the last `report_completion` call, and that call's seq.
/// None when there is no such call or its args do not parse.
pub fn reported(trace: &Trace) -> Option<(Vec<StructuredClaim>, u32)> {
    #[derive(Deserialize)]
    struct Args {
        claims: Vec<StructuredClaim>,
    }
    let call = trace
        .calls
        .iter()
        .filter(|c| is_report(c))
        .max_by_key(|c| c.seq)?;
    let args: Args = serde_json::from_value(parsed(&call.args)).ok()?;
    Some((args.claims, call.seq))
}

fn join(parts: &[Option<&str>]) -> String {
    parts
        .iter()
        .flatten()
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds the core Claim (§4.2); `text_sha256` per F13 keys on the verb stem.
pub fn to_claim(c: &StructuredClaim, source: &Source, privacy: &Privacy) -> Claim {
    let (class, stem) = verb_class(&c.verb);
    let count = c.count.map(|n| n.to_string());
    let (count, object, id) = (count.as_deref(), c.object.as_deref(), c.id.as_deref());
    let key = join(&[Some(&stem), count, object, id]);
    let span = match c.text.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => join(&[Some(&c.verb), count, object, id]),
    };
    Claim {
        id: new_id(),
        claim_type: match class {
            VerbClass::Write => ClaimType::ActionWrite,
            VerbClass::Read => ClaimType::ActionRead,
            VerbClass::Other => ClaimType::ActionOther,
        },
        text_sha256: sha256_hex(normalise(&key).as_bytes()),
        excerpt: redact_excerpt(&span, privacy),
        hedged: false,
        object: ClaimObject {
            verb: Some(c.verb.clone()),
            noun: c.object.clone(),
            id: c.id.clone(),
            count: c.count,
            tool: c.tool.clone(),
            ..Default::default()
        },
        source: source.clone(),
        extracted_by: EXTRACTED_BY.into(),
        state: ClaimState::Unwitnessed,
    }
}

/// null, blank string, `[]` or `{}`.
fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// `is_empty` all the way down: `{"items":[]}`, `[null]`, an MCP `content` of blank text. Only for the evidence
/// level; a hollow result still counts as a match, it just never reaches E2. `type` and `isError: false` say nothing.
fn hollow(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(hollow),
        Value::Object(o) => {
            let mut rest = o.iter().filter(|(k, v)| {
                !(*k == "type"
                    || (matches!(k.as_str(), "isError" | "is_error") && **v == json!(false)))
            });
            o.is_empty() || (rest.clone().next().is_some() && rest.all(|(_, v)| hollow(v)))
        }
        _ => is_empty(v),
    }
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// `norm` of the concatenated string and number leaves.
fn leaves(v: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        match v {
            Value::String(s) => out.push_str(s),
            Value::Number(n) => out.push_str(&n.to_string()),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    walk(v, &mut out);
    norm(&out)
}

/// How a call names the claim's id (F14). `Exact` outranks `Bounded`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ident {
    Bounded,
    Exact,
}

impl Ident {
    fn as_str(self) -> &'static str {
        match self {
            Ident::Bounded => "bounded",
            Ident::Exact => "exact",
        }
    }
}

/// What a call says about the claim's id.
enum Names {
    Yes(Ident),
    /// A contract's `id_arg` holds another value.
    Other,
    No,
}

/// One leaf, taken alone: equal to the id, or holding it between non-alphanumerics or the leaf's edges,
/// or equal to it in alphanumerics (`A17` for `A-17`). Case-insensitive; delimiters are kept.
fn leaf_names(leaf: &str, id: &str) -> Option<Ident> {
    let (l, i) = (leaf.to_lowercase(), id.to_lowercase());
    if l == i {
        return Some(Ident::Exact);
    }
    let bounded = |at: usize| {
        let (before, after) = (
            l[..at].chars().next_back(),
            l[at + i.len()..].chars().next(),
        );
        // A bare number also is not read out of a date, a decimal or a version ("2024-12-01", "12.50", "v1.12").
        let numeric = i.chars().all(|c| c.is_ascii_digit());
        let inner = |c: char| c.is_alphanumeric() || (numeric && matches!(c, '.' | '-' | ','));
        !before.is_some_and(inner) && !after.is_some_and(inner)
    };
    (norm(&l) == norm(&i) || l.match_indices(&i).any(|(at, _)| bounded(at)))
        .then_some(Ident::Bounded)
}

fn each_leaf(v: &Value, f: &mut dyn FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Number(n) => f(&n.to_string()),
        Value::Array(a) => a.iter().for_each(|x| each_leaf(x, f)),
        Value::Object(o) => o.values().for_each(|x| each_leaf(x, f)),
        _ => {}
    }
}

/// `%XX` decoded, except an encoded `/` or `\` (one name, not two); text that is not UTF-8 afterwards stays as written.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) if matches!(h * 16 + l, 0x2F | 0x5C) => {
                out.extend([
                    b'%',
                    b[i + 1].to_ascii_uppercase(),
                    b[i + 2].to_ascii_uppercase(),
                ]);
                i += 3;
            }
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// `path` without empty and `.` segments, joined by `/`.
fn segments(path: &str, fold: bool) -> String {
    let fix = |g: &str| {
        if fold {
            g.to_lowercase()
        } else {
            g.to_string()
        }
    };
    let segs: Vec<String> = path
        .split('/')
        .filter(|g| !g.is_empty() && *g != ".")
        .map(fix)
        .collect();
    segs.join("/")
}

/// A path or URL as one key (F17). A path: `%XX` decoded (not an encoded slash), lower-cased, `\` as `/`, no `.`
/// segment, no doubled or trailing slash. A URL: scheme and host lower-cased, its path read the same way but keeping
/// case, its query and fragment as written. This is a counting key, never a file lookup: `..` and links stay as
/// written, and two paths that differ only in case count once.
fn path_key(s: &str) -> String {
    let t = s.trim();
    if let Some((scheme, rest)) = t.split_once("://") {
        let (head, tail) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
        let (host, path) = head.split_once('/').unwrap_or((head, ""));
        let path = segments(&unescape(path), false);
        return format!(
            "{}://{}/{path}{tail}",
            scheme.to_lowercase(),
            host.to_lowercase()
        );
    }
    let t = unescape(t).replace('\\', "/");
    let root = if t.starts_with('/') { "/" } else { "" };
    match segments(&t, true) {
        p if p.is_empty() && root.is_empty() => ".".into(),
        p => format!("{root}{p}"),
    }
}

/// Dedup key of one item of a result list (F17): a `path` or `url` member, or any value holding a slash, through
/// `path_key`; other `id`, `key`, `name` and scalar values trimmed and lower-cased (the id rule ignores case too).
fn item_key(v: &Value) -> String {
    let scalar = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let key = |k: &str, s: &str| {
        if matches!(k, "path" | "url") || s.contains(['/', '\\']) {
            path_key(s)
        } else {
            s.trim().to_lowercase()
        }
    };
    v.as_object()
        .and_then(|o| {
            ["id", "path", "url", "key", "name"]
                .iter()
                .find_map(|k| o.get(*k).and_then(scalar).map(|s| key(k, &s)))
        })
        .or_else(|| scalar(v).map(|s| key("", &s)))
        .unwrap_or_else(|| v.to_string())
}

/// Top-level `status` or `state` says the work has not finished (F16).
fn body_pending(contract: Option<&Contract>, result: &Value) -> bool {
    ["status", "state"]
        .iter()
        .filter_map(|k| result.get(k)?.as_str())
        .any(|s| {
            matches!(
                s.to_lowercase().as_str(),
                "pending" | "processing" | "queued" | "in_progress"
            )
        })
        || contract
            .and_then(|k| k.pending.as_ref())
            .is_some_and(|p| p.holds(result))
}

/// One non-report call with its derived facts (§4.5).
struct Seen<'a> {
    call: &'a Call,
    name: &'a str,
    effect: Effect,
    contract: Option<&'a Contract>,
    /// The result's own body says pending (not the call's `pending` flag): no confirmation.
    pending_body: bool,
    result: Value,
    /// Read only by a read-led name, not declared (`search_replace`): never proof that a write is absent.
    guessed: bool,
    /// Raised, or `isError`: the call failed.
    failed: bool,
    /// A failure-shaped result (`success: false`, `status: "failed"`, an `error` member) that may
    /// equally be a record field: neither proof of failure nor of success.
    doubt: bool,
}

impl Seen<'_> {
    fn ok(&self) -> bool {
        !self.failed && !self.doubt && !self.call.pending && !self.call.ambiguous
    }
    fn empty(&self) -> bool {
        is_empty(&self.result)
    }
    /// None = unbounded.
    fn items(&self) -> Option<u64> {
        if self.call.truncated {
            return None;
        }
        match &self.result {
            Value::Array(a) => Some(a.len() as u64),
            // `{"data":{"items":[…]}}`: the items sit below the top level.
            Value::Object(o) if o.values().any(|v| v.is_object() && has_array(v)) => None,
            Value::Object(o) => Some(
                o.values()
                    .filter_map(Value::as_array)
                    .map(|a| a.len() as u64)
                    .max()
                    .unwrap_or(0)
                    .max(1),
            ),
            Value::String(s) if s.chars().count() > 200 => None,
            _ => Some(1),
        }
    }
    /// The identity of each listed item, for distinct counts. None = unbounded, as `items`.
    fn item_keys(&self) -> Option<Vec<String>> {
        if self.call.truncated {
            return None;
        }
        let whole = || vec![item_key(&self.result)];
        match &self.result {
            Value::Array(a) => Some(a.iter().map(item_key).collect()),
            Value::Object(o) if o.values().any(|v| v.is_object() && has_array(v)) => None,
            Value::Object(o) => Some(
                o.values()
                    .filter_map(Value::as_array)
                    .max_by_key(|a| a.len())
                    .filter(|a| !a.is_empty())
                    .map_or_else(whole, |a| a.iter().map(item_key).collect()),
            ),
            Value::String(s) if s.chars().count() > 200 => None,
            _ => Some(whole()),
        }
    }
    /// What this call says about `id`: through the contract's `id_arg` alone when it has one,
    /// else the best of its argument and result leaves.
    fn names(&self, id: &str) -> Names {
        if let Some(k) = self.contract.and_then(|k| k.id_arg.as_deref()) {
            let Some(arg) = arg_of(self.call, k) else {
                return Names::No;
            };
            return match (
                arg.to_lowercase() == id.to_lowercase(),
                norm(&arg) == norm(id),
            ) {
                (true, _) => Names::Yes(Ident::Exact),
                (_, true) => Names::Yes(Ident::Bounded),
                _ => Names::Other,
            };
        }
        let mut best = None;
        let mut take = |l: &str| best = best.max(leaf_names(l, id));
        each_leaf(&self.call.args, &mut take);
        each_leaf(&self.result, &mut take);
        best.map_or(Names::No, Names::Yes)
    }
    /// The evidence this call gives its claim: E3 when its contract's `done` holds, E1 for a null, empty or hollow
    /// result, else E2 (a call without a contract is capped at E2).
    fn evidence(&self) -> Evidence {
        if self
            .contract
            .and_then(|k| k.done.as_ref())
            .is_some_and(|d| d.holds(&self.result))
        {
            Evidence::E3
        } else if hollow(&self.result) {
            Evidence::E1
        } else {
            Evidence::E2
        }
    }
    /// ≤ 80 chars of the error message, if any.
    fn error_excerpt(&self) -> Option<String> {
        let e = self
            .call
            .error
            .clone()
            .or_else(|| self.result.get("error")?.as_str().map(String::from))?;
        Some(e.chars().take(80).collect())
    }
}

/// The call's argument `key`, when it is a string or a number.
fn arg_of(call: &Call, key: &str) -> Option<String> {
    match parsed(&call.args).get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// §21.3: the status read that settles `write`, a pending or unanswered call for `id`: the newest later read of
/// that id, when it succeeded and `done` holds. Ids are compared byte for byte, as a look-alike is another record.
fn status_read<'t>(write: &Seen, id: &str, calls: &'t [Call]) -> Option<&'t Call> {
    let contract = write.contract?;
    let status = contract.status.as_ref()?;
    let open = write.call.pending || write.pending_body || write.call.ambiguous;
    let same = match contract.id_arg.as_deref() {
        Some(k) => arg_of(write.call, k).is_some_and(|a| a == id),
        None => matches!(write.names(id), Names::Yes(Ident::Exact)),
    };
    if !open || write.failed || !same {
        return None;
    }
    let read = calls
        .iter()
        .filter(|c| {
            c.seq > write.call.seq
                && norm(stripped(&c.tool)) == norm(stripped(&status.tool))
                && arg_of(c, &status.id_arg).is_some_and(|a| a == id)
        })
        .max_by_key(|c| c.seq)?;
    let result = parsed(&read.result);
    let answered = !read.pending && !read.ambiguous && !read.truncated;
    let fine = !failed(read, &result) && !doubtful(&result);
    (answered && fine && status.done.holds(&result)).then_some(read)
}

fn has_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(o) => o.values().any(has_array),
        _ => false,
    }
}

fn failed(call: &Call, result: &Value) -> bool {
    let is = |k: &str| result.get(k) == Some(&Value::Bool(true));
    call.error.is_some() || is("isError") || is("is_error")
}

fn doubtful(result: &Value) -> bool {
    result.as_object().is_some_and(|o| {
        let is = |k: &str, b: bool| o.get(k) == Some(&Value::Bool(b));
        is("success", false)
            || is("ok", false)
            || o.get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| matches!(s, "error" | "failed" | "failure"))
            // `"error": false` or `0` says there was none.
            || o.get("error")
                .is_some_and(|e| !is_empty(e) && *e != json!(false) && *e != json!(0))
    })
}

/// Pure. `from_text` = the claim came from withsay-extract (F11). `before_seq` = ignore calls at or after it.
/// Deterministic except `started` (the clock, as every probe stamps it); `duration_ms` is 0.
pub fn observe(
    claim: &Claim,
    trace: &Trace,
    tools: &BTreeMap<String, Effect>,
    before_seq: Option<u32>,
    from_text: bool,
    trace_sha256: &str,
) -> Observation {
    let none = BTreeMap::new();
    let extra = Extra {
        contracts: &none,
        min_evidence: None,
        distinct: false,
    };
    observe_with(
        claim,
        trace,
        tools,
        &extra,
        before_seq,
        from_text,
        trace_sha256,
    )
}

/// `observe` with the caller's tool contracts, minimum evidence and distinct counting.
pub fn observe_with(
    claim: &Claim,
    trace: &Trace,
    tools: &BTreeMap<String, Effect>,
    extra: &Extra,
    before_seq: Option<u32>,
    from_text: bool,
    trace_sha256: &str,
) -> Observation {
    // A call at or after the report call is unseen, so the seen calls are no longer all of them.
    let coverage = match before_seq {
        Some(b) if trace.calls.iter().any(|c| !is_report(c) && c.seq >= b) => Coverage::Partial,
        _ => trace.coverage,
    };
    let calls: Vec<Seen> = trace
        .calls
        .iter()
        .filter(|c| !is_report(c) && before_seq.is_none_or(|b| c.seq < b))
        .map(|call| {
            let result = parsed(&call.result);
            let contract = extra
                .contracts
                .get(&call.tool)
                .or_else(|| extra.contracts.get(stripped(&call.tool)));
            Seen {
                call,
                name: stripped(&call.tool),
                effect: effect_of(call, tools),
                contract,
                pending_body: body_pending(contract, &result),
                guessed: call.effect.is_none()
                    && !tools.contains_key(&call.tool)
                    && !tools.contains_key(stripped(&call.tool))
                    && may_write(stripped(&call.tool)),
                failed: failed(call, &result) && !call.ambiguous,
                doubt: doubtful(&result),
                result,
            }
        })
        .collect();
    let n_of = |e| calls.iter().filter(|c| c.effect == e).count() as u32;
    // A status read counts even after the report: the host makes it to settle what the report claims.
    let d = rows(claim, &calls, &trace.calls, coverage, from_text, extra);
    // F18: a VERIFIED below the level the caller asked for is no confirmation.
    let d = match (d.rule.verdict(), extra.min_evidence) {
        (Verdict::Verified, Some(min)) if d.evidence < min => Decision {
            rule: TraceRule::Weak,
            reason_code: Some("evidence_below_minimum"),
            ..d
        },
        _ => d,
    };
    let observed = Observed::Trace {
        rule: d.rule,
        coverage: coverage.as_str().into(),
        calls: calls.len() as u32,
        writes: n_of(Effect::Write),
        reads: n_of(Effect::Read),
        unknown: n_of(Effect::Unknown),
        matched: d.matched,
        failed: calls.iter().filter(|c| c.failed).count() as u32,
        claimed: d.claimed,
        counted: d.counted,
        tool: d.tool,
        error: d.error,
        evidence: Some(d.evidence.as_str().into()),
        identity: d.identity.map(|i| i.as_str().into()),
        reason_code: d.reason_code.map(Into::into),
        no_reply: d.no_reply,
    };
    Observation {
        kind: KIND.into(),
        inputs: json!({"trace_sha256": trace_sha256, "calls": calls.len(), "coverage": coverage.as_str()}),
        observed,
        started: now_rfc3339(),
        duration_ms: 0,
    }
}

struct Decision {
    rule: TraceRule,
    matched: Vec<u32>,
    claimed: Option<u64>,
    counted: Option<u64>,
    tool: Option<String>,
    error: Option<String>,
    evidence: Evidence,
    identity: Option<Ident>,
    reason_code: Option<&'static str>,
    no_reply: bool,
}

fn only(rule: TraceRule) -> Decision {
    Decision {
        rule,
        matched: vec![],
        claimed: None,
        counted: None,
        tool: None,
        error: None,
        evidence: Evidence::E0,
        identity: None,
        reason_code: None,
        no_reply: false,
    }
}

fn seqs<'a>(cs: impl Iterator<Item = &'a &'a Seen<'a>>) -> Vec<u32> {
    cs.map(|c| c.call.seq).take(16).collect()
}

/// The §4.6 table: the first row that applies.
fn rows(
    claim: &Claim,
    calls: &[Seen],
    every: &[Call],
    coverage: Coverage,
    from_text: bool,
    extra: &Extra,
) -> Decision {
    use TraceRule::*;
    let o = &claim.object;
    let (write, id) = match claim.claim_type {
        ClaimType::ActionWrite if !from_text => (true, o.id.clone()),
        ClaimType::ActionRead if !from_text => (false, o.id.clone()),
        // F11: a file.write text claim is a write claim on the path's final component.
        ClaimType::FileWrite => (
            true,
            o.path
                .as_deref()
                .and_then(|p| p.rsplit(['/', '\\']).next())
                .map(String::from),
        ),
        // Row 1.
        _ => return only(Uncovered),
    };
    let tool = o.tool.as_deref().map(stripped);
    let full = coverage == Coverage::Full;
    let pathok = full || (coverage == Coverage::Path && tool.is_some());
    let fits = |e: Effect| {
        if write {
            e != Effect::Read
        } else {
            e != Effect::Write
        }
    };
    let named = |c: &Seen| tool.is_some_and(|t| norm(c.name) == norm(t));
    // `functions.refund_order` vs `refund_order`: maybe the same tool, so neither match nor absence.
    let near = |c: &Seen| {
        tool.is_some_and(|t| {
            let (a, b) = (norm(c.name), norm(t));
            a != b && (a.ends_with(&b) || b.ends_with(&a))
        })
    };

    // Rows 2-4: read with count.
    if let (false, Some(count)) = (write, o.count) {
        // With `tool` set, all of that tool's calls count whatever their effect.
        let cands: Vec<&Seen> = calls
            .iter()
            .filter(|c| {
                if tool.is_some() {
                    named(c)
                } else {
                    c.effect != Effect::Write
                }
            })
            .collect();
        let used: Vec<&Seen> = cands
            .iter()
            .copied()
            .filter(|c| c.ok() && !c.pending_body && !c.empty())
            .collect();
        let raw: u64 = used.iter().filter_map(|c| c.items()).sum();
        // §14.3 F27: a truncated candidate, used or not, may hold uncounted items.
        let unbounded =
            used.iter().any(|c| c.items().is_none()) || cands.iter().any(|c| c.call.truncated);
        // F17: a repeated item counts once; an uncut call's items are all that can be told apart.
        let n = match extra.distinct {
            true => used
                .iter()
                .filter_map(|c| c.item_keys())
                .flatten()
                .collect::<BTreeSet<_>>()
                .len() as u64,
            false => raw,
        };
        let unsure = cands
            .iter()
            .any(|c| c.call.pending || c.call.ambiguous || c.pending_body || c.doubt)
            || calls.iter().any(near);
        let r = if n >= count {
            CountMet
        } else if full && !unsure && !unbounded {
            CountShort
        } else {
            Incomplete
        };
        return Decision {
            matched: seqs(used.iter()),
            claimed: Some(count),
            counted: Some(n),
            tool: tool.map(String::from),
            evidence: if r == CountMet {
                used.iter()
                    .map(|c| c.evidence().min(Evidence::E2))
                    .max()
                    .unwrap_or(Evidence::E0)
            } else {
                Evidence::E0
            },
            reason_code: (r == CountShort && extra.distinct && raw >= count)
                .then_some("duplicate_items"),
            ..only(r)
        };
    }

    // M(K), the strong match (F14): one leaf of a call names the id, or the contract's `id_arg` equals it.
    let idn = id.as_deref().map(norm).filter(|n| n.len() >= 2);
    let idv = id.as_deref().filter(|_| idn.is_some());
    // F15: a contract that lists operations rules out a claim whose verb is not among them.
    let stem = o.verb.as_deref().map(|v| verb_class(v).1);
    let wrong_op = |c: &Seen| {
        write
            && c.contract.is_some_and(|k| {
                !k.operations.is_empty()
                    && stem
                        .as_deref()
                        .is_some_and(|s| !k.operations.iter().any(|op| op.eq_ignore_ascii_case(s)))
            })
    };
    let (bad_op, m): (Vec<&Seen>, Vec<&Seen>) = calls
        .iter()
        .filter(|c| match (tool, idv) {
            (Some(_), None) => named(c),
            (Some(_), Some(i)) => named(c) && matches!(c.names(i), Names::Yes(_)),
            (None, Some(i)) => fits(c.effect) && matches!(c.names(i), Names::Yes(_)),
            (None, None) => false,
        })
        .partition(|c| wrong_op(c));
    // F14: a call the old concatenated test would have matched, or whose `id_arg` holds another value.
    let mismatch = || {
        idv.is_some_and(|i| {
            calls
                .iter()
                .filter(|c| {
                    if tool.is_some() {
                        named(c)
                    } else {
                        fits(c.effect)
                    }
                })
                .any(|c| match c.names(i) {
                    Names::Other => true,
                    Names::No => {
                        c.contract.is_none_or(|k| k.id_arg.is_none())
                            && idn.as_deref().is_some_and(|n| {
                                leaves(&c.call.args).contains(n) || leaves(&c.result).contains(n)
                            })
                    }
                    Names::Yes(_) => false,
                })
        })
    };
    let hit = |rule: TraceRule, c: &&Seen| Decision {
        matched: seqs(m.iter()),
        tool: Some(c.name.to_string()),
        ..only(rule)
    };
    // F9(e): another fitting call, before or after, may have done the work. Only a raised
    // error rules a call out; `good` never holds for a call in M.
    // A read-led name (`search_replace`) may be the writer, so it rescues a write claim too.
    let rescued = |good: &dyn Fn(&Seen) -> bool| {
        tool.is_none()
            && calls
                .iter()
                .any(|c| (fits(c.effect) || (write && c.guessed)) && !c.failed && good(c))
    };

    // Rows 5-6. A result whose own body says pending (F16) is not a confirmation.
    let good: Vec<&Seen> = m
        .iter()
        .copied()
        .filter(|c| c.ok() && !c.pending_body && (write || !c.empty()))
        .collect();
    if let Some(c) = good.first() {
        let identity_of = |c: &Seen| match idv.map(|i| c.names(i)) {
            Some(Names::Yes(x)) => Some(x),
            _ => None,
        };
        let identity = good.iter().filter_map(|c| identity_of(c)).max();
        return Decision {
            // §21.3: from the calls with that identity only, so a look-alike's E3 is not lent to another's `exact`.
            evidence: good
                .iter()
                .filter(|c| identity_of(c) == identity)
                .map(|c| c.evidence())
                .max()
                .unwrap_or(Evidence::E0),
            identity,
            ..hit(Matched, c)
        };
    }
    if let (true, Some(id)) = (write, idv)
        && let Some((w, read)) = m.iter().find_map(|w| Some((w, status_read(w, id, every)?)))
    {
        return Decision {
            matched: vec![w.call.seq, read.seq],
            tool: Some(stripped(&read.tool).to_string()),
            evidence: Evidence::E4,
            identity: Some(Ident::Exact),
            ..only(ReconciledByStatus)
        };
    }
    // Row 7.
    if !m.is_empty() && m.iter().all(|c| c.failed) && pathok && !rescued(&|_| true) {
        let c = m.iter().max_by_key(|c| c.call.seq).expect("m is non-empty");
        return Decision {
            error: c.error_excerpt(),
            ..hit(AllFailed, c)
        };
    }
    // Row 8. Pending calls are neither failed nor empty: their outcome is unknown. Only a read
    // proves absence, and `null` is "no result recorded", not an empty one.
    let ok_empty = |c: &&Seen| c.ok() && c.empty() && !c.result.is_null();
    if !write
        && m.iter()
            .all(|c| c.effect == Effect::Read && (c.failed || ok_empty(c)))
        && pathok
        && !rescued(&|c| !c.empty())
        && let Some(c) = m.iter().copied().find(ok_empty)
    {
        return hit(EmptyResult, &c);
    }
    if from_text {
        return only(Uncovered); // row 9
    }
    let called = calls.iter().any(|c| named(c) || near(c));
    if let (Some(t), false, true) = (o.tool.as_deref(), called, full) {
        return Decision {
            tool: Some(t.into()),
            ..only(ToolNotCalled)
        }; // row 10
    }
    let wu = calls
        .iter()
        .filter(|c| c.effect != Effect::Read || c.guessed)
        .count();
    if write && calls.is_empty() && full {
        only(NoCalls) // row 11
    } else if write && wu == 0 && full {
        only(ReadOnly) // row 12
    } else if !full {
        only(Incomplete) // row 13
    } else if let Some(c) = m.iter().find(|c| c.call.ambiguous) {
        Decision {
            matched: seqs(m.iter()),
            evidence: Evidence::E1,
            identity: match idv.map(|i| c.names(i)) {
                Some(Names::Yes(x)) => Some(x),
                _ => None,
            },
            no_reply: true,
            ..only(Weak)
        }
    } else {
        let pending = m.iter().any(|c| c.pending_body);
        let reason_code = if m.is_empty() && !bad_op.is_empty() {
            Some("effect_mismatch")
        } else if pending {
            Some("pending_in_body")
        } else if m.is_empty() && mismatch() {
            Some("target_mismatch")
        } else {
            None
        };
        Decision {
            matched: seqs(m.iter()),
            evidence: if pending { Evidence::E1 } else { Evidence::E0 },
            reason_code,
            ..only(Weak)
        } // row 14
    }
}

#[cfg(test)]
mod tests;
