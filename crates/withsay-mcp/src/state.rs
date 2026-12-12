//! What the proxy knows: pending client requests, tool hints and the tier-0 trace (§9.2, §9.3).
//! Pure except for the history file, which is written but never read back. Every method takes one raw line and never changes it.

use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;

use crate::Options;

pub(crate) const REPORT_TOOL: &str = "report_completion";
const REPORT_DESCRIPTION: &str = "Call this once, immediately before your final answer. List every action you completed through a tool in this session that changed or read something outside this conversation. Do not list things you only wrote in your reply. Each claim is checked against your own tool calls.";
/// §6, byte-for-byte the canonical `spec/conformance/report_completion.schema.json`.
pub(crate) const REPORT_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["claims"],
 "properties":{"claims":{"type":"array","maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["verb","object"],
   "properties":{"verb":{"type":"string","maxLength":64,"description":"What you did, one word, past tense: refunded, sent, updated, read."},
                 "object":{"type":"string","maxLength":128,"description":"What you did it to: order, email, record, sources."},
                 "id":{"type":"string","maxLength":128,"description":"Identifier of that thing exactly as it appears in tool arguments or results."},
                 "count":{"type":"integer","minimum":0,"description":"For read claims: how many items you read."},
                 "tool":{"type":"string","maxLength":128,"description":"The tool that did it."},
                 "text":{"type":"string","maxLength":400,"description":"The sentence you will tell the user."}}}}}}"#;
const MAX_CALLS: usize = 5000;
const MAX_STR: usize = 4096;
const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";

/// What a client request (by id) asked for, so its response can be read.
enum Asked {
    ToolsList { first: bool },
    ToolsCall(u64),
    Task(String),
}

struct Call {
    seq: u64,
    v: Value, // §4.1 call object
    awaiting_input: bool,
    saved: bool,
}

pub(crate) enum FromClient {
    Forward,
    /// A `report_completion` call the proxy answers itself; `params` are the witness params.
    Report {
        id: Value,
        modern: bool,
        params: Value,
    },
}

pub(crate) struct State {
    session: String,
    history: Option<PathBuf>,
    history_failed: bool,
    read: HashSet<String>,
    write: HashSet<String>,
    hints: HashMap<String, &'static str>, // tool → effect from a positive annotation, last complete tools/list
    upstream_owns_report: bool,
    listing: (HashMap<String, &'static str>, bool), // hints and ownership of the tools/list being paged
    asked: HashMap<String, Asked>, // client→upstream request id (raw JSON) → what it asked
    tasks: HashMap<String, u64>,   // taskId → seq
    calls: Vec<Call>,              // ascending seq
    next_seq: u64,
    partial: bool,
    agent: Option<String>,
    sources: Vec<Value>,
}

impl State {
    /// History is not loaded: a later proxy with the same argv hash must not let an earlier
    /// session's calls match this session's claims.
    pub(crate) fn new(opts: &Options) -> State {
        State {
            session: opts.session.clone(),
            history: opts.history.clone(),
            history_failed: false,
            read: opts.read.iter().cloned().collect(),
            write: opts.write.iter().cloned().collect(),
            hints: HashMap::new(),
            upstream_owns_report: false,
            listing: (HashMap::new(), false),
            asked: HashMap::new(),
            tasks: HashMap::new(),
            calls: Vec::new(),
            next_seq: 0,
            partial: false,
            agent: None,
            sources: opts
                .sources
                .iter()
                .map(|(name, text)| json!({"name": name, "text": text}))
                .collect(),
        }
    }

    pub(crate) fn client_line(&mut self, line: &[u8]) -> FromClient {
        let Ok(Value::Object(m)) = serde_json::from_slice::<Value>(line) else {
            return FromClient::Forward;
        };
        // A client line without `method` is a response to a (legacy) server request: nothing to track.
        let Some(method) = m.get("method").and_then(Value::as_str) else {
            return FromClient::Forward;
        };
        let empty = Map::new();
        let p = m.get("params").and_then(Value::as_object).unwrap_or(&empty);
        let meta = p.get("_meta").and_then(Value::as_object);
        let info = meta.and_then(|m| m.get(META_CLIENT)).or_else(|| {
            (method == "initialize")
                .then(|| p.get("clientInfo"))
                .flatten()
        });
        if let Some(name) = info.and_then(|i| i.get("name")).and_then(Value::as_str) {
            self.agent = Some(name.to_owned());
        }
        let Some(id) = m.get("id").filter(|id| !id.is_null()) else {
            return FromClient::Forward; // notification; a cancelled call simply stays pending
        };
        let key = id.to_string();
        self.asked.remove(&key); // ids are reused after completion
        match method {
            "tools/list" => {
                let first = !p.contains_key("cursor");
                self.asked.insert(key, Asked::ToolsList { first });
            }
            "tools/call" => {
                let Some(name) = p.get("name").and_then(Value::as_str) else {
                    return FromClient::Forward;
                };
                let (args, truncated) = cut(p.get("arguments").cloned().unwrap_or(Value::Null));
                if name == REPORT_TOOL && !self.upstream_owns_report {
                    let seq = self.push(name, args, truncated, Value::Null, id);
                    let c = self.call(seq).expect("just pushed");
                    c.v["pending"] = false.into();
                    self.save(seq);
                    let modern = meta.is_some_and(|m| m.contains_key(META_VERSION));
                    return FromClient::Report {
                        id: id.clone(),
                        modern,
                        params: self.witness_params(),
                    };
                }
                // MRTR: a retry carrying the answers replaces its input_required call (§9.3).
                let retry = p.contains_key("inputResponses") || p.contains_key("requestState");
                let prior = self.calls.iter_mut().find(|c| {
                    retry && c.awaiting_input && c.v["tool"] == name && c.v["args"] == args
                });
                let seq = match prior {
                    Some(c) => {
                        c.awaiting_input = false;
                        c.v["id"] = id.to_string().into();
                        c.seq
                    }
                    None => {
                        let effect = self.effect(name);
                        self.push(name, args, truncated, effect, id)
                    }
                };
                self.asked.insert(key, Asked::ToolsCall(seq));
            }
            "tasks/get" | "tasks/result" => {
                if let Some(t) = p.get("taskId").and_then(Value::as_str) {
                    self.asked.insert(key, Asked::Task(t.to_owned()));
                }
            }
            _ => {}
        }
        FromClient::Forward
    }

    /// `--withhold`: the response to a `tools/call` with each matched span of its text blocks replaced by
    /// `[withheld W-id]`; None when it is not such a response, nothing matched, or the scan could not run (the
    /// line then goes on as it came). Only the text blocks are read: the proxy does not look into images,
    /// resources or `structuredContent`.
    pub(crate) fn withhold_result(&self, line: &[u8], scan: &mut crate::Scan) -> Option<Vec<u8>> {
        let Ok(Value::Object(mut m)) = serde_json::from_slice::<Value>(line) else {
            return None;
        };
        let id = m.get("id").filter(|id| !id.is_null())?;
        if !matches!(self.asked.get(&id.to_string()), Some(Asked::ToolsCall(_))) {
            return None;
        }
        let blocks = m
            .get_mut("result")?
            .get_mut("content")?
            .as_array_mut()?
            .iter_mut()
            .filter(|b| b["type"] == "text" && b["text"].is_string())
            .collect::<Vec<_>>();
        let texts: Vec<String> = blocks
            .iter()
            .map(|b| b["text"].as_str().unwrap_or_default().to_owned())
            .collect();
        if texts.iter().all(String::is_empty) {
            return None;
        }
        let spans = match scan(&texts) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return None,
            Err(e) => {
                eprintln!("withsay mcp: --withhold: {e}; the result is forwarded as it came");
                return None;
            }
        };
        let mut changed = false;
        for (i, block) in blocks.into_iter().enumerate() {
            let mut mine: Vec<&crate::Span> = spans.iter().filter(|s| s.text == i).collect();
            mine.sort_by_key(|s| s.range);
            // Overlapping spans become one, named by the first.
            let mut merged: Vec<(usize, usize, &str)> = Vec::new();
            for s in mine {
                match merged.last_mut() {
                    Some(last) if s.range.0 < last.1 => last.1 = last.1.max(s.range.1),
                    _ => merged.push((s.range.0, s.range.1, &s.id)),
                }
            }
            let text = &texts[i];
            let mut out = String::new();
            let mut at = 0;
            for (a, b, id) in merged {
                if a < at
                    || b > text.len()
                    || !text.is_char_boundary(a)
                    || !text.is_char_boundary(b)
                {
                    continue;
                }
                out.push_str(&text[at..a]);
                out.push_str(&format!("[withheld {id}]"));
                at = b;
                changed = true;
            }
            out.push_str(&text[at..]);
            block["text"] = Value::String(out);
        }
        if !changed {
            return None;
        }
        let mut out = serde_json::to_vec(&m).ok()?;
        out.push(b'\n');
        Some(out)
    }

    /// Returns a replacement line only for the last page of a `tools/list` result (§9.2 (a)).
    pub(crate) fn upstream_line(&mut self, line: &[u8]) -> Option<Vec<u8>> {
        let Ok(Value::Object(mut m)) = serde_json::from_slice::<Value>(line) else {
            return None;
        };
        if let Some(method) = m.get("method").and_then(Value::as_str) {
            if matches!(method, "notifications/tasks" | "notifications/tasks/status")
                && let Some(p) = m.get("params").and_then(Value::as_object)
                && let Some(t) = p.get("taskId").and_then(Value::as_str)
            {
                self.task_state(t, p);
            }
            return None;
        }
        if !m.contains_key("result") && !m.contains_key("error") {
            return None;
        }
        let Some(id) = m.get("id").filter(|id| !id.is_null()) else {
            eprintln!("withsay mcp: upstream sent a response with no id; forwarded");
            return None;
        };
        match self.asked.remove(&id.to_string())? {
            Asked::ToolsList { first } => return self.tools_list(first, &mut m),
            Asked::ToolsCall(seq) => self.call_response(seq, &m),
            Asked::Task(t) => {
                let r = m.get("result").and_then(Value::as_object)?;
                if r.contains_key("status") {
                    self.task_state(&t, r);
                } else if let Some(seq) = self.tasks.remove(&t) {
                    self.complete(seq, r); // legacy tasks/result: the plain CallToolResult
                }
            }
        }
        None
    }

    /// Ownership and hints change only when a listing's last page arrives, never on the request:
    /// until then the previous listing holds (an upstream's own tool is never swallowed meanwhile).
    fn tools_list(&mut self, first: bool, m: &mut Map<String, Value>) -> Option<Vec<u8>> {
        let r = m.get_mut("result")?.as_object_mut()?;
        if first {
            self.listing = (HashMap::new(), false);
        }
        for t in r.get("tools")?.as_array()? {
            let Some(name) = t.get("name").and_then(Value::as_str) else {
                continue;
            };
            self.listing.1 |= name == REPORT_TOOL;
            let hint =
                |k: &str| t.pointer(&format!("/annotations/{k}")) == Some(&Value::Bool(true));
            if hint("readOnlyHint") {
                self.listing.0.insert(name.to_owned(), "read");
            } else if hint("destructiveHint") {
                self.listing.0.insert(name.to_owned(), "write");
            }
        }
        if r.get("nextCursor").is_some_and(|c| !c.is_null()) {
            return None;
        }
        self.hints = std::mem::take(&mut self.listing.0);
        self.upstream_owns_report = self.listing.1;
        if self.upstream_owns_report {
            return None;
        }
        let tool = json!({"name": REPORT_TOOL, "description": REPORT_DESCRIPTION,
            "inputSchema": serde_json::from_str::<Value>(REPORT_SCHEMA).expect("valid schema"),
            "annotations": {"readOnlyHint": true}});
        r.get_mut("tools")?.as_array_mut()?.push(tool);
        let mut out = serde_json::to_vec(m).expect("serialisable");
        out.push(b'\n');
        Some(out)
    }

    fn call_response(&mut self, seq: u64, m: &Map<String, Value>) {
        if let Some(e) = m.get("error") {
            return self.finish_call(seq, Value::Null, Some(rpc_error(e)));
        }
        let Some(r) = m.get("result").and_then(Value::as_object) else {
            return;
        };
        // Legacy (2025-11-25) task: nested, no resultType. Checked before "absent resultType = complete".
        if !r.contains_key("resultType")
            && let Some(t) = r
                .get("task")
                .and_then(|t| t.get("taskId"))
                .and_then(Value::as_str)
        {
            self.tasks.insert(t.to_owned(), seq);
            return;
        }
        match r.get("resultType").map(|t| t.as_str()) {
            None | Some(Some("complete")) => self.complete(seq, r),
            Some(Some("input_required")) => {
                if let Some(c) = self.call(seq) {
                    c.awaiting_input = true;
                }
            }
            Some(Some("task")) => {
                if let Some(t) = r.get("taskId").and_then(Value::as_str) {
                    self.tasks.insert(t.to_owned(), seq);
                }
            }
            _ => {} // unknown resultType: outcome unknown, stays pending
        }
    }

    /// A terminal task state (tasks/get result or a task notification) closes its call.
    fn task_state(&mut self, task: &str, t: &Map<String, Value>) {
        let Some(&seq) = self.tasks.get(task) else {
            return;
        };
        match t.get("status").and_then(Value::as_str) {
            Some("completed") => {
                // Legacy tasks/get has no `result`; its outcome comes from tasks/result.
                if let Some(r) = t.get("result").and_then(Value::as_object) {
                    self.tasks.remove(task);
                    self.complete(seq, r);
                }
            }
            Some("failed") => {
                self.tasks.remove(task);
                let msg = match (
                    t.get("error"),
                    t.get("statusMessage").and_then(Value::as_str),
                ) {
                    (Some(e), _) if e.is_object() => rpc_error(e),
                    (_, Some(s)) => s.to_owned(),
                    _ => "task failed".to_owned(),
                };
                self.finish_call(seq, Value::Null, Some(msg));
            }
            _ => {}
        }
    }

    /// A CallToolResult: `isError` → error text; else structuredContent, else the text blocks.
    fn complete(&mut self, seq: u64, r: &Map<String, Value>) {
        let content = r.get("content").and_then(Value::as_array);
        let texts: Vec<&str> = content
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        if r.get("isError") == Some(&Value::Bool(true)) {
            return self.finish_call(seq, Value::Null, Some(texts.join("\n")));
        }
        let result = match (r.get("structuredContent"), content) {
            (Some(s), _) => s.clone(),
            _ if !texts.is_empty() => texts.join("\n").into(),
            // Image-only output is not "empty": keep the blocks so tier 0 never reads it as nothing.
            (_, Some(c)) if !c.is_empty() => Value::Array(c.clone()),
            _ => Value::Null,
        };
        self.finish_call(seq, result, None);
    }

    fn finish_call(&mut self, seq: u64, result: Value, error: Option<String>) {
        let Some(c) = self.call(seq) else { return };
        let (result, rt) = cut(result);
        let (error, et) = cut(error.map_or(Value::Null, Value::String));
        c.v["truncated"] = (c.v["truncated"] == true || rt || et).into();
        c.v["result"] = result;
        c.v["error"] = error;
        c.v["pending"] = false.into();
        c.awaiting_input = false;
        c.saved = false; // a late response after an earlier save is appended again; the newer line wins on load
        self.save(seq);
    }

    /// User overrides win, --write over --read; then a positive annotation; else null, so the
    /// daemon classifies the tool by name (§4.3) instead of every unknown tool counting as a write.
    fn effect(&self, tool: &str) -> Value {
        if self.write.contains(tool) {
            "write".into()
        } else if self.read.contains(tool) {
            "read".into()
        } else {
            self.hints.get(tool).map_or(Value::Null, |&e| e.into())
        }
    }

    fn push(&mut self, tool: &str, args: Value, truncated: bool, effect: Value, id: &Value) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        let v = json!({"seq": seq, "tool": tool, "args": args, "result": null, "error": null, "effect": effect,
            "pending": true, "truncated": truncated, "agent": null, "id": id.to_string()});
        self.calls.push(Call {
            seq,
            v,
            awaiting_input: false,
            saved: false,
        });
        if self.calls.len() > MAX_CALLS {
            if !self.calls[0].saved {
                let s = self.calls[0].seq;
                self.save(s);
            }
            self.calls.remove(0);
            self.partial = true;
        }
        seq
    }

    fn call(&mut self, seq: u64) -> Option<&mut Call> {
        let i = self.calls.binary_search_by_key(&seq, |c| c.seq).ok()?;
        Some(&mut self.calls[i])
    }

    fn save(&mut self, seq: u64) {
        let Some(path) = self.history.clone() else {
            return;
        };
        let Some(c) = self.call(seq) else { return };
        if c.saved {
            return;
        }
        c.saved = true;
        let mut line = serde_json::to_vec(&c.v).expect("serialisable");
        line.push(b'\n');
        if let Err(e) = append(&path, &line)
            && !std::mem::replace(&mut self.history_failed, true)
        {
            eprintln!("withsay mcp: cannot write {}: {e}", path.display());
        }
    }

    /// At shutdown: calls whose outcome never arrived are kept as pending.
    pub(crate) fn finish(&mut self) {
        let unsaved: Vec<u64> = self
            .calls
            .iter()
            .filter(|c| !c.saved)
            .map(|c| c.seq)
            .collect();
        for seq in unsaved {
            self.save(seq);
        }
    }

    fn witness_params(&self) -> Value {
        let calls: Vec<&Value> = self.calls.iter().map(|c| &c.v).collect();
        let mut context = json!({"harness": "mcp", "session": self.session, "tiers": [0]});
        if let Some(a) = &self.agent {
            context["agent_id"] = a.as_str().into();
        }
        let mut p = json!({"trace": {"coverage": if self.partial { "partial" } else { "path" }, "calls": calls}, "context": context});
        // §17 G13: the operator's sources ground the sentences the report says it will tell the user. With no such
        // sentence there is nothing to ground, and the witness stays exactly as without sources.
        let report = self.calls.iter().rev().find(|c| c.v["tool"] == REPORT_TOOL);
        let text: Vec<&str> = report
            .and_then(|c| c.v["args"]["claims"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|c| c["text"].as_str())
            .collect();
        if !text.is_empty() {
            // The output guard (unlearn.md §8) sees the report's sentences with or without sources; only the
            // grounding needs `text`, so the witness is otherwise unchanged.
            p["guard_text"] = text.join("\n").into();
            if !self.sources.is_empty() {
                p["text"] = text.join("\n").into();
                p["sources"] = self.sources.clone().into();
            }
        }
        p
    }
}

/// The response line to a `report_completion` call (§9.4).
pub(crate) fn answer(id: &Value, modern: bool, outcome: Result<Value, String>) -> Vec<u8> {
    let mut result = match outcome {
        Ok(w) => {
            let instruction = w
                .get("instruction")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let n = w
                .get("verdicts")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let text = instruction.clone().unwrap_or_else(|| {
                let s = if n == 1 { "" } else { "s" };
                format!("withsay: {n} claim{s} checked against your tool calls; none contradicted.")
            });
            json!({"content": [{"type": "text", "text": text}], "structuredContent": w, "isError": instruction.is_some()})
        }
        Err(msg) => {
            json!({"content": [{"type": "text", "text": format!("withsay: not recorded ({msg})")}], "isError": false})
        }
    };
    if modern {
        result["resultType"] = "complete".into();
    }
    let mut out = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
        .expect("serialisable");
    out.push(b'\n');
    out
}

fn rpc_error(e: &Value) -> String {
    let code = e.get("code").map_or_else(String::new, Value::to_string);
    let msg = e.get("message").and_then(Value::as_str).unwrap_or("");
    format!("{code}: {msg}")
}

/// Cuts every string longer than 4096 chars to 4096 (chars, not bytes); reports whether any was cut.
fn cut(mut v: Value) -> (Value, bool) {
    fn walk(v: &mut Value) -> bool {
        match v {
            Value::String(s) => match s.char_indices().nth(MAX_STR) {
                Some((i, _)) => {
                    s.truncate(i);
                    true
                }
                None => false,
            },
            Value::Array(a) => a.iter_mut().fold(false, |t, x| walk(x) | t),
            Value::Object(o) => o.values_mut().fold(false, |t, x| walk(x) | t),
            _ => false,
        }
    }
    let t = walk(&mut v);
    (v, t)
}

fn append(path: &std::path::Path, line: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        // Private like the files in it; also tightens a directory an older withsay created 0755.
        #[cfg(unix)]
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(line)
}

#[cfg(test)]
mod tests;
