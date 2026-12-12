# Lineage conformance corpus (package CF)

Written from `docs/design/lineage.md` sections 3, 4, 5, 6, 7, 10, 14.2 and 14.3, the phase-0 contract
(`crates/withsay-lineage/src/model.rs`, `graph.schema.json`, `fixtures/*.json`, `lint.py`) and the receipt spec
`spec/receipt-v1.0-rc1.md`. No lineage crate code was read. Where the design is silent the reading taken is listed at the end; at
the merge the design (section 4) settles any disagreement.

| File | Used by | What |
| --- | --- | --- |
| `cases.json` | T3 (`crates/withsay-lineage/tests/corpus.rs`) | 81 cases: ledger in, expected graph out (the last four are WP12, below) |
| `withheld/*.json` | T3 (the same runner) | 31 cases in the same shape for the `withholding` subject (`unlearn.md` section 12): channels, sightings, restores, nothing found, a ledger that lacks a receipt, and the host's delivery reports (`withheld/delivery-report.json`: one per outcome, newest report wins, a report naming no sighting, a report beside `delivered_after_block`, redaction, and a rule this reader does not know). Keys: `act:<index>` for a report. Keys: `withholding:W-0001`, `chan:<kind>:<name>`, `sight:<index>`. `lint_cases.py` covers their vocabulary; `cases.json` does not use it |
| `xss.json` | T6 (Rust differential and structural checks, Playwright half) | 114 hostile strings, the slots and sinks they go into, reference escapes |
| `wording.json` | T12 | the banned list, `GAP_TEXT`, `HEADER`, the 4.7 statements, allowed-context rules |
| `lint_cases.py` | CI, `Revocation corpus lint` step | `python3 spec/lineage/lint_cases.py`, exit 0 when the corpus is well formed and covers everything |

`lint_cases.py` reads the closed vocabularies from `model.rs` itself, so it stays right when a variant is added.

**This corpus extends the shape the work package named** (`expect: {status, nodes[{kind,standing,key}], edges, absent, folded?}`). The runner (LG) must
implement, or the cases are only half checked: the extra `expect` keys and the `tags`/`contains` of a node (table below), `status: null` with `error`, the `*`
wildcards in keys and edge ends, the key grammar (the design defines ids, not keys), `@N` receipt references in `entries`, the unreadable-line forms, and the
JSON projections of `Options`, `Verified` and `Local` (design 8). All of it is plain JSON kept by hand: the files were produced once by a throwaway script that
is not in the repo, and are formatted one entry, node and edge per line so that they can be edited and diffed.

## cases.json

A JSON array of cases. Every case has exactly these keys.

```
{id, why, tags, entries, local, verified, subject, options, expect}
```

- `id`: unique, kebab-case. `why`: one or two sentences. `tags`: red-team tags of design 14.2 (24 of them, each used by at least two cases).
- `entries`: the ledger, oldest first; the position in the array is the ledger index (`ledger.index`). Hand-written unsigned predicate JSON,
  field names as in receipt spec section 6.1, trimmed to what lineage reads (other fields may be absent; a reader must not need them).
  The fixture builder fills `kind`-independent fields (`key_id`, `prev_receipt`, `ledger`), signs nothing, and computes receipt hashes.
  - **Verdict receipt**: `{"kind":"verdict","claim":{id,type,text_sha256,excerpt,object,source:{harness,session}},"probe":{kind,inputs,observed,started}?,"verdict","reason"}`.
    `probe` is absent when no time is recorded (time basis `inherited` or `none`). Grounding receipts have `probe.kind = "source.grounding"` and
    `probe.inputs.sources[{name,sha256,bytes}]`. Revocation receipts have claim type `source.withdrawn` or `source.control`,
    `probe.kind = "source.revocation"`, `probe.inputs.{withdrawal:{source,tenant,purpose,by,effective,withdrawal_sha256},route:{kind,name,sha256,complete}}` and
    `probe.observed.{rule,route,control,tested,unobserved,never_observed}` (spec 6.5). `never_observed` is present on the receipts a case draws it from.
  - **Erratum receipt**: `{"kind":"erratum","action":"create|strike|undo|withdraw","reason","erratum":{erratum_id,claim_id,receipt,status,locations,text}}`.
    `erratum.receipt` is `"@N"`: the builder replaces it by the receipt hash of entry N (N is always an earlier entry). `probe.inputs.delivery.sighting` takes the same `"@N"`.
  - **Unreadable line**: `{"unreadable":"<line text>"}` stands for a log line that does not decode. A verdict whose `claim.type` is not in the closed list
    (the cases tagged `unreadable-entry` use `future.thing`) must also come out as an unreadable line, as a real older binary would see it.
  - Harness values avoid a dash (`sdk`, `cli`, `codex`) because the design does not say how `claude-code` is spelled inside a node id (see ambiguities).
- `local`: `{"occurrences":[row],"strikes":[row]}` or `null`. `null` is `local: None` of design 8 and is `--signed-only` (the index was not read; the
  document's `input.signed_only` is true). An occurrence row is the JSON of `withsay_core::Occurrence`:
  `{id,claim_id,artifact_kind,locator,byte_start,byte_end,stage,similarity,first_seen,derived_from}` with `id` an integer (case-local; `derived_from` is
  another row's id or `null`), `artifact_kind` one of `memory|instructions|transcript|commit|pr|code`, `stage` one of `exact|minhash|embedding`. A strike
  row is the tuple of design 8, `[erratum_id, strike_id, "PROPOSED|APPLIED|DECLINED|WITHDRAWN"]`.
- `verified`: the `Verified` of design 8, projected: `{state:"ok|failed|not_run",checkpoints,unchecked_tail,first_failed_index,failures:[{step,at,message}]}`
  (`rekor` and `git_remote` are left at their defaults). `unchecked_tail` is the number of last entries after the newest checkpoint (chain `unchecked_tail`).
  For `failed`, `first_failed_index` is the index of the first failing entry (also `failures[0].at` as a decimal string); that entry and every later one has
  chain `failed`, earlier ones `ok`. `not_run` gives chain `not_run` everywhere; stored rows (index null) always have chain `unsigned`.
- `subject`: the argument as typed (`E-0001`, `claim:<prefix>`, `source:sha256:<hex>`, `source:<id>@sha256:<hex>`, `file:<path>`), or `null` for the overview.
- `options`: the `Options` of design 8 without `bundle` (false), `repo_root` and `generator`: `{since: "YYYY-MM-DD"|null, session: id|null, redact: null|"flag"|"config", max_nodes: 50..2000}`.

### expect

Matching is by subset unless `exact` is true: every listed node and edge must exist, nothing listed under `absent` or `absent_edges` may exist.

| Key | Meaning |
| --- | --- |
| `status` | a `Status` of model.rs; `null` when the build must refuse (then `error` is required) |
| `statement` | exact text of design 4.7 (`{n}` filled); for `correction_taken_back`, `n` is the receipt index |
| `nodes` | `[{kind, standing, key, tags?, contains?}]`. `tags` must all be among the node's tags. `contains`: each string occurs in the node's label or in some field value |
| `edges` | `[{kind, from, to, basis}]`, endpoints are node keys. `to` may be `*` (any kept neighbour; used for `folds`) |
| `absent` | `[{kind, key}]`; a key may end in `*` (prefix) or be `*` (no node of that kind at all) |
| `absent_edges` | `[{kind, from, to}]` joins that must not be made |
| `exact` | the node set and edge set equal the lists (T2's "exact node and edge set"); used for the smallest claim and source closures and the overview cases |
| `counts` | number of nodes per kind, exact (used where the kept members are chosen by hash, so keys cannot be named) |
| `folded` | `{nodes, evidence}`: members the page does not hold; the aggregate node itself is not counted (as in `fixtures/capped.json`) |
| `order` | these node keys appear in this relative order in `nodes` |
| `evidence` | `[{index?, kind?, chain?, time_basis?, time?}]` each matches an evidence row (`index` is the ledger index; `kind` `occurrence` or `unreadable` selects rows without one) |
| `ledger` | `{verify}` |
| `exit` | the CLI exit code the document implies (0 written, 4 written and verification failed) |
| `error` | `{exit: 64, contains?: [..], candidates?: [keys]}` for refused builds |
| `subjects` | overview rows `[{kind, id, status}]` in order, newest activity first |
| `forbid_text` | none of these words or phrases occurs in `statement`, any node `label` or any story sentence (fields and tags are exempt: they hold ledger enum values) |
| `forbid_chars` | none of these characters occurs in any string of the document |
| `forbid_substrings` | none of these occurs anywhere in the serialised document (redaction cases) |
| `story_contains` | each string occurs in some story sentence |
| `max_label` | every label has at most this many characters |
| `same_shape_as`, `same_doc_as` (+ `same_doc_except`), `redacted_by`, `query_absent` | redaction (T8): same node kinds, standings and edge kinds as another case; same document except the listed paths; `input.redacted_by`; `subject.query` omitted. In redacted cases keys are `*` because ids are rebuilt |

### Key grammar

A key names a node without the hashed part of its id. Everything after the prefix is the design's identity except where noted.

| Kind | Key |
| --- | --- |
| `session` | `session:<harness>:<session>` |
| `claim` | `claim:<claim id>` |
| `source` | `source:<sha256>` (64 hex) |
| `declaration` | `decl:<withdrawal_sha256>` |
| `use`, `verdict`, `act`, `check` | `use:<index>`, `verdict:<index>`, `act:<index>`, `check:<index>` (ledger index) |
| `erratum` | `erratum:<E-id>` |
| `occurrence` | `occ:<artifact_kind>:<locator>@<start>-<end>` (the design's id is a hash of these and the claim id) |
| `route` | `route:<kind>:<name>`; an untested name has kind `untested` |
| `location` | `loc:<act index>:<path>@<start>-<end>` |
| `gap` | `gap:<code>[:<owner key>]`; `files_not_reread` and `other_ledgers` have no owner |
| `summary` | `now:<subject id>` (`now:claim:<id>`, `now:source:<sha>`, `now:file:<path>`) |
| `aggregate` | `agg:<stage>:<rule>` (the hash is dropped), e.g. `agg:found:occurrence_cap` |
| `boundary` | `boundary:since` |

## xss.json

`payloads` (114): each is `{id, class, value | repeat, hygiene, html_text, html_attr, svg_text, json_island, dot_label, url_fragment, filename_slug, raw_forbidden}`.
`value` is the hostile string; `repeat` (`{unit, count}`) stands for the 100 KB cases. `hygiene` is the string after design 6.5
(computed here with the rule stated in the file). `raw_forbidden` lists the markup characters (`<>&"'`) the hygiene string holds: none of them may appear
raw in a sink that escapes them. The references are one acceptable escape per sink; a sink need not equal it byte for byte, but it must decode to the
`hygiene` string. `slots` lists every place ledger text enters (the 13 slots of T6) and the sinks each reaches. `refusals` lists what must never happen
whatever the text: CSS, `href`/`src` and other URL attributes, event attributes, file names that leave the directory, and the structural checks of T6.
All payloads that run script do so through `window.__x=1`, which the Playwright half asserts stays unset.

## wording.json

`header`, `gap_text` (every code of design 4.3; `no_occurrences` has a second text with `--signed-only`), `statements` (design 4.7, `{n}` is a count),
`sentences` (the allowed wordings of design 3), and `banned`: whole words (case ignored), stems, phrases, regulation names, and the conditional words
(`gone` only inside the fixed sentence, `withdrawn` only as `declared withdrawn` or inside an enum value). `allowed_context` says where a banned word is data and
not product wording: ledger text, ledger enum values, the corpora themselves. `lint_cases.py` repeats the design's strings independently and fails if
the file drifts from them.

## Causal parent ids (WP12, appended rows)

Four cases at the end of `cases.json`, ids starting `parents-`, show that an edge follows an explicit id or hash and not equal text. In each, two claims,
rows or source versions carry the same text, name or range and differ only in the id the edge joins on:

| Case | Join checked | What must not be drawn |
| --- | --- | --- |
| `parents-erratum-cites-the-twins-receipt` | `corrected_by`: the receipt hash an erratum cites | a correction joined to a verdict it does not cite |
| `parents-occurrence-row-of-the-twin` | `found_at`: `occurrence.claim_id` | the other claim's row at the same text |
| `parents-copy-needs-derived-from` | `copied_from`: `occurrence.derived_from` | a copy between rows of equal text and range |
| `parents-same-source-name-other-version` | `checked_against`: the source hash | a use of another version that has the same name |

`seen_again` is the one join that rests on equal text, by design: it carries the basis `claim.type+claim.text_sha256`, is labelled "same text hash", and is not a
cause. The Rust audit is `crates/withsay-lineage/tests/parents.rs` (a test for each edge kind that names an id, not for `gap` and `folds`, which name none; three negative cases: equal text in two unrelated sessions, a capped
view, a missing receipt) and the `wp12_` tests of `crates/withsay-cli/tests/lineage.rs`. The lint reads `cases.json` as before.

## Coverage the lint enforces

All 16 node kinds, 9 standings, 17 edge kinds (two cases each), 17 bases, 12 statuses (two cases each; `overview` three), 10 gap codes (two each) plus the
signed-only variant of `no_occurrences`, 24 red-team tags (two each), all 5 chain states and 3 time bases; every edge uses a basis its kind may carry; every
edge endpoint is one of the case's expected nodes; every key points at a real entry (`verdict:3` is entry 3 and a verdict, `act:3` is a strike, undo or
withdraw, `claim:<id>` is a claim in the entries, and so on); no real name, email, absolute path or URL; no banned word outside `entries`, `local` and the
`forbid_*` lists.

Three tags can only be checked in part by a library build: `edited-page` and `recording-drift` (the page is edited after the build; the corpus checks that a
ledger edited after signing is drawn as failed, exit 4), and `exit-0` (a wrapper reading exit 0 as a result; the corpus checks `exit: 0` on documents that hold
a leak or a not-observed result, and that no word of a pass appears). The remaining half is the help text, the header and T11.

## Ambiguities in the design and the reading taken

1. **Gap owners.** The phase-0 fixtures own `files_not_reread` and `other_ledgers` by nobody (one shared node); `never_observed` by the newest check receipt (`gap:never_observed:check:16`), not by the source. Design 4.3 says "owner" without naming it. Followed the fixtures; `undo_result_not_recorded` is owned by the undo act, `no_occurrences` by the claim, `no_check` by the source.
2. **Standing of `never_observed`.** Design 4.5 says `not_tested` is for "the `never_observed` list"; the fixture `source-found.json` gives `not_recorded`. Took 4.5 (`not_tested`). `no_check` and both `no_occurrences` texts are `not_recorded` (4.3 says "is recorded", and 1 item 6 says a trace run is not recorded).
3. **Caps.** 6.3 says the steps apply "until the document is ≤ max-nodes", so folding happens only above the cap and the 12/8/20/5 limits are not applied to small documents. 6.3 step 4 folds checks "per rule" (which suggests leak checks fold) but step 5, 14.2 item 8 and L14 say a leak is never folded. Took "never folded"; leaks stay nodes and only the other rules fold. The rule name inside an aggregate id is `occurrence_cap` and `seen_again_cap` (fixture); `check_cap`, the verdict-chain rule and the per-file rule are not named in the design, so those cases match by prefix (`agg:action:*`, `agg:found:*`). Which 12 occurrences are kept is decided by a hash, so those cases use `counts`.
4. **`folded` counts** members not held, not counting the aggregate node (as in `fixtures/capped.json`: 138 + 32 = 170). T4's "counts plus folded equal the uncapped counts" reads differently if the aggregate is counted.
5. **Status under `--since`** is computed from the whole closure, not only the window. 4.7 says "newest evidence wins" and 6.3 only draws a boundary node.
6. **"struck at N signed locations"**: N counts the locations of the newest strike that is not followed by an undo. After strike, undo, strike, the older strike's locations are still drawn but are not counted.
7. **`seen_again`** runs from the earliest verdict of the claim to each later-index verdict of another session with the same type and text hash. A repeat in the same session, or with another claim type, is not joined. The later verdict is a node; no claim node is made for it. Design 4.6 says the closure holds "every `seen_again` verdict with its session" while `fixtures/claim-struck.json` carries the session only in `fields`: the cases neither require nor forbid a session node for the later verdict (and `claim-struck-full` is therefore not `exact`).
8. **Harness in node ids.** The receipt spec says `claude-code`; `fixtures/claim-struck.json` has `session:claude_code:sess-a1`. The cases avoid dashed harnesses so they do not depend on the spelling.
9. **Local strike rows** build no node: `location` is "built from `locations[]` of a `strike` receipt" only.
10. **Unreadable lines** appear as evidence rows (kind `unreadable`) in every document, whether or not the closure would have reached them.
11. **Hygiene format** is read as `\u{` plus upper-case hex of at least four digits plus `}`; labels cut to 80 characters in total, the ellipsis and `(+N)` included.
12. **`NEVER_OBSERVED`** (nine fixed strings, one holds the word "withdrawn") is drawn as recorded in the receipt, so it is treated as ledger text and exempt from the banned list; T12's scope reads as if it applied. The text of the `never_observed` gap itself ("Route classes this check never sees.") comes from the fixture; design 4.3 gives none.
13. **Overview statement** is not in 4.7; the shape `<N> subjects: <n> claims, <n> sources` is the fixture's. `{n} claims` with n = 1 in the `listed` statement is taken literally from the template.
14. **File subject closure.** "Other files of those claims are folded into one aggregate per claim" is read as covering both stored rows and signed locations on other paths.
15. **`erratum.receipt` as `@N`** and the unreadable-line forms are inventions of this corpus for the fixture builder (LG): the design asks for "predicate JSON" but not for how a receipt names an earlier receipt before any hash exists.
16. **`derived time` tag.** Design 14.2 item 15 and 5 (tag vocabulary) say a node built from inherited or missing time carries the tag; the erratum node in `fixtures/claim-struck.json` (inherited time) has tags `create`, `active` only. The cases `derived-time-*` assert the tag (14.2).
17. **Erratum record status.** Following spec 6.1 ("the full erratum after this action"), `undo` and `withdraw` receipts carry `status: "withdrawn"` and `create` and `strike` carry `active`; the lint enforces it. A builder may read status from the receipt or derive it from the action; both give the same answer here.
18. **Banned list.** `wording.json` keeps T12's list verbatim under `words` and `stems`; the extras taken from design 3 and the "Not claimed" paragraph are under `extra_*`. The words `restored` and `withdrawn` are conditional (design 3), not banned outright.
