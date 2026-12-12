//! T3: the corpus runner and its kill rule, over `spec/lineage/cases.json` (shape and key grammar:
//! `spec/lineage/README.md`). A node `key` is the id without its hashed part (`occ:`, `loc:`, `route:`
//! and `agg:` keys are matched on fields; a trailing `*` is a prefix, `*` is any). A string entry or
//! `{"unreadable": ...}` is a log line that does not decode, as is a verdict of an unknown claim type.
//! `erratum.receipt: "@N"` is the hash of entry N. A strike row is `[erratum_id, strike_id, STATE]`.
//! `expect.error` is `{exit, contains?, candidates?}` or one of `not_found|ambiguous|over_cap`.
mod common;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use withsay_core::{Occurrence, StrikeState};
use withsay_lineage::*;

fn cases_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/cases.json")
}

fn load() -> Option<Vec<Value>> {
    let text = std::fs::read_to_string(cases_path()).ok()?;
    let v: Value = serde_json::from_str(&text).expect("cases.json is JSON");
    Some(match v {
        Value::Array(a) => a,
        Value::Object(mut o) => o
            .remove("cases")
            .and_then(|c| c.as_array().cloned())
            .expect("cases.json holds a `cases` array"),
        _ => panic!("cases.json is an array of cases"),
    })
}

/// `spec/lineage/withheld/*.json`: arrays of cases of the same shape, for the withholding subject kind.
fn load_withheld() -> Vec<Value> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/withheld");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|d| d.filter_map(|e| Some(e.ok()?.path())).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e == "json"));
    files.sort();
    files
        .iter()
        .flat_map(|p| {
            let text = std::fs::read_to_string(p).expect("a withheld corpus file reads");
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Array(a)) => a,
                other => panic!("{}: an array of cases, got {other:?}", p.display()),
            }
        })
        .collect()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn parse<T: serde::de::DeserializeOwned>(v: &Value, what: &str) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{what}: {e}"))
}

fn options(v: &Value) -> Options {
    let mut o = opts();
    if let Some(x) = v.get("since").and_then(Value::as_str) {
        o.since = Some(x.into());
    }
    if let Some(x) = v.get("session").and_then(Value::as_str) {
        o.session = Some(x.into());
    }
    o.redact = match v.get("redact").and_then(Value::as_str) {
        Some("flag") => Some(RedactedBy::Flag),
        Some("config") => Some(RedactedBy::Config),
        _ => None,
    };
    if let Some(x) = v.get("max_nodes").and_then(Value::as_u64) {
        o.max_nodes = x as u32;
    }
    o.bundle = v.get("bundle").and_then(Value::as_bool).unwrap_or(false);
    o.repo_root = v
        .get("repo_root")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    o
}

fn verified(v: Option<&Value>) -> Verified {
    let mut out = verified_ok();
    let Some(v) = v.filter(|v| v.is_object()) else {
        return out;
    };
    if let Some(x) = v.get("state") {
        out.state = parse(x, "verified.state");
    }
    if let Some(x) = v.get("rekor") {
        out.rekor = parse(x, "verified.rekor");
    }
    out.checkpoints = v
        .get("checkpoints")
        .and_then(Value::as_u64)
        .unwrap_or(out.checkpoints);
    out.unchecked_tail = v.get("unchecked_tail").and_then(Value::as_u64).unwrap_or(0);
    out.first_failed_index = v.get("first_failed_index").and_then(Value::as_u64);
    out.git_remote = v
        .get("git_remote")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(f) = v.get("failures").and_then(Value::as_array) {
        out.failures = f
            .iter()
            .map(|f| withsay_ledger::VerifyFailure {
                step: f.get("step").and_then(Value::as_u64).unwrap_or(0) as u8,
                at: s(f, "at").into(),
                message: s(f, "message").into(),
            })
            .collect();
    }
    out
}

fn local(v: Option<&Value>) -> Option<Local> {
    let v = v.filter(|v| v.is_object())?;
    let occurrences: Vec<Occurrence> = v
        .get("occurrences")
        .map_or(vec![], |o| parse(o, "local.occurrences"));
    let strikes = v
        .get("strikes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|r| {
                    let st: StrikeState =
                        serde_json::from_value(r[2].clone()).unwrap_or_else(|_| {
                            match r[2].as_str() {
                                Some("applied") => StrikeState::Applied,
                                Some("declined") => StrikeState::Declined,
                                Some("withdrawn") => StrikeState::Withdrawn,
                                _ => StrikeState::Proposed,
                            }
                        });
                    (
                        r[0].as_str().unwrap_or("").to_string(),
                        r[1].as_i64().unwrap_or(0),
                        st,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Local {
        occurrences,
        strikes,
    })
}

// ---- Key grammar (spec/lineage/README.md): a key names a node without the hashed part of its id.

fn kind_of_key(key: &str) -> Option<&'static str> {
    [
        ("session:", "session"),
        ("claim:", "claim"),
        ("source:", "source"),
        ("decl:", "declaration"),
        ("use:", "use"),
        ("verdict:", "verdict"),
        ("act:", "act"),
        ("check:", "check"),
        ("erratum:", "erratum"),
        ("occ:", "occurrence"),
        ("route:", "route"),
        ("loc:", "location"),
        ("gap:", "gap"),
        ("now:", "summary"),
        ("agg:", "aggregate"),
        ("boundary:", "boundary"),
        ("withholding:", "withholding"),
        ("chan:", "channel"),
        ("sight:", "sighting"),
    ]
    .iter()
    .find(|(p, _)| key.starts_with(p))
    .map(|(_, k)| *k)
}

fn field<'a>(n: &'a Node, name: &str) -> Option<&'a str> {
    n.fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// `<path or locator>@<start>-<end>` split into its parts.
fn at_range(rest: &str) -> Option<(&str, &str)> {
    rest.rsplit_once('@')
}

/// The nodes of `kind` a key names. `*` is every node of the kind, a trailing `*` a prefix.
fn resolve_key<'a>(d: &'a Doc, kind: &str, key: &str) -> Vec<&'a Node> {
    let of_kind = d.nodes.iter().filter(|n| n.kind.as_str() == kind);
    if key == "*" {
        return of_kind.collect();
    }
    if let Some(prefix) = key.strip_suffix('*') {
        return of_kind.filter(|n| n.id.starts_with(prefix)).collect();
    }
    match kind {
        "aggregate" => {
            let p = format!("{key}:");
            of_kind.filter(|n| n.id.starts_with(&p)).collect()
        }
        "occurrence" => {
            // occ:<artifact_kind>:<locator>@<start>-<end>
            let rest = key.strip_prefix("occ:").unwrap_or(key);
            let Some((head, range)) = at_range(rest) else {
                return vec![];
            };
            let Some((ak, locator)) = head.split_once(':') else {
                return vec![];
            };
            of_kind
                .filter(|n| {
                    field(n, "artifact kind") == Some(ak)
                        && field(n, "locator") == Some(locator)
                        && field(n, "byte range") == Some(range)
                })
                .collect()
        }
        "location" => {
            // loc:<act index>:<path>@<start>-<end>
            let rest = key.strip_prefix("loc:").unwrap_or(key);
            let Some((head, range)) = at_range(rest) else {
                return vec![];
            };
            let Some((act, path)) = head.split_once(':') else {
                return vec![];
            };
            let act_id = format!("act:{act}");
            of_kind
                .filter(|n| {
                    field(n, "path") == Some(path)
                        && field(n, "byte range") == Some(range)
                        && d.edges.iter().any(|e| e.to == n.id && e.from == act_id)
                })
                .collect()
        }
        "channel" => {
            // chan:<kind>:<name>
            let rest = key.strip_prefix("chan:").unwrap_or(key);
            let Some((ck, name)) = rest.split_once(':') else {
                return vec![];
            };
            of_kind
                .filter(|n| field(n, "kind") == Some(ck) && field(n, "name") == Some(name))
                .collect()
        }
        "route" => {
            // route:<kind>:<name>; an untested name has kind `untested`
            let rest = key.strip_prefix("route:").unwrap_or(key);
            let Some((rk, name)) = rest.split_once(':') else {
                return vec![];
            };
            of_kind
                .filter(|n| {
                    field(n, "name") == Some(name)
                        && ((rk == "untested") == (n.standing == Standing::NotTested))
                })
                .collect()
        }
        _ => of_kind.filter(|n| n.id == key).collect(),
    }
}

/// Nodes named by an edge end; the kind comes from the key's prefix.
fn resolve_end<'a>(d: &'a Doc, key: &str) -> Vec<&'a Node> {
    if key == "*" {
        return d.nodes.iter().collect();
    }
    match kind_of_key(key) {
        Some(k) => resolve_key(d, k, key),
        None => vec![],
    }
}

fn edges_between<'a>(d: &'a Doc, e: &Value) -> Vec<&'a Edge> {
    let (from, to) = (resolve_end(d, s(e, "from")), resolve_end(d, s(e, "to")));
    d.edges
        .iter()
        .filter(|x| {
            x.kind.as_str() == s(e, "kind")
                && from.iter().any(|n| n.id == x.from)
                && to.iter().any(|n| n.id == x.to)
        })
        .collect()
}

fn node_matches(n: &Node, want: &Value, d: &Doc) -> bool {
    if n.standing.as_str() != s(want, "standing") {
        return false;
    }
    for t in want["tags"].as_array().into_iter().flatten() {
        if !n.tags.iter().any(|x| Some(x.as_str()) == t.as_str()) {
            return false;
        }
    }
    let _ = d;
    for c in want["contains"].as_array().into_iter().flatten() {
        let c = c.as_str().unwrap_or("");
        if !(n.label.contains(c)
            || n.fields
                .iter()
                .any(|(k, v)| v.contains(c) || format!("{k}: {v}").contains(c)))
        {
            return false;
        }
    }
    true
}

/// Every string of a JSON tree.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(x) => out.push(x.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.push(k.clone());
            strings(x, out);
        }),
        _ => {}
    }
}

fn without_path(mut v: Value, path: &str) -> Value {
    let mut cur = &mut v;
    let parts: Vec<&str> = path.split('.').collect();
    for p in &parts[..parts.len() - 1] {
        match cur.get_mut(*p) {
            Some(x) => cur = x,
            None => return v,
        }
    }
    if let Some(o) = cur.as_object_mut() {
        o.remove(parts[parts.len() - 1]);
    }
    v
}

/// Fills what the hand-written entries leave out (the files are trimmed to what lineage reads).
fn complete(mut e: Value) -> Value {
    fn set_default(o: &mut Value, k: &str, v: Value) {
        if o.get(k).is_none() {
            o[k] = v;
        }
    }
    if e["kind"] == "verdict" {
        let c = &mut e["claim"];
        set_default(c, "hedged", json!(false));
        set_default(c, "extracted_by", json!("rules@0.1.0"));
        set_default(c, "state", json!("UNWITNESSED"));
        set_default(c, "object", json!({}));
        for k in ["turn", "agent_id", "transcript_sha256"] {
            set_default(&mut c["source"], k, Value::Null);
        }
        if e.get("probe").is_some() {
            let p = &mut e["probe"];
            set_default(p, "version", json!("withsay 0.1.0"));
            set_default(p, "duration_ms", json!(1));
            set_default(p, "inputs", json!({}));
            set_default(p, "observed", json!({}));
        }
    }
    e
}

/// Builds the ledger of a case. `@N` in `erratum.receipt` is the hash of entry N; an entry that
/// is `{"unreadable": text}`, or a verdict of a claim type this binary does not know, is a log
/// line that does not decode (as an older binary would see it).
fn ledger_of(c: &Value) -> Result<Led, String> {
    let mut l = Led::new();
    for e in c["entries"].as_array().ok_or("entries is an array")? {
        if let Some(junk) = e.as_str().or_else(|| e["unreadable"].as_str()) {
            l.push_unreadable(junk.as_bytes());
            continue;
        }
        let mut e = complete(e.clone());
        if let Some(r) = e["erratum"]["receipt"]
            .as_str()
            .and_then(|r| r.strip_prefix('@'))
        {
            let n: usize = r
                .parse()
                .map_err(|_| format!("bad receipt reference @{r}"))?;
            let h = l
                .entries
                .get(n)
                .ok_or(format!("@{n} names a later entry"))?
                .hash
                .clone();
            e["erratum"]["receipt"] = json!(h);
        }
        if let Some(r) = e["probe"]["inputs"]["delivery"]["sighting"]
            .as_str()
            .and_then(|r| r.strip_prefix('@'))
        {
            let n: usize = r
                .parse()
                .map_err(|_| format!("bad receipt reference @{r}"))?;
            let h = l
                .entries
                .get(n)
                .ok_or(format!("@{n} names a later entry"))?
                .hash
                .clone();
            e["probe"]["inputs"]["delivery"]["sighting"] = json!(h);
        }
        let raw = e.to_string();
        if let Err(err) = l.try_push(e) {
            if err.to_string().contains("unknown variant") {
                l.push_unreadable(raw.as_bytes());
            } else {
                return Err(format!("entry {}: {err}", l.entries.len()));
            }
        }
    }
    Ok(l)
}

fn build_case(c: &Value) -> Result<Result<Doc, LineageError>, String> {
    let l = ledger_of(c)?;
    let lc = local(c.get("local"));
    let o = options(c.get("options").unwrap_or(&Value::Null));
    let v = verified(c.get("verified"));
    let arg = c.get("subject").and_then(Value::as_str);
    Ok(resolve(&l.entries, lc.as_ref(), arg, &o)
        .and_then(|sub| build(&l.entries, lc.as_ref(), &v, &sub, &o)))
}

fn case_named<'a>(cases: &'a [Value], id: &str) -> Option<&'a Value> {
    cases.iter().find(|c| s(c, "id") == id)
}

/// Runs one case; `Err` is the first thing that is wrong, naming the case.
fn run_case(c: &Value) -> Result<(), String> {
    run_case_in(c, &[])
}

fn run_case_in(c: &Value, all: &[Value]) -> Result<(), String> {
    let id = s(c, "id");
    let ex = &c["expect"];
    let built = build_case(c).map_err(|e| format!("{id}: {e}"))?;
    match ex.get("error") {
        Some(Value::String(want)) => {
            let got = match &built {
                Err(LineageError::NotFound(_)) => "not_found",
                Err(LineageError::Ambiguous(_)) => "ambiguous",
                Err(LineageError::OverCap { .. }) => "over_cap",
                Err(LineageError::Io(_)) => "io",
                Ok(_) => "none",
            };
            return if got == want {
                Ok(())
            } else {
                Err(format!("{id}: expected error {want}, got {got}"))
            };
        }
        Some(want) => {
            let e = built.err().ok_or(format!(
                "{id}: expected a refusal (exit 64), the build succeeded"
            ))?;
            if matches!(e, LineageError::Io(_)) {
                return Err(format!("{id}: expected a usage refusal, got {e}"));
            }
            let msg = e.to_string();
            for t in want["contains"].as_array().into_iter().flatten() {
                let t = t.as_str().unwrap_or("");
                if !msg.contains(t) {
                    return Err(format!("{id}: the refusal {msg:?} lacks {t:?}"));
                }
            }
            if let Some(cands) = want["candidates"].as_array() {
                let got: Vec<String> = match &e {
                    LineageError::Ambiguous(c) => c.clone(),
                    _ => vec![],
                };
                let norm = |x: &str| x.trim_start_matches("claim:").to_string();
                let (a, b): (BTreeSet<_>, BTreeSet<_>) = (
                    cands.iter().filter_map(Value::as_str).map(norm).collect(),
                    got.iter().map(|x| norm(x)).collect(),
                );
                if a != b {
                    return Err(format!("{id}: candidates {b:?}, expected {a:?}"));
                }
                if cands.is_empty() && !matches!(e, LineageError::NotFound(_)) {
                    return Err(format!("{id}: expected not found, got {e}"));
                }
            }
            return Ok(());
        }
        None => {}
    }
    let d = built.map_err(|e| format!("{id}: build failed: {e}"))?;
    // The kill rule: standing and evidence.
    for n in d.nodes.iter().filter(|n| n.standing == Standing::Recorded) {
        let signed = n.evidence.iter().any(|k| {
            d.evidence
                .iter()
                .any(|e| e.n == *k && e.class == Class::Signed)
        });
        if !signed {
            return Err(format!(
                "{id}: node {} is recorded with no signed evidence",
                n.id
            ));
        }
    }
    let ids: BTreeSet<&str> = d.nodes.iter().map(|n| n.id.as_str()).collect();
    if let Some(e) = d
        .edges
        .iter()
        .find(|e| !ids.contains(e.from.as_str()) || !ids.contains(e.to.as_str()))
    {
        return Err(format!(
            "{id}: edge {} -> {} ends outside the nodes",
            e.from, e.to
        ));
    }
    if let Some(want) = ex.get("status").and_then(Value::as_str)
        && d.status.as_str() != want
    {
        return Err(format!(
            "{id}: status {} but expected {want}",
            d.status.as_str()
        ));
    }
    if let Some(want) = ex.get("statement").and_then(Value::as_str)
        && d.statement != want
    {
        return Err(format!(
            "{id}: statement {:?} but expected {want:?}",
            d.statement
        ));
    }
    let mut named: BTreeSet<&str> = BTreeSet::new();
    for n in ex["nodes"].as_array().into_iter().flatten() {
        let hits = resolve_key(&d, s(n, "kind"), s(n, "key"));
        if !hits.iter().any(|x| node_matches(x, n, &d)) {
            let have: Vec<String> = hits
                .iter()
                .map(|x| format!("{} {}", x.id, x.standing.as_str()))
                .collect();
            return Err(format!("{id}: missing node {n} (found {have:?})"));
        }
        named.extend(hits.iter().map(|x| x.id.as_str()));
    }
    let mut named_edges: BTreeSet<&str> = BTreeSet::new();
    for e in ex["edges"].as_array().into_iter().flatten() {
        let hits = edges_between(&d, e);
        let hit = hits
            .iter()
            .any(|x| s(e, "basis").is_empty() || x.basis.as_str() == s(e, "basis"));
        if !hit {
            return Err(format!("{id}: missing edge {e} (between: {})", hits.len()));
        }
        named_edges.extend(hits.iter().map(|x| x.id.as_str()));
    }
    for a in ex["absent"].as_array().into_iter().flatten() {
        if !resolve_key(&d, s(a, "kind"), s(a, "key")).is_empty() {
            return Err(format!("{id}: node {a} must be absent"));
        }
    }
    for a in ex["absent_edges"].as_array().into_iter().flatten() {
        if !edges_between(&d, a).is_empty() {
            return Err(format!("{id}: edge {a} must be absent"));
        }
    }
    if ex["exact"].as_bool() == Some(true) {
        let all_nodes: BTreeSet<&str> = ids.clone();
        let all_edges: BTreeSet<&str> = d.edges.iter().map(|e| e.id.as_str()).collect();
        if named != all_nodes || named_edges != all_edges {
            return Err(format!(
                "{id}: exact: nodes not listed {:?}, edges not listed {:?}",
                all_nodes.difference(&named).collect::<Vec<_>>(),
                all_edges.difference(&named_edges).collect::<Vec<_>>()
            ));
        }
    }
    if let Some(m) = ex["counts"].as_object() {
        for (k, want) in m {
            let got = d.nodes.iter().filter(|n| n.kind.as_str() == k).count() as u64;
            if Some(got) != want.as_u64() {
                return Err(format!("{id}: {got} {k} nodes, expected {want}"));
            }
        }
    }
    if let Some(f) = ex.get("folded").filter(|f| f.is_object()) {
        let (n, e) = (f["nodes"].as_u64(), f["evidence"].as_u64());
        if n.is_some_and(|n| n != u64::from(d.folded.nodes))
            || e.is_some_and(|e| e != u64::from(d.folded.evidence))
        {
            return Err(format!("{id}: folded {:?} but expected {f}", d.folded));
        }
    }
    if let Some(keys) = ex["order"].as_array() {
        let mut last = None;
        for k in keys.iter().filter_map(Value::as_str) {
            let kind = kind_of_key(k).unwrap_or("");
            let pos = resolve_key(&d, kind, k)
                .first()
                .and_then(|n| d.nodes.iter().position(|x| x.id == n.id))
                .ok_or(format!("{id}: order names {k}, which is not a node"))?;
            if last.is_some_and(|l| l >= pos) {
                return Err(format!("{id}: {k} is out of order"));
            }
            last = Some(pos);
        }
    }
    for want in ex["evidence"].as_array().into_iter().flatten() {
        let hit = d.evidence.iter().any(|e| {
            want.get("index")
                .and_then(Value::as_u64)
                .is_none_or(|i| e.index == Some(i))
                && want
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_none_or(|k| e.kind == k && (e.index.is_none() || e.kind != "occurrence"))
                && want
                    .get("chain")
                    .and_then(Value::as_str)
                    .is_none_or(|k| e.chain.as_str() == k)
                && want
                    .get("time_basis")
                    .and_then(Value::as_str)
                    .is_none_or(|k| e.time_basis.as_str() == k)
                && want
                    .get("time")
                    .is_none_or(|t| t.as_str() == e.time.as_deref())
        });
        if !hit {
            return Err(format!(
                "{id}: no evidence row matches {want}; rows: {:?}",
                d.evidence
                    .iter()
                    .map(|e| (
                        e.index,
                        e.kind.as_str(),
                        e.chain.as_str(),
                        e.time_basis.as_str()
                    ))
                    .collect::<Vec<_>>()
            ));
        }
    }
    if let Some(v) = ex["ledger"]["verify"].as_str()
        && d.ledger.verify.as_str() != v
    {
        return Err(format!("{id}: ledger.verify {}", d.ledger.verify.as_str()));
    }
    if let Some(code) = ex["exit"].as_u64() {
        // The exit code the document implies: 4 when verification failed, else 0.
        let got = if d.ledger.verify == VerifyState::Failed {
            4
        } else {
            0
        };
        if got != code {
            return Err(format!(
                "{id}: the document implies exit {got}, expected {code}"
            ));
        }
    }
    if let Some(rows) = ex["subjects"].as_array() {
        let got: Vec<(String, String, String)> = d
            .subjects
            .iter()
            .map(|r| {
                (
                    r.kind.as_str().into(),
                    r.id.clone(),
                    r.status.as_str().into(),
                )
            })
            .collect();
        let want: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| {
                (
                    s(r, "kind").into(),
                    s(r, "id").into(),
                    s(r, "status").into(),
                )
            })
            .collect();
        if got != want {
            return Err(format!("{id}: subjects {got:?}, expected {want:?}"));
        }
    }
    let json = serde_json::to_value(&d).unwrap();
    let mut all_strings = Vec::new();
    strings(&json, &mut all_strings);
    let text = serde_json::to_string(&d).unwrap();
    if let Some(words) = ex["forbid_text"].as_array() {
        let mut shown = vec![d.statement.clone()];
        shown.extend(d.nodes.iter().map(|n| n.label.clone()));
        shown.extend(d.story.iter().map(|x| x.text.clone()));
        for w in words.iter().filter_map(Value::as_str) {
            if let Some(t) = shown
                .iter()
                .find(|t| t.to_lowercase().contains(&w.to_lowercase()))
            {
                return Err(format!("{id}: {w:?} occurs in {t:?}"));
            }
        }
    }
    for ch in ex["forbid_chars"].as_array().into_iter().flatten() {
        let ch = ch.as_str().unwrap_or("");
        if let Some(t) = all_strings.iter().find(|t| t.contains(ch)) {
            return Err(format!("{id}: {ch:?} occurs in {t:?}"));
        }
    }
    for sub in ex["forbid_substrings"].as_array().into_iter().flatten() {
        let sub = sub.as_str().unwrap_or("");
        if text.contains(sub) {
            return Err(format!("{id}: the document holds {sub:?}"));
        }
    }
    for want in ex["story_contains"].as_array().into_iter().flatten() {
        let want = want.as_str().unwrap_or("");
        // The design's sentences start with a capital; the corpus quotes them from the middle.
        if !d
            .story
            .iter()
            .any(|x| x.text.to_lowercase().contains(&want.to_lowercase()))
        {
            return Err(format!("{id}: no story sentence holds {want:?}"));
        }
    }
    if let Some(m) = ex["max_label"].as_u64()
        && let Some(n) = d.nodes.iter().find(|n| n.label.chars().count() as u64 > m)
    {
        return Err(format!("{id}: label of {} is over {m} characters", n.id));
    }
    if let Some(by) = ex.get("redacted_by").and_then(Value::as_str)
        && d.input.redacted_by.map(RedactedBy::as_str) != Some(by)
    {
        return Err(format!("{id}: redacted_by {:?}", d.input.redacted_by));
    }
    if ex["query_absent"].as_bool() == Some(true) && d.subject.query.is_some() {
        return Err(format!("{id}: subject.query is present"));
    }
    let other = |name: &str| -> Result<Doc, String> {
        let oc = case_named(all, name).ok_or(format!("{id}: no case {name}"))?;
        build_case(oc)?.map_err(|e| format!("{id}: {name} did not build: {e}"))
    };
    if let Some(name) = ex["same_shape_as"].as_str() {
        let o = other(name)?;
        let shape = |d: &Doc| {
            let mut n: Vec<_> = d
                .nodes
                .iter()
                .map(|n| (n.kind.as_str(), n.standing.as_str()))
                .collect();
            let mut e: Vec<_> = d.edges.iter().map(|e| e.kind.as_str()).collect();
            n.sort();
            e.sort();
            (n, e)
        };
        if shape(&d) != shape(&o) {
            return Err(format!("{id}: not the same shape as {name}"));
        }
    }
    if let Some(name) = ex["same_doc_as"].as_str() {
        let mut a = serde_json::to_value(&d).unwrap();
        let mut b = serde_json::to_value(other(name)?).unwrap();
        for p in ex["same_doc_except"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            a = without_path(a, p);
            b = without_path(b, p);
        }
        if a != b {
            return Err(format!("{id}: not the same document as {name}"));
        }
    }
    Ok(())
}

#[test]
fn every_corpus_case_holds() {
    let Some(mut cases) = load() else {
        eprintln!("spec/lineage/cases.json is absent; the corpus runner has nothing to run");
        return;
    };
    cases.extend(load_withheld());
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|c| run_case_in(c, &cases).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases fail:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

/// The withholding vocabulary is covered by `spec/lineage/withheld/*.json` (the other corpus predates it).
#[test]
fn withheld_corpus_is_populated() {
    let cases = load_withheld();
    assert!(
        cases.len() >= 12,
        "{} withheld cases, need at least 12",
        cases.len()
    );
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for c in &cases {
        let ex = &c["expect"];
        seen.insert(format!("status:{}", s(ex, "status")));
        for n in ex["nodes"].as_array().into_iter().flatten() {
            seen.insert(format!("node:{}", s(n, "kind")));
        }
        for e in ex["edges"].as_array().into_iter().flatten() {
            seen.insert(format!("edge:{}:{}", s(e, "kind"), s(e, "basis")));
        }
    }
    for want in [
        "status:found_again",
        "status:unverifiable",
        "status:released",
        "status:restored_partly",
        "status:restored",
        "status:withheld_partly",
        "status:withheld",
        "status:declared",
        "node:withholding",
        "node:channel",
        "node:sighting",
        "node:act",
        "node:check",
        "node:gap",
        "edge:found_at:inputs.withholding.id",
        "edge:found_in:inputs.withholding.id",
        "edge:acted:inputs.channel.kind+inputs.channel.name",
        "edge:acted:inputs.withholding.id",
        "edge:checked_on:inputs.withdrawal.ref",
        "edge:declares:inputs.withholding.subject.sha256",
    ] {
        assert!(
            seen.contains(want),
            "the withheld corpus has no case for {want}"
        );
    }
}

/// The red-team tags of design §14.2, read from the design when it is present.
fn red_team_tags() -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/lineage.md");
    let Ok(t) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    let body = t
        .split("### 14.2")
        .nth(1)
        .and_then(|b| b.split("### 14.3").next())
        .unwrap_or("");
    body.lines()
        .filter_map(|l| {
            let (n, rest) = l.split_once(". [")?;
            n.chars()
                .all(|c| c.is_ascii_digit())
                .then(|| rest.split(']').next().unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn corpus_is_populated() {
    let cases =
        load().expect("spec/lineage/cases.json is missing: the conformance package has not merged");
    assert!(cases.len() >= 40, "{} cases, need at least 40", cases.len());
    let mut kinds = BTreeSet::new();
    let (mut edge_kinds, mut standings, mut statuses, mut tags) = (
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        Vec::new(),
    );
    for c in &cases {
        for n in c["expect"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(c["expect"]["absent"].as_array().into_iter().flatten())
        {
            kinds.insert(s(n, "kind").to_string());
            if n.get("standing").is_some() {
                standings.insert(s(n, "standing").to_string());
            }
        }
        for e in c["expect"]["edges"].as_array().into_iter().flatten() {
            edge_kinds.insert(s(e, "kind").to_string());
        }
        statuses.insert(s(&c["expect"], "status").to_string());
        for t in c["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            tags.push(t.to_string());
        }
    }
    let missing = |want: Vec<&str>, have: &BTreeSet<String>| -> Vec<String> {
        want.into_iter()
            .filter(|w| !have.contains(*w))
            .map(str::to_string)
            .collect()
    };
    let node_kinds = [
        "session",
        "claim",
        "source",
        "declaration",
        "use",
        "occurrence",
        "route",
        "verdict",
        "erratum",
        "act",
        "check",
        "location",
        "gap",
        "summary",
        "aggregate",
        "boundary",
    ];
    let edge = [
        "made_in",
        "judged",
        "corrected_by",
        "acted",
        "struck_at",
        "found_at",
        "copied_from",
        "same_place",
        "seen_again",
        "checked_against",
        "uses_claim",
        "declares",
        "checked_on",
        "control_for",
        "declared_untested",
        "gap",
        "folds",
    ];
    let st = [
        "recorded",
        "declared",
        "local",
        "derived",
        "not_observed",
        "undecided",
        "not_tested",
        "not_recorded",
        "not_shown",
    ];
    let status = [
        "struck",
        "erratum_active",
        "correction_taken_back",
        "strike_undone",
        "contradicted",
        "no_contradiction",
        "found",
        "not_observed",
        "incomplete",
        "no_check",
        "listed",
        "overview",
    ];
    assert_eq!(
        missing(node_kinds.to_vec(), &kinds),
        Vec::<String>::new(),
        "node kinds without a case"
    );
    assert_eq!(
        missing(edge.to_vec(), &edge_kinds),
        Vec::<String>::new(),
        "edge kinds without a case"
    );
    assert_eq!(
        missing(st.to_vec(), &standings),
        Vec::<String>::new(),
        "standings without a case"
    );
    assert_eq!(
        missing(status.to_vec(), &statuses),
        Vec::<String>::new(),
        "statuses without a case"
    );
    let red = red_team_tags();
    assert!(
        red.len() >= 20 || red.is_empty(),
        "red-team list read wrongly: {red:?}"
    );
    for t in red {
        assert!(
            tags.iter().filter(|x| **x == t).count() >= 2,
            "red-team tag [{t}] has fewer than two cases"
        );
    }
}

fn sample_case(expect: Value) -> Value {
    let l = claim_ledger();
    let entries: Vec<Value> = l
        .entries
        .iter()
        .map(|e| serde_json::to_value(&e.statement.as_ref().unwrap().predicate).unwrap())
        .collect();
    json!({"id": "sample", "why": "runner self-test", "tags": [], "entries": entries, "local": null,
           "verified": null, "subject": CLAIM_A, "options": {}, "expect": expect})
}

#[test]
fn the_runner_accepts_a_true_expectation_and_rejects_false_ones() {
    let gap = format!("gap:block_not_recorded:claim:{CLAIM_A}");
    let ok = sample_case(json!({"status": "correction_taken_back",
        "nodes": [{"kind": "gap", "standing": "not_recorded", "key": gap},
                  {"kind": "verdict", "standing": "recorded", "key": "verdict:0"}],
        "edges": [{"kind": "corrected_by", "from": "verdict:0", "to": "erratum:E-0001", "basis": "erratum.receipt"}],
        "absent": [{"kind": "occurrence", "key": "*"}], "folded": {"nodes": 0, "evidence": 0}}));
    assert_eq!(run_case(&ok), Ok(()));
    for (bad, what) in [
        (json!({"status": "struck"}), "status"),
        (
            json!({"nodes": [{"kind": "gap", "standing": "recorded", "key": gap}]}),
            "standing",
        ),
        (
            json!({"nodes": [{"kind": "boundary", "standing": "not_shown", "key": "boundary:since"}]}),
            "missing node",
        ),
        (
            json!({"edges": [{"kind": "judged", "from": "claim:*", "to": "verdict:0", "basis": "claim.id"}, {"kind": "folds", "from": "agg:*", "to": "*"}]}),
            "missing edge",
        ),
        (
            json!({"absent": [{"kind": "verdict", "key": "verdict:0"}]}),
            "absent",
        ),
        (json!({"folded": {"nodes": 9, "evidence": 0}}), "folded"),
        (json!({"error": "not_found"}), "error"),
    ] {
        assert!(run_case(&sample_case(bad)).is_err(), "{what} should fail");
    }
    let mut missing = sample_case(json!({"error": "not_found"}));
    missing["subject"] = json!("01JF3Z");
    assert_eq!(run_case(&missing), Ok(()));
}

/// `LINEAGE_CASE=<id> cargo test -p withsay-lineage --test corpus dump_case -- --ignored --nocapture`
/// prints the nodes, edges and story a case builds, for reading a failure.
#[test]
#[ignore = "a reading aid, run by hand"]
fn dump_case() {
    let id = std::env::var("LINEAGE_CASE").expect("set LINEAGE_CASE");
    let mut cases = load().unwrap();
    cases.extend(load_withheld());
    let c = case_named(&cases, &id).expect("no such case");
    let d = build_case(c).unwrap().expect("the case builds");
    println!("status {} | {}", d.status.as_str(), d.statement);
    for n in &d.nodes {
        println!(
            "N {} [{}] {} | {} | {:?} | {:?} | ev {:?}",
            n.id,
            n.stage.as_str(),
            n.standing.as_str(),
            n.label,
            n.tags,
            n.fields,
            n.evidence
        );
    }
    for e in &d.edges {
        println!(
            "E {} {} -> {} ({})",
            e.kind.as_str(),
            e.from,
            e.to,
            e.basis.as_str()
        );
    }
    for e in &d.evidence {
        println!("V {e:?}");
    }
    for x in &d.story {
        println!("S {}", x.text);
    }
    println!("folded {:?}", d.folded);
}

/// `LINEAGE_CASE=<id> cargo test -p withsay-lineage --test corpus dump_doc_json -- --ignored --nocapture`
/// prints the document of a case as the `--format json` bytes, to write a fixture.
#[test]
#[ignore = "a fixture writer, run by hand"]
fn dump_doc_json() {
    let id = std::env::var("LINEAGE_CASE").expect("set LINEAGE_CASE");
    let mut cases = load().unwrap();
    cases.extend(load_withheld());
    let c = case_named(&cases, &id).expect("no such case");
    let d = build_case(c).unwrap().expect("the case builds");
    print!("{}", to_json(&d));
}

/// What `withsay lineage --bundle` keeps is the receipts the document cites; `--check-bundle` builds the document
/// again from those alone and must get the same drawing. Every case whose document cites receipts is checked so.
#[test]
fn a_document_rebuilds_from_the_receipts_it_cites() {
    let Some(mut cases) = load() else { return };
    cases.extend(load_withheld());
    let mut bad = Vec::new();
    for c in &cases {
        // A bundle has one subject and every receipt of it; a window or a node cap folds what the rebuild cannot see.
        let opt = c.get("options").unwrap_or(&Value::Null);
        if c["subject"].is_null() || !opt["since"].is_null() || s(c, "id").starts_with("cap-") {
            continue;
        }
        let Ok(l) = ledger_of(c) else { continue };
        let lc = local(c.get("local"));
        let mut o = options(opt);
        o.redact = None;
        let v = verified(c.get("verified"));
        let arg = c.get("subject").and_then(Value::as_str);
        let Ok(sub) = resolve(&l.entries, lc.as_ref(), arg, &o) else {
            continue;
        };
        let Ok(d) = build(&l.entries, lc.as_ref(), &v, &sub, &o) else {
            continue;
        };
        let cited: std::collections::BTreeSet<&str> = d
            .evidence
            .iter()
            .filter_map(|e| e.receipt.as_deref())
            .collect();
        let kept: Vec<Entry> = l
            .entries
            .iter()
            .filter(|e| cited.contains(e.hash.as_str()))
            .map(|e| Entry {
                index: e.index,
                hash: e.hash.clone(),
                line: e.line.clone(),
                statement: e.statement.clone(),
            })
            .collect();
        let Ok(r) = build(&kept, lc.as_ref(), &v, &d.subject, &o) else {
            bad.push(format!("{}: the rebuild failed", s(c, "id")));
            continue;
        };
        let pick = |d: &Doc| {
            let mut j = serde_json::to_value(d).unwrap();
            for n in j["nodes"].as_array_mut().unwrap() {
                if let Some(f) = n["fields"].as_array_mut() {
                    f.retain(|kv| kv[0] != OTHER_VERSIONS_FIELD);
                }
            }
            json!([
                j["subject"],
                j["status"],
                j["statement"],
                j["nodes"],
                j["edges"],
                j["story"]
            ])
        };
        if pick(&d) != pick(&r) {
            let (a, b) = (pick(&d), pick(&r));
            let what = ["subject", "status", "statement", "nodes", "edges", "story"]
                .iter()
                .enumerate()
                .find(|(i, _)| a[*i] != b[*i])
                .map(|(_, k)| *k)
                .unwrap_or("?");
            bad.push(format!("{}: {what} differs", s(c, "id")));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
