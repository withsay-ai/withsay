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
- The daemon does emit `truncated`, `warnings`, `guard_error`, `guard_truncated` and `guard_warnings`
  (`crates/withsay-cli/src/unlearn.rs:3429-3482`; asserted by `crates/withsay-cli/tests/unlearn_guard.rs:124` and
  `tests/unlearn.rs:392`). A truncated scan was not produced end to end here: it needs more than 1,024 active
  markers or 12 million hashes. The loss on the client side was shown with the real converters.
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
| F5 | 3, 9 | `Client.scan` keeps only hits | CONFIRMED | `client.py:91-98` (`_hits`), used by sync and async `scan`; `clients/typescript/src/index.ts:101-105`. `{"hits": [], "truncated": true, "warnings": ["limit"]}` and `{"hits": []}` decode to the same value. |
| F6 | 3, 9 | `WitnessResult` drops `guard_error`, `guard_truncated`, `guard_warnings` | CONFIRMED | `_proto.py:92-128`; no such field in `clients/typescript/src/proto.ts`. |
| F7 | 3, 9 | `strict=True` only re-raises daemon errors; a write goes through after a truncated scan | CONFIRMED | `_strike.py:103-121`; `strike.ts:104-121`. |
| F7b | (new) | A daemon without `unlearn_scan` reads as "no hits", also under `strict` | CONFIRMED by reading | `_strike.py:124-130` returns `()` on `unknown_op`. Not in the review; same class as F7. |
| F8 | 4 | The CLI unlearn module is one file of more than 4,700 lines | CONFIRMED | `crates/withsay-cli/src/unlearn.rs`: 4,709 lines. |
| F9 | 4 | An interrupted store write cannot be told from a completed one by operation id | PARTLY | `resume` exists (`unlearn.rs:804`, `:1942-1955`, `:2107`) and signs only what is new (`:415`). There is no operation id on the wire. The "store write succeeds, then the client disconnects" sequence was not run here. |
| F10 | 5 | A future or negative cue in a sentence drops every assertion in it | CONFIRMED | `crates/withsay-extract/src/lib.rs:741-776` classifies the whole sentence; `:93-95` then emits no hit. "I pushed to origin/main and I'll open a PR tomorrow." gives zero claims; "I pushed to origin/main." gives one `git.push`. Same for "Tests passed but I did not deploy." |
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
| F21 | 7 | Git, CI and PR cases (fork remote, test subset, closed PR) | NOT REPRODUCED | The tier-1 probes were not run here. WP1 starts with tests for these; nothing is asserted about them now. |
| F22 | 8 | The bundle check does not say in machine-readable form who was trusted and what was skipped | PARTLY | `crates/withsay-cli/src/bundle.rs:664-764` prints "keys taken from the bundle: not independently trusted", one line for a redacted bundle (signatures, citations and rebuild not checked) and what was carried. Missing: a JSON result per step, the key ids used, the checkpoint checked against, the verification time, the uncovered tail as data, and a mode that refuses to run without a supplied key. With the bundle's own keys and no failure the exit code is 0. |
| F23 | 8 | No shipped fixtures for key rotation, a retired key, or an own-key-only bundle | PARTLY | Unit tests build rotation receipts (`bundle.rs:786`). No such fixtures were found under `spec/`; the search was not exhaustive. |
| F24 | 8 | No second-language verifier | CONFIRMED | `spec/vectors/gen.py` generates and self-checks vectors in Python and says its ledgers have "not been compared with the Rust writer". Nothing else reads a ledger. |
| F25 | 8 | Rekor submission is unconfirmed against the real log | CONFIRMED | `README.md:56` says so itself. |
| F26 | 12 | Delivery, and some other events, are not recorded | PARTLY | Sightings with their reply, store actions with readback, and route checks are signed today. Whether the host acted on a decision is not: `docs/design/lineage.md` §4.3 draws it as "not recorded". Explicit parent ids for causal edges were not audited here. |
| F27 | 13 | The live lineage test was paced by 25 ms | CONFIRMED | Commit `72371f1` adds `sleep(25 ms)` to the appender in `crates/withsay-cli/tests/lineage.rs` and changes nothing else. |
| F28 | 13 | CI counts and latency figures | NOT REPRODUCED | Not run here; they are CI data. |
| F29 | 14 | Install needs a Rust build and local client paths | CONFIRMED | `README.md:68` (`cargo install --path crates/withsay-cli`). |
| F30 | 14 | The README contradicts itself on anchoring | CONFIRMED | `README.md:56` (anchoring built, off by default) against `README.md:186` ("not available yet (planned for v0.7+)"). |
| F31 | 14 | Version labels refer to different things | CONFIRMED | Workspace `0.1.0` (`Cargo.toml:6`), Python and TypeScript clients `0.4.0`, roadmap rows up to `v0.11` (`README.md:58`), daemon `protocol: 1`. |
| F32 | 14 | "every place" overstates the trace | CONFIRMED | `README.md:40`, `docs/site/content/docs/index.mdx:37`. |
| F33 | 14 | No uninstall | CONFIRMED | `README.md:75`, `docs/site/content/docs/install.mdx:69`, `docs/book/src/install.md:42`. |
| F34 | 14 | Lineage command routing is unclear | PARTLY | `concepts/lineage.mdx:97` already shows `withsay lineage W-0042`. `README.md:58` still says `withsay unlearn lineage` "is not available yet"; the binary has it. |
| F35 | 15 | `ApplyP` has no expected digest and the daemon checks no approval | CONFIRMED | `unlearn.rs:800-807`. Plan one channel (digest `e3ef…`, one occurrence), extend the same draft with a second channel (same draft id `P-f61efa9d`, digest `cc02…`, two occurrences), apply by draft id: both items are acted on. An unknown `expected_plan_sha256` in the request is ignored without a word. |
| F36 | 15 | Tenant separation, key custody, managed roles | NOT REPRODUCED | Not tested. The daemon is a local, single-user tool; `README.md:186` states the same-user limit. |

Counts: 28 CONFIRMED (one of them new, F7b; one by design, F18), 5 PARTLY, 4 NOT REPRODUCED, 0 ALREADY FIXED.

## 2. Decisions

### 2.1 Build here, now (A)

| Priority | What | Packages |
|---|---|---|
| P0.1 | Action identity: bounded per-field id match, typed tool contracts, effect binding, pending in body, distinct counts, evidence levels E0 to E4 as an additive field | WP1 |
| P0.2 | Partial evidence: `scan_detailed` in Python sync, Python async and TypeScript; guard diagnostics on `WitnessResult`; an explicit policy that stops a write or a delivery when a mandatory check was cut or unavailable | WP0, WP4, WP5, WP6, WP7, WP9, WP10 |
| P0.3 | Memory consistency: digest of the whole rendered correction, one correction record per erratum per item, restore that keeps metadata edited during the hold | WP1 (daemon `errata` list), WP6, WP7, WP8 |
| P0.4 | Recheck versions: `source_version` carried through `reprobe` in every Python connector and the TypeScript one | WP6, WP7, WP8 |
| P1.1 | Plan approval bound to a digest in the daemon; operation id; the old request kept as a labelled local mode | WP2, WP11 |
| P1.2 | Bundle check that reports its trust root and every skipped step as data; a host-declared delivery event | WP3, WP12 |
| P1.3 | Scoped uninstall, install and first-receipt docs, a generated compatibility table | WP13, WP16 |
| P1 | Extractor: cues apply per clause; quotations are not the agent's claim; text assertions outside a structured report are listed | WP1b, WP1 |
| P1 | A second, small ledger verifier in another language | WP14 |
| P2 | Restart-injection tests for `unlearn`, as the first step toward a state-machine split | WP15 |

### 2.2 Design choices that bind every package

1. **Old corpora keep passing, so the fix is mostly additive.** `spec/conformance/scenarios/10` pins a null write
   result to `VERIFIED/matched`, and `synthetic.jsonl` pins `true_success` rows whose tool name does not contain the
   claim's verb (`submitted` with `return_delivered_order_items`). Therefore:
   - The id match becomes stricter for everyone (F14). No pinned case depends on the loose match; WP1 proves this
     before changing code.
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
5. **A host-declared event is labelled as declared.** `delivery_report` records what the host says it did with a
   decision. The lineage page draws it with the existing *declared* label, never as observed by Withsay.ai.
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
needs no account and no network once installed. WP7 adds an opt-in test module (about 120 lines) that runs the paired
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
| Capability negotiation as a handshake | Reduced | `health` gains a `capabilities` list (WP1) and `unlearn_apply` echoes the digest it bound (WP2). An older daemon is detected by their absence and reported, not silently accepted. |
| `source_used`, `decision_issued`, `mutation_observed`, `route_retested` as new receipt kinds | Declined as new kinds | Sightings, verdict receipts, store actions with readback and route checks already record these. WP12 adds only the one that is missing, the host's delivery report, and audits parent ids. |
| Recurring rechecks after cache refresh, compaction, checkpoint resume | Deferred | Needs a scheduler and real hosts; it belongs to the pilot (O9). `unlearn verify` can be rerun by hand today. |
| Quoting the review's scores | Declined | They are the reviewer's opinion of evidence, not a measurement, and the review says so. |

<!-- WORK PACKAGES FOLLOW -->
