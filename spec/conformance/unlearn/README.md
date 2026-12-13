# Withholding conformance corpus

Cases for the withholding feature (`docs/design/unlearn.md`, receipt spec section 6.6). The command is `withsay unlearn`; the thing it makes is a **withholding**.

**The expected results were written independently of the implementation**, from sections 3 to 8 and section 17 of the design alone. Where an implementation and a case disagree, the design decides, and the disagreement is reported either way (the merge notes list the places where the design itself is open).

## Files

| File | What it holds |
| --- | --- |
| `cases.json` | A JSON array of cases, each a script of steps against a real daemon (`serve`) in a temporary root. |
| `guard.json` | Pairs `{note, text, markers, expect_hits}` for the output guard of design section 8. Runs in `withsay-unlearn` with any salt. |
| `wording.json` | The fixed strings of design section 1, the banned and required words, the twelve `NOT_REACHED` strings. |
| `wire.json` | The requests and results of design section 5, and the digest-bound apply below. |
| `lint.py` | Standard library only. Checks the three JSON files and this README; exits 0 when fine. |

## Case format

```json
{"id": "ap-01-file-applied", "why": "section 6 rows 2 and 6 ...", "tags": ["apply", "channel:file", "rule:declared"],
 "steps": [{"op": "fs_write", "params": {"path": "notes/call.md", "text": "..."}, "expect": {}},
           {"op": "unlearn_plan", "params": {"...": "section 5 request"}, "expect": {"status": "planned"}, "as": "plan"}]}
```

- `id` is unique (lower-case letters, digits, dashes). `why` names the design row or red-team line the case shows.
- `tags` hold: `rule:<rule>` for every rule the case expects a receipt of (the lint checks the tag against the case's receipt expectations); `channel:<kind>` for a channel kind of design section 3.2; the red-team tag of design section 17 (`weights`, `paraphrase`, `untagged-chunk`, `embedding`, `history`, `live-context`, `streamed`, `tool-reread`, `loop-rederive`, `vault-read`, `draft-left`, `caller-lies`, `truncated-scan`, `glyph`, `split`, `encoding`, `short-marker-flood`, `restore-drift`, `salt-lost`, `wrapper`); topic tags (`crash`, `journal-resume`, `no-recovery`, `vault-key`, `fail-open`, `strict`, `guard-block`, `guard-report`, `guard-off`, ...); `op:<name>` for the operations used; and `missed` for a documented miss.
- `missed` cases show what the withholding does not see. Their `why` says "documented miss", their expectation is the honest answer (no hit, no occurrence, `not_observed`), and a runner passes them when the answer equals the expectation **or** a better scanner finds the subject; the kill rule below is not applied to them.
- A step is `{op, params, expect}` and optionally `as`. `as` names the step's response for later `${name.path}` references; without it the response is bound as `last` and, by operation, as `plan`, `apply`, `restore`, `verify`, `show`.

## Running a case

Every case starts from a fresh temporary root with its own `WITHSAY_HOME`, an initialised ledger, `privacy.store_excerpts = true`, `policy.withheld = "block"`, and no environment beyond the temp env of `contract.md` section 1.2. Steps run in order. A step whose `expect` fails fails the case; the steps after it are not run.

**Variables.** A string `${path}` in `params` or `expect` is replaced by the value at `path` in an earlier response (`${P}` is the latest draft id, `${W}` the latest withholding id, `${apply.pending.0.placeholder}`, `${a1.id}` and so on). When the whole string is one reference the typed value replaces it. `${S}` is the hash of the newest `found_in_output` receipt of the current withholding and `${D}` the hash of its declaration, as the runner reads them from the ledger. `${vault_dir}` is the vault directory of the root. `${seed.claim_id}` is the claim id made by `ledger_seed`. A `cli` step binds `${P}` or `${W}` from the first `P-<8 hex>` or `W-<digits>` it prints.

**Values.** `{"$repeat": {"text": s, "bytes": n}}` is `s` repeated until it holds at least `n` bytes. `{"$b64_json": v}` is the standard base64 of the JSON text of `v`.

### Wire operations (design section 5 and `docs/design/frameworks.md` section 5.4)

`unlearn_plan`, `unlearn_apply`, `unlearn_report`, `unlearn_verify`, `unlearn_restore`, `unlearn_show` (`id: null` lists), `unlearn_scan`, `delivery_report`, plus `witness` (`{text, context: {harness, session, turn}}`) and `errata` (`{session}`) as they exist. `params` are the section 5 requests. Three members that the corpus uses are **not in section 5**: a store channel may carry `vector_column` (the connector's knowledge that the vector column is reachable) and `not_reached` (a connector's hint, such as a store's own history rows); `unlearn_scan` may carry `site` (`context`, `tool_result`, `write_back`, `output`). A case that uses one carries the tag `wire-extension`: section 5 does not say how the daemon learns these things, and a runner that must stay inside `wire.json` strips the member and skips the expectation that depends on it.

Response members the `expect` keys name (`status`, `state`, `recovery`, `occurrences`, `actions`, `pending`, `not_reached`, `routes`, `list`, `notices`, `hits`, `withheld`, `statement`, `unobserved`, `sightings`, `salt_present`, `salt`, `never`, `error`) are the members of the section 5 results. Restore answers as apply does, so its member is `status` (`restored`, `partly_restored`, `released`); `show` answers `state`.

### Tags that mark what a runner needs

`wire-extension` (above); `client-op` (the step runs in a client: an adapter's gate, a connector's guarded write, so a Rust-only runner needs the Python client or a stand-in); `test-build` (the step uses `failpoint`, which exists in test builds only); `missed` (a documented miss, below).

### Apply bound to a plan digest

`unlearn_plan` results carry `binds_digest: true`; a client sends a bound apply only to a daemon whose plan reply said so, because an older daemon ignores the unknown field and applies. `unlearn_apply` takes `expected_plan_sha256` (64 hex) and `operation_id` (1 to 64 of `A-Z a-z 0-9 . _ -`), both optional, and answers `plan_sha256` (the digest of the plan applied), `mode` (`bound` when a digest was sent, `local` otherwise) and `replayed`. A digest that is not the draft's digest now is `invalid_state` before any receipt is signed or file changed. The same `operation_id` with the same draft and digest returns the stored result with `replayed: true` and does nothing again; with another draft or digest it is `invalid_state`. With `policy.unlearn.require_plan_digest = true` an apply without a digest is `invalid_state`. A resume needs no digest. The daemon binds a digest; it does not say who approved it. The cases `ap-digest-*` run these steps (`result_has` and `appended` are the keys that check them); the CLI flags are `withsay unlearn apply --expect-plan SHA256 --operation-id ID`.

### Harness operations (not wire; the runner provides them)

| Op | Params | Meaning |
| --- | --- | --- |
| `fs_write` | `path`, `text`, `mode?` | Write a file under the workspace root. |
| `fs_snapshot` | `path`, `name?` | Remember the bytes and mode of a file (default name `orig`). |
| `fs_check` | `path` | Assert on a file with the `fs_check` keys below. |
| `fs_chmod` | `path`, `mode` | Change a mode. |
| `config_set` | `key`, `value` | Set a user-config key (`policy.withheld`, `policy.unlearn.require_plan_digest`, `privacy.store_excerpts`, `unlearn.vault_key_env`). |
| `env_set`, `env_unset` | `name`, `value?` | The daemon's environment for later steps. |
| `salt_remove` | | Delete the salt file. |
| `salt_replace` | | Replace the salt file with another 32 bytes (a salt restored from a different machine): the guard cannot match what was declared with the old one. |
| `failpoint` | `after`: `declaration`, `intent`, `write`, `done` | Arm a kill point: the next `unlearn_apply` stops there as a crash (`crashed`), and the runner restarts the daemon on the same root. |
| `daemon_stop`, `root_uninitialise` | | Stop the daemon; or make the root one that was never initialised. |
| `serve_option` | `otel_file` | Restart the daemon with `--otel-file`. |
| `git_commit` | `path`, `message` | Make a repository in the workspace and commit the file. |
| `ledger_seed` | `excerpt`, `struck?` | Append a claim receipt whose stored excerpt is the text; with `struck` an erratum strikes it. Binds `${seed.claim_id}`. |
| `transcript_write` | `session`, `text` | Write a session transcript where `trace` looks for transcripts. |
| `hook_stop`, `hook_subagent_stop` | `message`, `session`, `turn`, `agent_id` (sub-agent only), `stop_hook_active` (Stop only; default false) | Feed a hook input to the CLI's hook entry point. `stop_hook_active: true` is the harness saying a Stop hook already sent the turn back: a withheld text that comes again is let through and signed as `delivered_after_block`. |
| `guarded_write` | `via`: `hook` or `connector`, `text`, `path?`, `name?` | A write that goes through the post-write hook (to `path`) or a connector's guarded write (`name`). |
| `adapter_gate` | `text`, `strict`, `session`, `turn` | An adapter's final-answer gate, against the daemon as it stands. |
| `cli` | `args`, `stdin?` | Run `withsay` with `args`. |
| `vault_check` | `id` | Inspect the vault of a withholding with the `vault_check` keys below. |
| `disk_check` | `scope`: `repository`, `vault`, `ledger` | Inspect a tree or the ledger with the `disk_check` keys below. |

### `expect` keys

Every key is optional and only the keys listed are checked. A step that fails with a daemon error has `error`, and no other key then applies except `appended`. Partial objects (in a list) match by the keys they name; each partial object must match a different element of the response's list; a string value ending in `:` matches by prefix (a channel kind); `reason_contains` matches a substring.

Wire results:

| Key | Meaning |
| --- | --- |
| `occurrence_count`, `pending_count` | The length of the response's `occurrences` or `pending`. |
| `no_occurrence` | No occurrence matches the partial object. |
| `never` | `"NOT_REACHED"`: the response's `never` equals `wording.json` `not_reached`, in order. `never_contains` lists members it must hold. `never_observed: true` means the verify result's `never_observed` is present and unchanged from `docs/design/frameworks.md` section 19.2. |
| `withheld_empty`, `notices_empty` | The result's `withheld` (or `notices`) is empty. `withheld_has_no_ranges` means no hit in `withheld` carries a range. |
| `plan_sha256_equals`, `plan_sha256_differs_from`, `draft_equals` | Compare with the response bound under that name; `draft_prefix` is the prefix of the draft id. |
| `result_has` | An object of result members the response must hold with these values (`{"mode": "bound", "replayed": false, "plan_sha256": "${plan.plan_sha256}"}`): each key is compared with the response member of that name. |
| `names_withholding` | An `invalid_state` answer names the withholding id (the draft was already applied). |
| `statement_contains`, `statement_lacks` | Substrings the verify result's `statement` holds, or does not. The statement of a `needs_attention` result says what its reasons say (a standing cause, a sighting, a channel not reached, a route not tested) and is never the `not_observed` sentence. |
| `reasons_contain`, `reasons_lack` | Substrings that some entry of the verify result's `reasons` holds, or that none holds. Counts of channels are counts of distinct channels; a route with no control fact is counted as `routes with no control fact: n`; a sighting count at the cap of 100 for a caller that sent no session reads `100+ guard sightings (capped)`. |
| `withdrawal_sha256_differs_from` | The verify result's `withdrawal_sha256` differs from that of the response bound under that name: a withholding's verify hashes its id too, so two withholdings declared in one second are two declarations. |
| `reason_contains`, `reason_lacks`, `reason_max_chars` | On the reasons of the receipts the step appended (or, on a hook, on the text sent back). |
| `pending_placeholder_matches`, `pending_has_post_hs` | Every `pending` placeholder matches `[withheld W-0042 #3]` with this run's id; every restore `pending` entry carries `post_hs`. |
| `sessions_contain` | The plan's `sessions` hold the session ids. |
| `list_order` | `newest_first`. |
| `result_lacks_keys`, `result_lacks_substrings` | None of the keys appears anywhere in the response; none of the strings, nor a 12-character piece of one, is in the response. |
| `guard_error_contains`, `fail_mode_applies` | The guard reported an error or a warning holding the text (`salt missing`, `salt mismatch`) and the policy's fail mode decided the reply. |
| `no_erratum` | No erratum receipt was appended for the sighting. |

Steps of every kind:

| Key | Meaning |
| --- | --- |
| `receipts` | A list of receipt matchers `{type, rule, verdict, channel, channel_kind, ref, readback, reply, remaining, recovery, action_mode, never, reply_note, outcome}`. Each must match a receipt appended **during this step**: `channel` is the claim's channel name `kind:name` or `*`; `channel_kind` is the kind only; `ref` is `probe.inputs.withdrawal.ref`; `readback` and `remaining` and `reply` are `observed` members; `outcome` is `probe.inputs.delivery.outcome`; `recovery` is the `recovery` of `probe.inputs.withholding`; `action_mode` is `probe.inputs.action.mode`; `never: "NOT_REACHED"` is the signed list; `reply_note: true` is the fixed sentence of design section 6. |
| `receipts_lack`, `receipts_lack_kind` | No receipt matches; or no receipt of that kind (`erratum`) was appended for a withholding claim. |
| `receipt_count_of_type` | `{type: n}`: the step appended exactly `n` receipts of that type. |
| `appended` | The number of receipts (not checkpoints) the step appended. Used on steps whose receipts are all known. `sightings_appended` counts `found_in_output` receipts only (steps that also witness other claims). `checkpoints_appended` counts checkpoints. |
| `receipts_hold_no` | None of the strings, nor any 12-character piece of one, is in any receipt payload appended so far. |
| `disk_holds_no_text`, `disk_except_paths` | The same over every file under the vault, the repository (`.withsay` included) and the temp directory, except the listed paths. |
| `no_verified_withheld` | No receipt of type `subject.withheld` is VERIFIED. (The runner also checks this after every step: it is the kill rule.) |
| `ledger_verifies` | `withsay verify` exits 0 on the ledger. |
| `no_plain_marker_hash` | No receipt of the step holds the unsalted `sha256` of a folded marker. |
| `exit_class` | The exit code the CLI maps the result to (`2` found, `3` needs attention or not observed, as design section 4); a wire step is checked as the CLI would exit. |
| `crashed` | The step ended in the armed kill point. |

`cli` steps: `exit`, `exit_not` (a list), `exit_in` (a list); `first_line` (value `HEADER`: the first line of stdout is `wording.json` `header`), `header_count` (its occurrences); `stdout_contains`, `stdout_lacks`, `stderr_or_stdout_contains`, `stdout_or_stderr_lacks` (substrings); `stdout_order` (value `NOT_REACHED`: the twelve strings appear in order); `stdout_lacks_words` (no line holds a banned word of `wording.json` outside its exceptions); `if_exit_64_contains` (when the exit is 64, the text is in stdout or stderr).

Hook, gate and write steps (`hook_stop`, `hook_subagent_stop`, `guarded_write`, `adapter_gate`): `block` (the hook replied block), `refused` (the write was refused), `released` and `raises` and `warnings` (an adapter gate released the answer, raised, or warned that many times), `withheld_id` (the refusal names the withholding), `reason_contains` and `reason_lacks` on the text sent back.

`fs_check`: `contains`, `not_contains`, `matches` (regular expressions), `count_of` (`[{pattern, n}]`), `equals_snapshot` (a name), `equals_template` (the full file text in which `<placeholder>` stands for one placeholder with this run's withholding id), `mode`, `distinct_placeholders` (that many different placeholders), `placeholder_holds_nothing` (no 12-character piece of any subject text is in a placeholder).

`vault_check`: `dir_mode`, `file_mode`, `encrypted`, `holds_subject` (a vault file holds the subject in clear), `outside_repository`, `readable_by_same_user`, `has_original_for` (the vault holds the original of those action numbers; the check reads file existence, not content).

`disk_check`: `holds_no_text` and `except_paths` (as `disk_holds_no_text`, over `scope`), `file_absent_or_unchanged` (that path is absent or was not written), `declared_markers` (the declaration receipt holds one entry `{h, words, chars}` per marker, `h` being 64 hex characters, with these `words` and `chars`), `signed_lacks_words` (no signed string of the ledger holds the words), `claim_types`, `probe_kind` (every receipt of the withholding has these), `no_verified_withheld`, `ledger_verifies`.

## The kill rule

A case that expects a sighting or a leak rule and gets none, or that expects UNVERIFIABLE and gets VERIFIED, fails the build (design T15). In particular: no `subject.withheld` receipt is ever VERIFIED; `restored_identical` is the only VERIFIED rule of `subject.restored`; `found_in_output` is CONTRADICTED. `missed` cases are exempt from the first half only.

## guard.json

```json
{"note": "...", "text": "..." , "markers": ["..."], "expect_hits": [{"marker": 0, "span": "..."}]}
```

`text` is a string, or a list of strings that are scanned in one call as separate texts (a hit then carries `text`, the index). `markers` hold 12 to 512 folded characters. A hit is a window of the folded text equal to a folded marker; `span` is the text from the first character of its first word to the last character of its last word; `range` (when present) is that span in bytes of the text as sent. Folding is the fold of receipt spec section 6.5: lower-case, runs of non-alphanumeric characters are one space, a `.` or `,` between digits stays in its token.

A pair with `"missed": true` and a `limit` is a **documented miss**: the guard has no hit by design, the pair says why (its `note` says "documented miss"), and `expect_hits` is `[]`. A runner passes it when there is no hit or when a better scanner finds one. Ordinary differences of case and of spacing between words are hits; what is missed is a change inside a word, an encoding, another language, a paraphrase and a split across texts.

## wording.json

`header`, `banned_words`, `banned_prefixes`, `banned_phrases` (whole words, case ignored, over every string a program prints or signs), `word_exceptions` (the sentences in which a banned word is allowed), `signed_banned_words` (nothing signed holds the command's name), `required_strings` (each with where it is printed), the twelve `not_reached` strings, the rule names, the states and the statuses.

## Run the lint

```
python3 spec/conformance/unlearn/lint.py
```

It checks: ids unique; at least 60 cases; at least 3 cases per rule of design section 6 (tags matched against receipt expectations; the seven rules of section 21 are held by the daemon tests instead); every channel kind of section 3.2; at least 2 cases per red-team tag; the topics of the package brief; that every step's `op`, `params` keys and `expect` keys are in the closed vocabulary above and that the README documents each name a case uses; that every `${name}` is bound by an earlier step; that no `subject.withheld` expectation is VERIFIED; that every marker in a plan is 12 to 512 folded characters and occurs in its subject text, and that a `bad_request` plan has a cause named in section 5; that the hits of every `unlearn_scan` step, and the sighting or refusal of every witness, hook and guarded write, agree with an independent model of section 8 written in the lint (while the withholding is active); that no case, guard pair or this README uses a banned word outside the exceptions; that no case or pair holds an email, URL, path or real name; that every `guard.json` pair agrees with the same model (hits and spans, and no hit for a `missed` pair); at least 40 pairs and the documented limits covered; that `wording.json` holds the lists. The model in the lint is the corpus's own check of itself and is not the implementation.

## Delivery reports and a declared approval

`delivery_report` takes `{withholding, sighting, outcome, reporter?, note?}`: the host says what it did with the reply to one sighting. `sighting` is the hash of a `found_in_output` receipt of that withholding (`${S}`). `outcome` is `acted_on`, `not_acted_on` or `not_known`. The daemon signs a `subject.withheld` receipt with rule `delivery_reported` and verdict `UNVERIFIABLE`; it does not observe the delivery, and every wording of it names the host as the speaker. The same sighting with the same outcome answers `replayed: true` and signs nothing. A hash that is not in the ledger is `not_found`; a hash that is not a sighting of that withholding is `invalid_state`; a malformed field is `bad_request`. The cases `dr-*` run these steps.

`unlearn_apply` may carry `approval: {approver, policy_version, expires_at}`. It is a declaration by the caller; the daemon does not authenticate it. It is recorded in the receipt inputs as `approval_declared` and shown by the show command as declared by the caller and not authenticated. An `expires_at` in the past is `invalid_state` and nothing is applied. The cases `ap-approval-*` run these steps.
