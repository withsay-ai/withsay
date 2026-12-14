# Changelog

One section per release, newest first. The release page is written from the section of its tag, so a tag without one
does not release. Version rules are in [REPOSITORIES.md](REPOSITORIES.md#cut-a-release).

## 0.1.1 (2026-12-13)

- `withsay init --harness opencode` writes the OpenCode plugin itself, so `cargo install withsay` needs no copy from the
  repository. `--dry-run` shows it and `withsay uninstall` removes it. OpenCode 1.x only.
- The Rust crates are on crates.io: `cargo install withsay --locked`.

## 0.1.0 (2026-12-13)

First release, early (0.x): the CLI, the client APIs and the formats may change before 1.0.

### What is in it

- `withsay` binary 0.1.0: check a claim against Git, files, the agent's tool calls or a test re-run; signed receipts in a
  local append-only ledger; errata; lineage; hooks for Claude Code and Codex; the `serve` daemon (protocol 1).
- Unlearn: withhold a record from files, prompts, memory stores and tool results, check for it, and restore it.
- Python client 0.4.0 (wheel and sdist) and TypeScript client 0.4.0 (npm archive), with framework adapters.
- Receipt format `receipt/v0.1`, lineage format `withsay-lineage/1`.

### Fixed

- The sandbox of the test re-run probe could signal every process of the user on Linux with procps-ng older than 4.0.5
  (`kill -KILL -<group>` read as `-1`). Builds from commits before `02a759d` have this defect: replace them.

### Known limits

- A daemon killed in the middle of an append can leave the ledger refusing every write
  ([#13](https://github.com/withsay-ai/withsay/issues/13)).
- Release files have checksums, not a signature. No release decision is recorded for this version.
- No Windows binary. Nothing is published to PyPI or npm.
- An agent with unrestricted shell access as the same user can defeat any local tool.
- The full list is at <https://withsay.ai/docs/limitations>.

### Install

```sh
cargo install withsay --locked   # from crates.io, Rust 1.95 or newer

# or the release binary
curl -fsSLO https://github.com/withsay-ai/withsay/raw/v0.1.0/install.sh
sh install.sh --version v0.1.0 --prefix ~/.local
```
