# Specifications

This page is an introduction and is not normative. The documents and schemas below define the formats; where this page and one of them differ, they are right.

| Path | What it defines |
| --- | --- |
| [`receipt-v0.1.md`](receipt-v0.1.md) | The bytes of receipts, the Merkle log and checkpoints (draft) |
| [`receipt-v1.0-rc1.md`](receipt-v1.0-rc1.md) | The 1.0 release candidate of the same format. It changes no bytes |
| [`schemas/`](schemas/) | JSON Schemas for the envelope, the statement and the erratum |
| [`vectors/`](vectors/) | Test ledgers and byte vectors for a second implementation |
| [`verifier/`](verifier/README.md) | A second reader of a ledger or evidence bundle, in Node with no dependency. The same project wrote it, so it is not an independent audit |
| [`conformance/`](conformance/) | Cases the clients, adapters and daemon are tested against |
| [`lineage/`](lineage/README.md) | The lineage document and its evidence bundle |
| [`anchor/`](anchor/README.md) | Synthetic readback vectors for checkpoint anchoring |
| [`recording/`](recording/) | The schema of an example recording |

## Verify a sample ledger

`vectors/ledger/` holds a small signed ledger, three damaged copies of it and the public key that signed it. With a built `withsay` on your `PATH`, from the repository root:

```sh
key="$(cat spec/vectors/ledger/trusted.pub)"
withsay verify --key "$key" spec/vectors/ledger/valid            # ok · 5 entries · 2 checkpoints
withsay verify --key "$key" spec/vectors/ledger/tampered-entry   # names the entry that fails, exit 4
```

The Node verifier reads the same files and prints each step as JSON:

```sh
node spec/verifier/verify.mjs spec/vectors/ledger/valid --key "$(cat spec/vectors/ledger/trusted.pub)"
```

`vectors/ledger/expected.json` states what each of the four cases must report.

## Read one receipt

Each line of `log/entries.jsonl` is a signed envelope whose `payload` is a base64 statement. This prints the first one:

```sh
head -n 1 spec/vectors/ledger/valid/log/entries.jsonl |
  python3 -c 'import base64, json, sys; print(json.dumps(json.loads(base64.b64decode(json.load(sys.stdin)["payload"])), indent=2))'
```

Among the fields it prints:

| Field | Value in the sample | Meaning |
| --- | --- | --- |
| `predicateType` | `https://withsay.ai/receipt/v0.1` | The format version. It is an identifier; nothing is served at it |
| `predicate.kind` | `verdict` | What this receipt records |
| `predicate.claim.excerpt` | `pushed to origin/main` | The claim that was checked |
| `predicate.verdict` | `CONTRADICTED` | The result |
| `predicate.reason` | `remote main is 9f2c1d0; local a71b3f2 is not on any remote` | Why |
| `predicate.prev_receipt` | `null` | The hash of the entry before; the first entry has none |

A signature shows which key signed the bytes and that they have not changed. It does not show that the recorded observation was true.
