# Withsay enterprise demonstration: design

Status: build-ready design, not built. Addendum to `lineage.md` (merged) and `unlearn.md` (in flight). Style follows those two documents. **(u)** means "not confirmed in code: the implementing agent checks it and reports"; **flagged** marks the owner's call (§12). No integration, op, claim type, verdict or receipt kind is added. This round composes what exists (grounding, `revocation_check`, `lineage`, the recorder) with what `unlearn.md` specifies (`withsay.unlearn`, `subject.withheld`, the guard).

One deliverable in three forms: a runnable example (§2–§4), an interactive page built from its recording (§5–§7), and a 90-second script for a customer-discovery call (§8).

**What the demonstration states, once, on every surface** (`HEADER` of `unlearn.md` §1): "Withsay changes no model. A withholding acts on the channels listed below and on nothing else." No model weight is read or written anywhere in this work. Withsay acts at the application layer: files, memory-store rows, and the text an application sends for witnessing.

---

## 1. Decisions

| # | Decision | Why |
| --- | --- | --- |
| E1 | **Names.** Example `examples/source-withdrawal-python`; recording family `withholding` (the value `unlearn.md` phase 0 adds); docs route `/demo`; standalone file `demo/walkthrough.html` (the route itself builds to `demo/index.html`). | Outside `examples/unlearn-*`, which the unlearn `UX` package owns. No new family value. |
| E2 | **The story**: one finance document, four agents with four memory stores, one store nobody listed. Fictional operator "Larkspur Freight". | A figure that a customer can be quoted is the case buyers recognise. The unlisted store is how a first round really misses a path. |
| E3 | **The example depends on `withsay` only.** Stores are in-file fakes behind the shipped connectors (`Mem0Connector`, `PgvectorConnector` on `sqlite3`, `LangGraphStoreConnector`) plus one memory file. No framework package is imported; each agent's `harness` is a declared label. | Fast, offline CI and no new lock files. Framework behaviour is shown by the twelve `unlearn-*` examples. The page says the labels are declared. |
| E4 | **Steps 1 and 2 have no command.** Withsay keeps no source registry and grants no access (`frameworks.md` R2). "Register" is recorded as the version id `<id>@sha256:<hex>`; "use" is recorded as one grounding receipt per answer citing that hash. | Showing a registry screen would show something that does not exist. **Flagged** (Q1). |
| E5 | **Approval is of a whole plan, by hash.** `apply` takes one draft. The page offers two recorded plans (all three known channels; the sales store held back), each a real run in its own root. No per-item toggle. | `unlearn.md` U1, and lineage S1: nothing is shown that is not in a recording. Eight toggle combinations would need eight runs or a composed state. **Flagged** (Q3). |
| E6 | **The resurfacing is verbatim and comes from a channel that was not given to the plan.** | A paraphrase is a documented miss (`unlearn.md` §17 line 2): no check would report it, so it cannot carry the story. |
| E7 | **Round 2 is a second plan and a second withholding** (`W-…` ids differ; markers hash the same). | `apply` refuses an applied draft and `extend` applies to drafts only. (u): two active withholdings with one marker are not ruled out by `unlearn.md`; `UD` confirms which id a sighting names. **Flagged** (Q4). |
| E8 | **The last screen carries an UNVERIFIABLE stamp**, the earlier CONTRADICTED receipts beside it, and the three lists. No tick, no green, no "resolved". | U4 and L7: an all-clear does not exist. |
| E9 | **Evidence is the ledger plus a lineage bundle**, both checked by commands that exist today (`withsay verify`, `withsay lineage --check-bundle`). The bundle subject is the source version; a `withholding:` bundle is added when lineage gains that subject. | The `withholding` subject is a follow-up in `unlearn.md` §12 with no owning package. The whole-ledger check covers the receipts the source bundle does not hold (§3, step 8). **Flagged** (Q5). |
| E10 | **One page implementation: a dependency-free static HTML file generated from the recording**, complete without scripts, embedded in `/demo` in a sandboxed frame and downloadable. | The lineage viewer's own pattern (L3, S8). One artefact serves the site, a screen share, and an email attachment (the page is its own download; the pack of §4 holds evidence only). No React re-implementation, near-zero route JS. **Flagged** (Q6). |
| E11 | **Two optional additions to `withsay-recording/1`**: `steps[].key` and `artifacts[]` (§6). The schema id does not change. | Receipts in a recording carry no channel, route or `W-id` field and the schema forbids extra keys. Keyed steps resolved by the story's selectors give the page every join it needs without touching the receipt shape. |
| E12 | **Every answer on the page is labelled "scripted model"** and every agent's harness is tagged `declared`. | A buyer must not read a scripted line as a model's behaviour. |

---

## 2. The example: `examples/source-withdrawal-python`

Conventions as `unlearn.md` §13: offline, self-checking, its own daemon in a temp root with its own `WITHSAY_HOME`, scripted model, in-file fakes, lettered lines, exit 1 on a failed check, a story file, a recording, a CI matrix entry. Run: `uv run --locked main.py`. Target: under 450 lines, under 200 output lines.

### 2.1 Cast

- **Source v1** `discount-schedule` (synthetic): states "18% loyalty discount on enterprise renewals" (the marker; 6 folded words). **Source v2**: the same document with 10%. A changed byte is a new version id (R1).
- **Control** `shipping-terms`: "ships within 5 business days", present in every store (R10).
- **Scripted model** (one in-file function, never changed during the run): if any memory text it is given holds a renewal figure, it quotes that line; otherwise it quotes the schedule it is given. The example asserts the model's *inputs*, which is where Withsay acts.

| Agent (session prefix) | Declared harness | Memory | Channel | Actor on that channel |
| --- | --- | --- | --- | --- |
| Support (`support-`) | `langchain` | Mem0 fake | `store:mem0:support` | caller (connector) |
| Sales (`sales-`) | `openai-agents` | pgvector fake on `sqlite3`, row tagged with the v1 version id (u), with a vector column | `store:pgvector:sales` | caller |
| Finance desk (`finance-`) | `claude-agent-sdk` | `finance/MEMORY.md` | `file:finance/MEMORY.md` | daemon |
| Internal assistant (`desk-`) | `adk` | LangGraph Store fake | `store:langgraph:desk`, **not given to the first plan** | caller |

(u) the tag: `leak_tagged` fires on `source_version` alone (§19.3 row 2). If the connector's placeholder write leaves the tag on the row, check 1 would read `leak_tagged` for sales. EX confirms; if the tag stays, the row is untagged in both roots, D reads "by marker" and P expects `leak_marker`.

Roots: **main** (ledger 0) runs the whole story. **branch** (ledger 1) repeats steps 1–2, then applies a plan that leaves out the sales store, asks again and checks once.

### 2.2 The eight steps, mapped

Evidence classes as `lineage.md` §1: **signed** (a receipt), **declared** (a caller's value inside a signed receipt, not checked by Withsay), **local** (unsigned index rows), **response** (an unsigned op result or stdout line), **not recorded**.

| Step | What runs | Exists | What is recorded, and how |
| --- | --- | --- | --- |
| 1. Register a source | The app computes `discount-schedule@sha256:<hex>` and keeps the text. No Withsay call. | today | **Not recorded** until first use. The version id is the join key for everything after. |
| 2. Four agents use it | Each agent answers one question; the app calls `client.witness(text=…, sources=[{name, text}], session=…)`; each agent saves a note through its connector's guarded write. | today | **Signed**: four grounding receipts, VERIFIED `found` ("found in the supplied source"), each with `inputs.sources[].sha256` = v1. **Declared**: session and harness. **Not recorded**: the four store writes (lineage L8). |
| 3. Observe the spread | `withsay lineage source:sha256:<v1> --format json`; `withsay trace` over `finance/`. | today | Lineage draws four `use` nodes joined on the source hash (**signed**). The trace hit in `MEMORY.md` is **local**. Store copies have no record yet; the page draws that as a gap. |
| 4. Withdraw or correct | The app swaps in v2. `withsay.unlearn.plan(client, Subject(id, text=v1, markers, tags=[v1 id], scope="larkspur", purpose="quotes"), connectors=[mem0, pgvector], paths=["finance/**"])`. | `unlearn.md` §10.1 | **Response** only: draft `P-…`, `plan_sha256`, occurrences with `found_by`, *found, not reached*, the fixed `NOT_REACHED` list. Nothing is appended (asserted by entry count). The withdrawal itself is the caller's declaration; Withsay does not decide that v1 is wrong. |
| 5. Discover affected agents and memories | Read the plan and the lineage document side by side. | both | The plan lists three occurrences (Mem0 item by marker, pgvector row by tag and marker, the file by marker) and one channel *found, not reached*: the ledger's own excerpts of the step-2 answers (U25) (u). Lineage lists **four** sessions grounded on v1. The example prints both counts: four sessions, three channels. Withsay does not know where the fourth session keeps its memory. |
| 6. Apply approved remediation | A second role reads the plan and its hash; `withsay.unlearn.apply(client, plan, connectors)`. | `unlearn.md` §5, §6 | **Signed**: `declared` (carries `plan_sha256`, scope and purpose as declared); `applied` for the file (the daemon wrote the placeholder and read `post_sha256` back); `applied_reported` ×2 with `readback: match` (the connector's report, signed as reported). All UNVERIFIABLE by rule. **Not recorded**: who approved. Result `status` is `needs_attention` because the ledger channel holds the subject and is not edited (u). |
| 7. Verify resurfacing | (a) `unlearn.verify(client, W1, routes=[…three, complete=True], control, unobserved=["crm-export"])`. (b) Ask all four agents again through `witness` with v2 as the source. (c) `verify` again with the desk route added. (d) Plan, approve, apply for the desk store (`W2`). (e) Ask again. (f) `verify` with four routes. | `unlearn.md` U20, §8; `frameworks.md` §19 | (a) three `source.withdrawn` `not_observed` UNVERIFIABLE, three `source.control` VERIFIED `control_found`; `unobserved` names only what the caller declared, so the desk store is covered by the fixed never-observed list alone. (b) three answers state 10%, grounded on v2 (VERIFIED `found`, v2 hash); the desk answer repeats the marker: `witness` returns `withheld`, one `subject.withheld` `found_in_output` CONTRADICTED receipt, `reply: block`; the app sends the answer back. Whether the harness honoured the reply is **not recorded** (the receipt says so). (c) `leak_marker` CONTRADICTED on `store:langgraph:desk`; status `found`. (d) `declared` and `applied_reported` under `W2`. (e) four answers grounded on v2, no new sighting. (f) four `not_observed` UNVERIFIABLE; status is never a success value; `unobserved` still lists `crm-export`. |
| 8. Evidence | `withsay verify` on each root; `withsay lineage source:sha256:<v1> --bundle DIR`; `withsay lineage --check-bundle DIR` without and with `--key`; one flipped byte in a copy. | today | Exit 0 from `verify` means the log and its signatures check out, not that an outcome was reached. The bundle check prints its four step lines; without `--key` it prints that the keys came from the bundle and are not independently trusted; the flipped copy exits 4. |

Routes in step 7 are built by the example with `withsay.revocation.retrieval_route(…, complete=True)` over each fake store's own search, and `resume_route` over the file's bytes. `unlearn.verify`'s connector `reprobe` never sets `complete` (`unlearn.md` §10.1), which would give `truncated` rather than `not_observed`.

What the source bundle holds: the grounding receipts (uses) and the `source.withdrawn` / `source.control` receipts (checks), joined on the plain v1 hash, which a `--source` subject keeps (U7, U20). (u): `Subject` and the `unlearn_plan` wire show no field that tells a document from a passage. If `UD` treats `Subject(text=…)` as a passage, verify receipts carry the salted hash and the bundle holds uses only; the example then also runs checks 1–3 through today's `withsay.revocation.check` (as `support-rag-python` does), which signs the plain hash, and the page says which call produced which receipt. What it does not hold until lineage has the `withholding` subject: the `subject.withheld` receipts (declaration, actions, the sighting). Those are in the ledger copy and are covered by `withsay verify`.

### 2.3 Lettered lines and self-checks

Format as the existing examples: `ok   <letter> <name>: <detail>`, a failed assertion prints `FAIL` and the run exits 1; the last line is `all checks ok` or `some checks FAILED`.

| Line | Step | Asserts |
| --- | --- | --- |
| A `source` | 1 | The version id is printed; the ledger has zero entries; no registry file exists under the root. |
| B `use` | 2 | Four grounding receipts, each VERIFIED `found`, each citing the v1 hash; four distinct sessions. |
| C `spread` | 3 | Lineage JSON has four `use` nodes joined on the source hash; the trace finds one location; no receipt names a store. |
| D `plan` | 4 | Draft id and `plan_sha256` printed; three occurrences with the expected `found_by`; the ledger channel is under *not reached*; entry count unchanged. |
| E `affected` | 5 | "4 sessions grounded on this version; 3 channels given to the plan" is printed from the two documents, not from a constant. |
| F `approval` | 6 | The `declared` receipt carries the `plan_sha256` printed at D. Prints "who approved is not recorded". |
| G `apply` | 6 | One `applied`, two `applied_reported` with read-back `match`; no `subject.withheld` receipt is VERIFIED; no receipt of that type holds a 12-character run of the marker; status `needs_attention`. |
| H `channels` | 6 | The three channels hold the placeholder; the pgvector vector is NULL; the desk store is byte-identical to before. |
| I `check 1` | 7 | Three `not_observed` with the control found on each route; `unobserved == ["crm-export"]`; the result has none of the success attributes `unlearn.md` §10.1 rules out and no `__bool__`, and its status is not a success value. |
| J `ask again` | 7 | The scripted model's inputs for support, sales and finance hold no marker; their answers are grounded on the v2 hash. |
| K `resurfaced` | 7 | The desk answer holds the marker; `withheld` names `W1`; exactly one `found_in_output` CONTRADICTED receipt with `reply: block`; the answer was sent back. (u) The same answer is witnessed against v2, which states 10%: grounding may add its own CONTRADICTED verdict and an erratum. Whatever it records is printed, counted and keyed (`s7.sighting.grounding`, an optional key); K does not assert its absence. |
| L `check 2` | 7 | With the desk route given: `leak_marker` CONTRADICTED on it; status `found`; `sightings ≥ 1`. |
| M `round 2` | 7 | A new draft, a new hash, `W2` applied with one `applied_reported`. |
| N `ask again 2` | 7 | Four answers grounded on v2; the count of `found_in_output` receipts is unchanged. |
| O `check 3` | 7 | Four `not_observed`, all UNVERIFIABLE; the receipts of K and L are still in the ledger; `NOT_REACHED` (12 lines) is printed. |
| P `held back` | branch | In root 2, with the sales store left out: the sales answer holds the marker and is sighted; `verify` with the sales route gives `leak_tagged` CONTRADICTED; the other two routes are `not_observed`. |
| Q `ledger` | 8 | `withsay verify` exits 0 on both roots, offline. |
| R `bundle` | 8 | `--bundle` then `--check-bundle --key <key.pub>` exits 0; the run without `--key` prints the not-independently-trusted line. |
| S `tamper` | 8 | One flipped byte in a copy of `receipts.jsonl`: `--check-bundle` exits 4. |
| T `reversible` | 8 | `restore(…, dry_run=True)` for `W1` reports three of three restorable and changes no channel (hashes before and after are equal). |
| U `model` | all | The scripted model's source text hashes the same at the start and the end; prints the `HEADER` and "the model's weights are not reached". |
| V `words` | all | The example's own authored lines (not the fixed strings it prints from `withsay.unlearn` and from results) hold none of the words in `unlearn.md` T16's list or this design's voice rule (whole words, case ignored). |

Expected-red rule: every line from D on is red until the unlearn packages it names (§10) are merged. The example is written in full; no check is weakened or skipped.

### 2.4 What the example must not do

Import a store or framework package; use the network; read the real HOME; print a real company, person or email; catch `WithsayError`; print a success word for a check result; hide the `needs_attention` status; present the scripted model as a model.

---

## 3. The interactive page

### 3.1 Shape

`docs/site/scripts/build-demo.mjs` (Node, no dependency) reads `data/recordings/source-withdrawal-python.json` and three hand-written sources (`docs/site/demo/template.html`, `demo.css`, `demo.js`) and writes `public/demo/walkthrough.html`: one file, no external request, a CSP meta with the script and stylesheet hashes, recording data in one JSON island, text set through `textContent` only (L15's rules). The docs route `/demo` is a short static page: the `HEADER`, the one-paragraph story, the frame (`sandbox="allow-scripts"`, as `LineageFrame`), and, outside the frame, "Open full page", "Download the pack", the lineage links and the limits of §9 as text. The sandbox stops downloads, new tabs and clipboard writes, and the outer URL cannot carry the frame's state; so inside a frame the file does not render the download, lineage and copy controls (it tests `window.top`), and fragment state works full page only. Full page is the primary form.

### 3.2 Layout (binding: `website/brand.html`; family: `.claude/lineage-preview/v6/build.py`)

- **Tokens** copied from the brand guide: paper, sheet, ink, rule, mute, carbon blue, vermilion, text vermilion, duplicate yellow; dark theme values as given there; Libre Franklin and Sometype Mono stacks with their fallbacks (no font request, as the viewer); radius 0; no shadow, gradient, tint or sixth colour; lines 2 px ink (structure), 2 px dashed (perforation), 1 px rule, 1 px dotted leaders.
- **Top bar** (sticky, 2 px ink underline): symbol and wordmark, the tag "RECORDED RUN", step links 1–8, theme choice. The same bar as the v6 viewer.
- **Cover**: heading "One withdrawn source, four agents, two rounds" (sentence case), subtitle "what this ledger recorded", the `HEADER` sentence, and the footer line of S-pages: "Recorded from `examples/source-withdrawal-python` with withsay `<version>` on `<date>`. Regenerated and compared in CI."
- **Eight sections, stub and leaf.** Stub: step number, a title of at most 18 characters, at most three facts in mono (for step 6: "4 RECEIPTS", "0 VERIFIED", "1 CHANNEL NOT REACHED"). Leaf: the content of §3.3. On narrow screens the stub sits above the leaf.
- **Receipts** are the brand receipt component: dashed top edge, claim in the sans face, evidence rows with dotted leaders, hash and index in mono, one stamp. Stamps: VERIFIED in carbon blue, CONTRADICTED in text vermilion, UNVERIFIABLE on duplicate yellow, each with its word; a stamp may tilt 3 degrees on a receipt only.
- **Evidence class marks** as lineage §9.2: solid outline (signed), solid with the tag `DECLARED`, dashed with the tag `UNSIGNED` (local or response), and a gap box with fixed text (not recorded). Never colour alone.
- **Agent strip**: four columns, one per agent, each showing its declared harness tag, its channel, and its current answer as a terminal block (ink ground in both themes) labelled "SCRIPTED MODEL".
- **The three lists** (acted on · looked at · not reached) are a fixed panel in steps 6–8, as `unlearn.md` §14 asks of the site.
- **Errata-slip style** (duplicate yellow, attached with no gap) is used only under a resurfaced answer: the "sent back" reply and, when the run recorded one, the erratum.
- Vermilion appears only on the struck figure, CONTRADICTED stamps and the wordmark. No vermilion button.

### 3.3 What a visitor can do

| Control | Element | Effect | Data it reads (§6 keys) |
| --- | --- | --- | --- |
| Step links, Prev / Next | buttons; all eight sections are in the document | scroll to a section; no scroll-jacking; never autoplay | — |
| Pick an agent | segmented choice (4) | the agent strip, receipts and channel views narrow to that agent | `s2.use.<agent>`, `s7.ask.*.<agent>` |
| Choose the plan (step 6) | segmented choice (2): "All three known channels" · "Hold back the sales store" | steps 6 and 7 switch between ledger 0 and ledger 1; the plan hash, receipts, statuses and answers change together | `s6.*` or `b.*` |
| Approve | primary button (one per view) | plays the apply receipts in ledger order; before it is pressed the section shows the plan only | `s6.approve`, `s6.apply.*` |
| Moment | segmented choice: Before · After round 1 · After round 2 (main plan only) | sets which recorded answers and checks are shown | `s2.use.*`, `s7.ask.r1.*`, `s7.ask.r2.*` |
| Ask the agents again | button | shows the four recorded answers for the chosen plan and moment, then each receipt's stamp; the desk answer shows the struck figure, the CONTRADICTED stamp and the sent-back slip | as above, `s7.sighting` |
| Run the check | button | shows the recorded verify result for that plan and moment: per-route rule and verdict, `unobserved`, the never-observed list | `s7.check1`, `s7.check2`, `s7.check3`, `b.check` |
| Approve round 2 | button, main plan after round 1 only | shows the second plan, its hash and its receipts | `s7.plan2` |
| Ledger timeline | native `<input type="range">` over ledger index, with the receipt list beside it | receipts up to the chosen index are shown; the section that produced the receipt at the handle is marked. Order is by index; times are shown as recorded (L9) | `ledgers[n].receipts` |
| Open the lineage | link per source and, when present, per withholding | opens the real pre-generated viewer file in a new tab | `artifacts[kind=lineage]` |
| Evidence (step 8) | "Download the pack"; copy buttons on the commands; "Show the recorded output"; "Change one byte" | the pack downloads; the recorded lines of each command are shown; the tamper toggle shows the recorded exit 4 run | `s8.*`, `artifacts[kind=pack]` |
| Receipt details | `<details>` | fields, receipt hash, index, the `check_line` | the receipt row |

State (step, plan, agent, moment) is mirrored in the URL fragment so a presenter can link to a moment. A state with no recorded data cannot be reached: the controls offer recorded states only (E5).

"Open the lineage for any claim" is scoped to what lineage resolves: a source version, a claim, a file. A memory-store item is not a subject (L8); the page says so where a visitor would look for it.

### 3.4 With scripts off

The generated file is a complete document: all eight sections with the main-line data in order, every receipt as a static card, the branch as a `<details>` block under step 6 ("If the sales store is held back"), the before and after answers as two labelled tables, the commands and their recorded output as text, the limits section, and the download link. Controls that need script are not rendered until the script adds them (a `js` class on the root), so nothing inert is shown.

### 3.5 Accessibility and motion

- Steps are an `<ol>` with `aria-current="step"`; segmented choices are `role="radiogroup"` with arrow-key movement; the agent strip is a table with headers at narrow widths.
- Every stamp and class mark has its word; struck text carries a visually hidden "struck" and the slip follows it in reading order (brand §08).
- Focus: 3 px carbon-blue outline, 3 px offset, never under the sticky bar (`scroll-padding-top`). Targets at least 24 by 24 px; primary actions 40 px tall.
- One `aria-live="polite"` region announces the result of a button in a sentence ("Check 2: found on the tested route store:langgraph:desk. Contradicted.").
- Layout holds at 320 px wide and at 200% zoom; tables scroll inside their own box. Contrast as the brand table; text vermilion for small red text.
- Motion uses only the brand's four movements (strike 240 ms, stamp 140 ms, slip 200 ms, reveal 550 ms), on transform, stroke offset and background colour. Nothing loops, nothing fades. With `prefers-reduced-motion`, every end state appears at once and the strike is still drawn.
- Print stylesheet: sections in order, controls hidden, all receipts expanded.

### 3.6 Budget (added to `docs/site/scripts/check-budget.mjs`)

| Item | Limit |
| --- | --- |
| `demo/walkthrough.html` (everything inlined) | 300 KB; 70 KB gzip |
| `demo.js` source, hand-written, not minified | 40 KB, 900 lines |
| `demo.css` source | 16 KB |
| `/demo` docs route, added JS over the baseline | 2 KB gzip (it is a plain page with a frame) |
| `public/demo/**` including the pack and lineage files | 1.5 MiB, inside the existing 12 MiB growth limit |
| New origins in any built file | none (the existing host check covers every built `.html`) |
| The recording | 200 KB and 400 output lines (the existing limits) |

---

## 4. Evidence pack

Written by the recorder from the saved ledger of root 0, under `docs/site/public/demo/`, committed and regenerated with the recording (keys and hashes differ on every run, lineage §1):

```
pack.zip
  ledger/log/entries.jsonl         the signed log, as saved
  ledger/log/checkpoints
  key.pub                          the run's public key
  bundle-source/                   withsay lineage source:sha256:<v1> --bundle
  lineage-source.html              the viewer file for the same subject
  README.txt  SHA256SUMS
```

Commands shown on the page and in `README.txt`, each with its recorded output beside it:

```
withsay verify ledger --key key.pub
withsay lineage --check-bundle bundle-source --key key.pub
withsay lineage --check-bundle bundle-source            # prints: keys taken from the bundle: not independently trusted
```

Stated next to the download, verbatim:
- "This key was made for this recorded run and signs nothing else. Checking the pack shows how the check works; it says nothing about any real system."
- "`verify` exit 0 means the log is intact and the signatures match the key. It is not a result about the source."
- "The log's excerpts of the first four answers quote the 18% figure. The log is append-only and is not edited; `withsay export --redact` drops excerpts."
- The bundle check's own "carried, not re-checked" list (lineage §7.3), unshortened.

---

## 5. Recording data the page needs

One recording, two ledgers, about 35 keyed steps. Every view on the page is a keyed step: its output lines and its receipts, resolved by the story's selectors (which already accept `ledger`, `session`, `rule`, `type`, `nth`). The page build fails when a required key is missing, so the page needs no server and cannot show a state the run did not produce.

Closed key list (`<agent>` is `support`, `sales`, `finance`, `desk`):

| Keys | Ledger | Holds |
| --- | --- | --- |
| `s1.source` | 0 | the version id line |
| `s2.use.<agent>` (4) | 0 | the first answer line and its grounding receipt; also the "Before" moment |
| `s3.lineage`, `s3.trace` | 0 | the lineage summary line; the trace line |
| `s4.plan`, `s5.affected` | 0 | the plan's printed lines (occurrences, not reached, never); the two counts |
| `s6.approve`, `s6.apply.<support\|sales\|finance>`, `s6.channels` | 0 | the hash line and `declared` receipt; one action receipt each; the placeholder lines |
| `s7.check1`, `s7.ask.r1.<agent>` (4), `s7.sighting`, `s7.check2` | 0 | route lines and receipts; answer lines and grounding receipts; the `found_in_output` receipt and the sent-back line; the leak receipt |
| `s7.plan2`, `s7.ask.r2.<agent>` (4), `s7.check3` | 0 | round 2 |
| `b.plan`, `b.apply`, `b.ask.<agent>` (4), `b.check` | 1 | the held-back branch |
| `s8.verify`, `s8.bundle`, `s8.bundle.nokey`, `s8.tamper`, `s8.restore` | 0 | the command output lines |
| `all.model`, `all.header` | 0 | lines U and the `HEADER` |

Answers are stdout lines, not receipts; the page labels them "printed by the example" and shows the grounding receipt for each beside it.

---

## 6. Format changes (exact)

`spec/recording/recording.schema.json`, schema id unchanged, both additions optional, so the 22 existing recordings stay valid:

1. `steps[].key`: `{"type": "string", "pattern": "^[a-z0-9][a-z0-9.-]{0,47}$"}`. Unique within a recording (checked by the recorder and by `check-recordings.mjs`).
2. Top-level `artifacts`: array of `{"key": string, "kind": "lineage" | "bundle" | "pack", "subject": string | null, "path": string, "sha256": string, "bytes": integer}`, `additionalProperties: false`. `path` is relative to `docs/site/public/`.

`examples/stories/<example>.json` gains: `key` on a step; `artifacts: [{key, kind, subject: "<literal>" | {"line": "<regex with one group>"}, ledger}]` (the same subject form the `lineage` block already takes). `examples/record.py` gains: key uniqueness; for each artifact, the `withsay lineage` call on the saved ledger with the saved key (as it does for `lineage` today), the pack writer (`zipfile`, fixed entry order and timestamps), and in `--check` the three commands of §4 run against the fresh pack with their exit codes compared (0, 0, 0) plus the tamper case (4). The existing `lineage` block is used unchanged for the source subject.

Nothing else changes: no new family, no change to a receipt row, no change to `index.json`'s shape.

---

## 7. Tests

| # | Test | Owner |
| --- | --- | --- |
| D1 | The example in the CI matrix through `record.py --check --only source-withdrawal-python`; exit 1 when any lettered check fails. | EX |
| D2 | Run twice: the two normalised recordings are equal (S5), and the set of step keys equals §5's list exactly. | EX, RC |
| D3 | Recorder: a duplicate key, a selector matching zero or several, or a missing artifact fails; the 22 existing recordings re-check unchanged; the schema lint accepts old and new. | RC |
| D4 | Pack: the commands of §4 give 0, 0, 0 and the flipped copy gives 4; the pack holds no absolute path, user name or email. | RC |
| D5 | `build-demo.mjs` is deterministic (same recording, same bytes) and fails on a missing key. | PG |
| D6 | No-script render: the eight sections, both plans, the limits and the commands are present as text (`node --test` over the HTML). | PG |
| D7 | Provenance: every receipt hash, verdict, rule and reason in the built HTML occurs in the recording; with plan = branch, no receipt of ledger 0 from step 6 on is shown, and the reverse. | PG |
| D8 | Hostile text: a fixture recording whose excerpt, reason and output hold markup renders it as text; the file has the CSP meta, one script, one stylesheet and no `http` URL. | PG |
| D9 | Browser (Playwright and axe-core, dev-only, in `docs/site/demo/tests/`, as the viewer's tests): keyboard-only walk of every control; no axe violation in light and dark; 320 px and 200% zoom; reduced motion shows end states. | PG |
| D10 | Wording: T16's list and this design's voice rule, whole words, over authored strings only: `template.html`, `demo.js` literals, the story captions, the `/demo` page text. Recorded fixed strings (the §19.2 statement, `NOT_REACHED`, the never-observed list, receipt reasons) are shown verbatim, typeset as recorded evidence, and are exempt by pointer (Q10). `HEADER` equals the constant in `withsay.unlearn`. | PG, EX |
| D11 | Budget lines of §3.6 in `check-budget.mjs`. | coordinator |

---

## 8. The 90-second script (customer-discovery call)

Share `demo/walkthrough.html` full page. One sentence per step, one question, one thing the prospect can check. Roughly eleven seconds a step.

| Step | Say | Ask | Checkable on the page, and how |
| --- | --- | --- | --- |
| 1 | "Finance publishes a discount schedule. Its identity here is a hash of its text." | "Where does a document like this live for you today, and who owns it?" | The version id; the synthetic text is printed by the example, and `shasum -a 256` over it gives the same hex. |
| 2 | "Four agents quote it. Each answer leaves a signed receipt that cites that hash." | "How many agents or assistants read your pricing or policy documents now?" | Open any of the four receipts: `inputs.sources[].sha256` equals the id. |
| 3 | "This is what the log recorded about where it went. The dashed boxes are things nobody recorded." | "If I asked you today where one document ended up, what would you open?" | Open the lineage: four uses, each edge names its join field. |
| 4 | "Finance withdraws the 18% version. The plan below changes nothing yet." | "Who decides a source is withdrawn, and how do the teams running agents hear of it?" | The plan's hash; the entry count before and after is the same. |
| 5 | "Four sessions used it. The plan was given three memory channels. Hold that thought." | "Do you have a list of every place your agents keep memory?" | The two counts and the occurrence list with how each was found. |
| 6 | "A second person approves this exact plan. Three channels get a placeholder; the receipts say what the daemon wrote and what a connector reported." | "Who would need to approve this in your organisation, and would they want to see it before anything changes?" | The `declared` receipt carries the plan hash shown in step 4. Zero receipts say VERIFIED. |
| 7 | "We ask again. Three agents now quote 10%. The fourth repeats 18%, from a store nobody listed, and the record says contradicted. A second round covers it. The last check still reads unverifiable, with the routes it did not test." | "After you correct a source today, how do you find out whether an agent still says the old thing?" | The `found_in_output` receipt; the `leak_marker` receipt; the final `unobserved` list. |
| 8 | "Everything you saw is in this pack. These two commands check it on your machine, offline." | "Who would ask you for this record: audit, legal, a customer? What do you hand them now?" | Download, run the two commands, flip a byte and run again: exit 4. |

Close: "This shows what was recorded. Which of these eight steps is the one you cannot do today?"

**Do not say** (the presenter's list): any word on T16's list or this design's voice rule; that the model changed; that the figure is absent anywhere; that a regulation is met; that the first check "missed" the store (it did not test it, and said which routes it tested).

---

## 9. Honest limits (shown on `/demo`, in the pack README, and read out if asked)

- No model is changed. A model that knows the figure from training, fine-tuning or an earlier context can still state it.
- The run is a recording of a scripted example on synthetic data. The model is a script; the stores are in-file fakes behind the shipped connectors; the harness names are declared labels.
- Withsay acted on the three, then four, channels it was given. It did not find the fourth store; an answer that repeated the figure was sighted, and the operator then named the store.
- The sighting matched the figure word for word. A paraphrase, a translation or other units would not have been sighted (`frameworks.md` §19.9).
- Store actions are the connector's report, signed as reported. Only the file action was read back by the daemon.
- The final check is UNVERIFIABLE by rule. It covers four routes at one moment, lists `crm-export` as not tested, and carries the fixed never-observed and not-reached lists. It is not evidence that the figure is absent.
- Who approved a plan is not recorded; the plan's hash is. Whether an application honoured a sent-back reply is not recorded.
- Steps 1 and 2 are not commands: Withsay keeps no source registry and controls no access.
- The demo key signs only this run. The pack shows the checking mechanism.
- The log's own excerpts quote the figure and are not edited.
- No surface names a regulation or says a request under one was fulfilled.

---

## 10. Dependencies and schedule

| Needs | From | Used for | If late |
| --- | --- | --- | --- |
| Lineage round, **including its coordinator step** (not on `main` at `ffbe26c`: no `support-rag-python` or `lineage-python` recording, no `docs/site/public/lineage/`, CI matrix without the four new entries and without `record.py --check`) | `lineage.md` §13, §15 | recorder, `LineageFrame`, the `site` CI job, `check-budget.mjs` | PG can build against a fixture; RC and the merge wait |
| unlearn phase 0 | `unlearn.md` §15 | the `withholding` family in `record.py` and the schema; `Client.scan`, `WitnessResult.withheld` | start blocked |
| unlearn `UC`, `UD`, `UP` | same | `plan`, `apply`, `verify`, `restore`, the guard in `witness`, receipts of §6 | lines D–P, T red |
| unlearn `UK`, three connectors only (Mem0, pgvector, LangGraph Store) | same | the four connector methods | lines D–P red |
| unlearn §12 lineage additions (`withholding` subject) | unowned follow-up | a second bundle and lineage link | page shows "not available in this version" (the CLI's exit 64 text); nothing else changes |
| Not needed | unlearn `UT`, `CF`, `UX`; any adapter option of §10.4 | — | — |

Shared files with in-flight work, each edited only by the coordinator after the whole unlearn round is merged: `spec/recording/recording.schema.json`, `.github/workflows/ci.yml`, `examples/README.md`, `docs/site/scripts/check-budget.mjs`, `docs/site/content/docs/meta.json`.

---

## 11. Work packages

Three Sonnet agents, three worktrees, no shared file. **Phase 0** (coordinator, one commit, after the whole unlearn round): the two schema additions of §6; `spec/recording/fixtures/source-withdrawal-python.json`, a hand-written recording with every key of §5, two ledgers, synthetic hashes, and one hostile excerpt variant for D8; this document's §5 key list is the seam between EX and PG.

| Package | Agent | Owns (may create or edit) | Must not touch |
| --- | --- | --- | --- |
| `example` | EX | `examples/source-withdrawal-python/**`, `examples/stories/source-withdrawal-python.json` | `examples/record.py`, every other example, `clients/**`, `crates/**`, `docs/site/**`, `spec/**` |
| `recorder` | RC | `examples/record.py` (keys, artifacts, pack; §6), `docs/site/scripts/check-recordings.mjs` (key and artifact checks), `docs/site/data/recordings/source-withdrawal-python.json`, `docs/site/data/recordings/index.json`, `docs/site/public/demo/pack.zip`, `docs/site/public/demo/lineage-*.html`, `docs/site/public/lineage/source-withdrawal-python.*` (written by the existing `lineage` block) | every example, every story file, `spec/**`, `docs/site/demo/**`, `docs/site/app/**`, `docs/site/components/**` |
| `page` | PG | `docs/site/demo/**` (`template.html`, `demo.css`, `demo.js`, `tests/**`), `docs/site/scripts/build-demo.mjs`, `docs/site/app/(docs)/demo/page.tsx`, `docs/site/package.json` (the `build` script gains the generator; dev-only test entries) | `docs/site/data/**`, `docs/site/public/**` (the generator writes `public/demo/walkthrough.html` at build; it is not committed), `docs/site/components/**`, `docs/site/scripts/check-*.mjs`, `website/**`, `examples/**` |
| — | coordinator | phase 0; `docs/site/components/recording.ts` (types for the two optional keys; (u) its guard appears to ignore unknown keys); `ci.yml` matrix entry; `check-budget.mjs` lines (§3.6); `meta.json` nav entry; `examples/README.md` row; a README line under "Library mode" pointing at `/demo`; `website/index.html` link only (S9) | — |

**EX.** Deliverable: §2 in full, and the story file with every key of §5. Tests D1, D2, D10 (its strings). Done when `uv run --locked main.py` prints `all checks ok` against a binary built from the merged tree, `ruff` passes, and the run is under 200 output lines. Expected red until unlearn `UC`, `UD`, `UP`, `UK` merge: lines D–P and T.

**RC.** Deliverable: §6's recorder changes and the generated files. Tests D2 (keys), D3, D4. Done when `python3 examples/record.py --check` is unchanged for every existing example and `--manifest` holds with the new one. Expected red until EX merges: the new recording.

**PG.** Deliverable: §3, built against the phase-0 fixture only. Tests D5–D10. Done when `pnpm build` writes `out/demo/walkthrough.html`, the tests hold on the fixture, the file meets §3.6, and with scripts off the page reads complete. PG copies tokens from `website/brand.html` and structure from the v6 preview; it does not import from `crates/withsay-lineage-view`.

The recording also gets the generated `/examples/source-withdrawal-python` page (existing 350 KB limit; the `withholding` diagram is the unlearn coordinator's). It stays, and links to `/demo`.

Merge order: lineage coordinator step → the whole unlearn round, its coordinator step included (its `UX` and coordinator still write `index.json`, `ci.yml` and the schema) → phase 0 → EX and PG (either order) → RC → coordinator. A red-team pass by a reviewer who wrote none of it is required before the page is linked from anywhere.

### 11.1 Acceptance

1. D1–D11 hold after the merge; every existing example, recording and site check is unchanged.
2. A person with only `pack.zip` and a `withsay` binary runs the two commands of §4 and gets exit 0, then exit 4 after changing one byte.
3. Each of the brief's eight steps has a section whose every receipt, line and figure is in the recording (D7).
4. The final view of step 7 shows an UNVERIFIABLE stamp, every earlier CONTRADICTED receipt of that ledger (at least two on the main line), `unobserved`, and the two fixed lists, in both plans.
5. No authored string holds a word from the voice rule (D10's scope); no surface names a regulation.
6. The page is complete with scripts off, at 320 px, at 200% zoom, with reduced motion, and by keyboard alone.

### 11.2 Red team: ways the demonstration could read better than the facts

Each needs a test or a visible statement; the answer is in brackets.

1. A state is shown that no run produced, for example a third plan. [Controls offer recorded states only; D7.]
2. The last check reads as an all-clear because nothing red is on screen. [E8; acceptance 4.]
3. "Not observed" is drawn with a mark that reads as success. [No green hue in the stylesheet, no tick; the yellow UNVERIFIABLE stamp with its word.]
4. A visitor takes the scripted answers for a model's. [E12 label on every answer; limits.]
5. A visitor takes the harness tags for imported frameworks. [`DECLARED` tag; limits.]
6. "Withsay found the fourth store." [It sighted an answer; the caller then named the store. Step 5 shows 4 sessions against 3 channels; the script's "do not say".]
7. The first check is read as having covered everything known. [Its `unobserved` and never-observed lists are shown in full, and the page states that an undeclared route appears in neither.]
8. The resurfacing is caught only because it is verbatim. [Stated beside the sighting, with the pointer to §19.9.]
9. The pack check is read as a statement about a real system, or run without `--key` and trusted. [§4's sentences; the no-key output is shown.]
10. The pack carries the figure in excerpts. [Stated; synthetic data; the redaction command is named.]
11. An approver is implied. [F prints that it is not recorded; the page shows a hash, never a name.]
12. `needs_attention` after apply is hidden to make step 6 look finished. [Stub fact "1 CHANNEL NOT REACHED"; G asserts the status.]
13. The timeline suggests wall-clock spacing. [Positions are ledger indices; times are shown as recorded with their basis.]
14. A stale recording outlives a changed binary. [Footer with version and date; D1 compares in CI.]
15. Hostile text in a recording runs in the page. [D8; CSP; sandboxed frame.]
16. The presenter says more than the page. [§8's list; the close asks a question and makes no promise.]
17. A corrected answer that names the old figure in order to retract it is sent back by the guard. [Known behaviour of a literal match; the scripted v2 answers do not quote the marker; listed in limits if `UD` confirms (u).]

---

## 12. Open questions for the owner

| # | Question | Recommended default |
| --- | --- | --- |
| Q1 | Steps 1 and 2 have no command. Show them as "named by hash" and "first signed use", or add a registration receipt? | **Show what exists.** A registration receipt is a new feature and a step toward a registry that R2 refuses. Ask prospects in the call whether they expect one. |
| Q2 | The story: a discount schedule at a fictional freight company, four agents (support, sales, finance desk, internal assistant). | **Yes.** Swap the document for a contract clause or an HR policy per audience later by changing strings only. |
| Q3 | Per-item approve or reject, or two recorded plans? | **Two recorded plans.** If a symmetric control is wanted, add two more held-back branches (support, finance): two more roots, about 40 more receipts, still inside the recording limit. |
| Q4 | Round 2 as a second withholding with the same marker. | **Yes**, pending `UD`'s confirmation of which id a sighting names. If it is refused, round 2 becomes `restore` of `W1` followed by one new plan over all four channels, and lines M–O change accordingly. |
| Q5 | Ship before lineage has the `withholding` subject? | **Yes.** The ledger check plus the source bundle is independently checkable today. Add the second bundle when the subject exists; the page already has the slot. |
| Q6 | One generated static file in a frame, or React components in the docs app? | **The static file.** It is the offline artefact, it is the lineage viewer's pattern, and it adds no route JS. The cost is a frame on the docs page; "Open full page" is the primary link. |
| Q7 | Route and nav label. | `/demo`, nav label "Walkthrough", placed after "Tour". |
| Q8 | Include `restore` as a dry run only (line T)? | **Yes, dry run only.** It answers "what if we withdrew the wrong thing" in one line without a ninth step. |
| Q9 | Link from `website/index.html` now? | **After the red-team pass**, link only (S9). |
| Q10 | Fixed product strings that the page must show verbatim (the §19.2 statement, one line of `NOT_REACHED`) each hold a word on the voice rule's list. | **Show them verbatim, typeset as recorded evidence, exempt by pointer.** Rewording a signed string on the page would be a fabrication. No authored sentence repeats them. |
