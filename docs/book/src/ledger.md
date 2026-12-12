# Ledger and verification

Every verdict, erratum action and key rotation is a signed receipt appended to a local log. Anyone holding the public key can verify the log offline and check that it was only ever appended to.

The exact byte formats, hashing rules and test vectors are in `spec/receipt-v0.1.md` in the repository (draft; not published under withsay.ai until the domain is registered). This chapter is the overview.

## Files

```
<repo>/.withsay/
├─ .gitignore              "*", so git ignores the directory without touching your .gitignore
├─ config.toml             repository settings (tighten-only)
├─ lock                    the single-writer lock
├─ log/origin              this log's name: withsay.local/<repo-id>
├─ log/entries.jsonl       one DSSE envelope per line; append-only; the source of truth
├─ log/checkpoints.txt     signed checkpoints, append-only
├─ index.sqlite            rebuildable index of claims, receipts and errata
├─ sessions/               session-start snapshots
├─ cache/github/           GitHub ETag cache                     [v0.2]
└─ journal/                before-and-after bytes of every strike [v0.3]
<key dir>/key              Ed25519 private key seed, mode 0600
<key dir>/key.pub          public key: "withsay-ed25519 <base64>"
```

Plain files and SQLite are used so you can inspect everything without Withsay.ai installed. `index.sqlite` can be deleted; it is rebuilt from `entries.jsonl`.

## Receipts

A receipt is an [in-toto Statement v1](https://github.com/in-toto/attestation) with `predicateType` `https://withsay.ai/receipt/v0.1`, inside a DSSE envelope, signed with Ed25519. DSSE signs the exact payload bytes, so there is no JSON canonicalisation step. The predicate carries:

- `kind`: `verdict`, `erratum` or `key_rotation`
- for a verdict: the full claim record, the probe (kind, version, inputs, observed state, start time, duration), the verdict and a one-line reason
- for an erratum: the erratum after this action (`create`, `strike`, `undo` or `withdraw`)
- `key_id`, `prev_receipt` (the hash of the previous entry) and `ledger` (origin and index)

Probe output is stored as state and hashes: file contents and PR bodies are never stored, and observed text is capped at 200 characters.

The display id `r_0142` is the entry's 0-based index in the log.

## Checkpoints

The log is an RFC 6962 Merkle tree. A checkpoint is a [C2SP tlog-checkpoint](https://c2sp.org/tlog-checkpoint) in a C2SP signed note: the origin, the tree size, the root hash, and one extension line with the config hash, signed with the same key. A checkpoint is written at the end of every `withsay` run that appended an entry, so every entry is covered by a signed root as soon as the run finishes. `withsay verify -v` prints the verifier key string that standard transparency-log tools accept.

## Keys

`withsay init` generates one Ed25519 key and stores it as a file with mode 0600. No other command creates a key, and a key file readable by group or others is refused. Every receipt carries the `key_id` (`ed25519:` plus the SHA-256 of the public key).

Not available in v0.1–v0.3: OS keychain storage, signing with an existing SSH key, and a command to rotate keys. The `key_rotation` receipt format and how `verify` follows it are specified, so a rotation written later stays verifiable.

## Verification

`withsay verify` reads only `log/origin`, `log/entries.jsonl` and `log/checkpoints.txt`. It never reads the index and never writes. It exits 0 only if every step passes, and 4 otherwise:

1. **Keys.** Start from the trusted keys. A `key_rotation` entry signed by a trusted key adds its new key for later entries.
2. **Envelopes.** Every line parses, re-serialises to the identical bytes, is signed by a trusted key, and carries the right `key_id`, index and origin.
3. **Roots.** Recompute the Merkle root at each checkpoint and verify the checkpoint signature. Entries after the last checkpoint are reported as an unchecked tail, a warning rather than a failure.
4. **Consistency.** Check the consistency proof between each pair of successive checkpoints: no entry was dropped or reordered.
5. **Chain and errata.** Each `prev_receipt` matches the previous entry, and each erratum cites an earlier `CONTRADICTED` verdict for the same claim.
6. **Anchors** (`--against`, v0.8). Steps 1–5 run first.
   - `git-remote`: `git ls-remote` on `ledger.anchor_remote`; no `refs/withsay/checkpoints` there fails with `not anchored`. Otherwise it fetches that ref into `refs/withsay/remote-checkpoints` and reads its `checkpoints` file. Every remote checkpoint must be signed by a trusted key, must equal a local checkpoint (origin, size, root and signature), and must not be larger than the local tree. A larger one means the local ledger was truncated after anchoring, a different one that it was rewritten: both fail (exit 4). The output gives `unanchored`, the number of local entries after the newest remote checkpoint.
   - `rekor`: offline, on the newest `.withsay/anchors/rekor/<size>.json`. Its `canonicalizedBody` digest must be SHA-512 of a local checkpoint note, its public key a trusted key, its Ed25519ph signature valid, and its inclusion proof must hash to its `rootHash` (RFC 6962). Rekor's own checkpoint signature is checked only when `ledger.rekor_key` is set; otherwise the output says `rekor checkpoint signature not checked`, and the proof shows internal consistency only. `integratedTime` is ignored (always 0 in Rekor v2). (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor.

Changing any single byte of `entries.jsonl` or `checkpoints.txt`, or removing or swapping lines, makes `verify` exit 4. Verifying with a different public key (`--key other.pub`) also exits 4.

## Concurrency

There is one writer at a time, guarded by the lock file. Readers need no lock because the log is append-only. Two hooks firing together queue on the lock; in hook mode the wait is bounded by the stop hook's time budget, and if no time is left the run skips recording rather than wait.

## A bundle check and the key it trusts

*Amended 2026-12-12.* `withsay lineage --check-bundle DIR` repeats steps 1 and 2 above for the receipts of one lineage. Its keys come from `--key`, or else from the bundle, and it says which: `holds` for caller keys, `signer_unconfirmed` for the bundle's own, `failed` otherwise. `--require-key` refuses to run without `--key`. It follows no key rotation from the key you give it: list every key that signed a cited receipt.
