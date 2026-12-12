# Building what can be built of owner actions O1 to O14

Status: design for the build, 12 December 2026. Companion to `docs/design/review-response.md` section 2.3.

The review-response plan listed fourteen actions it could not close from inside this repository. Eleven of them
have a part that is code, a harness, a pipeline or a document, and that part is built here. The part that needs an
outside party stays with the owner, and every page, report and tool built from this design says which part is which.

## 0. The rule that binds every package

A harness is not a result. Each package builds the means to produce the evidence and, where it can, runs the means on
this machine and reports what it did. It never writes, in code, docs or a report, that the evidence exists when the
run has not been made by the party the action names. Concretely:

1. A tool that would have outside effects (publish, submit to a public log, contact a provider, enrol people) is
   built, tested against a local stand-in, and shipped switched off. It needs an explicit flag and, where it spends
   money or posts data, an environment variable that this repository never sets.
2. Every report the tools write carries a `scope` block stating where it ran (machine class, store, release) and a
   `not_established` list. A report from a double or a local stand-in says `double` or `local stand-in`.
3. Numbers in budgets are measured values with the machine they came from, labelled `provisional` until a release
   runner sets them. No budget is a promise to a user.
4. Seed data is labelled `synthetic-seed`. No package writes records that look like real customers, real
   annotators, real participants or real incidents.

Words and wire rules from `review-response.md` section 4 apply unchanged: the listed banned words, no icons or
emoji, no regulation named, no outcome promised, no version number changed, wire changes additive only, old
corpora unchanged. Withsay.ai cannot change model weights and no text may suggest it.

## 1. Packages

Each package works on its own branch from `main`, owns the paths listed, creates new files rather than editing
shared ones, and puts a new workflow in its own file under `.github/workflows/` (nobody edits `ci.yml`).

### P-O1. Version policy and a check that the labels agree (O1)

The labels today: workspace `0.1.0`, Python and TypeScript clients `0.4.0`, roadmap rows up to `v0.11`, protocol `1`.
This package does not choose or change any of them. It builds the means to see them and a policy the owner can adopt.

- `docs/design/versioning.md`: what each label names (product release, crate, client package, wire protocol, receipt
  format, spec corpus); three candidate schemes with what each costs; the one recommended, marked `proposed`.
- `scripts/versions.py`: reads every label from the manifests (`Cargo.toml`, `pyproject.toml`, `package.json`, the
  daemon `health` output when a binary is given, `spec/` format ids, roadmap rows in `README.md`), prints a table, and
  with `--policy FILE` checks them against a policy file. `--check` exits 1 when the labels disagree with the policy.
- `versions.policy.json`: the current labels recorded as they are, with `status: "descriptive"`, so the check holds
  today and fails the day a label moves without the policy.
- `.github/workflows/versions.yml`. Docs: one short page `docs/site/content/docs/versions.mdx`.
- Owns: the paths above. Tests: `scripts/test_versions.py`.

### P-O2. Release pipeline, packages and checksums (O2)

Nothing is published by this package. It builds a pipeline that publishes when the owner pushes a tag from their own
account, and a dry run that works without one.

- `.github/workflows/release.yml`: on a `v*` tag, builds `withsay` for macOS arm64 and x86_64 and Linux x86_64 and
  arm64 (musl where it builds), builds the Python wheel and sdist and the TypeScript package tarball, writes
  `SHA256SUMS`, an SBOM per artifact (a plain dependency listing from the lockfiles; no new dependency), and a
  `release-manifest.json` (artifact, size, sha256, git revision, build time). Signing is a separate, optional job
  that runs only if the owner has set a signing identity in repository secrets; the job is written and unused.
  Publishing to crates.io, PyPI and npm is separate, off by default, and each step needs a repository variable the
  owner sets.
- `scripts/release/dry_run.sh`: builds what the workflow builds, locally, into `dist/`, writes the same manifest,
  and checks it with `scripts/release/verify_manifest.py` (re-hashes every file, reports mismatches).
- `install.sh`: downloads a named release's archive for the host, verifies it against `SHA256SUMS` before use, and
  refuses on mismatch; supports `--print-only`, `--version`, and `--prefix`. It refuses to run without a version.
- Docs: update `docs/site/content/docs/install.mdx`, `docs/book/src/install.md` and the install lines of `README.md`
  to describe the pipeline as built and unpublished; keep the source-build route.
- Owns: the above and those three doc files. Tests: `scripts/release/test_release.py` (manifest and installer
  against a local file server).

### P-O3. Live-provider matrix harness (O3, and the paired cases of O4)

The paired undo and restore cases, run against real services, with no service present here.

- `clients/python/tests/live/` and `clients/typescript/test/live/`: one module per provider (Mem0 OSS, Mem0
  platform, LangGraph store, Graphiti, pgvector) running the paired cases of `review-response.md` WP6 to WP8
  (strike; edit during the hold; restore; undo of one of two corrections; recheck with `source_version`) through the
  public connector. Each module is skipped with a stated reason unless its environment variables are set.
  LangGraph `InMemoryStore` and a local SQLite-backed store need none and run when the package is importable.
- `tools/live-stores/`: `compose.yml` for PostgreSQL with pgvector and a Graphiti-compatible graph database, a
  `README` listing the exact environment each module reads, and `run.sh` that starts, waits, runs, and stops them.
- `.github/workflows/live-matrix.yml`: nightly and manual; each job gated on its provider's repository secret;
  uploads `live-results.json`.
- `docs/site/compat.py` reads `live-results.json` if present and adds a column `live run` to the generated
  compatibility table: `not run` by default; with a file, the date, provider version and result. Docs page
  `docs/site/content/docs/live-matrix.mdx` states what a green row means and does not mean.
- Owns: the paths above, `docs/site/compat.py` (live column only), the compatibility page text for that column.

### P-O5. Audit pack and parser hardening (O5)

An independent audit is the owner's. This package makes it cheap to start and finds what it can first.

- `docs/audit/`: `SCOPE.md` (formats and code in scope: receipt, ledger line, checkpoint note, bundle, DSSE
  envelope, key rotation), `THREAT-MODEL.md` (assets, who can do what, what is out of scope and why, the same-user
  limit stated), `REPRODUCE.md` (commands that regenerate every vector and run every verifier), `QUESTIONS.md`
  (specific questions for an auditor: canonicalisation, domain separation, rotation, truncation, replay).
- `scripts/audit/make_pack.sh`: produces `audit-pack.tar` of the specs, vectors, the second verifier, hashes of the
  source files in scope, and the docs above; `scripts/audit/check_pack.py` re-hashes it.
- Hardening: mutation tests for the receipt, ledger-line, checkpoint-note and bundle parsers (every byte flipped,
  truncated, duplicated, reordered, with oversized lengths, deeply nested JSON, invalid UTF-8, huge numbers, signed
  zero, duplicate keys); each must end in a refusal with a reason and never a panic, hang or accept. Failures are
  fixed when the fix is local to a parser, and listed in the report when not. Hand-rolled mutators; no new
  dependency; fixed seeds with a `SEED` and `ROUNDS` environment variable.
- Owns: `docs/audit/`, `scripts/audit/`, new test files `crates/*/tests/mutation_*.rs`, parser fixes in
  `crates/withsay-ledger/src/**` and `crates/withsay-cli/src/bundle.rs` only where a mutation test fails.

### P-O6. Rekor submission and independent readback (O6)

Anchoring exists (`crates/withsay-cli/src/anchor.rs`) and has never met the real log. The package makes it ready to,
without contacting it.

- Read `anchor.rs`, `tests/anchor.rs` and the receipt spec's anchoring section first. Add an independent readback:
  after a submission, fetch the entry by uuid and by log index, verify the inclusion proof against the log's signed
  tree head with the log's public key, and compare the stored body to what was submitted; report each as data.
- `spec/verifier/` (Node): a second implementation of that verification (Merkle inclusion proof, signed entry
  timestamp, checkpoint note), with test vectors in `spec/anchor/` taken from the public format description, not from
  any live call.
- A local stand-in Rekor in `crates/withsay-cli/tests/support/` (std only) that serves the endpoints the client uses,
  and variants that lie: wrong proof, wrong key, entry for different content, stale tree head, truncated body. The
  readback must refuse each.
- `withsay anchor submit --rekor-url URL --i-understand-this-publishes` (additive): the flag is required and the
  default URL is empty, so the command never reaches a public log by accident. `docs/site/content/docs/anchoring.mdx`
  says what a submission publishes (a hash and a signature, no text), what it does not establish, and that no
  submission to the public log has been made from this repository.
- Do not contact any public log. Tests use the local stand-in only.
- Owns: `crates/withsay-cli/src/anchor.rs`, its tests, `spec/anchor/`, the anchoring page, the Node verifier's anchor module.

### P-O7. First-receipt kit and usability study kit (O7)

People are the owner's. The kit measures what a machine can and gives a study its materials.

- `docs/site/content/docs/first-receipt.mdx`: the path from install to a first receipt, as numbered commands. Every
  command in it is in a fenced block tagged `first-receipt`.
- `scripts/usability/first_receipt_timer.py`: runs exactly those fenced commands in a new temporary home with a
  built binary, times each step, records the receipt it ends with, and writes `first-receipt-run.json` (steps,
  seconds, exit codes, the receipt id, `scope: automated, no participant`). A docs build check fails if the page and
  the script drift (the script reads the page).
- `docs/usability/`: `PROTOCOL.md` (two studies: ten first-time users to a first receipt within five minutes; ten
  users reading a receipt page and a lineage page and answering comprehension questions; recruitment criteria,
  tasks, scripts the moderator reads, what is recorded, what stops a session, how a result is scored),
  `CONSENT.md` (plain consent text for the owner's counsel to review), `SHEET.csv` (one row per participant per
  task: start, end, errors, help asked, quote), `QUESTIONS.md` (the comprehension items with the right answers
  drawn from the receipt and lineage fixtures), and `scripts/usability/score.py` (reads the sheet, reports the
  share within five minutes, median, comprehension rate, with a stated `n` and no rounding up).
- Where the automated run shows a step that fails or confuses, fix the docs or message; if the fix is a code change,
  keep it additive and small and list it.
- Owns: the paths above and `crates/withsay-cli/src/**` messages only where the run shows a defect.

### P-O8. Extraction evaluation set and tool (O8)

The 1,000 labelled claims need annotators. This package builds everything around them.

- `tools/extract-eval/`: format `README.md` and `schema.json` for a labelled item (project, session, source text,
  spans with claim type, negation and quotation flags, annotator id); a single-file offline HTML labelling page in
  the brand style (no network, no icons, keyboard driven, exports JSONL); `kappa.py` (agreement between two
  annotators: observed agreement, Cohen's kappa per claim type, a list of disagreements to adjudicate);
  `split.py` (whole projects held out, never split inside a project, with a fixed seed); and
  `crates/withsay-extract/examples/eval.rs` (runs the extractor over a split and writes precision, recall and F1
  per claim type with counts and a Wilson interval, plus every false positive and false negative with its text).
- A seed set under `tools/extract-eval/seed/` of about 120 items written for this purpose and labelled
  `synthetic-seed`, covering negation, future, quotation, structured and unstructured text, and the cases the
  review named. A table of its results is a test of the harness; the docs say it is not the measurement.
- `docs/site/content/docs/extraction-accuracy.mdx`: how a measured figure will be produced and published, and the
  line "no measured figure has been published". Nothing states a precision or recall as a property of the product.
- Owns: the above. Does not edit `crates/withsay-extract/src/**` (another package does).

### P-O11. Release gates, latency budgets, sustained load (O11)

- `scripts/gates/two_release.py`: given two binaries (previous and candidate), runs every critical case (the
  conformance scenarios 01 to 20, the synthetic corpus, the guard corpus, the lineage cases) against both and
  reports per case: holds in both, holds in one, holds in neither. Exit 1 unless every critical case holds in both.
  The list of critical cases is `spec/gates/critical.json`, built from the corpus by the script and checked in.
- `bench/`: workloads (`witness` on a short, a long and a multi-claim answer; `scan`; `unlearn` plan and apply;
  `verify` on a ledger of 1k, 10k and 100k receipts; `lineage` on the same), a driver that starts a daemon and
  measures p50, p95 and p99 with counts and the run's machine description, and `bench/budgets.json` holding a
  budget per workload with `status: "provisional"` and the measured value and machine it came from. `bench/check.py`
  fails when a run exceeds a budget by more than a stated margin.
- `bench/sustained.py`: a sweep at increasing concurrency and duration with a daemon under it, recording latency,
  errors, ledger size growth and resident memory; stops at a time limit; writes `sustained-run.json`.
- `.github/workflows/gates.yml`: runs the two-release gate and the budget check on a tag and on demand; the sustained
  sweep is manual.
- Owns: the paths above. Docs: `docs/site/content/docs/release-gates.mdx` saying what is checked and what is not.

### P-O12. Managed-deployment controls (O12)

The daemon is local and single-user (`limitations`). A managed deployment needs scope separation, key custody and
drills. This package builds those controls as an opt-in layer and does not change the local default.

- `crates/withsay-cli/src/managed/` (new module, wired by one additive subcommand group `withsay managed`):
  - scopes: one directory per customer scope holding its ledger, vault and keys, created with owner-only
    permissions; a registry file; every command takes `--scope NAME` and refuses a path that resolves outside the
    scope root (symlink and `..` tests); a test that a scope cannot read or write another's files through the CLI.
  - key custody: a signer interface with two implementations, a key file (today's) and an external command that is
    given the bytes to sign on stdin and returns a signature (so a key held in an HSM or cloud KMS can be used
    without the daemon holding it); a conformance test with a stand-in signer; docs state that the external signer is
    only as strong as what the owner puts behind it.
  - rotation rehearsal: `withsay managed rehearse-rotation` creates a throwaway scope, writes receipts, rotates the
    key, writes more, verifies the whole ledger and a bundle, and prints a report with each step.
  - recovery drills: `withsay managed drill --kind lost-index|truncated-tail|missing-checkpoint|bad-key` creates a
    throwaway scope, injects the fault, runs the documented recovery, and reports what was and was not recovered.
  - operators: a sidecar `operators.json` per scope naming an operator for each incomplete operation; `withsay
    managed incomplete` lists operations that are incomplete with their age and operator, and exits non-zero while any
    has no operator.
- Docs: `docs/site/content/docs/managed.mdx` and a runbook `docs/ops/RUNBOOK.md` for the drills. The pages say plainly
  that this is a layer for an operator who runs it, that no managed service exists, and that the same-user limit still
  holds inside one scope.
- Owns: `crates/withsay-cli/src/managed/**`, one line in `cmd.rs` and `main.rs` to register it, tests
  `crates/withsay-cli/tests/managed*.rs`, `docs/ops/`. Does not edit `unlearn.rs`.

### P-O13. Restart-sequence gate (O13)

- `crates/withsay-cli/tests/restart_gate.rs` (new, `#[ignore]` by default): a seeded generator of sequences over
  every durable step of `unlearn` (plan, apply per channel, vault write, journal write, report, restore, undo,
  verify, delivery report once it lands), each sequence killing the process at a randomly chosen step boundary (and
  mid-write, using the existing fault points; add fault points only as additive environment-gated hooks), restarting,
  resuming, and checking the invariants of `tests/unlearn_replay.rs`: no receipt signed twice, no store left in an
  unrecorded state, the ledger verifies, a second resume signs nothing, the vault restores the originals.
  `SEQUENCES` (default 1000), `SEED`, and `STEPS` environment variables; a failing sequence prints a one-line
  reproduction (`SEED=... SEQUENCE=...`) and writes its directory to a path for inspection.
- `.github/workflows/restart-gate.yml`: nightly 1,000 sequences, manual with a count.
- Run 1,000 sequences here once and report the real result, including any failure with its reproduction. Defects it
  finds in `unlearn.rs` are reported with a minimal reproduction and are not fixed by this package.
- Owns: the new test file, additive fault-point hooks if needed (listed), the workflow, a docs page paragraph in
  `docs/site/content/docs/limitations.mdx` stating the gate exists, its count and what it does not cover.

### P-O14. Defaults profile (O14), after the delivery-report package has merged

`on_incomplete="stop"` and `require_plan_digest` stay off by default until the owner decides. This package builds the
single switch that makes deciding a one-line change and makes the stricter setting reachable today.

- `withsay_core::config`: a `profile` setting, `standard` (today) or `strict`, read from `config.toml` and the
  environment `WITHSAY_PROFILE`; `strict` turns on `require_plan_digest` in the daemon and sets the clients'
  `on_incomplete` default to `stop` when the client reads the daemon's `health.profile` (new additive field).
- Python and TypeScript clients read `health.profile` once per connection; an explicit argument always wins.
- Tests for each combination; the conformance corpus `spec/conformance/clients/` gains rows for `strict`.
- Docs: where each default is stated, add the profile and the one-line change that would make `strict` the default.
- Does not change either default.

## 2. Order and merging

Wave 1, now, in parallel: P-O1, P-O2, P-O3, P-O5, P-O6, P-O7, P-O8, P-O11, P-O12, P-O13.
Wave 2, after the delivery-report package (WP-A) and the extractor package (WP-B) have merged: P-O14, then the
`unlearn.rs` split (a pure move of one concern per commit, each checked by `tests/unlearn_replay.rs` and the restart
gate). Merging is done by one person, branch by branch, with the full workspace test run after each.

## 3. What stays with the owner after this build

| Action | Built here | Still the owner's |
|---|---|---|
| O1 | Policy file, a check, three schemes with costs | Choose the scheme and the numbers |
| O2 | Pipeline, dry run, installer, manifest | Push a tag; hold the signing identity and registry accounts |
| O3 | Live modules, compose file, nightly workflow, results column | Provide accounts and services; read the first results |
| O5 | Audit pack, threat model, parser mutation tests | Commission and pay for the audit |
| O6 | Submission and readback, a stand-in log, a second verifier | Make the first public submission and review it |
| O7 | Timer, protocol, consent text, sheet, scorer | Recruit people, run sessions, counsel review of consent |
| O8 | Labelling page, agreement and split tools, evaluation harness, seed set | Annotators and the 1,000 labelled claims |
| O11 | Gates, benchmarks, sustained sweep, provisional budgets | Set budgets on the release runner; hold two releases |
| O12 | Scopes, signer interface, drills, operator records | Run it as a service; key custody choice; real drills |
| O13 | Gate harness and one local run of 1,000 sequences | Keep it nightly; treat failures as release blockers |
| O14 | One switch and strict profile | Decide the defaults |
