# Contributing to withsay

Thank you for helping. This file says how to build and test every part of the repository, the rules tests must follow, how to propose a change, and the licence terms for contributions. The commands are the ones CI runs ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)); if the two ever disagree, CI is right and this file needs a fix.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems privately, as [SECURITY.md](SECURITY.md) describes, not in a public issue.

## Clone the workspace

```sh
git clone --recurse-submodules https://github.com/withsay-ai/withsay.git
cd withsay
```

After updating core, run `git submodule update --init --recursive`. For a change spanning repositories, follow the [repository guide](REPOSITORIES.md) and link the companion pull requests.

## What you need

- Rust 1.95 or newer (the MSRV), with `clippy` and `rustfmt`, and `git` on your `PATH`
- [`cargo-nextest`](https://nexte.st/) (optional; `cargo test` works too) and [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) for the supply-chain check
- [`uv`](https://docs.astral.sh/uv/) for the Python client and the Python examples (Python 3.10 to 3.13)
- Node.js 20 or 22 with `npm` for the TypeScript client and the TypeScript examples
- On Linux, [bubblewrap](https://github.com/containers/bubblewrap) (`bwrap`) for the sandboxed test re-run probe. On Ubuntu 24.04, AppArmor blocks the unprivileged user namespaces it needs; CI runs `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` first.

## Safety first: tests never touch your real setup

No test, example or manual run may use the network, an API key, a real model, your real `HOME`, `~/.claude`, `~/.codex`, `~/.config` or the OS keychain. The only network use is installing packages (`cargo`, `uv run`, `npm ci`) before the run. The full rules are in [`docs/design/contract.md`](https://github.com/withsay-ai/withsay-docs/blob/main/design/contract.md) §1.2. In short:

- Tests build their own paths in a temporary directory, or start the binary with `HOME`, `WITHSAY_HOME`, `XDG_CONFIG_HOME`, `WITHSAY_KEY_DIR`, `CLAUDE_CONFIG_DIR` and `CODEX_HOME` all pointing into it, and `WITHSAY_SYSTEM_CONFIG` pointing at a file that does not exist.
- Fixture git repositories live in temporary directories, set `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` to an empty file, and use only path or `file://` remotes. GitHub tests use a local HTTP stub through `WITHSAY_GITHUB_API`.
- Never run `withsay init`, key generation or hook installation against your real home, and do not install this repository's own hooks or plugin while developing.

When you run the suites yourself, point `WITHSAY_HOME` at a scratch directory first, as CI does:

```sh
export WITHSAY_HOME="$(mktemp -d)/withsay-home"
```

A test that needs the network or a key is a bug. Use a stub or a recorded fixture instead.

## Smallest useful pull request

One change, with the check that would have caught it. Run the command for what you touched; the sections below give the setup.

| Change | Smallest useful pull request | Test command |
| --- | --- | --- |
| Rust bug | A failing test and the fix in one crate | `cargo nextest run -p <crate>`, then `cargo clippy --workspace --all-targets -- -D warnings` |
| Python client or adapter | One behaviour and its test | in `clients/python`: `uv run --all-extras pytest -q`, `ruff check .` and `mypy` |
| TypeScript client or adapter | One behaviour and its test | in `clients/typescript`: `npm test && npm run test:conformance` |
| Conformance case | One case, documented in its folder's README | that folder's `lint.py`, then the client suites |
| Verifier or receipt spec | A vector that shows the difference, then the text | `node --test spec/verifier/*.test.mjs` |
| Example | One example or one scenario in it | in its folder: `sh run.sh`, `npm ci && npm start` or `uv run --locked main.py` |
| Documentation page (withsay-docs) | One page | in `docs/site`: `pnpm run check:recordings`, `pnpm build`, `pnpm run check:budget` |
| README or version labels | The text, with the lab block unchanged or regenerated | `python3 scripts/versions.py --check` and `python3 scripts/usability/lab_block.py --check README.md` |
| Lab, version or release scripts | One rule and its test | `python3 scripts/usability/test_usability.py`, `python3 scripts/test_versions.py` or `python3 scripts/release/test_release.py` |
| Bench tools (withsay-bench) | One check or one data fix | in `tools`: `python3 -m unittest discover -s tests` |

A fixture, recording, lockfile or test vector changes only when the behaviour it records changes, and the pull request says why.

## Rust workspace

From the repository root:

```sh
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings

# tests, as CI runs them (the latency test runs alone, see below)
cargo nextest run --workspace --no-fail-fast -E 'not test(=serve_p95)'
sync && cargo nextest run -p withsay-cli --test serve_p95 --no-capture   # sync: flush build writes first
cargo test --doc --workspace

# without nextest
cargo test --workspace

# supply chain (licences, advisories, sources; see deny.toml)
cargo deny check

# MSRV
cargo +1.95 check --workspace
```

- `serve_p95` measures the daemon's latency budget, so it runs on its own (in CI, its own `latency` job on a fresh runner): other tests' disk syncs would skew it. CI skips it, and `fmt` and `clippy`, on Windows; Windows is build-and-test only.
- Snapshot tests use `insta`. To accept new snapshots, run `cargo xtask golden`, then review every changed `.snap` file before you commit it.
- Code style is `rustfmt` with the settings in [`rustfmt.toml`](rustfmt.toml). Clippy warnings fail CI.

## Python client (`clients/python`)

```sh
cargo build -p withsay-cli
export WITHSAY_BIN="$PWD/target/debug/withsay"
cd clients/python
uv run --all-extras ruff check .
uv run --all-extras mypy
uv run --all-extras pytest -q
```

- `WITHSAY_BIN` must be an absolute path to a built `withsay` binary. With it, the shared protocol tests run against the stub and a real daemon; without it, the real-daemon runs are skipped and the framework conformance tests fail on purpose (they need the binary).
- The LangChain, Deep Agents and Google ADK extras need Python 3.11 or newer. On 3.10, add `--ignore=tests/langchain --ignore=tests/adk`. CI runs 3.10 to 3.13 and type-checks on 3.13.

## TypeScript client (`clients/typescript`)

```sh
cargo build -p withsay-cli
export WITHSAY_BIN="$PWD/target/debug/withsay"
cd clients/typescript
npm ci
npm test
npm run test:conformance
```

As in Python, `WITHSAY_BIN` switches the shared tests from the in-language stub to a real daemon, and `npm run test:conformance` fails without it. CI runs Node 20 and 22.

## Examples (`examples/`)

Every example runs offline with one command, starts its own daemon in a temporary directory with a temporary `HOME`, checks its own scenarios and exits non-zero if one fails. All of them need `WITHSAY_BIN`:

```sh
cargo build -p withsay-cli
export WITHSAY_BIN="$PWD/target/debug/withsay"

# TypeScript examples install the local client, which must be built first
(cd clients/typescript && npm ci && npm run build)

cd examples/<name>
sh run.sh              # if the example has run.sh (cli)
npm ci && npm start    # if it has package.json
uv run --locked main.py  # otherwise
```

[`examples/README.md`](https://github.com/withsay-ai/withsay-examples/blob/main/README.md) lists each example and what it shows. A new example must keep the same rules: offline, scripted model, no API key, nothing written outside a temporary directory or its own `.venv/` and `node_modules/`, and it must be added to the `examples` matrix in CI.

## Documentation

The user guide is an mdBook in [`docs/book`](https://github.com/withsay-ai/withsay-docs/tree/main/book); build it with `mdbook build docs/book`. The receipt format and its test vectors are in [`spec/`](spec/). If your change alters behaviour a user can see (a flag, an exit code, a verdict rule, output text), update the README, the book or the spec in the same pull request or a linked companion pull request.

## Design changes

Behaviour is specified before it is built. The design documents are in [`docs/design`](https://github.com/withsay-ai/withsay-docs/tree/main/design):

- [`contract.md`](https://github.com/withsay-ai/withsay-docs/blob/main/design/contract.md): the interface contract between crates (types, seams, safety rules, acceptance tests)
- [`frameworks.md`](https://github.com/withsay-ai/withsay-docs/blob/main/design/frameworks.md): library mode, the daemon protocol, framework adapters, OpenTelemetry and memory connectors
- [`framework-apis/`](https://github.com/withsay-ai/withsay-docs/tree/main/design/framework-apis): notes on each third-party API an adapter is built against, with the version read

For a change to a public interface, the receipt format, a verdict rule, the safety rules or a new adapter or connector:

1. Open an issue describing the problem and the proposed behaviour.
2. Send the design change as its own pull request (or its own first commit) against `docs/design`, citing the section it adds or replaces. Past examples in the history: `design: v0.6 memory connectors (§15) ...`.
3. Implement it once the design is agreed, citing the same section numbers in code comments and tests where it helps a reader.

Bug fixes and changes that keep every documented behaviour do not need a design step.

## Commits and pull requests

- `main` is protected: work on a branch and open a pull request. It merges when `ci-ok` and `versions` pass. Releases are described in [REPOSITORIES.md](REPOSITORIES.md#cut-a-release).
- Keep each pull request to one change. Split unrelated fixes.
- Commit subjects follow the existing history: a short area prefix, a colon, and a plain summary, for example `tests: accept Python 3.12+'s longer json non-finite message`, `clients: shared strike core ...` or `CI: print serve_p95 percentiles`. Use the body to say why.
- Every new non-trivial branch gets a test. Bug fixes come with a test that fails without the fix.
- Run the checks for every part you touched (see above) before you open the pull request, and say in it what you ran.
- Fill in the pull request template, including the CLA checkbox.

## Contributor License Agreement

Contributions are accepted under the [Contributor License Agreement](CLA.md). You keep the copyright in your contribution; the CLA grants the project owner a copyright and patent licence that includes the right to relicense it, including under commercial terms. The code in this repository stays Apache-2.0; the CLA is what lets the project also offer separately licensed products later (see the License section of the [README](README.md#contributing-and-license)).

You agree to the CLA by ticking its checkbox in the pull request description. A pull request without that box ticked cannot be merged. If you contribute for an employer, make sure you are allowed to agree to it on their behalf.

The project name and logo are covered by [TRADEMARKS.md](TRADEMARKS.md), not by the Apache License.
