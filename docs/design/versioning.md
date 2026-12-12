# Version labels: what each names, three schemes, one proposed

Status: proposal, 12 December 2026. Owner action O1 in `docs/design/review-response.md` section 2.3. Nothing in this
file is adopted. It chooses no number and changes none.

## 1. What each label names

The repository carries several numbers. Each names a different thing. The values below are the ones read on the date
above by `scripts/versions.py`; the policy file `versions.policy.json` records them.

| Label | Value today | Read from | What it names |
| --- | --- | --- | --- |
| Workspace | `0.1.0` | `Cargo.toml` | the Rust workspace, and the `withsay` binary built from it |
| Crates | `0.1.0` each (`xtask`: `0.0.0`) | `crates/*/Cargo.toml` | fourteen crates inherit the workspace number; `xtask` carries its own and is not published |
| Python client | `0.4.0` | `clients/python/pyproject.toml`, `__init__.py` | the `withsay` Python package |
| TypeScript client | `0.4.0` | `clients/typescript/package.json`, `src/index.ts` | the `withsay` npm package |
| Daemon protocol | `1` | `engine.rs`, `serve.rs`, both clients | the requests `withsay serve` accepts; another number is answered `unsupported_version` |
| Receipt format | `https://withsay.ai/receipt/v0.1` | `crates/withsay-core/src/lib.rs`, `spec/schemas/` | the `predicateType` written into every receipt; the schema ids carry `receipt-v0.1` |
| Receipt specification | `v0.1` and `v1.0 release candidate 1` | `spec/receipt-*.md` | two written documents of the format; both are kept |
| Lineage document | `withsay-lineage/1` | `crates/withsay-lineage/src/model.rs`, `spec/lineage/graph.schema.json` | the JSON that `withsay lineage --format json` writes |
| Roadmap rows | `v0.1` to `v0.11` | `README.md` | milestone names in the Status table. They are not release numbers, and `v0.10` has no row |

Not read: the manifests under `examples/` and `docs/site/package.json` (`0.0.0`, private). They are not product labels.
There is no label for the spec corpus (`spec/conformance`, `spec/vectors`) as a whole; its parts are identified by the
format ids above. No release has been published, so none of these is the number of something a person can install.

## 2. Three schemes

### A. Separate labels, recorded (the position today)

Each label moves on its own. The policy file records them and the check reports a label that moved without the policy.

- Costs: there is no one number to quote for "this version of withsay". A reader has to know which of seven labels a
  report means. The check reports drift between files and policy; it cannot say whether a move was intended.
- Does not require: any change to any file.

### B. One product number for the binary, the crates and both clients; protocol and formats separate

The workspace, every crate, the Python package and the npm package carry one number and move together. The daemon
protocol, the receipt format, the lineage schema and the roadmap rows keep their own labels, because each names a
contract another party can depend on.

- Costs: a fix that touches only one client moves the number of the binary and of the other client. Each release edits
  five manifests or constants. The owner must pick a starting number; the clients stand at `0.4.0` and the workspace at
  `0.1.0`, and a number already published to a registry cannot be used again (nothing is published yet, so
  this does not bind today).
- Gains: one number can be quoted for the product. A mismatch between binary and client is a check failure, not a
  question for the reader.

### C. One number for everything, roadmap rows renamed to releases

Binary, crates, clients, protocol, receipt format and lineage schema move together, and the rows `v0.1` to `v0.11`
become release names.

- Costs: the protocol and the receipt format are read by software that was not built with the product; tying them to
  the product number makes every product release look like a wire change. The rows were named before any release, and
  renaming them breaks the links and the sentences that use them. Receipts already written carry `receipt/v0.1`, so that
  label could not follow the product number without a second format id.
- Gains: one number for all of it.

## 3. Proposed

Status: `proposed`. Not adopted.

Scheme B. The reasons are limited to what the costs above show: it gives one quotable number for the parts that are
built and shipped together, and it leaves the contracts that other software reads on labels of their own. It does not
settle which number to start from, and it does not settle whether to publish clients and binary on the same day.

If the owner adopts a scheme, the change is made in `versions.policy.json`: the labels take their new values, the
`agree` groups of the chosen scheme are joined (for B, the Python and TypeScript groups join the workspace group), and
`status` is set to the owner's word for it. `scripts/versions.py` prints `status` and compares values and groups. It
does not read the meaning of a status, so a status other than `descriptive` changes nothing in the check by itself.

## 4. What the check reads and what it does not establish

- It reads the files named in section 1 and, when given one, the output of `withsay -V` or a saved `health` reply.
  Without those, the daemon is not asked, and the table shows no `binary.` or `health.` row.
- It compares each label with the policy file, and compares the labels that name one thing with each other (a manifest
  with its module constant and with the README table).
- It does not establish that a published package carries the number, that a tag exists, or that two machines built the
  same binary. It does not choose a number.
- `.github/workflows/versions.yml` runs the check and its tests on the paths that hold labels. Nothing in the workflow
  publishes or tags.
