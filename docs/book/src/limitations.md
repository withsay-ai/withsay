# Limitations and flagged risks

This chapter lists what is known not to work, not to exist yet, or not to be confirmed. It is kept with the design and changes when the design does.

## Not available in v0.1–v0.3

| Item | State |
| --- | --- |
| Revocation checks (v0.9 pilot) | Look for a withdrawn source in what the caller supplied for the routes it tests. Literal copies and version-tagged items only: no paraphrases, embeddings, store reads, caches, logs, backups or model weights. A not-observed answer is UNVERIFIABLE, never a pass, and lists the routes not tested. Known scanner misses are listed in the spec §6.5. Duplicate request keys are refused only by the CLI command, not by the daemon op. |
| Rekor anchoring (`ledger.anchor = "rekor"`) | Tested only against a local fake Rekor. (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor. Rekor's checkpoint signature is checked only with `ledger.rekor_key`, and only for an Ed25519 log key. |
| Source grounding: a Markdown table with a blank cell | Not counted (a blank cell may be text wrapped from the row above). A wrap that fills every cell of the next row still counts as two rows. |
| Upgrading with `ledger.anchor` already set | Until v0.8, `init --anchor git-remote` stored a value that did nothing. From v0.8 that value is live: the next Stop that records something pushes `refs/withsay/checkpoints` to the remote. Set `anchor = "none"` to keep the old behaviour. |
| `trace --embeddings`, paraphrase matching | Exit 64; `trace.embeddings` is parsed and unused |
| Tracing claims in code comments | Deferred; it needs a parser this version does not include |
| Content checks on `file.write` | Not implemented; the probe compares hashes only |
| Probes for `pkg.publish`, `deploy.live`, `task.done` | None built in; `UNVERIFIABLE` unless you add a custom probe |
| OS keychain, SSH-key signing, a key rotation command | Deferred; the key is a 0600 file |
| Lineage between copies of a claim (`derived_from`) | Always empty through v0.3 |
| `TaskCompleted` and `PreCompact` hooks | Installed, but no-ops through v0.3 |
| Native Linux sandbox without `bwrap`; Windows sandbox | Not implemented; the test re-run refuses unless unsandboxed runs are allowed |
| Release binaries, `cargo install withsay`, package managers | None yet; install from source |
| MCP proxy, OpenTelemetry events | v0.4, not started |
| `withsay watch` on Windows | Ctrl-C ends it with the console's exit code, not 0; signal handling is Unix only |

## Known false-contradiction risk

**Skipped tests and "all".** A claim that "all tests pass" is `CONTRADICTED` when any test was skipped, as designed. A suite with tests that are permanently ignored (for example Rust `#[ignore]`) will contradict every "all tests pass" claim. A claim without "all" ("tests pass") is `VERIFIED` with the skip count.

## Harness facts

Checked against the Claude Code hooks reference on 2026-12-10:

- The background `--slow` handler has a timeout (600 s by default). A `probes.test.timeout_s` above about 570 s needs an explicit `timeout` on that handler.
- Async hooks are killed at teardown in `claude -p`; the background rewake works only in interactive sessions.
- `SessionStart` also fires with source `clear` and `fork`, which the hook matcher omits. No errata are injected and no snapshot is taken there, so `file.write` and `git.commit` claims in such sessions are `UNVERIFIABLE`.
- A run that ends in structured output cannot be kept working by a block. The block is ignored; the erratum is injected at the next session start.
- On Claude Code 2.1.271 and later, a subagent's last message may be only its closing text, so `SubagentStop` sees fewer claims.
- The `PostToolUse` refusal [v0.3] cannot prevent a write; it adds the reason beside the tool result after the write has happened.

Not confirmed:

- Codex hook event names and `Stop` input fields. [v0.3]
- OpenCode event shapes, and whether an idle handler can read the last assistant message. [v0.3]
- Hook support in Cursor, Gemini CLI, Copilot CLI and other harnesses.

## Lineage

- A lineage draws what one ledger recorded. Whether a hook sent an answer back, whether an erratum was shown to a later session, whether a write-back was refused and what a memory store holds now leave no record in the ledger, so they are drawn as gaps labelled "not recorded", never as events.
- Local evidence (`occurrence` and `strike` rows of `index.sqlite`) is unsigned and is rewritten by every re-trace. `--signed-only` keeps it out of the picture.
- `seen again` and `checked against` join on equal hashes. The first can join unrelated sessions that wrote the same text; the second cannot see a document that changed by one byte.
- Verification state is a snapshot taken when the file was written. Anchoring to a git remote is not checked by this command, and the Rekor result is read from local files only.
- A subject document draws at most 400 nodes by default (2,000 at most) and 2,000 evidence rows. What exceeds that is folded into counted nodes; a CONTRADICTED verdict, a leak, an erratum, an act, a gap and the summary are never folded.
- `--check-bundle` re-checks signatures, inclusion, citations and a rebuild from the receipts the bundle holds, against the keys you give it. With only the bundle's own keys the result is `signer_unconfirmed`, not `holds`, because whoever made the bundle chose them; `--require-key` refuses that case. It follows no key rotation from a key you give it.
- `--check-bundle` does not re-check the whole-log fields (`input.entries`, the log and checkpoint hashes, `ledger`, each evidence `chain`, `seq`, aggregate and boundary nodes, the count of other versions of a source name), and it prints that list every time.
- A log line this version cannot decode (for instance a claim type from a newer version) is drawn as an unreadable evidence row, not skipped.
- It is a picture of one ledger. It says nothing about other ledger roots, machines or tenants, and it does not say a system, a tenant or an answer is fine.

## Withholding a subject

Withsay cannot make a model forget. `withsay unlearn` withholds a subject from the channels you show it, checks answers for it, and keeps a record. A model that was trained or fine-tuned on the subject, a provider's logs and caches, a paraphrase nobody tagged, and a copy on a channel you did not give are not reached. A result of `not_observed` is not evidence of absence.

### Never reached

`plan`, `apply` and `show` print this list, and the receipts of a withholding carry it. It is the same text in Rust, Python and TypeScript.

1. trained or fine-tuned model weights
2. provider-side logs, retention and abuse-monitoring copies
3. provider and harness prompt caches
4. context already sent to a model in a running session
5. answers already delivered
6. paraphrased, summarised or translated derivatives without a tag or a declared link
7. embeddings outside the registered channels
8. stores, files and namespaces not given to the plan
9. backups, snapshots, replicas and git history
10. logs, traces and exports written before the withholding
11. other machines, clones and tenants
12. anything a person remembers or copied by hand

`verify` also prints the fixed list of its own revocation check (nine lines: direct store reads that bypass the tested route, vector similarity, derivatives without a version tag, caches, logs, backups, model weights, other tenants and namespaces, delayed jobs and exports).

### What the guard misses

The guard matches the words of a marker, not their meaning. These misses are documented and pinned as cases in `spec/conformance/unlearn/guard.json`, each marked as a miss:

- A paraphrase, a figure written in words, a translation, or reversed text.
- A different case folding (a sharp s against `SS`), a decomposed accent, full-width digits, a Cyrillic letter in place of a Latin one.
- A zero-width space or a soft hyphen inside a word, letters spaced out, a word broken by a line wrap.
- A window with a word added, left out or moved, or with only some of the marker's words. A zero-width space between words, or in place of a space, does not hide a match.
- A marker in base64, in hex, percent-encoded, in rot13, as a Node `Buffer` array, as an HTML entity or as an escape sequence.
- A CJK marker inside running text, which has no word boundary.
- A marker split across two tool results.
- A number written without its separators.
- Tag matching is literal: upper-case hex, a trailing space, a bare sha or the same sha under another id do not match.

These are the same limits as `revocation-check`, which the guard shares (the scanner's list is in `spec/receipt-v1.0-rc1.md` §6.5). A model that was trained on the subject and says it in other words is not seen at all.

Where the guard looks is also limited. It sees the answer sent to the gate, the last assistant message of a Stop or SubagentStop hook, the text about to be stored through a connector or the post-write hook, and, when you turn it on, the texts of a model request or a tool result. It does not see tokens already streamed to a user, the answers of a run with no gate, text a tool wrote, earlier turns, a write that goes around the connector and the hook, binary and image parts, or a provider's cache of an earlier request.

### What the command reaches and does not

- It acts on literal copies, tagged items and declared derivatives. It does not find paraphrases, translations, embeddings elsewhere, or anything a model absorbed.
- It changes no model. A model that knows the subject from training, fine-tuning or an earlier context can still state it, and the output guard sees that only when the words match.
- It reaches what it is shown. A store, file or namespace that was not given to `plan` is untouched, and only you know what exists.
- The CLI has no output guard and reaches no memory store. Both need a client library.
- Store actions are the connector's report. The daemon signs that the report was made and what the read-back was, as `applied_reported`.
- `not_observed` is about one payload at one moment and is `UNVERIFIABLE` by design. A verify never exits 0, and its status reads `incomplete` when a route was listed as not tested.
- The vault is a copy of the subject on the same machine, readable by the same user and by an agent running as that user. Encryption helps only when the key is kept elsewhere. `--no-recovery` avoids the copy and gives up restoration. See [Privacy and security](privacy-security.md).
- `--no-recovery` does not show that the subject is absent anywhere. Unlinked disk blocks, file-system snapshots, git history, store history tables and backups are outside it.
- The salt is one file in the key directory. Without it, older withholdings cannot be guarded or planned against. With it and a receipt, a short marker can be guessed.
- One plan request carries at most 2,000 items and 4 MiB of text per channel. A larger scope is planned in several calls, and a scope you sample is a sample, not a census. A scan cut by a limit is marked truncated, and its absence decides nothing.
- Apply is not atomic across channels. A crash leaves a journal and the state `partly_applied`.
- Restore is refused where a channel changed since apply, and where a store rewrote the placeholder (a Mem0 consolidation). After `mode="delete"` it returns a new id on stores that assign ids.
- A common marker makes the guard send back many answers. Markers under 12 folded characters are refused; `restore --release-only` is the way out of the rest.
- The guard adds work to every witnessed answer and every Stop hook. A hook fails open when the daemon is down, unless the adapter is built with `strict=True`. `strict` re-raises daemon errors. It does not stop a write after a cut scan; that is `on_incomplete="stop"`.
- A ledger that holds one of these receipts cannot be verified by a withsay older than this version.

### Per integration

- Claude Agent SDK: no hook can rewrite the context a live session holds, so `withhold_context=True` raises `ValueError`.
- OpenAI Agents SDK: no tool result is rewritten; `withhold_context` is an option of `run_verified` only.
- Deep Agents: a sub-agent does not inherit its parent's middleware; each one needs its own.
- Mem0: `history` rows keep the replaced text, and an OSS restore leaves `withsay_withheld` set to null. `reprobe` never claims a route is complete.
- MCP and OpenTelemetry: `--withhold` covers text results of `tools/call` only; an `--otel-file` is found and never edited.

## What the December 2026 review covered and did not

An engineering review of 12 December 2026 raised 36 findings; the response is `docs/design/review-response.md`.

- **Not run against live providers.** No finding about a memory connector was run against a real store. Every connector behaviour (undo with several corrections, restore with metadata edited during a hold, `on_incomplete`, the recheck version tag) was shown on in-memory doubles. A live-provider matrix is an owner action and is not done.
- **No independent cryptographic audit** of the receipt and bundle formats. A check inside this repository is not one.
- **No customer traffic.** Nothing here was measured on a customer's agents, and no usability test with first-time users has been run.
- **Rekor against a local fake only.** Submission to the real log has not been done.
- **No extractor precision or recall figure.** No labelled set of claims from real projects has been scored.
- **Version labels are unaligned.** The workspace, the two clients, the daemon protocol, the receipt specification and the lineage document each carry their own number. Aligning them is an owner decision.
- **`on_incomplete="stop"` and `require_plan_digest` default to off.** Making either a default in a later release is an owner decision.
- **The daemon binds a plan digest and checks no approver.** An `approval` sent with an apply is the caller's declaration, recorded as declared by the caller and not authenticated; it is not an authorisation.
- **A delivery report is the host's word.** `delivery_report` records what the host says it did with a reply. Withsay.ai did not observe it, the daemon cannot tell who the host is, and the `reporter` is a declaration too.
- **Graphiti and pgvector** have not had the undo, restore and `on_incomplete` changes of the Mem0 and LangGraph Store connectors (not merged in this tree).

Integration limits from the review:

- Claude Agent SDK: no hook can rewrite the context a live session holds.
- OpenAI Agents SDK: the `withhold_context` option exists only under `run_verified`.
- Deep Agents: a sub-agent does not inherit its parent's middleware; each child needs its own.
- MCP: withholding covers the text results of `tools/call`.
- Mem0: `history` rows keep prior values.

## Design risks

- **Harness churn.** Hook schemas change often. Each release is meant to state the minimum supported version of each harness.
- **Struck text may be ignored or lost.** It has not been shown that models treat Markdown strikethrough as negation, which is why every strike carries a plain-language erratum. Injected errata can still be compacted away.
- **Unmeasured premise.** How often false claims reach files in real sessions is not yet known.
- **Rule-based extraction misses claims.** Sentences the rules do not match are not witnessed. A miss is preferred to a wrongful contradiction.
- **The name is not cleared.** The withsay.ai domain, the crates.io name and trademarks have not been confirmed, and the receipt format's `predicateType` URL depends on the domain.
