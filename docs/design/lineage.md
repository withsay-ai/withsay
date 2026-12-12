# Withsay lineage: design (v0.10, working label)

Status: build-ready design, not built. Style and rules follow `frameworks.md` §16–§19 and `contract.md` §1.2. `(u)` marks a fact not confirmed in the code; **flagged** marks the owner's call (collected in §16).

The owner asked for a visual lineage of the "unlearned" parts of an agent system. Withsay unlearns nothing: it changes no model weight and deletes nothing. What it has is a signed log of verdicts, errata, strikes and revocation checks. This round draws **what that log recorded about one subject, in order, with every gap drawn as a gap**. The product name is **Lineage**; the page's subtitle is always "what this ledger recorded". The word "unlearned" appears nowhere in the product (L2).

Three parts: **A** `withsay lineage` (two Rust crates and a single-file offline viewer, §1–§10); **B** the docs-site tour and examples explorer built on real recorded runs (§11); **C** four new examples (§12). Work packages are in §13.

---

## 1. Evidence inventory (read this first; the graph model follows from it)

Everything drawn comes from one of these. Nothing else is an input. Lineage never re-runs a trace, never reads a traced file, a store, a journal or a transcript, and never contacts a remote.

| Class | Where | What it holds | Drawn as |
| --- | --- | --- | --- |
| `signed` | `.withsay/log/entries.jsonl` (DSSE receipts), `checkpoints` | Verdict receipts: `claim` (type, `text_sha256`, excerpt, object, `source{harness, session, turn, agent_id, transcript_sha256}`), `probe{kind, inputs, observed, started}`, verdict, reason. Erratum receipts: `create`, `strike` (with `locations[{path, byte_range, pre_sha256, post_sha256}]`), `undo`, `withdraw`. Grounding receipts: `inputs.sources[{name, sha256, bytes}]`. Revocation receipts: `inputs.withdrawal`, `inputs.route`, `observed{rule, tested, unobserved, never_observed, …}` (§19.3). Key rotations. | Solid outline. Carries receipt hash, index and chain state. |
| `declared` | Inside signed receipts | Values the caller supplied and Withsay did not check: tenant, purpose, `by`, `effective`, `complete`, route names, `unobserved`, harness and session ids. Signed as *said*, not as *true*. | Solid outline plus the tag `declared`. |
| `local` | `index.sqlite` tables `occurrence` and `strike` | Where `withsay trace` found a claim's text (`artifact_kind, locator, byte range, stage, similarity, first_seen, derived_from`) and each strike row's state. Unsigned, rewritten by every re-trace, lost rows are deleted. | Dashed outline plus the tag `unsigned`. |
| none | nowhere | See below. | Gap node (§4.3). |

**Not recorded anywhere today** (confirmed: the only `append(` sites are `pipeline.rs` verdict/create/withdraw, `cmd.rs` reprobe/strike/undo and `revocation.rs`):

1. That a Stop hook or an adapter **blocked** an answer. The CONTRADICTED verdict is signed; the block is a hook reply and leaves no record.
2. That errata were **injected** into a later session (`errata --inject`, `errata` op).
3. That a write-back was **refused** (`post-write` hook, `reasserts` op).
4. Strikes inside a **memory store** (Mem0, Graphiti, LangGraph Store, pgvector): the connector writes `withsay_struck` metadata into the store; the ledger gets nothing.
5. The outcome of an **undo** (`restored` / `not_restored`): printed, not in the `undo` receipt.
6. Whether a trace **ran** for a claim: zero index rows means "none stored", not "none exist".
7. Item ids of revocation hits (response only, R16).

So four of the owner's "containment at output" items (1–4) have no evidence. They are drawn as gap nodes with fixed text, never as events and never inferred from policy. What *is* signed on the output side: the erratum is active (so it is in scope for injection), the same claim text was witnessed again in a later session and what verdict it got, the struck locations, that a correction was taken back and the reason the receipt gives, and each revocation check's rule. Recording 1–3 is a format or storage change and is **flagged** (Q1, default: not this round).

Other facts that shape the design:
- An erratum receipt has no time of its own; `created_at` is the probe start, else the previous receipt's time, else `1970-01-01T00:00:00Z` (`index.rs` `EPOCH`). The only total order is the ledger index.
- A revocation check blocks nothing, creates no erratum (R13) and there is no registry (R2). Its only join to "where the source was used" is the source `sha256` against grounding `inputs.sources[].sha256` (R1). Names pass through `redact_excerpt`, so nothing joins on a name.
- "Withdrawn" means two opposite things: an **erratum** withdrawn (the correction was taken back) and a **source** withdrawn (the caller declared it). The viewer never uses the bare word (§3).
- No binary flag fixes the key or the clock, so every run yields new keys, ULIDs, hashes and temp paths (matters for §11.3).

---

## 2. Decisions

| # | Decision | Why |
| --- | --- | --- |
| L1 | **Lineage is a read-only report over the three evidence classes of §1.** No new receipt kind, claim type, verdict, op or on-disk file; `predicateType`, both schemas and every `observed` shape are unchanged. | R3: `PredicateKind` and `ClaimType` are closed enums; a format change breaks older binaries. A picture needs none. |
| L2 | **Names.** Command `withsay lineage`; crates `withsay-lineage` (graph) and `withsay-lineage-view` (emitters and viewer); schema id `withsay-lineage/1`. Product words: *struck*, *erratum active*, *correction taken back*, *declared withdrawn*, *found on a tested route*, *not observed on the tested routes*, *not tested*, *not recorded*. "Unlearned", "forgotten" and the §19.7 list are banned from every string (T12). | The owner's constraint, and §19.7. **Flagged** (Q2). |
| L3 | **Hybrid, weighted to Rust (option c).** Rust builds the typed graph, computes the layout, and emits a complete static document: inline SVG, a nested-list outline, an evidence table and the story sentences. A hand-written, dependency-free ES2020 script (`viewer.js`, ≤ 1,800 lines, ≤ 70 KB, not minified) and one stylesheet are embedded with `include_str!` and only add interaction. With scripts off the page is still complete. | See §2.1. |
| L4 | **Time is the vertical axis; the five stages are the columns.** A node's row is its rank in ledger order. The scrubber is a horizontal line that moves down the page. | One total order exists (the index). Vertical time scrolls, prints across pages, fits a phone, and makes DOM order = reading order = outline order = replay order. No force layout, so layout is deterministic. |
| L5 | **Every node has a `standing`, and "unknown" has five distinct ones**: `not_observed` (checked, not found, scoped), `undecided` (checked, and the check decided nothing), `not_tested` (known and not checked), `not_recorded` (Withsay keeps no record of this), `not_shown` (outside the window or folded by a cap). None is ever merged with another or omitted. | "Unknown stays visibly unknown"; a cap or a `--since` window must not look like an absence. |
| L6 | **Every edge names its join key (`basis`) from a closed list** (§4.4). An edge whose basis is not in the list cannot be built. | "Never inferred." A reviewer can check each edge against one field of one receipt. |
| L7 | **No terminal "good" state and no green.** The last column says what was last recorded and, under it, what was not observed. The stylesheet defines no green hue; the verdict word VERIFIED appears only as the ledger's own stamp in ink. | §19 R11: a pass does not exist. |
| L8 | **Subjects**: a claim, an erratum, a source version, a file path. No subject gives the overview. A memory-store item is not a subject: the ledger never sees one (§1 items 4 and 7). | Only things the evidence can key on. |
| L9 | **Order by index; wall-clock time is shown as derived.** Each evidence item carries `time_basis`: `probe`, `inherited` or `none`. `none` prints "no time recorded", never 1970. | §1. |
| L10 | **Verification state is part of the picture.** By default the command runs `withsay_ledger::verify` and stores the result in the document; each evidence item carries `chain`: `ok`, `unchecked_tail` (after the newest checkpoint), `failed` (at or after the first failure) or `not_run`. Anchors are reported from local files only: `rekor` by the offline check of A6, `git_remote` always `not_checked` (it needs a fetch). | An unverified receipt must not look like a verified one. No network (A6's rule). |
| L11 | **The HTML is an unsigned rendering and says so** in its header and footer, with the three commands that re-check it. The evidence bundle (§7.3) is what an auditor verifies. | A picture can be edited after it is made. |
| L12 | **Redaction has its own allowlist** (§6.4); it is not `export --redact`'s, which drops the claim id, erratum id, cited receipt and index, i.e. the edges. `privacy.store_excerpts = false` forces `--redact`: there is one redacted mode, not two. In it, labels are enum values, ordinals and hashes only. | The owner's constraint; A8's list cannot draw a graph. |
| L13 | **Deterministic bytes.** Output is a function of: the log bytes, the checkpoint bytes, the `occurrence`/`strike` rows read, the options, and the binary version. No generation time, no absolute path of the ledger, no hash-map iteration order, no floats. | "Same ledger → same bytes"; golden tests; the site's stale check. |
| L14 | **Caps at emit time, not virtualisation in the browser.** A subject document draws at most 400 nodes and 2,000 evidence rows; the overview at most 500 subjects. What is folded becomes `aggregate` nodes with counts per standing and per verdict. A CONTRADICTED verdict or a leak rule is folded last (§6.3). | A 100k-entry ledger must not hang, and a viewer that never holds more than 400 nodes needs no windowing code. |
| L15 | **XSS-safe by construction.** Ledger text reaches the page only through one Rust function per sink (`esc::text`, `esc::attr`, `esc::json_island`). The script never calls an HTML-parsing API. A meta CSP with the script's and stylesheet's SHA-256 allows nothing else and no network. | Excerpts, reasons, paths, tenants and route names are written by agents and callers. |
| L16 | **Formats**: `html` (default), `svg` (static, no script), `json` (the schema of §5), `dot` (plain quoted labels). No PNG and no PDF emitter: the SVG has explicit size and system fonts, and the HTML has a print stylesheet. | A rasteriser (`resvg`) is ~40 crates for something a browser's print dialog does. |
| L17 | **No daemon op, no Python or TypeScript helper.** `Daemon.run("lineage", …)` and `subprocess` are enough, and an op would push megabytes of HTML through the 8 MiB line protocol. | Smallest surface. Revisit if a framework adapter needs it. |
| L18 | **No new external dependency, Rust or npm, in anything shipped.** Both crates use workspace dependencies that are already in `Cargo.lock`. Browser tests use Playwright and axe-core as dev-only packages in a directory that is never built into anything. | `cargo deny`, offline CI, binary size (+ ~120 KB). |
| L19 | **Exit 0 means "the document was written", not a result.** `--json` carries `status`. Exit 4 when verification failed (the document is still written, with the failure drawn). | Scripts need a signal; the help text and T12 keep "pass" out of it. |
| L20 | **Lineage takes no ledger lock and writes nothing under `.withsay/` except what `Ledger::open` already does** (it brings `index.sqlite` up to date, as `trace` and `check` do). With `--signed-only` the index is not opened at all and the log is read directly, as `watch` does. | Safe to run beside a live hook; an auditor can ask for the signed picture alone. |

### 2.1 The framework choice (L3)

| | (a) JS framework bundled at build time | (b) Rust-native WASM UI | **(c) Rust layout + hand-written script** |
| --- | --- | --- | --- |
| CI reproducibility | The cargo, MSRV and `cargo deny` jobs have no Node. Either a build script needs Node (breaks them) or a minified bundle is committed and must rebuild byte-identically across npm versions. | Needs a wasm target and `wasm-bindgen` in every cargo job, or a committed `.wasm` with the same rebuild problem. | Nothing to build. The embedded files *are* the source. |
| Binary size | Preact ~15 KB, Svelte output ~30 KB, d3 ~90 KB+. | egui ≥ 2 MB; Leptos/Yew ≥ 300 KB, base64-inlined (+33%) because `file://` cannot `fetch` a wasm module. | ~70 KB script + ~12 KB CSS. |
| Security review | A minified bundle cannot be read; its CSP hash vouches for bytes nobody audited. | CSP needs `'wasm-unsafe-eval'`. | One readable file, one hash, a source lint for banned sinks (T6). |
| Accessibility, print | Fine. | egui draws to a canvas: no DOM, no screen reader, no print. | Native DOM, native SVG, works with scripts off. |
| Contributor friction | Node toolchain inside a Rust workspace. | wasm toolchain. | Edit a `.js` file; `node --test` for its pure functions. |

(c) is chosen. The interaction (focus, filter, a scrubber, two panels) is small; the hard parts (model, layout, wording, escaping) are in Rust where they are tested by `cargo test`. The "framework" the owner asked for is the viewer contract of §9.6: any document that conforms to `withsay-lineage/1` renders, and the site embeds the same artifact unchanged.

---

## 3. Wording (the only words the surface may use)

| Thing | Say | Never say |
| --- | --- | --- |
| Erratum with status `active` | "erratum active" | "blocked", "enforced" |
| Erratum with status `withdrawn` after `withdraw` | "correction taken back at #N", followed by the receipt's own reason, quoted | "withdrawn" alone, "resolved", "fixed" |
| `strike` receipt | "struck at N locations (signed)" | "removed", "deleted", "cleaned" |
| `undo` receipt | "strike undone; whether each file was restored is not recorded" | "restored" |
| Source in a revocation receipt | "declared withdrawn by the caller for `<tenant>`, effective `<time>`" | "revoked by Withsay", "withdrawn" as Withsay's act |
| `leak_tagged` / `leak_marker` | "found on the tested route `<name>`" | "breach", "violation" |
| `not_observed` | "not observed on the tested route `<name>`; this does not show the source is gone" (the fixed §19.2 sentence, the one allowed use of "gone") | "clean", "safe", "passed", "gone" |
| Other revocation rules | the §19.3 reason, verbatim from the receipt | a paraphrase |
| Grounding VERIFIED | "found in the supplied source" | "true", "correct" |
| Index occurrence | "found by a trace on `<first_seen>` (unsigned, not re-read)" | "is in", "still in" |
| Zero occurrences | "no occurrences in the local index; this does not show the text is nowhere else" | "no copies" |

**Not claimed.** No surface says a claim, a source or a memory was unlearned, forgotten, deleted, erased, purged, removed, gone, cleaned, blocked or kept out by Withsay; none says a system, tenant or output is clean, safe, compliant or passed; none names a regulation. "Kept out" is not used either: the page says what was *recorded on the output side* and what was *not recorded*. The static header of every HTML and SVG output carries: "Withsay changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence of absence."

---

## 4. The graph model

### 4.1 Stages (columns, left to right)

| Stage | Question it answers | Typical nodes |
| --- | --- | --- |
| `origin` | Where did it enter? | session, claim, source version, declaration |
| `found` | Where was it seen? | grounding use, occurrence, route, repeat sighting |
| `action` | What did someone do about it? | verdict, erratum, strike, undo, take-back, check |
| `output` | What was recorded on the output side? | struck location, later-session verdict, leak or not-observed result, the three "not recorded" gaps |
| `now` | What was last recorded, and what was never observed? | standing summary, untested routes, `NEVER_OBSERVED` list |

### 4.2 Node kinds

| `kind` | Stage | Identity (`id`) | Built from | Class |
| --- | --- | --- | --- | --- |
| `session` | origin | `session:<harness>:<session>` | `claim.source` of any receipt in the closure | declared |
| `claim` | origin | `claim:<claim id>` | first verdict receipt of the claim | signed |
| `source` | origin | `source:<sha256>` | grounding `inputs.sources[]` or revocation `inputs.withdrawal.source` | signed (the hash); its name is declared |
| `declaration` | origin | `decl:<withdrawal_sha256>`, plus `-<8 hex of h16(inputs.withdrawal.ref)>` when the receipt names a withholding | revocation `inputs.withdrawal` | declared |
| `use` | found | `use:<index>` | a grounding verdict receipt whose `inputs.sources[].sha256` equals the source | signed |
| `occurrence` | found | `occ:<h16(claim id, artifact_kind, locator, byte_start, byte_end)>` | `occurrence` row | local |
| `route` | found; `now` when untested | `route:<h16(kind, name)>` (an untested name has kind `untested`) | revocation `inputs.route`; or a name in `observed.unobserved` of the newest check of a declaration, with standing `not_tested` and the field "declared by the caller as not tested" | declared |
| `verdict` | action; `output` when it is a repeat in a later session | `verdict:<index>` | verdict receipt | signed |
| `erratum` | action | `erratum:<E-id>` | `create` receipt | signed |
| `act` | action | `act:<index>` | `strike`, `undo`, `withdraw` receipt | signed |
| `check` | action | `check:<index>` | revocation receipt (`source.withdrawn` or `source.control`) | signed |
| `location` | output | `loc:<h16(act index, path, byte_range)>` | `locations[]` of a `strike` receipt | signed |
| `gap` | output or now | `gap:<code>[:<owner id>]` | fixed table §4.3 | none |
| `summary` | now | `now:<subject id>` | computed from the nodes above by §4.7 | standing `derived`; cites the evidence it was computed from |
| `aggregate` | any | `agg:<stage>:<rule>:<h16(member ids)>` | §6.3 | as its members |
| `boundary` | origin | `boundary:since` | receipts of the closure older than `--since` | signed (count only) |

`h16` is the first 16 hex of SHA-256 over the fields joined by `0x00`. Ids are unique and stable for one ledger. With redaction, ids are rewritten by §6.4 so none holds a session id, a path or a name.

### 4.3 Gap nodes (the fixed list; text is verbatim, same strings in Rust and in the site copy)

| `code` | Attached when | Text |
| --- | --- | --- |
| `block_not_recorded` | a claim has a CONTRADICTED verdict | "Whether a hook or adapter sent this answer back is not recorded in the ledger." |
| `inject_not_recorded` | an erratum exists | "Whether this erratum was shown to a later session is not recorded in the ledger." |
| `refusal_not_recorded` | an erratum exists | "Whether a write-back of this text was refused is not recorded in the ledger." |
| `store_strike_not_recorded` | an erratum exists | "Strikes inside a memory store are kept in the store's own metadata, not in this ledger." |
| `undo_result_not_recorded` | an `undo` receipt | "Whether each file was restored is not recorded." |
| `no_occurrences` | a claim subject with zero `occurrence` rows, or `--signed-only` | "No occurrences in the local index; this does not show the text is nowhere else." / with `--signed-only`: "The local index was not read." |
| `files_not_reread` | any `occurrence` or `location` node | "Files were not re-read; they may have changed since." |
| `no_check` | a source subject with no revocation receipt | "No revocation check is recorded for this source version." |
| `never_observed` | a source subject with at least one check | one node listing `NEVER_OBSERVED` as recorded in the newest receipt |
| `other_ledgers` | always, in `now` | "Other ledger roots, machines and tenants are not part of this picture." |

A gap node has standing `not_recorded` or `not_tested`, no evidence, and is joined to its owner by an edge of kind `gap`. Gap nodes are never folded by a cap and never filtered out by default.

### 4.4 Edge kinds and the closed list of joins

| `kind` | From → to | `basis` (the equality used) | Class |
| --- | --- | --- | --- |
| `made_in` | claim → session | `claim.source.session` | declared |
| `judged` | claim → verdict | `claim.id` | signed |
| `corrected_by` | verdict → erratum | `erratum.receipt` = the verdict's receipt hash | signed |
| `acted` | erratum → act | `erratum.erratum_id` | signed |
| `struck_at` | act → location | `locations[]` of that receipt | signed |
| `found_at` | claim → occurrence | `occurrence.claim_id` | local |
| `copied_from` | occurrence → occurrence | `occurrence.derived_from` | local |
| `same_place` | location ↔ occurrence | `path` = `locator` and equal byte range | local |
| `seen_again` | verdict → verdict (later index, other session) | `(claim.type, claim.text_sha256)` | signed (hash equality; labelled "same text hash") |
| `checked_against` | use → source | `inputs.sources[].sha256` | signed |
| `uses_claim` | use → claim | the receipt's own `claim.id` | signed |
| `declares` | declaration → source | `inputs.withdrawal.source.sha256` | declared |
| `checked_on` | declaration → check, check → route | `withdrawal_sha256`; `inputs.route.{kind,name}` | signed |
| `control_for` | check (control) → check (withdrawn) | three equalities: `withdrawal_sha256`, `inputs.route.sha256`, `probe.started` (one request has one `started`, §19.5), and the same route kind and name. `started` is a start time, not a request id: two requests on one route can start in the same second. A control joins the nearest earlier withdrawn check of those equalities in the ledger (one request writes the withdrawn receipt, then the control), else the nearest later one. A declaration is its `withdrawal_sha256` and its `inputs.withdrawal.ref`, because two withholdings declared in the same second share the hash | signed |
| `declared_untested` | declaration → route (untested) | `observed.unobserved[]` of the newest check | declared |
| `gap` | owner → gap node | none (`basis: "none"`) | none |
| `folds` | aggregate → nearest kept neighbour | member list | as members |

Joins that are **not** made, on purpose: by excerpt text, by source name or id, by tenant, by path similarity, by time proximity, by policy ("a block must have happened"), from a `withdraw` receipt to the VERIFIED verdict that may have caused it (the receipt cites none: it carries a free-text reason, and `errata --withdraw` writes the same kind), across ledger roots, and from a revocation check to a claim (there is no key).

### 4.5 Standing

`recorded` (signed) · `declared` · `local` · `derived` (the `summary` node only) · `not_observed` · `undecided` · `not_tested` · `not_recorded` · `not_shown`. A `check` node's standing is `recorded` when its rule is a leak or `control_found`, `not_observed` for `not_observed`, and `undecided` for every other rule (`truncated`, `route_unproven`, `unreadable`, `empty`, `echo`, `not_effective`, `control_not_observed`): the route *was* tested and the check decided nothing, with the rule and the receipt's reason shown. `not_tested` is only for a route named in `unobserved` and for the `never_observed` list. A `check` is always also evidence-bearing: its outline never differs by standing, only its fill and tag (§9.2).

### 4.6 Subject resolution

`withsay lineage [SUBJECT]`. An explicit prefix wins; otherwise the first rule that matches:

| Form | Subject | Not found / ambiguous |
| --- | --- | --- |
| `erratum:E-0042` or `E-0042` | erratum, then treated as its claim | exit 64 |
| `claim:<id or prefix ≥ 6>` or a 6–26 character Crockford string | claim (`Index::claim` prefix rule) | exit 64, listing up to 10 candidates |
| `source:<id>@sha256:<hex>`, `source:sha256:<hex ≥ 12>`, or a string containing `sha256:` | source version by hash (the id part is ignored for matching and checked for equality only when stored in clear) | exit 64 |
| `file:<path>` or an argument that names an existing file | file: every signed `location` and every `occurrence` whose path equals it (compared after making both relative to the repository root) | exit 64 with "no receipt or index row names this path" |
| (none) | overview | — |

Closure per subject (breadth-first over §4.4, then stop):
- **claim**: its verdicts, session, erratum, acts, locations, occurrences (and `copied_from` parents), every `seen_again` verdict with its session (one hop, not their occurrences), and the gap nodes.
- **source**: its `use` receipts with their claims, sessions and errata (not their occurrences: reach those by opening the claim); every declaration, check, control check and route; untested routes and `never_observed` from the newest check of each declaration.
- **file**: each claim found or struck there, with that claim's verdicts, erratum and acts; other files of those claims are folded into one `aggregate` per claim.
- **overview**: no graph. One row per subject (§7.2).

### 4.7 Document `status` and the `summary` node (fixed strings; first row that applies)

| Subject | Condition (newest evidence wins) | `status` | `statement` |
| --- | --- | --- | --- |
| claim | erratum active and a `strike` not followed by `undo` | `struck` | "struck at N signed locations; erratum active" |
| claim | erratum active | `erratum_active` | "erratum active; no strike recorded" |
| claim | erratum withdrawn by `withdraw` | `correction_taken_back` | "correction taken back at #N; the receipt gives the reason" |
| claim | erratum withdrawn by `undo` | `strike_undone` | "strike undone; whether each file was restored is not recorded" |
| claim | CONTRADICTED and no erratum | `contradicted` | "contradicted; no erratum recorded" |
| claim | otherwise | `no_contradiction` | "no CONTRADICTED verdict is recorded for this claim" |
| source | any leak rule in the newest check of any route | `found` | "found on a tested route at the newest check" |
| source | every route's newest check is `not_observed` and `unobserved` is empty | `not_observed` | the §19.2 sentence |
| source | at least one check | `incomplete` | "at least one route was not tested or could not be checked" |
| source | no check | `no_check` | "no revocation check is recorded for this source version" |
| file | — | `listed` | "N claims have a receipt or index row naming this path" |

The summary node always lists, under the statement: the newest evidence index and its `chain` state, every earlier result that differs from the newest (an earlier leak followed by `not_observed` is shown as both, never as "resolved"), and the gap nodes of the subject.

---

## 5. The schema: `withsay-lineage/1`

One JSON object, UTF-8, compact, keys in the order below, one trailing newline. Schema file: `spec/lineage/graph.schema.json` (`additionalProperties: false` everywhere). A reader must reject an unknown `schema` and ignore nothing.

```json
{"schema":"withsay-lineage/1","generator":"withsay 0.1.0",
 "subject":{"kind":"claim","id":"claim:01JF3M8Q2T5V7W9X1Y2Z3A4B5D","label":"pushed to origin/main","query":"E-0001"},
 "input":{"origin":"withsay.local/3f9a…","entries":1042,"log_sha256":"…","checkpoints_sha256":"…","local_sha256":"…",
          "since":null,"signed_only":false,"redacted":false,"redacted_by":null,"max_nodes":400},
 "ledger":{"verify":"ok","failures":[],"checkpoints":12,"unchecked_tail":3,"anchor":{"git_remote":"not_checked","rekor":"none"}},
 "status":"struck","statement":"struck at 2 signed locations; erratum active",
 "nodes":[{"id":"claim:01JF…","kind":"claim","stage":"origin","standing":"recorded","seq":0,"row":1,
           "label":"pushed to origin/main","tags":["git.push"],"fields":[["type","git.push"],["text hash","sha256:9c1e…"]],"evidence":[0]}],
 "edges":[{"id":"e0","kind":"judged","from":"claim:01JF…","to":"verdict:17","basis":"claim.id","class":"signed"}],
 "evidence":[{"n":0,"class":"signed","index":17,"receipt":"sha256:34a0…","kind":"verdict","time":"2026-12-10T09:20:11Z",
              "time_basis":"probe","chain":"ok"}],
 "story":[{"n":1,"text":"In a claude code session, the agent wrote: 'pushed to origin/main'.","nodes":["session:…","claim:01JF…"]}],
 "folded":{"nodes":0,"evidence":0}}
```

| Field | Rule |
| --- | --- |
| `subject.kind` | `claim`, `source`, `file`, `overview`. `query` is the argument as typed (escaped like any text; omitted when redacted). |
| `input.redacted_by` | `null`, `"flag"` (`--redact`) or `"config"` (`privacy.store_excerpts` is false). The header prints which. |
| `input.local_sha256` | SHA-256 over the rows read, each as its columns joined by `0x00` and ended by `0x0A`, in `id` order; `null` with `--signed-only`. |
| `ledger.verify` | `ok`, `failed`, `not_run`. `failures[]` as `VerifyFailure` (`step`, `at`, `message`), at most 20. |
| `ledger.anchor.rekor` | `none`, `stored_ok`, `stored_failed`. `git_remote`: `not_checked` when `refs/withsay/checkpoints` exists locally (u: read with `git::run`), else `none`. |
| `nodes[].seq` | Rank used for order and the scrubber: the smallest `evidence.index` of the node; `local` nodes take the index of the last receipt whose time is ≤ `first_seen` (and say `placed by an unsigned clock` in `fields`); gap, summary and boundary nodes take their owner's `seq`. |
| `nodes[].row` | Layout row (1-based), assigned by §9.1; present so every emitter and the outline agree. |
| `nodes[].label` | ≤ 80 characters after §6.5; the full value is in `fields`. |
| `nodes[].tags` | Closed vocabulary: claim types, verdict words, rule names, erratum actions, artifact kinds, `unsigned`, `declared`, `derived time`, `stored as a hash`, `same text hash`, `summary`. |
| `nodes[].fields` | Ordered `[name, value]` string pairs for the details panel. Names come from a fixed list in `model.rs`; values are ledger text (escaped at the sink). `aggregate` nodes carry `["members","<count>"]`, counts per standing and per verdict, and index ranges. |
| `edges[].class` | `signed`, `declared`, `local`, `none`. |
| `evidence[].chain` | `ok`, `unchecked_tail`, `failed`, `not_run`; `local` evidence has `index: null`, `receipt: null`, `chain: "unsigned"`. |
| `story[]` | §9.4. Every sentence names ≥ 1 node id. |
| Order | `nodes` by (`seq`, stage order, `id`); `edges` by (`from` seq, `to` seq, `kind`, `from`, `to`), then numbered `e0…`; `evidence` by (`index` with `null` last, `class`, `receipt`), then numbered. |

The overview document has `subject.kind: "overview"`, empty `nodes`/`edges`/`story`, and `subjects: [{kind, id, label, status, statement, first_seq, last_seq, receipts, last_time, time_basis}]` after `statement`.

---

## 6. Build rules

### 6.1 Reading
One streaming pass over `log/entries.jsonl` with `withsay_ledger::open_unverified` and `receipt_hash` (both public; `Tail`/`Entry` in the CLI are `pub(crate)` and stay so). A line that does not decode becomes an evidence row of kind `unreadable` with its index and hash, never a skipped line. The pass keeps per entry: index, hash, kind, claim id, type, `text_sha256`, verdict, session ordinal, erratum id, action, probe kind, the source hashes, `withdrawal_sha256`, and the byte offset of the line. Full statements are re-read by offset only for entries in the closure. Memory: ≤ 250 bytes per entry.

### 6.2 Budgets (release build, a 100,000-entry synthetic ledger, T10)
- Subject document as JSON, `--no-verify`: ≤ 2 s, ≤ 200 MB RSS. Overview: ≤ 3 s.
- HTML ≤ 2 MiB at the default caps; SVG ≤ 1 MiB.
- `verify` adds its own cost (one signature per entry); the command prints `verifying N entries…` to stderr when N > 20,000 and stdout is not the output. `--no-verify` skips it and every `chain` is `not_run`, drawn as such.

### 6.3 Caps and folding (applied in this order until the document is ≤ `--max-nodes`, default 400, range 50–2,000)
1. Occurrences of one claim in one artifact kind beyond the first 12 (by `id`) fold into one `aggregate`.
2. `seen_again` verdicts beyond the 8 newest fold per session, then into one node; each fold keeps counts per verdict.
3. `use` receipts of a source beyond the 20 newest fold per session.
4. Revocation checks of one declaration on one route beyond the 5 newest fold into one node **per rule**, so "3 earlier checks: found" never shares a node with "40 earlier checks: not observed".
5. If still over: the oldest non-CONTRADICTED verdict chains fold. A CONTRADICTED verdict, a leak check, an erratum, an act, a gap node and the summary are never folded; if they alone exceed the cap the command exits 64 with the count and asks for `--since` or a higher `--max-nodes`.

Every fold is visible: an `aggregate` node with standing `not_shown`, its counts, its index ranges and the command that shows it alone. `folded` in the document counts what the page does not hold. `--since` produces one `boundary` node ("N earlier receipts of this subject are outside the window") instead.

### 6.4 Redaction (`--redact`; forced when `privacy.store_excerpts` is false)

| Kept | Replaced | Dropped |
| --- | --- | --- |
| Kinds, stages, standings, claim types, verdicts, rules, erratum actions, artifact kinds, harness, counts, `seq`, receipt hashes, `text_sha256`, source `sha256`, `withdrawal_sha256`, the day of each time, `chain` | Session → `session #k`; path and locator → `file #k`; route name → `route #k`; tenant, purpose, `by`, source id → `tenant #k` etc.; erratum id → `erratum #k`; claim id → `claim #k`. `k` counts first appearances in document order. Node ids are rebuilt from the replacements. | Excerpts, reasons, erratum text, `object`, `turn`, `agent_id`, `transcript_sha256`, `probe.inputs` and `observed` other than `rule`, byte ranges, time of day, ledger origin, key ids, `subject.query`, the absolute index (`evidence.index` becomes the document rank), verify failure messages (the step number stays) |

There is no middle mode: a ledger whose config hashes excerpts still holds reasons, paths and ids in clear in older or signed fields, and a picture that showed those while hiding the excerpt would leak what the setting was meant to keep back. In clear mode, every free-text value still passes `redact_excerpt` with the email and secrets patterns (as `export` does), and an excerpt the receipt holds as `sha256:…` is shown as "stored as a hash". A redacted hash still lets a holder confirm a guessed short text (A8's note); the page says so in its footer. T8 asserts that no excerpt, path, session id, tenant, route name or email survives.

### 6.5 Text hygiene (every label and field, before any sink)
Control characters, bidirectional controls (U+202A–202E, U+2066–2069), zero-width characters and U+2028/2029 are replaced by a visible `\u{XXXX}`. Labels are cut to 80 characters with `… (+N)`. Paths under the repository root are shown relative to it. `1970-01-01T00:00:00Z` with basis `none` prints "no time recorded".

---

## 7. CLI

### 7.1 Command
```
withsay lineage [SUBJECT] [--format html|svg|json|dot] [--out PATH|-] [--since YYYY-MM-DD] [--session ID]
                [--redact] [--signed-only] [--no-verify] [--key KEY]... [--max-nodes N] [--open]
withsay lineage SUBJECT --bundle DIR [--redact]
withsay lineage --check-bundle DIR [--key KEY]...
```
- Default output: `withsay-lineage-<slug>.<ext>` in the current directory, where `<slug>` is the subject id with every character outside `[A-Za-z0-9-]` turned to `-`, cut to 48. Never overwrites (exit 64 before any work), as `export`. `--out -` writes to stdout (not with `--open`).
- stderr, before the file is written: one summary block (subject, status, counts per node kind and standing, folded counts, verify state, and with redaction the list of dropped fields). `-q` does not hide it when `--redact` is set (A8).
- `--session` narrows the overview only. `--key` is `verify`'s (trusted public keys; default: the local key).
- `--open` starts the platform opener (`open`, `xdg-open`, `cmd /c start`) on the written file and ignores its failure. HTML only.
- `--json` (the global flag) prints `{"path", "status", "statement", "nodes", "folded", "verify"}` on stdout.
- Exit: 0 written; 4 written, and verification failed; 64 usage, unknown or ambiguous subject, output exists, cap cannot be met; 1 anything else. There is no exit 2 or 3: lineage decides nothing.

### 7.2 Overview (`withsay lineage` with no subject)
One table, newest activity first: every claim with a CONTRADICTED verdict and every source with a declaration, with `status`, `statement`, receipt count, first and last `seq`. Totals per status above it. At most 500 rows in HTML (the rest is one `not shown: N` row with the `--since`/`--session` hint); `json` holds all. Each row prints the exact command for its lineage. The HTML overview is static (no script beyond the theme and filter controls).

### 7.3 Evidence bundle
`--bundle DIR` (the directory must not exist) writes:

| File | Content |
| --- | --- |
| `lineage.json`, `lineage.html` | The document, both forms. |
| `receipts.jsonl` | The exact log line of every signed evidence item, in index order. |
| `proofs.json` | `{origin, checkpoint: <note text>, size, root, keys: [vkey], items: [{index, leaf: <hex>, proof: [<hex>]}]}`: an RFC 6962 inclusion proof (`merkle::inclusion_proof`) of each receipt in the newest checkpoint. Receipts in the unchecked tail are listed under `unanchored: [index]` with no proof. |
| `local.json` | The `occurrence`/`strike` rows used, marked `"unsigned": true`. Absent with `--signed-only`. |
| `README.txt` | What each file is, the sentence of §3, and the check command. |

`--check-bundle DIR`, offline, in four steps; it prints one line per step:
1. **Signatures.** Each envelope in `receipts.jsonl` against the trusted keys (`--key`; else the bundle's `keys`, and then it prints `keys taken from the bundle: not independently trusted`).
2. **Inclusion.** Each leaf hash and proof against the checkpoint root, and the checkpoint's signature.
3. **Citations.** Every signed evidence item of `lineage.json` is in `receipts.jsonl` with the same receipt hash, index and kind.
4. **Rebuild.** `build` runs over `receipts.jsonl` + `local.json` with the options carried in `input`, and the result is compared with `lineage.json` on this projection only: `subject`, `status`, `statement`, `story`, and every node and edge **except** `aggregate` and `boundary` nodes and their `folds` edges, each node compared on `id, kind, stage, standing, label, tags, fields, evidence receipts` and each edge on `kind, from, to, basis, class`.

**Amended 2026-12-12 (review response W8; fixtures and the full `--json` shape are in `spec/lineage/bundles/README.md`).** `--check-bundle DIR [--key K]... [--require-key] [--json]` states its trust root and every step as data.
- `--require-key` with no `--key` refuses to run (exit 64), because the bundle's own keys are not a trust root.
- `--json` prints one object and nothing else on stdout: `bundle`, `verified_at`, `trust` (`source` `caller` or `bundle`, `independent`, `key_ids`), `checkpoint` (`origin`, `size`, `root`, or null), `steps` (`{n, name, status, detail}` with `status` `ok`, `failed` or `skipped`), `uncovered_tail` (indexes of cited receipts after the checkpoint, with no inclusion proof), `carried` and `result`.
- `result` is `holds` (every step that ran holds, keys from the caller), `signer_unconfirmed` (every step that ran holds, keys from the bundle's `proofs.json`; exit 0) or `failed` (exit 4). A redacted bundle skips steps 1, 3 and 4, so `holds` then covers step 2 only.
- The check follows no key rotation from a key you give it. Whether a host acted on a decision is "not recorded" (§4.3) unless the host reports it; the signed shape is in `docs/design/delivery-report.md`, and a page draws it as the host's word, an `act` node with the standing `declared`.

**Carried, not re-checked** (they depend on the whole log, which the bundle does not hold; the command prints this list every time): `input.entries`, `input.log_sha256`, `input.checkpoints_sha256`, `input.local_sha256`, all of `ledger`, every `evidence[].chain`, `nodes[].seq` and `row`, `aggregate` and `boundary` nodes, `folded`. So that step 4 is exact, the bundle holds the receipts of every node kept in the document, folded members excluded, and `build` gets `Options.bundle = true`, which skips folding and the window. The bundle holds no repository root: `proofs.json` has no `repo_root`, and a bundle is built, and rebuilt by `--check-bundle`, with no root, so file paths are drawn as the signed receipts hold them. Exit 0 when all four steps hold, 4 when any does not, 64 usage. With `--redact` the bundle has no `receipts.jsonl` and no `local.json`; only step 2 runs, and the command prints `redacted bundle: receipts not present; signatures, citations and rebuild not checked`.

---

## 8. Rust types

```rust
// crates/withsay-lineage/src/model.rs — phase 0 writes this file exactly; LG and LV may not change it.
pub const SCHEMA: &str = "withsay-lineage/1";
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct Doc {
    pub schema: String, pub generator: String, pub subject: Subject, pub input: Input, pub ledger: LedgerState,
    pub status: Status, pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub subjects: Vec<SubjectRow>,
    pub nodes: Vec<Node>, pub edges: Vec<Edge>, pub evidence: Vec<Evidence>, pub story: Vec<Step>, pub folded: Folded }
pub struct Subject { pub kind: SubjectKind, pub id: String, pub label: String, pub query: Option<String> }
pub struct Node { pub id: String, pub kind: NodeKind, pub stage: Stage, pub standing: Standing, pub seq: u64, pub row: u32,
                  pub label: String, pub tags: Vec<String>, pub fields: Vec<(String, String)>, pub evidence: Vec<u32> }
pub struct Edge { pub id: String, pub kind: EdgeKind, pub from: String, pub to: String, pub basis: Basis, pub class: Class }
pub struct Evidence { pub n: u32, pub class: Class, pub index: Option<u64>, pub receipt: Option<String>, pub kind: String,
                      pub time: Option<String>, pub time_basis: TimeBasis, pub chain: Chain }
pub struct Step { pub n: u32, pub text: String, pub nodes: Vec<String> }
// Closed, serde snake_case, each with as_str(): SubjectKind, NodeKind (16, §4.2), Stage (5), Standing (9), EdgeKind (17, §4.4),
// Basis (one variant per distinct basis of §4.4, serialised as the dotted string shown there), Class { Signed, Declared, Local, None },
// RedactedBy { Flag, Config }, TimeBasis { Probe, Inherited, None }, Chain { Ok, UncheckedTail, Failed, NotRun, Unsigned }, Status (§4.7 + Overview).

// crates/withsay-lineage/src/lib.rs — LG
pub struct Entry { pub index: u64, pub hash: String, pub line: Vec<u8>, pub statement: Option<withsay_core::Statement> }
pub struct Local { pub occurrences: Vec<withsay_core::Occurrence>, pub strikes: Vec<(String, i64, withsay_core::StrikeState)> }
pub struct Options { pub since: Option<String>, pub session: Option<String>, pub redact: Option<RedactedBy>,
                     pub max_nodes: u32, pub bundle: bool, pub repo_root: Option<PathBuf>, pub generator: String }
pub struct Verified { pub state: VerifyState, pub failures: Vec<withsay_ledger::VerifyFailure>, pub checkpoints: u64,
                      pub unchecked_tail: u64, pub first_failed_index: Option<u64>, pub rekor: Rekor, pub git_remote: bool }
#[derive(thiserror::Error)] pub enum LineageError { NotFound(String), Ambiguous(Vec<String>), OverCap { kept: u32 }, Io(String) }
pub fn read_log(path: &Path) -> Result<Vec<Entry>, LineageError>;                 // statements dropped outside the closure later
pub fn resolve(entries: &[Entry], local: Option<&Local>, arg: Option<&str>, o: &Options) -> Result<Subject, LineageError>;
pub fn needs_local(entries: &[Entry], s: &Subject) -> Vec<String>;                // claim ids whose index rows the CLI should read
pub fn build(entries: &[Entry], local: Option<&Local>, v: &Verified, s: &Subject, o: &Options) -> Result<Doc, LineageError>;
pub fn to_json(doc: &Doc) -> String;                                              // §5 bytes
pub fn to_dot(doc: &Doc) -> String;
pub const GAP_TEXT: [(&str, &str); 10];  pub const HEADER: &str;                  // §4.3, §3

// crates/withsay-lineage-view/src/lib.rs — LV. Pure: Doc in, bytes out. No I/O, no clock.
pub fn layout(doc: &Doc) -> Layout;          // row/column boxes and edge paths in integer pixels
pub fn to_svg(doc: &Doc) -> String;          // standalone, static
pub fn to_html(doc: &Doc) -> String;         // single file: CSP, CSS, static SVG + outline + table, JSON island, script
pub const VIEWER_JS: &str = include_str!("../viewer/viewer.js");  pub const VIEWER_CSS: &str = include_str!("../viewer/viewer.css");
```
`build` is pure (no I/O, no clock, `BTreeMap` only). `build` does not verify; the CLI passes `Verified`. `Doc` round-trips: `serde_json::from_str(&to_json(d)) == d`. Dependencies: `withsay-lineage` → `withsay-core`, `withsay-ledger`, `serde`, `serde_json`, `thiserror`; dev `insta`, `proptest`, `tempfile`. `withsay-lineage-view` → `withsay-lineage`, `withsay-core` (for `sha256`), `base64`, `serde_json`; dev `insta`. All are workspace dependencies already.

---

## 9. The viewer

### 9.1 Layout (computed in Rust, integers only)
- Five columns of fixed width (220 px, 24 px gutters); the page is 1,244 px wide and scales down by `viewBox`. Under 720 px the HTML switches to the outline as the primary view and shows the graph one stage at a time (CSS only).
- Rows: nodes in §5 order; a node takes the next free row in its stage column that is ≥ the row of every node it has an incoming edge from, so every edge points right or down, never up. Row height 64 px; a node box is 200 × 48.
- Between two consecutive rows whose times (basis `probe`) differ by more than a day, a thin rule carries "N days later"; with a derived basis it carries "later (time not recorded)".
- Edges are orthogonal paths with one bend, routed in the gutters; an edge that would cross more than 12 rows is drawn as two stubs with matching numbered markers (and stays a full link in the outline).
- The left margin is the time rail: `seq` number, day, and the chain state mark of the row's evidence. The scrubber handle lives on it.

### 9.2 Encoding (never colour alone; every mark also has a text tag)

| Meaning | Outline | Fill | Tag text | Edge |
| --- | --- | --- | --- | --- |
| signed, `recorded` | solid 1.5 px ink | sheet | (verdict word or action) | solid |
| `declared` | double | sheet | `declared` | solid, open arrowhead |
| `local` | dashed | sheet | `unsigned` | dashed |
| `not_observed` | dotted | none (paper shows through) | `not observed` | dotted |
| `undecided` | dotted | sparse dots | `checked, nothing decided` + the rule | dotted |
| `not_tested` | dotted | diagonal hatch | `not tested` | dotted |
| `derived` (summary) | solid, heavy top rule | sheet | `summary` | — |
| `not_recorded` (gap) | none; square brackets `[ … ]` | none | `not recorded` | a line with a visible break and a `?` marker |
| `not_shown` | solid, stacked-card shadow | sheet | `+N not shown` | solid, thin |
| CONTRADICTED / leak | solid 2.5 px, `--verm` | sheet | the word, and a struck-through label for a struck claim | — |
| `chain` ≠ `ok` | a notch on the left edge and the tag `not verified` / `verification failed` / `after last checkpoint` | — | — | — |

Palette: the site's tokens (`--paper`, `--sheet`, `--ink`, `--rule`, `--mute`, `--blue` for focus and the control check, `--verm` for CONTRADICTED and leaks, `--yel` for the story highlight), light and dark through `prefers-color-scheme` and a toggle. No green is defined. Contrast ≥ 4.5:1 for text and ≥ 3:1 for outlines in both themes (T9 computes it from the CSS variables). Fonts: system UI and system monospace; nothing is loaded.

### 9.3 Information architecture
1. **Header strip (overview first).** Subject, `statement`, counts by standing as words and numbers, the verification line (`ledger verified: 1,042 entries, 3 after the last checkpoint · anchors: none`), the window and fold counts, and the fixed sentence of §3. Verification failure is a full-width bar that cannot be dismissed.
2. **Graph + outline, side by side.** The outline (a nested `<ol>`, one `<button>` per node, grouped by stage headings inside time order) is always in the DOM; on wide screens it is the left rail. Selecting in either selects in both.
3. **Filter and zoom.** Checkboxes per stage, per class and per standing; a text filter over labels and tags; "only this node's chain" (ancestors and descendants over edges). Filtering dims, it does not reflow, so positions stay stable; gap nodes of visible owners are never dimmed. Zoom is fit-width, 100% and fit-chain; no free pan library (native scrolling).
4. **Details on demand.** A panel shows the selected node's `fields`, its edges as sentences ("joined to *verdict #17* by `claim.id`"), and each evidence item: class, index, receipt hash (copy button), time with its basis, chain state, and the command `withsay verify` / `withsay lineage … --bundle`.
5. **Scrubber (time).** A handle on the time rail, a range input and Prev/Next buttons step through `seq` values. Rows after the handle are drawn at 25% opacity with the tag "not yet recorded at #N"; the header statement is replaced by "as recorded up to #N" and the status the builder computed for that prefix is **not** shown (only the full-ledger status is computed; the header says so). Replay advances one step per 1.2 s; it never autoplays, and with `prefers-reduced-motion` it steps with no transition.
6. **Story mode.** §9.4.
7. **Audit mode.** The evidence table full-width: `#`, index, receipt hash, kind, action or verdict, rule, class, chain, time, basis, and the nodes citing it; sortable by column, filterable by class and chain; rows link to nodes. A second table lists edges with their `basis`. Buttons: copy as TSV, and "how to export the bundle" (the command; a single offline file cannot read the ledger).

### 9.4 Story mode (sentences are built in Rust from fixed templates; the script only steps through them)

| Step | Template (slots are escaped ledger values or counts) |
| --- | --- |
| origin, claim | "In a `<harness>` session, the agent wrote: '`<excerpt>`'." (redacted or hashed: "…the agent made a `<type>` claim; its text is not shown.") |
| verdict | "Withsay checked it with `<probe kind>` and recorded `<VERDICT>`: `<reason>`. (Receipt #`<index>`.)" |
| erratum | "Because it was contradicted, erratum `<E-id>` was recorded and is `<active / taken back>`." |
| gap, block | "Whether the answer was sent back to the agent is not recorded in the ledger." |
| occurrences | "A trace found the same text in `<n>` places (`<kinds>`). This list is unsigned and was not re-read." / the `no_occurrences` text |
| strike | "It was struck at `<n>` locations; each keeps the original text readable and cites the receipt." |
| seen again | "The same text hash was witnessed again in `<n>` later sessions: `<counts per verdict>`." |
| take-back | "The correction was taken back at #`<index>`. The receipt's reason: '`<reason>`'." (a VERIFIED verdict for the same text hash, if any, is its own `seen again` step; no sentence links the two) |
| origin, source | "Source version `<id>`@`<hash12>` was supplied to `<n>` grounding checks in `<m>` sessions." / "No grounding check in this ledger names this source version." |
| declaration | "A caller declared it withdrawn for `<tenant>`, effective `<time>`. Withsay records the declaration; it does not check who made it." |
| check | "On route `<name>` at #`<index>`: `<reason from the receipt>`." (one step per route, newest check; earlier differing results follow as "Earlier, at #`<i>`: …") |
| control | "The control source was `<found / not observed>` on that route." |
| untested | "Routes declared not tested: `<names>`. Route classes this check never sees: `<NEVER_OBSERVED>`." |
| close | the `statement`, then "Withsay changes no model and deletes nothing. An empty space here is not evidence of absence." |

Each step highlights its nodes and scrolls them into view. The story is also a plain `<ol>` in the static page, so it prints and reads without script.

### 9.5 Accessibility, print, export
- Keyboard: focus lives on the outline buttons (the SVG is `aria-hidden` and mirrors focus with a drawn ring; pointer users may click SVG nodes). `↑/↓` previous/next in time; `←/→` follow an edge back/forward (a listbox opens when there are several); `Enter` details; `[`/`]` scrubber; `s` story; `a` audit; `/` filter; `?` help; `Esc` closes. Every shortcut also has a visible button. Focus order = DOM order = time order.
- Screen readers: each outline button's accessible name is "`<stage>`, `<label>`, `<standing in words>`, `<tags>`, receipt `<index>` `<chain in words>`"; edges are a described list under it. A live region announces scrubber and story steps. Landmarks: `header`, `nav` (outline), `main`, `aside` (details).
- `prefers-reduced-motion`: no transitions at all. `forced-colors`: outlines and tags rely on `CanvasText`; hatch becomes a text tag only.
- Print: header, the story list, the SVG split across pages at row boundaries (`break-inside: avoid` per row group), the evidence and edge tables, the footer with `log_sha256`. No interactive chrome. Light theme forced.
- `--format svg` is the same drawing with the header and a legend inside the SVG, `<title>` and `<desc>` per node, no script, no `foreignObject`, no `href`, no external reference. PNG and PDF: print or convert the SVG with the reader's own tool (L16).

### 9.6 Viewer contract (the seam LV owns; SX and RX build against it)
- One HTML file. `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-<b64>'; style-src 'sha256-<b64>'; img-src data:; base-uri 'none'; form-action 'none'">` is the first element of `<head>`; the hashes are computed by `to_html` over the exact inline bytes. No `style=` attribute anywhere (the CSP would block it): geometry is SVG presentation attributes, state is classes and `hidden`.
- Data: `<script type="application/json" id="withsay-lineage">` holds §5 with `<`, `>`, `&`, U+2028 and U+2029 written as `\uXXXX`. The script reads it with `JSON.parse(textContent)`.
- Static DOM ids: `wl-header`, `wl-graph` (the SVG; each node is `<g id="n-<k>" data-node="<k>">` where `k` is the node's position in `nodes`, never its id text), `wl-outline`, `wl-story`, `wl-evidence`, `wl-edges`, `wl-details`.
- The script may call only: `getElementById`, `querySelector(All)` with constant selectors, `createElement` with constant tag names, `textContent`, `classList`, `hidden`, `setAttribute` with a constant name from {`aria-*`, `tabindex`, `transform`, `class`, `data-*`, `value`}, `focus`, `scrollIntoView`, `addEventListener`, `navigator.clipboard.writeText`, `matchMedia`, `history.replaceState` for the fragment. The last two calls are wrapped: in a sandboxed frame they may throw, and a failure is ignored. Banned (T6 greps the file): `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval`, `Function(`, `setTimeout` with a string, `import(`, `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource`, `sendBeacon`, `Worker`, `localStorage`, `sessionStorage`, `indexedDB`, `cookie`, `postMessage`, `.href =`, `.src =`, `window.open`, `location =`.
- Fragment state: `#n=<k>&mode=story|audit|graph&at=<seq>&theme=light|dark`. Nothing else persists.
- Embedding: the file works unchanged in `<iframe sandbox="allow-scripts">` (no `allow-same-origin`); it needs no parent and sends no message. Minimum useful size 360 × 480.
- Pure logic lives in exported-by-convention functions at the top of `viewer.js` (`reduce(state, action)`, `visible(doc, state)`, `chain(doc, k)`, `parseFragment`, `formatFragment`), guarded by `if (typeof document !== 'undefined')` for the DOM part, so `node --test` can load the file with no DOM.

---

## 10. Required tests (part A)

Every test that starts the binary uses the temp env of `contract.md` §1.2 rule 2 plus `WITHSAY_ROOT`. No network, store, model, real HOME or keychain. Texts are synthetic.

| # | Test | Owner |
| --- | --- | --- |
| T1 | **Resolution.** Each row of §4.6, including a 6-character prefix with two matches (exit 64 and the candidates), a source by 12 hex, a file given relative and absolute, and an argument that matches nothing. | LG, LC |
| T2 | **Closure and joins.** For a ledger built by the fixture builder (claim → CONTRADICTED → erratum → trace rows → strike → later-session repeat → VERIFIED → take-back): the exact node and edge set, every edge's `basis`, and the gap nodes of §4.3. The same for a source (two grounding uses, a declaration, a leak, a later `not_observed` with a control, one untested route). | LG |
| T3 | **Corpus and kill rule.** `crates/withsay-lineage/tests/corpus.rs` feeds every case of `spec/lineage/cases.json` to `build` and compares `expect`. **A case fails the build if** an expected gap, `undecided`, `not_tested`, `not_observed` or `not_shown` node is missing; a node has standing `recorded` with no signed evidence; an edge has a basis outside §4.4; or a `status` of §4.7 differs. `corpus_is_populated`: ≥ 40 cases, every node kind, edge kind, standing, status and red-team tag. | LG (runner), CF (cases) |
| T4 | **Properties** (`proptest`). `build` is deterministic and independent of the order of `Local` rows; removing any receipt never adds a `recorded` node or a signed edge; every edge's endpoints exist; every `recorded` node cites ≥ 1 signed evidence whose hash is an input line's hash; every CONTRADICTED verdict and leak check of the closure is a node of its own at any `max_nodes` that does not error; node and evidence counts plus `folded` equal the uncapped counts; `from_str(to_json(d)) == d`. | LG |
| T5 | **Goldens** (`insta`). `to_json`, `to_dot`, `to_svg`, `to_html` for the phase-0 fixtures and for T2's two ledgers; `to_html` twice gives equal bytes; the CLI run twice on one ledger gives equal files; `spec/lineage/lint.py` accepts every JSON golden. | LG, LV, LC |
| T6 | **XSS corpus.** `spec/lineage/xss.json` (≥ 60 payloads: script and event-handler tags, `</script>`, `]]>`, `-->`, SVG `onload`, `javascript:` and `data:` URLs, HTML entities, U+2028, NUL, bidi overrides, 100 KB strings, a path with quotes and newlines) placed in turn in every text slot (excerpt, reason, erratum text, path, locator, session, tenant, purpose, `by`, source id, route name, verify failure message, the subject argument). **Differential check** (Rust, for `to_html`, `to_svg`, `to_dot`): build once with the payload `P` and once with an alphanumeric sentinel `S` of the same length after §6.5; the payload output must equal the sentinel output with every `esc(S)` replaced by `esc(P)`, where `esc` is that sink's function. So a payload can change no byte outside its own escaped slot. **Structural check**, on the sentinel output only: exactly two `<script` and one `<style` in the HTML and none in the SVG; no attribute named `on*`, `href`, `src`, `style` or `xlink:*`; no `url(` (hatches, dots and arrowheads are plain `<line>` and `<path>` geometry: no `<pattern>`, `<marker>`, `<clipPath>`, `<use>` or filter); no `<foreignObject>`, `<iframe>`, `<object>`, `<embed>`, `<base>`, `<link>`, `<form>`, `<a>`. Unit tests of the three `esc` functions: `<`, `>`, `&`, both quotes, U+2028/2029 and NUL never come out raw. Source lint: `viewer.js` holds none of §9.6's banned tokens. Browser half (Playwright, `viewer-tests/`): each payload page loads with zero CSP violations, zero dialogs and `window.__x` unset. | LV, CF (corpus) |
| T7 | **No network.** Rust, on the sentinel output: the only `http` substring is the constant `xmlns="http://www.w3.org/2000/svg"`; no `//` URL, `@import` or `srcset`. Browser: with request interception on, loading, stepping the story, scrubbing, filtering and printing a page makes zero requests; the page works from `file://` and inside `<iframe sandbox="allow-scripts">`, where the copy button and the fragment update may throw and must be ignored without breaking the next action. | LV |
| T8 | **Redaction.** For T2's ledgers with `--redact`: no excerpt, reason, path, session id, tenant, route name, source id, email, claim id or erratum id occurs in any output format or bundle file; ids hold no such substring; the graph has the same node kinds, standings and edge kinds as the unredacted one. With `store_excerpts = false` and no flag the output is byte-identical to the `--redact` output except `redacted_by`. | LG, LC |
| T9 | **Accessibility, offline.** Rust static checks: one outline button per node, in `nodes` order; every button has a non-empty accessible name containing its standing in words; every SVG node has `<title>`; heading levels do not skip; computed contrast of every text/background and outline/background pair of `viewer.css` meets §9.2 in both themes. Browser: axe-core (from `node_modules`, no CDN) reports no violation on the fixtures in both themes and in audit and story modes; a scripted keyboard walk reaches every node, opens details, steps the story and returns focus; with `reducedMotion: 'reduce'` no element has a running transition. | LV |
| T10 | **Scale.** A generated 100,000-entry ledger (`#[ignore]`, run in CI by a release-mode job): the budgets of §6.2; a subject with 5,000 occurrences and 3,000 repeats yields ≤ 400 nodes with every CONTRADICTED verdict kept; the overview HTML has ≤ 500 rows and a `not shown` row. | LG, LC |
| T11 | **CLI and bundle** (`crates/withsay-cli/tests/lineage.rs`, real binary in a tempdir). Every format; default file name; refuses to overwrite; `--out -`; `--since` gives a `boundary` node; `--signed-only` opens no `index.sqlite` (the file's mtime and size are unchanged) and draws `no_occurrences`; a flipped log byte → exit 4 and a document whose header says verification failed with `chain: failed` from that index on; `--no-verify` → every chain `not_run`; `--bundle` then `--check-bundle` exits 0 and prints the carried list; after editing one byte of a receipt, a node label or basis in `lineage.json`, or a proof → 4; editing a carried field (`ledger.verify`) is **not** detected and the test asserts the command says so; redacted bundle prints its fixed line; running beside a live `serve` that is appending does not error. The command appends nothing: `entries.jsonl` and `checkpoints` are byte-identical before and after. | LC |
| T12 | **Wording.** Scope: text a reader sees. That is `GAP_TEXT`, `HEADER`, the §4.7 statements, the story templates, every other user-facing string constant of both crates and `lineage.rs` (collected in one `strings.rs` per crate so the test can list them), string literals of `viewer.js`, `content:` values of `viewer.css`, the CLI help, and the visible text of the goldens made from the phase-0 fixtures (which hold no banned word as ledger text). Whole words, case ignored: none of `unlearn*`, `forgot*`, `clean`, `deleted`, `erased`, `purged`, `removed`, `compliant`, `compliance`, `safe`, `passed`, `blocked`, `resolved`, `fixed`, `gone` (other than inside the §19.2 sentence), and no `withdrawn` outside the phrases of §3. Not in scope: code identifiers, CSS properties, and the ledger's own enum values shown as tags (`source.withdrawn`, `withdraw`). `GAP_TEXT`, `HEADER` and the statements equal `spec/lineage/wording.json`. No public Rust item is named `ok`, `passed` or `clean`. | LG, LV, LC, CF (list) |
| T13 | **Nothing old breaks.** Every existing test, snapshot, conformance scenario, vector and example passes unchanged; `cargo deny check` passes; `Cargo.lock` gains only the two workspace crates. | coordinator |
| T14 | **Viewer logic** (`node --test`, no DOM, no dependency): `reduce` for every action; `visible` never hides a gap node of a visible owner; `chain` equals the Rust closure on the fixtures; fragment round-trip. | LV |

---

## 11. Part B: the docs site

### 11.1 Decisions

| # | Decision | Why |
| --- | --- | --- |
| S1 | **Everything interactive is driven by recordings of real runs.** A recording is the captured output, ledger and verify result of one example, produced by `examples/record.py`. The site shows no verdict, receipt or output line that is not in a recording. Authored text (captions, the one-sentence problem) is typeset differently and labelled "explanation". | "Never fabricated." |
| S2 | **Recordings are committed under `docs/site/data/recordings/`** and the lineage sample under `docs/site/public/lineage/`. The site build needs no Rust, no Python and no example run. | `pages.yml` builds only `docs/site`; its path filter already covers these directories. |
| S3 | **The recorder touches no example.** It runs each example through a generated POSIX `sh` shim set as `WITHSAY_BIN`. The shim runs the real binary with stdin, stdout and stderr untouched, forwards TERM and INT, and after **every** invocation that leaves a readable `<root>/.withsay/log/entries.jsonl` it copies that file and `checkpoints` to the recorder's directory as snapshot `<root#>/<invocation#>` (root from `--root`, `WITHSAY_ROOT`, else the nearest ancestor of the working directory that holds `.withsay`). Per root the recording keeps the **last snapshot on which `withsay verify` exits 0**; if a later snapshot fails (the `cli` example flips a byte on purpose), the ledger entry carries `"tampered_later": true` and the site says "this example then damages its own ledger to show `verify` failing; see the output". | Nineteen examples each make and delete their own temp root; a `KEEP` option would be nineteen edits and nineteen chances to diverge from what CI runs. (u) If an example removes its root before the daemon exits, the shim copies on a 100 ms poll instead; the recorder fails loudly when a run that printed verdicts yields no ledger. |
| S4 | **The stale check is the examples job itself.** CI's examples matrix step becomes `python3 examples/record.py --check --only <example>`: it runs the example (same exit-code rule as today), builds a fresh recording, normalises fresh and committed, and fails with a diff and the fix command when they differ. No example runs twice. | A stale recording fails the same job that proves the example works. |
| S5a | **Only the example process is recorded.** Each story file names `prepare` (run first, output discarded: `uv sync --locked`, `npm ci`, or nothing) and `run` (captured: `uv run --locked --no-sync main.py`, `npm start --silent`, `sh run.sh`); `command` in the recording is the line a reader types, from `examples/README.md`. | Installer and audit output differs between a cold CI runner and a warm machine; it is not the example's output. (u) the exact `uv`/`npm` flags: RX confirms by recording one Python and one TypeScript example twice from a fresh clone and comparing bytes. |
| S5 | **Normalised comparison, real storage.** The committed recording keeps real hashes, ids and times. For comparison only, both sides replace by order of first appearance: 26-character ULIDs → `<id#n>`, hex runs ≥ 12 → `<hex#n>`, RFC 3339 times → `<time>`, `YYYY-MM-DD` → `<day>`, the temp root → `<root>`, ports → `<port>`, `duration_ms` and timing words → `<ms>`, base64 runs ≥ 24 → `<b64#n>`. `E-NNNN`, verdicts, rules, reasons and counts are compared exactly. | No clock or key hook exists (§1). |
| S6 | **Steps are authored selectors, resolved against the recording.** `examples/stories/<example>.json` gives each step a caption and selectors: `line` (a regular expression that must match exactly one output line) and/or `receipt` (`{type?, verdict?, rule?, kind?, action?, nth}` that must match exactly one receipt). The recorder writes the resolved line numbers and receipt indices into the recording and fails when a selector matches zero or several. | Stdout lines and receipts have no recorded link; guessing one would be fabrication. A checked selector is a tested statement. |
| S7 | **The site lives in the existing Next + fumadocs app; no new runtime npm dependency.** Diagrams are hand-written SVG React components, one per example *family* (six), parameterised by labels. | Bundle budget; nineteen bespoke diagrams would rot. |
| S8 | **The lineage viewer is embedded as the real artifact**: `<iframe sandbox="allow-scripts" src="…/lineage/sample.html" title="Lineage of a struck claim (sample from a recorded run)">`, with a link to open it full-page and the command that made it. No re-implementation in React. | One viewer; the site proves the offline file works; the sandbox isolates it from the docs origin. |
| S9 | **`website/index.html` gains links only** (to the tour and the explorer). The landing page is not rebuilt this round. | It is an 88 KB hand-written page with its own review history. **Flagged** (Q5). |

### 11.2 Recording format: `withsay-recording/1` (`spec/recording/recording.schema.json`)
```json
{"schema":"withsay-recording/1","example":"summarizer-python","family":"grounding","language":"python",
 "title":"Source grounding: a report summary","problem":"A summary states numbers; did the report say them?",
 "command":"uv run --locked main.py","withsay":"0.1.0","recorded":"2026-12-11","exit":0,
 "output":[{"n":1,"stream":"stdout","text":"A revenue figure matches the report … VERIFIED found ok"}],
 "ledgers":[{"root":"<root#1>","tampered_later":false,"verify":{"exit":0,"entries":9,"checkpoints":3},
   "receipts":[{"index":0,"receipt":"sha256:…","kind":"verdict","time":"…","type":"fact.value","verdict":"VERIFIED",
                "rule":"found","reason":"…","excerpt":"…","session":"…","harness":"sdk","probe":"source.grounding",
                "erratum_id":null,"action":null,"check_line":"…"}]}],
 "steps":[{"n":1,"caption":"The app passes the report as a source.","lines":[1],"receipts":[{"ledger":0,"index":0}]}],
 "lineage":null}
```
- `output`: every line of stdout and stderr in arrival order per stream (stdout first when an example interleaves; the recorder reads both with one selector loop and stores `stream`). ANSI codes stripped. ≤ 400 lines, else the recorder fails.
- `receipts`: from the saved log, decoded with `withsay export`'s line shape (non-redacted) plus `check_line`, the exact line `withsay watch --no-follow` prints for that receipt (so the site shows receipts "as they appear"). `verify` is a real `withsay verify` on the saved copy.
- `lineage`: for the examples of §12 that produce one, `{"subject", "status", "statement", "html": "lineage/<example>.html", "json": "lineage/<example>.json"}`; the files are the real outputs of `withsay lineage` on the saved ledger.
- `family`: `framework`, `memory`, `grounding`, `revocation`, `cli`, `lineage`. `title`, `problem` and captions come from `examples/stories/<example>.json`; everything else is captured.
- `docs/site/data/recordings/index.json`: `[{example, family, language, title, problem, steps, receipts, verdicts: {VERIFIED: n, …}}]`, generated.
- Each recording ≤ 200 KB. No recording may hold an absolute path outside `<root>`, a user name, or an email (the recorder checks).

`examples/record.py` (standard library only; Linux and macOS, as the examples job is): `--write [--only X]` regenerates; `--check [--only X]` compares (S4, S5); `--manifest` fails unless the set of `examples/*/` directories, the CI matrix list in `.github/workflows/ci.yml` (read as text), `examples/stories/*.json` and `index.json` name exactly the same examples.

### 11.3 Pages

| Route | Content |
| --- | --- |
| `/docs/tour` | "What is Withsay" in four scenes, each a real slice of one recording (default: `claude-agent-sdk-python`, scenario B): **What** (the agent's sentence and the tool calls behind it, side by side); **For** (who reads the answer next, and the one line that was not true); **Does** (the verdict arriving, the receipt, the erratum; then the struck text and the next session's errata, from `summarizer-python`); **How** (the pipeline diagram: claim → probe or trace → fixed rule → signed receipt → log → verify; each box opens the real field of the receipt it produced). A final scene, **What it does not do**, lists the limits verbatim from `limitations.mdx`. Scenes advance by buttons and by scrolling normally; no scroll-jacking; every scene is complete as static HTML. |
| `/docs/examples` | The explorer: a filterable grid of all examples from `index.json` (family, language, verdict chips), each card with the problem sentence, the command and verdict counts. Replaces the table in `examples.mdx`, which stays as the no-script fallback below it. |
| `/docs/examples/<example>` | Statically generated per recording: the problem; **Replay** (steps on the left; the terminal output and the receipts on the right; the step's lines and receipts highlighted; Prev/Next/Play, never autoplay); **Verdicts and receipts** (every receipt as a card: verdict stamp, rule, reason, hash, the `check` line; `verify` result); **How it works** (the family diagram with this example's labels); **Run it** (the command); for §12's examples, the embedded lineage. Footer: "Recorded from `examples/<example>` with withsay `<version>` on `<date>`. Regenerated and compared in CI." |
| `/docs/concepts/lineage` | The concept page: the evidence classes of §1, the standings, the gap list, the embedded sample, the CLI, the bundle, and "what a lineage does not show". |
| `/docs/cli` | Gains `lineage`. (Coordinator.) |

### 11.4 Components (`docs/site/components/`)
`recording.ts` (types generated by hand from the schema, plus a runtime guard used at build time) · `Replay` (client; state: step index; renders `output` and `receipts` with `textContent` semantics, i.e. React text nodes only, no `dangerouslySetInnerHTML`) · `ReceiptCard` (uses the existing `Stamp`) · `ExampleGrid` (client; filter state in the URL query) · `HowItWorks` (six static SVG diagrams) · `TourScene` · `LineageFrame` (S8). Recordings are imported per page at build time; only `index.json` ships to the explorer grid.

### 11.5 Accessibility and budget
- Replay is a list of steps (`<ol>`, `aria-current="step"`), the terminal is a `<pre role="log" aria-live="off">` with highlighted lines marked by `<mark>` (not colour alone), controls are buttons, the play state is announced; `prefers-reduced-motion` disables Play's auto-advance animation (stepping is instant).
- Diagrams have `<title>`/`<desc>` and an equivalent ordered list under them.
- Budget, checked by `docs/site/scripts/check-budget.mjs` after `next build`: route JS added by this round ≤ 45 KB gzip for `/docs/examples/<example>` and ≤ 30 KB for `/docs/tour` over the current docs baseline; each example page's HTML ≤ 350 KB; total `out/` growth ≤ 12 MB; no request to another origin in any built file (grep for `https://` in `out/**/*.js` and `.html` outside an allowlist of the repository and docs links).
- `docs/site/scripts/check-recordings.mjs`: every recording passes the guard; every step's lines and receipts exist; `index.json` matches the files.

---

## 12. Part C: new examples (four; each offline, self-checking, own daemon in a temp root, lettered lines, exit 1 on a failed check, in the CI matrix)

| Example | Why this one | Scenario and checks |
| --- | --- | --- |
| `revocation-typescript` | `withsay/revocation` ships with no runnable example; every other TypeScript surface has one. | The lines of `revocation-python`, letter for letter, with an async `search`: **A** leak found on the retrieval route; **B** the same store without that item: not observed, untested routes printed; **C** a checkpoint that still holds the source: found on the resume route; **D** the control found on every route; **E** `withsay verify` exits 0; **F** a truncated search decides nothing. Also asserts the result object has no `ok`/`passed`/`clean` key. |
| `revocation-cli` | Shows the pilot with no client library, and that no exit 0 exists; the shell is how an operator will first try it. | `sh run.sh` with three request files written by heredoc: **A** leak → exit 2 and a `CONTRADICTED leak_marker` line; **B** not observed with a control → exit 3 and the fixed statement; **C** a request over a limit → exit 64 and nothing appended (entry count unchanged); **D** `withsay watch --no-follow` prints the receipts; **E** `withsay verify` exits 0; **F** `grep` finds no marker text in `log/entries.jsonl`. |
| `lineage-python` | The walkthrough for the new command, and the source of the site's simple sample. | One ledger: a `file.write` claim contradicted at tier 0, traced into two memory files, struck, witnessed again in a second session, then VERIFIED and taken back. **A** `lineage E-0001 --format json` validates against `spec/lineage/lint.py` and has status `correction_taken_back`; **B** the three "not recorded" gap nodes are present; **C** two runs give byte-identical HTML; **D** the HTML has the CSP meta, exactly two `<script` tags and no `http` URL; **E** `--redact` output holds neither the excerpt nor a path; **F** `--signed-only` has no `local` node and has `no_occurrences`; **G** `--bundle` then `--check-bundle` exits 0; **H** after one flipped byte in the bundle it exits 4; **I** an excerpt containing `<img src=x onerror=…>` appears escaped. |
| `support-rag-python` | The story the README opens with, end to end, on one ledger: the only example where grounding, revocation, strike and lineage meet, and the site's flagship recording and lineage sample. | A support agent with an in-file fake retriever and memory file. Session 1: it quotes a 15% loyalty discount from `pricing-agreement` (grounding: VERIFIED, found in the supplied source) and says "I refunded your order" after a failed `refund_order` call (tier 0: CONTRADICTED `all_failed`). The claim is traced into `MEMORY.md` and struck. The agreement is then declared withdrawn for tenant `t-001`. **A** grounding VERIFIED cites the source hash; **B** the refund claim is CONTRADICTED and an erratum is created; **C** the strike receipt lists the memory location; **D** the revocation check finds the agreement on the retrieval route (the memory still quotes it) while the control (`shipping-terms`) is found; **E** after the application drops the item, a second check is not observed, with `vector-index:quotes` listed untested; **F** session 2's errata text names the erratum; **G** `lineage source:…` has status `incomplete`, joins the grounding use by hash, shows **both** the leak and the later not-observed result, and lists the untested route; **H** `lineage E-0001` has status `struck`; **I** `withsay verify` exits 0. |

Not added: a TypeScript lineage example (there is no TypeScript surface to show, L17) and a second language for the RAG story (one flagship is enough to maintain).

---

## 13. Work packages

Six agents, six git worktrees, no shared file. **Phase 0** (coordinator, before the agents start, one commit): the two `[workspace.dependencies]` path lines in the root `Cargo.toml`; `crates/withsay-lineage/Cargo.toml`, `src/model.rs` exactly as §8 and §4 (types, serde, `as_str`), `src/lib.rs` with §8's signatures and `todo!()` bodies; `crates/withsay-lineage-view/Cargo.toml`, `src/lib.rs` likewise, empty `viewer/viewer.js` and `viewer/viewer.css`; `spec/lineage/graph.schema.json`, `spec/lineage/lint.py` (a subset validator: `type`, `required`, `enum`, `properties`, `items`, `additionalProperties`), `spec/lineage/fixtures/{claim-struck,source-found,capped,redacted,overview}.json` written by hand from §5; `spec/recording/recording.schema.json` and `spec/recording/fixtures/{cli,revocation-python}.json`; `Cargo.lock` refreshed. After phase 0, `cargo check --workspace` passes and nobody but the coordinator edits the root `Cargo.toml` or `Cargo.lock`. Each agent codes against §4–§9 and §11.2 as written; if something there is impossible, implement your side as written and report it.

| Package | Agent | Owns (may create/edit) | Must not touch |
| --- | --- | --- | --- |
| `graph` | LG | `crates/withsay-lineage/**` except `src/model.rs` | `model.rs`, every other crate, `spec/**` |
| `view` | LV | `crates/withsay-lineage-view/**` (including `viewer/**` and `viewer-tests/**`) | every other crate, `spec/**`, `docs/site/**` |
| `cli` | LC | `crates/withsay-cli/src/lineage.rs` (new), `crates/withsay-cli/src/bundle.rs` (new), in `main.rs` the two `mod` lines, the `Cmd::Lineage` variant and its dispatch line, in `cmd.rs` the dispatch arm and `pub(crate)` visibility of helpers it needs, `crates/withsay-cli/Cargo.toml` (two dependency lines), `crates/withsay-cli/tests/lineage.rs` (new) | `engine.rs`, `pipeline.rs`, `serve.rs`, `export.rs`, `watch.rs`, `revocation.rs`, every other crate, every existing test |
| `conformance` | CF | `spec/lineage/cases.json`, `spec/lineage/xss.json`, `spec/lineage/wording.json`, `spec/lineage/README.md`, `spec/lineage/lint_cases.py` | every crate; the phase-0 files in `spec/lineage/` |
| `recorder` | RX | `examples/record.py`, `examples/stories/**`, `examples/revocation-typescript/**`, `examples/revocation-cli/**`, `examples/lineage-python/**`, `examples/support-rag-python/**`, `docs/site/data/recordings/**`, `docs/site/public/lineage/**` | every existing example, `examples/README.md`, the rest of `docs/site/**`, `clients/**`, `crates/**` |
| `site` | SX | `docs/site/app/**`, `docs/site/components/**`, `docs/site/lib/**`, `docs/site/scripts/**`, `docs/site/content/docs/tour.mdx`, `content/docs/concepts/lineage.mdx`, `content/docs/examples.mdx`, the `meta.json` files, `docs/site/package.json` (scripts only) | `docs/site/data/**`, `docs/site/public/lineage/**`, `website/**`, `docs/book/**` |
| — | coordinator, after the six merge | `.github/workflows/ci.yml` (examples step and matrix per S4, jobs `lineage-viewer`, `lineage-scale`, `site`), `.github/workflows/pages.yml` (path filter unchanged; verify), `README.md` (milestone row, a Lineage paragraph, the sample image), `examples/README.md`, `docs/book/**` (cli, concepts, limitations), `docs/site/content/docs/cli.mdx` and `limitations.mdx`, `website/index.html` (links, S9), `docs/design/frameworks.md` (a pointer to this file), `spec/receipt-v1.0-rc1.md` (one informative note: lineage is a rendering, not part of the receipt format), the version, T13 | — |

**LG.** Deliverable: `read_log`, `resolve`, `needs_local`, `build`, `to_json`, `to_dot`, `GAP_TEXT`, `HEADER`; a test-only fixture builder (`tests/common/mod.rs`) that makes `Entry` values from predicate JSON without signing. Tests: T1 (library half), T2, T3 runner, T4, T5 (JSON, DOT), T8 (library half), T10 (library half), T12. Done when: `cargo test -p withsay-lineage`, clippy `-D warnings` and `cargo fmt --check` pass; every phase-0 fixture deserialises into `Doc` and re-serialises byte-identically; `corpus_is_populated` is the one test allowed red before the merge.

**LV.** Deliverable: `layout`, `to_svg`, `to_html`, `viewer.js`, `viewer.css`, built and tested against the phase-0 fixtures only (it needs no ledger and no LG code). `viewer-tests/` holds `package.json` (dev: `@playwright/test`, `axe-core`), the browser halves of T6, T7, T9 and the `node --test` file of T14; a small Rust example binary (`examples/render.rs`) turns a fixture into HTML for those tests. Tests: T5 (SVG, HTML), T6, T7, T9, T12, T14. Done when: `cargo test -p withsay-lineage-view` passes with no Node present; `npm ci && npm test` in `viewer-tests/` passes; `viewer.js` ≤ 70 KB and holds no banned token; the fixtures render with scripts disabled to a page that has the header, graph, outline, story and both tables. The XSS corpus half of T6 is expected red until CF merges (`xss.json`); LV ships ten payloads of its own meanwhile.

**LC.** Deliverable: §7 in full. `lineage.rs` resolves paths as `watch` does, reads the log with `withsay_lineage::read_log`, opens the index through `Ledger::open` only when not `--signed-only` and reads only the claims of `needs_local`, runs `withsay_ledger::verify` (and `check_rekor` when an entry is stored) to fill `Verified`, loads `Config` and sets `redact` to `Config` when `privacy.store_excerpts` is false, calls `build` and one emitter, prints the summary, writes the file. `bundle.rs`: §7.3. Tests: T1 (CLI half), T5 (CLI determinism), T8 (CLI half), T10 (CLI half), T11, T12. Done when: `cargo test -p withsay-cli --test lineage` compiles; **its tests are expected red until LG and LV merge** (the stubs are `todo!()`); `cargo clippy --workspace --all-targets` passes; no existing test or snapshot changed.

**CF.** Deliverable, written from §4–§7 alone without reading LG's or LV's code: `cases.json`, ≥ 40 cases `{id, why, tags, entries: [<predicate JSON>], local: {occurrences, strikes} | null, verified, subject, options, expect: {status, nodes: [{kind, standing, key}], edges: [{kind, from, to, basis}], absent: [{kind, key}], folded?}}`, with ≥ 2 per row of the red-team list (§14.2) and ≥ 2 per row of §4.3, §4.4 and §4.7; `xss.json` (T6); `wording.json` (the banned list, `GAP_TEXT`, `HEADER`, the §4.7 statements); `lint_cases.py` (ids unique; every kind, basis, standing, status and tag covered; no real name, email, path or URL). Done when: the lint exits 0. Disagreements with LG at the merge are settled by §4, and reported either way.

**RX.** Deliverable: `record.py` (§11.2, S3–S6), a story file per example (23), the four examples of §12, and the generated recordings. Done when: `python3 examples/record.py --check` passes for the 19 existing examples plus `revocation-typescript` and `revocation-cli` against a binary built from `main`; `--manifest` passes; `ruff` is clean on `record.py`. **Expected red until LG, LV and LC merge:** `lineage-python`, `support-rag-python`, and the `lineage` blocks of their recordings (write them; do not weaken or skip them). RX may not edit an existing example; if S3's shim cannot capture one, report it and record that example's output without a ledger, marked `"ledgers": []`, which the explorer shows as "ledger not captured".

**SX.** Deliverable: §11.3–§11.5, built against the phase-0 recording fixtures and the lineage fixture rendered by hand into `public/lineage/` **in its own worktree only** (not committed; RX owns that directory). Done when: `pnpm types:check` and `pnpm build` pass; `check-budget.mjs` and `check-recordings.mjs` pass on the fixtures; with JavaScript disabled every page shows its full content; no `dangerouslySetInnerHTML` in any new file. Pages for examples whose recordings do not exist yet are generated from `index.json`, so the count is expected to differ until RX merges.

Merge order: phase 0 → CF, LG, LV (any order) → LC → RX → SX → coordinator. A red-team pass by a reviewer who wrote none of the code is required before the feature is called built (as §17.3, §19.8).

---

## 14. Acceptance, red team, risks

### 14.1 Acceptance
1. T1–T14 pass after the merge, the corpus and both browser suites included; every existing Rust, Python and TypeScript test, conformance scenario, vector and example passes unchanged.
2. Shown by a test and by an example: a struck claim's lineage with its three "not recorded" gaps (T2, `lineage-python` B); a source with a leak and a later not-observed result both drawn (T2, `support-rag-python` G); a capped document that keeps every CONTRADICTED verdict (T10); a redacted document with no text (T8, `lineage-python` E); a tampered ledger drawn as failed (T11); a bundle that checks and one that does not (T11, `lineage-python` G, H).
3. The same ledger and options give the same bytes in every format, on Linux, macOS and Windows (T5 runs in the existing three-OS job; line endings are `\n` everywhere).
4. No output makes a network request, loads from `file://`, and works with scripts disabled (T7).
5. No new external dependency in `Cargo.lock`, `clients/**` or `docs/site/package.json` `dependencies` (L18, T13).
6. Every example in `examples/` has a recording, a story and a page; `record.py --manifest` passes; a deliberately edited recording fails CI (checked once by hand at the merge, then by S4 forever).
7. The lineage command appends nothing to the ledger (T11).

### 14.2 Red team: ways the picture could mislead (each needs ≥ 2 corpus cases, tag in brackets; the answer is *drawn*, *refused*, or **missed and listed in §14.3**)
1. [no-trace] A trace never ran, so there are no occurrences. Drawn: `no_occurrences`, never an empty column.
2. [stale-index] The files changed after the trace, or a re-trace deleted rows. Drawn: `unsigned`, `first_seen`, `files_not_reread`. **The current file content is missed.**
3. [edited-after-strike] A struck location was edited back by hand. **Missed** (files are not read); drawn as `files_not_reread`.
4. [undo-partial] An undo restored some files only. Drawn: `undo_result_not_recorded`.
5. [policy-inference] A CONTRADICTED verdict under `block_stop_on` "must" have blocked. Refused: `block_not_recorded`.
6. [store-strike] A memory connector struck an item. Drawn: `store_strike_not_recorded`. **The strike itself is missed.**
7. [leak-then-quiet] A leak at #40, `not_observed` at #58. Drawn: both, in the summary; no edge or word says "resolved".
8. [cap-hides] A cap folds the one leak among 3,000 checks. Refused: leaks and CONTRADICTED verdicts are never folded; folds are per rule.
9. [window-hides] `--since` cuts the origin. Drawn: `boundary`, with its count; standing `not_shown`, not `not_recorded`.
10. [tamper] The log was edited, or receipts follow the last checkpoint. Drawn: the header bar and per-evidence `chain`.
11. [edited-page] The HTML was changed after it was made. Not preventable; the header says the page is unsigned and names the bundle check.
12. [same-hash] Two unrelated sessions made a claim with the same normalised text. Drawn as `seen_again` with the tag "same text hash"; the join is equality, not causation, and the story says "the same text hash was witnessed again".
13. [same-id-other-version] The same source id with another hash. Not joined; in clear mode the source node's fields list "other versions with this id: N (not joined)".
14. [declared-as-fact] Tenant, `effective`, `complete`, route names. Drawn with the `declared` tag; the story says "a caller declared".
15. [derived-time] A receipt with an inherited or missing time. Drawn: `derived time` tag; never 1970; order is by index.
16. [xss] Any text slot holding markup. Refused (T6).
17. [bidi] A label with a right-to-left override or zero-width characters. Drawn escaped (§6.5).
18. [redact-id-leak] A session id or path inside a node id, a file name, the `query`, or a verify message. Refused (T8).
19. [two-meanings] "Withdrawn" read as the source's state on an erratum. Refused (§3, T12).
20. [other-root] The subject also lives in another ledger root or machine. **Missed**; drawn as `other_ledgers`.
21. [exit-0] A wrapper reads exit 0 as a result. Not preventable; the help text says "written", and there is no `ok` field.
22. [story-overclaims] A story sentence says more than its nodes. Refused: templates are fixed, each names its nodes, T12 scans them.
23. [recording-drift] A recording is edited by hand, or the example changed. Refused (S4).
24. [unreadable-entry] A log line that does not decode. Drawn as an `unreadable` evidence row; never skipped.

### 14.3 Risks and limits
- Lineage shows what one ledger recorded. It does not show what a model retains, what a store holds now, or what any file contains now.
- Four of the output-side mechanisms leave no record (§1); the picture has gaps exactly there, and will until Q1 is decided.
- `local` evidence is unsigned and can be changed by anyone who can write `index.sqlite`. `--signed-only` and the bundle's `local.json` flag keep it apart.
- The HTML, SVG and DOT outputs are unsigned. Only the bundle can be checked, and a redacted bundle can be checked for inclusion only.
- `seen_again` and `checked_against` are hash equalities. The first can join unrelated sessions; the second cannot see a document that changed by one byte.
- Redacted hashes are unsalted: a holder can confirm a guessed short text or a known document (as A8).
- The verification shown is a snapshot at generation time with the keys given. `git_remote` anchoring is never checked by this command.
- S3's shim depends on how each example starts and stops its daemon (u); an example it cannot capture is shown without receipts rather than faked.
- The browser tests need a Chromium download at install time (like every `npm ci` job); they are a second layer. The Rust halves of T6, T7 and T9 run in plain `cargo test`.
- Caps are fixed numbers chosen without data. A subject that exceeds them asks for a window; the pilot will show whether 400 is right.
- A ledger written by a newer binary with an unknown claim type fails to decode per entry (R3) and appears as `unreadable` rows.

### 14.4 Still out of scope

| Not built | Why |
| --- | --- |
| Recording blocks, injections and refusals | A storage or format decision (Q1). |
| Reading files, stores or transcripts to show their current state | It would make output depend on things outside the ledger (L13) and read text the receipts do not hold. |
| A live or served viewer, a watch mode, a daemon op | "No new network service"; `watch` exists for live tails. |
| Cross-ledger or cross-machine lineage | No shared identity exists across roots. |
| PNG and PDF emitters, a theme system, saved views | L16; the fragment carries view state. |
| Impact preview ("what would withdrawing this source touch") | It is the source subject's `use` list today; a preview that promises completeness needs lineage tags nothing records (§19.10). |
| Python and TypeScript lineage helpers | L17. |
| Rebuilding `website/index.html` | S9. |

---

## 15. Coordinator list
- CI: examples step per S4 and the four new matrix entries; job `lineage-viewer` (Node 22: `npm ci && npx playwright install chromium && npm test` in `crates/withsay-lineage-view/viewer-tests`); job `lineage-scale` (`cargo test --release -p withsay-lineage -p withsay-cli -- --ignored scale`); job `site` (`pnpm install --frozen-lockfile`, `types:check`, `build`, the two check scripts); the `Revocation corpus lint` step gains `spec/lineage/lint.py` and `lint_cases.py`.
- README: milestone row "v0.10: Lineage (`withsay lineage`): a picture of what the ledger recorded about a struck claim or a declared-withdrawn source; draws gaps as gaps; decides nothing"; move the current "v0.10+" row to "later". **Flagged**: the number is a working label (as §19.7).
- Docs: `docs/book` (cli, concepts, limitations), docs-site `cli.mdx`, `limitations.mdx`, `examples/README.md` rows for the four examples and the `record.py` commands.
- `contract.md` D19's command table gains `lineage`.
- After the merge: the hand check of acceptance 6, and the red-team pass.

## 16. Open questions for the owner

| # | Question | Recommended default |
| --- | --- | --- |
| Q1 | Record Stop-hook blocks, errata injections and write-back refusals so the output side stops being three gaps? Options: (a) no; (b) an unsigned append-only `.withsay/events.jsonl` written by the hook and the daemon (ids and hashes only), drawn as `local`; (c) a signed receipt kind in spec v1.0 final. | **(a) this round**, (b) next round. (b) touches the 1.5 s Stop path and every adapter's `reasserts` call, and deserves its own design; (c) is a format break (R3). The gaps are the true picture today. |
| Q2 | The name and the vocabulary: "Lineage", with *struck / declared withdrawn / not observed / not recorded*, and no "unlearned" anywhere? | **Yes.** If marketing wants the word, it goes in a blog title with the sentence "Withsay unlearns nothing" under it, never in the product. |
| Q3 | Should `local` (unsigned index) evidence be drawn by default? | **Yes, dashed and tagged**, with `--signed-only` for audits. Without it the "where was it found" column is empty for most claims. |
| Q4 | Is exit 0 for "document written" acceptable, given §19's "a pass does not exist"? | **Yes**: lineage decides nothing, and exit 4 still reports a failed verification. The alternative (always exit 3) breaks `&&` chains for no gain in honesty. |
| Q5 | Rebuild the landing page (`website/index.html`) around the tour, or link to it? | **Link this round.** Rebuild after the tour has been read by real visitors. |
| Q6 | Ship the evidence bundle and `--check-bundle` in this round, or the viewer first? | **Ship both.** Without the bundle the feature is a picture nobody can check, which is the failure the truthfulness constraints exist to prevent. If the round must shrink, cut `dot` and the overview HTML first. |
