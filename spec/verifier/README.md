# A second ledger verifier

`verify.mjs` reads a withsay ledger directory or an evidence bundle and reports what it checked. It is a second reader by
the same project; it is not an independent audit. It was written from `spec/receipt-v1.0-rc1.md` and
`spec/vectors/vectors.json`, in a different language from the Rust check, and shares no code with it. The same authors
wrote both, so a shared misreading of the spec would pass in both.

Dependency-free Node (`node:crypto`, `node:fs`). No network.

```
node spec/verifier/verify.mjs DIR [--key "withsay-ed25519 <base64>"]... [--require-key] [--expect-head INDEX:ROOT]
node --test spec/verifier/verify.test.mjs
```

`DIR` is a bundle (it holds `proofs.json`) or a ledger (it holds `log/` or `.withsay/log/`). The output is one JSON
object in the shape of `spec/lineage/bundles/README.md`. Exit 0 when the result is `holds` or `signer_unconfirmed`, 4
when `failed`, 64 on a usage error. `--require-key` with no `--key` is a usage error.

## What it checks

- Step 1, signatures: each receipt envelope is in the exact line form, its key is trusted, its signature verifies over
  the PAE, and the statement carries the fields the spec lists.
- Step 2, inclusion: the checkpoint note's signature; the leaf hash of each receipt line; each inclusion proof against
  the checkpoint root. For a ledger directory it recomputes the Merkle root of the entries for every checkpoint, which
  also shows that each checkpoint extends the one before it, so there is no separate consistency-proof step.
- Ledger directories also get the hash chain and erratum checks of spec section 11 step 5, reported under `failures`.
- Steps 3 and 4 are `skipped`: "the graph rebuild is not implemented in this verifier". It does not read `lineage.json`
  or `local.json`.

## A head you kept

`--expect-head INDEX:ROOT` (ledger directories only; `withsay verify` takes the same) compares the log with a head
you stored elsewhere: the index of its last entry and the Merkle root of the entries up to it, in hex or in the base64
of `log/checkpoints.txt` (there the second line is the size, so the index is one less). Three parts are reported
separately: `signatures`, `history` (expected and observed head, whether they agree, the entries after the expected
head, which it says nothing about, and the entries that are missing) and `current_state`, always `not_established`.

## Trust

With `--key`, those keys are the trusted set and `trust.source` is `caller`. Without it, a bundle's own keys are used,
`trust.source` is `bundle`, and a passing result is `signer_unconfirmed`. A bundle check never follows a key rotation
from a key you give it: list every key that signed a cited receipt. A ledger check follows a `key_rotation` receipt
signed by a key already trusted, as spec section 11 step 1 says.

A result states what the check did with the bytes it was given. It says nothing about whether a recorded outcome was true.

## Where it differs from the Rust check

- On all seven bundle fixtures of `spec/lineage/bundles/`, steps 1 and 2 (status and detail), `trust`, `checkpoint`,
  `uncovered_tail` and `result` equal the Rust `--json` output.
- Steps 3 and 4 are `skipped` here, so on a fixture where the Rust check reports them `failed`, only steps 1 and 2 are
  comparable. The test compares steps 1 and 2, `trust`, `checkpoint`, `uncovered_tail` and `result`.
- The ledger vectors name step 4 for `dropped-entry`; this verifier reports step 3 only (the graph rebuild is not implemented here).

## Anchor readback (`anchor.mjs`)

`anchor.mjs` is a second reader of the Rekor readback record that `withsay anchor submit` and `withsay anchor readback`
store as `.withsay/anchors/rekor/<size>.readback.json`. It shares no code with `crates/withsay-ledger/src/readback.rs`.

```
node spec/verifier/anchor.mjs RECORD.json
node --test spec/verifier/anchor.test.mjs
```

It re-runs the checks on the replies as the record holds them: the RFC 6962 inclusion proof, the signed entry timestamp
(Ed25519, or ECDSA P-256 over SHA-256), the C2SP checkpoint notes (Ed25519 keys; another key type is `not_checked`),
the uuid and body against the request, and the lookup by index against the lookup by uuid. It does not check the
entry's own Ed25519ph signature, because `node:crypto` has no prehashed Ed25519; the Rust check does. Exit 0 for
`verified`, 4 for `refused` or `incomplete`, 64 on a usage error. It is tested against `spec/anchor/vectors.json`, the
file the Rust unit test reads too. `ci.yml` runs only `verify.test.mjs`, so `anchor.test.mjs` is not wired into CI.
