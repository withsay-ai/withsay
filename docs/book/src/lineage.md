# Lineage

`withsay lineage` draws **what a ledger recorded** about one subject, in the order it was recorded. The subject is a claim, an erratum, a source version, a file or a withholding; with none it draws an overview. It is a read-only report over evidence Withsay already keeps. It adds no receipt, contacts nothing, and changes no model.

```sh
withsay lineage E-0001                      # a claim, by its erratum: writes withsay-lineage-E-0001.html
withsay lineage source:sha256:3f9a1c0d2e4b  # a source version, by hash
withsay lineage file:MEMORY.md              # every claim found or struck in one file
withsay lineage W-0042                      # one withholding: channels, actions, sightings, restores, not reached
withsay lineage                             # no subject: the overview
withsay lineage E-0001 --format json        # the withsay-lineage/1 document (also svg and dot)
```

The default output is one HTML file with no network references. It never overwrites an existing file. The same ledger and options give the same bytes.

## What it draws

Every node comes from one of three classes of evidence, and nothing else is an input.

| Class | Where it comes from | Drawn as |
| --- | --- | --- |
| `signed` | Receipts in `.withsay/log/entries.jsonl`: verdicts, errata, strikes, grounding and revocation checks | Solid outline, with the receipt hash, index and chain state |
| `declared` | Values the caller supplied inside a signed receipt (tenant, purpose, effective time, route names, `unobserved`). Signed as said, not as true | Solid outline plus the tag `declared` |
| `local` | The `occurrence` and `strike` rows of `index.sqlite`, written by `withsay trace`. Unsigned, rewritten by every re-trace | Dashed outline plus the tag `unsigned` |

The graph has five columns, left to right: where the claim entered (`origin`), where it was seen (`found`), what was done about it (`action`), what was recorded on the output side (`output`) and what was last recorded (`now`). Time runs down the page.

An edge exists only when two receipts share a named key: the claim id, a receipt hash, a source `sha256`, an erratum id. Each edge shows its key. A join is never made by similar text, source name, tenant or time. The one exception is `seen again`, which joins two verdicts on the same claim type and text hash and says so: the join is an equality of hashes, not a statement that one session caused the other.

## Unknown stays unknown

Every node says how well the ledger knows it, and there are five different kinds of "not known": `not_observed` (checked and not found, on the routes tested), `undecided` (checked, and the check decided nothing), `not_tested` (known and not checked), `not_recorded` (Withsay keeps no record of this) and `not_shown` (outside the window, or folded by a cap). None is merged with another or left out.

What the ledger does not record is drawn as a gap node with fixed text: whether a hook sent an answer back, whether an erratum was shown to a later session, whether a write-back was refused, whether each file was restored after an undo, and what a memory store holds now.

## The header

The header carries one status and one statement, computed from the newest evidence. For a claim: `struck` ("struck at N signed locations; erratum active"), `erratum_active`, `correction_taken_back`, `strike_undone`, `contradicted` and `no_contradiction`. For a source version: `found`, `not_observed`, `incomplete` and `no_check`. A not-observed result is never drawn as resolved: an earlier result that differs from the newest is shown next to it, and the page says "not observed on the tested route; this does not show the source is gone".

## Evidence bundle

The HTML is an unsigned rendering: a picture can be edited after it is made. What an auditor checks is the bundle.

```sh
withsay lineage E-0001 --bundle ./bundle
withsay lineage --check-bundle ./bundle
```

The bundle holds the document in both forms, the exact log line of every signed evidence item, an inclusion proof of each in the newest checkpoint, and the local rows marked unsigned. `--check-bundle` works offline in four steps: signatures, inclusion, citations (every signed item of the document is in the receipts with the same hash) and a rebuild of the document from the receipts. It prints the fields it carries without re-checking them. With `--redact` the bundle holds no receipts, and only the inclusion step runs. Without `--key`, the keys are the bundle's own, and the output says they are not independently trusted.

*Amended 2026-12-12.* The check states who it trusted. With `--key` the result can be `holds`; with only the bundle's own keys it is `signer_unconfirmed`, because whoever made the bundle chose them. `--require-key` refuses to run without a `--key`, and `--json` prints the trust root and each step as `ok`, `failed` or `skipped`. It follows no key rotation from a key you give it. Whether a host acted on a decision stays "not recorded" unless the host says so: `delivery_report` signs the host's own statement of what it did with a reply, labelled "declared by the host; not observed by Withsay.ai", and the page draws it as an `act` beside the sighting (`docs/design/delivery-report.md`).

## Redaction

`--redact` draws kinds, standings, counts and hashes only. It is also forced when `privacy.store_excerpts` is false. See [Privacy and security](privacy-security.md).

## Exit codes

0 means the document was written; it decides nothing about the subject. 4 means it was written and verification of the ledger failed (the failure is drawn), or, with `--check-bundle`, a step failed. 64 means a usage error, an unknown or ambiguous subject, an output that exists, or a cap that cannot be met. There is no exit 2 or 3.

## What a lineage does not show

See [Limitations](limitations.md). In short: it draws one ledger, as recorded. It does not show what a model retains, what a store or file holds now, or anything that left no record.

The documentation site has the full reference, the viewer embedded, and recorded examples: [`lineage-python`](../../../examples/lineage-python/) and [`support-rag-python`](../../../examples/support-rag-python/). The design is in `docs/design/lineage.md`.
