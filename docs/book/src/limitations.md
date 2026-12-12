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
- `--check-bundle` re-checks signatures, inclusion, citations and a rebuild from the receipts the bundle holds. It does not re-check the whole-log fields (`input.entries`, the log and checkpoint hashes, `ledger`, each evidence `chain`, `seq`, aggregate and boundary nodes), and it prints that list every time.
- A log line this version cannot decode (for instance a claim type from a newer version) is drawn as an unreadable evidence row, not skipped.
- It is a picture of one ledger. It says nothing about other ledger roots, machines or tenants, and it does not say a system, a tenant or an answer is fine.

## Design risks

- **Harness churn.** Hook schemas change often. Each release is meant to state the minimum supported version of each harness.
- **Struck text may be ignored or lost.** It has not been shown that models treat Markdown strikethrough as negation, which is why every strike carries a plain-language erratum. Injected errata can still be compacted away.
- **Unmeasured premise.** How often false claims reach files in real sessions is not yet known.
- **Rule-based extraction misses claims.** Sentences the rules do not match are not witnessed. A miss is preferred to a wrongful contradiction.
- **The name is not cleared.** The withsay.ai domain, the crates.io name and trademarks have not been confirmed, and the receipt format's `predicateType` URL depends on the domain.
