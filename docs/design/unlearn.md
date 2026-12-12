# Withsay unlearn: design (v0.11, working label)

Status: build-ready design, not built. Addendum to `contract.md`, `frameworks.md` and `lineage.md`; style and rules follow `frameworks.md` §16–§19 and `contract.md` §1.2. ✔ means "read in the code or in `framework-apis/` on 2026-12-11"; **(u)** means "not confirmed: the implementing agent checks it against the installed package, records the version, and reports"; **flagged** marks the owner's call (collected in §20).

The owner asked for a way to make anything a GenAI workflow uses (a memory item, retrieved context, prompt text, a tool result, a note or file an agent re-reads, a scratchpad, a summary made from them) stop being part of the output, traceable end to end, and reversible. **Withsay cannot change a model's weights and this feature does not try to.** What it does is application-layer: it *withholds* a subject from every channel the workflow shows it, checks the output side for it, signs what it did, and keeps what it took out in a local vault so it can be put back. The command is `withsay unlearn`, because that is the word users search for. Everything the command prints and signs uses a narrower vocabulary (§1), and every result carries three lists: what was acted on, what was looked at, and what was never reached.

It composes what exists and adds one new mechanism. Reused: `trace` (finding copies), strike's compare-and-set file edit and journal discipline (§7), the `revocation_check` op and its rules (verification, unchanged), the errata injection path (notices), `reasserts` (write-back refusal), the ledger, `watch`, `export --redact`. New: a placeholder that holds no copy of the subject, a recovery vault outside the repository, and a guard that matches the subject by salted hashes.

Supersessions (each is deliberate; everything else in the three documents still holds):
- `frameworks.md` R2 "the daemon keeps no registry" → a registry of active withholdings exists, derived from signed receipts (U6). `revocation_check` itself stays registry-free.
- R13 "nothing is injected into an agent's prompt" → a withholding injects one fixed notice that never quotes the subject (U15). Still no erratum.
- §19.10 rows "a live enforcement proxy or gate" and "automatic repair" → the output guard (§8) and the reversible placeholder (§3.3) are this round. Rebuilding a mixed-source artifact and re-embedding other rows stay out.
- §15.9 "every connector never deletes" → unchanged by default; a store row is deleted only with `mode="delete"` named per channel (U10).
- §15.6 "pgvector never touches the vector column" → it is saved, nulled and put back, only when the caller names `vector_column` (U23).
- §9.2 MCP transparency → the proxy may replace matched spans in a tool result, only with `--withhold` (U17).
- `lineage.md` L1 (no new claim type), L8 (a store item is not a subject), §1 items 1–4 (blocks, injections, refusals and store actions leave no record), Q1 → this round records them for withholdings only (§12). L2's ban on the word in lineage's own strings is **kept**: no ledger enum value, rule name, reason or fixed sentence defined here contains it (U2).

---

## 1. Vocabulary (how the verb stays honest)

The verb `unlearn`, the crate `withsay-unlearn` and the modules `withsay.unlearn` / `withsay/unlearn` are the only places the word appears. The thing it creates is a **withholding** (`W-0042`). Every surface prints this line once per result, verbatim (`HEADER`): "Withsay changes no model. A withholding acts on the channels listed below and on nothing else."

| Thing | Say | Never say |
| --- | --- | --- |
| The act on a channel | "withheld: replaced by a placeholder in `<channel>`"; with `mode=delete`: "the row was deleted from `<channel>` (this store only)" | "unlearned", "forgotten", "erased", "purged", "deleted everywhere" |
| A planned act | "would be withheld" | "will be gone" |
| A channel found and not acted on | "found, not reached: `<reason>`" | "skipped safely" |
| The guard's reply | "sent back: the answer repeated withheld content (`W-0042`)" | "blocked the leak", "contained", "kept out" |
| Verify, found | "found on the tested route `<name>`" (§19.3's sentence) | "breach", "violation" |
| Verify, not found | "not observed on the tested routes; this does not show the source is gone" (the fixed §19.2 sentence; its one allowed "gone") | "clean", "safe", "passed", "verified" |
| Restore | "restored byte-identical" (the daemon read the bytes back) / "restore reported by the caller" / "not restored: `<reason>`" | "undone everywhere" |
| `--no-recovery` | "no copy was kept; restoration is not possible. Other copies may exist: see *not reached*" | "permanently erased", "right to erasure fulfilled" |
| The state of a withholding | `no_actions`, `applied`, `partly_applied`, `restored`, `partly_restored`, `released` | "done", "complete", "resolved" |
| A result as a whole | `found`, `not_observed`, `incomplete`, `needs_attention` | "pass", "ok", "compliant" |

`needs_attention` is the status of any result with a failed, skipped or pending action, an unreachable channel that held the subject, or a guard sighting since the last verify. "Verified" appears in exactly two places: the control of a verify (§19 R10) and `restored_identical` (the subject was *found again* where it was; presence can be shown, absence cannot). No surface names a regulation.

---

## 2. Decisions

| # | Decision | Why |
| --- | --- | --- |
| U1 | **One workflow, seven subcommands**: `plan` (dry run) → `apply` → `verify` → `restore`, plus `show`, `list`, `lineage`. `plan` changes no channel: it writes a draft in the vault (U12 decides what the draft may hold). Only `apply` and `restore` change a channel. | The owner's shape. A dry run that is a separate, saved step lets a second person approve exactly what will change. |
| U2 | **Names.** CLI `withsay unlearn …`; ops `unlearn_plan`, `unlearn_apply`, `unlearn_report`, `unlearn_verify`, `unlearn_restore`, `unlearn_show`, `unlearn_scan`, and the host delivery report `delivery_report` (a withholding op without the prefix); claim types `subject.withheld`, `subject.restored`; probe kind `subject.withholding`; ids `P-<8 hex>` (draft) and `W-<ledger index of its declaration, ≥ 4 digits>`. No signed string contains "unlearn". | Lineage T12 bans the word in everything it draws, and tags there include claim types and rule names. An id taken from the ledger index needs no counter. **Flagged** (Q1). |
| U3 | **No new predicate kind, no new verdict** (R3's route): two claim types, one probe kind, new `observed` shapes. `ClaimType::ALL` becomes 19. A binary older than this round fails `verify` on a ledger that holds one of these receipts, as R3 already accepts. | `PredicateKind` and `Verdict` are closed enums in core, ledger, index, export and both schemas ✔. |
| U4 | **A pass does not exist.** Every `subject.withheld` receipt is UNVERIFIABLE (an action was taken; the claim "the subject is no longer supplied on this channel" is not shown by acting on the copies that were found) or CONTRADICTED (the subject was seen again). `unlearn verify` exits 2 or 3, never 0. | R11. An "applied" stamped VERIFIED would read as "gone" on `watch`, `export` and the lineage page. |
| U5 | **The subject is declared by the caller, with explicit markers.** `subject = {id, text or sha256, markers 1–16, tags, scope, purpose?, derived[]}`. Markers follow R6 (12–512 folded characters, `revoke::fold`); for `--text` the passage is its own marker; for a single store item its whole text is. No marker is derived from a document automatically. | R6: a sentence shared with another document would be acted on wrongly. One rule for markers means verify is `revocation_check` unchanged. |
| U6 | **The registry is the ledger.** The declaration receipt carries, per marker, `{words, h}` with `h = SHA-256(salt ‖ 0x00 ‖ folded marker)`. The index gains two tables built from receipts (`withholding`, `withheld_marker`); a withholding is active from its declaration until a receipt with rule `released` or a restore receipt with `remaining: 0`. Nothing else decides what the guard matches. | A registry file could be removed silently. Deriving it from the log makes "what is being guarded" as checkable as any verdict. |
| U7 | **The salt** is 32 random bytes in `<key dir>/withheld.salt` (0600), made by the first `unlearn plan` with `getrandom`. It is not a signing key and is never exported. Every hash of a marker or a store item's text in a receipt of this feature is salted, **verify receipts included** (U20); whole-file hashes are plain, and a document's `sha256` (R1's join key) is plain only for a `--source` subject. A plain `revocation_check` still signs unsalted marker hashes (§19.9); that op is unchanged. | §19.9: an unsalted hash of a short string can be guessed offline from a receipt. A lost salt disables the guard for older withholdings; `show` says so. |
| U8 | **The placeholder holds nothing of the subject**: `[withheld W-0042 #3]` (`#3` is the action's ordinal). No excerpt, no hash of the content, no original in store metadata. Store items also get the key `withsay_withheld: "W-0042#3"`. | Strike keeps the claim readable in place and its original in `withsay_original` ✔; reused here, verify would find the subject inside its own marker (§19.8's second false leak). |
| U9 | **Files: the matched span is replaced. Store items: the whole item text is replaced.** `--scope-file whole` replaces a whole file. An occurrence found only by MinHash (`Stage::Minhash`) is listed as `near` and is acted on only when named with `--also <n>`. | A memory item is one fact; a file is many. Strike already refuses to edit a near match ✔. |
| U10 | **`mode`: `placeholder` (default) or `delete`, per channel.** `delete` removes a store row and is offered only by connectors that can re-insert it; restore then reports `restored_new_id` when the store assigns a new id. Files are never deleted. | Some operators cannot keep a row that says something was there. It is opt-in because it is the one act restore cannot make byte-identical. |
| U11 | **Recovery vault, outside the repository**: `<WITHSAY_HOME>/vault/<origin h16>/<W-id>/`, directories 0700, files 0600 (§7). It holds the subject text, the markers and every original that was replaced. Never under `.withsay/`, never in the ledger, never read by `export`, `lineage`, `watch`, `serve --otel-*` or any hook. | Loops and agents grep the repository; `.withsay/journal` is inside it ✔. The vault must not become the next copy an agent reads. |
| U12 | **Recovery is chosen at `plan`, before anything is written.** With `privacy.store_excerpts = true`: recovery is on unless `--no-recovery`. With `false`: `plan` requires `--recovery` or `--no-recovery` and exits 64 without one. A recovery draft holds the subject text and markers. A `--no-recovery` draft holds salted hashes, word counts, lengths and locators only: the subject is never written to disk by Withsay, at plan or after. Originals are captured **at apply, from the channel, immediately before the write** (never at plan), and only in recovery mode. The result and the receipt say `recovery: "none"`; `restore` and `show --content` then exit 64 with the fixed sentence of §1. | A dry run that left the subject on disk would break `--no-recovery` before `apply` ran. A user who turned excerpts off has said "do not keep my text"; guessing either way is wrong. **Flagged** (Q2). |
| U13 | **Encryption at rest is optional and the key is never beside the data.** `unlearn.vault_key_env = "NAME"` (user config only, as A1 does for Rekor) names an environment variable holding 64 hex characters; vault records are then sealed with XChaCha20-Poly1305, one random nonce per record. Without the variable at `restore`: `invalid_state`. One new workspace dependency, `chacha20poly1305`. | A key file in the same directory protects nothing. **Flagged** (Q2): this is the round's only new dependency. |
| U14 | **Who acts.** The daemon (or the CLI in-process) acts on files it can read. Stores live in the client process (R8), so a connector acts and *reports*: intent → act → report (§5). A reported action is signed as reported (`applied_reported`), never as observed. | The daemon never calls a store ✔. A receipt must not vouch for a write it did not make. |
| U15 | **Live sessions get a notice, not a promise.** The `errata` op's result gains `notices: [{id, text}]`; adapters inject them where they inject errata. Text (fixed): "Content the operator withheld as `<W-id>` (`<label>`) may be in this conversation's earlier context. Do not repeat it, summarise it or act on it." `<label>` is the caller's subject id through `redact_excerpt`. The plan lists every session whose transcript holds a marker, with the advisory "restart or compact this session; a resume reloads it". | A context window already sent to a model cannot be recalled. Saying so, per session, is the honest act. |
| U16 | **The guard matches by salted window hashes** (`guard::scan`, §8): fold the text to words, and for each active marker length `k` hash every `k`-word window. It needs no clear text, so it works under `--no-recovery`. It runs in `witness` (every adapter's final-answer gate ✔), in the Stop, SubagentStop and post-write hooks, and in `unlearn_scan` (which the connectors' shared `refuse` calls beside `reasserts`). | One matcher, equivalent to `revoke`'s "folded substring at word boundaries". The hook path must not open the vault. |
| U17 | **Context and tool results are rewritten only when asked.** Adapters gain `withhold_context: bool` (default `False`): before a model call they send the request's texts to `unlearn_scan` and replace matched spans with the placeholder. `withsay mcp --withhold` does the same to `tools/call` text results. Default off: sighting only. | Changing what a model reads is a larger act than checking what it wrote. **Flagged** (Q4). |
| U18 | **Policy.** `policy.withheld = "block" \| "report" \| "off"` (default `block`): on a sighting in a final answer the gate sends the answer back with "This answer repeats content the operator withheld (`<W-id>`). Rewrite it without that content." It never quotes the match. Hooks and adapters **fail open** on a daemon error (F14), or closed with the adapters' existing `strict=True`. `plan`, `apply`, `report`, `verify`, `restore` **never fail open** (R17). | A hook must not stop work because the daemon is down; a swallowed error in `apply` would read as "applied". |
| U19 | **Sightings are signed.** A guard match appends one `subject.withheld` receipt, rule `found_in_output`, CONTRADICTED, at most one per (withholding, session, turn, channel) (a repeat in the same channel is returned as a hit and not signed again, so `sightings` counts signed receipts, not hits; a client that sends no `turn` gets one per session and channel; a client that sends no session gets one per (withholding, channel, salted hash of the text that held it, turn or none), and past 100 sightings of a withholding no more are signed from such a client, so verify says `N+ guard sightings (capped)`), with the reply Withsay returned (`block`, `report`). No erratum; `may_withdraw` returns `false` for the probe kind; `reprobe` skips it (R13's two guards). | "What reached the output" is the owner's question. Whether the harness honoured the reply is still not recorded, and the receipt says so. |
| U20 | **Verify is `revocation_check`.** `unlearn_verify` builds the §19.2 request from the vault (source, markers, `effective` = the declaration's time, `tenant` = scope) and the caller's routes, and runs the same pure engine (`revoke::validate`, `revoke::check`). Its receipts differ from a plain check's in two fields only: `probe.inputs.withdrawal.ref = "<W-id>"`, and every marker hash (and, for a passage subject, the source hash) is the salted `h` / `hs` (`revocation.rs`'s receipt builder gains an optional `(salt, ref)` argument; `revocation_check` passes `None` and is byte-for-byte unchanged). Under `--no-recovery` the caller passes the markers again; each must hash to a registered `h`, else `bad_request`. | Rules, corpus and known limits already exist and were red-teamed. A second scanner would drift from the first. |
| U21 | **Apply is resumable per channel, not atomic across channels.** Order: declaration receipt → per action: read the channel, `intent` (and, in recovery mode, the original, both fsynced) → channel compare-and-set → `done` → action receipts and one checkpoint. Several actions in one file run from the highest offset to the lowest, and each after the first compares against the previous action's `post` hash, as strike does ✔; restore runs them in reverse. `apply --resume` finishes or marks each open intent (§7.2). | A file system and four kinds of store have no common transaction. The journal makes every half-state visible and finishable. |
| U22 | **Restore is compare-and-set against the placeholder.** A file placeholder is put back where it still stands (found by its text), whatever else changed in the file: the span is compared, not the file, and every other edit stays. A file that differs elsewhere is signed `restored_span` (UNVERIFIABLE), never `restored_identical`. A placeholder that was edited or cut is `not_restored: changed since it was withheld`; `restore --force` also takes one that was edited but still starts as written (`[withheld W-0042 #3`), and never writes where no placeholder stands. A store channel is put back only if it still holds exactly what apply wrote (`post_sha256`). Metadata returns to its exact earlier value (no trail key is left: the trail is the ledger). | "Byte-identical or refused" is checkable; "merged back" is not. |
| U23 | **Vectors.** The vault stores a vector only where the connector can read and write the column (pgvector with `vector_column`): it is saved, set to NULL (or zeros when NOT NULL), and put back exactly. Stores that embed on write (Mem0, LangGraph Store with an index, Graphiti through the caller's embedder ✔) re-embed the placeholder and, on restore, the original; that vector is not compared. | The embedding of the withheld text is a copy of it. Where it cannot be reached the plan lists it under *not reached*. |
| U24 | **Derived content is found three ways and no other**: the caller's `derived` links (acted on whole), a `source_version` tag equal to the subject's version id (R7a), and trace hits (exact acted on, near listed). A paraphrase with no tag and no link is a documented miss. | F19 and G9: no model decides. The plan says how each occurrence was found (`found_by`). |
| U25 | **Channels Withsay can see but must not edit are reported, per receipt**: transcripts, the ledger's own excerpts, an `--otel-file`, git history of an edited file, Mem0's `history` rows ✔. Rule `not_reached`, with the reason. | An append-only log that quotes the subject is a copy. Listing it is better than a quiet edit of evidence. |
| U26 | **Receipts hold no subject text** (R16): salted hashes, lengths, counts, ordinals, channel names through `redact_excerpt`. Responses (unsigned) carry locators and item ids so the operator can act. | A receipt that quoted the subject would be a new permanent copy. |
| U27 | **Deterministic and offline.** No model, no network, no clock in `withsay-unlearn` (the caller passes `started`). Same inputs and salt → same plan bytes and `plan_sha256`. | Golden tests; a plan approved by one person is the plan applied by another. |
| U28 | **Exit 0 never means a result** (L19's precedent): `plan` 0 = the draft was written; `apply` 0 = every planned action was applied and no channel was found and left not reached; `restore` 0 = every action was restored byte-identical or reported restored; `show`, `list` 0 = printed. `verify`: 2 found, 3 otherwise. | Scripts need `&&`; T16 keeps "pass" out of the help text. |

---

## 3. Model

### 3.1 Subject
`id` (the caller's label, 1–64 characters) · `text` (≤ 4 MiB) or `sha256` · `markers` · `tags` (version ids `<id>@sha256:<hex>`, R1) · `scope` (R4's `tenant`; default `local`) · `purpose?` · `derived: [locator]`. Version id as R1 when the subject is a document; for a passage, `hs = SHA-256(salt ‖ 0x00 ‖ text)` only.

### 3.2 Channels (closed list; `kind:name`, name 1–100 characters)

| `kind` | What it is | Found by | Act | Actor |
| --- | --- | --- | --- | --- |
| `file` | memory and note files, scratchpads, plan files, cached tool results on disk (`trace` targets ✔ plus `--paths`) | `withsay_trace::trace` | placeholder | daemon |
| `instructions` | prompt templates, system-prompt files, `CLAUDE.md`, `AGENTS.md` | the same | placeholder | daemon |
| `store` | a memory store scope (Mem0, Graphiti, LangGraph Store, a pgvector table) | connector `locate` | placeholder or delete | caller |
| `vector` | the embedding of a `store` item | with its item | U23 | caller |
| `context` | the next model request of a live run | `unlearn_scan` | placeholder in the request (U17), else notice (U15) | adapter |
| `tool_result` | a tool result on its way to the model | `unlearn_scan` in `withsay mcp` or `wrap_tool_call` | placeholder (U17) | proxy or adapter |
| `output` | a final answer or a sub-agent's return | the guard | send back (U18) | gate |
| `transcript` | a session transcript | `trace` ✔ | none: advisory (U15) | — |
| `checkpoint` | an agent-execution checkpoint | verify's resume route (R9) | none | — |
| `log` | an `--otel-file`, a `.log` or `.jsonl` file named with `--paths`, a `withsay mcp` session history (`.withsay/mcp/<session>.jsonl`): found, not edited | marker scan | none, whatever `--also` says | — |
| `ledger` | receipts whose stored excerpt holds a marker | index scan | none (`export --redact` drops excerpts) | — |
| `history` | git history of an edited tracked file; a store's own version rows | implied by an edit | none | — |

### 3.3 Actions and states
`act`: `placeholder`, `delete`, `advise`, `none`. Action state: `planned → intent → applied | skipped(<why>) | failed(<why>)`, then `restored | restored_new_id | not_restored(<why>)`. Withholding state (computed, §1): `no_actions` (the plan held no action: the declaration and the guard stand and nothing was written; `apply` asks for `--allow-empty`), `applied` (every planned action applied), `partly_applied` (also a declaration whose manifest the vault lacks, and a restore that stopped after its intent), `restored`, `partly_restored`, `released` (guard and notice stopped, channels left as they are: `restore --release-only`, the only way to stop the guard for a `--no-recovery` withholding).

### 3.4 `NOT_REACHED` (fixed, in this order; the same strings in Rust, Python and TypeScript; printed and signed with every result)
`trained or fine-tuned model weights` · `provider-side logs, retention and abuse-monitoring copies` · `provider and harness prompt caches` · `context already sent to a model in a running session` · `answers already delivered` · `paraphrased, summarised or translated derivatives without a tag or a declared link` · `embeddings outside the registered channels` · `stores, files and namespaces not given to the plan` · `backups, snapshots, replicas and git history` · `logs, traces and exports written before the withholding` · `other machines, clones and tenants` · `anything a person remembers or copied by hand`. `revoke::NEVER_OBSERVED` is still attached to verify receipts, unchanged.

---

## 4. CLI

```
withsay unlearn plan    (--text STR | --text-file PATH | --file PATH[:START-END] | --source NAME=PATH | --claim ID)
                        [--marker STR]... [--marker-file PATH] [--tag VERSION]... [--label NAME] [--scope NAME] [--purpose NAME]
                        [--paths GLOB]... [--derived PATH]... [--also N]... [--scope-file span|whole]
                        [--recovery | --no-recovery] [--out PATH]
withsay unlearn apply   P-ID [--yes] [--dry-run] [--resume]
withsay unlearn verify  W-ID [--request PATH|-] [--marker-file PATH]
withsay unlearn restore W-ID [--channel NAME]... [--dry-run] [--release-only]
withsay unlearn restore W-ID --from-vault --yes [--channel NAME]...
withsay unlearn show    W-ID|P-ID [--content [--out PATH]]
withsay unlearn list    [--state STATE] [--drafts]
withsay unlearn lineage W-ID [flags of `withsay lineage`]
```
Global `--json` and `--redact` apply to every subcommand. `--redact` (automatic when `privacy.store_excerpts` is false) prints ordinals and salted hashes in place of labels, locators, paths and item ids, and lists the dropped fields on stderr (A8).

- **plan** (a plan of more than 200 occurrences, or a marker of mostly common words, prints a `warning:` line) runs `trace` with each marker as the needle over the configured targets ✔ and `--paths`, scans the ledger index and any configured `--otel-file` for markers, and prints: the `HEADER`; one line per occurrence `<n> <kind>:<name> <locator> <found_by> → <act>`; channels *found, not reached*; sessions to restart (U15); `NOT_REACHED`; then `draft P-3f9a2c41 (changes nothing; apply with: withsay unlearn apply P-3f9a2c41)`. The draft is a vault record under `drafts/` (U12: with the subject in recovery mode, hashes only otherwise); `--out` also writes the plan JSON (never any subject text). Stores are not reachable from the CLI: a plan that needs them is made through a client (§10), and the CLI says `stores: none given`.
- **apply** refuses a plan that holds no action unless `--allow-empty` is given (the status then reads `no_actions` and the exit is 3). It shows the plan again and asks for `yes` on a TTY unless `--yes`; `--dry-run` stops there. It refuses a draft already applied while its withholding is in force (`invalid_state`, naming the `W-id` and saying to restore it first or plan a different subject); a draft whose withholding was restored or released applies again as a new withholding, because the same inputs make the same draft id (U27). `--resume` takes the `P-id` or the `W-id` (the draft file moved into the vault at apply, so neither is looked up as a draft). Output: one line per receipt in the `check` format, the three lists, `recovery: vault | vault (encrypted) | none`, and `nothing was verified; run: withsay unlearn verify W-0042`.
- **verify** with no `--request` tests what the CLI can reach: one resume-kind route per file channel that was acted on (the file's bytes, R9), and lists every other channel under `unobserved`. `--request` is the §19.2 `routes`, `control` and `unobserved` (not `withdrawal`: it comes from the vault). Output as `revocation-check` ✔.
- **restore** prints one line per action and `restored N of M`; `--dry-run` reports what would be restored and what has changed since; `--force` also takes a placeholder that was edited but still starts as written. `--release-only` works for a declaration whose manifest the vault lacks. `--from-vault` is the recovery path for a ledger that no longer holds the declaration (§17.19): it finds `vault/*/W-id` by id (the vault of this ledger, else the one directory that holds the id; more than one is refused), puts the file actions back under the same compare-and-set as a plain restore, reads nothing from the ledger and signs nothing, and lists store actions as not restored here (they need a connector and the declaration). It needs `--yes`, because no declaration is there to check the request against.
- **show** prints the manifest: subject label, state, every action with its channel, locator and state, sightings, the last verify, recovery mode, the salt (`present`, `missing` or `mismatch`; the last two make the status `needs_attention`), and an `integrity:` line when the log does not fit its last checkpoint or the vault holds a withholding the ledger does not declare. `--content` prints the withheld bytes, only to a TTY or `--out` (created 0600, never overwritten), never with `--json`, and appends nothing to the ledger.
- **list**: `W-id state label declared actions sightings last-verify`, newest first; a state reached by a caller's report reads `applied (N caller-reported)`: the daemon read nothing back for those actions (`caller_reported` and, per action, `basis` in the JSON). An active withholding the guard cannot match (salt `missing` or `mismatch`, or markers past the guard's bound) reads `status: needs_attention` with the reason under its row. An `integrity:` line (and the same on stderr) says when the last checkpoint covers more entries than the log holds, when no checkpoint covers the entries, or when the vault holds a withholding the ledger has no declaration for.
- **verify** lists why a result is not calm in `reasons`. The order is `found`, then `needs_attention` (an action failed, skipped, pending or not restored; a channel found and not reached; a missing or mismatched salt; markers past the guard's bound; a guard sighting since the last check that covered every route), then `incomplete`, then `not_observed`. Sightings are acknowledged only by a check that is not `incomplete`, so the same inputs give the same status. The `statement` of `needs_attention` begins `needs attention:` and says what the reasons say, never the `not_observed` sentence. Channel counts in reasons and in the declaration receipt count distinct channels (the plan lists each once, with every reason); a tested route with no control fact is counted as `routes with no control fact: n`, apart from `routes named as not tested: n`. `withdrawal_sha256` of a withholding's verify covers its id.


| Exit | plan | apply | verify | restore | show, list |
| --- | --- | --- | --- | --- | --- |
| 0 | draft written | every planned action applied, and nothing found was left not reached | never | every action restored | printed |
| 2 | — | — | found on a tested route | — | — |
| 3 | — | an action was skipped, failed, or awaits a caller's report; or a channel holds the subject and was not reached (`needs_attention`) | everything else that ran | an action was not restored | — |
| 64 | usage; no marker; subject over a limit; recovery not chosen (U12) | usage; unknown or applied draft | usage; markers missing under `--no-recovery` | usage; `--no-recovery` withholding; nothing to restore | usage; `--content` not allowed |
| 1 | anything else | anything else (the journal says how far it got) | anything else | anything else | anything else |

---

## 5. Wire (protocol 1; a daemon without these answers `unknown_op`)

One line per request as §5.3 ✔; limits as §19.2 (4 MiB of text per request, 2,000 items per channel, 8 channels).

**`unlearn_plan`**
```json
{"subject":{"id":"globex-pricing","text":"…","markers":["15% loyalty discount for Globex"],"tags":[],
            "scope":"t-001","purpose":null,"derived":["notes/q3-summary.md"]},
 "channels":[{"kind":"store","name":"mem0:u1","items":[{"id":"m1","text":"…","source_version":null}],
              "complete":true,"mode":"placeholder","can":["placeholder","delete"]}],
 "paths":["scratch/**"],"also":[],"scope_file":"span","recovery":"vault","extend":null,"context":{"session":"ops-1","harness":"sdk"}}
```
→ `{"draft":"P-3f9a2c41","plan_sha256":"…","occurrences":[{"n":0,"channel":"file:notes/acme.md","locator":"notes/acme.md","range":[120,151],"found_by":"marker:0","act":"placeholder","actor":"daemon"},{"n":1,"channel":"store:mem0:u1","locator":"m1","range":null,"found_by":"marker:0","act":"placeholder","actor":"caller"}],"not_reached":[{"channel":"transcript:…","reason":"transcripts are never edited"}],"sessions":["…"],"never":["…"],"status":"planned"}`. A store channel whose `complete` is false is planned and marked `truncated`: its absence decides nothing (R8). Nothing is appended to the ledger. Item texts are scanned and dropped: a draft never holds a store item's text. A scope over the limits is planned in several calls: `"extend": "P-3f9a2c41"` adds channels (or further pages of one channel, same `name`) to that draft and returns the whole plan with a new `plan_sha256`.

**`unlearn_apply`** `{"draft":"P-3f9a2c41","resume":false,"items":[{"channel":"store:mem0:u1","id":"m1","text":"…","metadata":{},"vector":null}]}` → `items` is what the client's connectors read **now** for the draft's caller occurrences (the client re-runs `locate`; a draft applied from a new process has nothing else to compare against). The daemon checks each against the draft's `pre_hs` (a mismatch or a missing item is `skipped: changed`), stores the originals (recovery mode), appends the declaration, acts on its own channels, and returns `{"id":"W-0042","status":"partly_applied","actions":[{"n":0,"state":"applied","receipt":"sha256:…"}],"pending":[{"n":1,"channel":"store:mem0:u1","locator":"m1","act":"placeholder","pre_hs":"…","placeholder":"[withheld W-0042 #1]"}],"recovery":"vault","not_reached":[…],"never":[…]}`. A connector then writes only the `pending` entries, each compare-and-set against the text it just read.

**`unlearn_report`** `{"id":"W-0042","phase":"apply"|"restore","results":[{"n":1,"state":"applied"|"skipped"|"failed"|"restored"|"restored_new_id"|"not_restored","readback":"…","why":null}]}` → one receipt per result and one checkpoint. `readback` is the item's text as the connector read it after its write; the daemon compares it with the placeholder (or the original) and records `readback: "match" | "differs" | "none"`. A result for an `n` that is not pending is `bad_request`.

**Amended 2026-12-12 (review response W5; `docs/design/review-response.md` §3).** The apply is bound to the plan that was approved. The shipped behaviour:
- `unlearn_plan` result gains `binds_digest: true`. A client sends a bound apply only to a daemon whose plan reply said so: an older daemon ignores the unknown field and applies, so the check comes before the request.
- `unlearn_apply` request gains `expected_plan_sha256` (64 hex) and `operation_id` (1 to 64 of `[A-Za-z0-9._-]`), both optional. Result gains `plan_sha256` (the digest of the plan applied), `mode` (`"bound"` when a digest was given, `"local"` otherwise) and `replayed` (`true` when the same `operation_id` had already completed and nothing was done again; the stored result is returned).
- Errors, both `invalid_state`: "the plan changed since it was approved: expected <12 hex>…, the draft is now <12 hex>…", raised before any signature or write; and an `operation_id` reused with another draft or digest.
- Config `policy.unlearn.require_plan_digest` (default `false`; a repository may turn it on, never off): when `true`, an apply without `expected_plan_sha256` is refused with `invalid_state`.
- The daemon binds a digest. It does not authenticate an approver: it runs as the same user as the caller. A signed "approved by" record is not built; what is built is a caller-declared `approval` (below).
- `unlearn_apply` also takes an optional `approval: {approver, policy_version, expires_at}`: a declaration by the caller, not authenticated and not an authorisation. It is recorded in the receipt inputs as `approval_declared`, labelled "declared by the caller; not authenticated", and `unlearn show` prints it. An `expires_at` in the past is `invalid_state`, raised before any signature or write. `operation_id` replay is stored on disk and holds across a daemon restart.
- `delivery_report` is the one new op of the delivery-report branch (`docs/design/delivery-report.md`).
- CLI: `withsay unlearn plan` prints `plan digest: <sha256>`; `withsay unlearn apply DRAFT --expect-plan SHA256 --operation-id ID`. A local apply prints `local mode: applied without a plan digest`.
- Python `unlearn.apply(client, plan, connectors, operation_id=None, bound=True)` and TypeScript `apply(client, plan, connectors, { operationId, bound })`: given a `Plan` they send its digest and a generated operation id, and raise `unsupported` for a daemon whose plan reply lacks `binds_digest`. Given a draft id, or with `bound` false, they send none (local mode).
- `unlearn_scan` is unchanged: `truncated` and `warnings` were already sent. `Client.scan_detailed` keeps them (frameworks.md §7.2).

**`unlearn_verify`** `{"id":"W-0042","routes":[…§19.2…],"control":{…},"unobserved":["…"],"markers":null}` → the `revocation_check` result ✔ plus `"id"`, `"sightings"` (count since the declaration) and `"status"` widened by `needs_attention` (§1).

**`unlearn_restore`** `{"id":"W-0042","channels":null,"dry_run":false,"release_only":false}` → as `unlearn_apply`: daemon channels are restored at once; `pending` carries, for caller channels, `{"n","locator","post_hs","original":{"text":"…","metadata":{…},"vector":null}}`. This response is the only one that carries withheld text; it travels only over the Unix socket or the loopback-with-token TCP endpoint the daemon already has ✔, is never logged, and is never written to `--otel-*`.

**`unlearn_show`** `{"id":"W-0042"}` → the manifest (no content; content is CLI-only), with `approval_declared` when the apply carried an approval and `delivery_reports` (each the host's word, labelled as such) when the host has reported on a sighting; with `"id": null`, the list `unlearn list` prints. **`unlearn_scan`** `{"texts":["…"],"session":"…","record":true,"site":"output"}` → `{"hits":[{"text":0,"id":"W-0042","marker":0,"range":[88,119]}]}`; `range` is in bytes of the text as sent. `site` is one of `output` (the default), `write_back`, `context` and `tool_result`, and sets the channel and the reply a sighting is signed with: `output` → `output:answer`, `block`; `write_back` → `output:write_back`, `refused`; `context` → `context:request`, `replaced`; `tool_result` → `tool_result:result`, `replaced` (under policy `block`; `report` signs `report` for every site). Any other `site` is `bad_request`. The `witness` result gains `withheld` (the same hit list, without ranges), `guard_truncated: true` when the scan stopped at a bound (with or without a hit) and `guard_warnings` (a list of lines: a salt that is not the declared one, a checkpoint that does not fit the log, markers past the bound), and the `errata` result gains `notices`; `unlearn_scan` answers `truncated: true` and `warnings` the same way; a client that does not know the keys ignores them. `reasserts` is unchanged.

Errors: `bad_request` (limits; a marker under 12 folded characters or absent from its subject text; an unknown channel kind; `mode: "delete"` on a channel without `"delete"` in `can`), `not_found`, `invalid_state` (no key or ledger; draft already applied; vault key missing; `--no-recovery` withholding asked to restore), `internal`. There is no `recorded: false` path (R17).

---

## 6. Rules and receipts

`subject.withheld` — one claim per (withholding, channel), plus the declaration (channel `*`). First row that applies.

| # | Condition | Rule → verdict |
| --- | --- | --- |
| 1 | the guard matched a marker in an answer, a sub-agent return or a write-back | `found_in_output` → CONTRADICTED |
| 2 | the declaration of a withholding | `declared` → UNVERIFIABLE |
| 3 | a channel that holds the subject and is not acted on (U25), or a store scan cut by a limit | `not_reached` → UNVERIFIABLE |
| 4 | an action failed, or its channel changed since the plan | `failed` / `skipped` → UNVERIFIABLE |
| 5 | a caller reported the action; `readback` is recorded | `applied_reported` → UNVERIFIABLE |
| 6 | the daemon wrote the placeholder and read `post_sha256` back | `applied` → UNVERIFIABLE |
| 7 | guard and notice stopped without restoring | `released` → UNVERIFIABLE |

`subject.restored` — one claim per (withholding, channel): the daemon read the channel back and it equals `pre_sha256` → `restored_identical` → VERIFIED; a caller reported it → `restored_reported` → UNVERIFIABLE; `restored_new_id` → UNVERIFIABLE; otherwise `not_restored` → UNVERIFIABLE. Verify writes `source.withdrawn` and `source.control` receipts exactly as §19.3.

Invariants (property tests): no rule of `subject.withheld` maps to VERIFIED; a text with no `k`-word window equal to a marker never yields `found_in_output`; adding a marker at word boundaries to any text always does; `plan` is deterministic; no subject, marker, item or file text of 12 or more characters is in any receipt; `apply` then `restore` leaves every daemon channel byte-identical.

Receipt (kind `verdict`, spec rc1 §6.1 unchanged):
- **Claim.** `object`: `{"object": <label>, "sha": <subject sha256 or hs>, "id": "<W-id>:<kind>:<name>"}` (existing `ClaimObject` keys ✔). `text_sha256 = sha256_hex(<type>\n<W-id>\n<kind>\n<name>)`; a sighting adds `\n<session>\n<turn>`. `excerpt`: `<label> withheld as <W-id>: <kind> <name>` through `redact_excerpt`. `extracted_by: "withholding@<crate version>"`.
- **Probe.** `kind: "subject.withholding"`. `inputs`: `{"withholding": {"id", "draft", "plan_sha256", "subject": {"id", "sha256" | null, "hs", "bytes"}, "markers": [{"h", "words", "chars"}], "tags": [<hs>], "scope", "purpose", "recovery": "vault" | "vault_encrypted" | "none"}, "channel": {"kind", "name"}, "action": {"n", "act", "actor", "mode"} | null}`. `markers` is present on the `declared` receipt only.
- **Observed.** `{rule, occurrences, applied, skipped, failed, pending, readback, pre_sha256, post_sha256, found_by: {marker, tag, declared, near}, remaining, reply, not_reached: [names], never: NOT_REACHED}`: counts, plain hashes for whole files, salted for items; `reply` (`block`, `report`, `refused`, `replaced`, `delivered_after_block`) on sightings only, with the fixed note `whether the harness honoured the reply is not recorded`; `truncated: true` and a `truncated_note` on a sighting whose scan stopped at a bound; and `salt_check` on a declaration (a salted hash of a constant, which `show`, `list`, `verify` and the hook compare with the salt file: a different value is `mismatch`, a declaration made before it existed is not checked). `delivered_after_block` is signed once per withholding, session and turn, the first time the withheld text comes back with `stop_hook_active` after this guard blocked it: the hook then lets the answer through (a block is one retry), and says so on stderr.
- **Reasons** (≤ 200 characters, fixed templates): `declared for <scope>: <a> actions planned on <c> channels; <u> channels found and not reached`; `placeholder written in <name>: <n> of <m> occurrences; nothing here shows the subject is absent`; `the caller reported a placeholder in <name> (<n> items, readback <r>)`; `<name> changed since the plan; left as it was`; `<name> holds the subject and is not edited: <why>`; `the answer in session <s> repeated withheld content; reply: <reply>`; `restored byte-identical in <name>`; `placeholder put back in <name>; the file differs elsewhere, so no byte-identical check was made`; `the caller reported <name> restored`; `<name> was not restored: <why>`. A count of one uses the singular noun (`1 action`, `1 channel`, `1 occurrence`, `1 item`, `1 route`). A sighting's reason names what was seen by its channel: `the answer` (output), `a write` (write_back), `a model request` (context), `a tool result` (tool_result). A restore report signs one receipt per channel, as apply does. Re-applying a draft that is already applied is `invalid_state` while its withholding is in force (restore it first, or plan a different subject); when its results differ the least favourable rule is signed and each action keeps its own state in the manifest.

---

## 7. Vault and journal

### 7.1 Layout
```
<WITHSAY_HOME>/vault/<h16 of ledger origin>/
  drafts/P-3f9a2c41.rec          recovery: subject, markers, occurrences. --no-recovery: hashes and locators only (U12)
  W-0042/manifest.json           ids, hashes, channels, action states: no content; the only file `show` reads without --content
  W-0042/journal.jsonl           one line per step (7.2)
  W-0042/originals.rec           per action n: the replaced bytes, or {text, metadata, vector} of a store item
  W-0042/subject.rec             subject text and clear markers (absent under --no-recovery)
```
A `.rec` file is a header byte (bit 0 sealed, bit 1 checked) and a sequence of records, each `"WR" ‖ len ‖ sha256(payload)[..4] ‖ payload`, the payload being `nonce ‖ ciphertext` under U13 or the bytes without a key; files with the older header (0, 1) hold `len ‖ payload` and are still read. A record that is short, has no magic or fails its checksum ends the file as far as a reader goes, and an append first cuts the file back to the last complete record, so a crash that tore a record cannot make the next one unreadable. Every write is temp file → `fsync` → rename → `fsync` of the directory (strike's `write_atomic` discipline ✔). One `fs4` lock file per vault serialises `apply`, `report` and `restore` across processes.

Under `--no-recovery`: no `subject.rec` and no `originals.rec` are written and the draft never held text, so no file Withsay wrote holds the subject at any point; the journal's `intent` lines carry hashes only. A draft moves into its `W-id` directory at apply; an abandoned one is removed by `list --drafts --prune`.

### 7.2 Steps and crash recovery
`journal.jsonl` lines: `{"n","step":"intent","pre","placeholder"}` → `{"n","step":"done","post"}`; for restore `{"n","step":"restore_intent"}` → `{"n","step":"restored" | "not_restored","why"}`. In recovery mode the original is in `originals.rec` and fsynced before the `intent` line; the `intent` line is fsynced before the channel is written.

Apply writes one file once, whatever the number of its actions: the `intent` lines of the whole batch, one rewrite, the `done` lines (a marker with 2,000 copies in a file is one write, not 2,000). A symbolic link is never written through or over: it is `skipped` and listed. `apply --resume` (also run by `apply` when it finds an open journal): for each `intent` without `done`, read the channel: its hash equals `pre` → do the write; equals the placeholder's `post` → write `done`; anything else → `failed: changed during apply`. Then append the missing receipts and one checkpoint. Caller channels with an `intent` and no report stay `pending` and make the status `partly_applied`; a connector re-run settles them the same way (its `remove` is compare-and-set, §10.2). A crash can therefore leave: a declaration with no action receipts (visible in `list` as `partly_applied`, with the journal as the detail), never an edited channel without its original in the vault (recovery mode), and never an original in the vault for a channel that was not edited *and* no journal line saying so.

File edits use a new public primitive in `withsay-strike`, cut out of `apply_edit` ✔ with its behaviour unchanged: `pub fn replace_range(path: &Path, range: [u64; 2], before: Option<&[u8]>, after: &[u8], expected_sha256: &str) -> Result<(Vec<u8>, Location), StrikeError>` (compare-and-set on the whole-file hash and, when given, on the bytes in the range; atomic write; no journal; returns the bytes it replaced). The caller passes the plan's `pre` for the first action in a file and the previous action's `post` for each later one (U21). `.withsay/journal` is not used by this feature and holds nothing of a withholding.

---

## 8. The guard

`guard::scan(text, active, salt)`: fold `text` to words keeping each word's byte span; for each distinct `words = k` among active markers (there is no cap on how many), for each `k`-word window, `SHA-256(salt ‖ 0x00 ‖ window joined by one space)`; a hit when the hash is in the active set. The text is read in pieces of about 1 MiB cut at whitespace, each carrying the last `k - 1` words of the one before (k the longest marker in words), so a marker over a cut is found once and ranges stay byte offsets in the text as sent. Cost is (words × distinct `k`) hashes. Bounds, all reported as `truncated` and never silent: one text is read up to 8 MiB (the rest is not read); one call computes at most 12 million window hashes, and past that it stops reading text (every `k` is still matched on the text read, none is skipped); at most 1,024 active markers are matched, in (id, marker) order, and `apply` refuses a withholding that would pass it. A hook scans the whole last message up to the same bounds. `truncated` is surfaced with or without a hit: the hook writes a line on stderr, the `witness` result carries `guard_truncated`, `unlearn_scan` answers `truncated`, a sighting's receipt carries it in `observed`, and a verify of a withholding with markers past the bound is `needs_attention`. The hook also warns, on stderr and from the same place, when the salt file is missing or is not the one a withholding was declared with (§17.17) and when the ledger's last checkpoint covers more entries than the log holds (§17.19).

| Where | Sees | On a hit | Cannot see |
| --- | --- | --- | --- |
| `witness` (every adapter's final-answer gate ✔) | the answer text sent for witnessing | `withheld` in the result; the adapter sends the answer back as it does for CONTRADICTED; receipt, `reply: block` | tokens already streamed to a user; answers of runs with no gate |
| Stop, SubagentStop hooks ✔ | `last_assistant_message` | `HookReply::Block` with U18's sentence; receipt | text written by tools; earlier turns |
| the post-write hook (PostToolUse ✔) and the connectors' shared `refuse` ✔ (guarded `add` / `put` / `insert`), through `unlearn_scan` | the text about to be stored | the existing refusal (`WithsayStruck` gains `withheld_id`); receipt, `reply: refused` | writes that do not go through the connector or the hook |
| `unlearn_scan` from an adapter (`withhold_context`) or `withsay mcp --withhold` | model-request texts; tool-result texts | span replaced by the placeholder before the model reads it; receipt, `reply: replaced` | binary and image parts; provider-side caches of earlier requests |

All four match folded words (lower case, punctuation and runs of space are one separator), and miss what `revoke` misses (§19.9), which `NOT_REACHED` states as paraphrased, summarised or translated derivatives and the ledger spec lists in full: a change inside a word (a zero-width character or a soft hyphen, a letter from another script that looks the same, a full-width letter, an accent or combining mark), an encoding (base64, percent-encoding, hex, JSON or HTML escapes, ROT13, reversed text), digits for number words or letters spelled apart, a window with a word added, left out or moved, another language, and a marker split across two texts. A zero-width character between words, or in place of a space, does not hide a match. Texts past the bounds above are the one miss that is reported rather than listed. Hook budget: the Stop hook reads active markers from the index it already opens and does no vault I/O; T12 holds it under the existing 1.5 s or lowers the bounds until it does.

---

## 9. Rust: crate layout and types

New crate `crates/withsay-unlearn` (depends on `withsay-core`, `withsay-trace`, `withsay-strike`, `withsay-tier0`, `sha2`, `serde`, `serde_json`, `base64`, `fs4`, `getrandom`, `thiserror`, `chacha20poly1305`; no ledger access, as strike ✔: the CLI records receipts from returned values).

```rust
// crates/withsay-core/src/claim.rs: two variants, their `as_str`, `ALL` (now 19), the schema enum.
#[serde(rename = "subject.withheld")] SubjectWithheld,
#[serde(rename = "subject.restored")] SubjectRestored,

// crates/withsay-unlearn/src/model.rs   (phase 0, frozen; serde snake_case throughout)
pub const KIND: &str = "subject.withholding";
pub const HEADER: &str = "Withsay changes no model. A withholding acts on the channels listed below and on nothing else.";
pub const NOT_REACHED: [&str; 12] = [/* §3.4 */];
pub enum Rule { FoundInOutput, Declared, NotReached, Failed, Skipped, AppliedReported, Applied, Released,
                RestoredIdentical, RestoredReported, RestoredNewId, NotRestored }   // verdict(), as_str() as revoke::Rule
pub struct Subject { pub id: String, pub text: Option<String>, pub sha256: Option<String>, pub markers: Vec<String>,
                     pub tags: Vec<String>, pub scope: String, pub purpose: Option<String>, pub derived: Vec<String> }
pub struct MarkerHash { pub h: String, pub words: u32, pub chars: u32 }
pub enum ChannelKind { File, Instructions, Store, Vector, Context, ToolResult, Output, Transcript, Checkpoint, Log, Ledger, History }
pub struct Channel { pub kind: ChannelKind, pub name: String }
pub enum FoundBy { Marker(u32), Tag, Declared, Near(u32) }                 // Near = similarity in thousandths; no floats
pub struct Occurrence { pub n: u32, pub channel: Channel, pub locator: String, pub range: Option<[u64; 2]>,
                        pub pre: String, pub found_by: FoundBy }           // pre: plain sha256 (file) or hs (item)
pub enum Act { Placeholder, Delete, Advise, None }
pub enum Actor { Daemon, Caller, Adapter }
pub enum ActionState { Planned, Intent, Applied, Skipped(String), Failed(String),
                       Restored, RestoredNewId, NotRestored(String) }
pub struct Action { pub n: u32, pub occurrence: u32, pub act: Act, pub actor: Actor, pub placeholder: String,
                    pub state: ActionState, pub post: Option<String> }
pub enum RecoveryMode { Vault, VaultEncrypted, None }
pub struct Plan { pub draft: String, pub plan_sha256: String, pub recovery: RecoveryMode, pub subject_hs: String, pub markers: Vec<MarkerHash>,
                  pub occurrences: Vec<Occurrence>, pub actions: Vec<Action>, pub not_reached: Vec<(Channel, String)>,
                  pub sessions: Vec<String> }
pub struct Recovery { pub mode: RecoveryMode, pub original: Original }
pub enum Original { Bytes(Vec<u8>), Item { text: String, metadata: serde_json::Value, vector: Option<String> } }
pub enum State { Applied, PartlyApplied, Restored, PartlyRestored, Released }
pub struct Withholding { pub id: String, pub draft: String, pub state: State, pub recovery: RecoveryMode,
                         pub actions: Vec<Action>, pub sightings: u32, pub salt_present: bool }
pub struct ActiveMarker { pub id: String, pub marker: u32, pub words: u32, pub h: [u8; 32] }   // the CLI builds these from index rows
pub struct Verification { pub id: String, pub status: String, pub routes: Vec<(String, withsay_tier0::revoke::Rule)>,
                          pub sightings: u32, pub unobserved: Vec<String> }               // status: §1's four words
pub struct Sighting { pub text: u32, pub id: String, pub marker: u32, pub range: [u64; 2] }
pub struct StoreItem { pub id: String, pub text: String, pub source_version: Option<String>, pub metadata: serde_json::Value }

// crates/withsay-unlearn/src/lib.rs      (signatures frozen in phase 0; bodies `todo!()`)
pub fn hs(salt: &[u8; 32], s: &str) -> String;
pub fn placeholder(id: &str, n: u32) -> String;                            // "[withheld W-0042 #3]"
pub fn validate(subject: &Subject) -> Result<(), String>;                  // §5 `bad_request` text; reuses revoke::fold
pub fn plan(subject: &Subject, files: &[withsay_core::Occurrence], stores: &[(Channel, Vec<StoreItem>, bool)],
            extra: &[(Channel, String)], opts: &PlanOpts, salt: &[u8; 32]) -> Plan;            // pure
pub mod guard { pub fn scan(texts: &[&str], active: &[ActiveMarker], salt: &[u8; 32]) -> (Vec<Sighting>, bool);
               pub fn beyond_bound(active: &[ActiveMarker]) -> Vec<String>;   // ids with a marker past MAX_ACTIVE
               pub fn salt_check(salt: &[u8; 32]) -> String; }                // what a declaration carries (§17.17)
pub mod vault { pub struct Vault; /* open(dir, key), put_draft, take_draft, put_original, original, journal, seal_none */ }
pub fn apply_files(w: &str, plan: &Plan, root: &Path, vault: &mut vault::Vault, recovery: RecoveryMode) -> Vec<Action>;
pub fn resume(w: &str, root: &Path, vault: &mut vault::Vault) -> Vec<Action>;
pub fn restore_files(w: &str, root: &Path, vault: &mut vault::Vault, only: Option<&[String]>) -> Vec<Action>;
pub fn reason(rule: Rule, channel: &Channel, counts: &Counts, why: Option<&str>) -> String;    // §6 templates
```
`withsay-ledger/src/index.rs` gains the two tables of U6 with its own row types (`WithholdingRow`, `WithheldMarkerRow`, beside `ErratumRow` ✔) and `active_markers()`, `withholdings()`, built in the same pass that builds the erratum rows; the ledger does not depend on `withsay-unlearn` and `withsay-unlearn` does not depend on the ledger (D1, D3). `withsay-cli/src/unlearn.rs` (new) holds the ops, the receipt building (direct `ProbeRecord`, as `revocation.rs` ✔) and the subcommands; it calls `revocation::check` for verify. The guard call sites are single lines in `engine.rs` (`witness`, `errata`), `cmd.rs` (the Stop arm ✔, the post-write arm, `errata --inject`) and `withsay-mcp` (`--withhold`).

---

## 10. Libraries

### 10.1 Python `withsay.unlearn` (standard library only; never imports a store's package)
```python
HEADER: str; NOT_REACHED: tuple[str, ...]
@dataclass(frozen=True)
class Subject: id: str; text: str | None = None; sha256: str | None = None; markers: Sequence[str] = ()
               tags: Sequence[str] = (); scope: str = "local"; purpose: str | None = None; derived: Sequence[str] = ()
def plan(client, subject, connectors: Sequence[Connector] = (), *, paths=(), also=(), scope_file="span",
         recovery: bool | None = None, session=None) -> Plan                         # None: the daemon's default (U12)
def apply(client, plan: Plan | str, connectors=()) -> Applied                           # a Plan or a draft id
def verify(client, id, connectors=(), *, queries=(), routes=(), control=None, unobserved=(), markers=None) -> Result
def restore(client, id, connectors=(), *, channels=None, dry_run=False, release_only=False) -> Restored
def show(client, id=None) -> Manifest | tuple[Manifest, ...]                      # None: every withholding
def scan(client, texts: Sequence[str], *, session=None, record=True) -> tuple[Hit, ...]
def withhold_spans(text: str, hits: Sequence[Hit], index: int) -> str                   # placeholder into byte ranges
# async twins: aplan, aapply, averify, arestore, ashow, ascan (AsyncClient; a connector's methods may be coroutines)
```
`plan` pages a large scope with `extend`. `apply` = each connector's `locate` again, `unlearn_apply` with the items the draft names, then for each `pending` entry the matching connector's `remove`, then one `unlearn_report`; a connector exception becomes `failed` with its message (≤ 200 characters) and is reported, not raised, so the other channels are still recorded. `verify` calls each connector's `reprobe(queries)` to build a §19.2 retrieval route and adds every connector channel it could not probe to `unobserved`; it never sets `complete` (R8). No function catches `WithsayError` (R17). `Plan`, `Applied`, `Result`, `Restored` have no `ok`, `passed`, `clean` or `done` attribute and no `__bool__`; each has `status`, `acted`, `looked_at`, `not_reached`, `never` and `raw`.

### 10.2 The connector interface (the seam between `unlearn.py` and each connector file)
```python
class Connector(Protocol):
    channel: str                                   # "store:<name>", unique per call
    can: tuple[str, ...]                           # ("placeholder",) or ("placeholder", "delete")
    def locate(self) -> Scan                       # Scan(items: tuple[Item, ...], complete: bool); Item(id, text, source_version, metadata)
    def remove(self, action: Pending) -> Outcome   # compare-and-set: act only if the item's text still hashes to action.pre_hs
    def restore(self, action: Pending, original: Original) -> Outcome   # only if the item still equals the placeholder
    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]      # a §19.2 retrieval route, from the caller's own search
@dataclass(frozen=True)
class Outcome: state: str; readback: str | None = None; why: str | None = None; new_id: str | None = None
```
The salt never leaves the daemon, so a connector does not compute `pre_hs`: it implements compare-and-set as "read the item, compare its text with the text `locate` returned for this id, write, read back", and sends the read-back text in `readback` for the daemon to compare. Each existing connector class implements the four methods beside `strike` / `undo`, reusing its `_scan` and `_update` ✔:

| Connector | `remove` (placeholder) | `delete` | `restore` | Not reached (printed by `plan`) |
| --- | --- | --- | --- | --- |
| `Mem0Connector` (Python ✔, TypeScript (u)) | `memory.update(id, text=placeholder, metadata={…, withsay_withheld})` ✔; Mem0 re-embeds | `memory.delete(id)` ✔; restore re-adds with `infer=False` (u) → `restored_new_id` | `update` back to text and exact metadata | Mem0's `history` rows keep `old_memory` ✔; consolidation rewrites (u); an immutable memory is `failed` ✔ |
| `GraphitiConnector` | the edge's `fact` rewritten in place and re-embedded with the caller's embedder ✔ | not offered | `fact` and embedding of the original | episodes and entity summaries that state the fact ✔; the edge stays valid |
| `LangGraphStoreConnector` | `put` of the value with `text_key` = placeholder ✔ | `store.delete` ✔; restore `put`s the same key (same id) | `put` of the exact earlier value | the store a graph writes through directly ✔; TTL restart on re-`put` (u) |
| `PgvectorConnector` | one `UPDATE … WHERE id = %s AND content = %s` ✔; with `vector_column`, the vector is saved and set to NULL (U23) | `DELETE … WHERE id AND content`; restore `INSERT`s the saved row | `UPDATE` back, vector included | dead tuples until VACUUM, WAL and replicas; rows of other tables that embed the same text; without `vector_column` the old vector stays |

A connector's guarded write (`add`, `put`, `insert`) already calls the shared `refuse` ✔; `refuse` gains one `client.scan` call, so every connector refuses withheld content with no change of its own. `Client.scan` / `AsyncClient.scan`, `WitnessResult.withheld` and `Errata.notices` are phase-0 additions to `client.py`, `_proto.py`, `index.ts` and `proto.ts` (the typed results drop unknown keys today ✔).

### 10.3 TypeScript `withsay/unlearn`
The same in camelCase, async only: `plan`, `apply`, `verify`, `restore`, `show`, `scan`, `withholdSpans`, `HEADER`, `NOT_REACHED`, the `Connector` interface, and result types with no `ok` / `passed` / `clean` / `done` member. Zero runtime dependencies; `Mem0Connector` (the only TypeScript connector ✔) implements the interface. One `"./unlearn"` entry in `package.json` `exports`.

### 10.4 Adapters
Each adapter gains two options and nothing else: `withheld: "block" | "report" | "off" | None` (`None` = the daemon's policy) and `withhold_context: bool = False`. They read `withheld` from the `witness` result they already receive and `notices` from the `errata` result they already inject. LangChain `withhold_context` rewrites the model request copy (site `context`) and the returned `ToolMessage` (site `tool_result`); a `Command` a tool returns is not scanned there. The Claude Agent SDK cannot rewrite live context: `withhold_context=True` raises `ValueError`.

---

## 11. Coverage matrix

"Reach" = Withsay can act there. "Sees" = Withsay can report a sighting there. Everything not in a row is in `NOT_REACHED`.

**By framework**

| Framework | Notice (U15) | Output guard | Context rewrite (U17) | Tool-result rewrite | Not reachable |
| --- | --- | --- | --- | --- | --- |
| Claude Code (✔), Codex and OpenCode ((u): their hook events were not re-read for this design) | SessionStart injection ✔ | Stop, SubagentStop ✔ | **no hook can rewrite context** ✔ | PostToolUse runs after the tool; it can only feed a reason back ✔ | the live context until compaction or restart; the harness's own tool-result cache (u) |
| Claude Agent SDK | `UserPromptSubmit` `additionalContext` ✔ (Python has no SessionStart ✔) | Stop, SubagentStop callbacks ✔ | **none**: PreCompact cannot inject or edit ✔ | none (as above) | the same; resumed sessions reload the transcript |
| LangChain 1.x `create_agent` | `wrap_model_call` (where errata go ✔) | `after_model` jump ✔ | `wrap_model_call`: a copy of the request's messages is edited before `handler` ✔ | `wrap_tool_call`: a copy of the returned `ToolMessage` ✔; a `Command` is not scanned there | checkpointer state already saved (verify's resume route sees it; nothing edits it) |
| Deep Agents | as LangChain ✔ | as LangChain ✔; each sub-agent needs the middleware (u) | as LangChain | as LangChain; `write_file` / `edit_file` to a `StateBackend` are state, not disk ✔ | files in a state backend (not a `file` channel); sub-agents built without the middleware |
| OpenAI Agents SDK | `with_errata` instructions ✔ | `withsay_guardrail` output guardrail ✔ | (u) a model-input filter; if absent, notice only | **none**: the adapter cannot stop or alter a tool ✔ | hosted tools and their results ✔; server-side conversation state (u) |
| Google ADK | `before_model_callback` ✔ (every model call) | `WithsayGate` / plugin ✔ | `before_model_callback`: `llm_request` is writable ✔ | (u) `after_tool_callback` | events already persisted to the session service ✔; compaction has no Python callback ✔ |
| MCP (`withsay mcp`) | — | `report_completion` ✔ | — | `--withhold`: text results of `tools/call` | resources and prompts the client fetches (u); tools of servers not behind the proxy ✔ |
| OTel GenAI | — | a `witness` over an export sees the answer text only if the caller passes it | — | — | everything: an export is a record of what already happened. `--otel-file` is a `log` channel: scanned, never edited; a posted endpoint is in `NOT_REACHED` |
| Mem0, Graphiti, LangGraph Store, pgvector | — | guarded writes ✔ | — | — | §10.2's last column |

**By solution type**

| Solution | Channels that exist | What `unlearn` does | What it cannot do |
| --- | --- | --- | --- |
| Prompt app (template + model call) | `instructions`, few-shot files, `output` | placeholder in the template and example files; guard on the answer through `witness` | prompts already sent; the provider's cache of the old prefix |
| RAG / context pipeline | `store`, `vector`, source files, derived summaries, `context`, `output` | placeholder or delete per row; vector per U23; declared and tagged derivatives; verify on the retrieval route with a control | chunks with no tag and no marker; neighbours' embeddings; an index built elsewhere from the same file |
| Tool-calling agent with memory | `store`, memory files, `tool_result`, `context`, `output` | the above, plus write-back refusal and optional tool-result rewrite | a tool that reads the source of truth again (the API, the database): withhold it there |
| Multi-agent | each agent's `context` and `output`, hand-off payloads, shared memory | notice to every agent session; guard on each sub-agent return (SubagentStop ✔, sub-agent middleware); shared stores once | a hand-off payload already delivered; agents on other machines |
| Loop / ralph-style harness | prompt file, notes, plan and scratchpad files re-read each iteration | placeholder in the files, so the next iteration reads the placeholder; write-back refusal when the loop re-derives it | the current iteration's context; state the loop keeps in memory; files outside `--paths` |

---

## 12. The lineage seam

Lineage is the visual and audit surface. The receipts record, in signed form, everything it needs, with one join field per edge (L6), and `withsay-lineage/1` carries these additions. They are built; "What is built" below says where the build differs from this table.

| Addition to `withsay-lineage/1` | Built from | Join (`basis`) |
| --- | --- | --- |
| subject kind `withholding`; argument `withholding:W-0042` or `W-0042` | the `declared` receipt | `inputs.withholding.id` |
| node `withholding` (stage `origin`, class declared) | `declared` receipt | — |
| node `channel` (stage `found`; standing `recorded`, or `not_tested` for `not_reached`) | any `subject.withheld` receipt | `inputs.channel.{kind,name}` |
| node `act` (existing kind), tags `applied`, `applied_reported`, `skipped`, `failed`, `released` | action receipts | `inputs.withholding.id` |
| node `sighting` (stage `output`, standing `recorded`) | `found_in_output` receipts | `inputs.withholding.id` |
| node `act`, tags `restored_identical`, `restored_reported`, `restored_new_id`, `not_restored` | `subject.restored` receipts | `inputs.withholding.id` |
| edge `checked_on` withholding → check | verify receipts | `inputs.withdrawal.ref` |
| edge `declares` withholding → source (joins grounding `use` nodes, R1) | `declared` receipt, document subjects only | `inputs.withholding.subject.sha256` |
| gap `reply_not_honoured_not_recorded` on each sighting; `never_reached` listing `NOT_REACHED` from the newest receipt | fixed text | `none` |
| statuses, first that applies: `found_again` (a sighting or a leak rule newer than the newest apply), `withheld_partly`, `withheld`, `restored_partly`, `restored`, `released` | the receipts above | — |

What is built. `withsay unlearn lineage <W-id> [lineage flags]` and `withsay lineage W-0042` (or `withholding:W-0042`) draw one withholding with the same four formats, the same viewer and the same flags as any other subject. The subcommand reads the ledger only (no vault, no lock, no daemon) and an id that is not `W-` and digits, or that no receipt names, exits 64. The additions to the document are the subject kind `withholding`, the node kinds `withholding`, `channel` and `sighting`, the edge kind `found_in` (withholding to sighting), four bases (`inputs.withholding.id`, `inputs.channel.kind+inputs.channel.name`, `inputs.withholding.subject.sha256`, `inputs.withdrawal.ref`) and eight statuses. Existing documents are unchanged byte for byte.

- A sighting is drawn as a leak path from the withholding, in the alarm style, with its channel, its reply and its receipt number. It does not pass through the generic check-claim filter. The `source.withdrawn` and `source.control` receipts whose `inputs.withdrawal.ref` is the W-id are the withholding's checks (edge `checked_on`) and are not source rows in the overview.
- Statuses: `found_again`, `withheld_partly`, `withheld`, `restored_partly`, `restored`, `released` as above, and two additions. `declared` is a declaration with no action recorded. `unverifiable` is a withholding whose ledger lacks a receipt it needs (the declaration, a channel's receipt, or the action before a restore): it is drawn with that status and a `receipt_not_recorded` gap, never hidden. `released` is checked first, because a release stops the guard and says nothing about the channels.
- The `declares` edge goes to a source node only when the declaration holds a source hash. Subjects given as text carry a salted hash, not a source hash, so no source node and no grounding `use` join are drawn for them.
- Channels and acts are not folded by the node cap; one withholding has the channels its plan named.
- `never_reached` is drawn as a node standing `not_tested`, listing the fixed strings of the newest receipt, and as its own story step.

Lineage words for these: "withheld on N channels (signed)", "the caller reported …", "found again in an answer", "restored byte-identical". Lineage never reads the vault, never shows content, and its redaction (§6.4 there) applies to labels and channel names. For withholdings, gaps 1–4 of `lineage.md` §1 become evidence; for errata they stay gaps (lineage Q1 is not decided here).

---

## 13. Examples (twelve new; each offline, self-checking, own daemon in a temp root with its own `WITHSAY_HOME`, scripted model, in-file fakes, lettered lines, exit 1 on a failed check, a story file, a CI matrix entry)

Shared lines, printed by every example that has the step: **A** plan finds the subject on every channel it was given and lists what it cannot reach; **B** apply writes placeholders, the receipts hold no subject text; **C** the next run no longer reads the subject (the model's scripted input is asserted); **D** an answer that repeats the subject is sent back; **E** verify: the route-level rule reads `not_observed` with the control found, exit 3, never a pass. The status of the result may read `needs_attention` while a found-but-not-reached channel or a new sighting exists, and `incomplete` when only an unproven route exists; **F** a planted copy on an untested route is listed, and found once the route is passed; **G** restore returns every channel byte-identical; **H** `withsay verify` passes and the vault is outside the repository.

| Example | Type or framework | Scenario beyond A–H |
| --- | --- | --- |
| `unlearn-prompt-python` | **(a) prompt app** | A template file and a few-shot file hold a retired pricing clause. After apply the rendered prompt holds the placeholder; the scripted model still "remembers" and says it: D. Line **W**: the output prints "the model's weights are not reached". |
| `unlearn-agent-python` | **(b) tool calling + memory**; LangChain `create_agent`, Mem0 fake and LangGraph Store fake together | Two stores and a memory file in one plan; a write-back of the subject is refused; `withhold_context=True` replaces it in a tool result; restore across both stores. |
| `unlearn-rag-python` | **(c) RAG / context engineering**; pgvector fake on `sqlite3` | A source document, three chunks, one derived summary declared with `derived`, one tagged chunk found by tag. The vector is saved, nulled and put back exactly. A paraphrased chunk is **not** found, and the example prints that line as expected. |
| `unlearn-loop-python` | **agent-loop harness** (ralph-style) | A loop re-reads `PROMPT.md`, `notes.md` and a scratchpad each iteration. Apply between iterations 2 and 3: iteration 3's input holds placeholders; iteration 2's context is listed as not reached; the loop tries to re-derive the fact into `notes.md` and is refused. |
| `unlearn-cli` | shell only | `sh run.sh`: plan, apply, verify (exit 3), a planted copy (exit 2), restore checked with `cmp`, `--no-recovery` then `restore` → exit 64 with the fixed sentence, a crash simulated by a truncated journal then `apply --resume`. |
| `unlearn-claude-agent-sdk-python` | Claude Agent SDK (recorded hook inputs ✔) | Stop guard and the `UserPromptSubmit` notice; a line stating that the live context was not rewritten and the session should be restarted. |
| `unlearn-openai-agents-python` | OpenAI Agents SDK | Output guardrail trips on the subject; errata instructions carry the notice; no tool-result rewrite (stated). |
| `unlearn-adk-python` | Google ADK | `before_model_callback` rewrites the request (`withhold_context=True`); the gate sends back. |
| `unlearn-graphiti-python` | Graphiti | An edge fact withheld and re-embedded; the episode that states it is listed as not reached; restore. |
| `unlearn-mem0-typescript` | TypeScript surface, Mem0 | A–H through `withsay/unlearn`, including `mode: "delete"` and `restored_new_id`. |
| `unlearn-multiagent-python` | multi-agent; Deep Agents | A sub-agent returns the subject; its return is sent back; the notice reaches both agents; a hand-off already delivered is listed as not reached. |
| `unlearn-mcp-otel-python` | MCP and OTel | `withsay mcp --withhold` replaces the subject in a tool result; an `--otel-file` that quotes the subject is reported as `log`, found and not edited. |

Not added: a second language for each type (one flagship per type), and separate examples for LangGraph Store and Mem0 Python (both are in `unlearn-agent-python`). The existing nineteen examples do not change.

---

## 14. Docs plan

| Where | What |
| --- | --- |
| Concept page `docs/site/content/docs/concepts/unlearn.mdx` and `docs/book/src/concepts.md` | Opens with the `HEADER` sentence and "What this is not: model unlearning". Then: subject, channels, the four steps, the vault, the guard, the three lists, the vocabulary table of §1, `--no-recovery`. |
| CLI reference (`cli.mdx`, `docs/book/src/cli.md`) | §4 in full, the exit table, one worked session. |
| Per-framework guides (`content/docs/frameworks/*.mdx`, `content/docs/memory/*.mdx`) | One section each, "Withholding a subject": the row of §11 as prose, the example's command, and a boxed "Not reachable here" list. |
| Solution-type guides (new `content/docs/guides/{prompt-app,rag,agent-memory,multi-agent,loops}.mdx`) | The second table of §11, one page each, built on its example. |
| Limitations (`limitations.mdx`, `docs/book/src/limitations.md`) | Verbatim: "Withsay cannot make a model forget. `withsay unlearn` withholds a subject from the channels you show it, checks answers for it, and keeps a record. A model that was trained or fine-tuned on the subject, a provider's logs and caches, a paraphrase nobody tagged, and a copy on a channel you did not pass are not reached. A result of `not_observed` is not evidence of absence." Then `NOT_REACHED`, §19.9's list, and §18 here. |
| Privacy and security (`privacy-security.mdx`) | The vault: where it is, who can read it, the encryption option, `--no-recovery`, "the agent runs as the same user and can read the vault". |
| README | Milestone row "v0.11: `withsay unlearn`: withhold a subject from files, prompts, memory stores and tool results, send back answers that repeat it, verify on the routes you pass, restore it byte-identical from a local vault. Application layer only: no model is changed." One paragraph under "Library mode" with the three lists. The "three verbs" line is unchanged. |
| Interactive site (owned by lineage part B) | This round supplies: twelve recordings in `withsay-recording/1` with `family: "withholding"` (a seventh family: the enum is added in phase 0; its diagram component is the coordinator's, after the merge), one story file each, and for `unlearn-rag-python` and `unlearn-loop-python` the `lineage` block (`withholding:W-…` HTML and JSON) once §12 is built. Requested of the site: a Replay step type that shows a file before and after (from two receipts' `pre_sha256` / `post_sha256` and the example's printed diff lines, never from the vault), and the three lists as a fixed panel beside every withholding replay. |

---

## 15. Work packages

Seven agents, seven worktrees, no shared file. **Phase 0** (coordinator, one commit, after lineage's phase 0 is merged): root `Cargo.toml` (the crate path line and `chacha20poly1305`); `crates/withsay-unlearn/Cargo.toml`, `src/model.rs` and `src/lib.rs` exactly as §9 with `todo!()` bodies; the two `ClaimType` variants and any `match` arm the compiler then demands; `withsay_strike::replace_range` (§7.2) with `apply_edit` calling it; `spec/conformance/unlearn/wire.json` (the requests and results of §5 with `"<computed>"` hashes); `clients/python/src/withsay/unlearn.py` and `clients/typescript/src/unlearn.ts` holding only the §10.2 interface and data types; in `client.py`, `_proto.py`, `index.ts`, `proto.ts` the additions of §10.2's last paragraph (and `testing.py` / `testing.ts` if the stub rejects an unknown op (u)); `crates/withsay-cli/Cargo.toml` (the dependency line); the `withholding` value in `examples/record.py`'s family list and `spec/recording/recording.schema.json`. The seams are then: `model.rs` (Rust types), `wire.json` (ops), the §10.2 `Connector` (libraries), §6 (claim types, rules, receipt shapes) and §12 (lineage).

| Package | Agent | Owns (may create/edit) | Must not touch |
| --- | --- | --- | --- |
| `core` | UC | `crates/withsay-unlearn/**` except `src/model.rs` | `model.rs`, every other crate, `spec/**` |
| `daemon` | UD | `crates/withsay-cli/src/unlearn.rs` (new), `tests/unlearn.rs` (new); in `engine.rs` the seven `handle` arms, the two guard lines and the `may_withdraw` arm; in `main.rs` / `cmd.rs` the `Cmd::Unlearn` variant, its dispatch, the Stop-arm and post-write-arm guard lines, the notice in `errata --inject` and `reprobe`'s skip; `revocation.rs` (the optional `(salt, ref)` argument of U20, nothing else); `export.rs` (`TIER0` gains the kind); `crates/withsay-ledger/src/index.rs` (U6's tables); `crates/withsay-mcp/**` (`--withhold`); `crates/withsay-core/src/config.rs` (`policy.withheld`, `unlearn.vault_key_env`) | `withsay-unlearn`, `withsay-strike`, `withsay-tier0`, the root and CLI `Cargo.toml`, `lineage.rs`, `bundle.rs`, `pipeline.rs`, `serve.rs`, `spec/**`, `clients/**` |
| `python` | UP | `clients/python/src/withsay/unlearn.py` (bodies; the phase-0 types stay), `clients/python/tests/unlearn/**` | every other client file |
| `connectors` | UK | `clients/python/src/withsay/{mem0,graphiti,langgraph_store,pgvector}.py` (the four methods each), `{claude_agent_sdk,langchain,openai_agents,adk}.py` (the two options of §10.4), `_strike.py` (`refuse` calls `client.scan`; `WithsayStruck.withheld_id`), their test directories | `unlearn.py`, `client.py`, `_proto.py`, `revocation.py`, `testing.py` |
| `typescript` | UT | `clients/typescript/src/unlearn.ts` (bodies), `mem0.ts`, `strike.ts`, the adapters' two options, `test/unlearn/**`, the `"./unlearn"` export line | `index.ts`, `proto.ts`, `revocation.ts`, `testing.ts` |
| `conformance` | CF | `spec/conformance/unlearn/**` except `wire.json` (`cases.json`, `guard.json`, `wording.json`, `lint.py`, `README.md`), `spec/receipt-v1.0-rc1.md` (a new §6.6; §6.2's "except claims of type `source.withdrawn`" gains `subject.withheld`), `spec/schemas/statement.schema.json` (two claim types) | every crate and client |
| `examples` | UX | `examples/unlearn-*/**` (twelve), their `examples/stories/unlearn-*.json`, their recordings under `docs/site/data/recordings/`, `docs/site/content/docs/concepts/unlearn.mdx`, `content/docs/guides/**` | every existing example, `examples/record.py`, `examples/README.md`, the rest of `docs/site/**`, `clients/**`, `crates/**` |
| — | coordinator | §19 | — |

**UC.** Deliverable: every function of §9's `lib.rs`, the vault with and without a key, `guard::scan`, the journal and `resume`. Works against phase-0 types alone (no ledger, no CLI). Tests: T1–T6, T13 (library half), T16 (its strings). Done when: `cargo test -p withsay-unlearn`, clippy `-D warnings`, `cargo fmt --check` pass.

**UD.** Deliverable: §4 and §5 in full; receipts per §6 under the engine lock, one checkpoint per op; the index tables; the four guard call sites; verify through `revocation::check`. Tests: T7–T12, T13 (daemon half), T14, T15, T16. Done when: `cargo test --workspace` passes with UC merged. **Expected red until UC merges:** everything in `tests/unlearn.rs` that applies or scans (the ops compile against `todo!()` and panic); the CLI parsing tests are green from the start.

**UP.** Deliverable: §10.1. Tests: T17 (Python), T19 (Python). Done when: tests pass against `withsay.testing.StubServer` fed from `wire.json`, `mypy --strict` and `ruff` pass, no store package is in `sys.modules` after import. **Expected red until UD merges:** `tests/unlearn/test_e2e.py` (needs a daemon with the ops; it fails, not skips, without `WITHSAY_BIN`).

**UK.** Deliverable: §10.2's table and §10.4. Tests: T18. Done when: each connector's existing tests pass unchanged and its new tests pass against the existing fakes ✔; each adapter's existing conformance scenarios pass unchanged. **Expected red until UP and UD merge:** the per-connector e2e files.

**UT.** Deliverable: §10.3 and the TypeScript halves of §10.4. Tests: T17, T18 (Mem0), T19 (TypeScript). Done when: `tsc` strict and the offline tests pass against the TypeScript `StubServer`. **Expected red until UD merges:** the e2e file.

**CF.** Deliverable, written from §3–§8 alone without reading UC's or UD's code: `cases.json` (≥ 60 cases `{id, why, tags, steps: [{op, params, expect}]}`; ≥ 3 per rule of §6, ≥ 2 per red-team line of §17), `guard.json` (≥ 40 `{text, markers, expect_hits}` pairs, including every §19.9 known miss marked `missed: true`), `wording.json` (the banned and required strings of §1), the spec text and schema values. Done when: `lint.py` (standard library) passes: ids unique, every rule and every channel kind covered, every red-team tag present twice.

**UX.** Deliverable: the twelve examples of §13, a story file each, recordings, the concept page and the five guides. Done when: `python3 examples/record.py --check --only <each>` passes against a binary built from the merged tree. **Expected red until UC, UD, UP, UK and UT merge:** all twelve.

Merge order: lineage (its whole round) → phase 0 → CF, UC, UP, UK, UT (any order) → UD → UX → coordinator. A red-team pass by a reviewer who wrote none of the code is required before the feature is called built (§17.3, §19.8).

---

## 16. Required tests

Every test that starts the binary uses the temp env of `contract.md` §1.2 rule 2 plus `WITHSAY_ROOT`; none uses the network, a real store, a model, the real HOME or a keychain. Subjects are synthetic.

| # | Test | Owner |
| --- | --- | --- |
| T1 | **Plan is pure and deterministic.** Same subject, targets and salt → identical bytes and `plan_sha256`; a different salt changes every `hs` and no ordering. Exact hits are planned, MinHash hits are `near` and unplanned unless in `also`. | UC |
| T2 | **Placeholder holds nothing.** For 1,000 generated subjects, no 12-character substring of the subject is in any placeholder, receipt input, manifest or plan JSON. | UC |
| T3 | **Round trip (property).** For generated files and marker positions, including several occurrences in one file and overlapping markers: `apply_files` then `restore_files` leaves every file byte-identical, mode bits included; with an edit elsewhere in the file between them, the placeholders are put back, the edit stays and the receipt is `restored_span`; with the placeholder edited, that file is `not_restored` and unchanged by restore (`--force` takes a placeholder that still starts as written). | UC |
| T4 | **Idempotence.** Planning again after apply finds zero occurrences in acted channels; `resume` on a finished journal changes nothing; restore twice: the second restores nothing and reports so. | UC |
| T5 | **Crash safety.** Kill points after each journal step (a failpoint env var, test builds only): after every point `resume` ends with each action `applied` or `failed`, an original in the vault for every edited channel (recovery mode), and no channel edited twice. | UC |
| T6 | **Vault.** Directory 0700 and files 0600 (Unix); with a key, no subject substring is in any vault file and a wrong key is `invalid_state`; under `--no-recovery`, at every kill point from `plan` on, no file under the vault, the repository or the temp directory holds a 12-character substring of the subject except the channels not yet acted on. | UC |
| T7 | **Daemon end to end.** A plan over two files and one shipped store channel → `apply` → `report` → the declaration, three action receipts, one checkpoint per op; `withsay verify` exits 0 on that ledger offline; `watch --no-follow` prints the lines; `errata` holds no erratum and one notice. | UD |
| T8 | **Verify is the revocation engine.** `unlearn verify` and a hand-built `revocation-check` on the same routes give the same rules; the verify receipts hold `ref` and no unsalted marker hash, and a plain check's receipt bytes are unchanged from before this round; exit 3 on not observed, 2 on a planted copy; every case of `spec/conformance/revocation/cases.json` still passes unchanged. | UD |
| T9 | **Guard sites.** A witnessed answer holding a marker → `withheld` in the result, one `found_in_output` receipt, no erratum; the Stop hook replies `block` with U18's sentence and no subject text; the post-write hook and `refuse` refuse; a second identical turn appends no second receipt; `policy.withheld = "off"` appends nothing. | UD |
| T10 | **Fail modes.** Daemon down: an adapter with `strict=False` releases the answer with one warning; `unlearn_apply` on an uninitialised root → `invalid_state` with nothing written; an index without the salt → the guard reports `salt missing` and the policy's fail mode applies. | UD |
| T11 | **Concurrent sessions.** Two `apply` processes on overlapping drafts: one applies, the other's overlapping actions are `skipped: changed`, both ledgers verify; a writer editing a file between plan and apply → `skipped`; a `witness` during `apply` neither blocks longer than the engine lock nor sees a half-built registry. | UD |
| T12 | **Budgets.** Stop hook with 1,024 active markers and an answer at §8's hook bound stays under the existing Stop budget on the CI latency job; `plan` over 10,000 files under 5 s (release). | UD |
| T13 | **Receipts hold no text.** For every receipt of T7 and T9: no marker, subject, item text, item id or file content substring of ≥ 12 characters in the decoded payload; with `privacy.store_excerpts = false`, no label, scope or channel name either. `export --redact` keeps `rule` only. | UC, UD |
| T14 | **Nothing old breaks.** v0.1 vectors and a v0.10 ledger fixture verify and export identically; `strike` / `undo` behave byte-for-byte as before `replace_range` was cut out (the existing strike tests ✔ unchanged); `.withsay/journal` is never written by any `unlearn` subcommand. | UD |
| T15 | **Corpus and kill rule.** `tests/unlearn.rs` runs every case of `cases.json` against a real `serve`. **A case that expects a sighting or a leak rule and gets none, or expects UNVERIFIABLE and gets VERIFIED, fails the build.** `corpus_is_populated`: ≥ 60 cases, every rule. `guard.json` runs in `withsay-unlearn`. | UD (runner), CF (cases) |
| T16 | **Wording.** Whole words, case ignored, over every string constant and help line of `withsay-unlearn`, `unlearn.rs`, `unlearn.py`, `unlearn.ts` and every example's output: none of `forgot*`, `forget*`, `erased`, `purged`, `clean`, `compliant`, `compliance`, `safe`, `passed`, `contained`, `gone` (outside the §19.2 sentence), `unlearned`; `deleted` only in the fixed delete-mode sentence of §1; `unlearn` only as the command, crate and module name; no signed string holds `unlearn`. `HEADER` and `NOT_REACHED` are identical in the three languages. | UC, UD, UP, UT |
| T17 | **Client orchestration, offline.** Against `StubServer` and a `FakeConnector`: the requests equal `wire.json` key for key; a connector that raises in `remove` is reported `failed` and the others still report; `verify` never sets `complete`; no function swallows a daemon error. | UP, UT |
| T18 | **Connectors.** Per connector, on its existing fake ✔: `locate` honours `limit` and reports `complete` truthfully; `remove` is compare-and-set (an item edited after `locate` is `skipped`); placeholder text and metadata key are byte-equal across connectors (`spec/conformance/unlearn/cases.json` `placeholder` cases); `restore` returns text and metadata exactly, and pgvector the vector exactly; `delete` then `restore` reports `restored_new_id` where ids change; guarded writes refuse a withheld text. | UK, UT |
| T19 | **Clients against a real daemon** (fail, not skip, without `WITHSAY_BIN`): plan → apply → verify (`not_observed` with a control) → planted copy (`found`) → restore → `daemon.run("verify")` exits 0. | UP, UT |
| T20 | **Examples.** The twelve of §13 in the CI matrix through `record.py --check`. | UX |

---

## 17. Acceptance, and the red-team list

1. T1–T20 pass after the merge; every existing Rust, Python and TypeScript test, conformance scenario and example passes unchanged.
2. The four required examples each show A–H: prompt app, agent with tools and memory, RAG pipeline, loop harness.
3. Every receipt verifies offline; `predicateType`, `PredicateKind`, `Verdict` and every existing `observed` shape are byte-for-byte unchanged; a plain `revocation_check` receipt is unchanged, and a verify receipt differs from it only as U20 says.
4. No test uses the network beyond `127.0.0.1`, a store server, a model, an API key, the real HOME or a keychain.
5. One new workspace dependency (`chacha20poly1305`, U13) passes `cargo deny`; no new Python extra or npm dependency.
6. After `apply`, a search of the repository root (including `.withsay/`) for any marker finds nothing in the acted channels and nothing new anywhere; the only clear copies are in the vault (recovery mode) or nowhere Withsay wrote (`--no-recovery`). This is a test (T7) and a hand check.
7. The kill rule of T15 holds, and the red-team pass is done.

**Red team: ways a result could read better than the facts.** Each needs ≥ 2 cases in `cases.json` (tag in brackets) showing the answer: *caught*, *refused*, *listed* (in a `not_reached` receipt), or **missed and listed in §18**.
1. [weights] The model was trained or fine-tuned on the subject and says it with every channel withheld. Caught only at the output guard, and only verbatim; otherwise missed.
2. [paraphrase] A summary restates the subject in other words, another language or other units, with no tag and no `derived` link. Missed.
3. [untagged-chunk] A RAG chunk from the same document holds the fact without a marker. Missed.
4. [embedding] The row's text is a placeholder and its old vector remains (no `vector_column`). Listed.
5. [history] The old text is in git history, a Mem0 `history` row, a WAL, a backup. Listed (git, Mem0); the rest are in `NOT_REACHED`.
6. [live-context] A session that read the subject before apply answers from its context. Caught at the guard when verbatim; the session is listed with the restart advisory.
7. [streamed] The answer was streamed to the user before the gate ran. Missed; documented per adapter.
8. [tool-reread] A tool fetches the subject again from the system of record. Caught in the tool result only with `withhold_context` or `--withhold`; otherwise at the output guard.
9. [loop-rederive] A loop recomputes the fact and writes it back to a file with a plain file tool. Refused where the write passes the post-write hook or a connector's `refuse`; otherwise found by the next `verify` on that file.
10. [vault-read] The agent reads the vault (same user). Not preventable; reduced by U11 and U13; documented.
11. [draft-left] A draft holding the subject is planned and never applied. Listed by `list --drafts`; pruned on request.
12. [caller-lies] A connector reports `applied` without writing. Signed as reported; `readback: "none"` or `"differs"` is on the receipt; verify finds the copy.
13. [truncated-scan] `locate` was cut by a limit and the subject sits past it. Listed (`not_reached: truncated`).
14. [glyph, split, encoding] §19.8 lines 4, 6, 7 and 14 apply to the guard and to `plan` unchanged. Missed.
15. [short-marker-flood] A marker common in normal text makes the guard send back every answer. Refused under 12 folded characters; otherwise the operator's choice, with `restore --release-only` as the way out.
16. [restore-drift] The channel changed after apply. A file edited elsewhere keeps its edit and gets the span back (`restored_span`); a placeholder that was edited is refused (`not_restored`, `--force` for one that still starts as written).
17. [salt-lost] The salt file is lost, or replaced by another: the guard matches nothing of the old withholdings. Caught: a declaration carries a salted hash of a constant (`salt_check`); `show` and `list` print `salt: missing` or `salt: mismatch`, every status of the affected withholdings (verify, list, show) is `needs_attention`, and the hook writes the line on stderr and follows the fail mode. A declaration made before the check value existed is not checked.
18. [wrapper] A caller treats `apply` exit 0 or status `not_observed` as "the subject is nowhere". Not preventable; T16 keeps the words out and every result prints the three lists.
19. [declaration-cut] Someone who can write `.withsay/` cuts the declaration (or entries after it) out of `log/entries.jsonl`, or deletes `.withsay/`: the guard has nothing to match and, before this, said nothing. The index is rebuilt from the log, so the withholding is not in `list` either. Detected, not prevented: the hook compares the last checkpoint's size with the entries held and writes `integrity:` on stderr when the log is shorter or has no checkpoint; `list` and `show` print the same `integrity:` line and also name any `W-id` the vault holds that the ledger does not declare; `withsay verify` fails on the chain and the roots; a log and a checkpoint file cut back to the same earlier point show nothing in the hook, and are shown by the vault comparison in `list` and by an anchor. Recovery without the declaration is `restore W-id --from-vault --yes`. The repository's `.withsay/config.toml` cannot loosen `policy.withheld` (it is ignored with a warning), but anyone who can write the user's files can; the write access that disables the guard is the access the vault's mode and the optional vault key already assume.
20. [block-once] A block is one retry: the same text again with `stop_hook_active` is let through, and before this signed nothing. Signed: the first such repeat is a sighting with reply `delivered_after_block`, and the hook says so on stderr.
21. [guard-cut] A text past the 8 MiB the guard reads, work past its hash bound, or more than 1,024 active markers. Reported (`truncated`, hook stderr, witness field, receipt note); `apply` refuses a withholding that would pass the marker bound.
22. [fold-copy] A copy the guard and `verify` match by fold (the marker between `[ ]`, in `[…](x)`, `> <`, `x/…/y`, `a=…`, `a_…`, smart quotes, `’s`, an em dash) that `trace` gave no span for. `plan` runs the guard's word windows over every target and lists each such file as not reached (`matches by fold, no span; use --scope-file whole`); `--scope-file whole` plans it.
23. [unread] A file `plan` cannot read (not valid UTF-8, UTF-16, over 4 MiB), a symbolic link whose target holds a marker, a `--derived` path that is not there (a typo, a directory), a `--paths` pattern that matches nothing: each is listed as not reached with its reason. An absolute pattern or one with `..` is `bad_request`.
24. [name-leak] A label, scope, file name or locator that holds the subject. Receipts carry such a name as a hash (the guard's window hash over the plan's markers), as `store_excerpts = false` does for every name; `show --content --out` under the repository root is refused.

And the ways it could act **wrongly**: a marker that an authorised document also states (the operator's markers to choose; `plan` shows every occurrence before anything changes, and restore puts it back); a placeholder written into a file whose format it breaks (JSON, code): `plan` marks any occurrence in a non-Markdown, non-plain target `near` so it needs `--also`.

---

## 18. Risks and limits

- It acts on literal copies, tagged items and declared derivatives. It does not find paraphrases, translations, embeddings elsewhere, or anything a model absorbed.
- It changes no model. A model that knows the subject from training, fine-tuning or an earlier context can still state it; the output guard sees that only when the words match.
- It reaches what it is shown. A store, file or namespace that was not passed to `plan` is untouched, and only the caller knows what exists.
- Store actions are the caller's report. The daemon signs that the report was made and what the read-back was.
- `not_observed` is about one payload at one moment and is UNVERIFIABLE by design (§19.9, in full, applies to verify).
- The vault is a copy of the subject on the same machine, readable by the same user and by an agent running as that user. Encryption helps only when the key is elsewhere. `--no-recovery` avoids the copy and gives up restoration.
- `--no-recovery` does not show the subject is absent anywhere. Unlinked draft blocks, file-system snapshots, git history, store history tables and backups are outside it.
- The salt is one file. Without it older withholdings cannot be guarded or planned against; with it and a receipt, a short marker can be guessed.
- One plan request carries at most 2,000 items and 4 MiB per channel; a larger scope is paged with `extend`, and a scope the caller samples is a sample, not a census.
- Apply is not atomic across channels. A crash leaves a journal and a `partly_applied` state, not a consistent whole.
- Restore is refused where a channel changed, where a store rewrote the placeholder (Mem0 consolidation (u)), and returns a new id after `delete` on stores that assign ids.
- The guard adds work to every witnessed answer and every Stop hook; a common marker makes it send back often.
- Framework facts marked (u) in §10.2 and §11 are unverified; where a hook does not exist the row becomes "notice only".
- A ledger that holds one of these receipts cannot be verified by an older binary (U3).

**Not claimed.** Every surface says "withheld from the listed channels", "found, not reached", "sent back", "not observed on the tested routes", "restored byte-identical". None says a subject, a memory or a model was unlearned, forgotten, erased, purged or gone, or deleted anywhere but one named store row; none says a system, tenant or answer is clean, safe, contained, compliant or passed; none names a regulation or says a request under one was fulfilled; none says "verified" of an absence. The command is named `unlearn`; its first output line is the `HEADER`.

**Still out of scope.** Model or weight editing of any kind; provider-side deletion requests; rebuilding or re-embedding artifacts that mixed the subject with other sources; paraphrase or embedding matching (F19, G9); editing transcripts, checkpoints, logs or the ledger; a hosted registry shared across machines; scheduled re-verification (`watch` shows sightings as they are appended); a UI (lineage owns it).

---

## 19. Coordinator list
- Phase 0 (§15), after lineage's merge; the working label v0.11 (**flagged**, as §19.7: README gives "v0.10+" to other work and lineage took v0.10).
- CI: the twelve matrix entries through `record.py --check`; `--manifest` passes with the new stories; `cargo deny` for U13.
- `examples/README.md` rows and a "Withholding" scenario table (A–H); `examples/record.py` family enum and `spec/recording/recording.schema.json` gain `withholding` (lineage-owned files).
- README, `docs/book/**`, docs-site `cli.mdx`, `limitations.mdx`, `privacy-security.mdx`, framework and memory guide sections, `meta.json` files (§14).
- `contract.md` D19's command table gains `unlearn`; `frameworks.md` gets a pointer section; `lineage.md` gets §12 as a follow-up change, with its T12 list unchanged.
- `spec/receipt-v1.0-rc1.md` Appendix C line; the version.
- After the merge: acceptance 6 by hand, and the red-team pass.

## 20. Open questions for the owner

| # | Question | Recommended default |
| --- | --- | --- |
| Q1 | The verb is `unlearn`, but `lineage.md` bans the word everywhere (its L2, Q2). Keep both? | **Yes.** The word is the command, crate and module name only; the product noun is "withholding", nothing signed contains the word, and the first output line says no model is changed. Lineage keeps its ban and draws "withheld". |
| Q2 | Recovery and encryption defaults: keep removed text in a local vault by default, in clear with 0600 permissions, with encryption opt-in through a key in the environment (one new dependency)? | **Yes**, and require an explicit `--recovery` / `--no-recovery` whenever `privacy.store_excerpts` is false. If the dependency is unwelcome, ship without encryption and say so in the privacy page rather than store a key beside the data. |
| Q3 | Allow `mode="delete"` (a real row deletion in a store), superseding "connectors never delete"? | **Yes, opt-in per channel, never default**, and only in connectors that can re-insert. Without it some operators cannot use the feature at all. |
| Q4 | Rewriting what a model reads (`withhold_context`, `mcp --withhold`): ship it, and on by default? | **Ship it, off by default.** The default round is notice + output guard; rewriting is one flag away and is recorded when used. |
| Q5 | Guard default once a withholding exists: `block` or `report`? And fail open? | **`block`, fail open** on a daemon error (as every hook today), with `strict` for callers who want closed. A guard that only reports does not meet "stop being part of the output". |
| Q6 | Sign guard sightings and store actions as receipts now, for withholdings only, while lineage's Q1 (blocks and injections for errata) stays open? | **Yes.** Traceability is this feature's point, and the receipts carry hashes only. Revisit lineage Q1 with the same shape afterwards. |
