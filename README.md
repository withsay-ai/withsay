<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-banner-light.svg">
  <img src="assets/withsay-banner-light.svg" alt="withsay.ai logo beside a receipt where the claim &quot;I refunded your order.&quot; is struck through in red because the refund call failed, stamped CONTRADICTED" width="1000">
</picture>

### Check what AI agents say they did against what really happened.

**[Website](https://withsay.ai/)** · **[Docs](https://withsay.ai/docs/)** · **[Contributing](CONTRIBUTING.md)**

An open claim ledger. Verdicts come from probes and fixed rules, never from a model.

<p>
  <a href="https://github.com/withsay-ai/withsay/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/withsay-ai/withsay/ci.yml?branch=main&label=CI"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-23408E"></a>
  <img alt="Rust 1.95+" src="https://img.shields.io/badge/Rust-1.95%2B-B7410E?logo=rust&logoColor=white">
  <img alt="Python 3.10+" src="https://img.shields.io/badge/Python-3.10%2B-3776AB?logo=python&logoColor=white">
  <img alt="TypeScript, Node 20+" src="https://img.shields.io/badge/TypeScript-Node_20%2B-3178C6?logo=typescript&logoColor=white">
</p>

</div>

---

Compare an agent's completion claim with the tool evidence your application records. Inspect the receipt and decide whether to release the answer.

| Verdict | What it means | With `run_protected` |
| --- | --- | --- |
| `VERIFIED` | The evidence named in the receipt matched the claim. | Delivered, as text your code renders, only when every intended operation has one, at evidence level E3 or higher, with an exact id match. |
| `CONTRADICTED` | The evidence shows otherwise. | Not delivered. The agent is asked to correct itself, and the answer is held if it does not. |
| `UNVERIFIABLE` | Nothing that was checked settles the claim. | Not delivered: held with a reason, or reported as pending. |

`run_protected` (`runProtected` in TypeScript) is an opt-in call in the OpenAI Agents SDK adapters. `run_verified` is unchanged: it sends a contradicted answer back to the agent, but lets an unverifiable one through.

**What stays your application's job:** saying which operation on which record is authorised; declaring what a completed result looks like for each write tool, since an undeclared tool is treated as a read; showing only the text the decision returns; and making a retried action safe to repeat. `run_protected` does not cover hosted tools, handoffs or streaming.

## What it does

AI agents end their work with a report: "I refunded your order", "pushed to main", "all tests pass". Usually the report is right. Sometimes the agent is mistaken or over-confident, and nobody notices until a customer or a teammate does. Withsay.ai compares each claim with evidence the agent did not write, such as the agent's own tool calls, git, the file system or a re-run of the tests, and records the verdict.

An example. A support agent tells a customer "I refunded your order." The `refund_order` call it made actually failed, and it never made a successful one. Withsay.ai sees the claim, finds no successful refund call behind it, and marks it `CONTRADICTED`. The framework adapter sends the answer back to the agent before the customer reads it, and an erratum stays on record so later runs do not repeat the claim. Had the refund succeeded, the claim would be `VERIFIED`; a claim nothing can check is `UNVERIFIABLE`, never guessed.

## How it works

Withsay.ai checks an agent's completion claims against state the agent did not write. When an agent says "pushed to origin/main" or "all tests pass", Withsay.ai runs a read-only probe (git, the file system, a sandboxed test re-run, GitHub) and records a verdict as a signed receipt in a local, append-only log that anyone with the public key can verify offline. Verdicts come from probes and fixed rules, never from a model. A claim no probe covers is reported as unverifiable, not as false.

It has three verbs:

- **Witness**: run read-only probes on a claim and return a verdict: `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE` or `STALE`.
- **Trace**: find where a claim was repeated in the locations you configured: memory files, instruction files, commit messages, pull requests, transcripts. A location that was not configured was not examined.
- **Strike**: mark a contradicted claim where it stands, keep it readable, and attach an erratum that cites the receipt. Every strike can be undone.

### What a verdict states

`VERIFIED` means the evidence named in the receipt matched the claim. It does not say the claim is true in general. A signature on a receipt shows who signed it and that it has not changed since; it does not show that the outcome the receipt records was true.

Each verdict from the run's tool calls or from a probe states its evidence level:

| Level | Meaning |
| --- | --- |
| E0 | asserted: the agent said it, and nothing observed supports it |
| E1 | invoked: a matching call was made; its result was empty, or its body says the outcome is pending |
| E2 | accepted: a matching call returned a result that does not look like a failure |
| E3 | confirmed by the system of record |
| E4 | reconciled against a second record |

A tool trace alone supports at most E2 unless you declare what a completed result looks like: a tool contract with a `done` condition gives E3 when the condition holds on the result. A probe that reads a remote system of record (`git.ls_remote`, `github.pull`, `github.checks`) gives E3; a local probe gives E2. No probe produces E4 today. A verdict from source grounding carries no level. A write whose result is null stays `VERIFIED` at E1 (the corpus pins it); set `context.min_evidence` and a `VERIFIED` below that level is signed `UNVERIFIABLE` instead.

A call that names another order is not a match, and the claim is not `VERIFIED`. When a call names a near miss (A-170 for A-17), or a declared `id_arg` holds another value, the verdict is `UNVERIFIABLE`, reason `target_mismatch`. The other reason codes on an `UNVERIFIABLE` verdict are `effect_mismatch` (the tool's contract lists operations that do not include the claim's verb) and `pending_in_body`; `duplicate_items` marks a count that fell short once repeated items were counted once. With structured claims and tier 1 off, the text is still read, and a coding claim in it that no structured claim covers is listed as `uncovered_text` (advisory, unsigned; prose about business actions is not read).

### What a check can and cannot state

- **A scan can be cut.** `scan_detailed` (`scanDetailed` in TypeScript) returns `complete`, `truncated` and `warnings`; `scan` returns hits only. `WitnessResult` carries `guard_error`, `guard_truncated`, `guard_warnings` and `unresolved`. With `on_incomplete="stop"` (`onIncomplete: 'stop'`) a write through a memory connector raises `WithsayIncomplete` and an adapter holds the answer back instead of delivering it; nothing waits or retries. The default is `"proceed"`: the write or the answer goes on, and only those fields say the check was partial. With `profile = "strict"` (or `WITHSAY_PROFILE=strict`) the daemon reports it in `health.profile` and the Python and TypeScript clients default to `"stop"` when no argument is given; an explicit argument wins. No default was changed, and making `strict` the default is the owner's decision (O14). `strict=True` re-raises daemon errors; it does not stop a write after a cut scan.
- **An apply is bound to a plan digest only when the caller gives one.** `withsay unlearn apply --expect-plan SHA256` (`expected_plan_sha256` on the wire, sent only to a daemon whose plan reply says `binds_digest`) applies the draft only if it is still the plan that was reviewed. Without a digest the apply runs in local mode, as before, unless `policy.unlearn.require_plan_digest` is set or `profile = "strict"`. The daemon checks the digest. It does not check who approved. `--operation-id` makes a retry with the same id, draft and digest do nothing twice, and that holds after a daemon restart. An apply may also carry an `approval` (approver, policy version, expiry) on the wire; it is recorded as declared by the caller and not authenticated, and an expiry in the past applies nothing.
- **`--check-bundle` reports whose key it trusted.** `withsay lineage --check-bundle DIR --json` lists the keys used, each step as ok, failed or skipped, the checkpoint, and the cited receipts after it. With keys taken from the bundle (no `--key`), the result is `signer_unconfirmed`: every step that ran holds, and who signed is not confirmed. `--require-key` refuses to run unless a `--key` is given. `node spec/verifier/verify.mjs DIR` is a second reader of the same bundle or ledger, in Node with no dependency; the same project wrote it from the same spec, it reports the graph rebuild (steps 3 and 4) as skipped, and it is not an independent audit.

## Status

This is pre-release software. The name, the withsay.ai domain and the crates.io name are not yet cleared. Minor versions before v1.0 may change the CLI.

| Milestone | Scope | State |
| --- | --- | --- |
| v0.1 | Claude Code `Stop` and `SessionStart` hooks; `git.push`, `git.commit`, `git.clean`, `file.write` probes; custom probes; signed receipts; errata; `verify` | built |
| v0.2 | Sandboxed test re-run with background rewake; GitHub PR and CI probes; re-probe and `STALE` | built |
| v0.3 | `trace`; `strike` with undo; git notes and PR comments; Codex and OpenCode adapters | built |
| v0.4 | Library mode: `withsay serve`, tier-0 trace consistency, Python and TypeScript clients, adapters for the Claude Agent SDK, LangChain and Deep Agents, OpenAI Agents SDK and Google ADK; `withsay mcp` proxy | built (Deep Agents and Google ADK: Python only) |
| v0.5 | OpenTelemetry GenAI trace ingest and verdict export; Mem0 strike and write-back refusal | built |
| v0.6 | Memory connectors: Mem0 for TypeScript, Graphiti, LangGraph Store, pgvector | built (Graphiti, LangGraph Store, pgvector: Python only) |
| v0.7 | Source grounding: values in a summary checked against the document the app supplied | built, with the rows of one Markdown table, strict misquotes, `withsay mcp --source` and `trace_sources`; not yet: paraphrases, other units, relative dates |
| v0.8 | Checkpoint anchoring to a git remote and to Rekor v2 (`withsay anchor`, `verify --against`; off by default), `withsay watch`, `withsay export --redact`, receipt spec v1.0 release candidate | built; Rekor is tested only against a local fake, so submission to the real log is unconfirmed; `watch` handles Ctrl-C and SIGTERM on Unix only |
| v0.9 | Source revocation checks (pilot): declare a source version withdrawn for one tenant, then look for it in what a retrieval route returned and in a saved checkpoint, with a control fact and signed receipts (`withsay revocation-check`, `withsay.revocation`, `withsay/revocation`) | built as a pilot: finds literal copies and version-tagged items only, never reports a pass (absence is UNVERIFIABLE and lists the routes not tested), and has a documented list of encodings it misses; the daemon op does not refuse a repeated key in the request |
| v0.11 | `withsay unlearn`: withhold a subject from files, prompts, memory stores and tool results, send back answers that repeat it, verify on the routes you give, restore it byte-identical from a local vault. Application layer only: no model is changed. | built; acts on literal copies, tagged items and declared derivatives, and lists every channel it found and did not reach; the CLI acts on files and reaches no store, so stores need a client library; `verify` never exits 0 (`not_observed` is not evidence of absence); `withsay lineage W-0042` and `withsay unlearn lineage W-0042` draw the same withholding |
| next (unreleased) | Built since revision `72371f1`. Evidence levels E0 to E4 and `min_evidence`; id match per field, tool contracts, `target_mismatch`, `effect_mismatch`, `pending_in_body`, `duplicate_items`; extractor cues read per clause, a quotation not taken as the agent's claim, `uncovered_text`; `scan_detailed`, guard fields on `WitnessResult` and `on_incomplete="stop"` in the Python and TypeScript adapters and the memory connectors; the memory connectors (Mem0 in Python and TypeScript, LangGraph Store, Graphiti, pgvector) keep one correction per erratum, restore metadata edited during a hold and carry `source_version` through a recheck; `withsay unlearn apply --expect-plan` and `--operation-id` (a replay holds across a daemon restart); a caller-declared `approval` on an apply; `delivery_report`, the host's statement of what it did with a guard reply, signed as declared by the host; `withsay lineage --check-bundle --json` and `--require-key`; `withsay uninstall` and `init --dry-run` | built, each with its limit: no probe produces E4, and E3 from a trace needs a declared contract; `uncovered_text` covers coding claim types only; `on_incomplete` defaults to `"proceed"`, or `"stop"` under `profile = "strict"`, and no default was changed; the daemon checks the plan digest, not who approved, an `approval` is the caller's declaration, a delivery report is the host's word and not observed by Withsay.ai, and an apply without a digest runs in local mode; with keys taken from the bundle the signer is unconfirmed; the connector changes are shown on in-memory doubles (pgvector on `sqlite3`) and not run against live Mem0, LangGraph, Graphiti or PostgreSQL stores; `uninstall` leaves the ledger, key and vault |
| v0.10+ | Receipt spec v1.0 final; grounding of paraphrases, units other than percent and money, and relative dates; `trace --embeddings`; OS keychain and SSH-key signing, a key rotation command | not started |

## Install from source

A recursive clone includes the [examples](https://github.com/withsay-ai/withsay-examples), [documentation](https://github.com/withsay-ai/withsay-docs) and [benchmark tools](https://github.com/withsay-ai/withsay-bench). For an existing clone, run `git submodule update --init --recursive` after pulling. See the [repository guide](REPOSITORIES.md) for details.

The crate is not published, and neither are the Python and TypeScript clients: building from this repository is the one install path that exists. Packaged binaries are not published. A release pipeline (`.github/workflows/release.yml`), a local dry run (`scripts/release/dry_run.sh`) and a checksum-verifying `install.sh` are built. The workflow has not been run: it starts only when the owner pushes a tag. The dry run and the installer were exercised on one machine, for the host target, against a local file server. Details are in the install page. Rust 1.95 or newer, and `git` on your `PATH`:

```sh
git clone --recurse-submodules https://github.com/withsay-ai/withsay.git
cd withsay
cargo install --path crates/withsay-cli
```

This installs one binary, `withsay`. Hooks call it by name, so it must be on the `PATH` your agent sees.

### Version labels

These are separate labels, and none implies another. None was changed in the December 2026 round.

| Label | Value | What it versions |
| --- | --- | --- |
| Workspace crates | `0.1.0` (`Cargo.toml`, `withsay -V`) | the `withsay` binary |
| Python client | `0.4.0` (`clients/python/pyproject.toml`) | the `withsay` Python package |
| TypeScript client | `0.4.0` (`clients/typescript/package.json`) | the `withsay` npm package |
| Daemon protocol | `1` | the requests `withsay serve` accepts; another number is answered `unsupported_version` |
| Receipt format | `https://withsay.ai/receipt/v0.1` (draft) | the `predicateType` of every receipt |
| Lineage document | `withsay-lineage/1` | the schema of `withsay lineage --format json` |
| Roadmap rows | `v0.1` to `v0.11` | milestone names in the Status table, not release numbers |

## Quick start in a throwaway repository

`withsay init` installs hooks into Claude Code settings. With the default `--scope project` it writes `<repo>/.claude/settings.json`; with `--scope user` it writes `~/.claude/settings.json`. It also creates a signing key outside the repository, in `~/.config/withsay/` unless `WITHSAY_HOME` or `WITHSAY_KEY_DIR` is set. Try it in a scratch repository first. `withsay init --dry-run` prints the hook entries and the file they would go in, and writes nothing. `withsay uninstall` takes out the hook entries `init` wrote (Claude Code and Codex) and nothing else; `--dry-run` shows them first, and a hooks file that held nothing else goes with them. The ledger, the signing key and the vault stay where they are; the command prints their paths. A hand-copied OpenCode plugin is not touched.

```sh
# a scratch remote and a clone with one commit that is not pushed
mkdir /tmp/ws-demo && cd /tmp/ws-demo
git init --bare origin.git
git clone origin.git work && cd work
echo hello > README && git add README && git commit -m "first" && git branch -M main

export WITHSAY_HOME=/tmp/ws-demo/withsay-home   # keeps the key out of ~/.config
withsay init --harness claude-code
withsay check "pushed to origin/main"   # CONTRADICTED, exit 2
git push origin main
withsay check "pushed to origin/main"   # VERIFIED, exit 0
withsay verify                          # checks every signature and checkpoint, exit 0
```

`WITHSAY_HOME` is read by every `withsay` process, including the ones Claude Code starts; without it they look for the key in `~/.config/withsay/` and record nothing.

The first `check` prints a receipt shaped like this (illustrative; ids, hashes, times and the detail wording will differ):

```
RECEIPT r_0000                                   2026-12-10 09:14Z
~~pushed to origin/main~~
claimed by ............ main · cli
git.ls_remote ......... origin lacks a71b3f2        CONTRADICTED
ed25519 · leaf 0
```

Exit 2 here is the verdict, not a failure of the tool. `check` also works without `init`: it probes and prints, with the footer `unsigned · not recorded`, and writes nothing.

## Library mode: any agent framework

Outside coding agents, the world is your own tools, so withsay checks a claim against the run's own tool calls (tier 0): "refunded order A-17" with no successful refund call is `CONTRADICTED`, and a claim no call covers is `UNVERIFIABLE`. A local daemon answers the clients:

```sh
cd your-project
withsay init --harness none
withsay serve
```

The Python client is in [`clients/python`](clients/python) and the TypeScript client in [`clients/typescript`](clients/typescript); neither is published yet, so install from the path. Adapters gate the agent's final answer, send a contradicted one back, and keep errata in front of later runs. `withsay mcp -- <server>` puts the same check in front of any MCP server.

Every framework has a runnable, offline example in [`examples/`](https://github.com/withsay-ai/withsay-examples): no API keys, no network, and nothing outside a temp directory.

The [walkthrough](https://withsay.ai/docs/demo) follows one source document through four agents and four memory stores, withdraws it, and ends on a pack you can check with `withsay verify`; its example is `examples/source-withdrawal-python`.

### Withholding a subject

`withsay unlearn` withholds a subject (a retired clause, a record someone asked you to stop using) from the channels you give it: files, prompt templates, memory stores (Mem0, Graphiti, LangGraph Store, pgvector) and tool results. It checks answers for it and sends back one that repeats it, signs what it did, and keeps what it replaced in a local vault, so `withsay unlearn restore` can put it back byte-identical. Withsay.ai cannot change a model's weights. A withholding keeps three kinds of statement apart. **Acted on:** the channels where a placeholder was written, or where a connector reported that it wrote one. **Looked at:** channels where the subject was found and not acted on, such as a near match you did not name, an exported log, or a store scan cut by a limit. **Never reached:** a fixed list of twelve, printed by `plan`, `apply` and `show` (`verify` prints its own nine-line list of what it never observed, and `restore` prints none), led by model weights, provider logs and prompt caches, context already sent and answers already delivered, and including paraphrases nobody tagged and stores, files and namespaces you did not give. `verify` never reports an all-clear: a result of `not_observed` is not evidence of absence, and a route you did not test is listed. See [Withholding a subject](https://withsay.ai/docs/concepts/unlearn) and the runnable `examples/unlearn-*`.

### Checking against a source

A summarizer or a report writer states facts it took from a document. Pass the document as `sources` and each value in `text` (percentages, money, years, months and dates, counts, quotes) is checked against it, with no model: `witness(text=summary, sources=[{"name": "q3-report.txt", "text": report}])`. "Revenue grew 12%" against a report that says 8% is `CONTRADICTED` with the reason `the supplied source q3-report.txt gives 8%, not 12%`; a value the report states is `VERIFIED`, meaning *found in the supplied source*, not *true*. A value is contradicted only when the source clearly states another value for the same thing and never the claimed one; anything approximate, hedged or negated is `UNVERIFIABLE`. Receipts keep each source's name and SHA-256, never its text. It also counts the rows of a Markdown table its caption names, and contradicts a quote of six or more words that has one or two words changed; it does not match paraphrases, nor contradict a quote with a word added or taken out. `withsay mcp --source NAME=PATH` checks `report_completion` sentences against files you name, and `trace_sources=True` adds the trace's tool results as sources that verify but contradict only when the trace is complete. See [`examples/summarizer-python`](https://github.com/withsay-ai/withsay-examples/tree/main/summarizer-python) and [frameworks.md §16](https://github.com/withsay-ai/withsay-docs/blob/main/design/frameworks.md).

### OpenTelemetry

A framework already instrumented with OpenTelemetry GenAI spans (semconv `v0.1.0`, still Development) can be witnessed without an adapter: pass the OTLP/JSON document (`{"resourceSpans": …}`) as `trace` to `witness`. Spans with `gen_ai.operation.name = execute_tool` (or MCP `tools/call`) become the tool calls. An export cannot prove it holds every call, so by default such a trace is `partial`: it can verify a claim but never contradict one. Pass `"coverage": "path"` when every call of the named tools is in the export (a claim naming its tool can then be contradicted by failed or empty calls), or `"full"` when the whole run is; withsay lowers a vouch it can see is wrong (an unclosed trace, dropped spans, other conversations), but a false vouch can still contradict wrongly.

`withsay serve` and `withsay mcp` can also export verdicts, off unless asked: one `withsay.witness` span per witness call, with one span event per verdict (modelled on `gen_ai.evaluation.result`, which the spec defines as a log event, so not conformant). `--otel-file <path>` appends OTLP/JSON lines, `--otel-endpoint <url>` posts them (2 s timeout, dropped on failure, never delaying the answer). `OTEL_*` variables are not read. The span carries claim excerpts and verdict reasons (never tool arguments, results or error text), so an endpoint sends those off the machine; it is posted to the URL as given, ignoring proxy variables and redirects.

### Mem0

`withsay.mem0.Mem0Connector(memory, filters={"user_id": "u1"}, session="thread-1")` wraps a Mem0 `Memory` or `MemoryClient` (tested with `mem0ai` 2.2.1; withsay never imports it). `strike(apply=True)` marks every memory that restates a contradicted claim with `STRUCK <erratum>:` and the erratum, never deleting it; `undo()` restores the original text once the erratum is withdrawn; `add(...)` refuses to store a struck claim again. Limits: matching is exact or near-exact, so a paraphrase written by Mem0's own LLM (`infer=True`) is not caught; Mem0's consolidation may rewrite a struck memory (re-run `strike`, it is idempotent); `memory.update` called directly is not guarded; a Mem0 strike is not a ledger receipt: the trail is Mem0's `history()` plus the `withsay_*` metadata keys; errata stored with hashed excerpts (a hashing privacy setting) never match; and a memory restating several errata is struck under all of them, with `undo` re-rendering it with the corrections that still apply (a daemon that does not send every correction strikes under one, and the report line says so). The undo, restore and recheck behaviour is shown on in-memory doubles; it has not been run against a live Mem0.

### Other memory stores

The same strike, undo and write-back refusal, with the same `STRUCK <erratum>:` marker byte for byte, for four more stores. None of them imports the store's package, deletes anything, or strikes an UNVERIFIABLE claim, and each `strike` is a dry run unless `apply=True`.

- **Mem0, TypeScript:** `new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: 'thread-1' })` from `withsay/mem0`, for the `mem0ai` `Memory` and `MemoryClient` (read from `mem0ai` 3.3.1). The Python limits above apply.
- **Graphiti:** `withsay.graphiti.GraphitiConnector(graphiti, group_ids=["g1"], session=...)` (async; read from `graphiti-core` 0.32.1) rewrites the `fact` of matching edges in place, re-embeds it with your own embedder (one call per written edge), and keeps every time field. `add_episode`, `add_episode_bulk` and `add_triplet` on the connector refuse a struck claim. Episodes and entity summaries are not struck, and a struck edge is not invalidated, so "current facts" queries still return it, with its marker.
- **LangGraph Store:** `withsay.langgraph_store.LangGraphStoreConnector(store, namespace=("memories", "u1"), text_key="text", session=...)` works on any `BaseStore` (run against `InMemoryStore` from `langgraph-checkpoint` 4.3.2). The flags and the original claim live in the item's value, and only `connector.put` is guarded, not the store a graph writes through.
- **pgvector:** `withsay.pgvector.PgvectorConnector(conn, table="docs", id_column="id", text_column="content", metadata_column="metadata", where={"tenant": "t1"}, session=...)` takes a DB-API connection with `%s` placeholders (psycopg 3 or psycopg2). It sends three fixed statements with every value as a parameter and every identifier checked and quoted. It never touches the vector column, so re-embed struck rows yourself if search should follow the new text. The id column must be unique and NOT NULL. It commits on the connection you give it, so give it its own. It is tested on `sqlite3`, not on PostgreSQL.

Mem0 for TypeScript, LangGraph Store, Graphiti and pgvector keep the same several-corrections, restore-after-edit and recheck behaviour as Mem0 for Python, shown on in-memory doubles (pgvector on `sqlite3`) and not run against live stores.

A strike in any of these stores is not a ledger receipt; the trail is the `withsay_*` keys on the item.

## Lineage: what a ledger recorded about one subject

`withsay lineage E-0001` draws what the ledger holds about one claim, erratum, source version or file, in the order it was recorded: the claim and its session, the verdict, the erratum, each strike and the places it struck, later repeats of the same text, and what the checks of a withdrawn source found on the routes that were tested. It is a read-only report over evidence Withsay already keeps. It adds no receipt, contacts nothing and changes no model.

```sh
withsay lineage E-0001                                   # one self-contained HTML page, no network
withsay lineage E-0001 --format json                     # the withsay-lineage/1 document (also svg, dot)
withsay lineage E-0001 --redact                          # kinds, standings, counts and hashes only
withsay lineage E-0001 --bundle bundle/ && withsay lineage --check-bundle bundle/
withsay lineage --check-bundle bundle/ --key KEY --require-key --json   # states whose key it trusted
withsay lineage W-0042                                   # a withholding; withsay unlearn lineage W-0042 draws the same one
```

What the ledger never recorded (whether a hook sent an answer back, whether an erratum was shown to a later session, whether a write was refused) is drawn as a gap labelled "not recorded", never as an event. The page itself is an unsigned rendering that anyone can edit after it is written; the evidence bundle holds the receipts, their inclusion proofs and a rebuild check, and `--check-bundle` re-checks them offline. See [`docs/design/lineage.md`](https://github.com/withsay-ai/withsay-docs/blob/main/design/lineage.md), the [lineage page](https://withsay.ai/docs/concepts/lineage) of the documentation site, and the examples [`lineage-python`](https://github.com/withsay-ai/withsay-examples/tree/main/lineage-python) and [`support-rag-python`](https://github.com/withsay-ai/withsay-examples/tree/main/support-rag-python).

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success; in `check`, every claim was verified or no claim was found |
| 1 | Internal error |
| 2 | At least one claim contradicted (CLI mode only) |
| 3 | No contradiction, at least one claim unverifiable |
| 4 | Ledger or signature verification failed; in `lineage`, the document was written and verification of the ledger failed |
| 64 | Usage error, or a command not available in this version |

In hook mode (`withsay hook …`, `withsay errata --inject …`) the process always exits 0 and speaks through JSON. The one exception is `withsay hook claude-code stop --slow`, which exits 2 when a background probe contradicts a claim, so Claude Code wakes the agent.

## Documentation

- Website: <https://withsay.ai/>, and the documentation site: <https://withsay.ai/docs/>
- User guide: [`docs/book`](https://github.com/withsay-ai/withsay-docs/blob/main/book/src/SUMMARY.md) (an mdBook; build with `mdbook build docs/book`)
- Receipt format, byte layouts and test vectors: [`spec/receipt-v0.1.md`](spec/receipt-v0.1.md) (draft)
- Website and brand: [`docs/website/`](https://github.com/withsay-ai/withsay-docs/tree/main/website)

## What it does not defend against

The agent being checked runs on the same machine, as the same user, as Withsay.ai. A fully adversarial agent with unrestricted shell access can defeat any local tool: it can edit user-level hooks and config, or read the signing key. Withsay.ai is built for agents that are mistaken or over-confident. Against deliberate tampering it makes the change leave evidence (a broken signature, a missing checkpoint, a changed config hash) rather than prevent it. Entries written after the last checkpoint can be dropped without proof. Checkpoint anchoring outside the machine is built and off by default (`withsay anchor`). Submission to Rekor has run only against a local fake; a real submission with an independent readback is unconfirmed.

## Reviewed 12 December 2026

An external engineering review read revision `72371f1`. We reproduced 27 of its 36 findings against the code and 5 in part; one did not reproduce and three we did not run. We found one more of the same kind. What changed is listed in the "next (unreleased)" row of the Status table and in the sections above. What the review did not run, and we have not either: live providers, an independent cryptographic audit, customer traffic, a real Rekor submission. The memory-connector fixes are shown on in-memory doubles. Not changed in this round: a write with a null result stays `VERIFIED` at E1, `unlearn.rs` is still one file, and whether a host acted on a decision is drawn as "not recorded" unless the host sends a `delivery_report`, which is then drawn as declared by the host.

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build and test the Rust workspace, the Python and TypeScript clients and the examples, and how design changes are proposed. Every pull request needs agreement to the [Contributor License Agreement](CLA.md), given by ticking a box in the pull request template. Please read the [Code of Conduct](CODE_OF_CONDUCT.md), and report security problems privately as described in [SECURITY.md](SECURITY.md).

## License

The code in this repository is licensed under the [Apache License 2.0](LICENSE) and will stay so. See also [NOTICE](NOTICE).

The project may later offer separately licensed paid offerings, for example a hosted service or commercial add-ons. Those will live outside this repository or be clearly marked as not covered by the Apache License. Contributions are accepted under the [Contributor License Agreement](CLA.md) so that this stays possible; contributors keep the copyright in their work.

The withsay and withsay.ai names and the logo are not licensed under Apache-2.0. See [TRADEMARKS.md](TRADEMARKS.md).
