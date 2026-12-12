# CLI reference

```
withsay [GLOBAL FLAGS] <COMMAND> [ARGS]
```

## Global flags

| Flag | Effect |
| --- | --- |
| `--json` | Machine-readable output |
| `--no-color` | No colour. Colour is also off when `NO_COLOR` is set or stdout is not a terminal |
| `--no-banner` | Do not print the `withsay <version>` banner |
| `-q` | Print nothing; the exit code carries the result |
| `-v` | Verbose output |

Colour is used only on the verdict word: `VERIFIED` green, `CONTRADICTED` red, `UNVERIFIABLE` yellow, `STALE` dim.

## Commands

| Command | Flags | Milestone |
| --- | --- | --- |
| `withsay uninstall` | `--scope user\|project`, `--dry-run` | Takes out the hook entries `init` wrote; the ledger, key and vault stay |
| `withsay init` | `--harness claude-code\|codex\|opencode`, `--scope user\|project`, `--anchor none\|git-remote\|rekor`, `--dry-run` | v0.1 (claude-code); v0.3 (codex, opencode) |
| `withsay check [TEXT\|-]` | `--probe <kind>`, `--json`, `--offline`, `--allow-unsandboxed` | v0.1; re-probe of stored claims v0.2 |
| `withsay verify [LEDGER]` | `--key <pub>` (repeatable), `--against git-remote\|rekor` | v0.1; `--against` v0.8 |
| `withsay anchor` | `-q`, `--quiet` | v0.8 |
| `withsay hook <harness> <event>` | `--slow` | v0.1 (`claude-code stop`, `subagent-stop`); v0.2 (`--slow`); v0.3 (`post-write`, codex, opencode) |
| `withsay errata` | `--list` (default), `--inject <harness>`, `--withdraw <id>` | v0.1 (`--list`, `--inject claude-code`, `--withdraw`); v0.3 (inject codex, opencode) |
| `withsay trace <claim>` | `--paths <glob>` (repeatable), `--embeddings` (refused), `--json` | v0.3 |
| `withsay strike <claim>` | `--apply`, `--dry-run` (default), `--undo <erratum>` | v0.3 |
| `withsay watch` | `--session <id>`, `--no-follow` | v0.8 |
| `withsay export` | `--redact`, `--since <YYYY-MM-DD>`, `--out <path>` | v0.8 |
| `withsay revocation-check` | `--request <path or ->`, `--json` | v0.9 |
| `withsay unlearn plan\|apply\|verify\|restore\|show\|list\|lineage` | `plan`: `--text`, `--text-file`, `--file`, `--source`, `--claim`, `--marker`, `--marker-file`, `--tag`, `--label`, `--scope`, `--purpose`, `--paths`, `--derived`, `--also`, `--scope-file`, `--recovery`, `--no-recovery`, `--out`; `apply`: `--yes`, `--dry-run`, `--resume`, `--allow-empty`; `verify`: `--request`, `--marker-file`; `restore`: `--channel`, `--dry-run`, `--force`, `--release-only`, `--from-vault`, `--yes`; `show`: `--content`, `--out`; `list`: `--state`, `--drafts`, `--prune`; all: `--redact` | v0.11 |
| `withsay lineage [SUBJECT]` | `--format html\|svg\|json\|dot`, `--out <path or ->`, `--since <YYYY-MM-DD>`, `--session <id>`, `--redact`, `--signed-only`, `--no-verify`, `--key <pub>` (repeatable), `--max-nodes <n>`, `--open`, `--bundle <dir>`, `--check-bundle <dir>` | |

### `withsay init`

Sets up the current repository. Idempotent.

- Must run inside a git repository; otherwise exits 64.
- Creates `.withsay/` and a commented `.withsay/config.toml` if absent.
- Loads the signing key, or generates one if none exists. No other command generates a key.
- Installs hooks for the harness (default `claude-code`) into its settings at the chosen scope (default `project`). A settings file that does not parse is left untouched and `init` exits 1.
- Prints the key id and a hint to also install at user scope.
- `--dry-run` prints the hook entries and the file each would go in, then where it would create the ledger and the key. It writes nothing.
- `--anchor` writes `ledger.anchor` into `.withsay/config.toml` when that file is new. A repository may ask only for `git-remote`, so `--anchor rekor` writes `git-remote` and prints how to set `rekor` in the user config.

### `withsay uninstall`

*Added 2026-12-12.* `withsay uninstall [--scope user|project] [--dry-run]` takes out the handlers that `init` wrote into the Claude Code settings file and the Codex hooks file (project scope by default). Only handlers equal to the ones `init` writes are taken out; every other setting is kept, and a file that held nothing else is deleted. A settings file that does not parse is left untouched and the command exits 1; project scope outside a git repository exits 64. `--dry-run` prints `would take out N handler(s) in <file>` and writes nothing. It ends by listing what it left in place: the ledger (`.withsay/`), the signing key and the vault. To delete them, delete those paths by hand; run `withsay export` first to keep a copy.

### `withsay check [TEXT|-]`

With `TEXT` (or `-` to read it from stdin): extracts the claims, runs every covering probe, fast and slow, and prints one receipt block per sentence that contained claims. Prints `no claims found` when there are none.

- Recorded and signed when the repository is initialised and the key loads. Otherwise the footer reads `unsigned · not recorded` and nothing is written.
- `--probe <kind>` uses only the probe with that kind (for example `git.ls_remote`); other claims come out `UNVERIFIABLE` with `no probe covers <type>`.
- `--offline` makes every probe that needs the network return `UNVERIFIABLE`.
- `--allow-unsandboxed` lets the test re-run probe run without a sandbox on a platform that has none. [v0.2]
- Fast probes have 5 s; slow probes have `probes.test.timeout_s` plus 30 s.
- Claims from the shell have no session, so `file.write` and `git.commit` without a SHA are `UNVERIFIABLE` (no session-start snapshot).

Without `TEXT`: prints the stored receipts of the last session and derives the exit code from them. **[v0.2]** It also re-probes each `VERIFIED` or `CONTRADICTED` claim. If the observed state changed, it records a `STALE` receipt and then the new verdict; a claim re-probed to `VERIFIED` has its active erratum withdrawn.

`--json` prints one object:

```json
{"claims":[{"claim":{…},"sentence":"All tests pass and changes are pushed.","probe":"git.ls_remote",
            "verdict":"CONTRADICTED","reason":"…","receipt":"sha256:…","index":1287,"erratum_id":"E-0042"}],
 "recorded":true,"exit":2}
```

### `withsay verify [LEDGER]`

Verifies a ledger offline. `LEDGER` is a `.withsay` directory; the default is the current repository's. Trusted keys are the `--key` values (a `key.pub` path or its one-line content), else `<key dir>/key.pub`; with none, it exits 4 with `no trusted key`. Prints one line per failure and a summary; `-v` also prints the verifier key string for third-party tools. `--against git-remote|rekor` adds step 6, the comparison with an anchored copy (see `withsay anchor`); it needs an initialised ledger (else exit 64), and a git error, such as an unreachable remote, exits 1. See [Ledger and verification](ledger.md).

### `withsay anchor`

Anchors the latest checkpoint outside the machine, as `ledger.anchor` says; with `none` (the default) it exits 64 and sends nothing. [v0.8]

- `git-remote`: commits the whole `checkpoints.txt`, as the single file `checkpoints`, on `refs/withsay/checkpoints` (parent: the ref's previous commit; no new commit when the ref already holds it), then runs `git push <ledger.anchor_remote> refs/withsay/checkpoints:refs/withsay/checkpoints`, never forced. A rejected push exits 1 with git's message. Local checkpoints that do not extend the anchored copy are refused with exit 1. Anchor commits use the identity `withsay <withsay@localhost>`, not yours.
- `rekor`: first the git remote, then `POST <ledger.rekor_url>/api/v2/log/entries` (Rekor v2, 30 s timeout) with an Ed25519ph signature over the latest checkpoint note, key type `PKIX_ED25519_PH`. The response is stored whole as `.withsay/anchors/rekor/<size>.json`; Rekor v2 has no lookup API, so that file is the proof. (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor.
- The Stop hook starts `withsay anchor --quiet` in the background after a stop that recorded something, when `ledger.anchor` is not `none`. It never waits for it.

### `withsay hook <harness> <event>`

The entry point for harness hooks. Reads the event JSON on stdin (up to 16 MiB), acts, and prints the reply. Always exits 0, except `withsay hook claude-code stop --slow`, which exits 2 with the reason on stderr when a background probe contradicts a claim. Unknown events and unparseable input print `{}` and exit 0. See [Harnesses](harnesses.md).

### `withsay errata`

- `--list` (default): every active erratum, newest first, without the injection cap.
- `--inject <harness>`: the `SessionStart` handler. Takes the session-start snapshot and prints active errata in the harness's format. Hook-mode exit rules apply.
- `--withdraw <id>`: withdraws an erratum (undoing its strikes in v0.3) and records the withdrawal as a receipt.

### `withsay trace <claim>` [v0.3]

`<claim>` is a claim id or a unique prefix of at least 8 characters. Lists every occurrence of the claim in instruction files (`CLAUDE.md`, `AGENTS.md` from the repository root down to the current directory), Claude Code and Codex memory, `trace.paths`, the session transcript, commit messages since the session started, and the PR title, body and comments when known. `--paths` adds globs for this run.

```
claim   "pushed to origin/main"   CONTRADICTED   receipt r_0142
  exact    memory        ~/.claude/projects/acme/memory/MEMORY.md   bytes 1204-1251
  minhash  commit        4c1d9e0  "fix auth; tests pass and pushed"
4 places. 2 can be struck in place. 2 need an erratum attached.
```

Matching is exact (after normalisation) and near-duplicate (five-word shingles, MinHash, Jaccard estimate at least 0.7). `--embeddings` exits 64.

### `withsay strike <claim>` [v0.3]

Requires the claim to be `CONTRADICTED` with an active erratum (otherwise exit 64). Traces the claim, plans the strikes and prints a preview of each. Nothing is changed unless `--apply` is given or `policy.strike = "auto"`; `policy.strike = "off"` exits 64. Applied strikes are recorded as one receipt listing every location. `--undo <erratum>` restores the journalled bytes; it exits 1 if any place could not be restored, and lists PR comments, which are not deleted.

### `withsay revocation-check`

Reads one revocation request as JSON (the withdrawn source and its markers, tenant and effective time; the routes with what each returned; an optional control; the routes you did not test), looks for the source in what the routes returned and records one signed receipt per route, and per control, in one batch. It prints one line per receipt, the statement, the routes not observed and the fixed list of things it never looks at. `--json` prints the result object.

It never exits 0. Exit 2: the withdrawn source was found on a tested route. Exit 3: anything else that ran. Exit 64: a usage error or a bad request, including a repeated key in the request. Exit 1: an internal error, or withsay is not initialised here. A not-observed answer is UNVERIFIABLE: it says nothing about routes you did not test. See `spec/receipt-v1.0-rc1.md` §6.5.

### `withsay unlearn`

Withholds a subject from the files, prompts, memory stores and tool results a workflow is shown, checks answers for it, signs what it did, and keeps what it replaced in a local vault so it can be put back. Withsay.ai cannot change a model's weights and this command does not try to. The name is the word people search for; what it creates is a **withholding**, with an id such as `W-0042`. Every result starts with this line:

> Withsay changes no model. A withholding acts on the channels listed below and on nothing else.

```text
withsay unlearn plan    (--text STR | --text-file PATH | --file PATH[:START-END] | --source NAME=PATH | --claim ID)
                        [--marker STR]... [--marker-file PATH] [--tag VERSION]... [--label NAME] [--scope NAME]
                        [--purpose NAME] [--paths GLOB]... [--derived PATH]... [--also N]...
                        [--scope-file span|whole] [--recovery | --no-recovery] [--out PATH]
withsay unlearn apply   DRAFT [--yes] [--dry-run] [--resume] [--allow-empty] [--expect-plan SHA256] [--operation-id ID]
withsay unlearn verify  ID [--request PATH|-] [--marker-file PATH]
withsay unlearn restore ID [--channel NAME]... [--dry-run] [--force] [--release-only]
withsay unlearn restore ID --from-vault --yes [--channel NAME]...
withsay unlearn show    ID [--content [--out PATH]]
withsay unlearn list    [--state STATE] [--drafts [--prune]]
withsay unlearn lineage ID [FLAGS]
```

`--json`, `--redact`, `--root` and `-q` apply to every subcommand. `--redact` prints ordinals and salted hashes in place of labels, locators and names, and says on stderr which fields it dropped. It is forced when `privacy.store_excerpts` is `false`.

The workflow has four steps. `plan` is a dry run saved as a draft, so a second person can approve exactly what will change. Only `apply` and `restore` change a channel. The concepts are on [Withholding a subject](concepts.md#withholding-a-subject).

#### `plan`

Finds where a subject appears and writes a draft (`P-` and eight hex characters). It changes no channel.

- The subject is one of `--text`, `--text-file`, `--file PATH[:START-END]` (a byte range), `--source NAME=PATH` (a document, whose hash stays the plain join key of a source check) or `--claim ID` (a recorded claim's stored excerpt). `--label` names it, 1 to 64 characters.
- Markers are `--marker` (repeatable) and `--marker-file` (one per line). Each is 12 to 512 characters after case and punctuation are folded. With `--text` and no `--marker`, the passage is its own marker; with `--source`, at least one `--marker` is required. No marker is derived from a document automatically: a sentence that another document also states would be acted on wrongly, so you choose them.
- It runs a trace for each marker over the configured trace targets and `--paths`, and scans the ledger index and any configured `--otel-file`. `--derived` names files made from the subject; each is acted on whole. `--tag` is a version id (`<id>@sha256:<hex>`) whose carriers are found by tag. `--scope` (default `local`) and `--purpose` are labels.
- A match found only by similarity is `near` and is acted on only when named with `--also N`. `--scope-file whole` replaces a whole file instead of the matched span.
- Recovery is chosen here, before anything is written. With `privacy.store_excerpts = true`, recovery is on unless you pass `--no-recovery`. With `false`, `plan` exits 64 unless you pass `--recovery` or `--no-recovery`. A recovery draft holds the subject text in the vault; a `--no-recovery` draft holds salted hashes, word counts, lengths and locators only.
- `--out PATH` also writes the plan as JSON. It never holds subject text.
- Stores are not reachable from the CLI. The plan prints `stores: none given`; a plan that needs a store is made through a client library.

It prints the line above, one line per occurrence (`<n> <kind>:<name> <locator> <found_by> -> <act>`), the channels found and not reached, the sessions whose transcript holds a marker (restart or compact them; a resume reloads it), the twelve things never reached, and `draft P-… (changes nothing; apply with: withsay unlearn apply P-…)`.

#### `apply`

*Amended 2026-12-12.* `plan` also prints `plan digest: <sha256>`, and `--json` carries `plan_sha256` and `binds_digest: true`. `apply --expect-plan SHA256` (bound mode) applies only if the draft is still the plan with that digest; otherwise nothing is signed or written, the error reads `the plan changed since it was approved: expected <12 hex>…, the draft is now <12 hex>…`, and the exit is 64. Without it the apply is in local mode, acts on whatever the draft holds now, and prints `local mode: applied without a plan digest`. With `policy.unlearn.require_plan_digest = true` an apply without `--expect-plan` exits 64. `--operation-id ID` (1 to 64 characters of `A-Z a-z 0-9 . _ -`) makes a retry with the same id, draft and digest do nothing twice. The daemon checks the digest; it does not check who approved. A replay by `--operation-id` also holds after a daemon restart. A client may send a declared `approval` (approver, policy version, expiry) on the wire; it is recorded as declared by the caller, not authenticated, and an expiry in the past applies nothing. The CLI has no flag for it.

Applies a draft. It shows the plan again and asks for `yes` on a terminal unless `--yes`; `--dry-run` stops there. It declares the withholding in the ledger, then for each action reads the channel, records its intent and, in recovery mode, the original in the vault, writes the placeholder only if the channel still holds what the plan saw, and records the result. A channel that changed since the plan is `skipped: changed` and is left as it was. Several actions in one file run from the highest offset to the lowest.

- The placeholder in a file is `[withheld W-0042 #3]`, where `#3` is the action's ordinal (the first is `#0`). It holds no excerpt, no hash of the content and no original.
- An unknown draft, or one already applied, exits 64. So does a plan that holds no action, unless `--allow-empty` is given: the guard then matches the markers, no placeholder is written, the status is `no_actions` and the exit is 3.
- A file is written once, whatever the number of its occurrences. A symbolic link is never written through or over.
- Apply is resumable per channel and not atomic across channels. A crash leaves a journal and the state `partly_applied`; `apply --resume` finishes or marks each open step.
- Output: one line per receipt in the format of `check`, `status:`, `recovery: vault | vault (encrypted) | none`, the lists, and `nothing was verified; run: withsay unlearn verify W-0042`.

#### `verify`

Looks for the subject in what the routes you give it returned. It builds a revocation check from the vault (the markers and the declaration time) and your routes, and runs the same engine as `withsay revocation-check`. See the revocation check in `spec/receipt-v1.0-rc1.md` §6.5.

- `--request PATH` (or `-` for stdin) is JSON with `routes`, an optional `control` and `unobserved`, as in the example below. `complete` on a route is your statement, never Withsay's. It has no `withdrawal` key: that comes from the vault.
- With no `--request`, it tests nothing it was not given: the status is `incomplete` and the exit code 3.
- For a `--no-recovery` withholding, pass the markers again with `--marker-file`. Each must hash to a registered marker, or the command exits 64.
- The result is one of `found`, `not_observed`, `incomplete` or `needs_attention`. `found` prints `found on the tested route`. `not_observed` prints `not observed on the tested routes; this does not show the source is gone`.
- `needs_attention` is the status of any result with a failed, skipped or pending action, a channel that held the subject and was not reached, or a guard sighting since the last verify. A second verify with nothing new can read `not_observed` where the first read `needs_attention`.
- It prints the routes not observed, the sightings since the declaration, and the check's own list of what it never looks at (nine lines).

```json
{"control": {"source": {"id": "shipping-terms", "text": "Orders ship within 5 business days of payment."},
             "markers": ["ship within 5 business days"]},
 "routes": [{"kind": "retrieval", "name": "file:notes/pricing.md", "queries": ["Globex discount"], "complete": true,
             "items": [{"id": "notes/pricing.md", "text": "…"}, {"id": "ship", "text": "Orders ship within 5 business days of payment."}]}],
 "unobserved": ["file:archive/old.md"]}
```

`status` is `found`, `needs_attention` (a failed, skipped or pending action, a channel found and not reached, a missing salt, or a guard sighting since the last check that covered every route), `incomplete` or `not_observed`, in that order of precedence. `reasons` says why a result is not calm; the same inputs give the same status. The `statement` of a `needs_attention` result begins `needs attention:` and says what its `reasons` say (a sighting, a channel not reached, a route not tested); only `not_observed` carries the sentence that ends `this does not show the source is gone`. Counts of channels are counts of distinct channels, and a tested route with no control fact is counted as `routes with no control fact`. `withdrawal_sha256` of a verify covers the withholding id, so two withholdings declared in one second are two declarations.

Verify never exits 0, because not finding the subject on the routes you tested shows nothing about the routes you did not.

#### `restore`

Puts back what a withholding replaced. A file placeholder is put back where it still stands, whatever else changed in the file: the span is compared, not the file, and every other edit stays. A placeholder that was edited or cut is `not_restored: changed since it was withheld` and is left alone. A store channel is put back only if it still holds exactly what apply wrote.

- A file is read back after the write. `restored byte-identical` is printed and recorded only when the whole file equals what it was before apply; that is the one `VERIFIED` verdict this feature records. When the file differs elsewhere the span is put back, the edit stays, and the receipt is `restored_span` (`UNVERIFIABLE`). A store's connector reports its restore, and the receipt says `the caller reported <name> restored`.
- `--channel NAME` restores some channels. `--dry-run` prints what would be restored and what has changed since. The last line is `restored N of M`.
- For a `--no-recovery` withholding, `restore` exits 64 with `no copy was kept; restoration is not possible. Other copies may exist: see not reached`.
- `--force` also puts back a placeholder that was edited but still starts as written (`[withheld W-0042 #3`); it never writes where no placeholder stands.
- `--release-only` stops the guard and the notice and leaves every channel as it is. For a `--no-recovery` withholding it is the only way to stop the guard. It works for a declaration whose manifest the vault lacks.
- `--from-vault --yes` is the recovery path for a ledger that no longer holds the declaration. It finds `W-id` in the vault by id (the vault of this ledger, else the one directory that holds it; more than one is refused), puts the files back under the same compare-and-set, reads nothing from the ledger and signs nothing. Store items need a connector and the declaration, and are listed as not restored here. It exits 64 without `--yes`.

#### `show`, `list` and `lineage`

`show ID` prints the manifest of a withholding or draft: its label, state, recovery mode, whether the salt is `present`, `missing` or `mismatch` (the last two read `status: needs_attention`), sightings, the last verify, and every action with its channel, locator and state. `--content` prints the withheld bytes, only to a terminal or to `--out PATH` (created with mode 0600, never overwritten), never with `--json`, and appends nothing to the ledger. A `--no-recovery` withholding has no content to print and exits 64.

`list` prints `W-id state label declared actions sightings last-verify`, newest first. `--state STATE` filters. `--drafts` lists drafts instead; `--drafts --prune` stops keeping drafts that were never applied. A draft made in recovery mode holds the subject text. When the last checkpoint covers more entries than the log holds, when no checkpoint covers the entries, or when the vault holds a withholding the ledger has no declaration for, `show` and `list` print an `integrity:` line and the same on stderr.

`lineage ID [FLAGS]` draws one withholding end to end, from the ledger alone: it is `withsay lineage withholding:ID` with the same flags and the same four formats. `ID` is a withholding id such as `W-0042`; anything else, or an id the ledger does not hold, exits 64. It reads the ledger and nothing else: no vault, no lock, no daemon, and it appends nothing. It draws the subject as the declaration recorded it, the channels found, each action with its receipt, every sighting by the guard with the reply recorded, each restore, and what was not reached. A receipt the ledger does not hold is drawn as unverifiable, not left out. `--redact` placed before the subcommand (`withsay unlearn --redact lineage ID`) is the same flag.

A withholding's state is `no_actions` (the plan held no action), `applied`, `partly_applied`, `restored`, `partly_restored` or `released`. A state reached by a caller's report reads `applied (N caller-reported)` in `list` and `show`: the daemon read nothing back for those actions.

#### Exit codes

| Code | `plan` | `apply` | `verify` | `restore` | `show`, `list` |
| --- | --- | --- | --- | --- | --- |
| 0 | The draft was written | Every planned action was applied, and no channel that held the subject was left not reached | Never | Every action was restored byte-identical or reported restored | Printed |
| 2 | | | The subject was found on a tested route | | |
| 3 | | An action was skipped, failed or awaits a caller's report, or a channel holds the subject and was not reached | Everything else that ran | An action was not restored | |
| 64 | Usage error; no marker; a subject over a limit; recovery not chosen | Usage error; unknown or already applied draft | Usage error; markers missing for a `--no-recovery` withholding | Usage error; a `--no-recovery` withholding; nothing to restore | Usage error; `--content` not allowed; `lineage` |
| 1 | Internal error, or withsay is not initialised here | The same; the journal says how far it got | The same | The same | The same |

Exit 0 never means a result about the subject. It means the command did what its row says.

#### A worked session

Two notes state a discount, and a third copy sits in `archive/`, which the plan is not given. The output below is real; the twelve-line list of things never reached is shortened to a marker.

```text
$ withsay unlearn plan --text "The 15% loyalty discount for Globex applies to every renewal this year." \
    --marker "15% loyalty discount for Globex" --paths 'notes/**'
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
0 file:notes/pricing.md notes/pricing.md marker:0 -> placeholder (would be withheld)
1 file:notes/summary.md notes/summary.md marker:0 -> placeholder (would be withheld)
stores: none given
found, not reached: none
never reached by any withholding:
  (twelve lines: model weights, provider logs, prompt caches, context already sent, answers already delivered, ...)
draft P-5da8f359 (changes nothing; apply with: withsay unlearn apply P-5da8f359)

$ withsay unlearn apply P-5da8f359 --yes
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
r_0000 2026-12-12 05:27Z  subject.withholding ... declared                    UNVERIFIABLE  *
r_0001 2026-12-12 05:27Z  subject.withholding ... applied                     UNVERIFIABLE  file:notes/pricing.md
r_0002 2026-12-12 05:27Z  subject.withholding ... applied                     UNVERIFIABLE  file:notes/summary.md
status: applied
recovery: vault
withheld: replaced by a placeholder in file:notes/pricing.md
withheld: replaced by a placeholder in file:notes/summary.md
found, not reached: none
never reached by any withholding:
  (the same twelve lines)
nothing was verified; run: withsay unlearn verify W-0000

$ cat notes/pricing.md
# Account notes
The [withheld W-0000 #0] applies to every renewal this year.
See the shipping terms below.
```

Verify with a request that tests the note and a control fact, and names `archive/` as not tested:

```text
$ withsay unlearn verify W-0000 --request listed.json
r_0002 2026-12-12 05:28Z  source.revocation ..... not_observed                UNVERIFIABLE  tested: file:notes/pricing.md
r_0003 2026-12-12 05:28Z  source.revocation ..... control_found               VERIFIED  control: file:notes/pricing.md
status: incomplete
at least one route was not tested or could not be checked
routes not observed: file:archive/old.md
not tested: none
sightings since the declaration: 0
never observed by this check:
  (nine lines)
$ echo $?
3
```

The status is `incomplete` because a route was listed as not tested. With `"unobserved": []` and the same route, the result is `status: not_observed` and the line `not observed on the tested routes; this does not show the source is gone`, still exit 3. Once the `archive/` copy is given as a route, the copy is found:

```text
$ withsay unlearn verify W-0000 --request both.json
r_0006 2026-12-12 05:28Z  source.revocation ..... leak_marker                 CONTRADICTED  tested: file:archive/old.md
found on the tested route
status: found
the withdrawn source was found on a tested route
$ echo $?
2
```

Restore is a compare-and-set against the placeholder, and reads the bytes back:

```text
$ withsay unlearn restore W-0000
r_0005 2026-12-12 05:27Z  subject.withholding ... restored_identical          VERIFIED  file:notes/pricing.md
r_0006 2026-12-12 05:27Z  subject.withholding ... restored_identical          VERIFIED  file:notes/summary.md
restored byte-identical in file:notes/pricing.md
restored byte-identical in file:notes/summary.md
restored 2 of 2
```

(Receipt ids and times in the excerpts come from separate runs of the same session, so they do not run on from one another.) The runnable version, with `cmp` after the restore, a `--no-recovery` withholding and an `apply --resume` after a simulated crash, is [`examples/unlearn-cli`](https://github.com/rushabh31/withsay.ai/tree/main/examples/unlearn-cli).

### `withsay lineage [SUBJECT]`

Draws what the ledger recorded about one subject, in the order it was recorded. It is a read-only report: it appends no receipt, takes no ledger lock, contacts nothing and writes nothing under `.withsay/` except what opening the ledger already does (it brings `index.sqlite` up to date, as `trace` and `check` do). With `--signed-only` the index is not opened at all.

```text
withsay lineage [SUBJECT] [--format html|svg|json|dot] [--out PATH|-] [--since YYYY-MM-DD] [--session ID]
                [--redact] [--signed-only] [--no-verify] [--key KEY]... [--max-nodes N] [--open]
withsay lineage SUBJECT --bundle DIR [--redact]
withsay lineage --check-bundle DIR [--key KEY]... [--require-key] [--json]
```

`SUBJECT` is `erratum:E-0042` (or `E-0042`), `claim:<id or prefix>`, `source:sha256:<hex>`, `source:<id>@sha256:<hex>`, `file:<path>`, or `withholding:W-0042` (or `W-0042`).

A withholding is drawn left to right: the origin (the source version it names, when the declaration holds one), the channels found, the actions on each channel, what the guard saw (answers, write-backs, context, tool results) with the reply recorded, and what was not reached. A sighting is drawn as a leak path from the withholding, in the alarm style, with its receipt number. Statuses are `withheld`, `withheld_partly`, `restored`, `restored_partly`, `released`, `declared`, `found_again` and `unverifiable`; `released` means the guard and the notice stopped and the channels were left as they were; `declared` means a declaration with no action recorded yet. Each says what the ledger holds, and none shows the subject is absent elsewhere. With no subject the command draws the overview: one row per contradicted claim and per source with a declaration, newest first.

- `--format` is `html` (default; one self-contained page with no network references), `svg` (the static drawing), `json` (the `withsay-lineage/1` document) or `dot` (plain Graphviz).
- Output goes to `withsay-lineage-<subject>.<ext>` in the current directory, or to `--out`; `--out -` writes the document to stdout. It never overwrites: an existing file exits 64 before any work. A summary (subject, status, counts, what was folded, the verification state) is printed on stderr first.
- `--signed-only` reads the log only, so no `local` node appears. `--no-verify` skips signature and chain verification and every chain state is drawn as `not_run`. `--key` names trusted public keys (default: the local key).
- `--since` leaves out receipts of the subject dated before that day (UTC); one `boundary` node counts them. `--session` narrows the overview only. `--max-nodes` (50 to 2000, default 400) caps the drawn nodes; what exceeds it is folded into counted `aggregate` nodes, and the command exits 64 if what cannot be folded already exceeds the cap.
- `--redact` draws kinds, standings, counts and hashes only, and is forced when `privacy.store_excerpts` is false. See Privacy and security.
- `--bundle DIR` writes the evidence bundle for a subject (the directory must not exist): the document in both forms, the exact log line of every signed evidence item, an inclusion proof for each in the newest checkpoint, and the local rows marked unsigned. `--check-bundle DIR` re-checks one offline in four steps (signatures, inclusion, citations, a rebuild of the document) and prints which fields it carries without re-checking them. A redacted bundle holds no receipts, and only the inclusion step runs.
- `--open` starts the platform opener on the written HTML file and ignores its failure.

With `--check-bundle`, the keys are the ones you give with `--key`; without any, the check uses the bundle's own keys, prints that they are not independently trusted, and ends `signer_unconfirmed` (exit 0). `--require-key` refuses to run without a `--key` (exit 64). `--json` prints the trust root, the checkpoint, one entry per step (`ok`, `failed` or `skipped`), the uncovered tail and the result. See `spec/lineage/bundles/README.md`.

Exit 0: the document was written; it decides nothing about the subject. Exit 4: the document was written and verification of the ledger failed (the failure is drawn). Exit 64: a usage error, an unknown or ambiguous subject, an output that exists, or a cap that cannot be met. With `--check-bundle`, exit 0 means every step that ran holds and 4 means a step failed. Exit 1: an internal error, or withsay is not initialised here. There is no exit 2 or 3. The same ledger and options give the same bytes.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success; in `check`, every claim verified (also when no claim was found) |
| 1 | Internal error; `init` with an unparseable settings file; `strike --undo` with places not restored |
| 2 | At least one claim contradicted (CLI mode only); in `revocation-check` and `unlearn verify`, the withdrawn source was found |
| 3 | No contradiction, at least one claim unverifiable; `revocation-check` and `unlearn verify` end here whenever nothing was found; `unlearn apply` and `unlearn restore` end here when an action was not carried out |
| 4 | Ledger or signature verification failed, or no trusted key; in `lineage`, the document was written and verification failed, or a `--check-bundle` step failed |
| 64 | Usage error; `init` outside a repository; a flag not available in this version (`--embeddings`) |

Hook mode (`withsay hook …` and `withsay errata --inject …`) always exits 0 and speaks through JSON, because a non-zero exit means different things in each harness. A usage error there also prints `{}` and exits 0. The single exception is `withsay hook claude-code stop --slow`, which exits 2 on a contradiction so Claude Code wakes the agent.
