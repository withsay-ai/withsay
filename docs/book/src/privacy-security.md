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

## The withholding vault

`withsay unlearn` replaces a subject in the channels you give it and keeps what it replaced, so that `restore` can put it back. That copy is the vault. It makes the machine hold a copy of exactly what you asked to withhold, so read this section before you use recovery mode. Withsay changes no model and the vault does not change that.

**Where it is.** `<WITHSAY_HOME>/vault/<16 hex characters of the ledger origin>/`. `WITHSAY_HOME` defaults to the user config directory (`~/.config/withsay`), so the vault is outside the repository. It is never under `.withsay/`, never in the ledger, and never read by `export`, `lineage`, `watch`, `serve --otel-*` or any hook. Loops and agents search the repository; the vault is kept out of the places they search. Each withholding has a directory (`W-0042/`) holding `manifest.json`, `meta.json`, `journal.jsonl`, `originals.rec` (every replaced original) and `subject.rec` (the subject text and markers); drafts made in recovery mode are under `drafts/`. Directories are mode 0700 and files 0600.

**The salt.** The guard and the receipts use salted hashes. The salt is 32 random bytes in `withheld.salt` in the key directory (mode 0600), made by the first `plan`. It is not a signing key and is never exported. Each declaration carries a salted hash of a constant, so a lost salt and a replaced one are told apart: `show` and `list` print `salt: missing` or `salt: mismatch`, `verify` and the status of the withholding read `needs_attention`, and the Stop and post-write hooks write the line on stderr. The guard matches nothing of a withholding whose salt is missing or not the one it was declared with; `restore --release-only` stops it. A declaration made before the check value existed is not checked.

**Who can switch the guard off.** Anyone who can write `.withsay/` or the user config directory. Cutting the declaration out of `.withsay/log/entries.jsonl`, deleting `.withsay/`, or replacing `withheld.salt` leaves the guard with nothing to match. What shows it: the hook compares the last checkpoint's size with the entries held and writes `integrity:` on stderr when the log is shorter or has no checkpoint; `list` and `show` print the same `integrity:` line and name any `W-id` the vault holds that the ledger does not declare; `withsay verify` fails on the chain and the roots. A log and a checkpoint file cut back to the same earlier point show nothing in the hook; the vault comparison in `list`, and an anchor, show it. `withsay unlearn restore W-0042 --from-vault --yes` puts the files back from the vault by id when the declaration is not there; it reads nothing from the ledger and signs nothing. The repository's `.withsay/config.toml` cannot loosen `policy.withheld`.

**Who can read it.** The user that runs withsay, and root. The agent runs as the same user and can read the vault. File modes do not stop it, and withsay does not claim to. What reduces the exposure is the location, the encryption below, and the fact that no withsay command prints vault content except `show --content`, which writes only to a terminal or to a new file (mode 0600, never overwritten) and never with `--json`. A loop that searches the repository for the subject will not find it in the vault; an agent that goes looking in your config directory can.

**Encryption at rest.** Optional. Set `unlearn.vault_key_env = "NAME"` in your user config (a repository config cannot set it) to the name of an environment variable that holds 64 hex characters. Vault records are then sealed with XChaCha20-Poly1305, one random nonce per record. The key is never stored beside the data. Without the variable at `restore`, or with a wrong key, the command exits with `invalid_state` and changes nothing. This helps only when the key is kept somewhere the agent cannot read. An agent that can read the environment of the process that runs withsay can read the key.

**`--no-recovery`.** Chosen at `plan`, before anything is written. With `privacy.store_excerpts = true`, recovery is on unless you pass `--no-recovery`; with `false`, `plan` exits 64 unless you pass `--recovery` or `--no-recovery`. A `--no-recovery` draft holds salted hashes, word counts, lengths and locators; no subject text is written by withsay at plan or after, and no original is kept. The receipt records `recovery: "none"`. `restore` exits 64 with `no copy was kept; restoration is not possible. Other copies may exist: see not reached`, and `restore --release-only` is the only way to stop the guard. This avoids the vault copy. It does not show that the subject is absent: unlinked disk blocks, file-system snapshots, git history, a store's own history tables and backups are outside it.

**What the receipts hold.** Salted hashes, counts, ordinals and channel names. No subject text, marker, item text or file content. With the salt and a receipt, someone can still confirm a guess of a short marker. A ledger's stored excerpt can hold the subject if an earlier check quoted it; `plan` lists it as found and not reached, and `export --redact` drops excerpts. Other records that hold the subject are not channels of a plan: an `--otel-file`, a transcript, and the `.withsay/mcp/<session>.jsonl` files that `withsay mcp` writes. They are listed or left alone; none is edited.

Nothing here leaves the machine. `plan`, `apply`, `verify` and `restore` use no network.
