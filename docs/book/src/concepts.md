# Concepts

## Claims

A claim is any statement by an agent that something is done. Withsay.ai reads claims from the agent's last message (Claude Code's `last_assistant_message`), not by parsing the transcript, and finds them with fixed rules, not a model.

How a message becomes claims:

1. The Markdown is split into blocks. Code blocks, block quotes (quoted tool output), HTML and tables are skipped.
2. Each block is split into sentences.
3. Text that makes no claim is skipped. Questions and instructions to the user ("run `cargo test`") skip the whole sentence. A future cue ("I will push", "next step"), a negation ("tests did not pass") or a conditional ("once you merge") skips only its own clause, a stretch split at a comma, a semicolon, `and` or `but`: "I pushed to origin/main and I'll open a PR tomorrow." gives one `git.push`. A sentence that opens with a conditional is conditional throughout. (Amended 2026-12-12.)
4. Quoted text is not the agent's claim: a span inside `"…"`, `“…”`, `„…“`, `«…»`, `'…'`, `‘…’` or a backtick span of any length is skipped, and so is a block quote introduced by `>`. An apostrophe inside a word ("didn't") or ahead of an elided one ("'til", "'90s") does not open a quotation. (Amended 2026-12-12.)
5. Hedged sentences ("should now pass", "I believe it is pushed") are kept, marked `hedged: true`, and witnessed like any other claim. A hedge counts when it opens the sentence or sits in the clause that holds the verb.
6. A verb phrase plus an object becomes a typed claim. A sentence with two assertions yields two claims: "All tests pass and changes are pushed." gives one `test.pass` and one `git.push`.

Each claim records its type, its object (remote, ref, path, PR number, version, URL), a SHA-256 of the normalised claim text, a short excerpt (see [Privacy](privacy-security.md)), and where it came from (harness, session, turn, agent id, transcript hash).

### Claim types

| Type | Example | Built-in probe | Milestone |
| --- | --- | --- | --- |
| `git.push` | "pushed to origin/main" | `git.ls_remote` | v0.1 |
| `git.commit` | "committed the fix" | `git.head` | v0.1 |
| `git.clean` | "working tree is clean" | `git.status` | v0.1 |
| `file.write` | "updated `config.toml`" | `files.hash` | v0.1 |
| `test.pass` | "all tests pass" | `tests.rerun` (only when a test command is configured) | v0.2 |
| `pr.open`, `pr.merge` | "opened PR #42" | `github.pull` | v0.2 |
| `ci.pass` | "CI is green" | `github.checks` | v0.2 |
| `pkg.publish` | "published 0.3.1" | none | — |
| `deploy.live` | "deployed" | none | — |
| `task.done` | "task is complete" | none | — |

Types without a built-in probe are `UNVERIFIABLE` unless you add a [custom probe](#custom-probes).

## Verdicts and the state machine

A probe reads state and returns what it observed. A pure function, `decide`, turns the observation into a verdict. No model is involved.

| Verdict | Meaning |
| --- | --- |
| `VERIFIED` | The observation agrees with the claim. |
| `CONTRADICTED` | The observation conflicts with the claim. Only this verdict creates an erratum, and only this can be struck. |
| `UNVERIFIABLE` | No probe covers the claim, or the probe could not read the state (offline, no token, timeout, no session-start snapshot). |
| `STALE` | A re-probe saw different state from the one recorded. [v0.2] |

A claim moves through these states:

| From | Event | To |
| --- | --- | --- |
| `UNWITNESSED` | a covering probe starts | `PENDING` |
| `UNWITNESSED` | no probe covers the claim | `UNVERIFIABLE` |
| `PENDING` | observation agrees | `VERIFIED` |
| `PENDING` | observation conflicts | `CONTRADICTED` |
| `PENDING` | probe error or timeout | `UNVERIFIABLE` |
| `VERIFIED` or `CONTRADICTED` | a re-probe sees changed state | `STALE` [v0.2] |
| `STALE` | re-probe agrees / conflicts | `VERIFIED` / `CONTRADICTED` [v0.2] |
| `STALE` | re-probe fails | `STALE` [v0.2] |

Every transition into `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE` or `STALE` is a signed receipt in the ledger. `PENDING` is not written separately; the probe's start time in the receipt records it.

## Probes

Probes are read-only. They never change the repository, the remote or the working tree. Fast probes run inside the stop hook; slow ones run in the background.

- **`git.ls_remote`** (fast). Runs `git ls-remote` against the named remote, the branch's upstream, and then every other configured remote. A push to any of them, a fork included, is `VERIFIED` with that remote named. It is `CONTRADICTED` only when every remote was read and none has the commit. A shallow clone, a remote tip that is not in the local object database, or an unreachable remote gives `UNVERIFIABLE`.
- **`git.head`** (fast). With a SHA in the claim: does that commit exist. Without one: compares local branches with the session-start snapshot. `CONTRADICTED` only when no local branch moved since session start **and** the tree has uncommitted tracked changes.
- **`git.status`** (fast). `CONTRADICTED` only for tracked changes. Untracked files alone give `UNVERIFIABLE`.
- **`files.hash`** (fast). Resolves the written path to exactly one file and compares it with the session-start snapshot. An unchanged file is `CONTRADICTED`; a path that matches zero or several files is `UNVERIFIABLE`.
- **`tests.rerun`** (slow) [v0.2]. Checks out HEAD in a separate `git worktree`, runs `probes.test.command` there in a sandbox with no network, a scrubbed environment and a timeout, reads the machine-readable results, then deletes the temporary worktree. A claim that said "all" tests pass is `CONTRADICTED` if any test was skipped; a plain "tests pass" is `VERIFIED` with the skip count in the reason.
- **`github.pull`** (fast) and **`github.checks`** (slow) [v0.2]. Read pull requests, check runs and the combined status from the GitHub API, with an ETag cache. A missing PR is `CONTRADICTED` only for an authenticated request. A pull request closed without a merge does not confirm "opened a PR": that is `UNVERIFIABLE`, and a merged one confirms it. (Amended 2026-12-12.)

`file.write` and `git.commit` without a SHA need a session-start snapshot, taken by the `SessionStart` hook. Without one (for example `withsay check` from your shell) they are `UNVERIFIABLE`.

### Custom probes

Any executable named `withsay-probe-<claim type>` on your `PATH` covers that claim type when no built-in probe does, for example `withsay-probe-deploy.live`. Withsay.ai writes one JSON line to its stdin and closes it:

```json
{"claim":{"id":"01JF…","type":"deploy.live","text_sha256":"…","excerpt":"deployed","hedged":false,"object":{},"source":{…},"extracted_by":"rules@0.1.0","state":"PENDING"}}
```

The probe prints one line:

```json
{"verdict":"VERIFIED","observed":{"version":"1.4.2"}}
```

`verdict` is `VERIFIED`, `CONTRADICTED` or `UNVERIFIABLE`. A non-zero exit, a timeout (10 s), a malformed line or an `observed` object over 4 KiB makes the claim `UNVERIFIABLE`. The probe runs with the repository root as its working directory. The receipt records its kind as `custom.<type>`.

## Tier 0: the run's own tool calls

In agent frameworks the world is the agent's own tools, and a claim is checked against the tool calls of its run (tier 0). The site's [Verdicts](https://github.com/rushabh31/withsay.ai/blob/main/docs/site/content/docs/concepts/verdicts.mdx) page has the full rules; the parts that changed on 2026-12-12 are these.

**Which call names the claim.** A call names a claim's id when one string or number leaf of its arguments or result, taken alone, equals the id (`exact`), or contains it with a non-alphanumeric character or the leaf's edge on both sides, or equals it when only letters and digits are compared, so `A17` stands for `A-17` (`bounded`). `A-17` is not found in `A-170`, `17` is not found in `1700`, and `A` and `17` in two fields are not `A-17`. A call that the older, looser test would have matched gives UNVERIFIABLE with `reason_code: "target_mismatch"`.

**Evidence levels.** Every tier-0 and tier-1 verdict carries `evidence`, and each level supports one sentence:

| Level | Meaning | The sentence it supports |
| --- | --- | --- |
| `E0` | asserted | the agent reported it |
| `E1` | invoked | the request was sent |
| `E2` | accepted | the provider accepted it |
| `E3` | confirmed by the system of record | the system of record shows it |
| `E4` | reconciled against a second record | two records agree |

No probe produces E4 today. Without a tool contract a trace gives at most `E2`. A write call that returned nothing, or a result that is empty all the way down (`{"items": []}`), is still VERIFIED (`matched`) and says `E1`; that row is pinned by the conformance corpus. Source-grounding verdicts carry no `evidence`.

**Tool contracts.** A value of the `tools` map may be an object: `{"effect": "write", "operations": ["refund"], "id_arg": "order_id", "done": {"path": "status", "equals": ["succeeded"]}, "pending": {"path": "status", "equals": ["pending", "processing"]}}`. Only `effect` is required. `operations` bind a call to the claim's verb (`effect_mismatch`), `id_arg` names the one argument read for the id, `done` gives `E3` when it holds on the result, and `pending` holds a call back (`pending_in_body`). A contract is declared by the caller and never inferred from a tool name.

**`min_evidence`.** `context.min_evidence` (`"E1"` to `"E4"`) turns a VERIFIED below that level into UNVERIFIABLE (`evidence_below_minimum`) before it is signed. It is an argument of `Client.witness`; the adapters have no option for it.

**`reason_code`.** `target_mismatch`, `effect_mismatch`, `pending_in_body` and `evidence_below_minimum` sit on a `weak` verdict (UNVERIFIABLE). `duplicate_items` sits on `count_short`: a claim of distinct items counts repeats once, reading a path by its normal form (case, `./`, doubled and trailing slashes, `%XX` other than an encoded slash), a URL by its scheme, host and path, and an id without case or outer spaces.

**`uncovered_text`.** With structured claims, the daemon still reads the final text, and a coding claim in it that no structured claim covers is listed as `{"type", "excerpt", "why": "not_in_report"}`. The list is advisory and unsigned, and covers the claim types above only: a business action written in prose is not found in text.

## Unverifiable is an answer

A wrong contradiction costs more trust than a miss. So:

- A probe error is never evidence against the agent. No network, no token, a timeout or a missing snapshot all give `UNVERIFIABLE`.
- Probes are conservative: a push to a fork, a shallow clone, an expired token, a dirty submodule or an ambiguous path ends as `VERIFIED` or `UNVERIFIABLE`, not `CONTRADICTED`.
- The reason says what is missing, for example `no probe covers deploy.live` or `no session-start snapshot`, so you can add it.
- An unverifiable claim is never struck and creates no erratum.

## Struck, not erased

When a claim is contradicted, Withsay.ai records an **erratum** (`E-0001`, `E-0002`, …) that cites the receipt. The erratum text states what was observed and when:

```
Struck 2026-12-10: 'pushed to origin/main'. The remote did not contain a71b3f2 (receipt sha256:…).
```

Errata are:

- **Injected** into the agent's context at the next session start, newest first, capped at 1500 bytes.
- **Withdrawn** automatically when a later claim with the same text and type is `VERIFIED` (the push happened later), or by hand with `withsay errata --withdraw <id>`. Withdrawal is itself a receipt.

**[v0.3]** `withsay trace` finds where the claim was repeated, and `withsay strike` marks it there:

| Artifact | What a strike does |
| --- | --- |
| Markdown memory and instruction files | `~~original claim~~ [erratum E-0042: <reason>; receipt sha256:<first 12 hex>…]` |
| Plain-text notes | The line is prefixed `STRUCK E-0042:` and the erratum follows on the next line |
| Transcripts | Never edited; the erratum is injected instead |
| Commits | A local `git notes --ref=withsay` note; history is never rewritten. Withsay.ai prints the `git push <remote> refs/notes/withsay` command and never pushes it itself |
| Pull requests | A comment through the API; the PR body is not edited |

Only exact matches are edited; near-duplicates are listed but not changed. The default policy is `propose`: Withsay.ai shows the patch and waits for approval. Every edit is journalled before it is written, so `withsay strike --undo <erratum>` restores the exact original bytes. If a file changed after the strike, undo restores the places where the struck text is still intact and reports the rest.

A `PostToolUse` hook on `Edit|Write` refuses a write that re-asserts a struck claim, and lets the struck copy itself through. [v0.3]

## Withholding a subject [v0.11]

> Withsay changes no model. A withholding acts on the channels listed below and on nothing else.

That is the first line of every result of `withsay unlearn`. The command is named for the word people search for. What it creates is a **withholding**, with an id such as `W-0042`. Withsay.ai cannot change a model's weights. A model that was trained or fine-tuned on a subject can still state it with every channel withheld; the output guard sees that only when the answer repeats the subject's words.

A withholding works on the application layer. It replaces a subject, in the channels you give it, with a placeholder. It checks answers for the subject, signs what it did, and keeps what it replaced in a local vault so the channel can be put back.

**The subject** is declared by you: an id, the text or its hash, 1 to 16 markers (each 12 to 512 characters after case and punctuation are folded), optional version tags, a scope and a list of derived files. No marker is derived from a document automatically.

**Channels** are a closed list: `file` and `instructions` (acted on by the daemon), `store` and `vector` (a memory store, acted on by a connector in your process and reported), `context` and `tool_result` (rewritten only when you ask), `output` (an answer, sent back), and `transcript`, `checkpoint`, `log`, `ledger` and `history`, which Withsay can see and never edits. A memory store is acted on by its connector; Withsay signs that the report was made and what the read-back was, as `applied_reported`, never as something it observed.

**The four steps.** Only `apply` and `restore` change a channel.

1. `plan` finds the occurrences and writes a draft. It changes nothing, and a second person can approve exactly that draft.
2. `apply` declares the withholding in the ledger and, for each action, records the original in the vault and writes the placeholder only if the channel still holds what the plan saw. The placeholder in a file is `[withheld W-0042 #3]`; in a request rewrite it has no `#n`. It holds no excerpt and no hash of the content.
3. `verify` runs the revocation check over the routes you give it. It never exits 0: exit 2 means the subject was found on a tested route, exit 3 is everything else. The result reads `found`, `not_observed`, `incomplete` or `needs_attention`. `needs_attention` means a channel that held the subject was found and not reached, an action is pending or failed, or the guard saw the subject again since the last verify.
4. `restore` puts a channel back only if it still holds exactly what apply wrote, and reads the bytes back. `restored byte-identical` is the only `VERIFIED` verdict this feature records.

**The vault** is outside the repository, under `WITHSAY_HOME`, with directories 0700 and files 0600. It is a copy of the subject on the same machine, and an agent that runs as the same user can read it. See [Privacy and security](privacy-security.md). `--no-recovery` keeps no copy, and then `restore` is refused.

**The guard** matches the subject by salted hashes of word windows, so it works without clear text. It sends back a final answer that repeats the subject, refuses a write of it through a connector or the post-write hook, and, only if you turn it on, replaces it in a model request or a tool result. Each match is signed as `found_in_output`; whether the harness honoured the reply is not recorded, unless the host reports it with `delivery_report`; that report is the host's word, signed as declared by the host and not observed by Withsay.ai. A block is one retry: the same text sent again is let through and signed as `delivered_after_block`. A scan cut at a bound, a lost or replaced salt, and a log that does not fit its last checkpoint are reported, never silent. Anyone who can write `.withsay/` can switch the guard off; see [Privacy and security](privacy-security.md).

**Three lists** come with every result: what was acted on, what was looked at and not acted on, and what was never reached (a fixed list of twelve, in [Limitations](limitations.md)). `not_observed` is a statement about the routes tested at one moment, and it does not show that the subject is absent anywhere. Every `subject.withheld` receipt is `UNVERIFIABLE` or `CONTRADICTED`; none is `VERIFIED`.

The commands and exit codes are in the [CLI reference](cli.md#withsay-unlearn). The documentation site has the concept page, one guide for each kind of solution (prompt app, RAG pipeline, tool-calling agent with memory, multi-agent system, loop harness), a section on each framework and memory store, and twelve runnable examples under `examples/unlearn-*`.
