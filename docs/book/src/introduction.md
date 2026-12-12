# Introduction

Withsay.ai checks a coding agent's completion claims against state the agent did not write. It is one Rust binary, `withsay`, that runs as a short-lived process from your agent's hooks or from your shell. There is no daemon and no hosted service.

When an agent ends a turn with "Pushed to origin/main" or "All tests pass", Withsay.ai extracts each claim, runs a read-only probe against the repository, the remote, the test suite or GitHub, and records the verdict as a signed receipt in a local, append-only log. If a claim does not hold, the agent is told what was observed and asked to make it true or correct the statement.

## Three verbs

- **Witness.** Run read-only probes and return a verdict: `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE` or `STALE`.
- **Trace.** Find where the claim was repeated: memory files, instruction files, commit messages, pull requests, transcripts. [v0.3]
- **Strike.** Mark a contradicted claim where it stands, keep the words readable, and attach an erratum that cites the receipt. Every strike can be undone. [v0.3]

## Principles

| Principle | Rule |
| --- | --- |
| Verdicts come from probes | A verdict is computed from what a probe observed, by fixed rules. A model never produces a verdict. |
| Unverifiable is an answer | A claim no probe covers is reported as unverifiable and is never struck. |
| Read-only witness | Probes never change the repository, the remote or the working tree. |
| Struck, not erased | The original text stays legible. Git history is never rewritten. Every strike can be lifted. |
| Fast hook path | The synchronous stop hook has a budget of 1.5 s; slow probes run in the background. |
| Local first | The ledger lives on your machine and stores hashes and pointers by default. |
| Standard formats | in-toto Statement in a DSSE envelope, RFC 6962 Merkle tree, C2SP checkpoints. |

## Status

This is pre-release software. v0.1, v0.2 and v0.3 are in progress; v0.4 and later have not started. The name, the withsay.ai domain and the crates.io name are not yet cleared, and the receipt format's `predicateType` URL (`https://withsay.ai/receipt/v0.1`) assumes the domain. Minor versions before v1.0 may change the CLI.

Throughout this guide, a tag such as **[v0.2]** marks the milestone that introduces a feature. Untagged features belong to v0.1.

## Vocabulary

| Word | Meaning |
| --- | --- |
| Claim | Any statement by an agent that something is done. |
| Witness | To check a claim against state the agent did not write. |
| Trace | To find where a claim was repeated. |
| Strike | To mark a claim as false in place, leaving it readable. |
| Erratum, errata | The correction attached to a contradicted claim. |
| Receipt | The signed record of one verdict, erratum action or key rotation. |
