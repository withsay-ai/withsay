# Bundle check fixtures and the `--check-bundle --json` result

`withsay lineage --check-bundle DIR [--key K]... [--require-key] [--json]` checks an evidence bundle offline (design
`docs/design/lineage.md` section 7.3). This directory holds real bundles and what the check reports for each.

## What a result means

A result states what the check did with the bytes it was given. It says nothing about whether the outcome a receipt
records was true: a signature that verifies shows who signed the line and that it has not changed since.

- `holds`: every step that ran holds, and the keys came from the caller (`--key`).
- `signer_unconfirmed`: every step that ran holds, and the keys came from the bundle's own `proofs.json`. The check
  cannot tell who signed, because whoever made the bundle chose the keys. Exit 0.
- `failed`: at least one step failed. Exit 4.

`--require-key` with no `--key` refuses to run (exit 64) and prints nothing else. A step that did not run has status
`skipped` and a reason. A redacted bundle has no receipts, so steps 1, 3 and 4 are skipped; `holds` then covers step 2
only. Read `steps`, not `result` alone.

## `--json` shape

`--json` prints this object and nothing else on stdout.

```json
{"bundle": "DIR", "verified_at": "2026-12-12T00:00:00Z",
 "trust": {"source": "caller" | "bundle", "independent": true, "key_ids": ["ed25519:..."]},
 "checkpoint": {"origin": "...", "size": 6, "root": "..."},
 "steps": [{"n": 1, "name": "signatures", "status": "ok" | "failed" | "skipped", "detail": "..."}],
 "uncovered_tail": [41, 42], "carried": "...",
 "result": "holds" | "failed" | "signer_unconfirmed"}
```

- `trust.key_ids`: the keys the check used. `independent` is true only when they came from `--key`.
- `checkpoint`: the checkpoint the bundle names, as read from `proofs.json`. It is null when the bundle holds none. Step 2
  is what checks it.
- `uncovered_tail`: indexes of cited receipts after that checkpoint. They have no inclusion proof.
- `carried`: what the check takes from the bundle without checking it, as in the text output.

## Fixtures

Each directory holds `bundle/` (without `lineage.html`, which the check does not read), `keys.txt` (one `--key` line per
row; empty means no `--key`) and `expected.json` (the `--json` output of the check, run beside `bundle/` as `--check-bundle bundle`).

| Fixture | Keys given | Result | Steps 1 to 4 |
| --- | --- | --- | --- |
| `own-key` | none | `signer_unconfirmed` | ok, ok, ok, ok |
| `before-rotation` | the first key | `holds` | ok, ok, ok, ok |
| `after-rotation` | the key added by the rotation | `holds` | ok, ok, ok, ok |
| `retired-key` | both keys | `holds` | ok, ok, ok, ok |
| `redacted` | the first key | `holds` | skipped, ok, skipped, skipped |
| `changed-byte` | the first key | `failed` | failed, failed, failed, failed |
| `missing-proof` | the first key | `failed` | ok, failed, ok, ok |

- `before-rotation`: every cited receipt was signed before the ledger rotated its key.
- `after-rotation`: the ledger rotated first; every cited receipt and the checkpoint are signed by the new key.
- `retired-key`: receipts signed by the first key (retired by a later rotation) and by the new one. Giving only one of the
  two keys fails step 1 with `key ... is not trusted`.
- `changed-byte`: one base64 character of one receipt payload differs; step 2 reports the line whose hash is no longer the proof's leaf.
- `missing-proof`: the first inclusion proof is absent from `proofs.json`.

## Limits

- The check does not follow key rotations from a key you give it. List every key that signed a cited receipt, as
  `retired-key` does. A bundle in which a rotation receipt is not cited cannot be extended from the root key alone.
- Receipts and `local.json` keep the file paths they were written with. These fixtures were written under a temp
  directory, so those paths name it; no other machine path appears.
- No fixture here has a non-empty `uncovered_tail`; the field is checked for shape only.
- The ledgers are synthetic and signed by keys made for the fixtures. The private keys were not kept; the public keys are in `keys.txt` and `proofs.json`.

## Regenerating

`crates/withsay-cli/tests/bundle_check.rs` builds the ledgers with the real binary and checks each fixture against the
table above, from the committed files and from a fresh build in a temp directory. To rewrite the committed files:

```
WITHSAY_WRITE_BUNDLE_FIXTURES=1 cargo test --offline -p withsay-cli --test bundle_check fixtures_are_regenerated
```

`verified_at` changes on every run; the test ignores it.
