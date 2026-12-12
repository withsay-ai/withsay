# Privacy and security

The agent being checked runs on the same machine, with the same user's permissions, as Withsay.ai. The design assumes the agent may be mistaken or manipulated, and makes tampering detectable where it cannot be prevented.

## What Withsay.ai does not defend against

A fully adversarial agent with unrestricted shell access can defeat any local tool. It can edit your user-level hooks and config, or read the signing key from disk. Withsay.ai targets mistaken and over-confident agents. Against deliberate tampering it makes the change leave evidence (a broken signature, a gap in checkpoints, a changed config hash) rather than prevent it.

## Threat model

| Threat | Mitigation in v0.1–v0.3 | Residual risk |
| --- | --- | --- |
| Agent edits hooks or config to switch Withsay.ai off | Install hooks at user scope as well as project scope; the repository config can only tighten; the config hash is signed into every checkpoint | An agent with shell access can still edit user files. `verify` shows the gap in checkpoints. |
| Agent edits the ledger | Signatures on every entry, Merkle consistency proofs between checkpoints, a checkpoint after every run that appended | Entries after the last checkpoint can be dropped without proof. Without anchoring (`ledger.anchor`, off by default), rewriting both log files with the same key is not detectable; with it, `verify --against` compares with the anchored copy. |
| Agent reads the signing key | Key file with mode 0600; `key_id` in every receipt | The key file is readable by the user's processes, the agent included. OS keychain storage is not implemented. |
| Prompt injection through probed content | Probe output is stored as hashes and short, capped, quoted excerpts; never passed to the agent as instructions | A quoted excerpt can still be read by the model. |
| Replay of an old `VERIFIED` receipt | Session and turn ids, the `prev_receipt` chain, probe timestamps, the `STALE` state | None known. |
| Wrongful contradiction or strike | Conservative probes; probe errors are `UNVERIFIABLE`; strike policy `propose` by default; byte-exact undo; automatic withdrawal when a later probe verifies | The most damaging failure. It is tracked as the top quality metric. |
| Test re-run does harm [v0.2] | Separate worktree, no network, clean environment, sandbox, timeout | Tests that write outside the worktree when run unsandboxed. |
| Repository sets a test command that always passes | Recorded in every test receipt; config hash in every checkpoint | Set `probes.test.command` at user level. |
| Supply chain | Planned: `cargo-deny`, `cargo-audit` and `cargo-vet` in CI; signed releases with build provenance. There are no releases yet. | Standard for any binary. |

## Privacy

- The ledger is local. It stores hashes and pointers, plus a short excerpt of each claim (at most 160 characters by default). Set `privacy.store_excerpts = false` to store only hashes.
- Before an excerpt is written, it is scanned for secrets (tokens such as `sk-`, `ghp_`, `github_pat_`, `xoxb-`, `AKIA`, private-key headers, long random strings) and, by default, email addresses. A match replaces the excerpt with its hash.
- File contents, PR bodies and transcripts are never stored in the ledger, only their hashes. Transcripts are read for their hash at witness time and are never edited.
- What contacts the network, and only from your machine with your credentials:
  - `git.push` claims run `git ls-remote` against your configured remotes. `--offline` stops it.
  - GitHub probes [v0.2] call the GitHub API with your token if one is found.
  - Strikes on pull requests [v0.3] post a comment through the GitHub API.
  - `withsay anchor` [v0.8], only when you set `ledger.anchor` (default `none`): `git-remote` pushes the signed checkpoints (origin, tree sizes, roots, config hash; no receipt content) to `refs/withsay/checkpoints` on `ledger.anchor_remote`; `rekor` also sends the latest checkpoint's SHA-512 digest, an Ed25519ph signature and your public key to the public log at `ledger.rekor_url`, where they stay forever. A repository config can ask for `git-remote` only. (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor.
- Nothing else leaves the machine. Git notes written by a strike are local; Withsay.ai prints the push command and never pushes. `withsay export` writes a local file only; it prints a summary of what the file will hold before it creates it, and `--redact` keeps only enum values, the day and hashes.
- Storing transcripts and claim text can bring duties under GDPR and India's DPDP rules. There is no hosted storage.

## What a lineage file holds

`withsay lineage` writes a file in the current directory. Unless you pass `--redact`, that file holds what the ledger holds about the subject: claim excerpts, verdict reasons, erratum text, file paths, session ids, tenant, purpose and route names, as they were stored (after the same secrets and email scan as the ledger). Treat it like the ledger: do not post it where the ledger itself would not go.

- `--redact` draws kinds, standings, counts and hashes only. Excerpts, reasons, erratum text, objects, byte ranges, time of day, the ledger origin, key ids and the subject as typed are left out; session, path, route, tenant and id values become numbered placeholders (`session #1`, `file #2`). It is forced when `privacy.store_excerpts` is false, because a picture that showed reasons and paths while hiding the excerpt would give back what that setting keeps out. A hash that is kept still lets someone who holds a guess of a short text confirm it; the page says so in its footer.
- The HTML is an unsigned rendering. Anyone who can write the file can change it after it is made, so it proves nothing by itself. What an auditor checks is the evidence bundle (`--bundle`, then `--check-bundle`), which carries the receipts and inclusion proofs. A bundle made without `--redact` holds the exact log lines of the receipts it cites, with their excerpts; a redacted bundle holds no receipts and no local rows.
- Ledger text is escaped for every output. The HTML carries a content security policy, makes no network request, and its script writes ledger text only as text. The viewer can be opened with scripts off: the static page holds the same content.
- `--check-bundle` takes the keys from the bundle unless you pass `--key`, and then prints that they are not independently trusted.
