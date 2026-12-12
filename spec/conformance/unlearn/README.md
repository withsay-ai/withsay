# Withholding conformance corpus

Cases for the withholding feature (`docs/design/unlearn.md`, receipt spec section 6.6). The command is `withsay unlearn`; the thing it makes is a **withholding**.

**The expected results were written independently of the implementation**, from sections 3 to 8 and section 17 of the design alone. Where an implementation and a case disagree, the design decides, and the disagreement is reported either way (the merge notes list the places where the design itself is open).

## Files

| File | What it holds |
| --- | --- |
| `cases.json` | A JSON array of cases, each a script of steps against a real daemon (`serve`) in a temporary root. |
| `guard.json` | Pairs `{note, text, markers, expect_hits}` for the output guard of design section 8. Runs in `withsay-unlearn` with any salt. |
| `wording.json` | The fixed strings of design section 1, the banned and required words, the twelve `NOT_REACHED` strings. |
| `wire.json` | The requests and results of design section 5. Owned by another package; not described here. |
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

**Variables.** A string `${path}` in `params` or `expect` is replaced by the value at `path` in an earlier response (`${P}` is the latest draft id, `${W}` the latest withholding id, `${apply.pending.0.placeholder}`, `${a1.id}` and so on). When the whole string is one reference the typed value replaces it. `${vault_dir}` is the vault directory of the root. `${seed.claim_id}` is the claim id made by `ledger_seed`. A `cli` step binds `${P}` or `${W}` from the first `P-<8 hex>` or `W-<digits>` it prints.

**Values.** `{"$repeat": {"text": s, "bytes": n}}` is `s` repeated until it holds at least `n` bytes. `{"$b64_json": v}` is the standard base64 of the JSON text of `v`.

### Wire operations (design section 5)

`unlearn_plan`, `unlearn_apply`, `unlearn_report`, `unlearn_verify`, `unlearn_restore`, `unlearn_show` (`id: null` lists), `unlearn_scan`, plus `witness` and `errata` as they exist (`witness` takes `{message, session, turn}`, `errata` takes `{session}`). `params` are the section 5 requests. Two members of the corpus's own requests are not in section 5 and are the corpus's reading of it: a store channel may carry `vector_column` (the connector's knowledge that the vector is reachable) and `not_reached` (a connector's hint such as a store's own history rows); `unlearn_scan` may carry `site` (`context`, `tool_result`, `write_back`, `output`).

### Harness operations (not wire; the runner provides them)

| Op | Params | Meaning |
| --- | --- | --- |
| `fs_write` | `path`, `text`, `mode?` | Write a file under the workspace root. |
| `fs_snapshot` | `path`, `name?` | Remember the bytes and mode of a file (default name `orig`). |
| `fs_check` | `path` | Assert on a file: see `expect` keys below. |
| `fs_chmod` | `path`, `mode` | Change a mode. |
| `config_set` | `key`, `value` | Set a user-config key (`policy.withheld`, `privacy.store_excerpts`, `unlearn.vault_key_env`). |
| `env_set`, `env_unset` | `name`, `value?` | The daemon's environment for later steps. |
| `salt_remove` | | Delete the salt file. |
| `failpoint` | `after`: `declaration`, `intent`, `write`, `done` | Arm a test-build kill point: the next `unlearn_apply` stops there as a crash (`expect.crashed`), and the runner restarts the daemon on the same root. |
| `daemon_stop`, `root_uninitialise` | | Stop the daemon; or make the root one that was never initialised. |
| `serve_option` | `otel_file` | Restart the daemon with `--otel-file`. |
| `git_commit` | `path`, `message` | Make a repository in the workspace and commit the file. |
| `ledger_seed` | `excerpt`, `struck?` | Append a claim receipt whose stored excerpt is the text. |
| `transcript_write` | `session`, `text` | Write a session transcript where `trace` looks for transcripts. |
| `hook_stop`, `hook_subagent_stop` | `message`, `session`, `turn`, `agent_id?` | Feed a hook input to the CLI's hook entry point. |
| `guarded_write` | `via`: `hook` or `connector`, `text`, ... | A write that goes through the post-write hook or a connector's guarded write. |
| `adapter_gate` | `text`, `strict`, `session`, `turn` | An adapter's final-answer gate, against the daemon as it stands. |
| `cli` | `args`, `stdin?` | Run `withsay` with `args`. |
| `vault_check`, `disk_check` | | Inspect the vault, the repository, the vault-and-temp tree, or the ledger. |

### `expect` keys

Every key is optional and only the keys listed are checked. A step that fails with a daemon error has `expect.error`, and no other key then applies except `appended`.

| Key | Meaning |
| --- | --- |
| `error` | The `bad_request`, `not_found`, `invalid_state` or `internal` answer. |
| `status`, `state`, `recovery` | The response member of that name. `status` of a plan is `planned`; of an apply or restore, `applied`, `partly_applied`, `restored`, ...; of a verify, `found`, `not_observed`, `incomplete`, `needs_attention`. |
| `occurrences`, `actions`, `pending`, `not_reached`, `routes`, `list`, `notices`, `hits`, `withheld` | A list of partial objects. Each must match a different element of the response's list; a string value that ends in `:` matches by prefix (a channel kind), and `reason_contains` matches a substring. |
| `occurrence_count`, `pending_count` | The length of that list. |
| `no_occurrence` | No occurrence matches the partial object. |
| `never` | `"NOT_REACHED"`: the response's `never` equals `wording.json` `not_reached`, in order. `never_contains` lists members it must hold. |
| `withheld_empty`, `notices_empty` | The result's `withheld` (or `notices`) is empty. |
| `receipts` | A list of partial receipt matchers `{type, rule, verdict, channel, channel_kind, ref, readback, reply, remaining, recovery, action_mode, never}`. Each must match a receipt appended **during this step**. `ref` is `probe.inputs.withdrawal.ref`; `never: "NOT_REACHED"` is the signed list; `reply_note` is the fixed sentence of design section 6. `receipts_lack` and `receipts_lack_kind` assert none matches. |
| `appended` | The number of receipts (not checkpoints) appended by the step; `appended_at_least` is a floor; `checkpoints_appended` counts checkpoints. |
| `receipts_hold_no` | None of the strings, nor any 12-character piece of one, is in any receipt payload appended so far. |
| `disk_holds_no_text` | The same over every file under the vault, the repository (`.withsay` included) and the temp directory, except `disk_except_paths`. |
| `no_verified_withheld` | No receipt of type `subject.withheld` is VERIFIED. (The runner also checks this after every step: it is the kill rule.) |
| `ledger_verifies` | `withsay verify` exits 0 on the ledger. |
| `no_plain_marker_hash` | No receipt of the step holds the unsalted `sha256` of a folded marker. |
| `exit`, `exit_not`, `exit_in`, `exit_class` | The exit code of a `cli` step; `exit_class` of a wire verify is the exit code the CLI maps to (`2` found, `3` otherwise). |
| `first_line` | `"HEADER"`: the first line of stdout is `wording.json` `header`. `header_count` counts its occurrences. |
| `stdout_contains`, `stdout_lacks`, `stderr_or_stdout_contains`, `stdout_order` | Substrings; `stdout_order: "NOT_REACHED"` means the twelve strings appear in order. `stdout_lacks_words: true` means no line holds a banned word of `wording.json` outside its exceptions. |
| `contains`, `not_contains`, `matches`, `count_of`, `equals_snapshot`, `equals_template`, `mode`, `distinct_placeholders` | `fs_check` assertions. `equals_template` is the full file text in which `<placeholder>` stands for one placeholder of the form `[withheld W-0042 #3]` with this run's withholding id. |
| `result_lacks_keys` | None of the keys appears anywhere in the response. |
| `crashed` | The step ended in the armed kill point. |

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

It checks: ids unique; at least 60 cases; at least 3 cases per rule of design section 6 (the twelve rules, tags matched against receipt expectations); every channel kind of section 3.2; at least 2 cases per red-team tag; the topics of the package brief; each step's `op`; that no `subject.withheld` expectation is VERIFIED; that every marker in a plan is 12 to 512 folded characters and occurs in its subject text; that no case, guard pair or this README uses a banned word outside the exceptions; that no case holds an email, URL, path or real name; that every `guard.json` pair agrees with an independent model of section 8 written in the lint (hits and spans, and no hit for a `missed` pair); at least 40 pairs and the documented limits covered; that `wording.json` holds the lists. The model in the lint is the corpus's own check of itself and is not the implementation.
