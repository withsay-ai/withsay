# Response to the engineering review of 12 December 2026

Status: plan. Reviewed revision: `72371f1` (local `main`). Review: `Withsay-Engineering-Review.pdf`, 22 pages, with the
reviewer's check scripts (`WithsayChecks.py`, `WithsayCrosscheck.mjs`).

This document does three things: it records which findings were reproduced against the code (§1), it says what will
be built here, what needs people or systems outside this repository, and what is declined (§2), and it gives work
packages that one implementing agent each can execute in parallel (§4 onward). Nothing in §4 onward is built yet.

Withsay.ai changes no model. Nothing below changes model weights and no text may imply it.

## 0. How the findings were checked

- The reviewer's Rust cases on pages 5 to 7 were predictions from reading source. Each was run here against the
  daemon built from this revision (`target/debug/withsay`, built after the last change to `crates/` other than one
  test file), through the Python client's `witness`, `unlearn_plan` and `unlearn_apply`.
- The reviewer's Python script was run again at this revision (`python3 -I`, from another directory): 21 checks, 10
  hold, 11 miss, the same eleven as the review reports. Those eleven use in-memory doubles with replacement writes.
  **No finding about a memory connector was run against a real store here**: `mem0` and `langgraph` are not installed
  in the client environment, and the only live script (`examples/mem0-python/real_mem0.py`) needs a network key.
- The reviewer's Node script does not run on the Node installed here (26; it needs the `transform` mode of Node 24).
  Its three checks were repeated against the built `clients/typescript/dist` and miss in the same way.
- A partial check was produced with the real daemon, not a simulated reply: apply a withholding, then replace the
  salt file in the temp key directory. `unlearn_scan` of a text that holds the withheld marker answers
  `{"hits": [], "warnings": ["salt mismatch: … the guard cannot match it …"]}`; `Client.scan` returns `()`;
  `refuse(..., strict=True)` returns and the write goes on; `witness` sends `guard_warnings` and `WitnessResult`
  holds none of it. The `truncated` flag itself (`crates/withsay-cli/src/unlearn.rs:3479`) was not produced end to
  end; it travels the same converter.
- The pinned corpora were replayed in a Python model of the three rule changes that apply to every caller (the id
  rule, pending in a result body, distinct counts): 20 scenarios and 80 rows of `synthetic.jsonl`, 103 claims, zero
  differences. This is a model of the Rust rule, not the Rust rule; WP1 repeats it in Rust before changing code.
- Not run here: the full workspace test suite, the latency job, any tier-1 probe against a real remote, any live
  provider.

Repro scripts used (scratch, not committed): a `witness` table of nine trace cases and ten sentences; a two-page
`unlearn_plan` followed by `unlearn_apply`. Their inputs and outputs are quoted in the table.

## 1. Verified findings

Status is one of CONFIRMED (reproduced here), PARTLY, NOT REPRODUCED (with what was run), ALREADY FIXED.

| # | Page | Finding | Status | Where, and the minimal case |
|---|---|---|---|---|
| F1 | 3, 10 | An edited correction reason is lost on undo | CONFIRMED (doubles; TS on built dist) | `clients/python/src/withsay/_strike.py:79-91` and `clients/typescript/src/strike.ts:73-87`: `intact` checks the marker lines, the `ERRATUM <id>: ` prefix and the receipt suffix, not the reason between them. Replace the reason with "Reviewed by finance", call `undo()`: the note is overwritten by the original. Mem0 and LangGraph connectors both. |
| F2 | 3, 10 | Undo of one of two corrections leaves the other claim unmarked | CONFIRMED (doubles) | `reasserts` returns one erratum (`client.py:79`, daemon `reasserts` op); `mem0.py:129-146` stores one erratum id; `undo` (`mem0.py:148-175`) writes back the whole original without asking whether another erratum still applies. Item "Refund issued; Ticket closed", erratum A withdrawn, B active: after `undo()` the text is unmarked. |
| F3 | 3, 11 | `source_version` is dropped on recheck | CONFIRMED | `mem0.py:240-244`, `langgraph_store.py:259-264`, `graphiti.py:240-242`, `pgvector.py:380-382` and `clients/typescript/src/mem0.ts:162-164` call the route builder without its `version` extractor. `locate()` returns the tag; `reprobe()` returns the same item without it. The generic builder keeps it when given (`revocation.py:116-139`, `revocation.ts:64-93`). |
| F4 | 3, 10 | Restore overwrites metadata edited during the hold | CONFIRMED (doubles) | `mem0.py:229` writes `dict(original.metadata)`; `langgraph_store.py:253` puts the whole earlier value; `mem0.ts:150-151` sends the original metadata. Set `review: approved` during the hold, restore: it reads `draft` again. |
| F5 | 3, 9 | `Client.scan` keeps only hits | CONFIRMED (real daemon) | `client.py:91-98` (`_hits`), used by sync and async `scan`; `clients/typescript/src/index.ts:101-105`. `{"hits": [], "truncated": true, "warnings": ["limit"]}` and `{"hits": []}` decode to the same value. |
| F6 | 3, 9 | `WitnessResult` drops `guard_error`, `guard_truncated`, `guard_warnings` | CONFIRMED (real daemon) | `_proto.py:92-128`; no such field in `clients/typescript/src/proto.ts`. |
| F7 | 3, 9 | `strict=True` only re-raises daemon errors; a write goes through after a partial scan | CONFIRMED (real daemon, with a guard warning) | `_strike.py:103-121`; `strike.ts:104-121`. |
| F7b | (new) | A daemon without `unlearn_scan` reads as "no hits", also under `strict` | CONFIRMED by reading | `_strike.py:124-130` returns `()` on `unknown_op`. Not in the review; same class as F7. |
| F8 | 4 | The CLI unlearn module is one file of more than 4,700 lines | CONFIRMED | `crates/withsay-cli/src/unlearn.rs`: 4,709 lines. |
| F9 | 4 | An interrupted store write cannot be told from a completed one by operation id | PARTLY | `resume` exists (`unlearn.rs:804`, `:1942-1955`, `:2107`) and signs only what is new (`:415`). There is no operation id on the wire. The "store write succeeds, then the client disconnects" sequence was not run here. |
| F10 | 5 | A future or negative cue in a sentence drops every assertion in it | CONFIRMED | `crates/withsay-extract/src/lib.rs:741-776` classifies the whole sentence; `:93-95` then emits no hit. "I pushed to origin/main and I'll open a PR tomorrow." gives zero claims; "I pushed to origin/main." gives one `git.push`. Same for the review's second sentence on page 5 (tests reported, deploy denied). |
| F11 | 5 | With structured claims and Tier 1 off, the text extractor is skipped | CONFIRMED | `crates/withsay-cli/src/engine.rs:403-405`. A report of one read plus the text "I pushed to origin/main. I wrote src/a.py." returns one verdict, for the read. |
| F12 | 5 | A quotation is attributed to the agent | CONFIRMED | `The report says "all tests pass." I reran only unit tests.` yields a `test.pass` claim with excerpt `all tests pass`. |
| F13 | 5 | "It should be fixed now." infers a confirmed repair | NOT REPRODUCED | The sentence yields no claim at all (no rule covers "fixed"), so nothing is confirmed. The hedge is not recorded either, because there is no claim to carry it. |
| F14 | 6 | A claim about A-17 matches a call naming A-170 | CONFIRMED | `crates/withsay-tier0/src/lib.rs:406-427` (`norm`, `leaves`) and `:671-673`: lower-cased alphanumerics of all leaves concatenated, then substring. Result: `VERIFIED, trace shows refund_order succeeded`. Also VERIFIED: id `17` against `amount: 1700`; id `A-17` against two separate fields `"xa"` and `"17"`. |
| F15 | 6 | The tool is optional on the claim; any fitting write naming the id matches | CONFIRMED | `lib.rs:676-680`. Claim "refunded order A-17", only call `update_shipping {order_id: A-17}`: `VERIFIED, trace shows update_shipping succeeded`. |
| F16 | 6 | A pending status in the result body is a match; the pending flag is handled | CONFIRMED | `lib.rs:444-447`, `:496-508`. `refund_order` returning `{"status": "pending"}`: VERIFIED. The same call with `pending: true`: UNVERIFIABLE. |
| F17 | 6 | Items are summed across calls for "distinct files" | CONFIRMED | `lib.rs:649`. "read 20 distinct files", two calls each returning the same ten rows: `VERIFIED, trace shows 20 items read`. |
| F18 | 6 | A null write result counts as a match | CONFIRMED, by design | `lib.rs:698`; pinned by `spec/conformance/scenarios/10-write-null-result.json` (`VERIFIED`, `matched`) and by four `write_empty_result` rows of `spec/conformance/corpus/synthetic.jsonl`. |
| F19 | 6 | `Matched` maps to VERIFIED | CONFIRMED | `crates/withsay-core/src/verdict.rs:200`. |
| F20 | 7 | A verdict has tier, probe, reason and receipt, and no statement of how strong the evidence is | CONFIRMED | Wire verdict keys: `claim_id, display, erratum_id, excerpt, index, probe, reason, receipt, repeat, rule, tier, type, verdict`. |
| F21 | 7 | Git, CI and PR cases (fork remote, test subset, closed PR) | NOT REPRODUCED (not run) | The tier-1 probes were not run here. WP1 starts with tests for these; nothing is asserted about them now. |
| F22 | 8 | The bundle check does not say in machine-readable form who was trusted and what was skipped | PARTLY | `crates/withsay-cli/src/bundle.rs:664-764` prints "keys taken from the bundle: not independently trusted", one line for a redacted bundle (signatures, citations and rebuild not checked) and what was carried. Missing: a JSON result per step, the key ids used, the checkpoint checked against, the verification time, the uncovered tail as data, and a mode that refuses to run without a supplied key. With the bundle's own keys and no failure the exit code is 0. |
| F23 | 8 | No shipped fixtures for key rotation, a retired key, or an own-key-only bundle | PARTLY | Unit tests build rotation receipts (`bundle.rs:786`). No such fixtures were found under `spec/`; the search was not exhaustive. |
| F24 | 8 | No second-language verifier | CONFIRMED | `spec/vectors/gen.py` generates and self-checks vectors in Python and says its ledgers have "not been compared with the Rust writer". Nothing else reads a ledger. |
| F25 | 8 | Rekor submission is unconfirmed against the real log | CONFIRMED | `README.md:56` says so itself. |
| F26 | 12 | Delivery, and some other events, are not recorded | PARTLY | Sightings with their reply, store actions with readback, and route checks are signed today. Whether the host acted on a decision is not: `docs/design/lineage.md` §4.3 draws it as "not recorded". Explicit parent ids for causal edges were not audited here. |
| F27 | 13 | The live lineage test was paced by 25 ms | CONFIRMED | Commit `72371f1` adds `sleep(25 ms)` to the appender in `crates/withsay-cli/tests/lineage.rs` and changes nothing else. |
| F28 | 13 | CI counts and latency figures | NOT REPRODUCED (not run) | Not run here; they are CI data. |
| F29 | 14 | Install needs a Rust build and local client paths | CONFIRMED | `README.md:68` (`cargo install --path crates/withsay-cli`). |
| F30 | 14 | The README contradicts itself on anchoring | CONFIRMED | `README.md:56` (anchoring built, off by default) against `README.md:186` ("not available yet (planned for v0.7+)"). |
| F31 | 14 | Version labels refer to different things | CONFIRMED | Workspace `0.1.0` (`Cargo.toml:6`), Python and TypeScript clients `0.4.0`, roadmap rows up to `v0.11` (`README.md:58`), daemon `protocol: 1`. |
| F32 | 14 | "every place" overstates the trace | CONFIRMED | `README.md:40`, `docs/site/content/docs/index.mdx:37`. |
| F33 | 14 | No uninstall | CONFIRMED | `README.md:75`, `docs/site/content/docs/install.mdx:69`, `docs/book/src/install.md:42`. |
| F34 | 14 | Lineage command routing is unclear | PARTLY | `concepts/lineage.mdx:97` already shows `withsay lineage W-0042`. `README.md:58` still says `withsay unlearn lineage` "is not available yet"; the binary has it. |
| F35 | 15 | `ApplyP` has no expected digest and the daemon checks no approval | CONFIRMED | `unlearn.rs:800-807`. Plan one channel (digest `e3ef…`, one occurrence), extend the same draft with a second channel (same draft id `P-f61efa9d`, digest `cc02…`, two occurrences), apply by draft id: both items are acted on. An unknown `expected_plan_sha256` in the request is ignored without a word. |
| F36 | 15 | Tenant separation, key custody, managed roles | NOT REPRODUCED (not run) | Not tested. The daemon is a local, single-user tool; `README.md:186` states the same-user limit. |

Counts, of the review's 36 findings: 27 CONFIRMED (one by design, F18), 5 PARTLY, 4 NOT REPRODUCED (F13 was run and
did not reproduce; F21, F28 and F36 were not run), 0 ALREADY FIXED. One more was found here and confirmed (F7b).

## 2. Decisions

### 2.1 Build here, now (A)

| Priority | What | Packages |
|---|---|---|
| P0.1 | Action identity: bounded per-field id match, typed tool contracts, effect binding, pending in body, distinct counts, evidence levels E0 to E4 as an additive field | WP1 |
| P0.2 | Partial evidence: `scan_detailed` in Python sync, Python async and TypeScript; guard diagnostics on `WitnessResult`; an explicit policy that stops a write or a delivery when a mandatory check was cut or unavailable | WP0, WP4, WP5, WP6, WP7, WP8, WP9, WP10 |
| P0.3 | Memory consistency: digest of the whole rendered correction, one correction record per erratum per item, restore that keeps metadata edited during the hold | WP1 (daemon `errata` list), WP6, WP7, WP8 |
| P0.4 | Recheck versions: `source_version` carried through `reprobe` in every Python connector and the TypeScript one | WP6, WP7, WP8 |
| P1.1 | Plan approval bound to a digest in the daemon; operation id; the old request kept as a labelled local mode | WP2, WP11 |
| P1.2 | Bundle check that reports its trust root and every skipped step as data; an audit of causal parent ids; the signed shape of a host delivery report, as a proposal | WP3, WP12 |
| P1.3 | Scoped uninstall, install and first-receipt docs, a generated compatibility table | WP13, WP16 |
| P1 | Extractor: cues apply per clause; quotations are not the agent's claim; text assertions outside a structured report are listed | WP1b, WP1 |
| P1 | A second, small ledger verifier in another language | WP14 |
| P2 | Restart-injection tests for `unlearn`, as the first step toward a state-machine split | WP15 |

### 2.2 Design choices that bind every package

1. **Old corpora keep passing, so the fix is mostly additive.** `spec/conformance/scenarios/10` pins a null write
   result to `VERIFIED/matched`, and `synthetic.jsonl` pins `true_success` rows whose tool name does not contain the
   claim's verb (`submitted` with `return_delivered_order_items`). Therefore:
   - The id match becomes stricter for everyone (F14), and so do pending bodies and distinct counts. The replay of
     §0 found no pinned case that depends on the old behaviour; WP1 repeats the replay in Rust before changing code.
   - Effect binding (F15) and "confirmed" (F16, F18) are **not** inferred from tool names. They come from a typed
     tool contract the caller declares, and from the evidence level every verdict now carries. A caller that needs
     more than "a call was made" sets `min_evidence`.
   - `target_mismatch` is a `reason_code` on rule `weak` (verdict UNVERIFIABLE). `TraceRule` gains **no** variant:
     it is a closed enum inside signed receipts, and an older reader must still parse a newer ledger.
2. **Evidence levels are stated, never inflated.** E0 asserted, E1 invoked, E2 accepted, E3 confirmed by the system
   of record, E4 reconciled against a second record. Tier 0 alone gives at most E2 without a contract and E3 with a
   contract whose `done` condition holds on the result. Tier-1 probes that read the system of record (git remote,
   CI, PR state) give E3. **No probe produces E4 in this round**, and the docs say so.
3. **`strict` keeps its meaning.** It re-raises daemon errors. Stopping on an incomplete check is a new, explicit
   option, `on_incomplete="stop"` (`onIncomplete: 'stop'`), default `"proceed"`. Changing what `strict` does would
   start failing writes for existing callers.
4. **The daemon binds a digest; it does not authenticate an approver.** `unlearn_apply` takes
   `expected_plan_sha256` and `operation_id`. An `approve(...)` record with approver identity, policy version and
   expiry is declined for now: the daemon runs as the same user as the caller and cannot establish who approved. A
   signed "approved by" field would read as authorisation it cannot back.
5. **The delivery event is designed, not built, in this round.** What the host did with a decision would be a new
   signed statement. The sighting path already carries a delivery marker (`unlearn.rs`, `DELIVERED_KEY`), and a new
   statement touches closed enums in `withsay-core` and the receipt spec. WP12 audits parent ids and writes the
   proposed signed shape for the owner to accept; the op follows in a later round.
6. **No version number changes.** WP16 generates a compatibility table from the manifests; which labels to bump,
   and whether to align them, is the owner's call.
7. **No new dependency.** WP14 uses Node's built-in Ed25519. If a package finds it needs one, it stops and reports.

### 2.3 Needs people or systems outside this repository (B): owner actions

None of these is done, and no package may write as if it were.

| # | Owner action | From the review |
|---|---|---|
| O1 | Decide the version labels (workspace `0.1.0`, clients `0.4.0`, roadmap `v0.11`, protocol `1`) and whether to align them | p. 14 |
| O2 | Publish versioned binaries and client packages with checksums (release accounts and signing are the owner's) | p. 14, P1.3 |
| O3 | Live-provider matrix: Mem0 OSS and platform, LangGraph stores, Graphiti with a graph database, pgvector on PostgreSQL, each with accounts or services and a nightly job | p. 3, 10, 11, 13 |
| O4 | Run the paired undo and restore cases on those real stores before any support statement for a provider | p. 3, 10 |
| O5 | Independent cryptographic audit of the receipt and bundle formats | p. 8, 22 |
| O6 | A real Rekor submission with an independent readback | p. 8 |
| O7 | Usability test: 10 first-time users to a first receipt in five minutes; 10 users on the receipt and lineage pages | p. 14, 19 |
| O8 | Double-labelled extraction set (1,000 claims, whole projects held out) and the precision and recall figures | p. 5, 18 |
| O9 | The supervised pilot of pages 16 and 17 (one real framework, two real stores, a delivery recorder), its cost record and the paid continuation | p. 16, 17 |
| O10 | Customer evidence: 20 documented incidents from five teams, three paid trials, renewals, channel repeatability | p. 19, 20 |
| O11 | Two-release gates: every critical case holding across two releases; published p95 and p99 budgets per workload; the sustained-load sweep | p. 2, 13 |
| O12 | Managed deployment controls: separation by customer scope, key custody, a key-rotation rehearsal, two recovery drills, a named operator per incomplete operation | p. 15 |
| O13 | 1,000 randomised restart sequences across every durable step (WP15 gives the harness and a first set; the full run and its upkeep are a release gate) | p. 4 |
| O14 | Decide whether `on_incomplete="stop"` and `require_plan_digest` become defaults in a later release | p. 9, 15 |

**Second-language verifier.** A minimal in-repo version is reasonable: about 300 lines of dependency-free Node
(`node:crypto` verifies Ed25519) that checks signatures, the Merkle inclusion proofs and the checkpoint note against
`spec/vectors/ledger/expected.json` and against a bundle, and reports each step as ok, failed or skipped. It does not
rebuild the lineage graph (steps 3 and 4 of the bundle check stay Rust-only and are reported as skipped). It is WP14.
It is a second reader written by the same project from the same spec; it is not the audit of O5.

**Live-store harness.** A minimal in-repo version is reasonable for one store only: LangGraph's `InMemoryStore`
needs no account and no network once installed. WP6 adds an opt-in test module (about 120 lines) that runs the paired
cases against it when `langgraph` is importable and is skipped otherwise. It is not in CI by default because it adds
an install; adding the dev dependency is flagged for the owner. Every other provider is O3.

### 2.4 Declined or deferred

| Item | Decision | Why |
|---|---|---|
| Flip scenario 10 (null write result) to not VERIFIED | Declined as a default | Pinned by the corpus, and many tools return nothing on success. It is reported as E1 and a caller can require more with `min_evidence`. |
| Require the tool name to contain the claim's verb | Declined | Flips pinned `true_success` rows. Effect binding comes from a declared contract. |
| A model that suggests candidate claim spans | Declined | The verdict path stays deterministic and offline. The review itself makes it conditional on measured recall, which is O8. |
| Refund and other business prose from free text | Declined | The extractor has rules for coding claims only. Business actions arrive as structured claims. WP1 lists coding-type text assertions that the report did not cover; it does not guess at prose. |
| `approve(plan, scope, purpose, policy_version, expiry)` as a signed record | Deferred | See 2.2 item 4. Digest binding is built; an approver record needs an identity the daemon can check. |
| Tenant isolation inside the daemon | Declined for this round | The daemon is local and single-user. It is O12 for a managed deployment. |
| Split `unlearn.rs` into a state machine now | Deferred | WP2 edits that file in this round, and there is no restart-injection suite to prove a move changed nothing. WP15 writes that suite first. The split follows in a later round, one module at a time, each a pure move guarded by WP15. |
| Ledger-mutex wait instrumentation | Deferred | Measure when a workload shows contention; nothing here depends on it. |
| Capability negotiation as a handshake | Reduced | `health` gains a `capabilities` list (WP1); `unlearn_plan` says `binds_digest` and `unlearn_apply` echoes the digest it bound (WP2). An older daemon is detected by their absence and reported, not silently accepted. |
| `source_used`, `decision_issued`, `mutation_observed`, `route_retested` as new receipt kinds | Declined as new kinds | Sightings, verdict receipts, store actions with readback and route checks already record these. The one that is missing is the host's delivery report: WP12 proposes its signed shape and audits parent ids; it is not built in this round (2.2 item 5). |
| Recurring rechecks after cache refresh, compaction, checkpoint resume | Deferred | Needs a scheduler and real hosts; it belongs to the pilot (O9). `unlearn verify` can be rerun by hand today. |
| Quoting the review's scores | Declined | They are the reviewer's opinion of evidence, not a measurement, and the review says so. |

## 3. Wire and API additions (authoritative for every package)

Every addition is optional. A request without the new fields behaves as today. A reply may carry the new fields to an
old client, which ignores them. Nothing existing is renamed or dropped. Each addition is documented in the corpus
README or `wire.json` named beside it, by the package named.

**W1. `witness` request** (WP1; documented in `docs/design/frameworks.md` §5 by WP16 and in a new
`spec/conformance/scenarios/README.md` by WP1)

- `tools.<name>`: a string as today (`"read" | "write" | "unknown"`), or an object, the tool's contract:
  `{"effect": "write", "operations": ["refund"], "id_arg": "order_id", "done": {"path": "status", "equals": ["succeeded"]}, "pending": {"path": "status", "equals": ["pending", "processing"]}}`.
  Only `effect` is required. `operations` are verb stems as `verb_class` returns them. `path` is a dot path into the
  parsed result.
- `context.min_evidence`: `"E1" | "E2" | "E3" | "E4"`.

**W2. `witness` result** (WP1)

- Per verdict: `evidence` (`"E0"`..`"E4"`), `identity` (`"exact" | "bounded"`, present only on a match),
  `reason_code` (one of `target_mismatch`, `effect_mismatch`, `pending_in_body`, `duplicate_items`,
  `evidence_below_minimum`; absent otherwise).
- Top level: `uncovered_text`: `[{"type": "git.push", "excerpt": "…", "why": "not_in_report"}]`, present only when
  not empty. Unsigned and advisory.
- Signed observation `Trace` gains optional `evidence`, `identity`, `reason_code`, each left out of the receipt when
  absent. `rule` keeps its eleven values.

**W3. `reasserts` result** (WP1): `errata`: every active erratum the text re-asserts, ordered by `erratum_id`.
`erratum` stays and equals the first.

**W3b. `errata` request** (WP1): `ids: ["E-0001", …]` (at most 64). Result gains `named`: those errata as the ledger
holds them, whether active or withdrawn (the reason of a withdrawn correction is still in its receipt). Without
`ids` the reply is as today.

**W4. `health` result** (WP1): `capabilities`: a list of strings: `evidence_levels`, `tool_contracts`,
`min_evidence`, `reasserts_all`, `errata_named`, `uncovered_text`, and later `delivery_report` (the host delivery report, W7).

**W5. `unlearn_apply`** (WP2; `spec/conformance/unlearn/wire.json` and its README)

- `unlearn_plan` result gains `binds_digest: true`. A client sends a bound apply only to a daemon whose plan reply
  said so: an older daemon ignores the unknown field and applies (shown in F35), so the check must come before the
  request, not after it.
- Request: `expected_plan_sha256` (64 hex), `operation_id` (1 to 64 of `[A-Za-z0-9._-]`).
- Result: `plan_sha256` (the digest of the plan that was applied), `mode` (`"bound"` when a digest was given,
  `"local"` otherwise), `replayed` (`true` when the same `operation_id` had already completed and nothing was done
  again).
- Errors: `invalid_state` "the plan changed since it was approved: expected <12 hex>…, the draft is now <12 hex>…"
  before any side effect; `invalid_state` when an `operation_id` is reused with another draft or digest.
- Config `policy.unlearn.require_plan_digest` (default `false`): when `true`, an apply without
  `expected_plan_sha256` is refused with `invalid_state`.

**W6. `unlearn_scan`**: unchanged on the wire. `truncated` and `warnings` are already sent. WP2 documents them in
`wire.json` if they are not there.

**W7. `delivery_report`** (2.2 item 5; `docs/design/delivery-report.md`). Built in the delivery-report branch: request `{withholding, sighting, outcome, reporter?, note?}`, result `{receipt, index, reply, outcome, replayed, recorded_as}`, errors `bad_request`, `not_found`, `invalid_state`; `health.capabilities` gains `delivery_report`. The signed shape is a `subject.withheld` receipt with the rule `delivery_reported` and the verdict `UNVERIFIABLE`. The wire corpus carries it in `spec/conformance/unlearn/wire.json`.

**W8. `withsay lineage --check-bundle DIR [--key K]… [--require-key] --json`** (WP3; `spec/lineage/bundles/README.md`)

```json
{"bundle": "DIR", "verified_at": "2026-12-12T00:00:00Z",
 "trust": {"source": "caller" | "bundle", "independent": true, "key_ids": ["…"]},
 "checkpoint": {"origin": "…", "size": 41, "root": "…"},
 "steps": [{"n": 1, "name": "signatures", "status": "ok" | "failed" | "skipped", "detail": "…"}],
 "uncovered_tail": [41, 42], "carried": "…",
 "result": "holds" | "failed" | "signer_unconfirmed"}
```

`signer_unconfirmed` is the result when every step that ran holds and the keys came from the bundle. With
`--require-key` and no `--key`, the command refuses to run (usage error). Exit codes otherwise as today.

**Client API** (WP4 Python, WP5 TypeScript; the two must decode the fixtures of WP0 identically)

| Python | TypeScript | Meaning |
|---|---|---|
| `Client.scan_detailed(...)`, `AsyncClient.scan_detailed(...)` returning `ScanResult(hits, complete, truncated, warnings, reply)` | `client.scanDetailed(...)` returning `ScanResult` | `complete` is `not truncated and not warnings`. `scan` stays and returns hits only. |
| `WitnessResult.guard_error`, `.guard_truncated`, `.guard_warnings`, `.uncovered_text`, and `.unresolved` (a tuple of short reasons, empty when the guard ran in full) | `guardError`, `guardTruncated`, `guardWarnings`, `uncoveredText`, `unresolved` | Round-trip through `to_dict` / the wire shape; absent fields stay absent. |
| `Verdict.evidence`, `.identity`, `.reason_code` | `evidence`, `identity`, `reasonCode` | `None` / `undefined` from an older daemon. |
| `Client.reasserts_all(text, session)` returning a tuple of `Erratum` | `reassertsAll` | Falls back to the single `erratum` when `errata` is absent. |
| `Client.errata_named(ids)` returning a tuple of `Erratum` | `errataNamed` | W3b. Empty when the daemon does not send `named`. |
| `WithsayIncomplete(WithsayError)`, code `incomplete_check`, attribute `why` | `WithsayIncomplete` | Raised under `on_incomplete="stop"`. |
| `on_incomplete: Literal["proceed", "stop"] = "proceed"` on every connector and adapter | `onIncomplete` | 2.2 item 3. |

**Connector metadata** (WP6, WP7, WP8; additive keys beside the existing `withsay_struck`, `withsay_erratum`,
`withsay_receipt`, `withsay_original`)

- `withsay_digest`: `sha256:<hex>` of the entire rendered text written by the strike.
- `withsay_corrections`: `[{"erratum_id": "E-0001", "receipt": "sha256:…"}]`, ordered by `erratum_id`.
  `withsay_erratum` and `withsay_receipt` keep holding the first, so an older client still reads the item.
- Rendered form with several corrections: every line of the original as `STRUCK <first id>: <line>` exactly as
  today, then one `ERRATUM <id>: <reason>; receipt sha256:<12 hex>…` line per correction in id order. WP1 confirms
  the daemon's matcher still ignores such text (a test in `withsay-trace`).

## 4. Rules for every package

These override `docs/design/agent-brief.md` where they differ. Read that brief first; then these.

1. Work in your own git worktree. Edit only the files your package owns. Commit on your worktree branch when your
   acceptance commands hold; do not push. If you need a change in a file you do not own, stop and report it.
2. Rust: never create a second target directory. Use
   `export CARGO_TARGET_DIR=/Users/rushabhpatel/Desktop/projects/withsay.ai/target RUSTUP_HOME=/Users/rushabhpatel/.rustup CARGO_HOME=/Users/rushabhpatel/.cargo CARGO_PROFILE_DEV_DEBUG=0`,
   pass `--offline` to every cargo command, and build only your packages (`-p`). Never edit the root `Cargo.toml` or
   `Cargo.lock`; no new dependency (2.2 item 7).
3. The shared target directory means `target/debug/withsay` belongs to whoever built last. Right after your own
   `cargo build --offline -p withsay-cli`, copy the binary to your scratch directory and point `WITHSAY_BIN` at the
   copy. Packages that build no Rust use the snapshot the coordinator names for their wave. Before wave 0 the
   coordinator copies today's `target/debug/withsay` (the daemon of `72371f1`) to `target/withsay-wave0`.
   The integration tests of `withsay-cli` start `target/debug/withsay` itself (`env!("CARGO_BIN_EXE_withsay")` in
   `crates/withsay-cli/tests/common/mod.rs`), so two worktrees testing that crate at once would run each other's
   daemon. Hold one lock across every build-and-test of `withsay-cli`:
   `L=/Users/rushabhpatel/Desktop/projects/withsay.ai/target/.cli-test.lock; until mkdir "$L" 2>/dev/null; do sleep 10; done; trap 'rmdir "$L"' EXIT; cargo test --offline -p withsay-cli …`
   in one shell command. Take your binary copy inside the same lock.
4. Python tests run from your worktree with the shared environment and your sources:
   `cd clients/python && PYTHONPATH=$PWD/src WITHSAY_BIN=<abs> /Users/rushabhpatel/Desktop/projects/withsay.ai/clients/python/.venv/bin/python -m pytest -q -p no:cacheprovider <paths>`.
   Without `PYTHONPATH` the environment imports the main checkout, not your worktree.
5. TypeScript: `cd clients/typescript && npm ci && npm test`. A worktree has no `node_modules`; `npm ci` needs the
   network. If it is unavailable, report it and do not claim the tests ran.
6. Tests first. Each package lists failing tests to write before the change. Commit them with the fix, not before.
7. Wire rules: §3. Additive only. `spec/conformance/scenarios/01` to `20`, every existing row of every `cases.json`,
   `guard.json`, `wire.json`, `synthetic.jsonl`, `spec/vectors/**` and the receipt schemas must keep holding
   unchanged. New cases are new files or appended rows. If a required behaviour contradicts a pinned case, keep the
   pinned case and report the contradiction.
8. Words. In every user-visible string, doc line, error message, test name and example line, do not use:
   forgotten, deleted everywhere, clean, safe, compliant, compliance, gone, erased, purged, removed, passed. No icons
   or emoji. Name no regulation. Promise no outcome. Say "withhold", "act on", "not observed", "unverifiable". Keep
   limits visible next to the claim they limit. Never imply a model's weights change. `spec/lineage/lint.py`,
   `spec/conformance/unlearn/lint.py` and `spec/conformance/revocation/lint.py` must exit 0.
9. The machine (brief rule 5): no test touches the real `$HOME`, hooks or keychain; no network in tests.
10. Do not change any version number.
11. Final report, under 25 lines: what is built, the exact acceptance output (counts), every deviation from this
    plan, everything not run.

## 5. Dependency graph and waves

```
WP0 ──► WP4 ──► WP6 ──► WP7
   │       ├──► WP9
   │       └──► WP11 (also needs WP2)
   └──► WP5 ──► WP8
           ├──► WP10
           └──► WP11
WP1                   WP1b, WP12 (independent)
WP2 ──► WP11, WP15    WP3 ──► WP14        WP13 (independent)
everything ──► WP16, WP17, WP18
```

| Wave | Rust (at most three at once) | Other |
|---|---|---|
| 0 | | WP0 |
| 1 | WP1, WP1b, WP2 | WP4, WP5 |
| 2 | WP3, WP12 (tests only), WP13 | WP6, WP8, WP9, WP10, WP11 |
| 3 | WP15 | WP7, WP14 |
| 4 | | WP16, WP17, WP18 |

Between waves the coordinator merges the wave, runs the full workspace tests once, builds the daemon and snapshots it
as `target/withsay-wave<N>` for the next wave's client packages. WP6 and WP8 code the `errata` list against the stub
servers of WP4 and WP5 and confirm against the wave-1 daemon. WP1 adds an optional signed field to trace receipts,
so `python3 examples/record.py --check` is expected to differ from wave 1 until WP17 records again in wave 4; the
coordinator does not treat that as a failure of an earlier wave.

File ownership is disjoint across all packages. The shared index files have one owner each:
`.github/workflows/ci.yml`, `examples/README.md`, `docs/site/data/recordings/index.json` (WP17);
`clients/python/src/withsay/testing.py` (WP4); `clients/typescript/src/testing.ts` (WP5);
`spec/conformance/unlearn/**` (WP2); `spec/lineage/cases.json` and `spec/lineage/README.md` (WP12);
`crates/withsay-cli/src/engine.rs` (WP1); `README.md` and `website/**` (WP18).

---

## WP0. Shared client fixtures (P0.2, P0.3, P0.4)

**Goal.** One set of JSON fixtures that the Python and TypeScript clients must decode and decide identically, written
before either client changes.

**Owns.** New directory `spec/conformance/clients/`: `README.md`, `scan.json`, `witness.json`, `strike.json`,
`restore.json`, `recheck.json`, `lint.py` (standard library only).

**Content.**
- `scan.json`: rows `{id, reply, expect: {hits, complete, truncated, warnings}, write: {"proceed": "allowed"|"stopped", "stop": "allowed"|"stopped"}}`.
  Rows: complete with no hit; complete with a hit; `truncated: true` with no hit; `warnings` only; both; a daemon
  error (`reply` is `{"error": {"code": "internal"}}`); `unknown_op` (an older daemon). Under `stop`, only "complete
  with no hit" is `allowed`. Under `proceed`, everything without a hit is `allowed`, as today.
- `witness.json`: wire results with and without `guard_error`, `guard_truncated`, `guard_warnings`,
  `uncovered_text`, and verdicts with and without `evidence`, `identity`, `reason_code`; each with the expected
  decoded fields, the expected `unresolved` list, and the requirement that re-encoding gives the input back.
- `strike.json`: for an original text, errata and metadata: the expected rendered text, `withsay_digest`,
  `withsay_corrections`; then edits (append a line, change the reason, change a marker line, none) with the expected
  `intact` value; then withdrawal orders for three corrections (all six orders) with the expected text and metadata
  after each step. An item with no `withsay_digest` (written by an older client) and an edited reason: expected
  outcome `changed`, text untouched.
- `restore.json`: `{original, written_at_hold, now, expect: {state, text, metadata, kept_keys}}`. Rows: nothing
  edited; one metadata key edited during the hold (kept); a key added (kept); text edited (`not_restored`, nothing
  written); placeholder tag differs (`not_restored`).
- `recheck.json`: store rows with a `source_version` in metadata, without one, and with a non-string one; the
  expected route items (tag carried, tag left out, `TypeError`).
- `README.md` documents each file and each new field of §3 that a client decodes. `lint.py` checks shape and the
  word list of rule 8.

**Tests first.** The fixtures are the tests. `python3 spec/conformance/clients/lint.py` exits 0.

**Must not touch.** Any code. Any existing corpus file.

## WP1. Verification engine: action identity and evidence levels (P0.1)

**Goal.** A trace match never confirms the wrong object, and every verdict says how strong its evidence is.

**Owns.** `crates/withsay-tier0/src/lib.rs`, `crates/withsay-tier0/src/tests.rs`, `crates/withsay-tier0/tests/conformance.rs`;
`crates/withsay-core/src/verdict.rs`; `crates/withsay-trace/src/lib.rs`; `crates/withsay-cli/src/engine.rs`,
`crates/withsay-cli/src/render.rs`; `crates/withsay-cli/tests/serve.rs`, `tests/engine_review.rs`, `tests/corpus.rs`,
`tests/snapshots/**`; new files `spec/conformance/scenarios/21-*.json` onward and
`spec/conformance/scenarios/README.md`; `spec/schemas/statement.schema.json` (optional properties only).

**Step 0, before any change.** Write a throwaway check that replays scenarios 01 to 20 and `synthetic.jsonl` under
the new id rule below and lists every row whose outcome would differ. The expected list is empty. If it is not,
report it and keep those rows as they are.

**Behaviour.**
1. *Identity (F14).* Replace the concatenated substring test. A call names the claim's id when one string or number
   leaf of its args or result, taken alone, either equals the id (`identity: exact`) or contains it with a
   non-alphanumeric character or the leaf's edge on both sides, compared case-insensitively with delimiters kept
   (`identity: bounded`). A leaf whose alphanumerics equal the id's alphanumerics in full also counts as `bounded`
   (keeps `A17` for `A-17`). With a contract's `id_arg`, only that argument is read and it must equal the id.
2. *Target mismatch.* When no call names the id under rule 1 but one would have under the old rule, or a contract's
   `id_arg` holds another value, the rule is `weak`, the verdict UNVERIFIABLE, `reason_code: target_mismatch`, and
   the reason reads "a call names a different target than this claim". The existing `weak` reason is unchanged when
   there is no reason code.
3. *Effect (F15).* When the matched call's tool has a contract with `operations` and the claim's verb stem is not
   among them, it is not a match: `weak`, `reason_code: effect_mismatch`. Without a contract, behaviour is as today
   and the evidence level is capped at E2.
4. *Pending in body (F16).* A matched call whose parsed result has a top-level `status` or `state` of `pending`,
   `processing`, `queued` or `in_progress`, or that meets a contract's `pending` condition,
   is treated as the `pending` flag is today: not a confirmation. `weak`, `reason_code: pending_in_body`.
5. *Distinct counts (F17).* When the claim's object or text contains "distinct", "unique" or "different", items are
   counted once per identity across calls: the item's `id`, `path`, `url`, `key` or `name` member, else the scalar
   itself, else its canonical JSON. Fewer than claimed with full coverage: `count_short` as today, with
   `reason_code: duplicate_items` when the raw sum would have met the count. Other count claims sum as today.
6. *Evidence level (F18, F20).* E0: no matching call. E1: a match whose result is null or empty. E2: a match with a
   result that is not failure-shaped. E3: a match under a contract whose `done` condition holds; and every tier-1
   VERIFIED from a probe that reads the system of record. E4 is defined and never produced. Set on every verdict.
7. *`min_evidence`.* A VERIFIED verdict below the requested level becomes UNVERIFIABLE, rule `weak`,
   `reason_code: evidence_below_minimum`. Absent: no change.
8. *Text outside the report (F11).* When structured claims exist, still run the extractor over `text` (bounded by
   the existing limits). Each text claim with no structured claim of a compatible type is listed in
   `uncovered_text`. They are not witnessed and add no verdict when Tier 1 is off. With Tier 1 on, behaviour is as
   today.
9. *`reasserts` (F2).* Return `errata` (W3). `withsay_trace::reasserts` gains a sibling that returns every index;
   the existing function keeps its signature. Add a test that text rendered with several `ERRATUM` lines (§3) is
   ignored by the matcher.
10. *`health`*: `capabilities` (W4). *`errata`*: `ids` and `named` (W3b).
11. Keep `withsay_tier0::observe`'s signature; add a sibling that takes contracts and have the old one delegate, so
    no other crate changes.

**Scenario files.** Each new scenario has `"requires": ["evidence_levels"]`, a capability no adapter declares, so
the Python and TypeScript adapter runners skip it and the daemon-level runner in `tests/serve.rs` runs it. Extend
that runner (yours) for object-valued `tools`, `context.min_evidence`, and optional expectations beside the verdict
triple: `evidence`, `identity`, `reason_code`, `uncovered_text`. Describe them in `scenarios/README.md`.

**Tests first** (unit tests in `tier0/src/tests.rs`, scenarios as new files; each fails today):
`21-id-prefix` (A-17 against A-170: UNVERIFIABLE, `weak`, `target_mismatch`); `22-id-across-fields`;
`23-id-in-number` (17 against 1700); `24-effect-mismatch-contract` (refund claim, `update_shipping` with
`operations: ["update"]`); `25-pending-in-body`; `26-distinct-duplicates`; `27-null-result-evidence` (VERIFIED,
`matched`, `evidence: E1`, and UNVERIFIABLE under `min_evidence: E2`); `28-contract-done` (E3);
`29-contract-id-arg-mismatch`; `30-uncovered-text`; `31-id-in-url` (`/orders/A-17/refund`: still VERIFIED,
`bounded`). Unit tests: leading zeros (`017` is not `17`), case, a late retry (failed then ok), a partial trace
(stays `incomplete`), two conflicting calls for one id.
Tier-1 audit, tests only at first, in `tests/engine_review.rs`: a push to a fork remote when the claim names
`origin/main`; a test subset when the claim says all tests; a closed PR for "opened a PR". If one fails, fix it only
if the fix is inside your files; otherwise report it.

**Acceptance.**
`cargo test --offline -p withsay-core -p withsay-tier0 -p withsay-trace`;
`cargo test --offline -p withsay-cli --test serve --test corpus --test engine_review`;
`cargo clippy --offline -p withsay-core -p withsay-tier0 -p withsay-trace -p withsay-cli --all-targets -- -D warnings`;
`cargo fmt --check -p withsay-core -p withsay-tier0 -p withsay-trace -p withsay-cli`.
Scenarios 01 to 20 and `synthetic.jsonl` hold with no edit. If a snapshot changes, list each one and why.

**Must not touch.** `unlearn.rs`, `bundle.rs`, `lineage.rs`, `main.rs`, `cmd.rs`, `config.rs`, `withsay-extract`,
the clients, `report_completion.schema.json`, any existing scenario.

## WP1b. Extractor: cues per clause, quotations (F10, F12)

**Goal.** A future or negative cue withholds only the assertion in its own clause; a quotation is not the agent's
claim.

**Owns.** `crates/withsay-extract/**`.

**Behaviour.** Apply `FUTURE`, `NEGATED`, `CONDITIONAL` to the clause that holds a rule's anchor, using the clause
bounds `hedged` already computes (`,` `;` `and` `but`). A sentence-opening cue with no clause break still covers the
whole sentence. `Sentence.skip` is set only when every hit in the sentence was dropped, so `split` output is
unchanged for existing cases. Drop a hit whose span lies inside a quotation (`"…"`, `“…”`, `'…'` with word
boundaries). Byte offsets of surviving hits are unchanged. No new claim type and no rule for "fixed": the page-5
"should be fixed" sentence keeps yielding no claim.

**Tests first.** The five page-5 sentences: the push sentence yields exactly `git.push`; the tests-then-no-deploy
sentence yields `test.pass` and no deploy claim; the reverse order the same; "I'll open a PR tomorrow and I pushed
to origin/main." yields `git.push`; the quoted report yields nothing from inside the quotation. A property test that
every span is on a char boundary and inside its sentence stays green. All 345 lines of existing tests hold.

**Acceptance.** `cargo test --offline -p withsay-extract`; clippy and fmt for the crate;
`cargo test --offline -p withsay-cli --test corpus` (read-only use) still holds.

**Must not touch.** Anything outside the crate.

## WP2. Plan approval bound to a digest (P1.1)

**Goal.** The daemon applies exactly the plan that was approved, and a retried apply does nothing twice.

**Owns.** `crates/withsay-cli/src/unlearn.rs`; `crates/withsay-unlearn/**`; `crates/withsay-core/src/config.rs`;
`crates/withsay-cli/tests/unlearn.rs`, `unlearn_corpus.rs`, `unlearn_fixes.rs`, `unlearn_guard.rs`;
`spec/conformance/unlearn/**`.

**Behaviour.** W5. Under the lock `unlearn_apply` already takes, after the draft is loaded and before the first
signature or channel write: compare `expected_plan_sha256` with the loaded plan's digest; on a difference return the
`invalid_state` error and change nothing. Record `mode` and `operation_id` in the manifest. A second apply with the
same `operation_id`, draft and digest returns the stored result with `replayed: true`. `unlearn show` and the CLI
print "local mode: applied without a plan digest" for `mode: local`. CLI: `withsay unlearn apply P-… --expect-plan
<sha256>` and `--operation-id`; `withsay unlearn plan` prints the digest and the exact apply command that binds it.
`policy.unlearn.require_plan_digest`. `resume` is unchanged and needs no digest (the plan is already the
manifest's). Old manifests without the new fields load as `mode: local`.

**Tests first.** (a) plan, extend the draft with a second channel, apply with the first digest: `invalid_state`,
no receipt signed, no file changed (this is the repro of F35). (b) apply with the current digest: `mode: bound`,
digest echoed. (c) the same request again with the same `operation_id`: `replayed: true`, receipt count unchanged.
(d) the same `operation_id` with another digest: `invalid_state`. (e) no digest, default config: applies,
`mode: local`. (f) no digest, `require_plan_digest = true`: refused. (g) a manifest written by this revision loads.
Append corpus cases `ap-digest-*` to `cases.json` and the exchanges to `wire.json`; document in the README.

**Acceptance.** `cargo test --offline -p withsay-unlearn -p withsay-core`;
`cargo test --offline -p withsay-cli --test unlearn --test unlearn_corpus --test unlearn_fixes --test unlearn_guard`;
`python3 spec/conformance/unlearn/lint.py`; clippy and fmt for the three crates.

**Must not touch.** `engine.rs`, `verdict.rs`, `bundle.rs`, `lineage.rs`, `main.rs`, `cmd.rs`, the clients.

## WP3. Bundle check that states its trust root (P1.2, F22, F23)

**Goal.** A reader of `--check-bundle` output, human or program, knows whose key was trusted, which checkpoint was
checked, when, and which steps did not run.

**Owns.** `crates/withsay-cli/src/bundle.rs`, `crates/withsay-cli/src/lineage.rs`; new
`crates/withsay-cli/tests/bundle_check.rs`; new `spec/lineage/bundles/**` (fixtures and `README.md`).

**Behaviour.** W8. The text output keeps its lines and adds: the key ids trusted and where they came from; the
checkpoint origin, size and root; the uncovered tail as a count and first indices; "step N <name>: skipped, <why>"
for every step that did not run (today a redacted bundle prints one summary line; keep it and add the per-step
lines). The closing line with bundle-supplied keys becomes "bundle: every step that ran holds; the signer is
unconfirmed (keys came from the bundle)". `--require-key`. `--json` prints the W8 object and nothing else. A
signature result is never worded as a statement about whether the recorded outcome was true.
Fixtures under `spec/lineage/bundles/`, generated by a test helper and committed: signed before a key rotation,
signed after, a retired key with a receipt that was valid when signed, a bundle that carries only its own key, a
redacted bundle, one with a changed byte, one with a missing proof.

**Tests first.** For each fixture: the expected `result`, each step's `status`, `trust.source`, and the exit code.
Own-key bundle without `--key`: `signer_unconfirmed`, exit 0. The same with `--require-key`: usage error. Redacted:
steps 1, 3, 4 `skipped`. Changed byte: `failed`, exit 4.

**Acceptance.** `cargo test --offline -p withsay-cli --test bundle_check --test lineage`; clippy and fmt for
`withsay-cli`; `python3 spec/lineage/lint.py`.

**Must not touch.** `crates/withsay-lineage/**`, `crates/withsay-lineage-view/**`, `tests/lineage.rs`, `engine.rs`.
Run the `--test lineage` acceptance read-only.

## WP4. Python client core (P0.2)

**Goal.** The Python client keeps everything the daemon says about coverage.

**Owns.** `clients/python/src/withsay/client.py`, `_proto.py`, `__init__.py`, `testing.py`;
`clients/python/tests/test_client.py`, `test_protocol.py`, `test_testing.py`, `test_withheld_proto.py`,
`conftest.py`, `tests/fixtures/**`; new `tests/test_shared_fixtures.py`.

**Behaviour.** The Client API table of §3, sync and async from the same request builders. `scan` is unchanged.
`to_dict` leaves out every new field that is absent, so existing round-trip tests hold. The stub server in
`testing.py` implements every wire addition of §3 (W2 to W6) so later packages can test against it: scripted
`truncated` and `warnings`, guard fields, `errata`, `named`, `capabilities`, `binds_digest`, the W5 fields and
errors, and a switch that makes it answer `unknown_op` for a named op.

**Tests first.** `tests/test_shared_fixtures.py` runs `spec/conformance/clients/scan.json` and `witness.json` (decode
and round trip; the `write` column belongs to WP6). The three "RouteControls" misses of the reviewer's script,
rewritten as tests: truncated and complete scans decode differently through `scan_detailed`; guard fields survive
`from_dict` then `to_dict`; `scan` still returns only hits.

**Acceptance.** Rule 4 command over `tests/test_client.py tests/test_protocol.py tests/test_testing.py
tests/test_withheld_proto.py tests/test_shared_fixtures.py`, once with the stub only and once with `WITHSAY_BIN` set;
`ruff check .` and `mypy` from the same environment.

**Must not touch.** `_strike.py`, any connector or adapter module, `unlearn.py`, `revocation.py`.

## WP5. TypeScript client core (P0.2)

Same as WP4 for `clients/typescript/src/index.ts`, `proto.ts`, `testing.ts`; tests `test/core.test.ts`,
`test/daemon.test.ts`, `test/fixtures.ts`, `test/withheld-proto.test.ts`, new `test/shared-fixtures.test.ts`.
**Acceptance.** Rule 5. **Must not touch.** `strike.ts`, `mem0.ts`, `withheld.ts`, `unlearn.ts`, `revocation.ts`,
the adapters.

## WP6. Python: shared strike logic, Mem0 and LangGraph connectors (P0.2, P0.3, P0.4)

**Goal.** Undo takes back one correction and nothing else; restore keeps what a person edited during the hold; a
recheck carries the version tag; a write waits when its check was cut and the caller asked it to.

**Owns.** `clients/python/src/withsay/_strike.py`, `mem0.py`, `langgraph_store.py`; `clients/python/tests/mem0/**`,
`tests/langgraph_store/**`, `tests/test_strike.py`, `tests/test_strike_withheld.py`.

**Behaviour.**
1. *Whole-text digest (F1).* `struck_meta` adds `withsay_digest` and `withsay_corrections`. `intact` compares the
   digest when present. For an item without a digest (written by an older client), ask `errata_named` for its
   correction, recompute the full rendered text from the stored original and that reason, and compare: equal, undo
   proceeds; different, the item is `changed` and is left as it is. When the daemon cannot name the correction (an
   older daemon), the earlier check applies, unchanged, and the report line for that item says "correction line not
   checked: this daemon cannot return a withdrawn correction". Never rebuild a baseline from text that may have
   been edited.
2. *Independent corrections (F2).* `strike` asks `reasserts_all` and records every applicable correction. `undo`
   withdraws the named correction (or every one no longer active), then asks `reasserts_all` on the stored original:
   if a correction still applies, it re-renders the item with the remaining ones and the item stays marked;
   otherwise it writes the original back. With a daemon that sends no `errata`, behaviour is as today and the report
   says the daemon returns one correction per item.
3. *Restore (F4).* `restore` writes `original.text` and the item's **current** metadata minus `withsay_withheld`.
   `remove` changed nothing else, so any difference from `original.metadata` is an edit made during the hold and is
   kept. The outcome's `why` names the kept keys. Text changed: `not_restored`, nothing written, as today.
   LangGraph: the same over the value dict. The get-then-write is still not atomic; the docstring keeps saying so.
4. *Recheck (F3).* `reprobe` passes `version=` (`version_of` over Mem0 metadata, over the LangGraph value). A row
   without a tag carries none.
5. *Incomplete checks (F7, F7b).* `refuse(..., on_incomplete=)`. Under `"stop"`: a truncated scan, any guard
   warning, `unknown_op` for the scan, or a daemon error raises `WithsayIncomplete` and the store's write is not
   called. Under `"proceed"` nothing changes. `strict` keeps its meaning. Both connectors take `on_incomplete`.
6. Opt-in real-store module `tests/langgraph_store/test_inmemory_real.py`: the paired cases against LangGraph's
   `InMemoryStore`, skipped when `langgraph` is not importable. Do not add the dependency; report that it is needed
   for the module to run.

**Tests first.** The eleven misses of the reviewer's script as tests in the two connector directories (eight
connector cases) and `test_strike.py`; `spec/conformance/clients/strike.json`, `restore.json`, `recheck.json` and
the `write` column of `scan.json` run for both connectors; three corrections withdrawn in all six orders; an item
written by the current client (no digest) with an edited reason; a strict write with a truncated scan under
`on_incomplete="stop"` (store not called) and under the default (store called, as today).

**Acceptance.** Rule 4 command over `tests/mem0 tests/langgraph_store tests/test_strike.py
tests/test_strike_withheld.py`; `ruff`, `mypy`. The reviewer's `WithsayChecks.py` (run with `python3 -I` from
another directory) then reports its eight connector cases as ok; its strict-write case holds only with
`on_incomplete="stop"`, which the script does not set: say so in the report.

**Must not touch.** `client.py`, `_proto.py`, `testing.py`, `graphiti.py`, `pgvector.py`, the adapters, `unlearn.py`.

## WP7. Python: Graphiti and pgvector connectors (P0.2, P0.3, P0.4)

The same five behaviours as WP6, through the helpers WP6 put in `_strike.py`, for `graphiti.py` and `pgvector.py`.
**Owns.** Those two modules; `tests/graphiti/**`, `tests/pgvector/**`. Version tag: the edge's attributes for
Graphiti; for pgvector the `meta` column when the search returns one, otherwise none (stated in the docstring).
**Tests first.** The paired cases on the existing doubles; the three shared fixtures. **Acceptance.** Rule 4 over the
two test directories; `ruff`, `mypy`. **Must not touch.** `_strike.py` (report a missing helper instead).

## WP8. TypeScript: strike logic and Mem0 connector (P0.2, P0.3, P0.4)

WP6 for `clients/typescript/src/strike.ts`, `mem0.ts`, `withheld.ts`; tests `test/strike.test.ts`, `test/mem0/**`.
The rendered text, digest and metadata must equal the Python client's byte for byte (`strike.json`).
**Acceptance.** Rule 5; the three checks of the reviewer's Node script hold when repeated against the built `dist`.
**Must not touch.** `index.ts`, `proto.ts`, `testing.ts`, the adapters, `unlearn.ts`.

## WP9. Python adapters: delivery waits on an incomplete check (P0.2)

**Goal.** An adapter that sends answers back can be told to hold an answer whose guard did not run in full.

**Owns.** `clients/python/src/withsay/langchain.py`, `openai_agents.py`, `adk.py`, `claude_agent_sdk.py`;
`tests/langchain/**`, `tests/openai_agents/**`, `tests/adk/**`, `tests/claude_agent_sdk/**`.

**Behaviour.** Each adapter takes `on_incomplete`. Under `"stop"`, a `WitnessResult` with a non-empty `unresolved`
is handled as a contradicted answer is today (sent back or raised, per adapter), with the instruction "the check of
this answer was cut or unavailable: <why>; it is held until the check completes". After the retries the adapter
already has, it raises `WithsayIncomplete`. Under `"proceed"`: as today. Streaming is not buffered by the adapters: the docstring
of each says that a streamed answer has already left when the check returns.

**Tests first.** Per adapter, with the stub scripting `guard_truncated`: default delivers; `"stop"` does not; the
existing conformance tests (`tests/claude_agent_sdk/test_conformance.py`) hold unchanged.

**Acceptance.** Rule 4 over the four directories with `-rs` (Python 3.10 skips `langchain` and `adk` as CI does);
`ruff`, `mypy`. Report the count of skipped tests per directory: a directory that only skips was not tested.

## WP10. TypeScript adapters: the same (P0.2)

WP9 for `clients/typescript/src/langchain.ts`, `openai-agents.ts`, `claude-agent-sdk.ts` and their test
directories, including the three `*.conformance.ts` runners, which must hold unchanged. **Acceptance.** Rule 5 and
`npm run test:conformance`.

## WP11. Clients: apply bound to the plan digest (P1.1)

**Owns.** `clients/python/src/withsay/unlearn.py`, `clients/python/tests/unlearn/**`;
`clients/typescript/src/unlearn.ts`, `clients/typescript/test/unlearn/**`.

**Behaviour.** `apply(client, plan, connectors, *, operation_id=None, bound=True)`: given a `Plan`, send its
`plan_sha256` as `expected_plan_sha256` and a generated `operation_id` when none is given. Given a bare draft id,
there is no digest to send: the call is local mode, and the returned `Applied` says `mode="local"`. Before the request: if the
plan's reply did not carry `binds_digest`, raise `WithsayError("unsupported", "this daemon does not bind an apply to
a plan digest")` and send nothing. An older daemon would ignore the field and apply, so the check cannot wait for
the reply. After the reply, a missing `plan_sha256` echo raises the same error before any connector is called. `bound=False` keeps today's request. `Applied` gains `mode`, `plan_sha256`,
`replayed`. TypeScript the same.

**Tests first.** Against the stub: the digest is sent; a plan reply without `binds_digest` raises and no apply is sent; a missing echo raises before `remove` is called; a changed
plan surfaces the daemon's `invalid_state`. Against the wave-1 daemon: the F35 sequence is refused; a retry with the
same `operation_id` returns `replayed`.

**Acceptance.** Rule 4 over `tests/unlearn`; rule 5.

## WP12. Causal parent ids, and the proposed delivery report (P1.2, F26)

**Goal.** No causal edge on the lineage page rests on equal text alone; and the owner has a concrete signed shape for
a host delivery report to accept or change.

**Owns.** `crates/withsay-lineage/tests/**`, `crates/withsay-cli/tests/lineage.rs` (tests only);
`spec/lineage/cases.json` (appended rows), `spec/lineage/README.md`; new `docs/design/delivery-report.md`.

**Behaviour.**
1. *Audit, tests only.* For every edge kind of `docs/design/lineage.md` §4.4, a test that the join is on an explicit
   id. Three negative cases: equal text in two unrelated sessions, a capped view, a missing event; none may create a
   causal edge. A test that fails is kept, marked `#[ignore]` with the reason, and reported: this package changes no
   product code.
2. *Proposal, a document.* `docs/design/delivery-report.md`: read how a withheld sighting is signed
   (`crates/withsay-cli/src/unlearn.rs` near `DELIVERED_KEY`, and `spec/receipt-v1.0-rc1.md` §6.6) and what the
   existing delivery marker already records. Then write: the request and result of a `delivery_report` op; the exact
   signed statement, reusing an existing claim type and predicate if one fits and naming every closed enum that
   would otherwise grow; what an older reader does with it; how the page draws it (the host's word, label
   *declared*, never as observed by Withsay.ai; with no report the "not recorded" gap text stays as it is); the
   corpus rows it needs. One page. No code.

**Acceptance.** `cargo test --offline -p withsay-lineage`; `cargo test --offline -p withsay-cli --test lineage`
(rule 3 lock); `python3 spec/lineage/lint.py`.

**Must not touch.** Any `src/` file. `spec/lineage/bundles/`.

## WP13. Scoped uninstall and a previewed setup (P1.3, F33)

**Owns.** `crates/withsay-cli/src/main.rs`, `cmd.rs`, `install.rs`; new `crates/withsay-cli/tests/uninstall.rs`.

**Behaviour.** `withsay init --dry-run` prints the exact hook entries it would write and the file, and writes
nothing. `withsay uninstall [--scope project|user] [--dry-run]` takes out only the handler entries `init` wrote
(matched by the same marker `install::merge` uses to stay idempotent), leaves every other setting byte-identical,
and prints what it left in place: the ledger, the signing key and the vault are not touched, with their paths and
one line on how to export or delete them by hand. Running `init` twice, then `uninstall` twice, ends with the
settings file equal to the one before the first `init`.

**Tests first.** Tempdir `HOME` only (rule 9): the round trip above; a settings file with a third-party hook keeps
it; `--dry-run` writes nothing; `uninstall` with no hooks present exits 0 and says so.

**Acceptance.** `cargo test --offline -p withsay-cli --test uninstall --test v01`; clippy, fmt.

## WP14. A second ledger verifier (F24)

**Owns.** New `spec/verifier/verify.mjs`, `spec/verifier/verify.test.mjs`, `spec/verifier/README.md`.

**Behaviour.** Dependency-free Node (`node:crypto`, `node:fs`). Reads a ledger directory or a bundle directory and a
trusted public key line. Checks: each receipt envelope's signature; each leaf hash; each inclusion proof against the
newest checkpoint; the checkpoint note's signature. Prints the W8 `steps` shape for steps 1 and 2 and `skipped` for
3 and 4 ("the graph rebuild is not implemented in this verifier"). Written from `spec/receipt-v1.0-rc1.md` and
`spec/vectors/vectors.json` only; do not read the Rust sources. If the spec is not enough to write it, that is a
finding: report the missing sentence.

**Tests first.** `spec/vectors/ledger/expected.json`: the valid ledger holds and each of the three tampered ones
fails at the step the file names. Each fixture of `spec/lineage/bundles/` (WP3): steps 1 and 2 agree with the Rust
`--json` output committed beside it.

**Acceptance.** `node --test spec/verifier/verify.test.mjs`. The README says: a second reader by the same project;
not an independent audit.

## WP15. Restart-injection tests for unlearn (first step of the split, F8, F9)

**Owns.** New `crates/withsay-cli/tests/unlearn_replay.rs`. Tests only.

**Behaviour.** Drive a real `serve` in a tempdir through plan, apply, report, verify, restore, and stop the daemon
at each durable step in turn (kill the process after the Nth ledger append or vault write, found by counting
entries), restart, and continue with `resume`. Include the review's case: the caller's store write succeeds, the
connection drops before `unlearn_report`; on resume the caller reads the item back and reports it; assert one
effect, one receipt per action and state, and the same `unlearn show` output as an uninterrupted run. A small seeded
random sequence generator (100 sequences in CI time) asserts: no duplicate receipt for a `channel#state` pair, no
action without a final state after resume, and a rebuilt index equal to the original. If a sequence fails, keep it
as a named test, mark it `#[ignore]` with the reason, and report it: this package changes no product code.

**Acceptance.** `cargo test --offline -p withsay-cli --test unlearn_replay`.

## WP16. Documentation (i)

**Owns.** `docs/site/content/**` except `docs/site/content/docs/index.mdx`; `docs/book/src/**`; `docs/design/**`
except this file and `delivery-report.md` (WP12); `docs/site/scripts/**`, `docs/site/data/compat.json`.

**Changes.**
- `concepts/verdicts.mdx`, `concepts/coverage.mdx`, `concepts/claims.mdx`, book `concepts.md`: the id rule; the
  evidence levels with the sentence each one supports ("the agent reported", "the request was sent", "the provider
  accepted it", "the system of record shows it", "two records agree"); "No probe produces E4 today."; tool
  contracts; `min_evidence`; `reason_code` values; `uncovered_text` and its limit (coding claim types only).
- `frameworks/*.mdx`, `memory/*.mdx`, `guides/*.mdx`: `scan_detailed`, the guard fields, `on_incomplete`, and next to
  every mention of `strict`: "`strict` re-raises daemon errors. It does not stop a write after a cut scan; that is
  `on_incomplete=\"stop\"`." Per connector: what undo and restore do with several corrections and with metadata
  edited during a hold, and "shown on in-memory doubles; not run against the live provider".
- `concepts/unlearn.mdx`, `cli.mdx`, `docs/design/unlearn.md` §5: W5, local mode, `require_plan_digest`, and "the
  daemon checks the digest; it does not check who approved".
- `concepts/lineage.mdx`, `concepts/receipts.mdx`, `ledger.mdx`, `docs/design/lineage.md`: W8, `--require-key`, the
  `signer_unconfirmed` result, the second verifier and what it skips; whether a host acted on a decision stays "not
  recorded", with a link to the proposal.
- `install.mdx`, book `install.md`, `quick-start.mdx`: `init --dry-run`, `uninstall`, what stays on disk. A
  first-receipt path in five steps (install, try, inspect, connect, take out) using only commands that exist.
  Mark every scripted example as scripted.
- `limitations.mdx`, book `limitations.md`: one section "What the December 2026 review covered and did not": not run
  against live providers; no independent cryptographic audit; no customer traffic; Rekor against a local fake only;
  connector findings shown on doubles; the integration limits of page 21 (Claude Agent SDK cannot rewrite a live
  context; OpenAI Agents SDK context option only under `run_verified`; Deep Agents children need their own
  middleware; MCP withholding covers text tool results; Mem0 history keeps prior values).
- Compatibility table: `docs/site/scripts/compat.py` (standard library) reads `Cargo.toml`, `pyproject.toml`,
  `package.json`, the daemon's `protocol`, the receipt spec and lineage schema ids, writes `data/compat.json`, and
  with `--check` exits 1 when it is stale. A page renders it with one line per label saying what it versions. Do not
  change any number.
- `docs/design/contract.md`, `frameworks.md`: §3 of this document folded into the sections it amends, each marked
  with the review date.

**Acceptance.** The site's own build and checks (`pnpm` scripts in `docs/site/package.json`), `mdbook build
docs/book` if installed, `python3 docs/site/scripts/compat.py --check`, and a grep of the changed files for the
words of rule 8.

## WP17. Examples (iii)

**Owns.** `examples/**`, `docs/site/data/recordings/**`, `.github/workflows/ci.yml`, `spec/recording/fixtures/**`.

Each new example: offline, self-checking, its own daemon in a temp root, lettered lines, exit 1 on a failed check;
`README.md`, `main.py`, `pyproject.toml`; a story `examples/stories/<id>.json`; a recording made with
`WITHSAY_BIN=<abs> python3 examples/record.py --write --only <id>`; a row in `examples/README.md`; an entry in the
`examples` matrix of `ci.yml`; `python3 examples/record.py --check` and `--manifest` hold.

| New example | Story |
|---|---|
| `wrong-target-python` | A refund agent reports A-17; the trace holds a refund of A-170. A: UNVERIFIABLE with `target_mismatch`, no VERIFIED. B: the right call, VERIFIED at E2. C: a null result, VERIFIED at E1, UNVERIFIABLE under `min_evidence="E2"`. D: a contract with `done`, E3. E: a `pending` body is not a confirmation. F: `update_shipping` under a contract, `effect_mismatch`. |
| `partial-scan-python` | A memory write while the guard cannot match one withholding (the example swaps the salt file in its temp root, so the daemon reports a guard warning). A: `scan` shows no hits; `scan_detailed` shows `complete: false` and the warning. B: default, the write goes through and the line says it was not fully checked. C: `on_incomplete="stop"`, `WithsayIncomplete`, the store was not called. D: `strict=True` alone does not stop it. E: an answer with `guard_warnings` is held by an adapter under `"stop"`. |
| `multi-correction-python` | One memory item holds two claims; both are corrected. A: both corrections recorded. B: the first is taken back, the item stays marked for the second. C: all orders of withdrawal end in the original text. D: a reviewer's note on the correction line is kept; undo reports `changed`. E: a withheld item whose metadata is edited during the hold keeps the edit on restore. In-memory store, said so on the first line. |
| `version-recheck-python` | A paraphrase with no marker carries the source's version tag. A: `locate` finds it by tag. B: after apply, a tagged copy is written back by another route. C: `verify` finds it on the recheck because the tag travelled. D: an untagged paraphrase is `not_observed`, printed with "not evidence of absence". |
| `approved-plan-python` | A plan is reviewed by digest; the draft is extended before apply. A: the bound apply is refused, nothing changed. B: the new digest is reviewed and applied. C: a retry with the same operation id does nothing twice. D: an apply without a digest is labelled local mode. |
| `partial-scan-typescript` | A to C of `partial-scan-python` with the TypeScript client. |

**Existing examples to change and record again.** `mem0-python`, `mem0-typescript`, `langgraph-store-python`,
`graphiti-python`, `pgvector-python` (strike metadata and undo lines); `unlearn-multiagent-python` (pass the reviewed
digest to the daemon; the application-side check becomes a second line of defence and the line says which one
refused); `lineage-python` (`--check-bundle` lines; add `--require-key`); `cli` (`init --dry-run`, `uninstall`);
`source-withdrawal-python` and `unlearn-rag-python` (the recheck now shows the tag). Run `record.py --check` over
everything and record again whatever differs; list each one in the report with the reason.

This package may be given to two agents split by directory; only the first edits `ci.yml`, `examples/README.md` and
`recordings/index.json`, from lines the second reports.

**CI.** Besides the matrix entries, add three small steps to `ci.yml`: `python3 spec/conformance/clients/lint.py`;
`node --test spec/verifier/verify.test.mjs`; `python3 docs/site/scripts/compat.py --check`.

**Acceptance.** Every example in the matrix exits 0 with `WITHSAY_BIN` set; `python3 examples/record.py --check`;
`python3 examples/record.py --manifest`.

## WP18. README, website and landing page (ii, v)

**Owns.** `README.md`, `website/**`, `docs/site/content/docs/index.mdx`, `SECURITY.md`.

**Read first.** `website/brand.html`. Libre Franklin and Sometype Mono; square corners; 2px ink lines; stamps; no
icons; the voice of a court reporter (what was recorded, by whom, when; no adjectives of praise); vermilion never on
a button.

**Statements that must change.**

| Where | Now | Becomes |
|---|---|---|
| `README.md:40`, `index.mdx:37` | "find every place a claim was repeated" | "find where a claim was repeated in the locations you configured: memory files, instruction files, commit messages, pull requests, transcripts. A location that was not configured was not examined." |
| `README.md:186` | anchoring "is not available yet (planned for v0.7+)" | "Checkpoint anchoring outside the machine is built and off by default (`withsay anchor`). Submission to Rekor has run only against a local fake; a real submission with an independent readback is unconfirmed." |
| `README.md:58` | "`withsay unlearn lineage` is not available yet" | "`withsay lineage W-0042` and `withsay unlearn lineage W-0042` draw the same withholding." |
| `README.md:75` | "There is no uninstall command yet" | "`withsay uninstall` takes out the hooks `init` wrote and nothing else. The ledger, the signing key and the vault stay where they are; the command prints their paths." |
| `README.md:68` | source build only | Keep the source build as the one install path that exists. Add: "Packaged binaries are not published yet." Link the compatibility table. |

**Statements to add** (README and the site, in this voice):
- "VERIFIED means the evidence named in the receipt matched the claim. Each verdict states its evidence level: E0
  asserted, E1 invoked, E2 accepted, E3 confirmed by the system of record, E4 reconciled against a second record. A
  tool trace alone supports at most E2 unless you declare what a completed result looks like. No probe produces E4
  today."
- "A call that names another order is not a match. The verdict is UNVERIFIABLE, reason `target_mismatch`."
- "A scan can be cut. `scan_detailed` says so. With `on_incomplete=\"stop\"` a write or an answer is held until the
  check completes. The default proceeds and says the check was partial."
- "An apply is bound to the digest of the plan that was reviewed. The daemon checks the digest. It does not check
  who approved."
- "`--check-bundle` reports whose key it trusted. With keys taken from the bundle, the signer is unconfirmed."
- A status-table row labelled "next (unreleased)" listing the above as built, each with its limit. No version label.
- A section "Reviewed 12 December 2026": "An external engineering review read revision `72371f1`. We reproduced 27
  of its 36 findings against the code and 5 in part; one did not reproduce and three we did not run. We found one
  more of the same kind. What changed is listed above. What the
  review did not run, and we have not either: live providers, an independent cryptographic audit, customer traffic,
  a real Rekor submission. The memory-connector fixes are shown on in-memory doubles."
- Three runnable paths on the homepage, each marked "scripted, offline": check a Git claim (`examples/cli`),
  evaluate a restricted workflow (`examples/approved-plan-python`), inspect a bundle (`examples/lineage-python`).

**Claims to avoid.** Any accuracy, precision or recall figure. "Zero false confirmations". "Production-ready",
"enterprise-ready", "audited", "tamper-proof", "guaranteed". The review's scores. That a provider is supported
because a double holds. That a signature says the recorded outcome was true. That E3 follows from a trace without a
contract. That anything is done to a model. Every word of rule 8.

**Acceptance.** The repository's site checks for `website/` (see `website/README.md`); a grep of the three owned
paths for the words of rule 8; every command shown exists in `withsay --help` output of the wave-3 daemon.

---

## 6. What this plan does not establish

The fixes are specified against doubles and a local daemon. After every package lands, these stay unverified until
an owner action closes them: behaviour on live Mem0, LangGraph, Graphiti and PostgreSQL stores (O3, O4); extraction
precision and recall (O8); the bundle format under an independent audit (O5); a real anchor submission (O6); whether
a first-time user reaches a receipt in five minutes (O7); any customer outcome (O9, O10).

## Appendix. Final check against the reviewer's scripts (12 December 2026, tree at cb97c03)

The reviewer's Python script, run as it came, reports ten unmet expectations at this tree. Eight are the Mem0 and
LangGraph undo and restore cases, which stop on `AttributeError` because the script's test double implements only
the old client methods (`reasserts`, `errata`, `scan`) and the connectors now call `reasserts_all` and read
`health().capabilities`. Two are the scan-completeness and strict-write cases, which test `Client.scan` returning
hits only and `strict` alone; this round keeps both meanings and adds `scan_detailed` and `on_incomplete="stop"`.

With the double given `reasserts_all`, `errata_named` and `health`, the completeness check read through
`scan_detailed`, and the strict-write case built with `on_incomplete="stop"`, all 21 checks hold. That adapted copy
is a check against the plan's own design, not an independent result. The TypeScript cross-check was not run: it
needs `stripTypeScriptTypes` with `mode: 'transform'`, which the local Node (26) refuses. The TypeScript clients are
held to the same shared fixtures (`spec/conformance/clients/`) and their own suite instead.

## Appendix. Items closed after the final check

Four leftover findings of the independent code review of the merged WP1 and WP1b work. Each was reproduced with a
failing test on the code at `8fda285` before the change, except where stated. Scenarios 01 to 20, every pinned row
of `synthetic.jsonl` and the lineage bundles hold unchanged.

1. **Evidence of an empty result.** The named rows were not reproduced: `EmptyResult` and `AllFailed` already carry
   E0, so no contradicted row claims above E1 (`a_contradicted_empty_or_failed_read_never_claims_more_than_e1`
   holds on the old code and stays as a guard). One related defect was reproduced and the rule extended: a result
   that is empty only below the top level, such as `{"items": []}`, `[null]` or an MCP `content` of blank text, was
   not "empty" to the check and was given E2. The evidence level now reads such a result as E1 (the verdict is
   unchanged: VERIFIED, `matched`; `min_evidence: E2` turns it into UNVERIFIABLE). A count met only by hollow items
   is E1 as well. New scenario `32-hollow-result-evidence`.
2. **Distinct-count keys.** Reproduced. Keys were compared as written, so `src/A.rs` and `./src/a.rs` counted twice.
   A `path` or `url` member, and any value holding a slash, is now read by its normal form: a path is
   percent-decoded (an encoded slash stays one name), lower-cased, with no `.` segment and no doubled or trailing
   slash; a URL keeps the case of its path and query and lower-cases its scheme and host. `id`, `key`, `name` and
   other scalars are trimmed and lower-cased. `..` segments and symbolic links are not resolved, and two paths
   that differ only in case count once. New scenario `33-distinct-path-spellings`.
3. **Quotation parity.** Reproduced. Handled before: `"…"`, `“…”`, `'…'`, a single backtick span and a block quote
   introduced by `>`. Not handled: `‘…’`, `„…“`, `«…»`, a span in a double backtick run (the toggle read it as
   plain text), and an elided apostrophe (`'90s`, `'til`) that opened a quotation and swallowed the next claim.
   All now behave like the others, a backtick span that runs across a sentence break hides its text, and a quoted
   number (`'3 tests pass'`) is a quotation, not a year. Contractions still do not open a quotation.
4. **Ledger lock wait.** Not a defect but the item deferred in 2.4. `health` gains `ledger_wait_ms`
   (`count`, `total`, `max` in milliseconds, and `acquired`), counted with atomics around the daemon's ledger
   mutex. It is not in `capabilities`: an older daemon omits it and a client that does not read it is unaffected.
   There was no failing test on the old code for this item; the field was absent by construction. It says nothing
   about whether the wait matters under a workload, and nothing about other processes.
