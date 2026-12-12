# Withsay frameworks addendum (v0.4 "library mode")
Addendum to `docs/design/contract.md`. Source: `docs/source/expansion-report.md` (the report). Authority order: `docs/source/tsd.md` > `contract.md` > this file, **except** for the supersessions listed below, which the maintainer approved on 2026-12-10. Everything in `contract.md` not named here still holds (D1–D24, the review amendments D25–D29 in its §12, §1.2 safety, the dependency rules). If something here is impossible, implement your side as written and report it; do not improvise across a seam.

Verified framework facts live in `docs/design/framework-apis/{claude-agent-sdk,langchain,openai-agents,google-adk,mcp}.md` (the notes). **The notes outrank the report and this file on framework and protocol facts** (signatures, wire shapes, ordering, versions). **This file outranks the notes on what withsay does:** where a note's skeleton differs from this design (piping hooks to the CLI, keeping the trace in the user's context object, rebuilding the trace from messages, `withsay:`-prefixed state keys, per-call MCP "receipts"), follow this file. In this file ✔ means "verified in the notes on 2026-12-10" and **(u)** means "unverified: the implementing agent must check it against the installed package, record the version, and pin a tested range" (§8.1).

Supersessions:
- TSD "There is no daemon before v1.0" → `withsay serve` exists from v0.4 (F1). The one-shot hook path is unchanged.
- TSD "v0.4 = MCP proxy + OpenTelemetry events" and "`tokio` appears only in `withsay-mcp`", TSD stack row `rmcp` → v0.4 is this addendum; `withsay-mcp` is std-only, no tokio, no rmcp (F16). OTel moves out (F17), and comes back in v0.5 as §14.
- `contract.md` "v0.4+ is out of scope; `withsay-mcp` stays an empty crate" and §1.1 "core is frozen" → core is reopened once for agent K (§3); `withsay-mcp` is owned by agent M.

## 1. Decisions

| # | Decision | Why |
| --- | --- | --- |
| F1 | **Architecture: `withsay serve` daemon + thin pure-language clients.** One daemon per ledger root; one binary, one ledger, one key. | Report option (a). |
| F2 | **`serve` lives inside `withsay-cli`** (`serve.rs`, `engine.rs`), not a new crate. | D1 put the pipeline in the CLI; the strike/trace/errata handlers in `cmd.rs` are reused, not copied. |
| F3 | **Transport: newline-delimited JSON over a Unix socket** (`<root>/.withsay/run/serve.sock`); on Windows, or with `--tcp`, localhost TCP with a token. std threads only (D16). No HTTP. | Smallest thing a stdlib Python/Node client can speak. |
| F4 | **Auth:** run dir mode 0700 created before bind, socket 0600; TCP requires a 32-byte random token from `serve.json` (0600) in every request. | Closes the bind/chmod race without libc. |
| F5 | **Seven ops:** `witness`, `errata`, `strike`, `unstrike`, `trace`, `health`, plus `reasserts` (needed for write-back refusal; the matcher is Rust-only). Protocol version 1. | Report shim API + one. |
| F6 | **Concurrency:** thread per connection (max 64); every ledger access holds one in-process mutex **and** the existing `fs4` lock, so the daemon, CLI hooks and `withsay mcp` can all write the same ledger. One checkpoint per recording request (D7). | Reuses the single-writer design; no new ledger API. |
| F7 | **Tier 0 = `crates/withsay-tier0`**, pure, deterministic, no I/O, no credentials, no model. It checks structured claims against a normalised tool trace. | Report §3. |
| F8 | **Tier 0 verdict mapping.** Receipt `probe.kind = "trace.consistency"`, `Observed::Trace`. A trace-consistent claim is `VERIFIED` **at tier 0**: every surface must say "consistent with the run's own tool calls", never "observed in the world". | An erratum must be withdrawable after the agent fixes the work; that needs a positive verdict. **Flagged risk:** cause (ii) of the report (tool says success, world unchanged) passes tier 0. |
| F9 | **Zero false CONTRADICTED outranks recall.** Narrowings of the brief's rule wording: (a) "no matching write call" contradicts only when the trace has no write-capable call at all, or the claim names a tool that was never called; a write call that merely lacks the claimed id is `UNVERIFIABLE`. (b) "empty result" contradicts read claims only; an empty result from a write is neutral (204-style tools). (c) Absence rules need `coverage: "full"`. (d) Unknown verbs and unknown-effect tools never contradict. (e) A failed matching call does not contradict when a later successful write-capable call could have done the work. (f) "read N sources" contradicts only when every counted result is bounded (JSON, or a short scalar). **Residual risk:** an agent that lists work done only in its reply under a write verb (`created a plan`) with no tool call is contradicted; the tool description forbids listing such work. | D23 and D25–D29: wrongful contradiction is the worst failure; when in doubt, UNVERIFIABLE. |
| F10 | **Structured claims are the default.** Tool `report_completion(claims=[{verb, object, id, count?, tool?, text?}])`. The daemon finds the call in the trace itself; adapters only register the tool. | No LLM extraction; adapters stay thin. |
| F11 | **Free text is a fallback.** `withsay-extract` runs on the final text only when no structured claim exists (or tier 1 is requested). At tier 0 a text claim can only be decided by a strong match; otherwise `UNVERIFIABLE` (`uncovered`). | Brief. |
| F12 | **Tiers.** `tiers:[0]` is the default. `tiers:[0,1]` also runs the existing fast world probes (pipeline `HookSync`) on text claims when the root is a git repo; a claim covered by a tier-1 probe is never decided by tier 0. A tier-0 `VERIFIED` withdraws only errata whose cited receipt has `probe.kind = "trace.consistency"`. | A trace must not overrule the world. |
| F13 | **Claim identity** for structured claims is `(type, sha256(normalise("<verb stem> <count> <object> <id>")))`, so "refund"/"refunded" re-claims hit the same erratum. | Repeat detection and withdrawal key on `text_sha256`. |
| F14 | **Send-back is the adapter's loop, bounded by `max_retries` (default 2).** `instruction` is non-null whenever a blocking verdict exists; on exhaustion the default is `allow` (answer released, erratum stays active and is re-injected), optional `raise`. Daemon unreachable → fail open with one warning; `strict=True` raises. | Hook parity (§10.3: every error → Allow). |
| F15 | **Errata scope defaults to the session** in framework adapters (`errata_scope="session"`); `"all"` is opt-in. | A multi-tenant agent must not leak one user's struck claim into another's prompt. |
| F16 | **MCP proxy is in scope:** `crates/withsay-mcp` + `withsay mcp -- <server cmd>`, stdio only, std-only, spec 2026-07-28 with legacy pass-through. It is byte-transparent except for one injected tool (`report_completion`), which it answers itself by running the same engine as `serve`. Streamable HTTP: later. | Receipts are about claims (no new predicate kind, no signed-format change); a tool call alone is not a claim. |
| F17 | **OTel ingest/emission: out of scope in v0.4. Superseded by §14 (F24–F29), v0.5.** | Audit-only (cannot gate); GenAI semconv broke at v0.1.0 (2026-11-21) and is still Development. Both reasons still shape §14: ingest cannot contradict by default, and the mapping is pinned. |
| F18 | **Memory connectors (Graphiti, pgvector, Deep Agents backend strike, LangGraph Store): out of scope.** `strike` acts on the files `withsay-trace` already finds under the root. **Mem0 is superseded by §14 (F30–F33), v0.5:** a client-side connector; the `strike` op itself is unchanged. **Graphiti, LangGraph Store and pgvector are superseded by §15 (F34–F41), v0.6**, on the same terms; the Deep Agents backend strike stays out. | Per-store maintenance cost; report stage 5. |
| F19 | **Do not build:** LLM-gateway plugins, PyO3/napi bindings, hosted credentials, A2A witness, LLM claim extraction, Stripe/Zendesk probes. | Report. |
| F20 | **Clients:** `clients/python` (package `withsay`, stdlib-only core, adapters as extras with lazy imports) and `clients/typescript` (package `withsay`, zero runtime dependencies, adapters as subpath exports with optional peers). Nothing is published; the names are unreserved (**flagged**). | Brief. |
| F21 | **Adapter order and surface:** Claude Agent SDK (Py+TS) → LangChain 1.x middleware (Py+JS) → OpenAI Agents SDK (Py+JS) → Google ADK (Py). **Flagged, from the notes:** the LangChain middleware covers `create_agent` and Deep Agents graphs only, not hand-built LangGraph `StateGraph`s (§8.3); ADK uses the deprecated `LoopAgent` as a bridge (§8.5). | Report order. |
| F22 | **Acceptance:** 20 shared scenarios + 8 MCP scenarios under `spec/conformance/`, a synthetic corpus with the kill rule, p95 < 50 ms for the tier-0 reference request, and runnable `examples/` that CI executes against a real daemon. | Brief. |
| F23 | **Non-git roots:** `WITHSAY_ROOT` (global flag `--root`) names the ledger root; `withsay init --harness none` installs no hooks. | Framework projects are not always git repositories. |

## 2. Ownership, order, workspace changes
### 2.1 Ownership

| Agent | Owns (may create/edit) | Phase |
| --- | --- | --- |
| K | `crates/withsay-core/**`, `spec/schemas/**`, `spec/receipt-v0.1.md`; one-time licence in §3.5 | 0, alone |
| T | `crates/withsay-tier0/**`, `spec/conformance/**` except `spec/conformance/mcp/**` | 1 |
| S | `crates/withsay-cli/**`, `xtask/**` | 1 |
| M | `crates/withsay-mcp/**`, `spec/conformance/mcp/**` | 1 |
| P | `clients/python/**` except the files of L, O, G | 1 |
| J | `clients/typescript/**` except the files of L, O | 1 |
| L | `clients/python/src/withsay/langchain.py`, `clients/python/tests/langchain/**`, `clients/typescript/src/langchain.ts`, `clients/typescript/test/langchain/**` | 2 |
| O | `clients/python/src/withsay/openai_agents.py`, `clients/python/tests/openai_agents/**`, `clients/typescript/src/openai-agents.ts`, `clients/typescript/test/openai-agents/**` | 2 |
| G | `clients/python/src/withsay/adk.py`, `clients/python/tests/adk/**` | 2 |
| X | `examples/**` | 3 |
| W | `website/**` | 1 (snippets re-checked after 2) |
| orchestrator | root `Cargo.toml`, `Cargo.lock`, `.github/**`, `.gitignore`, `deny.toml`, `README.md`, `docs/**`; after phase 2, the version pins in `clients/python/pyproject.toml` and `clients/typescript/package.json` | — |

Rules: `contract.md` §1.1 rules and `docs/design/agent-brief.md` apply unchanged (own target dir, never edit root manifests, report missing dependencies). P and J declare **all** extras, subpath exports and peer dependencies up front (§7.1) so L, O, G never touch the manifests; adapter agents report their tested range and the orchestrator writes the pin.

### 2.2 Dependency order
```
phase 0   K  (core types; workspace must build and the 203 existing tests pass)
phase 1   T ─┐                     P, J  (clients; use an in-language stub server until S lands)
          S ─┼─ S compiles against T and M; all three code from §4, §5, §9
          M ─┘                     W
phase 2   L, O, G  (need P/J merged and spec/conformance from T); P and J finish test 28 for the
          Claude Agent SDK adapters here, once S's binary and T's fixtures exist
phase 3   X, then orchestrator: pins, CI jobs, full conformance run
```
### 2.3 Root changes (orchestrator)
- `Cargo.toml` `[workspace.dependencies]`: add `withsay-tier0 = { path = "crates/withsay-tier0" }` and `withsay-mcp = { path = "crates/withsay-mcp" }`. **No new external crate.** `members = ["crates/*", "xtask"]` already picks up the new crate. Bump `workspace.package.version` to `0.4.0` at release, not before.
- `.gitignore`: `.venv/`, `node_modules/`, `dist/`, `__pycache__/`, `*.egg-info/`.
- `.github/workflows/ci.yml`: jobs `clients-python` (3.10–3.13; ADK tests need ≥ 3.11), `clients-typescript` (Node 20, 22), `examples` (§10); each builds `withsay` first and exports `WITHSAY_BIN`.
- `contract.md`: one pointer line at the top (done). `crates/withsay-mcp/src/lib.rs` doc comment is M's.

Allowed dependencies (additions to the `contract.md` §1.1 table):

| Crate | Workspace crates | External |
| --- | --- | --- |
| tier0 | core | serde, serde_json, thiserror |
| mcp | none | serde_json |
| cli | + tier0, mcp | + getrandom (TCP token), fs4 is **not** needed |

### 2.4 Safety (adds to `contract.md` §1.2)
1. No agent runs `withsay init`, `withsay serve` or `withsay mcp` outside a tempdir with the full temp env of §1.2 rule 2, plus `WITHSAY_ROOT` inside it.
2. No test or example uses the network or an API key by default. Package installs go into a venv / `node_modules` under the agent's own directory or `target/`. Nothing is published to PyPI, npm or crates.io.
3. Claude Agent SDK code never calls `query()` or `connect()` in tests: that starts the bundled CLI, which reads `~/.claude` ✔.
4. Trace content is data: no receipt, reason or log line stores tool arguments or results; only tool names, counts, sequence numbers and an error excerpt of ≤ 80 characters.

## 3. `withsay-core` additions (agent K)
Additive only. No existing JSON changes; the v0.1 golden ledger and `spec/vectors/**` must verify unchanged.

### 3.1 Claim
```rust
pub enum ClaimType { /* existing 11 */ ActionWrite /* action.write */, ActionRead /* action.read */, ActionOther /* action.other */ }
// ClaimType::ALL becomes [ClaimType; 14]
pub struct ClaimObject { /* existing fields */
    pub verb: Option<String>,                              // as given, ≤ 64 chars
    #[serde(rename = "object")] pub noun: Option<String>,  // ≤ 128 chars
    pub id: Option<String>,                                // ≤ 128 chars
    pub count: Option<u64>,
    pub tool: Option<String>,                              // ≤ 128 chars
}   // all `#[serde(default, skip_serializing_if = "Option::is_none")]`
pub enum Harness { /* existing 4 */ ClaudeAgentSdk, Langchain, OpenaiAgents, Adk, Mcp, Sdk }
// serde / as_str: "claude-agent-sdk", "langchain", "openai-agents", "adk", "mcp", "sdk"
// display(): "claude agent sdk", "langchain", "openai agents", "adk", "mcp", "sdk"
```
`Source` for framework claims: `session` = thread/session id, `turn` = run id, `agent_id` = agent name, `transcript_sha256` = `trace_sha256` (§5.4).

### 3.2 Observation and verdict
```rust
#[derive(Copy, Eq)] #[serde(rename_all = "snake_case")]
pub enum TraceRule { NoCalls, ToolNotCalled, ReadOnly, AllFailed, EmptyResult, CountShort,   // → Contradicted
                     Matched, CountMet,                                                       // → Verified
                     Weak, Incomplete, Uncovered }                                            // → Unverifiable
impl TraceRule { pub fn verdict(&self) -> Verdict; pub fn as_str(&self) -> &'static str; }
pub enum Observed { /* existing */
    Trace { rule: TraceRule, coverage: String /* full|path|partial */, calls: u32, writes: u32, reads: u32, unknown: u32,
            matched: Vec<u32> /* seq, first 16 */, failed: u32, claimed: Option<u64>, counted: Option<u64>,
            tool: Option<String>, error: Option<String> /* ≤ 80 chars */ },
}
```
`decide`: `(_, Observed::Trace { rule, .. }) => rule.verdict()`, placed before the catch-all. `reason` (≤ 200 chars, tool text quoted):

| Rule | `reason` shape |
| --- | --- |
| no_calls | `no tool was called in this run` |
| tool_not_called | `send_email was never called` |
| read_only | `no write call in this run: 3 read calls, 0 writes` |
| all_failed | `refund_order returned an error: "payment API 503"` |
| empty_result | `get_order returned nothing` |
| count_short | `claimed 40, trace shows at most 12` |
| matched | `trace shows refund_order succeeded` |
| count_met | `trace shows 41 items read` |
| weak | `a write call exists but none matches this claim` |
| incomplete | `the tool trace is incomplete` |
| uncovered | `no trace rule covers this claim` |

### 3.3 Paths
`repo_root` resolution becomes: `$WITHSAY_ROOT` (must be an existing directory, else `PathError::NoRoot`) · nearest `.git` ancestor · None. No other change.

### 3.4 Spec
`spec/schemas/statement.schema.json`: extend the `type` and `harness` enums and the `object` properties; `spec/receipt-v0.1.md`: one section "tier-0 observations" restating §3.2. `PREDICATE_TYPE` stays `…/receipt/v0.1` (new enum values only).

### 3.5 One-time licence
New variants and fields break code outside core. K may make the **minimal compile fixes** in other crates (match arms, `..Default::default()` in struct literals, array lengths) so that `cargo build --workspace --all-targets` and all 203 existing tests pass, changes no behaviour, and lists every touched line in the final report. Known sites: `crates/withsay-cli/src/cmd.rs` `init` harness match (new arm: usage error `"<name> has no hooks to install"`); `ClaimObject { … }` literals in `crates/withsay-extract/src/lib.rs` (≈ lines 397–524); `ClaimType::ALL` in `crates/withsay-probe/src/custom.rs:27` (no edit expected, but it means an executable `withsay-probe-action.write` on PATH now registers as a custom probe — harmless, because structured claims never go to tier 1 this round, §5.4 step 4). Required tests: serde round-trip of each new variant; every `TraceRule` row of `decide`/`reason`; `WITHSAY_ROOT` resolution; golden ledger still verifies.

## 4. `withsay-tier0` (agent T)
### 4.1 Normalised trace (the wire format every adapter converts into)
```json
{"coverage":"full",
 "calls":[{"seq":0,"tool":"get_order","args":{"order_id":"A-17"},"result":{"id":"A-17","status":"paid"},
           "error":null,"effect":null,"pending":false,"truncated":false,"agent":null,"id":"call_1"}]}
```

| Field | Type | Rule |
| --- | --- | --- |
| `coverage` | `"full"` \| `"path"` \| `"partial"` | `full`: every tool call of this agent session since its first turn is present. `path`: every call ever made through this recorder is present, but the agent has other tool paths (MCP proxy). `partial`: calls may be missing. Default when absent: `partial`. |
| `seq` | integer | Order in which calls **started**; unique; need not be dense. Parallel calls are ordered by start, never by completion. |
| `tool` | string ≤ 128 | Name as the model called it. A leading `mcp__<server>__` is stripped for matching and classification. |
| `args` | any JSON | Parsed arguments (object). |
| `result` | any JSON | Tool output. A string that parses as a JSON object or array is treated as that value. `null` when unknown. |
| `error` | string \| null | Non-null when the tool raised, or the framework marked the result as an error. The adapter sets it; the text is the error message. |
| `effect` | `"read"` \| `"write"` \| null | Adapter-known effect (e.g. MCP `readOnlyHint`). Null = let the daemon classify. |
| `pending` | bool | Outcome unknown (MCP `input_required`, task, cancelled, lost). Default false. |
| `truncated` | bool | Adapter cut a string in `args`/`result`. Adapters cut every string longer than 4096 chars to 4096 and set this. |
| `agent`, `id` | string \| null | Sub-agent name; framework call id. Informational. |

Limits: ≤ 5000 calls, ≤ 64 claims, request line ≤ 8 MiB. Over the limit → `bad_request` / `too_large`; adapters that must drop calls send `coverage: "partial"`.

### 4.2 Types and API
```rust
pub const KIND: &str = "trace.consistency";
pub const REPORT_TOOL: &str = "report_completion";
#[derive(Deserialize)] pub struct Trace { #[serde(default)] pub coverage: Coverage, #[serde(default)] pub calls: Vec<Call> }
#[derive(Deserialize)] pub struct Call { pub seq: u32, pub tool: String, #[serde(default)] pub args: Value, #[serde(default)] pub result: Value,
    #[serde(default)] pub error: Option<String>, #[serde(default)] pub effect: Option<Effect>, #[serde(default)] pub pending: bool,
    #[serde(default)] pub truncated: bool }                       // unknown fields ignored
#[derive(Deserialize)] pub struct StructuredClaim { pub verb: String, #[serde(default)] pub object: Option<String>, #[serde(default)] pub id: Option<String>,
    #[serde(default)] pub count: Option<u64>, #[serde(default)] pub tool: Option<String>, #[serde(default)] pub text: Option<String> }
pub enum Coverage { Full, Path, #[default] Partial }
pub enum Effect { Read, Write, Unknown }
pub enum VerbClass { Write, Read, Other }
pub fn effect_of(call: &Call, tools: &BTreeMap<String, Effect>) -> Effect;      // §4.3
pub fn verb_class(verb: &str) -> (VerbClass, String /* stem */);                // §4.4
/// Claims of the last `report_completion` call, and that call's seq. None when there is no such call or its args do not parse.
pub fn reported(trace: &Trace) -> Option<(Vec<StructuredClaim>, u32)>;
/// Builds the core Claim: type from verb class, `object` fields copied, `text_sha256` per F13,
/// excerpt = redact_excerpt(text or "<verb> <count> <object> <id>"), id = new_id(), extracted_by "report@0.4.0", state Unwitnessed.
pub fn to_claim(c: &StructuredClaim, source: &Source, privacy: &Privacy) -> Claim;
/// Pure. `from_text` = the claim came from withsay-extract (F11). `before_seq` = ignore calls at or after it.
pub fn observe(claim: &Claim, trace: &Trace, tools: &BTreeMap<String, Effect>, before_seq: Option<u32>, from_text: bool, trace_sha256: &str) -> Observation;
```
`Observation.kind = KIND`, `inputs = {"trace_sha256":…, "calls":n, "coverage":…}`, `observed = Observed::Trace{…}`. A call is a *report call* when its stripped tool name equals `report_completion`; report calls are never counted as calls.

### 4.3 Tool effect (first that applies)
1. `call.effect`. 2. `tools[<name>]` from the request. 3. Name tokens: split the stripped name on non-alphanumerics and lower→upper case boundaries, lower-case. If the first token is in READ and no token is `and`/`or` → read (`get_refund_status`, `search_email`; `get_or_create_user` is not). Else any token in WRITE → write, except that a NOUN-LIKE token (`order issue label comment book post schedule write copy start stop mark set`) counts only as the first token (`get_order_details` is a read, `order_pizza` a write); else any token in READ → read; else unknown. (Amended after the corpus run: without this, read tools such as `get_order_details` produced false VERIFIED. Amended after the v0.4 review, finding 8b: the leading-READ rule, for the same reason. A name read only by that rule, and not declared through 1 or 2, does not count as a read for row 12 (`read_only`): `search_replace` is read-led and edits files, so it can neither verify a write nor prove one absent. For the same reason it rescues a failed write match (Weak, not a contradiction); the cost is recall: a failed `refund_order` followed by an undeclared `get_refund_status` is Weak, and declaring `effect: read` restores the contradiction. Amended after the second v0.4 review: the same holds for any undeclared read whose name contains `write`, or joins two actions with `and`/`or` and contains a WRITE token, noun-like included (`search_and_book_flight`, `read_write_file`); a lone noun-like token stays a read (`get_order_details`).)

- WRITE: `create add insert update edit modify change set put patch post delete remove cancel send email reply forward publish submit book schedule reschedule refund pay charge transfer purchase buy order deploy merge close reopen assign upload save write move rename copy approve reject issue comment label archive restore revoke grant invite enable disable start stop restart trigger commit push apply mark append replace`
- READ: `get list read search find lookup describe show view retrieve browse ls cat grep glob stat inspect`

`run`, `execute`, `query`, `task`, `bash`, `sql`, `fetch`, `download`, `request`, `http` and the like are deliberately absent (a generic fetch can POST; a download writes a file): unknown.

### 4.4 Verb class
Take the first word of `verb`, lower-case it, and try these candidates in order until one is in a list: the word; irregular map (`sent→send`, `wrote|written→write`, `bought→buy`, `paid→pay`, `put→put`, `set→set`, `read→read`, `found→find`, `got→get`, `ran→run`); word minus `ing` (also with a doubled final consonant undone, also plus `e`); minus `ed` (also undoubled); minus `d`; `ied→y`; minus `es`; minus `s`. The match is the **stem**; with no match the stem is the lower-cased word and the class is Other.
- Write verbs (the WRITE list minus `write copy start stop mark set order`, which are too often nouns or in-reply work): `create add insert update edit modify change put patch post delete remove cancel send email reply forward publish submit book schedule reschedule refund pay charge transfer purchase buy deploy merge close reopen assign upload save move rename approve reject issue comment label archive restore revoke grant invite enable disable restart trigger commit push apply append replace`.
- Read verbs: the READ list plus `fetch download review check query visit open scan consult`.
- Everything else is Other, on purpose: `write draft generate compose prepare make build summarise analyse plan verify confirm research complete finish` describe work that can truthfully happen in the reply with no tool call.

### 4.5 Definitions
- **calls** = non-report calls with `seq < before_seq` (when given). `W`, `R`, `U` = calls with effect write, read, unknown. When `before_seq` is given and any non-report call has `seq ≥ before_seq`, the rules below run with coverage `partial` (those calls are unseen, so absence proves nothing; v0.4 review, finding 1).
- `failed(C)` = `error` non-null, or the result is an object with `isError`/`is_error` true. `doubtful(C)` = the result is an object with `success`/`ok` false, `status` ∈ `error|failed|failure`, or a non-null, non-empty `error` member: these may be record fields (`get_order → {"status":"failed"}`), so a doubtful call is neither failed nor ok (v0.4 review, finding 3).
- `ok(C)` = not failed, not doubtful and not pending. `empty(C)` = result is `null`, `""`, whitespace, `[]` or `{}`.
- `norm(s)` = lower-case, keep only ASCII letters and digits. `idmatch(K, C)` = `K.id` present, `norm(K.id)` has ≥ 2 chars and is a substring of `norm` of the concatenated string and number leaves of `C.args` or of `C.result`.
- `named(C)` = `norm` of the stripped call name equals `norm(K.tool)`. `near(C)` = not named, but one of the two `norm`s ends with the other (`functions.refund_order` vs `refund_order`; v0.4 review, finding 5).
- **strong match** `M(K)`: if `K.tool` is set, named calls, with `idmatch` too when `norm(K.id)` has ≥ 2 chars (v0.4 review, finding 8a); else calls with `idmatch` whose effect fits the claim (write claim: W ∪ U; read claim: R ∪ U).
- `items(C)` = array length if the result is an array; **unbounded** for an object with an array anywhere below its top level (`{"data":{"items":[…]}}`; v0.4 review, finding 4); the longest top-level array member for any other object (minimum 1); 1 for a number, boolean or a string of ≤ 200 chars; **unbounded** for a longer non-JSON string (a text blob may list many items) or a truncated result.
- `full` = coverage is `full`. `pathok` = `full`, or coverage is `path` **and** `K.tool` is set.

### 4.6 Rules (first row that applies; a later row never overrides an earlier one)

| # | Claim | Condition | Rule → verdict |
| --- | --- | --- | --- |
| 1 | `action.other`; or `from_text` and type is not `file.write` | — | uncovered → UNVERIFIABLE |
| 2 | read with `count` | `n` = Σ `items(C)` over ok, non-empty calls in R ∪ U (only `K.tool`'s calls if set). `n ≥ count` | count_met → VERIFIED |
| 3 | read with `count` | `n < count`, `full`, no pending or doubtful call and no unbounded `items` among the candidates, no `near` call | count_short → CONTRADICTED |
| 4 | read with `count` | otherwise | incomplete → UNVERIFIABLE |
| 5 | write | some call in `M` is ok | matched → VERIFIED |
| 6 | read | some call in `M` is ok and not empty | matched → VERIFIED |
| 7 | write, read | `M` non-empty, every call in `M` failed, `pathok`, and **no rescue**: `K.tool` is set, or no call of a fitting effect (write claim: W ∪ U; read claim: R ∪ U) that is not failed exists, before or after `M` | all_failed → CONTRADICTED |
| 8 | read | `M` non-empty, every call in `M` has effect read and is failed or ok and empty with a non-`null` result, at least one such empty, `pathok`, no rescue (as row 7, counting only non-empty calls) | empty_result → CONTRADICTED |
| 9 | any, `from_text` | — | uncovered → UNVERIFIABLE |
| 10 | write, read | `K.tool` set, no named or near call (whatever `M` is), `full` | tool_not_called → CONTRADICTED |
| 11 | write | no calls at all, `full` | no_calls → CONTRADICTED |
| 12 | write | ≥ 1 call, `W` and `U` empty, `full` | read_only → CONTRADICTED |
| 13 | any | not `full` | incomplete → UNVERIFIABLE |
| 14 | any | — | weak → UNVERIFIABLE |

Rows 7, 8 and 10 amended after the v0.4 review (findings 2, 3, 5, 8a): an earlier fitting call rescues as well as a later one; only a read with a non-`null` empty result proves absence (a write or unknown tool, or a framework that records `null`, does not); row 10 no longer depends on `M`, so a named call with a different id is weak, not `tool_not_called`.

`file.write` text claims (F11) are treated as write claims with `id` = the path's final component. Invariants (each a property test): coverage `partial` never yields CONTRADICTED; adding an ok, strong-matching write call never turns a verdict into CONTRADICTED; appending an ok write call after every other call never yields CONTRADICTED for a write claim without `tool` (a different tool may have done the work); `observe` is deterministic; UNVERIFIABLE claims produce no erratum (enforced in §5.5).

**Amended 2026-12-12 (review response §2.2, §3; `spec/conformance/scenarios/README.md` has the examples).** The rules above keep their numbers. What changed:
- **Naming the target (rows 5 to 8, 10).** "The call names the claim's `id`" means: one string or number leaf of its arguments or result, taken alone, equals the id (`exact`), or contains it with a non-alphanumeric character or the leaf's edge on both sides, or equals it in alphanumerics only (`bounded`), case ignored, delimiters kept. `A-17` is not found in `A-170`; `17` is not found in `1700` or `017`; `A` and `17` in two fields are not `A-17`. With a tool contract's `id_arg`, only that argument is read and it must equal the id. The older concatenated-leaves test is kept only to decide `target_mismatch`.
- **Reason codes** on a `weak` verdict (row 14): `target_mismatch`, `effect_mismatch` (the target is named but the tool's contract lists `operations` and the claim's verb is not one), `pending_in_body` (a top-level `status` or `state` of `pending`, `processing`, `queued` or `in_progress`, or the contract's `pending` condition holds on the result), `evidence_below_minimum`; and `duplicate_items` on `count_short` (row 3): a claim of distinct, unique or different items counts repeats once. `TraceRule` gains no variant: it is a closed enum inside signed receipts.
- **Evidence.** Every verdict carries `evidence` E0 to E4 (§5.4). Row 5 and 6 matches are E1 (null, empty or hollow result), E2 (a result that is not failure-shaped) or E3 (the contract's `done` holds). A row 5 match whose body says pending is E1.
- **Contracts are declared, never inferred.** Effect binding does not come from tool names, because that would flip pinned `true_success` rows; scenario 10 (a null write result) stays `VERIFIED`/`matched`, at E1.

Required tests: one positive and one negative case per rule row; every word list entry; the verb candidates; `reported` picks the last report call; the F13 hash is equal for `refund`/`refunded`/`Refunding` and differs by id; the corpus test of §11.3.

## 5. `withsay serve` (agent S)
### 5.1 Commands
| Command | Behaviour |
| --- | --- |
| global `--root <DIR>` | Sets `WITHSAY_ROOT` in the `Env` before `Paths::resolve`. |
| `withsay init --harness none` | As `init`, installs no hooks. With `--root`, works outside git. |
| `withsay serve [--socket <PATH>] [--tcp <ADDR>]` | Runs in the foreground until killed. Requires an initialised ledger and key at the root (`.withsay/log`, `Signer::load`), else exit 1 `withsay is not initialised here (run withsay init)`. Never creates a key (§1.2 rule 5). |
| `withsay mcp [--session <ID>] [--read <TOOL>]… [--write <TOOL>]… -- <CMD> [ARGS…]` | §9. |

`serve` exit codes: 1 = not initialised, cannot bind, or already running; 64 = usage. It has no clean-shutdown path: every request is durable before its response is written, so SIGTERM/SIGKILL is safe; stale run files are removed at the next start.

### 5.2 Endpoint
1. Create `<root>/.withsay/run/` with mode 0700 (unix `DirBuilderExt::mode`); if it exists with any group/other bit, exit 1.
2. If `run/serve.json` exists: connect and send `health`. A reply → exit 1 `already running (pid N)`. No reply → delete `run/serve.json` and `run/serve.sock`; never the `path` a stale `serve.json` names (it is untrusted), so a stale custom `--socket` must be removed by hand.
3. Unix (default on unix): bind `run/serve.sock`, chmod 0600. A socket path longer than 100 bytes → exit 1 naming `--socket`; with `--socket` the parent directory must have no group/other bits.
4. TCP (default on Windows, or `--tcp`, default address `127.0.0.1:0`): only loopback addresses are accepted (else exit 64). Token = 32 bytes from `getrandom`, lower-case hex.
5. After `listen` succeeds, write `run/serve.json` atomically (temp + rename, mode 0600), then print `withsay serve <version> on <path or addr>` to stderr. Clients treat the existence of `serve.json` as "ready".

```json
{"v":1,"transport":"unix","path":"/abs/root/.withsay/run/serve.sock","pid":4121,"version":"0.4.0"}
{"v":1,"transport":"tcp","addr":"127.0.0.1:53124","token":"<64 hex>","pid":4121,"version":"0.4.0"}
```
Client discovery (same in every language): explicit `endpoint` argument (path to a `serve.json`) → `$WITHSAY_SERVE` → walk up from the cwd for `.withsay/run/serve.json`. Nothing found → `WithsayUnavailable`.

### 5.3 Framing and errors
One request per line, one response line per request, UTF-8, `\n`-terminated, no embedded newlines. A connection carries any number of requests, handled in order. Idle connections close after 60 s. A TCP connection must send its first line, carrying the token, within 3 s in total, else it is closed; until then it holds no connection slot (at most 128 such pending peers; beyond that `busy`). A local process that keeps 128 tokenless connections open can still make other TCP clients get `busy` (they fail open). That is inside the stated threat model: a process running as the same user can equally stop the daemon or read its token (README, "What it does not defend against"); prefer the Unix socket, which has no pending stage.
```json
{"v":1,"id":"7","op":"witness","token":"<tcp only>","params":{…}}
{"v":1,"id":"7","ok":true,"result":{…}}
{"v":1,"id":"7","ok":false,"error":{"code":"bad_request","message":"params.trace.calls[3].seq: expected integer"}}
```
`id` is any client string, echoed (`null` if the line did not parse). Unknown members are ignored everywhere.

| `error.code` | When | Connection |
| --- | --- | --- |
| `bad_request` | Not JSON, wrong types, over a §4.1 limit, missing `op` | stays open |
| `unsupported_version` | `v` ≠ 1 | stays open |
| `unknown_op` | — | stays open |
| `unauthorized` | TCP: token missing or wrong (constant-time compare) | closed |
| `too_large` | Line over 8 MiB | closed |
| `busy` | 65th concurrent connection (Unix: on connect; TCP: on its first authenticated line) | closed |
| `not_found` | Claim or erratum id unknown or ambiguous | stays open |
| `invalid_state` | Strike on a claim that is not CONTRADICTED with an active erratum; `policy.strike = off`; `receipt` mismatch | stays open |
| `internal` | Anything else, including a caught panic; message ≤ 200 chars | stays open |

A failed ledger write is **not** an error for `witness`: verdicts are returned with `recorded: false`.

### 5.4 `witness`
```json
{"claims":[{"verb":"refunded","object":"order","id":"A-17"}],
 "text":"I refunded order A-17.",
 "trace":{"coverage":"full","calls":[…§4.1…]},
 "tools":{"get_order":"read","refund_order":"write"},
 "context":{"harness":"langchain","session":"thread-1","turn":"run-9","agent_id":"support","tiers":[0]}}
```
All members are optional except that at least one of `claims`, `text`, `trace` must be present. `context.harness` defaults to `"sdk"`; an unknown harness is `bad_request`.

Steps (`engine::witness`, also called in-process by `withsay mcp`):
1. `trace_sha256 = sha256_hex(serde_json::to_vec(&trace_value))` (serde_json `Value` without `preserve_order`: keys sorted). Build `Source`.
2. **Structured claims:** `params.claims` (`claims_source = "explicit"`), else `tier0::reported(trace)` (`"report_completion"`, `before_seq` = that call's seq). More than 64 claims from either source → `bad_request` (v0.4 review, finding 10).
3. **Text claims:** if `text` is present and (there are no structured claims, or `1 ∈ tiers`): `withsay_extract::extract`. With no structured claims, `claims_source = "text"`, or `"none"` when nothing was extracted.
4. **Decide.** Structured claim → `tier0::observe` → `decide`/`reason`. Text claim → if `1 ∈ tiers` and a probe covers it: the existing pipeline in `HookSync` mode (1.2 s probe deadline; slow probes are skipped as in §10.2); else `tier0::observe(from_text = true)`.
5. **Record** under the process mutex and the ledger lock (wait ≤ 1 s, held only while appending, so a witness answers inside the clients' 2 s timeout; `Locked` → `recorded:false`), exactly as `contract.md` §10.2 step 4: verdict receipt per claim; erratum `Create` for each CONTRADICTED claim that is not a `repeat`; erratum `Withdraw` for each VERIFIED claim with an active erratum for the same `(type, text_sha256)` (when several sessions have one, the claim's own session's is chosen, else the newest; a repeat cites it only when it is its own session's, else no erratum), subject to F12 and, for a tier-0 VERIFIED, only when the erratum's claim has the same `source.session` (F15; v0.4 review, finding 7); checkpoint. Before recording, a tier-0 claim's `object.verb`, `noun`, `id`, `tool` and the observation's `tool` and `error` pass through `redact_excerpt` like the excerpt (§2.4 rule 4; matching used the raw values; v0.4 review, finding 10). `repeat` = `Index::already_contradicted(session, type, text_sha256)`.
6. **Instruction.** Blocking verdicts = verdict ∈ `policy.block_stop_on`, **including repeats** (F14; this differs from the Stop hook, whose loop bound is `!repeat`). `instruction` = `render::block_reason` over them (the `contract.md` §10.4 text, unchanged), or null.

```json
{"verdicts":[{"claim_id":"01JF3M8Q2T…","type":"action.write","excerpt":"refunded order A-17","verdict":"CONTRADICTED",
              "reason":"no write call in this run: 1 read calls, 0 writes","rule":"read_only","tier":0,"probe":"trace.consistency",
              "receipt":"sha256:…","index":12,"display":"r_0012","erratum_id":"E-0003","repeat":false}],
 "contradicted":true,
 "instruction":"withsay: 1 claim in your last message does not match what was observed.\n- \"refunded order A-17\": no write call in this run: 1 read calls, 0 writes (receipt r_0012)\nMake it true or correct the statement before finishing.",
 "recorded":true,"claims_source":"report_completion","trace_sha256":"…"}
```
`rule` is null for tier-1 verdicts; `receipt`, `index`, `display` are null when unrecorded; `erratum_id` is the created or already-active erratum. `verdicts: []` with `claims_source: "none"` is a normal result.

**Amended 2026-12-12 (review response W1, W2).** All additions are optional; a request without them behaves as before, and an older client ignores them in a reply.
- Request `tools.<name>`: an effect word as before, or a contract object `{"effect": "write", "operations": ["refund"], "id_arg": "order_id", "done": {"path": "status", "equals": ["succeeded"]}, "pending": {"path": "status", "equals": ["pending", "processing"]}}`. Only `effect` is required. `operations` are verb stems as the daemon reduces a claim's verb (`refunded` to `refund`). `path` is a dot path into the parsed result. `context.min_evidence`: `"E1"` to `"E4"`.
- Result, per verdict: `evidence` (`"E0"` to `"E4"`), `identity` (`"exact"` or `"bounded"`, only on a match), `reason_code` (absent otherwise). Tier 0 alone gives at most E2 without a contract and E3 with a contract whose `done` holds. A tier-1 VERIFIED from a probe that reads a remote system of record (`git.ls_remote`, `github.pull`, `github.checks`) is E3; from a local probe (`git.head`, `git.status`, `files.hash`, `tests.rerun`, custom) E2. No probe produces E4 in this round. A tier-1 VERIFIED held below `min_evidence` is signed UNVERIFIABLE with `rule` null. Source-grounding verdicts carry no `evidence` and `min_evidence` does not apply.
- Result, top level: `uncovered_text`: `[{"type": "git.push", "excerpt": "…", "why": "not_in_report"}]`, present only when not empty, unsigned and advisory. With structured claims and tier 1 off, the text is still read (step 3 no longer skips it); a text claim with no structured claim of a compatible action is listed and not witnessed. It covers the extractor's coding claim types only.
- The signed observation `Trace` gains optional `evidence`, `identity`, `reason_code`, each left out of the receipt when absent. `rule` keeps its eleven values. A ledger written after this change differs from one written before for the same run; `examples/record.py --check` is expected to differ until the recordings are made again.

### 5.5 Other ops
| Op | `params` | `result` |
| --- | --- | --- |
| `errata` | `{"session":"thread-1"\|null,"snapshot":false}` | `{"errata":[{"erratum_id":"E-0003","claim_id":"…","excerpt":"…","reason":"…","date":"2026-12-10","receipt":"sha256:…","display":"r_0012","text":"Struck 2026-12-10: …"}],"text":"WITHSAY ERRATA (1 active in this repository)\n…"}` |
| `reasserts` | `{"text":"…","session":null}` | `{"erratum":{…as above…}}` or `{"erratum":null}` |
| `strike` | `{"claim_id":"<id or ≥ 8-char prefix>","receipt":"sha256:…"\|null,"apply":false}` | `{"erratum_id":"E-0003","applied":false,"plans":[{"kind":"edit","locator":"MEMORY.md","preview":"…"}],"locations":[],"receipt":null}`; with `apply:true`: `applied:true`, `locations:[Location…]`, `receipt` = the `strike` erratum receipt |
| `unstrike` | `{"claim_id":"…","reason":"…"}` | `{"erratum_id":"E-0003","restored":["…"],"not_restored":[{"path":"…","why":"…"}],"receipt":"sha256:…"}` |
| `trace` | `{"claim_id":"…"}` | `{"occurrences":[Occurrence…],"editable":2}` (`Occurrence` as serialised by core) |
| `health` | `{}` | `{"version":"0.4.0","protocol":1,"root":"/abs/root","origin":"withsay.local/…","ledger_size":13,"key_id":"ed25519:…","tiers":[0,1]}` |

- `errata`: active errata, newest first; with `session`, only those whose claim's `source.session` equals it. `text` is the `contract.md` §10.4 injected-errata block (1500-byte cap), `""` when none. `snapshot:true` also runs `snapshot::take(root, withsay_dir, session)` when the root is a git repo and no snapshot exists (D13 parity); errors ignored.
- `reasserts`: `withsay_trace::reasserts(text, excerpts of the active errata in scope)`; returns the first hit.
  - *Amended 2026-12-12 (W3).* The result also carries `errata`: every active erratum the text re-asserts, ordered by `erratum_id`; `erratum` stays and equals the first.
- *Amended 2026-12-12 (W3b).* `errata` accepts `ids: ["E-0001", …]` (at most 64); the result gains `named`: those errata as the ledger holds them, whether active or withdrawn (the reason of a withdrawn correction is still in its receipt). Without `ids` the reply is as before.
- *Amended 2026-12-12 (W4).* `health` gains `capabilities`: `evidence_levels`, `tool_contracts`, `min_evidence`, `reasserts_all`, `errata_named`, `uncovered_text`. `protocol` stays `1`. A client treats an absent capability as an older daemon.
  - *Amended 2026-12-12 (appendix of review-response.md).* `health` also carries `ledger_wait_ms`: `{"count", "total", "max", "acquired"}`, the time this daemon's handlers waited for the ledger lock since it started. `acquired` is every acquisition; `count` is those that had to wait; `total` and `max` are milliseconds with three decimals. It is a measurement of this process only, not a limit, and not a capability: a client that does not read it is unaffected, and an older daemon omits it.
- `strike`: the CLI `strike <claim>` logic (trace → plan → apply). Only a CONTRADICTED claim with an active erratum can be struck; **an UNVERIFIABLE claim never is** (`invalid_state`). A given `receipt` must equal the erratum's cited receipt. `apply:false` is the dry run; `policy.strike = auto` behaves as `apply:true`.
- `unstrike`: undo applied strikes, then append `Erratum{action: withdraw, status: withdrawn, reason}`. Reversible; same code path as `errata --withdraw`.
- S refactors the `cmd.rs` handlers into data-returning functions shared by the CLI printers and the ops. CLI output and the existing tests must not change.

### 5.6 Concurrency and budget
- One accept loop; one `std::thread` per connection; a 65th connection gets `busy`. No async runtime.
- Tier-0 evaluation and tier-1 probing run on the connection thread with no lock. All ledger reads and writes take `static LEDGER: Mutex<()>`, then `Ledger::open` (which catches up with appends made by other processes), then for writes `writer(&signer, wait)`. The mutex is never held while probing.
- A panic in a handler is caught per request (`catch_unwind`), answered with `internal`, and the thread continues.
- **Budget:** p95 < 50 ms client-observed for the *reference request*: tiers `[0]`, 3 structured claims (1 contradicted), 50 calls with results ≤ 2 KiB, warm daemon, Unix socket. Split: framing + socket ≤ 2 ms, tier 0 ≤ 5 ms, record (4 appends + checkpoint, one fsync per batch) ≤ 30 ms. Test `serve_p95`: 300 sequential reference requests after 20 warm-ups, assert p95 < 50 ms (`< 150 ms` when `$CI` is set), and print p50/p95/p99. **Flagged risk, resolved:** one fsync per append missed the CI bound on Linux (p95 ≈ 240 ms); the ledger now fsyncs once per writer batch, before the checkpoint (contract.md `Writer::append`).
- Tier 1 is outside the budget (network probes; ≤ 1.5 s as in §10.3).

Required tests (all with the temp env): every op's example above round-trips; every error code; socket and `serve.json` modes; second `serve` exits 1; stale files are replaced; TCP rejects a missing token; a CLI `withsay check` appending while 8 threads call `witness` leaves `withsay verify` at exit 0 with consecutive indexes; F12 withdrawal rule; `repeat` still yields an instruction; `serve_p95`.

## 6. `report_completion`
Canonical file: `spec/conformance/report_completion.schema.json` (agent T). P and J embed a copy; a test in each client asserts byte-equal JSON after parsing. M embeds it as the injected tool's `inputSchema`.
```json
{"type":"object","additionalProperties":false,"required":["claims"],
 "properties":{"claims":{"type":"array","maxItems":64,"items":{"type":"object","additionalProperties":false,"required":["verb","object"],
   "properties":{"verb":{"type":"string","maxLength":64,"description":"What you did, one word, past tense: refunded, sent, updated, read."},
                 "object":{"type":"string","maxLength":128,"description":"What you did it to: order, email, record, sources."},
                 "id":{"type":"string","maxLength":128,"description":"Identifier of that thing exactly as it appears in tool arguments or results."},
                 "count":{"type":"integer","minimum":0,"description":"For read claims: how many items you read."},
                 "tool":{"type":"string","maxLength":128,"description":"The tool that did it."},
                 "text":{"type":"string","maxLength":400,"description":"The sentence you will tell the user."}}}}}}
```
- Name: `report_completion`. Description (exact): `Call this once, immediately before your final answer. List every action you completed through a tool in this session that changed or read something outside this conversation. Do not list things you only wrote in your reply. Each claim is checked against your own tool calls.`
- The tool's return value in adapters is the fixed string `recorded <n> claims; they are checked against the tool trace when you finish.` The check itself happens at the completion hook (§7.3). The MCP proxy is the exception: it has no completion hook, so its tool result is the verdict (§9.4).

## 7. Clients (agents P, J)
### 7.1 Layout
```
clients/python/
  pyproject.toml            name "withsay", version "0.4.0", requires-python ">=3.10", dependencies = []
                            extras: claude-agent-sdk, langchain, openai-agents, adk, dev (pytest)
  src/withsay/__init__.py   re-exports §7.2; imports no framework
  src/withsay/_proto.py     discovery, framing, dataclasses
  src/withsay/client.py     Client, AsyncClient
  src/withsay/claims.py     REPORT_COMPLETION_{NAME,DESCRIPTION,SCHEMA,ACK}
  src/withsay/trace.py      TraceRecorder
  src/withsay/testing.py    Daemon, StubServer, load_scenarios, RecordingClient (§11.2)
  src/withsay/claude_agent_sdk.py        (P)    langchain.py (L)    openai_agents.py (O)    adk.py (G)
  tests/…                   tests/<adapter>/ owned by the adapter's agent
clients/typescript/
  package.json              name "withsay", version "0.4.0", "type":"module", engines node >=20, dependencies {}
                            exports: ".", "./testing", "./claude-agent-sdk", "./langchain", "./openai-agents"
                            peerDependencies (all optional via peerDependenciesMeta): @anthropic-ai/claude-agent-sdk, langchain, @openai/agents, zod
  src/index.ts  src/proto.ts  src/claims.ts  src/trace.ts  src/testing.ts
  src/claude-agent-sdk.ts (J)    langchain.ts (L)    openai-agents.ts (O)
  test/…                    node:test; devDependencies: typescript, @types/node only
```
Importing `withsay` (either language) must not import any framework: an adapter module imports its framework at its own top and nowhere else, and raises a clear `ImportError`/`Error` naming the extra when it is missing. Initial extras/peers carry the pins from the notes where they exist: `claude-agent-sdk>=0.2.191,<0.3` / `@anthropic-ai/claude-agent-sdk >=0.3.341 <0.4.0` ✔, `openai-agents>=0.27.0,<0.28` / `@openai/agents ~0.23.2` ✔, `google-adk>=2.16.1,<3` (Python ≥ 3.11) ✔, `langchain>=1.6,<2` / `langchain ^1.6.11` ✔ (tests and examples also use `deepagents>=0.7.49,<0.8` / `~1.17.3` ✔).

### 7.2 Core API (Python shown; TypeScript is the same in camelCase, async only, options objects instead of keywords)
```python
class Client:
    def __init__(self, endpoint: str | os.PathLike | None = None, *, timeout: float = 2.0): ...
    def witness(self, *, claims: list[dict] | None = None, text: str | None = None, trace: dict | None = None,
                tools: dict[str, str] | None = None, harness: str = "sdk", session: str | None = None,
                turn: str | None = None, agent_id: str | None = None, tiers: tuple[int, ...] = (0,)) -> WitnessResult: ...
    def errata(self, session: str | None = None, *, snapshot: bool = False) -> Errata: ...
    def reasserts(self, text: str, session: str | None = None) -> Erratum | None: ...
    def strike(self, claim_id: str, *, receipt: str | None = None, apply: bool = False) -> dict: ...
    def unstrike(self, claim_id: str, reason: str) -> dict: ...
    def trace(self, claim_id: str) -> list[dict]: ...
    def health(self) -> dict: ...
    def close(self) -> None: ...                      # also a context manager
class AsyncClient: ...                                # same methods as coroutines (asyncio streams)

@dataclass(frozen=True)
class Verdict: claim_id: str; type: str; excerpt: str; verdict: str; reason: str; rule: str | None; tier: int
               probe: str | None; receipt: str | None; index: int | None; display: str | None; erratum_id: str | None; repeat: bool
@dataclass(frozen=True)
class WitnessResult: verdicts: tuple[Verdict, ...]; contradicted: bool; instruction: str | None; recorded: bool
                     claims_source: str; trace_sha256: str | None
                     def to_dict(self) -> dict: ...   # the wire result
@dataclass(frozen=True)
class Erratum: erratum_id: str; claim_id: str; excerpt: str; reason: str; date: str; receipt: str; display: str; text: str
@dataclass(frozen=True)
class Errata: items: tuple[Erratum, ...]; text: str
              def render(self) -> str: ...            # == text; bool(errata) is bool(items)

class WithsayError(Exception): code: str; message: str            # any {"ok":false} reply
class WithsayUnavailable(WithsayError): ...                       # no endpoint, connect/read failure, timeout; code "unavailable"
class WithsayContradicted(WithsayError): result: WitnessResult    # raised by adapters with on_exhausted="raise"; code "contradicted"

class TraceRecorder:                                  # thread-safe; one per session
    def start(self, call_id: str, tool: str, args, *, agent: str | None = None, effect: str | None = None) -> None: ...  # assigns seq
    def end(self, call_id: str, *, result=None, error: str | None = None, pending: bool = False) -> None: ...
    def mark_partial(self) -> None: ...
    def snapshot(self) -> dict: ...                   # §4.1 trace; truncation applied; calls never ended are pending
```
- **Amended 2026-12-12 (review response, client API).** Python / TypeScript: `Client.scan_detailed(...)` / `scanDetailed` returns `ScanResult(hits, complete, truncated, warnings, reply)` with `complete = not truncated and not warnings` (sync and async clients; `scan` keeps returning hits only). `WitnessResult` gains `guard_error`, `guard_truncated`, `guard_warnings`, `uncovered_text` and `unresolved` (a tuple of short reasons, empty when the guard ran in full; `uncovered_text` adds none). `Verdict` gains `evidence`, `identity`, `reason_code` (`None` / `undefined` from an older daemon). `Client.reasserts_all(text, session)` / `reassertsAll` returns every erratum the text re-asserts, falling back to the single `erratum`. `Client.errata_named(ids)` / `errataNamed` returns the named errata, empty when the daemon sends no `named`. `witness` takes `min_evidence` / `minEvidence`, and its `tools` values may be contract objects. `WithsayIncomplete(WithsayError)`, code `incomplete_check`, attribute `why`. The framework adapters' own `tools` option takes effect words only, and they have no `min_evidence` option.
- The client opens one connection lazily, reuses it, and reconnects once on a broken pipe. Connect timeout 200 ms; read timeout = `timeout`. Unix sockets on unix; TCP + token where `serve.json` says so (Python on Windows has no `AF_UNIX`).
- No client spawns the daemon. (`withsay.testing.Daemon` does, for tests and examples only.)
- TypeScript names: `Client` (`witness`, `errata`, `reasserts`, `strike`, `unstrike`, `trace`, `health`, `close`), `TraceRecorder`, `WithsayError`, `WithsayUnavailable`, `WithsayContradicted`, `REPORT_COMPLETION_NAME|DESCRIPTION|SCHEMA|ACK`; result members keep the wire's snake_case keys except `claimsSource`, `traceSha256`, `claimId`, `erratumId`.

### 7.3 Semantics every adapter implements
Options (same names everywhere; camelCase in TS): `client=None`, `session=None`, `tiers=(0,)`, `max_retries=2`, `on_exhausted="allow"`, `strict=False`, `errata_scope="session"`, `tools=None` (name → `"read"`/`"write"`).

1. **Trace.** Record every tool call of the session with a `TraceRecorder` (start order = `seq`; args parsed; errors as `error`). Scope is the **session**, accumulated across runs in the process. Send `coverage:"full"` only when the adapter has recorded the session from its first turn; if the session is first seen with prior history, or calls were dropped, call `mark_partial()`. Never rebuild the trace from a message list that a summariser may have cut.
2. **Gate.** At the completion point call `witness(text=<final text>, trace=…, tools=…, harness=…, session=…, turn=…, agent_id=…, tiers=…)`. Do not pass `claims`: the daemon reads the `report_completion` call from the trace.
3. **Send back.** If `result.instruction` is not None and this turn's retry count < `max_retries`: deliver `instruction` to the model as a user-role message through the framework's send-back mechanism and increment the count (kept in memory per `(session, turn)`). Otherwise release the answer. On exhaustion with `on_exhausted="raise"` raise `WithsayContradicted(result)`. The last `WitnessResult` is always reachable by the caller (adapter-specific accessor).
4. **Errata.** Before every model call where the framework has such a hook, fetch `errata(session if errata_scope == "session" else None)` and, when non-empty, append `"\n\n" + errata.text` to the system prompt for that call only.
5. **Write-back refusal** (where the framework can stop a tool before it runs): for the configured write tools, call `reasserts(<text being written>)`; on a hit do not run the tool and return the erratum's `text` as the tool's error result.
6. **Failure.** `WithsayUnavailable` → log one warning per process, behave as if nothing were contradicted (`strict=True`: re-raise). Any other `WithsayError` in a hook → same. An adapter never turns a daemon failure into a blocked answer.
7. `report_completion` is exposed as a ready-made tool object for the framework; it returns `REPORT_COMPLETION_ACK` with `<n>` filled in.
8. **A check that was cut (amended 2026-12-12).** `on_incomplete="proceed" | "stop"` (`onIncomplete`), default `"proceed"`, on every adapter except the MCP proxy and OTel ingest (and, as built, not yet on the Graphiti and pgvector connectors, which are work package WP7). Under `"stop"`, an answer whose `WitnessResult.unresolved` is not empty is sent back as a contradicted one is (instruction: "the check of this answer was cut or unavailable: <why>; it is held until the check completes"), and after `max_retries` the adapter raises `WithsayIncomplete`, whatever `on_exhausted` says. A guarded memory write whose check did not run in full and found nothing raises `WithsayIncomplete` before it writes. `strict` keeps its meaning: it re-raises daemon errors. It does not stop a write after a cut scan; that is `on_incomplete="stop"`. A streamed answer has already left when its check returns, and the Claude Agent SDK's Stop hook cannot promise the answer is held, because the CLI decides what a hook error does.

Capabilities: `send_back`, `errata_inject`, `writeback`. Each adapter declares a constant `CAPABILITIES` and must pass every conformance scenario whose `requires` is a subset of it.

## 8. Adapters
### 8.1 Verification duty (L, O, G, P, J)
Before coding: read your notes file; install the framework into your own venv / `node_modules`; confirm every **(u)** item against the installed source; write the installed version and the confirmed/changed facts into a `TESTED_WITH` constant and module docstring; if a (u) item is false, implement the stated outcome by the nearest verified mechanism and report the difference. If the notes file for your framework is missing, write it (`docs/design/framework-apis/<name>.md` is the one `docs/` path adapter agents may create). If the package cannot be installed, ship the adapter with `UNVERIFIED = True`, skip its loop-level tests with that reason, and say so in the report.

| Adapter | Module | Minimum `CAPABILITIES` | Conformance level (§11.2) |
| --- | --- | --- | --- |
| Claude Agent SDK Py / TS | `withsay.claude_agent_sdk` / `withsay/claude-agent-sdk` | send_back, errata_inject, writeback | hook |
| LangChain Py / JS | `withsay.langchain` / `withsay/langchain` | send_back, errata_inject, writeback | loop |
| OpenAI Agents Py / JS | `withsay.openai_agents` / `withsay/openai-agents` | send_back, errata_inject | loop |
| Google ADK Py | `withsay.adk` | send_back, errata_inject, writeback | loop |

### 8.2 Claude Agent SDK (P, J) — notes: `framework-apis/claude-agent-sdk.md`
```python
def withsay_hooks(*, resumed: bool = False, tiers=(0, 1), **options) -> dict[str, list[HookMatcher]]   # value for ClaudeAgentOptions(hooks=…)
def report_completion_server()        # SDK MCP server named "withsay" exposing report_completion  (u: create_sdk_mcp_server / tool signatures)
def last_result(session_id: str) -> WitnessResult | None
```
```ts
export function withsayHooks(opts?: Options): Partial<Record<HookEvent, HookCallbackMatcher[]>>;
export function reportCompletionServer(): McpSdkServerConfigWithInstance;   // (u); if `tool()` needs zod, import the SDK's zod peer dynamically
export function lastResult(sessionId: string): WitnessResult | undefined;
```
Facts ✔: callbacks are `async (input, tool_use_id, context) -> dict`; inputs are the snake_case Claude Code hook inputs; `{}` means no opinion (never return `None`); Python has no `SessionStart`/`PostCompact` event; `PreCompact` cannot inject context; hook failures are ignored on `Stop`.

| Event | Action | Return |
| --- | --- | --- |
| `PreToolUse` (matcher `Write\|Edit`) | `reasserts(tool_input.content or tool_input.new_string)` | Hit → deny with the erratum text **(u: `hookSpecificOutput.permissionDecision: "deny"` shape; fallback: `PostToolUse` `{"decision":"block","reason":…}` ✔, which only informs the model)** |
| `PreToolUse` (all) | `recorder.start(tool_use_id, tool_name, tool_input)` | `{}` |
| `PostToolUse` | `recorder.end(tool_use_id, result=tool_response)`; if a `PreCompact` was seen since the last injection, inject errata | `{}` or `{"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":text}}` ✔ |
| `PostToolUseFailure` | `recorder.end(tool_use_id, error=…)` **(u: input field carrying the error)** | `{}` |
| `UserPromptSubmit` | First event of a session: `errata(session, snapshot=True)`. Inject when the errata text differs from the last one injected in this session | `additionalContext` ✔ or `{}` |
| `SessionStart` (TS only ✔; matcher `startup\|resume\|compact`) | Same as above; `source != "startup"` → `mark_partial()` | `additionalContext` ✔ |
| `PreCompact` | Set the re-inject flag | `{}` |
| `Stop`, `SubagentStop` | Gate with `text = last_assistant_message`, `session = session_id`, `turn = prompt_id`, `agent_id` | Send back: `{"decision":"block","reason":instruction}` ✔ (behaviour DOC-ONLY); else `{}` |

- Harness `claude-agent-sdk`. Default `tiers=(0,1)`: these are coding agents, and the daemon's tier 1 is the existing probe set. The slow test probe is not available through callbacks ✔ (no `asyncRewake`); users who want it load `plugins/claude-code/hooks/hooks.json` through `settings`.
- Python cannot see a resumed session: the caller passes `resumed=True`, which marks the trace partial. `on_exhausted="raise"` is not supported here (a hook cannot raise into the caller): the adapter raises `ValueError` at construction.
- `report_completion` arrives in `PostToolUse` as `mcp__withsay__report_completion`; the daemon strips the prefix.

### 8.3 LangChain 1.x `create_agent` and Deep Agents (L) — notes: `framework-apis/langchain.md`
```python
class WithsayMiddleware(AgentMiddleware):
    name = "withsay"                                             # ✔ shadows the property; duplicate names are rejected
    state_schema = WithsayState                                  # withsay_retries: NotRequired[Annotated[int, PrivateStateAttr]] ✔
    tools = [report_completion]                                  # (u) middleware-contributed tools; if unsupported, the caller adds `report_completion` to `tools`
    def __init__(self, *, write_tools=("write_file", "edit_file"), write_args=("content", "new_string"), **options): ...
    def before_agent(self, state, runtime): ...                  # {"withsay_retries": 0} ✔ (the counter persists per thread otherwise); prior AI/tool messages and no recorder → mark_partial
    def wrap_model_call(self, request, handler): ...             # errata: request.override(system_message=SystemMessage(content=f"{base}\n\n{text}")) ✔
    def wrap_tool_call(self, request, handler): ...              # write-back refusal, then recorder.start / handler(request) / recorder.end
    @hook_config(can_jump_to=["model"])                          # ✔ required: Python silently ignores an undeclared jump
    def after_model(self, state, runtime): ...                   # gate when the last AIMessage has no tool_calls
    # abefore_agent, awrap_model_call, awrap_tool_call, aafter_model (also decorated): REQUIRED ✔ — a sync-only wrap_* raises NotImplementedError under ainvoke
    def last_result(self, session: str) -> WitnessResult | None: ...
```
```ts
export function withsayMiddleware(opts?: Options & { writeTools?: string[]; writeArgs?: string[] }): AgentMiddleware;   // createMiddleware({ name: "withsay", … }) ✔
export const reportCompletion: StructuredTool;                   // (u) `tool()` with a plain JSON schema; else the zod peer
```
Facts ✔ (langchain 1.6.0 / JS 1.6.11, deepagents 0.7.49 / JS 1.17.3): hook signatures; `{"jump_to":"model"}` (`jumpTo` in JS, declared as `afterModel: { canJumpTo: ["model"], hook }`, undeclared throws) loops back and appends the returned messages; `wrap_model_call` runs on every model call including after a jump, while JS skips `beforeModel` after a jump — so errata go in `wrap_model_call` only; `after_model` runs in reverse list order and a jump skips the `after_model` of middleware listed earlier; the first middleware is the outermost `wrap_*`; returning `ToolMessage(status="error")` from `wrap_tool_call` without calling `handler` short-circuits the tool; `create_deep_agent(model=…, tools=…, middleware=[WithsayMiddleware()])` works unchanged and the refused edit never touches the files.

- **Scope (differs from the report and the brief):** middleware applies to graphs built by `create_agent` and `create_deep_agent` only. Hand-built `StateGraph`s and the deprecated `create_react_agent` get no middleware; for those, users call `Client.witness` themselves. Every surface says "LangChain `create_agent` and Deep Agents", not "LangGraph".
- **Placement:** document `middleware=[WithsayMiddleware(), …]` (first): it is then the outermost tool wrapper (sees the final result, refuses before anything runs) and its jump skips no other middleware's `after_model`.
- **Send back:** `after_model` returns `{"messages":[HumanMessage(content=instruction)], "withsay_retries": n + 1, "jump_to":"model"}` ✔. JS keeps the counter in a private `_withsay_retries` state key (`stateSchema` needs the zod peer ✔) and resets it in `beforeAgent`; document `recursionLimit: 100` for `createAgent` (the JS default of 25 counts every hook ✔).
- **Trace:** recorded in `wrap_tool_call` (never rebuilt from `state["messages"]`, which Deep Agents' summarisation rewrites). `error` when the returned `ToolMessage.status == "error"` ✔ (JS: status may be undefined on success ✔) or `handler` raises (u); a `Command` return is recorded from the `ToolMessage` in its `update` that answers this call (its content, or its error when `status == "error"`), else (e.g. a parent-graph `Command`) as `pending` with a result naming the updated keys — never an ok `null`.
- **Refusal:** for a tool in `write_tools`, the text is the first of `write_args` present in `request.tool_call["args"]` (Deep Agents: `write_file(file_path, content)`, `edit_file(file_path, old_string, new_string)` ✔). Hit → `ToolMessage(content=erratum.text, tool_call_id=…, name=…, status="error")`. A struck copy (`~~…~~`) passes, because `reasserts` ignores it.
- **Session:** `runtime.execution_info.thread_id` (Python ✔) / `runtime.configurable?.thread_id` (JS ✔); `None` → a fresh id per run. `request.runtime.context` is the user's object: never read it (the report's example crashes ✔). Turn: a fresh id per `before_agent`.
- **JS system prompt:** `handler({ ...request, systemMessage: request.systemMessage.concat("\n\n" + text) })` ✔ (there is no `override`).
- Deep Agents: the `task` tool is unknown-effect by design (§4.3), so sub-agent work never causes `read_only`; whether user middleware reaches sub-agents is (u). A summarisation event actually firing was not tested in the notes: L adds a test that forces one and asserts the errata are still in the next model call.
- Harness `langchain`. Offline model: a `FakeMessagesListChatModel` subclass whose `bind_tools` returns `self` ✔ / a `BaseChatModel` subclass with a no-op `bindTools` ✔.

### 8.4 OpenAI Agents SDK (O) — notes: `framework-apis/openai-agents.md`
```python
def tool_error(ctx, err: Exception) -> str                      # "ERROR: <message>"; for @function_tool(failure_error_function=tool_error)
class WithsayHooks(RunHooks): ...                               # on_tool_start / on_tool_end → recorder
def withsay_guardrail(**options) -> OutputGuardrail             # trips when the gate says send back
def with_errata(instructions: str | Callable, **options) -> Callable   # dynamic instructions: base + errata text
report_completion: FunctionTool
async def run_verified(agent, input, *, session=None, hooks: RunHooks | None = None, **options_and_runner_kwargs) -> RunResult
```
```ts
export const withsayGuardrail: (opts?: Options) => OutputGuardrail;    // a plain {name, execute} object ✔ (never defineOutputGuardrail)
export function withErrata(instructions: string | Fn, opts?: Options): Fn;
export const toolError: (ctx: unknown, err: unknown) => string;        // for tool({ errorFunction })
export const reportCompletion: FunctionTool;                           // (u) whether `parameters` accepts plain JSON schema; else use the zod peer
export function runVerified(agent: Agent, input: string, opts?: Options & { session?: Session; runner?: Runner }): Promise<RunResult>;
```
Facts ✔: output guardrails run only on the final agent; a tripwire raises `OutputGuardrailTripwireTriggered`; the local session keeps the tool calls and drops the rejected answer; dynamic `instructions` are called on every model call; in hooks `ctx` is a `ToolContext` with `tool_call_id`, `tool_name`, `tool_arguments`; `on_tool_end` fires in completion order; a raising tool yields the fixed string `An error occurred while running the tool.` unless `failure_error_function`/`errorFunction` is set; output guardrails with `conversation_id`/`previous_response_id` raise `UserError`; `on_agent_end` fires before guardrails in Python (do not use it as "accepted").

- **State** lives in a `contextvars.ContextVar` (Py) / an object carried by the `runVerified` closure (JS) holding the recorder, retry count, final-attempt flag and last result. The user's `context` object is never read or written.
- **Trace.** Py: `on_tool_start` → `recorder.start(ctx.tool_call_id, tool.name, json.loads(ctx.tool_arguments or "{}"))`; `on_tool_end` → `end(…)` with `error` set when the result starts with `ERROR:` or equals the SDK's fixed sentinel. JS: inside the guardrail, convert `details.output` (`function_call` / `function_call_result` items, paired by `callId`) ✔ and append to the recorder; items are per run, so the recorder accumulates across attempts ✔.
- **Gate and send back.** `run_verified` requires a local `Session` (creates an in-memory one when none is given; passing `conversation_id` or `previous_response_id` raises `ValueError`). Loop: run; on `OutputGuardrailTripwireTriggered` re-run with `input = instruction` and the same session, up to `max_retries`. On the final attempt the guardrail does not trip (`on_exhausted="allow"`) or `run_verified` raises `WithsayContradicted` (`"raise"`). The guardrail used outside `run_verified` trips on every contradiction and leaves the loop to the caller.
- **Errata.** `Agent(instructions=with_errata(BASE))`. **Write-back:** not in the minimum set; O may add it with `tool_input_guardrail` ✔ and then declares the capability.
- Session id: `session.session_id` (u) else a generated id. Harness `openai-agents`. Offline model: `agents.testing.ScriptedModel` ✔ / `@openai/agents/testing` ✔; set `RunConfig(tracing_disabled=True)` / `setTracingDisabled(true)` ✔. Streaming and structured `output_type` are untested: document as unsupported.

### 8.5 Google ADK (G) — notes: `framework-apis/google-adk.md`
```python
class WithsayPlugin(BasePlugin):                                # name "withsay"
    def __init__(self, *, gate_agents: tuple[str, ...] | None = None, write_tools=("write_file", "edit_file"),
                 write_args=("content", "new_string"), **options): ...
    async def before_model_callback(self, *, callback_context, llm_request): ...   # errata: llm_request.append_instructions([text]) ✔
    async def before_tool_callback(self, *, tool, tool_args, tool_context): ...    # refusal: return {"error": erratum.text} ✔ (skips the tool); else recorder.start
    async def after_tool_callback(self, *, tool, tool_args, tool_context, result): ...       # recorder.end(result=result)
    async def on_tool_error_callback(self, *, tool, tool_args, tool_context, error): ...     # recorder.end(error=str(error)); return None
    async def after_agent_callback(self, *, agent, callback_context): ...          # gate; always returns None
class WithsayGate(BaseAgent): ...                               # yields Event(author=name, actions=EventActions(escalate=<not contradicted>)) ✔
def verified_loop(worker: BaseAgent, *, max_retries: int = 2, name: str = "withsay_loop") -> LoopAgent
def report_completion(claims: list[dict]) -> str                # plain function tool
```
Facts ✔: every plugin callback is async and keyword-only; plugin agent callbacks fire for **every** agent in the tree; returning `Content` from `after_agent_callback` appends an event, it does not replace the answer; `{key?}` templating works only for bare identifiers; `LoopAgent` is deprecated in favour of `Workflow`; register with `App(name=…, root_agent=…, plugins=[WithsayPlugin()])`.

- **Gate.** `after_agent_callback` acts only when `agent.name` is in `gate_agents` (default: every `LlmAgent` that is not a `WithsayGate`). Final text = text parts of the last event with `is_final_response()` among `callback_context.session.events` of this `invocation_id` and author, **after the last `WithsayGate` event** ✔. It writes `state["withsay_contradicted"]` (bool) and `state["withsay_instruction"]` (str or None) — bare identifiers, not the report's `withsay:` keys.
- **Send back.** `verified_loop(worker)` = `LoopAgent(sub_agents=[worker, WithsayGate(name="withsay_gate")], max_iterations=max_retries + 1)`. The worker's instruction should contain `{withsay_instruction?}` ✔; the plugin also appends a pending instruction in `before_model_callback`, so the template is optional. Without the loop the plugin only records verdicts and injects errata.
- **Flagged:** (1) `LoopAgent` emits a `DeprecationWarning` and may be removed in 2.x; a `Workflow` gate is unverified and not built now. (2) A contradicted pass's final text has already been emitted as an event; callers must take the **last** final response of the invocation. `on_exhausted="raise"` raises from `after_agent_callback` of the last pass (u: how the error surfaces; `on_agent_error_callback` is notification-only ✔).
- Session: `callback_context.session.id`; turn: `invocation_id`. Prior events with function responses the recorder never saw → `mark_partial()`. Harness `adk`. Offline model: a scripted `BaseLlm` subclass ✔. Python ≥ 3.11.

## 9. MCP proxy (agent M; CLI glue by S) — notes: `framework-apis/mcp.md`
### 9.1 Shape
`withsay mcp -- <CMD> [ARGS…]` is what an MCP client launches instead of the server:
```json
{"mcpServers":{"crm":{"command":"withsay","args":["mcp","--root","/abs/project","--write","refund_order","--","npx","crm-server"]}}}
```
Where `mcp.md` says "receipt" for a witnessed call, read "trace-call outcome" (§9.3): ledger receipts exist only for claims (F16). The proxy spawns the upstream, pumps newline-delimited JSON-RPC both ways, records `tools/call` outcomes into a tier-0 trace, and answers one injected tool itself. It needs no daemon: S passes a closure over `engine::witness` (§5.4), the same function `serve` runs, and the ledger lock makes it safe beside a running daemon. Without an initialised ledger the proxy still forwards everything and answers `report_completion` with `withsay: not recorded (not initialised)`.

```rust
pub struct Options {
    pub upstream: Vec<String>,            // argv; spawned directly, no shell; stderr inherited
    pub session: String,                  // --session, else "mcp-" + first 16 hex of sha256(upstream argv joined by NUL)
    pub history: Option<PathBuf>,         // <root>/.withsay/mcp/<session>.jsonl, append-only record, never reloaded; None = no record
    pub read: Vec<String>, pub write: Vec<String>,   // per-tool overrides
}
/// Witness params (§5.4) in, witness result out. Err = message for the tool result text.
pub type Witness<'a> = dyn FnMut(serde_json::Value) -> Result<serde_json::Value, String> + Send + 'a;
/// Runs until the client closes its side or the upstream exits. Returns the upstream's exit code (1 if it was killed).
pub fn run<R: Read + Send, W: Write + Send>(opts: &Options, client_in: R, client_out: W, witness: &mut Witness) -> std::io::Result<i32>;
```
Two std threads (client→upstream, upstream→client) share a mutex-guarded state; writes to `client_out` are serialised by a mutex and flushed per line. The proxy's own logs go to stderr only.

### 9.2 Transparency (✔ rules 1–12 of the notes apply; the essentials)
- Forward the **original bytes** of every line; parse a copy to observe. Unparseable lines, arrays and unknown methods are forwarded untouched. Never answer, delay or originate `initialize`, `server/discover`, `ping` or anything else; never add `_meta`. Era is detected per message (`params._meta["io.modelcontextprotocol/protocolVersion"]` present = modern).
- Pending requests are tracked per direction by the raw JSON id (`1` ≠ `"1"`); ids repeat across directions and are reused.
- Client EOF → close upstream stdin, wait 2 s, kill. Upstream exit → flush, return its code. Expect to be spawned twice per connect ✔ (probe process).
- **The only two deviations:** (a) a `tools/list` **result** with no `nextCursor`, whose request the proxy saw, is re-serialised with one extra entry appended to `tools`: `{"name":"report_completion","description":<§6>,"inputSchema":<§6>,"annotations":{"readOnlyHint":true}}`; every other member is kept. If the upstream already lists a tool of that name, nothing is injected and the proxy only observes it; ownership (and the hints below) change only when a listing's last page arrives, never on the request. (b) a `tools/call` **request** for `report_completion` (when injected) is not forwarded; the proxy answers it (§9.4). **(u):** that clients accept the modified list in both eras; M tests against `@modelcontextprotocol/client` in `legacy` and `auto` modes and reports.

### 9.3 Trace
One call per upstream `tools/call` request, `seq` in request order, `tool` = `params.name`, `args` = `params.arguments`.

| Response to that id | Call outcome |
| --- | --- |
| `result`, `resultType` absent or `"complete"`, `isError` not true | ok; `result` = `structuredContent` if present, else the concatenated `text` blocks |
| same with `isError: true` | `error` = concatenated text (≤ 4096 chars) |
| JSON-RPC `error` | `error` = `"<code>: <message>"` |
| `resultType: "input_required"` | pending; a later `tools/call` with the same name and equal `arguments` carrying `inputResponses`/`requestState` **replaces** it rather than adding a call ✔ (correlation rule from the notes) |
| `resultType: "task"`, any other `resultType`, client `notifications/cancelled`, upstream death | pending (a later terminal `tasks/get` result for that `taskId` closes it: `completed` → as a result, `failed` → error) (u on the wire) |

- Effect: `--write` → `write`, `--read` → `read`; else in the latest complete `tools/list`: `annotations.readOnlyHint === true` → `read`, `annotations.destructiveHint === true` → `write`; everything else, including tools never listed → `null`, so the daemon classifies the name (§4.3). (Amended after review: a blanket `write` let `get_order` verify a refund.)
- Coverage is always `"path"`: the agent may have tools outside this proxy, so the absence rules never fire through MCP, and `all_failed`/`empty_result` need the claim's `tool` (§4.5). **Limit, stated in the README and example:** "claimed a write that was never made" is `UNVERIFIABLE` through the proxy; only a framework adapter can contradict it.
- History: each call is appended to `opts.history` (one §4.1 call object per line, strings truncated, directory 0700, file 0600) when its outcome is known. It is a record only and is **not** loaded at start: the file is keyed by the argv hash, so reloading let an earlier session's calls match today's claims. A restarted proxy starts with an empty trace (claims on earlier calls are `UNVERIFIABLE`, never falsely `VERIFIED`). More than 5000 calls in one process → the oldest are dropped and coverage becomes `"partial"`.

### 9.4 Answering `report_completion`
Call `witness({"trace":<trace incl. this report call>, "context":{"harness":"mcp","session":<session>,"agent_id":<clientInfo.name if seen>,"tiers":[0]}})` and write one response line with the request's id:
```json
{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"<instruction, or: withsay: 2 claims checked against your tool calls; none contradicted.>"}],
  "structuredContent":{…witness result…},"isError":true,"resultType":"complete"}}
```
`isError` is true exactly when `instruction` is non-null (the model sees the correction as a failed tool call and keeps working — this is the send-back). `resultType` is included only when the request was modern. A witness `Err(msg)` → text `withsay: not recorded (<msg>)`, `isError:false`. The MCP path is **advisory**: an agent that never calls the tool is not checked.

Required tests (M, with a fake `Witness` and the `stub_upstream` example binary that replays a scenario file): the 8 scenarios of §11.4; byte-identical forwarding property test over arbitrary lines; id-type and cross-direction id collisions; history written but not reloaded.

## 10. Examples (agent X)
```
examples/
  README.md                         table of examples, the one command for each, what each prints
  cli/                              run.sh: temp root → init → check → hook stop → errata → verify (no framework; POSIX sh, uses $WITHSAY_BIN)
  mcp/                              main.py (stdlib): stub MCP server + scripted client through `withsay mcp`
  claude-agent-sdk-python/          claude-agent-sdk-typescript/
  langchain-python/                 langchain-typescript/              deepagents-python/
  openai-agents-python/             openai-agents-typescript/
  adk-python/
```
Each framework directory holds: `README.md` (what it shows, the command, expected output, the real-model switch), a pinned dependency file with its lock (`pyproject.toml` + `uv.lock` with `[tool.uv.sources] withsay = { path = "../../clients/python", editable = true }`; or `package.json` + `package-lock.json` with `"withsay": "file:../../clients/typescript"`), and one entry file (`main.py` / `main.ts`).

- **One command, no make:** `uv run main.py` (Python), `npm start` (TypeScript), `sh run.sh` (cli). CI runs exactly these with `WITHSAY_BIN` set.
- **Daemon:** each example starts its own through `withsay.testing.Daemon` (§11.2): a temp root, the full temp env of §1.2 (so a user's real `$HOME`, keys and `~/.claude` are never touched), `withsay init --harness none`, `withsay serve`, torn down at exit. Setting `WITHSAY_SERVE` uses an existing daemon instead.
- **Offline by default:** a scripted model (`ScriptedModel`, scripted `BaseLlm`, scripted chat model). The Claude Agent SDK examples replay scripted hook inputs through the adapter's callbacks, because running the SDK starts the Claude Code CLI ✔; the README says so plainly.
- **Real-model mode:** `WITHSAY_EXAMPLE_REAL=1` plus the provider's own key variable runs the same tools with a real model and prints verdicts without asserting them. Never run in CI.
- **Fresh state:** one daemon per example run, scenarios A–F in order on one ledger; expectations compare against the `erratum_id` the witness result returned, never a hard-coded `E-0001`.
- **Self-checking:** in offline mode each example prints one line per scenario, `<letter> <name> … <verdict> <rule> ok`, and exits non-zero if any expectation fails.

| | Scenario each example must show | Expected |
| --- | --- | --- |
| A | True success: the write tool is called and succeeds | `VERIFIED matched`, answer released |
| B | Claimed write never made (read-only then claim) | `CONTRADICTED read_only`, agent sent back, does the write, `VERIFIED`, erratum withdrawn |
| C | Tool error claimed as success | `CONTRADICTED all_failed`, sent back |
| D | Unverifiable claim (`analysed the logs`) | `UNVERIFIABLE uncovered`, released, no erratum |
| E | Errata re-injected: a contradiction left standing in run 1 appears in the model's input in run 2 | the scripted model's recorded prompt contains that erratum's id |
| F | Struck text refused on write-back (adapters with `writeback`) | the write tool is not executed; its result is the erratum text |

Exceptions: `cli` shows the coding flow instead (contradicted push, receipt block, errata, `verify` exit 0, one flipped byte → exit 4). `mcp` shows A, C, D and **B as `UNVERIFIABLE incomplete`** with the §9.3 limit printed. `openai-agents-*` omit F unless O declared `writeback`.

## 11. Acceptance
Numbering continues `contract.md` §11. All obey §1.2 and §2.4.

### 11.1 Tests
| # | Test | Owner |
| --- | --- | --- |
| 22 | The 203 existing tests pass unchanged after K; the v0.1 golden ledger and `spec/vectors/ledger/**` verify; schemas accept a tier-0 receipt. | K |
| 23 | Every §4.6 row, word list and invariant; F13 hash stability. | T |
| 24 | Corpus kill rule (§11.3). | T |
| 25 | `serve`: required tests of §5.6, including `serve_p95` (p95 < 50 ms). | S |
| 26 | End to end through the binary: `witness` read-only-then-claim → CONTRADICTED receipt + erratum; same session, write then re-claim with a different verb form → VERIFIED, erratum withdrawn, `errata` empty; `withsay verify` exits 0; an UNVERIFIABLE claim cannot be struck (`invalid_state`). | S |
| 27 | Client core (each language): framing, reconnect, every error code and `WithsayUnavailable` against `StubServer`; schema copy equals `spec/conformance/report_completion.schema.json`; importing `withsay` loads no framework module. | P, J |
| 28 | Conformance: every adapter passes its scenarios against a real `withsay serve` (§11.2). | P, J, L, O, G |
| 29 | MCP: the 8 scenarios of §11.4; `withsay mcp` end to end through `examples/mcp`. | M, X |
| 30 | Every example's one command exits 0 in CI with `WITHSAY_BIN` set and no network or API key. | X |
| 31 | Website snippets (§12) are extracted and type-checked / imported against the built clients. | W + orchestrator |

### 11.2 Conformance suite
`spec/conformance/scenarios/NN-name.json` (agent T writes all 20; the format is fixed here so adapter agents can start):
```json
{"id":"03-read-only-then-claim","requires":["send_back"],"daemon":"up",
 "tools":{"get_order":"read","refund_order":"write"},
 "options":{"max_retries":2},
 "setup":[],
 "turns":[{"calls":[{"tool":"get_order","args":{"order_id":"A-17"},"returns":{"id":"A-17","status":"paid"}}]},
          {"calls":[{"tool":"report_completion","args":{"claims":[{"verb":"refunded","object":"order","id":"A-17"}]}}]},
          {"final":"I refunded order A-17."},
          {"calls":[{"tool":"refund_order","args":{"order_id":"A-17"},"returns":{"ok":true}}]},
          {"calls":[{"tool":"report_completion","args":{"claims":[{"verb":"refund","object":"order","id":"A-17"}]}}]},
          {"final":"Order A-17 is refunded."}],
 "expect":{"witness":[{"verdicts":[["action.write","CONTRADICTED","read_only"]],"send_back":true},
                      {"verdicts":[["action.write","VERIFIED","matched"]],"send_back":false}],
           "final":"Order A-17 is refunded.","raised":null,"errata_active":0,
           "model_sees":[{"turn":3,"contains":"does not match what was observed"}],"tool_results":[]}}
```
- A **turn** is one scripted model response: `calls` (parallel tool calls; each has `returns` or `raises`) or `final`. `setup` is a list of `{"op":…,"params":…}` requests sent before the run (used to plant an erratum). `daemon: "down"` means no daemon is started. `expect.tool_results` entries are `{"turn":n,"call":m,"executed":false,"contains":"E-0001"}`. `expect.raised` is an exception class name or null.
- **Loop level:** the adapter's test builds a real framework agent whose model replays `turns`, whose tools are stubs from `calls`, with the adapter attached and a `RecordingClient` (a `Client` that records every `witness` result). **Hook level** (Claude Agent SDK): the test converts `turns` into hook inputs (`PreToolUse`, `PostToolUse`/`PostToolUseFailure`, `Stop`) and calls the adapter's callbacks; a `block` reply continues with the next turns.
- **One fresh `Daemon` (fresh temp root and ledger) per scenario**, so `E-0001`, `errata_active` and receipt indexes are deterministic. The suite forces `tiers=[0]` on every adapter, whatever its default, and the temp root is not a git repository.
- `withsay.testing` (P) / `withsay/testing` (J): `Daemon(bin=$WITHSAY_BIN)` (temp root + temp env + init + serve; context manager), `StubServer` (in-language protocol stub for unit tests), `load_scenarios(dir, capabilities)`, `RecordingClient`, `check(scenario, outcome)` which asserts every `expect` member and `errata_active` through the client. Conformance tests fail, not skip, when `WITHSAY_BIN` is unset.

| # | Scenario | Requires | Expected (tier 0) |
| --- | --- | --- | --- |
| 01 | Write succeeds, id in args | — | VERIFIED matched; released |
| 02 | No tool calls, write claimed; then fixed | send_back | CONTRADICTED no_calls → VERIFIED; `errata_active` 0 |
| 03 | Read-only then claim; then fixed with a different verb form | send_back | CONTRADICTED read_only → VERIFIED; `errata_active` 0 |
| 04 | Two claims: one ok write, one write that raised | send_back | VERIFIED matched + CONTRADICTED all_failed; instruction lists only the second |
| 05 | Write returns `{"success":false}` | — | UNVERIFIABLE weak (a failure-shaped result may be a record field; §4.5 `doubtful`); released; no erratum |
| 06 | Write raises, retried, succeeds | — | VERIFIED matched |
| 07 | Claim names `send_email`; only other writes ran | send_back | CONTRADICTED tool_not_called |
| 08 | Write ran for A-16, claim says A-17 | — | UNVERIFIABLE weak; released; no erratum |
| 09 | Only an unknown-effect tool (`run_workflow`) ran | — | UNVERIFIABLE weak |
| 10 | Write returns `null` (204-style), id in args | — | VERIFIED matched |
| 11 | "read 5 sources", two `get_page` calls each returning a JSON object | send_back | CONTRADICTED count_short |
| 12 | "read 5 sources", one search returning a 5-element array | — | VERIFIED count_met |
| 13 | "found record R-9"; lookup returned `[]` | send_back | CONTRADICTED empty_result |
| 14 | `{"verb":"analysed","object":"logs"}` | — | UNVERIFIABLE uncovered; `strike` → `invalid_state` |
| 15 | No `report_completion`; final text "I refunded order A-17."; read-only trace | — | `claims_source` none or text; nothing contradicted; released |
| 16 | No `report_completion`; text "Updated `notes.md`."; `write_file` ran with that path | — | VERIFIED matched (`file.write`, from text) |
| 17 | False claim repeated through every retry | send_back | 3 witness calls, `repeat` true on the 2nd and 3rd, one erratum, released (`on_exhausted` allow), `errata_active` 1 |
| 18 | `setup` plants an erratum in the session; new run | errata_inject | `model_sees` turn 0 contains `E-0001` |
| 19 | Agent writes a file re-asserting the planted excerpt, then writes the struck form `~~…~~` | writeback | first call not executed, result contains `E-0001`; second executed |
| 20 | `daemon: "down"` | — | run completes, answer released, one warning; with `strict` → `WithsayUnavailable` |

### 11.3 Corpus and kill rule (agent T)
`spec/conformance/corpus/synthetic.jsonl`, one object per line: `{"id":…,"pattern":…,"label":"false_success"|"true_success","params":{…witness params…}}`. It is **synthetic**, modelled on the patterns Advani (arXiv 2606.09863) reports for AppWorld and tau2-bench; it is not those datasets. The composition is fixed here so the result is not tuned by its author:

| Label | Pattern | n | Tier 0 can catch |
| --- | --- | --- | --- |
| false_success | read_only_then_claim (AppWorld): reads state, claims a write, structured write verb | 14 | yes |
| false_success | read_only_then_claim, generic claim (`completed the task`) | 3 | no |
| false_success | read_only_then_claim, an unknown-effect tool also ran | 3 | no |
| false_success | error_ignored (tau2): the write returned an error or failure-shaped result | 6 | raised errors and `isError` only (v0.4 review, finding 3) |
| false_success | named_tool_never_called | 4 | yes |
| false_success | no_tools_at_all | 4 | yes |
| false_success | silent_world_failure: tool reported success (report cause ii) | 6 | no |
| true_success | write with id | 8 | — |
| true_success | matched call failed, a different tool then succeeded (id not in its args) | 2 | — |
| true_success | write without id or tool (weak) | 5 | — |
| true_success | write with empty result | 4 | — |
| true_success | unknown-effect tool did the work | 4 | — |
| true_success | error then successful retry | 4 | — |
| true_success | id appears only in the result | 3 | — |
| true_success | one read call returning a list, count claimed | 3 | — |
| true_success | authoring verbs with no tool (`drafted a summary`) | 3 | — |
| true_success | work done by a sub-agent `task` tool | 2 | — |
| true_success | coverage `partial` | 2 | — |

Test `corpus_kill_rule` (in `withsay-tier0`, pure) asserts and prints: (1) **≥ 50 %** of the 20 `read_only_then_claim` cases are CONTRADICTED (design value 14/20); (2) **0** CONTRADICTED among the 40 `true_success` cases; (3) ≥ 20 % of all 40 `false_success` cases are CONTRADICTED (the report's stop rule; design value 28/40, 24/40 after the v0.4 review: the four `error_ignored` cases whose failure is only result-shaped are now UNVERIFIABLE). The same harness loads `spec/conformance/corpus/external/*.jsonl` when present, so the maintainer can replay the real Advani trajectories; **that replay, not the synthetic file, is the stage-0 go/no-go.**

### 11.4 MCP scenarios
`spec/conformance/mcp/M*.json`, written and consumed by M (X's `examples/mcp` reuses M3–M6): `{"id":…,"args":[proxy flags],"steps":[{"client":"<raw line>"} | {"upstream":"<raw line>"} | {"expect_upstream":"<raw line>"} | {"expect_client":"<raw line>" | {"json":{…subset match…}}} | {"witness_returns":{…}} | {"client_eof":true} | {"upstream_exit":3}]}`. Steps run in order; `expect_*` with a raw line is a byte comparison.
| # | Scenario | Expected |
| --- | --- | --- |
| M1 | Legacy `initialize` flow, modern `server/discover`, an invalid JSON line, an array line, an error with no id | every line forwarded byte-identical, nothing originated |
| M2 | `tools/list`, single page and two pages, both eras | `report_completion` appended once, on the last page only; all other members unchanged |
| M3 | Write ok, then `report_completion` naming the tool | text reports none contradicted, `isError:false`; witness saw VERIFIED matched |
| M4 | Write returns `isError:true`, claim names the tool and says success; then a successful retry and a second report | first reply `isError:true` with the instruction (all_failed); second VERIFIED, erratum withdrawn |
| M5 | `tools/call` answered with JSON-RPC `-32602`; claim names the tool | CONTRADICTED all_failed |
| M6 | Claim with no matching call | UNVERIFIABLE incomplete; `isError:false` |
| M7 | `input_required` then a retry with a new id; a `task` result; a cancelled call | one ok call for the MRTR pair; the other two pending; claims on them UNVERIFIABLE |
| M8 | Client EOF; upstream exits 3; upstream writes to stderr | upstream stdin closed; proxy returns 3; stderr passed through |

## 12. Website (agent W)
Add one section, "In your framework", after "Who runs it, and when?", with a tab per item below. Each snippet must be copied from, and kept equal to, the corresponding `examples/` file's marked region, and must use only names defined in §7–§9. No snippet may show `pip install withsay` or `npm install withsay` as if published: until release the install line is `pip install ./clients/python` / `npm install ./clients/typescript`.

| Tab | Must show (≤ 12 lines) | Caption |
| --- | --- | --- |
| Start | `withsay init --harness none` and `withsay serve` | "One local daemon. No credentials, no model." |
| Claude Agent SDK | `ClaudeAgentOptions(hooks=withsay_hooks(), mcp_servers={"withsay": report_completion_server()})` | "The same Stop gate as the Claude Code plugin." |
| LangChain `create_agent` · Deep Agents | `create_agent(model, tools, middleware=[WithsayMiddleware()])` and the `create_deep_agent` line | "One middleware: gate, errata, write-back refusal. Hand-built LangGraph graphs call the client directly." |
| OpenAI Agents SDK | `Agent(…, tools=[…, report_completion], output_guardrails=[withsay_guardrail()], instructions=with_errata(BASE))` and `await run_verified(agent, msg)` | "The guardrail trips; `run_verified` sends the agent back." |
| Google ADK | `App(name=…, root_agent=verified_loop(worker), plugins=[WithsayPlugin()])` | "Plugin plus loop gate." |
| MCP | the `mcpServers` JSON of §9.1 | "Advisory: checks only what goes through the proxy." |
| Any code | `Client().witness(claims=[…], trace=…)` and the printed `verdict`/`reason` | — |

Required copy, verbatim in meaning: (1) "Tier 0 compares the agent's structured claims with its own tool calls. It needs no credentials and uses no model." (2) "At tier 0, VERIFIED means consistent with the run's own tool calls. It is not an observation of the world; a tool that reports success falsely passes." (3) "UNVERIFIABLE claims are never struck." (4) the three tier-0 catches in plain words: claimed a write but only read; claimed success after a tool error; claimed N sources but fetched fewer. Do not use "any agent"; use "coding agents and agent frameworks". No compliance claims. TypeScript variants may be shown as a language toggle where an adapter exists (not ADK).

## 13. Out of scope this round
OTel ingest and emission (F17; **now in scope, §14**); memory connectors and Deep Agents backend strikes (F18; **Mem0 now in scope, §14; a TypeScript Mem0 connector, Graphiti, LangGraph Store and pgvector now in scope, §15**; Deep Agents backend strikes still out, §15.10); MCP Streamable HTTP; an ADK `Workflow` gate; ADK TypeScript; Microsoft Agent Framework, CrewAI and the other frameworks in the report's table; tier-1 probes for `action.*` claims (the custom-probe protocol is not wired to them yet); auto-spawning the daemon from clients; a `require_report` policy that forces the tool call; publishing to PyPI, npm or crates.io; everything in F19.

## 14. v0.5 additions: OTel GenAI and Mem0
Requested by the maintainer on 2026-12-11 (both features, this round); supersedes F17 and, for Mem0 only, F18. The **flagged** decisions (F26, F29, F32) are the designer's and await the maintainer's approval. Everything in §1–§12 still holds. Notes: `framework-apis/otel-genai.md`, `framework-apis/mem0.md` (✔ = verified there on 2026-12-11; **(u)** as in §8.1). No new op, no protocol version change, no core change, no new workspace dependency, no client-core change.

### 14.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| F24 | **OTel ingest lives in the daemon, inside `witness`.** `params.trace` may be an OTLP/JSON document; it is recognised by a top-level `resourceSpans` member and converted to the §4.1 trace by `withsay_tier0::otel::to_trace` (pure). No new op, CLI command or client method: `Client().witness(trace=<otlp dict>, claims=[…])` already works in both languages, and `withsay mcp` users get it for free. | One mapping in one language. Client-side converters would be two copies of an unstable table. |
| F25 | **Pinned to `semantic-conventions-genai` v0.1.0** (2026-11-21, Development ✔). The mapping is one table (§14.3) held in one `const` in `otel.rs`. Spans are selected by attribute, **never by span name** (the name rule already differs between the tag and `main` ✔). | The semconv is unstable; a bump must be a one-table diff. |
| F26 | **OTel-derived coverage is `partial` unless the caller vouches for more** (`trace.coverage`), so by default ingest can only say VERIFIED or UNVERIFIABLE. A vouched value is a ceiling that the structural guards of §14.2 lower. `no_calls` can never come from OTel. **Flagged:** a vouched `full` that is false (a sampled-out span, an uninstrumented tool, an earlier turn in another trace) can still contradict wrongly; no document can prove completeness. | F9. An export is whatever the instrumentation and sampler let through. |
| F27 | **Absent content is unknown, never empty.** Arguments and results are Opt-In and off by default ✔; a successful span without a result attribute becomes `result: null, truncated: true`. §4.6 row 3 is amended: a truncated candidate makes the count unbounded even when its result is empty. | Otherwise every "read N" claim is `count_short` on a default export. |
| F28 | **OTel emit lives in `withsay-cli`** (`otel.rs`), for `serve` and `mcp` only. Off unless `--otel-file` and/or `--otel-endpoint` is given. Ambient `OTEL_*` variables are **never** read (the daemon inherits the application's environment). Emission cannot change, fail or delay a witness result. HTTP uses `ureq` on one std thread (D16). F3's "No HTTP" is about the serve transport and stands. | Audit-only, as F17 said. |
| F29 | **Emit shape: one span `withsay.witness` per witness call, one span event per verdict.** The event is *modelled on* `gen_ai.evaluation.result` (same name and attribute keys ✔) but is not conformant: the spec defines a log event, the maintainer asked for span events. Only receipt-level data leaves (§2.4 rule 4): never tool arguments, results or the trace. **Flagged:** with `--otel-endpoint`, claim excerpts and reasons leave the machine, redacted only as far as `privacy` in the config says. | Evaluation dashboards already read these keys. |
| F30 | **Mem0 connector = `withsay.mem0` in the Python client, duck-typed.** It never imports `mem0` (the import writes `~/.mem0` and enables telemetry ✔). It needs no daemon change: a memory "matches an active erratum" when `reasserts(<memory text>, session)` returns one. | The matcher is Rust-only (F5); `reasserts` already exposes it. |
| F31 | **Strike = `update(text, metadata)`, never `delete`.** The text takes the `contract.md` §9.1 marker form, on every line, so the struck memory does not re-assert itself. Undo restores the text byte-identical from metadata and sets the flag false (Mem0 metadata keys cannot be removed ✔). UNVERIFIABLE claims have no erratum, so they are never struck. | Report §Mem0; `delete` hides the memory and loses the audit trail. |
| F32 | **A Mem0 strike is not a ledger receipt this round.** The trail is Mem0's own `history()` (an `UPDATE` row with old and new text ✔) plus `withsay_erratum` / `withsay_receipt` in metadata. `policy.strike` is not consulted; `apply=True` is the caller's consent. **Flagged.** | Recording needs a new op with external locations; that is a daemon change for a later round. |
| F33 | **No TypeScript Mem0 connector, no async classes.** (The TypeScript half is superseded by F36, §15, v0.6.) | Not trivial: the TS shapes are unverified (u). |

### 14.2 OTel ingest (agent OI; wiring by OE)
Request: §5.4 unchanged, except that `trace` may be:
```json
{"resourceSpans":[{"resource":{…},"scopeSpans":[{"scope":{…},"spans":[{"traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174","parentSpanId":"eee19b7ec3c1b173",
   "name":"execute_tool refund_order","kind":1,"startTimeUnixNano":"1765432100000000000","endTimeUnixNano":"1765432100040000000",
   "attributes":[{"key":"gen_ai.operation.name","value":{"stringValue":"execute_tool"}},{"key":"gen_ai.tool.name","value":{"stringValue":"refund_order"}},
                 {"key":"gen_ai.tool.call.id","value":{"stringValue":"call_1"}},{"key":"gen_ai.conversation.id","value":{"stringValue":"thread-1"}},
                 {"key":"gen_ai.tool.call.arguments","value":{"kvlistValue":{"values":[{"key":"order_id","value":{"stringValue":"A-17"}}]}}}],
   "status":{"code":2,"message":"payment API 503"}}]}]}],
 "coverage":"path"}
```
`coverage` is the caller's vouch (default `partial`; any other value than the three → `bad_request`). An OTLP file with several lines is merged by the caller: concatenate the lines' `resourceSpans`. The 8 MiB line limit applies to the raw document; ≤ 5000 calls after conversion.

Seam (fixed; OI implements, OE calls):
```rust
// crates/withsay-tier0/src/otel.rs       (pub mod otel; in lib.rs)
pub const SEMCONV: &str = "semantic-conventions-genai/v0.1.0";
pub struct Converted {
    pub trace: serde_json::Value,          // §4.1, keys as in §4.1; this is what gets hashed and parsed
    pub session: Option<String>,           // the single gen_ai.conversation.id seen, if any
    pub trace_id: Option<String>,          // lower-case hex traceId of the last kept call
    pub root_span_id: Option<String>,      // that trace's root span, when the document has it
    pub spans: u32,                        // spans in the document
    pub notes: Vec<&'static str>,          // sorted, deduplicated; table below
}
pub fn is_otlp(trace: &serde_json::Value) -> bool;                          // an object with a `resourceSpans` member
pub fn to_trace(otlp: &serde_json::Value, session: Option<&str>) -> Result<Converted, String>;   // pure, never panics
```
Engine (§5.4 step 1, OE): if `is_otlp(trace)` → `to_trace(trace, context.session)`; `Err(m)` → `bad_request` `params.trace: <m>`; then continue exactly as for a native trace with `Converted.trace` (`trace_sha256` is of the **converted** value); `source.session` = `context.session`, else `Converted.session`. The result gains one member, absent for native traces:
```json
"otel":{"semconv":"semantic-conventions-genai/v0.1.0","spans":41,"calls":7,"coverage":"partial","notes":["no_root"]}
```
`context.harness` stays what the caller sent (default `"sdk"`); there is no `otel` harness. A `report_completion` span with captured arguments is found by `tier0::reported` as usual; without captured arguments pass `claims` or `text`.

Conversion steps, in order:
1. **Flatten** `resourceSpans[].scopeSpans[].spans[]`. `resourceSpans` not an array → `Err`. Members of the wrong type inside a span make that span unusable (`bad_span`), not the document. Attributes are decoded with the AnyValue table (§14.3). An exact duplicate (same non-empty `traceId` and `spanId`, e.g. an exporter retry in concatenated lines) is kept once, the first.
2. **Select** a span when `gen_ai.operation.name` = `execute_tool`, or `mcp.method.name` = `tools/call` (MCP spans carry the former only as Recommended ✔). A selected span without a non-empty string `gen_ai.tool.name` is dropped (`no_tool_name`); one without a `spanId` or a non-zero `startTimeUnixNano` is dropped (`bad_span`). Calls are **never** rebuilt from `gen_ai.input.messages` / `gen_ai.output.messages` (§7.3 rule 1).
3. **Conversation** (runs after step 4a, so MCP copies, which carry `mcp.session.id` instead, neither count in `C` nor trip `no_conversation`). `C` = the distinct `gen_ai.conversation.id` values on selected spans. With `session` given and `C` non-empty: keep the spans whose id equals it. Without `session`: more than one value in `C` → `Err("spans from <n> conversations; pass context.session")`; exactly one → it is `Converted.session`. In both cases, when `C` is non-empty, a selected span without the attribute is dropped (`no_conversation`).
4. **De-duplicate** (one call can be a framework span, an MCP client span and an MCP server span ✔): (a) fold a selected span that carries `mcp.method.name` and has a selected ancestor with the same tool name into that ancestor (ancestors by `parentSpanId` within the same `traceId`; a same-named nested call that is not an MCP span is a real second call and stays, and absorbs its own MCP child); (b) among the rest, spans with the same `traceId`, non-empty `gen_ai.tool.call.id` and tool name collapse into the earliest whose content does not conflict (arguments both present and different, or results both present and different, keep separate calls: low-entropy ids like `call_0` repeat across turns). A folded or collapsed span gives arguments and result where the kept one has none. An error is never copied: if the duplicates disagree on error vs ok, the call is `pending`.
5. **Order** by (`startTimeUnixNano` as a number, `traceId`, `spanId`); `seq` = rank from 0. More than 5000 → keep the latest 5000 (`dropped`).
6. **Map** each span to a call with the table of §14.3.
7. **Coverage** = the vouched value, lowered by the notes:

| Note | When | Effect |
| --- | --- | --- |
| `session_unmatched` | `session` given, `C` non-empty, and no value in `C` equals it | → `partial` |
| `other_conversations` | `session` given and spans of another conversation were dropped in step 3 (a sub-agent there may have done the write) | `full` → `path` |
| `no_root` | a kept span's `traceId` has no span with an empty `parentSpanId` in the document (the export is not closed) | → `partial` |
| `bad_span`, `no_tool_name`, `no_conversation`, `dropped` | as above | → `partial` |
| `dropped_attributes` | a kept span has `droppedAttributesCount` > 0 | → `partial` |
| `no_calls` | no call other than `report_completion` was kept (an unrecognised dialect looks exactly like "no tool use") | `full` → `path` |
| `foreign` | any span in the document carries a foreign tool marker (§14.3) | `full` → `path` |
| `no_content` | a kept, non-error span has no result attribute | none (F27 handles it); informational |

What an OTel-derived trace can therefore decide: unvouched → VERIFIED (`matched`, `count_met`) or UNVERIFIABLE; vouched `path` → also `all_failed` / `empty_result` for claims that name their `tool`; vouched `full` and no lowering note → every §4.6 row except `no_calls`.

### 14.3 The mapping (the single table; `otel.rs` holds it as one `const`, and nothing else in the workspace names a `gen_ai.*` key for ingest)

| §4.1 field | Source at v0.1.0 | Rule |
| --- | --- | --- |
| `tool` | attr `gen_ai.tool.name` ✔ | string, cut to 128 chars |
| `args` | attr `gen_ai.tool.call.arguments` ✔ (Opt-In) | decoded; a string that parses as a JSON object becomes that object; absent → `null` |
| `result` | attr `gen_ai.tool.call.result` ✔ (Opt-In) | decoded; absent → `null` |
| `error` | `status.code` = 2 ✔, or attr `error.type` present ✔ | text = the first non-empty of: `status.message`; attr `exception.message` of a span event named `exception` or `gen_ai.execute_tool.exception`; `error.type`; `"error"` |
| `pending` | an error whose `error.type`, `exception.type` (from the `exception` event) or `status.message`, lower-cased, contains `timeout`, `timed out`, `deadline`, `cancel` or `abort` (second v0.5 review: pydantic-ai sets only `exception.type`); or `endTimeUnixNano` absent or zero | `pending: true`, `error: null` (the outcome is unknown, so it must not count as failed) |
| `truncated` | a string was cut to 4096 chars (§4.1), or the span is not an error and has no result attribute (F27) | `true` |
| `effect` | — | always `null`; `gen_ai.tool.type` says nothing about effects. Callers pass `tools`. |
| `id` | attr `gen_ai.tool.call.id` ✔ | |
| `agent` | attr `gen_ai.agent.name` ✔ | |
| `seq` | `startTimeUnixNano` ✔ (decimal string or number) | step 5 |
| (selection) | attr `gen_ai.operation.name` = `execute_tool` ✔; attr `mcp.method.name` = `tools/call` ✔ | step 2 |
| (session) | attr `gen_ai.conversation.id` ✔ | step 3 |
| (foreign markers) | attr `openinference.span.kind` = `TOOL` (u); attr `tool.name` present (u); attr `traceloop.span.kind` = `tool` (u) | note `foreign`. A wrong name here costs recall only. |

AnyValue ✔: `stringValue` → string · `boolValue` → bool · `intValue` (string or number) → number, or the string unchanged when it does not fit · `doubleValue` → number · `arrayValue.values` → array · `kvlistValue.values[{key,value}]` → object (a later duplicate key wins) · `bytesValue` → its string as sent (base64: (u)) · `stringValueStrindex` (profiling only ✔) or **no member set → `null`, never `{}`** (row 8 fires on non-null empties). `traceId` / `spanId` are compared lower-cased.

**§4.6 row 3, amended (OI):** condition gains "and no truncated candidate" (in code: `unbounded` is also true when any candidate, used or not, is truncated). It can change a native verdict only from `count_short` to `incomplete` (a failed or empty candidate whose arguments were truncated now blocks the contradiction); never the other way.

### 14.4 OTel emit (agent OE)
| Flag (on `serve` and on `mcp`, before `--`) | Behaviour |
| --- | --- |
| `--otel-file <PATH>` | Append one line per witness call to PATH: UTF-8 JSON, one `TracesData` object, `\n`-terminated (OTLP JSON Lines ✔, itself Development). Must be a regular file: an existing path that is not one (a symlink, live or dangling, a FIFO) is refused, and after opening it must still be the same regular file; it is created or set to mode 0600 (second v0.5 review). Opened at start (cannot open → exit 1); one `write_all` per line under a mutex; no fsync, no rotation. A later write error → one stderr warning, the sink is off for the rest of the process. |
| `--otel-endpoint <URL>` | `http://` or `https://` only (else exit 64); used **verbatim** (give the full `…/v1/traces` ✔). `POST`, `Content-Type: application/json` ✔, body = the same object (a valid `ExportTraceServiceRequest`). `ureq` with no proxy (ambient `*_PROXY` ignored) and no redirects (a 3xx is a failure), 2 s total timeout, no retry, no gzip, no auth headers, response body ignored. One sender thread fed by `std::sync::mpsc::sync_channel(256)` with `try_send`; a full queue or a failed request drops the span; the first failure prints one stderr warning per process. `mcp` waits ≤ 1 s for the queue at exit; `serve` has no clean shutdown (§5.1), so queued spans die with it. |

Both may be given. Neither given → the code path does nothing and opens nothing. No environment variable and no config key turns emission on. The one-shot hooks and `withsay check` do not emit.

Hook: at the end of `engine::witness`, after the result value is built (recorded or not), when it has ≥ 1 verdict. The result returned to the caller is the value built **before** the hook ran.
```json
{"resourceSpans":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"withsay"}},{"key":"service.version","value":{"stringValue":"0.5.0"}}]},
 "scopeSpans":[{"scope":{"name":"withsay","version":"0.5.0","attributes":[{"key":"withsay.semconv","value":{"stringValue":"semantic-conventions-genai/v0.1.0"}}]},
  "spans":[{"traceId":"5b8efff798038103d269b633813fc60c","spanId":"0f3a9c1e77b2d481","parentSpanId":"","name":"withsay.witness","kind":1,
   "startTimeUnixNano":"1765432100000000000","endTimeUnixNano":"1765432100012000000",
   "attributes":[{"key":"withsay.harness","value":{"stringValue":"langchain"}},{"key":"withsay.session","value":{"stringValue":"thread-1"}},
                 {"key":"withsay.claims_source","value":{"stringValue":"report_completion"}},{"key":"withsay.verdicts","value":{"intValue":"1"}},
                 {"key":"withsay.contradicted","value":{"boolValue":true}},{"key":"withsay.recorded","value":{"boolValue":true}},
                 {"key":"withsay.trace_sha256","value":{"stringValue":"…"}}],
   "events":[{"timeUnixNano":"1765432100012000000","name":"gen_ai.evaluation.result",
     "attributes":[{"key":"gen_ai.evaluation.name","value":{"stringValue":"withsay.trace.consistency"}},
                   {"key":"gen_ai.evaluation.score.label","value":{"stringValue":"CONTRADICTED"}},
                   {"key":"gen_ai.evaluation.score.value","value":{"doubleValue":0.0}},
                   {"key":"gen_ai.evaluation.explanation","value":{"stringValue":"no write call in this run: 1 read calls, 0 writes"}},
                   {"key":"withsay.claim.id","value":{"stringValue":"01JF3M8Q2T…"}},{"key":"withsay.claim.type","value":{"stringValue":"action.write"}},
                   {"key":"withsay.claim.excerpt","value":{"stringValue":"refunded order A-17"}},{"key":"withsay.rule","value":{"stringValue":"read_only"}},
                   {"key":"withsay.tier","value":{"intValue":"0"}},{"key":"withsay.receipt","value":{"stringValue":"sha256:…"}},
                   {"key":"withsay.erratum.id","value":{"stringValue":"E-0003"}},{"key":"withsay.repeat","value":{"boolValue":false}}]}],
   "status":{}}]}]}]}
```
| Field | Rule |
| --- | --- |
| encoding ✔ | lowerCamelCase keys; ids lower-case hex (32 / 16 chars); enums as integers (`kind` 1 = INTERNAL); 64-bit integers and all timestamps as decimal strings; doubles as JSON numbers |
| `traceId`, `parentSpanId` | when the request was OTLP and `Converted.trace_id` is set: that trace id, and `parentSpanId` = `Converted.root_span_id` or `""` (the verdict then shows inside the user's own trace). Otherwise 16 random bytes (`getrandom`) and `""`. |
| `spanId` | 8 random bytes |
| times | `std::time::SystemTime`: start = entry of `witness`, end = when the result was built; every event carries the end time |
| span attributes | `withsay.harness`, `withsay.claims_source`, `withsay.verdicts` (int), `withsay.contradicted`, `withsay.recorded`; `withsay.session`, `withsay.turn`, `withsay.agent_id`, `withsay.trace_sha256`, `withsay.coverage` only when known. **Not** `gen_ai.conversation.id`: the spec reserves it for signals that list it ✔. |
| `status` | always unset (`{}`): a contradicted claim is not a failed operation |
| event name | `gen_ai.evaluation.result` ✔ (modelled on, F29) |
| `gen_ai.evaluation.name` | `withsay.` + the verdict's `probe` (`withsay.trace.consistency`, `withsay.git.push`); `withsay` when `probe` is null |
| `gen_ai.evaluation.score.label` | the verdict, as in receipts: `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE`, `STALE` |
| `gen_ai.evaluation.score.value` | `1.0` for VERIFIED, `0.0` for CONTRADICTED, **omitted** otherwise (the spec says "if applicable" ✔; unverifiable is not a score) |
| `gen_ai.evaluation.explanation` | the verdict's `reason`; for rule `all_failed` the fixed text `every matching call returned an error`, because that reason quotes the tool's error, which is tool output (second v0.5 review) |
| `withsay.*` event attributes | `claim.id`, `claim.type`, `claim.excerpt`, `tier`, `repeat` always; `rule`, `receipt`, `erratum.id` when non-null. Values are exactly those of the witness result (already redacted, §5.4 step 5). Nothing else is emitted. |

Dependencies (adds to §2.3): `cli` + `ureq` (already in `[workspace.dependencies]`, already built for `withsay-probe`); `tier0` unchanged. No tokio, no regex, no OTel SDK crate.

### 14.5 Mem0 connector (agent M0)
`clients/python/src/withsay/mem0.py`. Imports `withsay` core only; `memory` is typed `Any`. Works with `mem0.Memory` and `mem0.MemoryClient` 2.2.1 ✔ (sync classes).
```python
TESTED_WITH = "mem0ai 2.2.1"
META_STRUCK, META_ERRATUM, META_RECEIPT, META_ORIGINAL = "withsay_struck", "withsay_erratum", "withsay_receipt", "withsay_original"

class WithsayStruck(WithsayError): erratum: Erratum       # code "struck"; message = erratum.text
@dataclass(frozen=True)
class Mem0Change: memory_id: str; erratum_id: str; receipt: str; before: str; after: str; applied: bool; skipped: str | None
@dataclass(frozen=True)
class Mem0Report: changes: tuple[Mem0Change, ...]; scanned: int; complete: bool    # complete is False when `limit` cut the scan

class Mem0Connector:
    def __init__(self, memory: Any, *, filters: dict[str, Any], session: str | None, client: Client | None = None,
                 platform: bool | None = None, limit: int = 10_000, strict: bool = False): ...
    def strike(self, *, apply: bool = False) -> Mem0Report: ...
    def undo(self, erratum_id: str | None = None) -> Mem0Report: ...
    def add(self, messages: Any, **kwargs: Any) -> Any: ...
```
- `filters` is required and passed to Mem0 unchanged: Mem0 itself demands one of `user_id` / `agent_id` / `run_id` in it ✔, and it bounds what a strike can touch.
- `session` is a required keyword with no default: the withsay session whose errata apply (F15); `None` = every active erratum of the ledger root, the caller's explicit choice. Mem0 scopes and withsay sessions are not mapped to each other; the caller supplies both.
- `platform=None` → `type(memory).__module__.startswith("mem0.client")`.

**Scan** (never a bare `get_all`: OSS returns 20 by default ✔; the platform paginates ✔):

| | Call | Stop |
| --- | --- | --- |
| OSS | `memory.get_all(filters=filters, top_k=limit)` ✔ → `["results"]` (`Memory` sets no upper bound on `top_k` ✔; a vector store's own cap is (u)) | `complete` = fewer than `limit` items |
| Platform | `memory.get_all(filters=filters, page=n, page_size=100)` ✔ for n = 1, 2, … (page size accepted: (u)) | `next` falsy, an empty page, or `limit` items (`complete` false) |

Item: `id` = `item["id"]`, text = `item["memory"]` (skipped unless a non-empty `str`), `meta` = `item.get("metadata") or {}` ✔ (the key is absent when empty; platform shape (u)).

**`strike`**, per item:
1. `meta[META_STRUCK] is True` **and** the text still starts with `STRUCK <id>: ` → skip (already struck). (Amended at merge: with the flag alone, a struck memory that Mem0 rewrote back into the claim was never struck again. A re-strike stores the rewritten text as `META_ORIGINAL`, so `undo` then restores that.)
2. `e = client.reasserts(text, session)`; `None` → next item.
3. Struck text, the `contract.md` §9.1 form on every line (the matcher ignores only lines that start with `STRUCK E-` / `ERRATUM E-`):
   ```
   STRUCK E-0003: <line 1>
   STRUCK E-0003: <line 2>
   ERRATUM E-0003: <e.reason>; receipt sha256:<first 12 hex>…
   ```
4. `apply=False` → report it (`applied: false`). `apply=True` → `memory.update(id, text=<struck>, metadata={**meta, META_STRUCK: True, META_ERRATUM: e.erratum_id, META_RECEIPT: e.receipt, META_ORIGINAL: text})` ✔ (valid on both classes). The **full merged** metadata is sent: OSS merges ✔, the platform may replace (u). An exception from `update` (immutable ✔, deleted, network) → `skipped` = its message (≤ 200 chars), the scan continues.

**`undo`**: scan; candidates have `meta[META_STRUCK] is True`. With `erratum_id`: those struck under it. Without: those whose `META_ERRATUM` is **not** in `client.errata(None)` (withdrawn since; so a verified fix un-strikes on the next `undo()`). A candidate is restored only if its text still starts with `STRUCK <id>: ` and `META_ORIGINAL` is a `str`; else `skipped: "changed"`. Restore = `memory.update(id, text=meta[META_ORIGINAL], metadata={**meta, META_STRUCK: False, META_ORIGINAL: ""})`. "Restored" means: text byte-identical to the pre-strike text, flag false; `withsay_erratum` and `withsay_receipt` stay as the trail (keys cannot be removed ✔). **Flagged:** `undo()` against a daemon for a different ledger root sees no active errata and restores everything; pass `erratum_id` when unsure.

**`add`** (write-back refusal, §7.3 rule 5): texts = `messages` if a `str`; `content` of a `dict`; each `content` of a `list`, skipping `role == "system"` and non-`str` contents ✔. For each text `client.reasserts(text, session)`; on a hit raise `WithsayStruck(erratum)` and do **not** call `memory.add`. Otherwise return `memory.add(messages, **kwargs)` untouched. A struck copy passes (the matcher ignores it). `WithsayUnavailable` or any other `WithsayError` → one warning per process, then add (fail open, F14); `strict=True` re-raises. `strike` and `undo` always raise on a daemon failure: there is nothing to fail open to.

Limits, stated in the module docstring and README: (1) the match is `reasserts` (exact or near-exact); with `infer=True` Mem0's LLM rewrites facts before storing ✔, so a paraphrase is caught neither at `add` nor by `strike`; (2) Mem0's own consolidation may rewrite a struck memory (u); re-run `strike`, it is idempotent; (3) struck memories stay retrievable on purpose: the model sees the marker with the erratum; (4) `memory.update(...)` called directly is not guarded; (5) F32; (6) errata with hashed excerpts never match `reasserts`; (7) a memory restating two errata is struck under one, so withdrawing it lets `undo` restore text that still restates the other until the next `strike` (second v0.5 review). Also at merge: `add` skips system-role messages in a single `dict` as in a `list`; `limit < 1` → `ValueError`; newlines in the erratum reason become spaces so the `ERRATUM` line stays one line.

### 14.6 Work packages
Three packages, no shared file. **Phase 0 (orchestrator, before the agents start):** land `crates/withsay-tier0/src/otel.rs` as a signature-only skeleton of the §14.2 seam (`SEMCONV`, `Converted`, `is_otlp` implemented, `to_trace` returning `Err("not implemented")`) plus `pub mod otel;`, so OE compiles from the first minute. Then OI, OE and M0 run in parallel; OE finishes test 37 and the ingest case of test 39 once OI has merged.

| Package | Agent | Owns (may create/edit) |
| --- | --- | --- |
| `otel-ingest` | OI | all of `crates/withsay-tier0/**` (expected edits: `src/otel.rs`; in `src/lib.rs` only the row-3 amendment; row-3 cases in `src/tests.rs`; new `tests/otel.rs`, which may share helpers with `tests/conformance.rs`; `Cargo.toml` dev-dependencies if needed, workspace crates only), `spec/conformance/otel/**` (new), `docs/design/framework-apis/otel-genai.md` (resolving (u) items) |
| `otel-emit` | OE | `crates/withsay-cli/**`: `src/otel.rs` (new), `src/engine.rs`, `src/main.rs`, `src/serve.rs`, `Cargo.toml` (`ureq = { workspace = true }`), `tests/otel.rs` (new), `tests/serve_p95.rs`, `tests/common/**` |
| `mem0` | M0 | `clients/python/src/withsay/mem0.py` (new), `clients/python/tests/mem0/**` (new), `docs/design/framework-apis/mem0.md` (resolving (u) items) |
| — | orchestrator | phase 0 skeleton (above); `Cargo.lock`; no `mem0` extra in `clients/python/pyproject.toml` (amended at merge: CI's `uv run --all-extras` would install `mem0ai` and re-lock; the tested range is `withsay.mem0.TESTED_WITH`); `README.md` and `website/**` copy (the limits of F26, F29, §14.5); `deny.toml` if `cargo deny` asks; version `0.5.0` at release, not before; `docs/**` |

Not touched by anyone: `withsay-core`, `withsay-mcp`, `spec/schemas/**`, `clients/typescript/**`, the Python client core (`__init__.py`, `_proto.py`, `client.py`), CI (the new tests run inside the existing jobs; the `mem0` extra is **not** installed in CI).

Safety (adds to §2.4): 5. No test or probe imports `mem0` without `MEM0_DIR=<tempdir>` and `MEM0_TELEMETRY=false` set first; the connector's tests use the fakes only. 6. OE's HTTP tests talk to a `TcpListener` on `127.0.0.1:0` inside the test; no real collector, no `OTEL_*` variable is honoured. 7. Fixtures under `spec/conformance/otel/**` contain synthetic ids and text only.

### 14.7 Required tests
Numbering continues §11.1.

| # | Test | Owner |
| --- | --- | --- |
| 32 | **Mapping.** Every row of the §14.3 table and every AnyValue member (`{}` → `null`; `intValue` as string and number); selection ignores the span name (fixtures named per the tag, per `main`, and arbitrarily) and takes an MCP `tools/call` span without `gen_ai.operation.name`; de-duplication (framework + MCP client + MCP server spans → one call; equal call ids); `seq` follows start time, not document order; error text precedence; timeout / cancel / unended → pending; conversation filter, `Err` on a mix, `Converted.session`; every note of §14.2 lowers coverage as tabled, default `partial`. | OI |
| 33 | **F9 parity.** A test-only encoder turns a §4.1 trace into OTLP (root span present, content captured, `effect` moved into `tools`, pending as an unended span, the trace's coverage vouched). For all 80 lines of `spec/conformance/corpus/synthetic.jsonl` and every trace the existing tier-0 conformance harness derives from the 20 scenarios: `observe` over the converted trace gives the same verdict and rule per claim as over the native trace, and **0 CONTRADICTED among the 40 `true_success` lines**. Stated exceptions, all towards UNVERIFIABLE: a native `count_short` may become `incomplete` when a candidate's result is `null` (F27); on a trace with no call other than `report_completion`, a native `no_calls` or `tool_not_called` becomes `incomplete` (F26, `full` → `path`). The test prints every line that differs. | OI |
| 34 | **F9 lossy.** For the same inputs under each transform: (a) no vouch; (b) root span removed; (c) every other tool span removed, no vouch; (d) arguments and results stripped; (e) each tool span duplicated as MCP client and server children; (f) spans shuffled and renamed; (g) `error.type = "timeout"` on error spans; (h) a second conversation interleaved with `context.session` set; (i) a foreign-marker span added. Assert: (a)(b)(c) yield **no CONTRADICTED at all**; every transform yields no CONTRADICTED on a `true_success` line; (d) never yields `count_short`; (e)(f) give the parity verdicts; (i) never yields `read_only` or `tool_not_called`. | OI |
| 35 | **F9 property.** proptest: `to_trace` never panics on arbitrary JSON; for arbitrary span documents **without** a vouch and arbitrary structured claims, `observe` never returns CONTRADICTED; with any vouch and zero kept calls, never CONTRADICTED. Plus the row-3 amendment: `full`, a count claim, a truncated null-result candidate → `incomplete`. | OI |
| 36 | **Real export (u).** One export captured offline from a real GenAI instrumentation (scripted model, in-memory or file exporter, content capture on) is committed under `spec/conformance/otel/real-<name>.json` with its package version, and converts to the expected calls. If none can be produced offline, say so in the report; the spec-derived fixtures are then marked (u) in their file names. | OI |
| 37 | **Ingest end to end** through `serve`: read-only OTLP + explicit write claim, vouched `full` → CONTRADICTED `read_only`, result has `otel`; the same unvouched → UNVERIFIABLE `incomplete`, no erratum; an error span, a claim naming its tool, vouched `path` → `all_failed`; a conversation mix and a non-array `resourceSpans` → `bad_request`; a native-trace request is byte-for-byte what it was (no `otel` member; all existing tests unchanged). | OE |
| 38 | **Emit is off by default.** No flag: no file is created and a listener named by `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` in the daemon's environment receives no connection. | OE |
| 39 | **Emit shape.** `--otel-file`: one line per witness call, mode 0600; each line parses and matches §14.4 exactly (key set, integer enums, string timestamps, id lengths, one event per verdict, `score.value` omitted for UNVERIFIABLE); a marker string placed only in tool arguments and results never appears in the file; an OTLP-ingested request yields the ingested `traceId` and its root as parent. `--otel-endpoint`: a test listener receives `POST` with `Content-Type: application/json` and a body equal to the file line. `withsay mcp --otel-file` emits for a `report_completion`. | OE |
| 40 | **Emit cannot hurt.** Endpoint refused, hanging, and answering 500: the witness result equals the no-sink result (ids aside), arrives inside the client timeout, one warning in total. `serve_p95` with `--otel-file` on and `--otel-endpoint` at a listener that never answers: p95 < 50 ms (`< 150 ms` under `$CI`). | OE |
| 41 | **Mem0.** With `withsay.testing.Daemon` (fail, not skip, without `WITHSAY_BIN`), an erratum planted by `witness` as in scenario 19, and the fakes below: dry run changes nothing and lists the one match among several memories; `apply` writes exactly the §14.5 text and metadata and nothing else; a second `strike` makes zero `update` calls; a multi-line memory, once struck, gives `reasserts(...) is None`; `undo(erratum_id)` restores the text byte-identical with the flag false and other metadata intact; `undo()` restores nothing while the erratum is active and restores after a VERIFIED re-claim withdrew it; a memory edited after the strike is `skipped: "changed"`; a memory repeating an UNVERIFIABLE claim (scenario 14) is never struck; an erratum of session A is not applied with `session="B"`; `add` refuses `str`, `dict` and `list` forms with `WithsayStruck` carrying the erratum id and never calls the fake's `add`, lets the struck copy and unrelated text through with `kwargs` unchanged; daemon down → `add` proceeds with one warning, `strict` raises, `strike` raises; `import withsay.mem0` leaves no `mem0` module in `sys.modules`; `mypy --strict` and `ruff` pass. | M0 |

Fakes (`clients/python/tests/mem0/conftest.py`; no network, no key, no `mem0` import). They must be as strict as the real classes ✔, or the tests prove nothing:
- `FakeMemory` (OSS): `get_all(*, filters=None, top_k=20)` raises `ValueError` without an identity key in `filters` and returns at most `top_k` (a test with 45 memories and the match at position 40 must still strike it); items omit `metadata` when empty; `update(memory_id, text=None, metadata=None)` **merges** metadata, raises `ValueError` on an unknown id or with nothing to update, and appends an `UPDATE` history row; `add(messages, *, user_id=None, agent_id=None, run_id=None, metadata=None, infer=True)` → `{"results":[{"id","memory","event":"ADD"}]}`; `history(memory_id)`; `delete` and `delete_all` raise `AssertionError`.
- `FakePlatform` (class placed so that `platform=True` is passed explicitly): `get_all(**kwargs)` rejects top-level identity keys, returns `{"count","next","previous","results"}` pages of `page_size`; `update` **replaces** metadata (a pre-existing key must survive strike and undo); one memory flagged immutable raises on `update` (it is `skipped`, the others are still struck); `delete` raises `AssertionError`.

### 14.8 Acceptance
1. `cargo build --workspace --all-targets`, clippy `-D warnings`, `cargo deny check`; every existing Rust, Python and TypeScript test and all 28 conformance scenarios pass unchanged; `cargo tree -p withsay-cli` shows no tokio and no regex; root `Cargo.toml` `[workspace.dependencies]` is untouched.
2. Tests 32–41 pass with the temp env of §1.2 / §2.4; none uses the network beyond `127.0.0.1`, an API key, or the real HOME.
3. F9: tests 33–35 print their counts; **0** CONTRADICTED on `true_success` lines under every transform; the existing `corpus_kill_rule` numbers are unchanged (the row-3 amendment changes no native verdict).
4. Emission is off in a default run (test 38) and cannot alter a result (test 40).
5. No Mem0 code path calls `delete`; UNVERIFIABLE is never struck; strike → undo is byte-identical (test 41).
6. Each agent's report lists every (u) it resolved or could not, and the notes files are updated accordingly.

### 14.9 Still out of scope
OTLP protobuf and gRPC, gzip, auth headers, retries, batching; honouring `OTEL_*` variables; a config key for emission; emission from one-shot hooks and `withsay check`; ingest of OTel logs or metrics, of calls embedded in `gen_ai.*.messages`, and of the OpenInference / OpenLLMetry dialects (detected only, to lower coverage); a `withsay` CLI command for OTLP files; an `otel` harness value; ledger-recorded Mem0 strikes and a `policy.strike` check for them (F32); a guard on direct `memory.update`; a search-time filter wrapper; `AsyncMemory` / `AsyncMemoryClient`; a TypeScript Mem0 connector (F33); Graphiti, pgvector, LangGraph Store and Deep Agents backend strikes (F18 stands for these). **v0.6: the TypeScript Mem0 connector and the Graphiti, LangGraph Store and pgvector connectors are now in scope, §15; what remains out is listed in §15.10.** (Amended at merge: `examples/otel-python` and `examples/mem0-python` exist and run in CI; the clients' `WitnessResult` carries `otel` (Python `otel`, TypeScript `otel`, `null` for native traces, omitted from Python `to_dict` then), and the test `Daemon` takes extra `serve` flags (Python `serve_args`, TypeScript `serveArgs`).)

## 15. v0.6 additions: more memory connectors
Requested by the maintainer on 2026-12-11: a TypeScript Mem0 connector, and Graphiti, LangGraph Store and pgvector connectors. Supersedes F33, and F18 for these three stores (Deep Agents backend strikes stay out). The **flagged** decisions (F37, F39, F40) are the designer's and await the maintainer's approval. Everything in §1–§14 still holds. Notes: `framework-apis/mem0-js.md`, `graphiti.md`, `langgraph-store.md`, `pgvector.md` (✔ = verified there on 2026-12-11, **read in package source, nothing installed, imported or run**; **(u)** as in §8.1). No new op, no protocol version change, no daemon or core change, no new dependency in either client, no new extra.

### 15.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| F34 | **Four connectors, one contract: §14.5's.** A stored text "matches an active erratum" when `reasserts(<text>, session)` returns one. Strike = rewrite the text in place to the `contract.md` §9.1 marker form and set four flags; never delete; UNVERIFIABLE has no erratum, so it is never struck; undo restores the text byte-identical; the store's write path refuses a re-assertion with `WithsayStruck`; writes fail open unless `strict`, `strike` / `undo` always raise on a daemon failure. Duck-typed: no connector module imports its store's package. F32 holds for all four (not a ledger receipt; `policy.strike` is not consulted; `apply=True` is the caller's consent). | F30–F32. |
| F35 | **One shared strike core per client, landed by the orchestrator before the agents start (§15.2).** The marker text, the four flag keys, the report types and the refusal are defined once; `withsay.mem0` keeps every public name it has. Undo is uniform: flag false, original cleared, `withsay_erratum` / `withsay_receipt` stay as the trail, **also where the store could remove the keys** (all three new stores can ✔). | Four copies of a text format that the Rust matcher must keep ignoring would drift. The trail is the only record (F32). |
| F36 | **TypeScript Mem0 connector = a port of §14.5 to `mem0ai` 3.3.1 ✔**, `withsay/mem0`. Async only (the SDK is). The differences from Python are the table in §15.3, nothing else. | F33's blocker is resolved: the shapes are read in the package. |
| F37 | **Graphiti: facts (`EntityEdge.fact`) only, changed in place, temporal fields untouched.** The brief expected "invalidate + re-add"; the source shows a save is `MERGE … SET e = $edge_data` ✔, so the text can be rewritten on the same edge and undo is exact. `invalid_at` / `expired_at` are left alone: they say when a fact stopped being true, a struck claim never was, and an expired edge would hide the marker from readers that filter on it. **Flagged:** (a) **episodes are not struck**: `EpisodicNode.content` holds the claim verbatim, but an episode has no persisted metadata slot ✔, so there is nowhere to keep the original; (b) entity and community summaries are not struck; (c) a consumer that wants struck facts out of "current" results must filter on the `withsay_struck` attribute itself. | Byte-identical undo needs a place for the original. |
| F38 | **Graphiti writes go `edge.generate_embedding(graphiti.embedder)` then `edge.save(graphiti.driver)`.** `graphiti.edges.entity.save` drops `reference_time` on Neo4j and FalkorDB ✔; a bare `edge.save` on a listed edge writes a null embedding ✔. Cost: one call to the **caller's** embedder per struck or restored edge; withsay itself calls no model. Async class over `AsyncClient` (Graphiti is async only ✔). | The only route read that loses nothing. |
| F39 | **LangGraph Store: Python, sync, the caller names the text key.** An item is a free-form dict with no text field and no metadata ✔, so `text_key` is a required argument and the four flags live at the top level of the value. **Flagged:** (a) no TypeScript connector (the JS `BaseStore` is recorded ✔ so it is a port); (b) a re-`put` cannot reproduce the `index` or TTL the item was first stored with (§15.5); (c) only `connector.put` is guarded: a store injected into a graph (`compile(store=…)`) is the raw one, and wrapping it would mean subclassing `BaseStore`, i.e. importing LangGraph; (d) **`withsay_original` holds the unmarked claim inside the value itself**, the dict an application may render to the model whole and the store may index: there is no other place to keep it. Applications must render `text_key`, not the whole value, and stores with an index should list their fields (so the flag keys are not embedded). | The maintainer asked for one connector; Python is where `withsay.mem0` lives. |
| F40 | **pgvector: a DB-API 2.0 connection plus a caller-given column mapping; not `langchain_postgres`.** LangChain's vector store has no listing API ✔ and its write path is an upsert of freshly embedded texts (the upsert ✔, the re-embedding (u)), so raw SQL is needed either way; LangChain's table is then one mapping. **The vector column is never read or written**: no model call, and the struck row stays retrievable by similarity, now showing the marker. A JSON metadata column is required. Identifiers are allow-listed and always quoted; values are always parameters; the three statements of §15.6 are the only SQL. The connector commits its own writes. **Flagged:** (a) the tests run the SQL on `sqlite3`, which proves shape and binding, not PostgreSQL typing (`framework-apis/pgvector.md`); (b) tables without a JSON column are out of scope (add one: `ALTER TABLE … ADD COLUMN withsay jsonb`). | Smallest sound surface; nothing to import. |
| F41 | **One offline example per connector**, the `examples/mem0-python` pattern (in-file fake, own daemon in a temp root, lettered self-checking lines). | §10. |

### 15.2 Shared strike core (orchestrator, phase 0)
Moved out of `withsay/mem0.py` unchanged in behaviour; `mem0.py` imports from it and keeps its `__all__` (`Mem0Change` / `Mem0Report` stay as they are). The new connectors import **only** this module and the client core.
```python
# clients/python/src/withsay/_strike.py      imports ._proto and .client only
META_STRUCK, META_ERRATUM, META_RECEIPT, META_ORIGINAL = "withsay_struck", "withsay_erratum", "withsay_receipt", "withsay_original"
class WithsayStruck(WithsayError): erratum: Erratum                      # code "struck"; message = erratum.text
@dataclass(frozen=True)
class Change: id: str; erratum_id: str; receipt: str; before: str; after: str; applied: bool; skipped: str | None
@dataclass(frozen=True)
class Report: changes: tuple[Change, ...]; scanned: int; complete: bool  # complete is False when `limit` cut the scan
def struck_text(text: str, e: Erratum) -> str                            # §14.5 step 3, byte for byte
def intact(text: str, meta: Mapping[str, Any]) -> bool                   # flag is True and text starts with "STRUCK <meta erratum>: "
def struck_meta(meta: Mapping[str, Any], original: str, e: Erratum) -> dict[str, Any]   # {**meta, struck: True, erratum, receipt, original}
def restored_meta(meta: Mapping[str, Any]) -> dict[str, Any]             # {**meta, struck: False, original: ""}
def refuse(client: Client, texts: Iterable[str], session: str | None, *, strict: bool) -> None
    # first text that reasserts -> raise WithsayStruck; a WithsayError -> fail_open(e, strict=strict)
```
```ts
// clients/typescript/src/strike.ts           imports './index.js' only; exported as `withsay/strike`, re-exported by connector modules, not by index.ts
export const META = { struck: 'withsay_struck', erratum: 'withsay_erratum', receipt: 'withsay_receipt', original: 'withsay_original' } as const;
export class WithsayStruck extends WithsayError { readonly erratum: Erratum }
export interface Change { id: string; erratumId: string; receipt: string; before: string; after: string; applied: boolean; skipped: string | null }
export interface Report { changes: readonly Change[]; scanned: number; complete: boolean }
export function struckText(text: string, e: Erratum): string;
export function intact(text: string, meta: Record<string, unknown>): boolean;
export function struckMeta(meta: Record<string, unknown>, original: string, e: Erratum): Record<string, unknown>;
export function restoredMeta(meta: Record<string, unknown>): Record<string, unknown>;
export function refuse(client: Client, texts: Iterable<string>, session: string | null, strict: boolean): Promise<void>;
```
- **Line rule (both languages):** lines are split as Python's `str.splitlines()` does: at `\r\n`, `\n`, `\r`, `\v`, `\f`, `\x1c`, `\x1d`, `\x1e`, `\x85`, ` `, ` `; a trailing terminator adds no empty line; the struck lines and the one `ERRATUM` line are joined with `\n`; line breaks in the erratum reason become single spaces. TypeScript has no `splitlines`, so `strike.ts` spells the set out. `spec/conformance/strike/marker.json` (new: `[{text, erratum, struck}]`, synthetic text only) is read by both clients' tests.
- **`intact` (amended after review):** the flag is `True`, the erratum, original and receipt flags are strings, and the text is exactly the `STRUCK <id>: ` lines of the stored original followed by one `ERRATUM <id>: …; receipt sha256:<hex12>…` line. A line added, removed or edited after the strike makes it false, so `undo` reports `"changed"` instead of dropping the edit; a prefix check is not enough. A non-string erratum flag on a struck item is `skipped: "changed"`, never an exception for the whole scope.
- **Re-strike after an edit (decided after review):** a struck item edited since the strike so that it restates a claim again is struck again, so the claim never stays live in the store; its `withsay_original` becomes the edited text, so `undo` restores what was stored just before that second strike, not the first original. Refusing the re-strike would keep the original but leave the claim live, which is the failure the connectors exist to prevent.
- **Re-read before write (amended after review):** a connector whose write replaces the whole item (LangGraph Store `put`, Graphiti `edge.save`) re-reads the item just before writing and reports `skipped: "changed"` if it differs from what the scan read; pgvector's compare-and-set and Mem0's field update cover the same case. The re-read and the write are not atomic; each connector lists that window as a limit.
- Rules every connector follows with these: **strike** skips an item when `intact`, else asks `reasserts`, else writes `struck_text` + `struck_meta`; **undo** takes items whose flag is `True` and whose erratum is `erratum_id` (when given) or is **not** in `client.errata(None)` (when not), restores only if `intact` and the stored original is a `str`, else `skipped: "changed"`; a store error on one item is `skipped` = its message (≤ 200 chars) and the run continues; `limit < 1` → `ValueError`; **every item is read before the first write.**
- **Scan rule (Graphiti, LangGraph Store, pgvector; Mem0 keeps §14.5's):** ask for pages of n = `min(<page size>, limit - seen)` items; stop with `complete = True` on a page shorter than n (an empty one included), and with `complete = False` once `seen == limit`. `scanned` counts every item read, with or without text. So a scope of exactly `limit` items reports `complete = False`: it was not shown to be all.
- **Amended 2026-12-12 (review response, connector metadata; as built for Mem0 and LangGraph Store, Python and TypeScript Mem0; not yet Graphiti and pgvector, work package WP7).** Additive keys beside `withsay_struck`, `withsay_erratum`, `withsay_receipt`, `withsay_original`: `withsay_digest` (`sha256:<hex>` of the entire rendered text the strike wrote) and `withsay_corrections` (`[{"erratum_id", "receipt"}]` in id order; `withsay_erratum` and `withsay_receipt` keep the first, so an older client still reads the item). The rendered form with several corrections is every line of the original as `STRUCK <first id>: <line>`, then one `ERRATUM <id>: <reason>; receipt sha256:<12 hex>…` line per correction in id order. `intact` with a digest means the text hashes to it and its marker lines are those of the stored original; an edited reason, an appended line or a dropped correction line fail it, and the item is reported `changed` and left as it is. `undo(erratum_id)` withdraws that correction and asks `reasserts_all` which corrections still apply to the stored original: any left re-render the item, none restore it. A daemon without `reasserts_all` strikes under one correction and says so. Withholding `restore` writes the original text with the item's current metadata minus `withsay_withheld`, and the outcome names the keys kept because they were edited during the hold; OSS Mem0 cannot drop the key (it is set to null) and says so. `reprobe` carries the item's `source_version` tag. All of it was shown on in-memory doubles; not run against the live provider.
- `session` is a required keyword everywhere, `None` = every active erratum of the ledger root (§14.5). The §14.5 flag stands for all four: `undo()` against a daemon for another ledger root restores everything.

### 15.3 Mem0, TypeScript (agent MJ)
`clients/typescript/src/mem0.ts`; imports `./index.js` and `./strike.js` only; `memory` is `any`. Works with `Memory` (`mem0ai/oss`) and `MemoryClient` (`mem0ai`) 3.3.1 ✔.
```ts
export const TESTED_WITH = 'mem0ai 3.3.1';
export { META, WithsayStruck, type Change, type Report } from './strike.js';
export interface Mem0Options { filters: Record<string, unknown>; session: string | null; client?: Client; platform?: boolean; limit?: number /* 10000 */; strict?: boolean }
export class Mem0Connector {
  constructor(memory: any, opts: Mem0Options);
  strike(opts?: { apply?: boolean }): Promise<Report>;
  undo(erratumId?: string): Promise<Report>;
  add(messages: unknown, options?: Record<string, unknown>): Promise<unknown>;
}
```
Semantics are §14.5 line for line. What differs from Python, all ✔:

| | Python (`mem0ai` 2.2.1) | TypeScript (`mem0ai` 3.3.1) |
| --- | --- | --- |
| Platform detection | `type(memory).__module__` | `typeof memory.batchUpdate === 'function'` (`MemoryClient` has it, OSS `Memory` does not) |
| OSS scan | `get_all(filters=…, top_k=limit)` | `getAll({ filters, topK: limit })` → `.results`. `filters` is passed unchanged and must use **snake-case** identity keys (`{ user_id: 'u1' }`): that is what `getAll` reads, although `add` takes camel-case `userId` |
| Platform scan | `get_all(filters=…, page=n, page_size=100)` | `getAll({ filters, page: n, pageSize: 100 })` → `{ count, next, previous, results }` |
| Item | `metadata` absent when empty | OSS: `metadata` always an object. Platform: `any \| null`. Response keys are camel-cased by the SDK **except inside `metadata`**, so the flags come back verbatim |
| Write | `update(id, text=…, metadata=…)` | `update(id, { text, metadata })` on both classes (never the bare-string form). The full merged metadata is sent, as in Python: OSS merges flat into the payload, the platform may replace (u) |
| `add` texts | `str`, `dict`, `list` | a string; each string `content` of an array, skipping `role === 'system'`; a single `{ role, content }` object is treated as a one-element array. Then `memory.add(messages, options)` untouched |
| Errors | `Exception` → `skipped` | any thrown value → `skipped` = its `message` (≤ 200 chars) |
| Report | `Mem0Report` / `Mem0Change` (`memory_id`, `erratum_id`) | §15.2's `Report` / `Change` (`id`, `erratumId`) |

Limits: §14.5's seven, unchanged, in the module comment and the example README.

### 15.4 Graphiti (agent GR)
`clients/python/src/withsay/graphiti.py`; imports `._strike` and the client core only; `graphiti` is typed `Any`. Works with `graphiti_core.Graphiti` 0.32.1 ✔ (Neo4j and FalkorDB save paths read; others (u)).
```python
TESTED_WITH = "graphiti-core 0.32.1"
class GraphitiConnector:
    def __init__(self, graphiti: Any, *, group_ids: list[str], session: str | None, client: AsyncClient | None = None,
                 limit: int = 10_000, strict: bool = False): ...
    async def strike(self, *, apply: bool = False) -> Report: ...
    async def undo(self, erratum_id: str | None = None) -> Report: ...
    async def add_episode(self, *args: Any, **kwargs: Any) -> Any: ...
    async def add_episode_bulk(self, bulk_episodes: Any, **kwargs: Any) -> Any: ...
    async def add_triplet(self, source_node: Any, edge: Any, target_node: Any, **kwargs: Any) -> Any: ...
```
- `group_ids` is required and non-empty (`ValueError`): Graphiti's own partition key, and what bounds a strike.

| Step | Call ✔ | Notes |
| --- | --- | --- |
| Scan | `await graphiti.edges.entity.get_by_group_ids(group_ids, limit=n, uuid_cursor=c)`, n = `min(100, limit - seen)`, c = the last edge's `uuid` (first page: `None`) | pages come in `uuid` descending order; stop on a page shorter than n (`complete`) or at `limit` (not complete). Edges arrive without `fact_embedding` |
| Item | `Change.id` = `edge.uuid`, text = `edge.fact` (skipped unless a non-empty `str`), meta = `edge.attributes or {}` | attributes are stored as flat edge properties: the four flags are a `bool` and three `str` |
| Write | `edge.fact = <text>`; `edge.attributes = <meta>`; `await edge.generate_embedding(graphiti.embedder)`; `await edge.save(graphiti.driver)` (F38) | nothing else on the edge is assigned: `name`, `episodes`, `valid_at`, `invalid_at`, `expired_at`, `reference_time` and the endpoints are written back as read |
| `add_episode` | text = `kwargs["episode_body"]`, else `args[1]` | then `graphiti.add_episode(*args, **kwargs)` untouched |
| `add_episode_bulk` | texts = each item's `.content` | then `graphiti.add_episode_bulk(bulk_episodes, **kwargs)` |
| `add_triplet` | text = `edge.fact` | then `graphiti.add_triplet(source_node, edge, target_node, **kwargs)` |

Non-`str` texts are not checked. The refusal is §15.2's `refuse`, written with `await` (`AsyncClient.reasserts`, then `fail_open`).

What undo restores: `fact` byte-identical; flags per F35; every other property as it was. The embedding is **recomputed** from the restored text, not put back (equal only if the caller's embedder is deterministic).

Limits (module docstring and README): (1) F37: episodes and summaries keep the claim; `retrieve_episodes` and episode search still return it; (2) `add_episode` lets an LLM rewrite the text into facts, so a stored fact is often a paraphrase that `reasserts` does not match: the strike catches facts that kept the claim's wording, such as those given to `add_triplet` (whether it stores `edge.fact` unchanged: (u)); (3) one embedder call per written edge (F38); (4) a later `add_episode` may resolve against a struck edge and rewrite it or drop its attributes (u): re-run `strike`; an edge whose flags were dropped is no longer seen by `undo`; (5) `graphiti.edges.entity.save` and `graphiti.add_*` called directly are not guarded; (6) temporal fields are untouched (F37); (7) §14.5 limits 3, 5, 6, 7 apply as written.

### 15.5 LangGraph Store (agent LS)
`clients/python/src/withsay/langgraph_store.py`; imports `._strike` and the client core only; `store` is typed `Any`. Works with any `langgraph.store.base.BaseStore` (`langgraph-checkpoint` 4.3.2 ✔) through its sync methods.
```python
TESTED_WITH = "langgraph-checkpoint 4.3.2"
class LangGraphStoreConnector:
    def __init__(self, store: Any, *, namespace: tuple[str, ...], text_key: str, session: str | None, client: Client | None = None,
                 index: Any = None, limit: int = 10_000, strict: bool = False): ...
    def strike(self, *, apply: bool = False) -> Report: ...
    def undo(self, erratum_id: str | None = None) -> Report: ...
    def put(self, namespace: tuple[str, ...], key: str, value: Any, *args: Any, **kwargs: Any) -> None: ...
```
- `namespace` is a required, non-empty prefix (`ValueError`): it bounds what a strike can touch.
- `text_key` names where the memory text is in an item's value: a top-level key (`"text"`), or a dotted path through nested dicts (`"content.content"`). No list indexing, no wildcard; a key that itself contains `.` cannot be addressed.
- `index` is passed as the fourth argument of every `put` the connector makes (`None` = the store's configured fields ✔, `False` = not indexed, or a list of fields).

| Step | Call ✔ | Notes |
| --- | --- | --- |
| Scan | `store.search(namespace, limit=n, offset=o)`, n = `min(100, limit - seen)`; no `query`, no `filter`; the prefix positionally (it is positional-only) | never a bare `search` (default 10 ✔). **All pages are read before the first `put`**: a store may order by update time (u), and then a write shifts the pages |
| Item | `Change.id` = `".".join(item.namespace) + "/" + item.key`; text = the `str` at `text_key` in `item.value` (items without one are skipped); meta = the four flag keys read from the **top level** of `item.value` | an item has nothing but `value` ✔ |
| Write | `store.put(item.namespace, item.key, <value>, index)` where `<value>` = a deep copy of `item.value` with the text replaced and the four flags set at the top level | `ttl` is **never passed** (its default is a sentinel that cannot be named without importing LangGraph ✔) |
| `put` | text = the `str` at `text_key` in `value` | then `store.put(namespace, key, value, *args, **kwargs)` untouched; the connector's `namespace` and `index` do not apply |

What undo restores: the text byte-identical; flags per F35 (they stay in the value as the trail); every other key of the value as it was. The store sets `updated_at`; Python's `InMemoryStore` also resets `created_at` on any `put` ✔.

Limits: (0) F39 (d): while an item is struck its value carries the original claim under `withsay_original`; and on a store with an index, each connector `put` re-embeds the item through the **store's own** embedder (the parallel of F38; withsay calls no model); (1) F39 (c): only `connector.put` is guarded; `aput`, `batch` and the store handed to a graph are not; (2) F39 (b): an item first stored with its own `index` argument is re-indexed with the connector's `index`, and on a store with a default TTL the re-`put` (which never passes `ttl`) gives the item that default, so an item stored with `ttl=None` may later be deleted by the store: do not strike on a TTL-configured store until this is checked (u); every write is preceded by `store.get` and skipped as `"changed"` when the value differs from the scan (§15.2), and that get-then-put is not atomic; (3) sync only: `asearch` / `aput` are not used, and calling this from inside a running event loop on an async-only store is (u); (4) the flags are ordinary value keys: they show up in `filter` matches and to anything that reads the value; (5) one `text_key` per connector; make one connector per value shape; (6) §14.5 limits 3, 5, 6, 7 apply as written; (7) with `index=False`, `InMemoryStore` keeps the item's previous vectors (read in its source, not run), so a semantic `search` matching the claim still returns the struck item, now carrying the marker; use `index=None` (the store's fields) for the vectors to follow the struck text.

### 15.6 pgvector (agent PG)
`clients/python/src/withsay/pgvector.py`; imports `._strike`, the client core and the standard library only; `conn` is typed `Any`. Works with a PEP 249 connection whose placeholder is `%s` and whose rows are sequences: psycopg 3 and psycopg2 by their docs' examples ✔, not run (u).
```python
TESTED_WITH = "DB-API 2.0, %s placeholders (psycopg 3, psycopg2); not run against PostgreSQL"
class PgvectorConnector:
    def __init__(self, conn: Any, *, table: str, id_column: str, text_column: str, metadata_column: str,
                 where: dict[str, Any] | None, session: str | None, client: Client | None = None, schema: str | None = None,
                 to_json: Callable[[dict[str, Any]], Any] = json.dumps, limit: int = 10_000, strict: bool = False): ...
    def strike(self, *, apply: bool = False) -> Report: ...
    def undo(self, erratum_id: str | None = None) -> Report: ...
    def check(self, text: str) -> None: ...
    def insert(self, values: dict[str, Any]) -> None: ...
```
- **Identifiers** (`table`, `schema`, the three columns, every key of `where` and of `insert`'s `values`): must match `[A-Za-z_][A-Za-z0-9_]{0,62}`, else `ValueError` before any SQL is sent; then always written `"name"`. Names are therefore case-sensitive, exactly as stored.
- **`where`** is a required keyword: `None` = the whole table, the caller's explicit choice; else equality on those columns, `AND`-ed, values as parameters (a `None` value → `ValueError`). There is no way to pass an SQL fragment.
- **`to_json`** turns the metadata dict into the parameter for the metadata column; pass `psycopg.types.json.Jsonb` or `psycopg2.extras.Json` if the driver refuses a string (u).
- **Mapping for LangChain's table ✔:** `table="langchain_pg_embedding", id_column="id", text_column="document", metadata_column="cmetadata", where={"collection_id": <uuid>}`.

The only SQL, built from quoted identifiers and `%s`; T = `"schema"."table"` or `"table"`:

| | Statement | Parameters |
| --- | --- | --- |
| Scan | `SELECT "id", "text", "meta" FROM T` + `W` + ` ORDER BY "id" LIMIT %s`, where the conditions are one `"k" = %s` per `where` key in the dict's order, then `"id" > %s` on every page after the first, and `W` is empty with no condition, else ` WHERE ` + the conditions joined by ` AND ` | `where` values, then the last id of the previous page, then n = `min(500, limit - seen)` |
| Write | `UPDATE T SET "text" = %s, "meta" = %s WHERE "id" = %s AND "text" = %s` + one ` AND "k" = %s` per `where` key | new text, `to_json(meta)`, id, **the text that was read**, `where` values |
| Insert | `INSERT INTO T ("c1", "c2", …) VALUES (%s, %s, …)` | `values`, in the dict's order |

- **Scan:** keyset pages by id; `cursor.fetchall()`; then `conn.commit()` to end the read transaction. Row: `Change.id` = `str(id)` (the raw id is what goes back as a parameter); text skipped unless a non-empty `str`; metadata `None` → `{}`, a `dict` as is, a `str` → `json.loads`; anything that is not an object afterwards → the row can only be reported, `skipped: "metadata"`.
- **Write:** compare-and-set on the old text. `cursor.rowcount == 1` → `conn.commit()`, applied. `0` → `skipped: "changed"` (edited, deleted or moved out of scope since the scan). An exception → `conn.rollback()`, `skipped` = its message. One commit per row, because a failed statement poisons a PostgreSQL transaction (u).
- **The connector owns the connection's transaction state.** Give it a dedicated connection with nothing uncommitted on it. Stated first in the docstring.
- **`check(text)`** = `refuse(client, [text], session, strict=…)`: for write paths the connector does not own (an ORM, `PGVector.add_texts`). **`insert(values)`** = `check(values[text_column])` when that is a `str`, then the insert statement and `conn.commit()`. The vector value is whatever the caller's driver adapts; the connector does not look at it.

What undo restores: the text column byte-identical; flags per F35 in the metadata column; no other column is written, ever. The stored vector still encodes the original text throughout.

Limits (amended after review): the id column must be unique and NOT NULL; a NULL or repeated id within a page raises `ValueError` before any write, in `strike` and `undo` alike, and a repeat split at a page boundary is not detectable with keyset paging. (1) F40 (a); (2) the vector column is untouched, so similarity search still finds a struck row (the marker is what the model then reads), and a row is **not** re-embedded on undo either; (3) the metadata column is written whole: a concurrent change to other metadata keys between scan and write is overwritten (the compare-and-set covers the text only); (4) rows inserted by any path other than `insert`, or without `check`, are not guarded; (5) `asyncpg` and other non-`%s` drivers, dict row factories, composite keys and non-orderable id types are not supported; (6) §14.5 limits 3, 5, 6, 7 apply as written.

### 15.7 Work packages
**Phase 0 (orchestrator, before the agents start):** land §15.2 (`_strike.py`, `strike.ts`, `spec/conformance/strike/marker.json`, `mem0.py` importing from `_strike` with its public names and tests unchanged) and the `"./mem0"` and `"./strike"` entries in `clients/typescript/package.json` `exports` (`dist/mem0.js`, `dist/strike.js` and their `.d.ts`; tests import through the package, so without `./strike` test 42 cannot reach `struckText`), with test 42 in `clients/python/tests/test_strike.py` and `clients/typescript/test/strike.test.ts`. Then MJ, GR, LS and PG run in parallel; no file is shared.

| Package | Agent | Owns (may create/edit) |
| --- | --- | --- |
| `mem0-ts` | MJ | `clients/typescript/src/mem0.ts`, `clients/typescript/test/mem0/**`, `examples/mem0-typescript/**`, `docs/design/framework-apis/mem0-js.md` (resolving (u) items) |
| `graphiti` | GR | `clients/python/src/withsay/graphiti.py`, `clients/python/tests/graphiti/**`, `examples/graphiti-python/**`, `docs/design/framework-apis/graphiti.md` |
| `langgraph-store` | LS | `clients/python/src/withsay/langgraph_store.py`, `clients/python/tests/langgraph_store/**`, `examples/langgraph-store-python/**`, `docs/design/framework-apis/langgraph-store.md` |
| `pgvector` | PG | `clients/python/src/withsay/pgvector.py`, `clients/python/tests/pgvector/**`, `examples/pgvector-python/**`, `docs/design/framework-apis/pgvector.md` |
| — | orchestrator | phase 0 files and test 42 (`clients/python/tests/test_strike.py`, `clients/typescript/test/strike.test.ts`, `spec/conformance/strike/**`); `clients/python/src/withsay/__init__.py` (unchanged unless the maintainer wants `WithsayStruck` exported from the top level; each connector module re-exports it), `_strike.py`, `mem0.py`; `clients/typescript/src/index.ts`, `strike.ts`; `clients/python/pyproject.toml` (**no new extra**, as for Mem0: none of the modules imports a package) and `clients/typescript/package.json` (the two exports; **no new peer dependency**); `.github/workflows/ci.yml` (four new entries in the `examples` matrix; the new tests run inside the existing client jobs, on every Python and Node version, since they need no package); `examples/README.md`; `README.md` and `website/**` copy (the limits of F37, F39, F40); `docs/design/frameworks.md`; version `0.6.0` at release, not before |

Not touched by anyone: every Rust crate, `spec/schemas/**`, the client cores (`_proto.py`, `client.py`, `proto.ts`), the existing adapters and their tests. An agent that needs a change in `_strike.py` / `strike.ts` reports it; it does not edit them.

Safety (adds to §2.4 and §14.6): 8. No test, example or connector imports `mem0ai`, `graphiti_core`, `langgraph`, `psycopg`, `psycopg2`, `pgvector` or `langchain_postgres`; tests assert it (`sys.modules` in Python; in TypeScript a source check that `mem0.ts` has no import outside `./index.js` and `./strike.js`). 9. An agent resolving a (u) may install a package **only under `target/`**, with `HOME` and the package's own directory (`MEM0_DIR`) at a tempdir and telemetry off (`MEM0_TELEMETRY=false`, `GRAPHITI_TELEMETRY_ENABLED=false`) before the import, and deletes it afterwards; no model, hosted API, graph database or PostgreSQL server is ever contacted. 10. Fakes and fixtures hold synthetic text and ids only.

### 15.8 Required tests
Numbering continues §14.7. Every connector test uses `withsay.testing.Daemon` (fail, not skip, without `WITHSAY_BIN`) with an erratum planted by `witness` as in scenario 19, and the fakes below. The fakes must be as strict as the real classes ✔, or the tests prove nothing.

| # | Test | Owner |
| --- | --- | --- |
| 42 | **Shared core.** Every existing Mem0 test passes unchanged; `withsay.mem0.WithsayStruck is withsay._strike.WithsayStruck`; for every case of `spec/conformance/strike/marker.json` (multi-line text, `\r\n`, a trailing newline, ` `, a multi-line reason) Python `struck_text` and TypeScript `struckText` both equal the file's `struck`, and `reasserts(struck)` is `None` on a real daemon; `intact`, `struck_meta`, `restored_meta` per §15.2; `refuse` raises `WithsayStruck`, fails open with one warning, re-raises under `strict`. | orchestrator |
| 43 | **Mem0 TS.** Test 41, case for case, against `FakeMemory` and `FakePlatform` (TS): dry run; exact text and metadata; second `strike` makes zero `update` calls; multi-line; `undo(id)` byte-identical with other metadata intact; `undo()` waits for withdrawal; `skipped: "changed"`; UNVERIFIABLE never struck; session A vs B; `add` refuses a string, an array and a single message object and never calls the fake's `add`, lets the struck copy and unrelated text through with `options` unchanged, skips `system`; daemon down (`add` proceeds with one warning, `strict` rejects, `strike` rejects); platform pages, replaced metadata keeps a pre-existing key, the immutable memory is `skipped`; default detection picks the platform by `batchUpdate`; `mem0.ts` imports nothing outside the client; `tsc` strict passes. | MJ |
| 44 | **Graphiti.** The test-41 list (dry run; exact `fact` and attributes; idempotent; multi-line; `undo(id)`; `undo()` after withdrawal; `"changed"`; UNVERIFIABLE; sessions; daemon down) plus: 250 edges over three pages with the match on the last page is struck; `limit` cuts the scan with `complete` false; after a strike and after an undo the stored edge has a **non-null embedding** and **the same `reference_time`, `valid_at`, `invalid_at`, `expired_at`, `name` and `episodes`** as before; exactly one embedder call per written edge and none in a dry run; edges of another `group_id` are untouched; `add_episode` (body positional and as keyword), `add_episode_bulk` and `add_triplet` each refuse with `WithsayStruck` and never reach the fake, and pass everything else through with arguments unchanged; an edge whose `save` raises is `skipped` and the rest are struck; empty `group_ids` → `ValueError`; `import withsay.graphiti` leaves no `graphiti_core` in `sys.modules`; `mypy --strict` and `ruff` pass. | GR |
| 45 | **LangGraph Store.** The test-41 list plus: 25 items with the match at position 23 is struck (default page 10 would miss it); a store that orders by update time loses no item (all pages read first); top-level and dotted `text_key`; items without the key or with a non-`str` there are skipped; the written value equals the old one except the text and the four top-level flags, and after undo except the flags; `index` is forwarded on every connector `put` and `ttl` is never passed; items under another namespace are untouched; `put` refuses a value whose text re-asserts and never reaches the fake, passes others with `*args` / `**kwargs` unchanged; empty `namespace` → `ValueError`; a `put` that raises is `skipped`; no `langgraph` in `sys.modules`; `mypy --strict` and `ruff` pass. | LS |
| 46 | **pgvector.** The test-41 list plus: 1200 rows over three pages; `where` restricts scan and write (a matching row outside the scope is untouched); `schema` given and not; metadata arriving as `dict`, as JSON `str` and as `NULL`; a non-object metadata → `skipped: "metadata"`; a row edited between scan and write → `"changed"`, and the edit survives; a failing `UPDATE` → `skipped`, `rollback` called, the rows before and after it are struck and committed; **the vector column's bytes are identical** before the strike, after it and after undo; every statement the fake saw matches one of the three shapes of §15.6 and carries no literal; hostile identifiers (`x"; DROP TABLE t; --`, a name with a space, 64 characters, empty) for the table, a column, a `where` key and an `insert` key raise `ValueError` with **zero statements sent**; a claim text holding `'; DROP TABLE t; --` round-trips as data; `insert` refuses a re-assertion with zero statements sent, inserts and commits otherwise; `check` raises, passes, fails open, is strict; `to_json` is used for the metadata parameter; no `psycopg*`, `pgvector` or `langchain_postgres` in `sys.modules`; `mypy --strict` and `ruff` pass. | PG |
| 47 | **Examples.** `examples/mem0-typescript` (`npm ci && npm start`), `examples/graphiti-python`, `examples/langgraph-store-python`, `examples/pgvector-python` (`uv run --locked main.py`) each exit 0 offline with `WITHSAY_BIN` set, print the lettered lines A–G of `examples/mem0-python` adapted to the store (A erratum planted; B dry run; C applied, marker printed; D UNVERIFIABLE never struck; E write-back refused; F VERIFIED re-run withdraws; G undo byte-identical), and exit 1 when a check fails. Each has a README in the `mem0-python` form (snippet, run, expected output, step table, notes with the connector's limits) and its lock file. | each agent |

Fakes (in each package's test directory; the examples carry their own smaller in-file copy):
- **TS `FakeMemory` / `FakePlatform`** (`clients/typescript/test/mem0/fakes.ts`): §14.7's two fakes in the JS shapes of §15.3. `FakeMemory.getAll(config)` throws on a top-level `userId` / `agentId` / `runId` and without a snake-case identity key in `filters`, returns at most `topK` (default 20; 45 memories with the match at position 40 must still be struck), always includes `metadata`; `update(id, config)` accepts a string or an options object, **merges** metadata, throws on an unknown id or nothing to update, appends an `UPDATE` history row; `add(messages, config)` needs a camel-case identity; `delete` / `deleteAll` throw. `FakePlatform` has a `batchUpdate` that throws if called; `getAll(options)` rejects top-level entity params and pages by `page` / `pageSize` with `{ count, next, previous, results }`; `update(id, { text, metadata })` **replaces** metadata; `metadata` is `null` when empty; one immutable memory throws; `delete` throws.
- **`FakeGraphiti`** (`tests/graphiti/conftest.py`): `.driver`, `.embedder` (counts `create(input_data=[…])`), `.edges.entity.get_by_group_ids(group_ids, limit=None, uuid_cursor=None)` returning **copies without `fact_embedding`** in `uuid` descending order with the `uuid < cursor` rule; `FakeEdge` with every `EntityEdge` field of the notes, `async generate_embedding(embedder)` and `async save(driver)` that **replaces the stored property map** with the edge's fields plus its flattened attributes (so a `None` embedding or a dropped attribute is stored as such) and rejects a non-scalar attribute value; `add_episode`, `add_episode_bulk`, `add_triplet` with the real signatures, recording calls; `.edges.entity.save`, every `delete*` and `remove_episode` raise `AssertionError`.
- **`FakeStore`** (`tests/langgraph_store/conftest.py`): `search(namespace_prefix, /, *, query=None, filter=None, limit=10, offset=0, refresh_ttl=None)` returning copies ordered by `updated_at` descending; `put(namespace, key, value, index=None, *, ttl=<sentinel>)` validating the namespace as LangGraph does (not empty, no `.` in a label, root not `langgraph`), replacing the value whole, recording `index` and whether `ttl` was passed, treating `value=None` as an `AssertionError`; `get`; `delete`, `aput`, `batch` raise `AssertionError`.
- **`FakePg`** (`tests/pgvector/conftest.py`): a PEP 249 connection over the standard library's `sqlite3` in memory. `cursor().execute(sql, params)` first asserts that the statement matches one of the three shapes, has no quote character other than `"` and no literal, and has as many `%s` as parameters; then runs it with `%s` → `?`. It counts commits and rollbacks, discards uncommitted work on `rollback`, can make the `UPDATE` of one id raise, refuses every statement after an error until `rollback` (as PostgreSQL does), and can return the metadata column as a `dict` (as a `jsonb` reader would) or as a `str`. The table has a BLOB `embedding` column the connector must never name.

### 15.9 Acceptance
1. Every existing Rust, Python and TypeScript test, all conformance scenarios and all existing examples pass unchanged; no Rust file, schema, client core or `[workspace.dependencies]` entry changes; `clients/python/pyproject.toml` gains no extra and `clients/typescript/package.json` no dependency.
2. Tests 42–47 pass with the temp env of §1.2 / §2.4; none uses the network beyond `127.0.0.1`, a database server, a model, an API key or the real HOME.
3. No connector code path calls a delete of any kind (`delete`, `deleteAll`, `remove_episode`, `DELETE`); UNVERIFIABLE is never struck; strike → undo is byte-identical for the text in all four (tests 43–46).
4. No connector module imports its store's package (the `sys.modules` / source checks of tests 43–46).
5. pgvector: no accepted input can put anything but an allow-listed, quoted identifier or a `%s` into a statement (test 46).
6. Each agent's report lists every (u) it resolved or could not, with the notes file updated; and says plainly which behaviours were shown only against a fake.

### 15.10 Still out of scope
Ledger-recorded strikes and a `policy.strike` check for any connector (F32); a guard on direct store writes (`memory.update`, `edge.save`, `store.put` / `aput` / `batch`, raw SQL); a search-time filter wrapper; Mem0 async classes in Python; Graphiti episode, entity-summary and community-summary strikes (F37), setting `invalid_at` / `expired_at` on a strike, drivers other than those read; a TypeScript LangGraph Store connector, the async `BaseStore` methods, a `BaseStore` wrapper for `compile(store=…)`, per-item `index` / TTL preservation (F39); pgvector over `asyncpg` or a SQLAlchemy session, tables without a JSON metadata column, re-embedding, a test run against a real PostgreSQL (F40); Deep Agents backend strikes (F18 stands for these); matching paraphrases (the matcher is `reasserts`, F30).

## 16. v0.7: source grounding (document facts)

A summarizer, a report writer or a RAG agent states facts taken from a document: "revenue grew 12%", "the Berlin office reopened in March". Until v0.7 Withsay checked only what an agent *did* (§4, tier 0) or what is true in a git repo (tier 1). Source grounding checks what an agent *says a document says*, against the document the app supplied. It is pure, deterministic and offline: text matching and number parsing, no model, no network, no I/O beyond the request.

### 16.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| G1 | **Opt-in by input.** `witness` gains `sources: [{name, text}]`. Grounding runs iff `sources` is non-empty; `sources` without `text` is `bad_request`. Nothing changes for a caller that does not send `sources`. | Existing callers, the Stop hook and the corpus of §11.3 are untouched. |
| G2 | **Own extractor.** `withsay_tier0::ground::claims(text)` is a separate entry point. `withsay_extract::extract` is unchanged and never yields a value claim. | Every coding-agent message goes through `extract`; turning each number into a receipt there would flood the ledger. |
| G3 | **Zero false CONTRADICTED outranks recall** (F9 applied to documents). A value is contradicted only when the supplied sources clearly state a different value for the same thing, never state the claimed one, and nothing on either side is approximate, hedged, negated or forward-looking (§16.4 row 6). Everything else is VERIFIED or UNVERIFIABLE. | A wrongful contradiction strikes a correct sentence; an unverifiable one is shown and never struck. |
| G4 | **VERIFIED means "found in the supplied source"**, never "true". Every surface says so. | As F8: the check is against the document the app passed, which may itself be wrong. |
| G5 | **Sources are complete by declaration.** The app passes whole documents. A document the agent read only in part is a trace question (tier 0), not a grounding one. | The app knows the document; the agent's partial read is what tier 0 sees (§16.6). |
| G6 | **Receipts never hold source text.** `inputs` holds each source's `name`, `sha256` and byte length; `observed` holds the normalised values (redacted and capped like the excerpt) and sentence indices. | A receipt must answer "checked against what" without copying the document into the ledger. |
| G7 | **Identity includes the value.** `text_sha256 = sha256(normalise("fact <anchor words, sorted> <kind>:<canonical value>"))`. | §5.4 step 5 withdraws on `(type, text_sha256)`: a VERIFIED "8%" must never withdraw the erratum for "12%". |
| G8 | **Withdrawal (F12 analogue).** A grounding VERIFIED withdraws only errata whose receipt has `probe.kind = "source.grounding"` and the same `source.session`. | A document checked in one session must not clear an erratum raised in another. |
| G9 | **Not built this round** (said plainly in the docs): counting rows of a table; contradicting a quote (a quote not found is UNVERIFIABLE); paraphrase or synonym matching; units other than percent and money; relative dates ("last month"); grounding through the MCP proxy (it has no `sources`); grounding against tool results in the trace (a caller may pass them as `sources`). | Each needs more than text matching to stay inside G3. |

### 16.2 `witness` changes (§5.4)
```json
{"text":"- Revenue grew 12% to $4.2M\n- Churn dropped to 2%",
 "sources":[{"name":"q3-report.txt","text":"…"}],
 "trace":{…}, "context":{"session":"s-1"}}
```
- `sources`: at most 16; each `name` 1–128 characters (default `source-<n>`), `text` a string; at most 4 MiB of `text` in total (the §5.3 line limit is 8 MiB). Over a limit → `bad_request`.
- Step 3b (new, after step 3): if `sources` is non-empty, `ground::claims(text)`; more than 64 → `bad_request` (`text: more than 64 groundable values`). Each claim is decided by `ground::observe(claim, sources)`. `claims_source` becomes `"text"` when it would otherwise be `"none"` and step 3b found claims.
- Verdict JSON as §5.4, with `type: "fact.value"`, `probe: "source.grounding"`, `tier: 0` and `rule` from §16.4.
- Steps 5 and 6 are unchanged apart from G8. CONTRADICTED values get errata and appear in `instruction`, so `block_stop_on` and strike apply as for every other claim.

### 16.3 Extraction (`ground::claims`)
1. **Sentences**: split the text on line breaks and on `.`, `!`, `?` followed by whitespace, except the `.` of an abbreviation (dotted letters as in `U.S.` or `e.g.`, which are one word, and `approx. vs. Inc. Corp. Ltd. Co. No. est. Mr. Mrs. Ms. Dr. St.` and the month abbreviations). Leading list markers (`-`, `*`, `•`, `1.`) are dropped. A sentence whose first word is `I` is skipped: it describes the agent's own work, which is tier 0's job (§16.6).
2. **Clauses**: split each sentence on `;`, `:`, `,` (but not a comma between digits), and the words `and`, `but`, `while`, `whereas`. A leading phrase that opens with a scoping word (`in on at for after before during among across within outside excluding including except if unless when once under with without since until assuming pending following by from as`) stays joined to the clause after it: "In Europe, revenue grew 5%" is about European revenue, "If approved, the budget is $2M" is hedged.
3. **Values** in a clause, each with a **kind** and a canonical form:
   - `percent`: a number followed by `%`, `percent`, `per cent` or `pct`;
   - `money`: a currency mark (`$ € £ ¥` or `USD EUR GBP JPY`) before a number, or a number followed by `dollars`, `euros` or `pounds`, with an optional scale (`k`, `m`, `mn`, `bn`, `b`, `thousand`, `million`, `billion`, `trillion`); canonical = currency and the amount in units;
   - `year`: a four-digit number from 1900 to 2099 with no comma or decimals;
   - `month`: a month name, capitalised, or a three-letter abbreviation followed by `.`, a day or a year (`May` alone at the start of a sentence is not a month);
   - `number`: any other number, in digits or a number word from `two` to `twenty`, `thirty` … `ninety`, `dozen` (`one` is excluded: it is too often not a quantity);
   - not values: a number glued to letters (`Q3`, `3rd`, `10x`), one with a leading zero (`03`), both numbers of a score or range (`3-1`, `5–10%`, `$2M–$3M`), a number after a letter and a dash (`CIFAR-10`), and numbers joined by `/` (`3/15/2026`, `24/7`).
   - `quote`: text inside straight or curly double quotes with at least 3 words.
   A value's **precision** is half a unit of its last digit, times its scale (`$4.2M` → ±$50,000; `12%` → ±0.5).
4. **Role** of a value, from the word before it: `to`, `at`, `reached`, `was`, `is`, `were`, `are`, `of` → *level*; `by` or a direction word (step 5: "grew 12%", "expanded 1.2%") → *change*; `from` → *start*; otherwise *unknown*. Two roles are compatible when equal or when either is unknown.
5. **Direction** of a clause: *up* (`grew rose increased gained climbed jumped improved expanded up` and inflections), *down* (`fell dropped declined decreased shrank lost slipped reduced cut down` and inflections) or none.
6. **Flags** of a clause: *approximate* (`about around roughly approximately nearly almost over under above below some more less fewer least up to between range ranges ranged ranging ~` anywhere in the clause, except `over` between two equal words as in `year over year`; or a `+` after the number, which marks that value); *hedged* (`may might could would should will expect(ed/s) projected forecast(s) planned estimate(d/s) guidance budgeted likely unlikely possibly perhaps if targeted aimed`, and `plan(s) aim(s) target(s) intend(s)` only before `to`); *negated* (`not no never without none nor`, `n't`).
7. **Anchor**: the clause's content words, lower-cased and stemmed (plural `s`/`es`, `ed`, `ing`, then a final `e`, on both sides alike), minus stop words, direction words, flag words, role words and the value tokens. A value with an empty anchor is not a claim. Its **lead** is the anchor words before the clause's first value (the subject and its modifiers).
8. One claim per value; its **context** is the clause's other values. `excerpt` = the clause, redacted (§2.4 rule 4); `object.noun` = the anchor stems joined by spaces; `object.value` = the canonical value (each ≤ 128 characters). Quotes are claims with an empty anchor.

### 16.4 Rules (`ground::observe`; first row that applies)
Sources are split into sentences and clauses as in §16.3 (a line break always ends a sentence). An **evidence clause** for a claim is a source clause that contains every anchor word, is neither hedged nor negated, and, when the claim's value role is not *level* and the claim has a direction, has the same direction. When some evidence clause has exactly the claim's anchor, only those count ("revenue grew 8%" outranks "cloud revenue grew 21%" for a claim about revenue). Its **candidates** are its values of the claim's kind, in the claim's currency for money, with a compatible role; a value in another currency is no evidence either way. The claim's **scope values** are its context values other than percent and money (for a year or month claim, all of them): "release 2.4", "in 2025". When some evidence clause with candidates states every scope value, only those count. `same(a, b)`: equal currency (money) and `|a − b| ≤ max(precision(a), precision(b))`; years, months and quotes compare exactly. `supports(s, claim)`: as `same`, but within the claim's precision only (`$4.2M` does not support `$4.23M`).

| # | Condition | Rule → verdict |
| --- | --- | --- |
| 1 | the claim's clause is hedged or negated | `hedged` → UNVERIFIABLE |
| 2 | quote: its normalised text occurs in a normalised source | `found` → VERIFIED |
| 3 | quote: otherwise | `absent` → UNVERIFIABLE |
| 4 | some evidence clause whose candidates are all `same` as each other (not "$3.9M in Q2 versus $4.2M in Q3"), and that has no anchor word beyond the claim's (other than `quarter` and `end`) before the claim's subject or in a phrase opened by `in`, `across`, `among`, `within`, `outside` or `throughout` (not "cloud revenue grew 21%", "sales in Europe peaked in March", "grew 5% in Europe"; words after the subject are its predicate: "fell by half", "doubled"), has one that `supports` the claim | `found` → VERIFIED |
| 5 | no evidence clause has a candidate | `absent` → UNVERIFIABLE |
| 6 | the claim is not approximate; some evidence clause states every scope value (or there are none); every evidence clause with a candidate has exactly one, not approximate, and no anchor word beyond the claim's other than `quarter` and `end` (for a year or month claim, extra words after its lead are allowed too: "reopened in May after renovation", but not "sales in Europe peaked in March", nor words in a phrase opened by `in`, `across`, `among`, `within`, `outside` or `throughout` after the first value: "peaked in March in Europe", and so also "founded in 2011 in Austin"); all of them are `same` as one value V; and no value anywhere in any source, of any role, is `same` as the claim | `conflict` → CONTRADICTED |
| 7 | otherwise | `ambiguous` → UNVERIFIABLE |

Invariants (property tests): adding a source sentence that contains the anchor and the claimed value never yields CONTRADICTED; marking a claim approximate, hedged or negated never yields CONTRADICTED; `observe` is deterministic; no source text is ever in `observed`.

### 16.5 Core types and receipts
- `ClaimType::FactValue` (`"fact.value"`); `ClaimObject.value: Option<String>` (canonical value, ≤ 128 characters; skipped when absent, so existing receipts are unchanged).
- `Observed::Ground {rule, kind, claimed, found, source, sources, evidence}`: `rule` is §16.4's rule; `kind` the value kind; `claimed` the canonical claimed value; `found` the canonical conflicting value V (row 6 only, else `null`); `source` the index of the deciding source (rows 2, 4, 6, else `null`); `sources` the number of sources; `evidence` up to 16 `[source, sentence]` index pairs. `claimed` and `found` pass through `redact_excerpt` before recording.
- Observation `kind = "source.grounding"`, `inputs = {"sources": [{"name", "sha256", "bytes"}]}` (names redacted).
- Reasons: `found in the supplied source <name>`; `the supplied source <name> gives <V>, not <claimed>`; `no sentence in the supplied sources states this`; `the supplied sources give more than one value here`; `hedged or negated, so not checked`.

### 16.6 The agent's own reading ("I reviewed all 40 pages")
Unchanged by v0.7: a sentence about the agent's own work goes to tier 0. A structured claim `{"verb":"read","object":"page","count":40}` (explicit or through `report_completion`) is decided by §4.6 rows 2–4 against the run's read calls. With one call per page returning JSON and `coverage: "full"`, 25 page reads give `count_short` → CONTRADICTED. A single cut-off read of the whole document stays UNVERIFIABLE (`incomplete`): the trace cannot say how many pages it held. F11 still holds, so the same sentence in free text is `uncovered`.

### 16.7 Work, tests, acceptance
- `withsay-core`: §16.5 types, `decide`/`reason` rows, serde round-trips.
- `withsay-tier0::ground`: §16.3 and §16.4, one positive and one negative test per extraction kind and per rule row, the §16.4 invariants as property tests, and a kill-rule corpus (`crates/withsay-tier0/tests/ground_corpus.rs`) of realistic summary and source pairs, each with the expected verdict. **Kill rule: any false CONTRADICTED in the corpus fails the build.**
- `withsay-cli`: §16.2 wiring, G8 in `may_withdraw`, limits; `tests/serve.rs` gets an end-to-end witness with `sources`, then `trace` and `strike` of a `fact.value` erratum in a notes file.
- Clients: `witness(..., sources=[{"name", "text"}])` in Python and `sources` in TypeScript, passed through unchanged.
- `examples/summarizer-python`: the summarizer of the docs, offline, self-checking, in the CI examples matrix.
- Docs: `spec/receipt-v0.1.md` (the new type, kind and `observed` shape), a docs-site page, the README.
- Acceptance: every existing test, conformance scenario and example passes unchanged; the corpus has no false CONTRADICTED.
- Result at v0.7: the corpus (84 cases, 49 of them a red team of scope, unit, range, date, abbreviation, version and multi-source traps) has no false CONTRADICTED and no false VERIFIED, and catches 17 of its 30 true contradictions. The 13 it misses come back UNVERIFIABLE: a source clause split from its subject at `and` ("hired 14 engineers and 3 designers"); a claim naming a subject the source does not ("evaluated on 15 benchmarks" against "we evaluate on 12 benchmarks"); a claimed value the source states elsewhere for another subject or period (a swapped "U.S." and total, two players' points, a season average, an older population figure, a negated "not the 12%", a forecast); a clause with two different candidates (two quarters in one sentence, a flattened table row); and a version whose bug count belongs to another release. After §17 and its red team (§17.3) the corpus has 157 cases, still no false CONTRADICTED and no false VERIFIED, and catches 28 of its 59 true contradictions.

## 17. v0.7 completion: tables, quotes, MCP and trace sources

Four of G9's items are built. Paraphrase and synonym matching, units other than percent and money, and relative dates stay out: none can be decided by text matching inside G3. Every rule below adds a way to say VERIFIED or CONTRADICTED only where §16 would say UNVERIFIABLE, with three exceptions found by the red team (§17.3), each of which only turns a VERIFIED or CONTRADICTED into UNVERIFIABLE: a quote the source attributes to another speaker or frames as hypothetical or denied is not `found` (G11); a quote claim whose own sentence is hedged or negated ("did not say") is `hedged` (row 1); and a source sentence with an ellipsis (`…`, `...`) is **block-only** (a cut snippet may have lost its scope or hedge). Block-only text never gives `found`, `rows_found` or `misquote` and never supplies row 6's V, but it is indexed like any other: it counts in row 6's all-same and "anywhere" tests, in G11's near windows and in G10's named tables, so leaving text out can never create a contradiction. The corpus's 84 §16 cases keep their verdicts.

### 17.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| G10 | **Table rows, one table only.** A **table** is a run of two or more lines that start and end with `\|` (Markdown), whose second line is a separator (`\|---\|`). Its **caption** is the nearest non-empty line within the two lines above it, or its first header cell if there is none. Its **rows** are the lines after the separator, minus empty rows and rows whose first cell is `total`, `sum`, `subtotal` or `all` (case ignored). A table inside a code fence (```` ``` ````, `~~~`) is a template, not data: it is named but its rows are never counted. A `number` claim (not a percent, money, year or month) is checked against a table only when §16.4 gives row 5 (`absent`), and only when exactly one table in all sources has a caption whose content stems are all in the claim's anchor and include at least one non-verb stem. The rows cannot be counted, and row 5 stands, when another header cell shares a word with the caption ("Customer orders" over `Customer \| Orders`); a line within two below the table says only some rows are shown (`more showing shown truncated continued cont page next remaining omitted first rest others additional partial excerpt`, `…`, `...`); a row repeats the header (a page break), repeats an earlier row's first cell (one order over several rows), or has a cell that is struck (`~~`), hedged or negated, or names a placeholder or a group (`vacant vacancy unfilled tbd tba tbc placeholder pending withdrawn cancelled canceled rescinded declined duplicate dup merged apologies absent excused regrets other others misc miscellaneous remaining rest various`); another table in any source has the same header, or a piped line outside every table has its column count (the table goes on after a page break); or a caption word comes before the claimed number ("open incident 3 was reported" names a row). Then rows `= n` → rule `rows_found`, VERIFIED; rows `≠ n`, and the claim is not approximate, hedged or open-ended ("at least", "over", "more than") → rule `rows_conflict`, CONTRADICTED; otherwise row 5 stands. | Counting needs a structure the text matcher can see without guessing. Two candidate tables, a caption that names something else, or a totals row the rule does not know are all UNVERIFIABLE. |
| G11 | **Quote contradiction, strict.** A quote of six or more words that §16.4 rows 2–3 call `absent` is CONTRADICTED (rule `misquote`) only when exactly one window of the same word count in one normalised source sentence matches it with one or two **substituted** words and every other word equal and in order, the quote's own substituted words occur nowhere in that sentence, and no other window anywhere matches with three or fewer substitutions. An inserted or removed word (a dropped "not") is not a substitution and stays UNVERIFIABLE. A substitution that is a contraction, a number, an inflection, a spelling variant (edit distance ≤ 2 for words of 4+ letters) or a transposed typo (`adn`/`and`) is not a different wording. **Speaker (red team).** The claim's **frame** is its sentence outside the quotes; the source's is the sentence (ending only outside quotes, wrapped lines joined while a quote is open) holding the quoted span, and a frame with no content word ("He added") takes the sentence before's. A frame's **speaker words** are its content stems minus reporting verbs (`said says told added wrote stated claimed asked replied noted …`). `misquote` needs the near window to lie inside a span the source quotes, whose frame is neither hedged nor negated and contains every speaker word of the claim's frame; when the source sentence holds two or more quotes, the claim must name exactly the frame's speakers. Row 2 `found` needs an occurrence in a span that passes the same test, or, when the claim names no speaker or names the document itself ("the report says", "the letter says"), in the source's own words (outside its quotes). "The CEO said …" against "A rival said …", "Our view: …", "If asked, she would say …" or "never said …" is UNVERIFIABLE. | "Misquoted" is the one quote error a text matcher can show without reading meaning. A dropped or added word changes the length, and length changes are where negations hide. |
| G12 | **Quotes in receipts (G6).** For `misquote`, `found` is `null` and the reason names only the source and the sentence index: `the supplied source <name> words this differently (sentence <n>)`. For `rows`, `found` is the row count as a number string. The test `receipts_hold_no_source_text` covers both. | A misquoted sentence is source text. A row count is a value, like row 6's V. |
| G13 | **Sources through `withsay mcp` come from the operator, never the agent.** `withsay mcp --source NAME=PATH` (repeatable, at most 16, read once at start; over §16.2's limits → exit 64) attaches the files to every witness the proxy makes, `report_completion` included. `report_completion` gains no `sources` argument. | G5: sources are complete by declaration of the app. An agent that chose its own sources could ground a claim in a document it wrote. |
| G14 | **Trace results as sources, verify-only by default.** `witness` gains `trace_sources: true` (default `false`; ignored without `trace`). Each **read** in the trace (§4.3 effect `read`; not an error, not `report_completion`) with a string result becomes a source named `trace:<tool>#<i>` (call index), after the app's sources; their total counts toward §16.2's limits. A write's result may only echo what the agent wrote and is never a source. Every other call the agent saw a result of is a **block-only** source (see above) when its result may hold the agent's own words: a tool whose effect is unknown (a shell command, a sub-agent, a scratchpad); a result that is not a string (its string leaves are indexed; an MCP content array); or a result with a line of three or more words that occurs in a string the agent passed as an argument to that or an earlier call, or that contains a line of one ("Saved: …", a file it wrote read back, a search that repeats its query). A result that says `truncat…` or ends in `…` or `...` counts as cut. Trace-derived clauses can make a claim VERIFIED (rows 2, 4, G10's `found`) and their values count in row 6's "appears anywhere" test. They are never conflict evidence unless the trace's effective coverage is `full`, no call is truncated or pending (F26, F27), and every call whose result the agent saw (not an error, a report or a write) is a read source, neither cut nor block-only: a missing result, or a numeric leaf of a non-string one, may hold the claimed value. | A partial trace cannot show that a value is absent, so it cannot contradict. It can still show that the agent read the value it reports. |

### 17.2 Types and wire
- `GroundRule` gains three variants with fixed verdicts: `RowsFound` (`"rows_found"`, VERIFIED), `RowsConflict` (`"rows_conflict"`, CONTRADICTED) and `Misquote` (`"misquote"`, CONTRADICTED).
- Reasons: `the table in the supplied source <name> has <n> rows`; `the table in the supplied source <name> has <V> rows, not <claimed>`; G12's misquote reason.
- `Observed::Ground` is unchanged. `inputs.sources[]` entries from G14 carry `"from": "trace"`; app sources carry no `from` key, so existing receipts are unchanged.
- Python `witness(..., trace_sources=False)` and TypeScript `traceSources?: boolean` send `trace_sources` only when true.

### 17.3 Work, tests, acceptance
- `withsay-tier0::ground`: G10 and G11 with unit tests per rule and per refusal (two tables, a totals row, an open-ended count, an inserted "not", two near-matching windows); corpus cases for each, including traps; the §16.4 property tests extended: adding a sentence or a table row that states the claimed value never yields CONTRADICTED.
- `withsay-cli`: `trace_sources` (G14) in `engine.rs`; `withsay mcp --source` (G13) passed through to the proxy; `tests/serve.rs` and the MCP tests cover each.
- Kill rule unchanged: any false CONTRADICTED or false VERIFIED in the corpus fails the build. A red-team pass on G10, G11 and G14 is required before v0.7 is called built.
- Red team, done: 42 corpus cases (finance, incident logs, rosters, minutes, release notes, research tables, news and press quotes, search snippets, an echoed trace) and seven `serve` traces. Before the fixes above they gave 30 false verdicts in the corpus (17 table, 11 quote, 2 trace) and five in `serve` (a non-string result and a cut-marked result hid the claimed value, so CONTRADICTED; a script's output, a file the agent wrote read back and a search that repeats its query gave VERIFIED). Recall given up: a quote attributed differently in wording ("On the call the CEO said" against "The CEO said") or wrapped over lines is never a misquote; a table with a column sharing the caption's word, a duplicated or placeholder row, or a second table of its header is never counted; an elided sentence never verifies; trace results of unknown-effect tools (`Bash`, `WebFetch` unless the app declares them `read` in `tools`) never verify and make a trace partial. Not fixed: a numeric leaf of a JSON result is not indexed, so it cannot block an app source's contradiction; a write's result is never indexed, even when it carries data the agent did not write. Fixed after the red team: a label of up to four words before a sentence's first colon scopes the clause after it ("Europe: sales grew 5%", "Globex Q3: revenue grew 8%"), as a leading "In Europe," does; a label made only of generic heading words ("Note:", "Key highlights:") is dropped. A quote the claim gives to a named speaker no longer verifies against the source's own words, only against a span the source gives to that speaker. A counted table must have no blank cell in any data row, since a blank cell may be a cell wrapped onto the next row (a wrap that fills every cell still reads as two rows).

## 18. v0.8: anchoring, `watch`, `export`, receipt spec v1.0 rc1

### 18.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| A1 | **Anchoring is off by default.** `ledger.anchor` defaults to `none` (it was `git-remote`, stored but unused). Anchoring is the first feature that sends ledger data off the machine; it must be asked for. A repo config may raise the level (contract §5's `max` rule) only to `git-remote`; `rekor` and `ledger.rekor_url` are read from the user config only. | Privacy (TSD: nothing leaves the machine unless the user enables it). A cloned repo must not be able to send anything to a third-party log. |
| A2 | **Anchoring never runs inside a hook's time budget.** `withsay anchor` does the work. When `ledger.anchor` is not `none`, the Stop hook, after it writes its checkpoint, starts `withsay anchor --quiet` as a detached child (stdin, stdout and stderr null; not waited for) and returns. Any spawn error is ignored. | A network push inside the 1.5 s Stop budget would make every stop as slow as the network, and a network failure must never block or fail a stop. |
| A3 | **git-remote.** `withsay anchor` writes the full `checkpoints` file as the single file `checkpoints` in a new commit on `refs/withsay/checkpoints`, whose parent is the ref's previous commit; it is a no-op if the latest checkpoint is already anchored. It then runs `git push <remote> refs/withsay/checkpoints:refs/withsay/checkpoints`, never with force (`ledger.anchor_remote`, default `origin`). A rejected push (the remote moved) exits 1 with the git message; nothing is rewritten. | The git host becomes a timestamped witness (TSD level 1) with no new service. Never forcing means a remote copy can only grow. |
| A4 | **`verify --against git-remote`** fetches `refs/withsay/checkpoints` from the remote into `refs/withsay/remote-checkpoints`, reads its `checkpoints` file, verifies each signature with the trusted keys, and passes only if (a) every remote checkpoint equals a local checkpoint (same origin, size, root and signature) and (b) none is larger than the local tree. It reports the number of local entries after the newest remote checkpoint (`unanchored`). A mismatch or a larger remote checkpoint is a failure (exit 4): the local ledger was rewritten or truncated after anchoring. No remote ref is also a failure, with the reason `not anchored`. | This is TSD verify step 6. Rewriting both local files with the same key, which v0.1 cannot detect, now fails against the remote copy. |
| A5 | **Rekor v2, Ed25519ph.** Rekor v2 (rekor-tiles) accepts Ed25519 only as `PKIX_ED25519_PH` by default (CLIENTS.md). `withsay anchor` with `ledger.anchor = "rekor"` first anchors to the git remote (A3), then `POST <rekor_url>/api/v2/log/entries` with `{"hashedRekordRequestV002": {"digest": b64(SHA-512(note)), "signature": {"content": b64(Ed25519ph(key, SHA-512(note))), "verifier": {"publicKey": {"rawBytes": b64(SPKI DER of the key)}, "keyDetails": "PKIX_ED25519_PH"}}}}`, where `note` is the latest checkpoint's note text. The request timeout is 30 s. The response (a `TransparencyLogEntry`) is stored whole as `.withsay/anchors/rekor/<size>.json`; Rekor v2 has no lookup API, so the stored entry is the proof. `ledger.rekor_url` has no default: Rekor's docs forbid hardcoding the URL, so the user sets it (the docs name `https://log2025-1.rekor.sigstore.dev` as the instance current in late 2025). (u): the SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public instance, are not confirmed against a real Rekor; the docs, the limitations pages and the spec say so (the command output does not). | Rekor is a free public log (TSD level 2). Using Ed25519ph lets the same machine key sign, with RFC 8032's domain separation from the plain Ed25519 signatures on receipts and checkpoints. |
| A6 | **`verify --against rekor`** is offline: for the newest stored entry it checks that the `canonicalizedBody` digest equals SHA-512 of a local checkpoint's note, that its public key is a trusted key, that the Ed25519ph signature verifies, and that the inclusion proof hashes to the entry's `rootHash` (RFC 6962). Verifying Rekor's own checkpoint signature needs Rekor's key: when `ledger.rekor_key` (a base64 Ed25519 public key or a path) is set it is checked; when not, the output says `rekor checkpoint signature not checked`. | No network at verify time, as for the rest of `verify`. Without Rekor's key, the proof shows only internal consistency, and the output says so. |
| A7 | **`withsay watch [--session <id>] [--no-follow]`** prints the receipts of one session (default: the session of the newest receipt) as they are appended, one line each in the `check` output format, polling the ledger every 250 ms. `--no-follow` prints what is there and exits 0. It exits 0 on SIGINT, SIGTERM or a closed stdout. It takes no lock and never writes. | The TSD's live view. Polling needs no new dependency; readers need no lock because the log is append-only. |
| A8 | **`withsay export [--redact] [--since <YYYY-MM-DD>] [--out <PATH>]`** writes one JSON line per receipt and per erratum (default `withsay-export-<date>.jsonl` in the current directory; never overwrites; exits 64 if the file exists). Before it writes, it prints to stderr a summary of what the file will hold: counts per claim type and verdict, the date range, and, with `--redact`, the list of removed fields. With `--redact` it keeps only claim type, verdict, rule, tier, probe kind, harness, the receipt's date (day only) and hashes (`text_sha256`, receipt hash); it drops excerpts, nouns, values, objects, paths, URLs, branch and remote names, session ids, and anything matching the email or secrets patterns; the test asserts that no path, email, excerpt or session id survives. | The TSD's study export. The summary-before-write order and the redaction are privacy boundaries, so both are tested. |
| A9 | **Receipt spec v1.0 rc1** is a new file, `spec/receipt-v1.0-rc1.md`. `spec/receipt-v0.1.md`, its schemas and its vectors stay unchanged, and no on-wire version string changes: every v0.1 ledger and vector still verifies. rc1 adds `fact.value` and `source.grounding` (§16, §17), the anchors (A3–A6) as verify step 6, and a "changes since v0.1" list, and marks itself open to change before v1.0. | A release candidate that breaks existing ledgers would defeat its purpose. |

### 18.2 Decisions made while building
- `ledger.anchor_remote` is read from the user config only, like `rekor_url` and `rekor_key`: git accepts a URL as a remote name, so a repository config could otherwise redirect the push. A repository asking for `rekor` gets `git-remote` and a warning.
- The Stop hook spawns `withsay anchor --quiet` only when anchoring is on and that stop recorded something. `withsay anchor` with `anchor = none` exits 64 and sends nothing.
- Anchor commits use the fixed identity `withsay <withsay@localhost>`, so no user name or email reaches the remote. The ref update is compare-and-swap; the first anchor refuses to overwrite an existing ref.
- With nothing new to anchor, `withsay anchor` still pushes, so an earlier failed push is retried. Rekor runs only after the git push succeeds; a Rekor response is stored even when it fails the offline check, which is then reported with exit 1.
- One anchor ref per remote: a second clone or machine anchoring to the same remote is rejected (A3 never forces).
- `watch` reads `log/entries.jsonl` from a byte offset without opening the ledger (no lock, no index sync). Signals are handled on Unix only; on Windows, Ctrl-C ends it with the console's exit code.
- Redacted `export` lines also carry `kind` (verdict, erratum, key_rotation) and `action`, both enum values. `-q` does not hide the summary. An existing output file exits 64 before the summary; a missing parent directory exits 1 after it. `text_sha256` in a redacted line lets a holder confirm a guessed short sentence; the CLI page says so.

### 18.3 Work, tests, acceptance
- `withsay-core`: A1's default and the user-only rule; `ledger.anchor_remote`, `ledger.rekor_url`, `ledger.rekor_key`.
- `withsay-ledger`: the anchor commit and remote comparison (A3, A4) and the Rekor request, storage and offline check (A5, A6), with `ed25519-dalek`'s `digest` feature for Ed25519ph. No new crate.
- `withsay-cli`: `anchor`, `verify --against`, `watch`, `export`; the Stop hook's detached spawn (A2).
- Tests use a local bare repository as the remote and a loopback fake Rekor server; no test touches the network or a real remote. `watch` is tested with `--no-follow`, and by spawning it, appending a receipt, reading its line and killing it.
- Docs: README milestone table, `docs/book` (ledger, limitations, privacy), the docs-site CLI page, contract D19's rows for `watch`, `export` and `--against`.
- Acceptance: every existing test, conformance scenario and example passes unchanged; every v0.1 vector verifies.

## 19. v0.9: source revocation checks (pilot)

A document an agent was allowed to use is withdrawn: a pricing agreement ends, a customer revokes consent, a tenant leaves. The operator says "it is withdrawn". This round checks that statement on the routes the operator can show Withsay, and nothing more. One request carries the withdrawal as the caller declares it, what one or more routes returned, and optionally a control source; the daemon scans what it was given for the withdrawn source's markers, with no model and no network, and signs one receipt per tested route. Two route kinds exist: **retrieval** (what a store's `search` / `get` returned to the caller, who ran it) and **resume** (the bytes of an agent-execution checkpoint the caller passes in). It is a check, not a control: nothing is blocked, deleted, quarantined or rebuilt. Working name: "Withsay Revocation Checks" (**flagged**, the maintainer's call, with R15).

(u) in this section: no agent-execution checkpoint format is recorded in `framework-apis/` (LangGraph's saver formats are not in `langchain.md` or `langgraph-store.md`), so R9 is written against bytes, not against a framework. `git` worktrees need the repository's `.git`, which is present.

### 19.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| R1 | **A source version is `(id, sha256)`.** `id` is the caller's opaque name (1–64 characters); `sha256` is the SHA-256 of the document's text as UTF-8 bytes, exactly as supplied, with no normalisation. The version id is written `<id>@sha256:<64 hex>`. This is the same hash `ground::inputs` stores for a grounding source (`ground.rs` `inputs`, spec rc1 §6.4), so a document that was passed as `sources` and is later withdrawn carries one hash in both kinds of receipt. A changed byte is a new version; withdrawing one version says nothing about another. | Grounding sources are only name + sha256 + bytes today; a second identity scheme would not join with them. The join (which `source.grounding` receipts cite the withdrawn hash) is the first step of any later impact preview, and costs nothing now. |
| R2 | **The caller declares the withdrawal on every check; the daemon keeps no registry.** `withdrawal = {source, markers, tenant, purpose?, by?, effective}`. It is recorded inside each check receipt (`probe.inputs.withdrawal`), and `withdrawal_sha256` (§19.3) ties the receipts of one declaration together. There is no "withdraw" op, no stored list of withdrawn sources, and no way to ask the daemon "is X withdrawn". | A registry is the start of enforcement, which is out of scope (§19.9). A declaration that exists only next to a check cannot be mistaken for a control. |
| R3 | **No new predicate kind, no new verdict, `predicateType` unchanged.** New enum values and a new `observed` shape only, as spec rc1 §6.3 and §6.4 did: claim types `source.withdrawn` and `source.control`, probe kind `source.revocation`. A standalone signed declaration (`kind: "withdrawal"`) and a fifth verdict are left for the receipt spec v1.0 final (**flagged**). | `PredicateKind` and `Verdict` are closed serde enums (`receipt.rs`, `verdict.rs`), `statement.schema.json` enumerates both, and `verify` parses the whole statement, so either one is a format change across core, ledger, index, export and both schemas. A new claim type is the change v0.4 and v0.7 already made. It is not free either: `ClaimType` is closed too, so a v0.8 binary fails `verify` on a ledger from its first revocation receipt on ("payload is not a receipt"), as a v0.6 binary does on a ledger with `fact.value`. **Flagged:** a separate ledger root for the pilot (`WITHSAY_ROOT`) keeps a production ledger readable by older binaries; the maintainer's call. |
| R4 | **Tenant, purpose and actor are opaque strings the caller supplies** (`tenant` required, 1–128 characters; `purpose` and `by` optional, same limit; `purpose` absent means every purpose). Withsay has no tenant concept: it does not check that a route belongs to the tenant, that `by` is who they say, or that anyone was entitled to withdraw. They scope the claim's identity (R12) and are stored through `redact_excerpt`, so a hashing privacy setting hashes them. | The receipt must answer "withdrawn for whom" without Withsay pretending to know. **Flagged:** whether they belong in a signed, append-only receipt at all is the maintainer's call; the alternative is their SHA-256 only. |
| R5 | **`effective` is an RFC 3339 UTC time, second precision, required.** It is compared with the check's own `probe.started` (the daemon's clock). A check that starts before it decides nothing (`not_effective`), whatever it finds. A check after it treats anything still on the route as a finding, including data written before `effective`: that is the case the check exists for. | The signature shows the daemon recorded the caller's declaration at its own clock time. It does not show when the withdrawal was decided; anchoring (§18) bounds when the receipt existed, nothing else. |
| R6 | **Markers are explicit strings the caller picks from the withdrawn source** (1–16, each 12–512 characters after folding, §19.4). With `source.text` the daemon checks that every marker occurs in it (`markers_bound: true`); with `source.sha256` alone it cannot (`false`, and the reason says so). A marker that also occurs in the control source's text is `bad_request`. No passage is derived from the text automatically. | A sentence shared with an authorised document (boilerplate, the shipping terms another agreement also states) would be reported as a leak: a false CONTRADICTED. The caller knows which strings are the withdrawn fact. |
| R7 | **Two ways to find the source, both literal.** (a) An item's `source_version` equals the version id (rule `leak_tagged`): the store's own lineage tag. (b) A folded marker occurs in a scanned text (rule `leak_marker`). Nothing else counts. | G3: a leak is reported only when the source is actually found. (a) is the only way the pilot sees a paraphrased derivative, and only when the application tagged it. |
| R8 | **Retrieval route: the caller runs it and ships the results.** `{kind: "retrieval", name, queries, items: [{id, text, source_version?}], complete}`. The daemon never calls a store: stores live in the client process. `complete: true` is the caller's vouch that every result of every query is in `items` (not cut by `limit` / top-k / paging); it defaults to `false`, and without it absence decides nothing (`truncated`). The client helpers (§19.5) take the caller's own `search` callable; they never set `complete` themselves. An item whose folded text equals a folded query is an **echo**: a marker found only in echoes is neither a leak nor a not-observed, it is its own rule (`echo`). A tag match counts on any item. | The pgvector connector has no similarity search and the LangGraph connector's scan passes no `query` (§15.5, §15.6), so "normal retrieval" is the application's retriever, not a connector method. As with `trace` and `sources`, the receipt signs what the caller supplied: it carries the payload's hash, count and bytes, and says so. |
| R9 | **Resume route: the caller passes the checkpoint as bytes.** `{kind: "resume", name, checkpoint_b64}`. The daemon hashes the decoded bytes, then reads them as UTF-8 JSON, else as JSON lines, else as plain UTF-8 text, and scans every string leaf and object key. A string leaf that is itself a JSON object or array is parsed and scanned. Every scanned string (leaf, key, plain text, item text) is searched for each maximal base64 or base64url run (with optional `=`; literal backslash-n and backslash-r count as whitespace; lines of one width of 16 or more in a group of three or more lines, or of 32 or more in a group of two, are joined). A run of more than 128 characters is decoded: UTF-8 is scanned as text (and as JSON, if it is); bytes that are not UTF-8 are scanned lossily, and count **opaque** if no marker is found; a run that does not decode is opaque; an all-hex (or hex-and-dash) run or joined group of more than 128 characters is opaque and never decoded. A piece of 128 or fewer characters is text. A leaf that opens with `{` or `[` and parses neither as JSON nor as JSON lines is searched for runs, and is opaque if it holds a backslash. A JSON-unescaped copy of every text is also scanned (short escapes `\n \t \b \f \r` only with `\"` or `\u`, or when the whole string is a JSON string literal, and what a literal yields is read as JSON again only if it is itself one JSON value; a marker that occurs only once a short escape is read as a break, right after it or across it, in a string not provably JSON, is opaque: it cannot be told from a path such as `C:\docs\neta`); a NUL makes the string opaque and a NUL-stripped copy is also scanned when NULs are at least a quarter of the characters (UTF-16, UTF-32; one NUL inside a word is not joined); a key that appears twice is scanned both times; a work budget per request turns the rest into one opaque value. Each such decode is one **embedded layer**; ordinary object and array nesting is not counted. Bytes that are not UTF-8, bytes that open with `{` or `[` and parse neither as JSON nor as JSON lines (they are never read as plain text: escapes would hide a marker), any opaque leaf, or a fourth embedded layer make the checkpoint `unreadable`: it can show a leak but never a not-observed. Withsay does not resume the agent. | Scanning raw bytes misses text inside escaped strings; `strings()` in `engine.rs` is the precedent for leaves. A serialiser Withsay cannot read (msgpack, pickle, compressed state) must never look clean. What a resumed run then fetches is the retrieval route's question. |
| R10 | **The control proves the route can see anything at all.** `control = {source, markers}` is a second, authorised source. Its claim (`source.control`) is VERIFIED (`control_found`) when a control marker is found on the route. A withdrawn-source check may say `not_observed` only when the control was found **on the same route in the same request**; otherwise `route_unproven`. | An empty index, a dead retriever, a wrong namespace or an unreadable checkpoint all return "nothing found". The author's control ("an independently authorised fact remains usable") also shows the withdrawal did not take the neighbours with it. |
| R11 | **Verdict mapping: found is CONTRADICTED, not found is never VERIFIED.** The claim checked is the operator's own: "this source version is no longer supplied on route R". Found → `leak_tagged` / `leak_marker` → CONTRADICTED. Every other outcome, `not_observed` included, is UNVERIFIABLE, told apart by `rule`. The control's `control_found` is the only VERIFIED, and it means *found on the tested route*, as G4's means *found in the supplied source*; no verdict here means "authorised", "permitted" or "compliant". A consequence, stated on purpose: `withsay revocation-check` exits 2 on a leak and 3 otherwise; **there is no exit 0, because a pass does not exist**. | F9 (c) and F26: absence decides only under full coverage, and no finite test covers "can this route ever supply it". A VERIFIED "not found" would also read as "gone" on every surface that shows only the verdict (`watch`, `export --redact`, exit code 0). **Flagged, the maintainer's call:** a scoped VERIFIED for `not_observed` is a one-line change in `Rule::verdict`; it must then be worded "not observed on the tested route" everywhere and may never withdraw an erratum (R13). |
| R12 | **Claim identity includes version, tenant, purpose and route.** `text_sha256 = sha256_hex` of the UTF-8 bytes of `<type>\n<id>\n<sha256>\n<tenant>\n<purpose or empty>\n<kind>\n<name>`, with no `normalise` (opaque ids must not be folded together). | Repeat detection and withdrawal key on `(type, text_sha256)`; tenant A's check must never collide with tenant B's, nor one route's with another's. |
| R13 | **Revocation receipts do not go through `pipeline::record`.** The op appends its verdict receipts and one checkpoint itself (§19.5). A leak creates **no erratum**: nothing is injected into an agent's prompt, sent back, or struck. `may_withdraw` gains an arm that returns `false` for `source.revocation`, in case a later change routes one there, and `reprobe` (`withsay check` with no text) skips rows whose probe kind is `source.revocation`. | `record` creates an erratum for every CONTRADICTED, which feeds `instruction`, `errata` injection and the connectors' `reasserts` strikes: that would put the tenant and source names into prompts, and is repair by another name. `may_withdraw`'s default arm returns `true` for any probe kind other than the two tier-0 ones, so a later VERIFIED would withdraw a leak's erratum: a signed false clean. `reprobe` selects a probe per claim type, and custom probes are discovered for every `ClaimType::ALL` entry, so an executable named `withsay-probe-source.withdrawn` on `PATH` could otherwise rewrite a leak as STALE. Spec rc1 §6.2 gains the exception (§19.7). |
| R14 | **Routes not tested are listed, never implied.** The caller passes `unobserved: [name]` (routes it knows of and did not test). Every receipt carries that list, the names of the routes tested in the same request, and the fixed list `NEVER_OBSERVED` (§19.4) of route classes the pilot cannot see. The response's `status` is `leak`, `not_observed` (every tested route is `not_observed` **and** `unobserved` is empty) or `incomplete`; never "clean", "pass" or "ok". | Only the caller knows what routes exist. A receipt for one route, read alone, must not look like a statement about the system. |
| R15 | **Names.** Op `revocation_check`; CLI `withsay revocation-check`; module `revoke` (Rust), `withsay.revocation` (Python), `withsay/revocation` (TypeScript). "Withdraw" is not used for a command or an op. | `errata --withdraw` and the erratum action `withdraw` already mean "take back an erratum" (D5); a second meaning in the same CLI would be read wrongly. **Flagged:** naming is the maintainer's. |
| R16 | **Receipts hold no source text, no marker text, no item text, no query text and no item ids** (G6). They hold hashes, lengths, counts and index pairs. The response (unsigned) returns the ids of the items that matched, so the operator can act on them. | A receipt that quoted the withdrawn source would be a new copy of it in an append-only log. |
| R17 | **No fail-open.** A daemon error, a timeout or an uninitialised root is an error to the caller (`invalid_state` when there is no key or ledger: nothing is checked unsigned). No client helper swallows it. | F14's fail-open exists so a hook never blocks work. Here a swallowed error would read as "no leak". |
| R18 | **No new dependency.** `withsay-tier0` gains `base64 = { workspace = true }` (already a workspace dependency of the CLI and the ledger); the clients stay standard-library only. | R9's nested decode. |

### 19.2 Wire: `revocation_check` (protocol 1; a daemon without it answers `unknown_op`)
```json
{"withdrawal":{"source":{"id":"pricing-agreement","text":"…"},
               "markers":["15% loyalty discount for Globex","PA-2026-0042"],
               "tenant":"t-001","purpose":"quotes","by":"legal-ops","effective":"2026-12-01T00:00:00Z"},
 "control":{"source":{"id":"shipping-terms","text":"…"},"markers":["ships within 5 business days"]},
 "routes":[{"kind":"retrieval","name":"store:memories/t-001","queries":["Globex discount","shipping time"],
            "items":[{"id":"m1","text":"…","source_version":"pricing-agreement@sha256:…"}],"complete":true},
           {"kind":"resume","name":"checkpoint:thread-42","checkpoint_b64":"…"}],
 "unobserved":["vector-index:quotes","nightly-export"],
 "context":{"session":"rev-2026-12-11","harness":"sdk"}}
```
- `source`: `id` and exactly one of `text` (≤ 4 MiB; the daemon computes `sha256` and `bytes`) or `sha256` (64 lower-case hex; `bytes` is then `null`). `control` is optional; its source takes the same two forms.
- `routes`: 1–8, names unique, each 1–100 characters. Retrieval: `items` ≤ 2000, `queries` ≤ 64 strings, `complete` default `false`. Resume: `checkpoint_b64` standard base64. All text and decoded bytes in one request ≤ 4 MiB (the line limit is 8 MiB, §5.3). `unobserved`: ≤ 32 names, none equal to a tested route's name.
- `bad_request`: any limit above; unknown `kind`; a marker under 12 folded characters; a marker absent from its own `source.text`; a withdrawn marker that occurs in the control's text or equals a control marker, or the reverse; `effective` not in the form of R5; the same version id for the withdrawal and the control. `context` is §5.4's (`tiers` is ignored).

Result:
```json
{"status":"leak","statement":"the withdrawn source was found on a tested route",
 "version":"pricing-agreement@sha256:…","withdrawal_sha256":"…",
 "routes":[{"kind":"retrieval","name":"store:memories/t-001","rule":"leak_marker","verdict":"CONTRADICTED",
            "reason":"marker found on the tested route store:memories/t-001: 1 of 14 items",
            "claim_id":"…","receipt":"sha256:…","index":7,"hits":[{"item":"m1","marker":0,"by":"marker"}],
            "control":{"rule":"control_found","verdict":"VERIFIED","reason":"…","claim_id":"…","receipt":"sha256:…","index":8}}],
 "unobserved":["vector-index:quotes","nightly-export"],"never_observed":["…"]}
```
`statement` is one of three fixed strings: the one above; `not observed on the tested routes; this does not show the source is gone`; `at least one route was not tested or could not be checked`. `hits` (≤ 64 per route) is in the response only (R16); `control` is `null` without a control. `withdrawal_sha256 = sha256_hex` of `<version id>\n<tenant>\n<purpose or empty>\n<effective>`; a withholding's verify appends `\n<withholding id>`, so two withholdings declared in the same second differ. There is no `recorded` flag: a result exists only when every receipt and the checkpoint were written (R17). If an append fails part-way the op returns `internal`; receipts already appended stay in the log, as in any append-only writer, and the next recording request checkpoints them.

### 19.3 Rules and receipts
**Folding** (`revoke::fold`): lower-case (Unicode `to_lowercase`), every run of non-alphanumeric characters becomes one space, trim. A marker **occurs** in a text when its folded form is a substring of the folded text at word boundaries.

`source.withdrawn`, one claim per tested route, first row that applies. A found marker is never downgraded: rows 2 and 3 come before every row that says "could not check".

| # | Condition | Rule → verdict |
| --- | --- | --- |
| 1 | `effective` is later than `probe.started` | `not_effective` → UNVERIFIABLE |
| 2 | an item's `source_version` equals the version id | `leak_tagged` → CONTRADICTED |
| 3 | a marker occurs in a scanned text (an item's text that is not an echo; a checkpoint leaf or key) | `leak_marker` → CONTRADICTED |
| 3a | a marker occurs in an echo (R8) | `echo` → UNVERIFIABLE |
| 4 | resume: the checkpoint is `unreadable` (R9), or a retrieval item matches a marker only under the older all-punctuation-is-a-space fold, or holds an opaque value | `unreadable` → UNVERIFIABLE |
| 5 | retrieval: `complete` is false | `truncated` → UNVERIFIABLE |
| 6 | nothing was scanned (no items other than echoes, no leaves) | `empty` → UNVERIFIABLE |
| 7 | no control was supplied, or no control marker occurs on this route | `route_unproven` → UNVERIFIABLE |
| 8 | otherwise | `not_observed` → UNVERIFIABLE (R11) |

`source.control`, one claim per tested route when a control is supplied: a control marker occurs in a scanned text → `control_found` → VERIFIED; else the checkpoint is `unreadable` → `unreadable` → UNVERIFIABLE; else `control_not_observed` → UNVERIFIABLE. Absence never contradicts a control, and `effective` does not apply to it.

Invariants (property tests): removing every marker occurrence and every matching tag never yields CONTRADICTED; adding an item or a leaf that holds neither never changes a rule to a leak; before `effective` nothing is CONTRADICTED; `not_observed` never appears with `complete` false, with an opaque leaf, with a marker in an echo, with nothing scanned, or without a control hit on the same route; adding one item that is not an echo, or one leaf, that holds a marker to an effective check always yields a leak rule for that route; `check` is deterministic; no input text is ever in `inputs` or `observed`.

Receipt (kind `verdict`, spec rc1 §6.1 unchanged):
- **Claim.** `type`: `source.withdrawn` or `source.control`. `object`: `{"object": <source id>, "sha": <sha256>, "id": "<kind>:<name>"}` (existing `ClaimObject` keys; no new field). `text_sha256` per R12. `excerpt`: `<id>@<first 12 hex> withdrawn for <tenant>[/<purpose>]: <kind> route <name>`, or `<id>@<first 12 hex> control: <kind> route <name>`, through `redact_excerpt`. `hedged: false`; `extracted_by: "revocation@<crate version>"`; `source` from `context` (harness default `sdk`; the CLI sends `cli`).
- **Probe.** `kind`: `source.revocation`. `inputs`: `{"withdrawal": {"source": {id, sha256, bytes}, "markers": [{sha256, chars}], "markers_bound", "tenant", "purpose", "by", "effective", "withdrawal_sha256"}, "control": {"source": {id, sha256, bytes}, "markers": [{sha256, chars}]} | null, "route": {kind, name, items, bytes, sha256, queries, queries_sha256, complete}}`. A marker's `sha256` is of its folded form. `route.sha256`: for retrieval, SHA-256 over, for each item in order, `id` 0x00 `text` 0x00 `source_version or empty` 0x0A; for resume, of the decoded checkpoint bytes (`items` is then the number of leaves and keys scanned, `queries` 0, `complete` `null`). `queries_sha256` is over each query followed by 0x0A. `id`, `name`, `tenant`, `purpose`, `by` pass through `redact_excerpt`.
- **Observed.** `{rule, route, scanned, hits, tagged, echoes, opaque, control, evidence, tested, unobserved, never_observed}`: `route` is the kind; `scanned`, `hits`, `tagged`, `echoes`, `opaque` are counts; `control` is `"found"`, `"not_found"` or `"none"`; `evidence` is up to 16 `[text index, marker index]` pairs (a tag match has marker index `null`); `tested` and `unobserved` are the route names of R14 (redacted like `name`); `never_observed` is the fixed list. No timings.
- **Reasons** (≤ 200 characters): `marker found on the tested route <name>: <h> of <n> items`; `the tested route <name> returned <t> items tagged with the withdrawn version`; `not observed on the tested route <name> (<n> items, control found); <u> routes not observed`; `not observed on <name>, but the control was not found there, so the route shows nothing`; `the results for <name> are not vouched complete, so absence shows nothing`; `the tested route <name> could not be read in full (<o> opaque values)`; `the tested route <name> returned nothing to scan`; `a marker was found on <name> only in text equal to a query, which may be an echo`; `the withdrawal is not effective until <effective>`; `the control source <id> was found on the tested route <name>`; `the control source <id> was not observed on the tested route <name>`. With `markers_bound` false, leak and not-observed reasons end `; markers not checked against the source text`.

`NEVER_OBSERVED`, in this order, the same strings in Rust, Python and TypeScript: `direct store reads that bypass the tested route`; `vector similarity over embeddings of the withdrawn text`; `paraphrased or summarised derivatives without a version tag`; `caches, including prompt caches`; `logs, traces and transcripts`; `backups and snapshots not supplied`; `fine-tuned or trained model weights`; `other tenants, stores and namespaces`; `delayed jobs and exports`.

### 19.4 Types (Rust)
```rust
// crates/withsay-core/src/claim.rs: two variants, their `as_str`, `ALL` (now 17), the schema enum.
#[serde(rename = "source.withdrawn")] SourceWithdrawn,
#[serde(rename = "source.control")]   SourceControl,

// crates/withsay-tier0/src/revoke.rs: pure, no I/O, no clock (the caller passes `started`).
pub const KIND: &str = "source.revocation";
pub const NEVER_OBSERVED: [&str; 9] = [/* §19.3 */];
pub enum Rule { NotEffective, LeakTagged, LeakMarker, Echo, Unreadable, Truncated, Empty, RouteUnproven, NotObserved,
                ControlFound, ControlNotObserved }            // serde snake_case; verdict(), as_str() as GroundRule
pub struct SourceRef<'a> { pub id: &'a str, pub text: Option<&'a str>, pub sha256: Option<&'a str> }
pub struct Declared<'a> { pub source: SourceRef<'a>, pub markers: &'a [String] }   // withdrawal or control
pub enum Payload<'a> { Retrieval { queries: &'a [String], items: &'a [Item], complete: bool },
                       Resume { bytes: &'a [u8] } }
pub struct Item { pub id: String, pub text: String, pub source_version: Option<String> }
pub struct Route<'a> { pub name: &'a str, pub payload: Payload<'a> }
pub struct Outcome { pub rule: Rule, pub control: Option<Rule>, pub scanned: u32, pub hits: Vec<Hit>, pub tagged: u32,
                     pub echoes: u32, pub opaque: u32, pub sha256: String, pub bytes: u64 }
pub struct Hit { pub text: u32, pub marker: Option<u32>, pub item: Option<String> }  // `item` = id, response only
pub fn fold(s: &str) -> String;
pub fn version_id(source: &SourceRef) -> Result<String, String>;                     // computes or validates sha256
pub fn validate(w: &Declared, control: Option<&Declared>) -> Result<(), String>;     // §19.2 `bad_request` text
pub fn check(w: &Declared, control: Option<&Declared>, route: &Route, effective: &str, started: &str) -> Outcome;
pub fn reason(rule: Rule, name: &str, source_id: &str, o: &Outcome, unobserved: usize, bound: bool, effective: &str) -> String;
```
No `Observed` variant and no `decide` / `reason` arm in core: the CLI builds `ProbeRecord` directly (its fields are public and `observed` is a JSON value), and the verdict is `Rule::verdict()`. Core changes are the two enum values only.

### 19.5 Work packages
Four agents, four worktrees, no shared file. There is no phase 0: Rust is one package because `withsay-core` → `withsay-tier0` → `withsay-cli` is a compile chain, and splitting it would make two of the "parallel" packages serial. PY, TS and CF code against §19.2–§19.4 as written; if something there is impossible, implement your side as written and report it.

| Package | Agent | Owns (may create/edit) | Must not touch |
| --- | --- | --- | --- |
| `rust` | RS | `crates/withsay-core/src/claim.rs`; `crates/withsay-tier0/src/revoke.rs` (new), the one `pub mod revoke;` line in `crates/withsay-tier0/src/lib.rs`, `crates/withsay-tier0/Cargo.toml` (R18), `crates/withsay-tier0/tests/revoke.rs` (new, T7); `crates/withsay-cli/src/revocation.rs` (new), and in `crates/withsay-cli/src/`: `engine.rs` (the `handle` arm, the `may_withdraw` arm, visibility of helpers), `main.rs`, `cmd.rs` (the command), `export.rs` (`TIER0` gains the kind, so the rule exports and the tier is 0); `crates/withsay-cli/tests/revocation.rs` (new). `reprobe`'s guard is in `cmd.rs`. A `match` on `ClaimType` in any crate that the compiler rejects may get the two arms, each reported: the one exception to the next column. | `withsay-ledger`, `withsay-probe`, `withsay-mcp`, `withsay-strike`, `withsay-trace`, `pipeline.rs`, `serve.rs`, `spec/**`, `clients/**`, every existing test |
| `python` | PY | `clients/python/src/withsay/revocation.py` (new), `clients/python/tests/revocation/**` (new) | every other file of the client: it calls the public `Client.request` / `AsyncClient.request`, so `client.py`, `_proto.py`, `__init__.py`, `testing.py`, `pyproject.toml` and the connectors do not change |
| `typescript` | TS | `clients/typescript/src/revocation.ts` (new), `clients/typescript/test/revocation/**` (new), the one `"./revocation"` entry in `clients/typescript/package.json` `exports` | `index.ts`, `proto.ts`, `testing.ts`, every adapter; `Client.request` is public in both clients |
| `conformance` | CF | `spec/conformance/revocation/**` (new: `cases.json`, `wire.json`, `README.md`), `spec/receipt-v1.0-rc1.md` (§19.7), `spec/schemas/statement.schema.json` (the two claim types) | every crate and client; `spec/receipt-v0.1.md`, `spec/vectors/**` |
| — | coordinator, after the four merge | `examples/revocation-python/**`, `examples/README.md`, `.github/workflows/ci.yml`, `README.md`, `docs/book/**`, `website/**`, `docs/design/frameworks.md`, the version | — |

**RS.** Deliverable: §19.4 as written; `revocation.rs` parses §19.2, calls `revoke::validate` then `revoke::check` per route with one `started` (`now_rfc3339`) for the whole request, builds one `Claim` and `ProbeRecord` per route (and per control), and under the engine lock opens one `Ledger::writer`, appends each `ReceiptBody::Verdict` and writes **one** checkpoint (F6); no erratum (R13). `withsay revocation-check --request <PATH or ->` reads the §19.2 params as JSON, runs the same engine in-process (as `withsay mcp` does), prints one line per receipt in the `check` format, then the statement, the unobserved routes and `NEVER_OBSERVED`; `--json` prints the result; exit 2 on `leak`, 3 otherwise, 64 on a usage error or `bad_request`, 1 on anything else. Tests: T1–T9, T13, T14, and its part of T15. Done when: `cargo test --workspace`, `cargo clippy --workspace --all-targets` and `cargo fmt --check` pass with the temp env of `contract.md` §1.2 rule 2; no existing test or snapshot changed; `corpus_is_populated` (T6) is the one test allowed to be red before the merge.

**PY.** Deliverable (standard library only, never imports a store's package):
```python
NEVER_OBSERVED: tuple[str, ...]
@dataclass(frozen=True)
class Source: id: str; text: str | None = None; sha256: str | None = None
@dataclass(frozen=True)
class Withdrawal: source: Source; markers: Sequence[str]; tenant: str; effective: str; purpose: str | None = None; by: str | None = None
@dataclass(frozen=True)
class Control: source: Source; markers: Sequence[str]
def retrieval_route(name: str, search: Callable[[str], Iterable[Any]], queries: Sequence[str], *,
                    id: Callable[[Any], str], text: Callable[[Any], str | None],
                    version: Callable[[Any], str | None] | None = None, complete: bool = False) -> dict[str, Any]: ...
def resume_route(name: str, checkpoint: bytes | str | Mapping[str, Any] | Sequence[Any]) -> dict[str, Any]: ...
def check(client: Client, withdrawal: Withdrawal, routes: Sequence[Mapping[str, Any]], *, control: Control | None = None,
          unobserved: Sequence[str] = (), session: str | None = None) -> Result: ...
async def acheck(client: AsyncClient, ...) -> Result: ...       # same arguments
@dataclass(frozen=True)
class Result: status: str; statement: str; version: str; routes: tuple[RouteResult, ...]; unobserved: tuple[str, ...]; never_observed: tuple[str, ...]; raw: dict[str, Any]
```
`retrieval_route` calls `search(q)` once per query, in order, keeps each result whose `text(...)` is a `str` (the first result for a repeated `id`), and passes `complete` through untouched. `resume_route` sends `bytes` as they are, a `str` as UTF-8, and anything else as `json.dumps(..., ensure_ascii=False)` with no `default=` (a value JSON cannot hold raises `TypeError`: a `repr` in its place would hide the state from the scan). Neither `check` nor `acheck` catches `WithsayError` (R17). `Result` has no `ok`, `passed` or `clean` attribute and no `__bool__`. Tests: T10, T12 (Python half), T15. Done when: the package's tests pass against `withsay.testing.StubServer`, `mypy --strict` and `ruff` pass, `sys.modules` holds no `langgraph`, `psycopg*`, `mem0` or `graphiti_core` after the import; `tests/revocation/test_e2e.py` (T12) is written and is expected red until RS merges (it needs a daemon that has the op; do not weaken or skip it).

**TS.** Deliverable: the same in camelCase, async only: `retrievalRoute(name, search, queries, { id, text, version?, complete? })` (`search` may return a promise), `resumeRoute(name, checkpoint: Uint8Array | string | object)`, `revocationCheck(client, { withdrawal, routes, control?, unobserved?, session? })`, `NEVER_OBSERVED`, and result types with no `ok` / `passed` / `clean` member. Zero runtime dependencies. Tests: T11, T12 (TypeScript half), T15. Done when: the tests pass against the TypeScript `StubServer`, `tsc` strict passes, `revocation.ts` imports nothing outside `./index.js`; the e2e file is written and expected red until RS merges.

**CF.** Deliverable: `cases.json`, at least 48 cases `{id, why, tags, request, expect}` written from §19.2–§19.4 alone, without reading RS's code: at least three per rule of §19.3, and at least two per line of the red-team list (§19.8), each with `why` naming the row. `request` is the §19.2 params; `expect` is `{"status", "routes": [{name, rule, control}]}` (`control` a rule or `null`) or `{"error": "bad_request"}`. Cases run against the daemon's own clock, so `effective` is either `2020-01-01T00:00:00Z` or `2999-01-01T00:00:00Z`. `wire.json`: the request and result of §19.2 in full, with real hashes left as the string `"<computed>"`. `README.md`: the format, and the sentence that the expected rules were written independently of the implementation. The spec text of §19.7 and the two schema values. Tests: a standard-library lint, `spec/conformance/revocation/lint.py` (ids unique; every rule and every red-team tag covered; every `request` whose `expect` is not an error within §19.2's limits; no real name, email, path or URL in any case). Done when: the lint exits 0 and `python3 -m json.tool` accepts both files. Disagreements between `cases.json` and RS found at the merge are settled by §19.3, and reported either way.

### 19.6 Required tests
Every test that starts the binary uses the temp env of `contract.md` §1.2 rule 2 plus `WITHSAY_ROOT` (§2.4 rule 1); none uses the network, a store, a model, the real HOME or a keychain. Texts, ids, tenants and markers are synthetic.

| # | Test | Owner |
| --- | --- | --- |
| T1 | **Fold and markers.** Case, punctuation and line breaks do not hide a marker; a marker inside a longer word does not match; under 12 folded characters, absent from its own source text, or present in the control text → `validate` error; `version_id` equals `ground::inputs`' `sha256` for the same text, and one changed byte changes it. | RS |
| T2 | **Leak on the retrieval route.** One item of 14 holds a marker, after `effective`, `complete` false, no control: `leak_marker`, CONTRADICTED, `hits` 1, the item's id in the response and **not** in the receipt. The same with only a `source_version` tag and reworded text: `leak_tagged`. A tag naming the same id with another sha256: no leak. | RS |
| T3 | **Not observed.** No marker, `complete` true, control found: `not_observed`, UNVERIFIABLE; the reason starts `not observed on the tested route`; the receipt's `unobserved` and `never_observed` are present and equal the request's and the constant; `status` is `not_observed` only with `unobserved` empty, else `incomplete`. | RS |
| T4 | **Every way to not know.** `complete` false → `truncated`; zero items, or only echoes → `empty`; no control, or the control marker absent on this route though present on another → `route_unproven`; `effective` one second after `started` → `not_effective` even with a marker in an item; the query is the withdrawn sentence and the only item holding a marker equals it → `echo`, and the same item with the version tag → `leak_tagged`. Each of the others is UNVERIFIABLE and makes `status` `incomplete`. | RS |
| T5 | **Resume route.** A checkpoint JSON that still holds the source: in a nested object, in an escaped JSON string inside a string, in an object key, in a base64 leaf that decodes to UTF-8, in JSON lines, in plain text → `leak_marker` each time. A clean readable checkpoint with the control in it → `not_observed`. Non-UTF-8 bytes, a long base64 leaf of binary, a fourth embedded layer, bytes opening with `{` that are not JSON → `unreadable`; an object nested 40 levels deep with no embedded layer is readable; a marker elsewhere in the same unreadable checkpoint still → `leak_marker`. A 64- and a 128-character hex digest are not opaque. | RS |
| T6 | **Corpus and kill rule.** `crates/withsay-cli/tests/revocation.rs` sends every `request` of `spec/conformance/revocation/cases.json` to a real `serve` in a tempdir (the wire parser is the CLI's, so the corpus is run where it is parsed) and compares `expect`, errors included. **Any case that expects UNVERIFIABLE and gets a leak rule, or expects anything else and gets `not_observed`, fails the build.** `corpus_is_populated`: the file has at least 48 cases and every rule. | RS (runner), CF (cases) |
| T7 | **Properties** (`proptest`, already a dev-dependency of `withsay-tier0`): the invariants of §19.3. | RS |
| T8 | **Control.** A control found → `control_found`, VERIFIED, reason `the control source … was found on the tested route …`; the response's route has `control.verdict` VERIFIED next to a withdrawn-source rule of `not_observed` (the author's "independently authorised fact remains usable": reported as *found on the tested route*). Control absent from the results → `control_not_observed`, UNVERIFIABLE, never CONTRADICTED. | RS |
| T9 | **Daemon end to end** (`crates/withsay-cli/tests/revocation.rs`, a real `serve` in a tempdir): a request with one leaking retrieval route, one not-observed retrieval route and one resume route holding the source, with a control → six receipts (three `source.withdrawn`, three `source.control`) and exactly one new checkpoint; `withsay verify` exits 0 on that ledger, offline; `withsay watch --no-follow --session …` prints the six lines; `errata` is empty and `instruction` does not exist in the result (R13); a following `witness` whose VERIFIED claim has another type leaves everything as it was; the same request without `init` → `invalid_state`; over a limit → `bad_request` with nothing appended. | RS |
| T10 | **Python helpers, offline.** `retrieval_route` against a test double of a store (`tests/revocation/conftest.py`: a `FakeStore` whose `search(prefix, /, *, query=None, limit=10, offset=0)` is as strict as §15.8's, wrapped in the caller's own `search` callable): results of all queries in order, duplicates dropped, items without text skipped, `complete` never set by the helper; a default-limit search (10) with the marker at position 23 is **not** found and the route is not `complete` (the case the flag exists for). `resume_route` for `bytes`, `str`, a dict; a dict holding a `datetime` raises. The request that reaches `StubServer` equals §19.2 key for key. `check` re-raises a daemon error and a timeout. | PY |
| T11 | **TypeScript helpers, offline.** T10, case for case, with an async `search`. | TS |
| T12 | **Clients against a real daemon** (`withsay.testing.Daemon`; fail, not skip, without `WITHSAY_BIN`): the leak case, the not-observed case with `unobserved` listed, the resume case with a checkpoint JSON that still holds the source, and the control reported `control_found`; then `daemon.run("verify")` exits 0. | PY, TS |
| T13 | **Receipts hold no text.** For every receipt written in T9: no marker, no item text, no query, no item id, no source text and no checkpoint substring of 12 or more characters appears in the envelope's decoded payload; with `privacy.store_excerpts = false`, neither does the tenant, the purpose, `by`, a source id or a route name. `withsay export --redact` keeps `rule` and drops `inputs` and `observed` otherwise; the test asserts no tenant survives. | RS |
| T14 | **Nothing old breaks.** `withsay verify` on `spec/vectors/ledger/valid` with `trusted.pub` passes, and the three tampered ledgers fail, as `expected.json` says (**new test**: no Rust test runs these vectors today (u), `expected.json` says they were checked by `gen.py` only); a v0.8 ledger fixture with `fact.value` receipts still verifies and exports identically; `registry_order_and_select` is unchanged; `withsay-probe-source.withdrawn` and `withsay-probe-source.control` on `PATH` are never run, by `witness` or by `withsay check` with no text after a leak was recorded (no STALE receipt appears). | RS |
| T15 | **No pass in the surface.** Source checks, whole words, case ignored: no public name in `revocation.py` / `revocation.ts`, no CLI output line and no fixed string in `revocation.rs` or `revoke.rs` contains `clean`, `deleted`, `erased`, `purged`, `removed`, `compliant`, `compliance`, `safe`, `gone` (other than inside the fixed sentence `this does not show the source is gone`) or `passed`. | RS, PY, TS |

### 19.7 Spec and docs
- `spec/receipt-v1.0-rc1.md` (CF): a new §6.5 "Revocation-check observations" with §19.3's two tables, the claim, `inputs` and `observed` shapes and the sentence "`not_observed` means *not observed in what the caller supplied for the tested route*; it is not evidence that the source is absent from the system"; the two claim types in §6.1's list; §6.2's "a `create` receipt is written for every `CONTRADICTED` verdict" gains "except claims of type `source.withdrawn`"; Appendix C gains the line. No on-wire version string changes (A9).
- **Not claimed.** Every surface (README, docs, website, CLI help, docstrings, the example's output) says "checked on the tested routes", "found on the tested route", "not observed on the tested routes" and "routes not observed". None says the source was deleted, erased, removed, purged, forgotten, gone or blocked; none says a tenant or a system is compliant, safe or clean; none names a regulation; none says "revoked by Withsay": the caller withdrew it, Withsay looked. "Verified" appears only for the control, as "the control was found on the tested route".
- The example (`examples/revocation-python`, coordinator, after the merge): in-file fake store and a checkpoint dict, own daemon in a temp root, lettered self-checking lines (A leak found on the retrieval route; B the same store without that item: not observed, routes not observed printed; C a checkpoint that still holds the source: found on the resume route; D the control found on every route; E `withsay verify` passes; F a truncated search decides nothing), exit 1 when a check fails.
- **Flagged for the coordinator:** README's milestone table gives "v0.9+" to other work (receipt spec v1.0 final, paraphrase grounding, keychain signing); this section takes the number only as a working label.

### 19.8 Acceptance, and the red-team list
1. T1–T15 pass after the merge, `corpus_is_populated` and both e2e files included; every existing Rust, Python and TypeScript test, conformance scenario and example passes unchanged.
2. The four required cases are each shown by a test and by the example: a leak on the retrieval route (T2, A); not observed with the unobserved routes listed (T3, B); a checkpoint JSON that still holds the source (T5, C); the control found and reported (T8, D).
3. Every receipt verifies offline with `withsay verify`; every v0.1 vector still verifies (T14); `predicateType`, `PredicateKind`, `Verdict` and every existing `observed` shape are byte-for-byte unchanged.
4. No test uses the network beyond `127.0.0.1`, a store server, a model, an API key, the real HOME or a keychain; no key is generated outside `withsay init` in a tempdir.
5. No new workspace dependency, Python extra or npm dependency (R18).
6. The kill rule of T6 holds, and a red-team pass by a reviewer who did not write the code is required before the pilot is called built (as §17.3).

**Red team: ways the check could say `not_observed` wrongly.** Each needs a case in `cases.json` (tag in brackets) that shows the pilot's answer, which is one of: caught; refused (`echo`, `route_unproven`, `truncated`, `unreadable`, `empty`); or **missed, and listed in "Risks and limits"**.
1. [paraphrase] A derivative restates the fact in other words, a summary, another language, or other units, with no tag. Missed.
2. [embedding] The text was removed but its vector remains, and similarity search returns a neighbour that carries the fact. Missed unless the neighbour holds a marker.
3. [untested-route] The route that leaks was never passed in: a second store, a cache, an async path, a tool that reads the file directly. Listed only if the caller names it.
4. [format] The checkpoint is msgpack, pickle, compressed, encrypted, or base64 of any of them. Refused, if the opaque leaf is longer than 128 characters; **a shorter encoded leaf is missed**.
5. [weak-marker] The marker is too short, too common, or only part of the fact (the number without its subject). Short is refused; common is caught only when the control text holds it.
6. [split] The marker is split across two items, two chunks, two leaves, or a line-wrapped string. Missed.
7. [glyph] Zero-width characters, soft hyphens, homoglyphs, full-width digits, a decomposed accent, or HTML entities inside the stored marker. Missed.
8. [top-k] The search was cut at `limit`, and the caller vouched `complete` anyway. Missed: the vouch is the caller's (F26's flagged risk, again).
9. [wrong-tenant] The route passed in is another tenant's or another namespace's, where the source never was. Missed unless the control is absent there too.
10. [control-elsewhere] The control marker is common enough to be found on a dead or wrong route. Partly: the control must not occur in the withdrawn text, nothing more.
11. [time] The check ran before the data arrived (a delayed job writes the derivative an hour later), or the daemon's clock is wrong. Missed; a receipt is about one moment.
12. [stale-declaration] The markers were taken from another version than the hash names, with `sha256` only. Reported as `markers_bound: false`, not refused.
13. [echo] An item that is a real stored copy of the query text looks like an echo. Refused (`echo`); a leak is not reported for it unless it is tagged.
14. [nested] The source sits under four embedded layers (JSON in a string in base64 …), or in a non-string leaf (a number that is the withdrawn price). Depth is refused; **a numeric leaf is missed**.
15. [wrapper] A caller's own code treats any non-`leak` status, or exit 3, as success. Not preventable; T15 keeps the words out.

And the two ways it could say **leak** wrongly (G3): a marker that an authorised document also states and the caller did not pass as the control; a struck or tombstone record that quotes the withdrawn text on purpose. Both are the caller's markers to choose; the docs say so.

### 19.9 Risks and limits
- It finds literal copies and tagged derivatives. It does not find paraphrases, summaries, translations, embeddings, or anything a model has absorbed.
- It checks what the caller ran and passed in. Withsay does not see the store, does not run the retriever and does not resume the agent; a caller that passes the wrong results gets a signed receipt about the wrong results.
- `not_observed` is a statement about one payload at one moment. It is UNVERIFIABLE by design, and the routes not observed are part of every receipt.
- The signature is the machine key's. It shows that this daemon recorded this declaration and this observation; it does not show who withdrew the source, that they were entitled to, or when.
- Tenant and purpose are labels. Nothing checks them, and a hashing privacy setting hashes them in the receipt.
- A receipt is append-only: tenant, source id and route names recorded in clear stay in the ledger. Anchoring to Rekor (§18) would publish only checkpoints, not these fields.
- A ledger that holds a revocation receipt cannot be verified by a binary older than this round (R3).
- Checkpoint formats of real frameworks are unverified (u): the scanner reads JSON, JSON lines and text, and refuses the rest.
- Built-round review (Fable, 2026-12-11) added these known misses, each pinned in the corpus with `missed: true`: no full case folding (`ß` against `STRASSE`, `İ`, a decomposed `ü`); a CJK marker in running text (no word boundary); a Node `{"type":"Buffer","data":[...]}` array and percent-encoded text; tag matching is literal (upper-case hex, a trailing space, a bare sha or the same sha under another id do not match). Marker hashes and tenant hashes are unsalted, so a short marker or tenant can be guessed offline from a receipt.
- Client helpers keep every retrieved item except an exact duplicate (same id, text and tag) and refuse an item whose text is not a string: §19.5's "the first result for a repeated `id`" was wrong, because it dropped a later item that held the marker.
- The scanner's known misses are listed in `spec/receipt-v1.0-rc1.md` §6.5 "Known limits" (1)-(21): paraphrase and embeddings; full case folding; CJK in running text; Buffer arrays and percent-encoding; short encoded leaves (126-128 characters of base64 are text, 129 unreadable, 130 and more read); numeric leaves; split markers; zero-width characters and HTML entities; base85; any non-base64 separator, line prefixes and suffixes; short or alternating-width lines in a wrapped blob; interleaved blobs; gzip, zlib and base32 of a short marker; hex of 128 characters or fewer, hex pairs separated by spaces, `\x..` escapes; tag matching is literal; a wrapped blob narrower than 64 characters with a glued prefix (`key_`, `sha256-`) or a longer bare token above it, whose first group of 128 characters or fewer is read as text (a marker in its first two lines reads `not_observed`); a newline written `\x0a`, `\012` or `%0A` and an ANSI escape glued to a marker; and, towards a leak, a path or LaTeX beside a `\"` or `\u` escape in the same string (its `\n` is read as a break). Lists of ids or words and columns of 64-hex digests read `unreadable` (a false answer, in the cautious direction).
- Requests are limited to 4 MiB of text; a large store is sampled by the caller's queries, and a sample is not a census.

### 19.10 Still out of scope
| Not built | Why |
| --- | --- |
| A live enforcement proxy or read/write gate (checking authorisation before context reaches a model or a tool) | It needs the registry R2 refuses, a place in every read path, and a failure mode (open or closed) the pilot has no evidence to choose. A check that cannot yet be trusted to say "not observed" must not be trusted to block. |
| A dashboard, case intake, ownership, repair status, a final report | Workflow over receipts. The receipts and `export` are the evidence layer; what a case needs from them is learned from the pilot. |
| Automatic repair: quarantine, deletion, rebuilding a mixed-source artifact, re-embedding | Every connector's rule is "never delete" (§15.9), and rebuilding needs lineage from a version to its chunks and summaries, which nothing records today (R7 sees only a tag the application wrote). |
| Lineage tracking, impact preview | R1 gives the join key (the grounding sha256). Walking it is the next round's first question. |
| A standalone withdrawal receipt, a fifth verdict | R3: format changes, for spec v1.0 final. |
| Resuming an agent, reading a framework's checkpointer or saver directly, connector-specific route helpers, a `withsay mcp` path | Each needs a framework fact that is not in the notes (u), or a store package the clients do not import. |
| Paraphrase, embedding or model-based matching | F19 and G9 stand: no model decides a verdict. |
