# Changelog

One section per release, newest first. The release page is written from the section of its tag, so a tag without one
does not release. Version rules are in [REPOSITORIES.md](REPOSITORIES.md#cut-a-release).

## 0.1.1 (2026-12-14)

First release, early (0.x): the CLI, the client APIs and the formats may change before 1.0.

### What is in it

- `withsay` binary: check a claim against Git, files, the agent's tool calls or a test re-run; signed receipts in a
  local append-only ledger; errata; lineage; hooks for Claude Code and Codex; the `serve` daemon (protocol 1).
- Unlearn: withhold a record from files, prompts, memory stores and tool results, check for it, and restore it.
- `withsay init --harness opencode` writes the OpenCode plugin itself. OpenCode 1.x only.
- Python and TypeScript clients (PyPI `withsay`, npm `withsay`), with framework adapters.
- One version number for the CLI, the Rust crates and both clients.
- Receipt format `receipt/v0.1`, lineage format `withsay-lineage/1`.

### Fixed

- The sandbox of the test re-run probe could signal every process of the user on Linux with procps-ng older than 4.0.5
  (`kill -KILL -<group>` read as `-1`). Builds from commits before `02a759d` have this defect: replace them.

### Known limits

- A daemon killed in the middle of an append can leave the ledger refusing every write. `withsay verify` then exits 4
  with `incomplete last line at byte N` (it still reports how many entries verified before it), hooks let the agent
  continue without recording, and no command repairs it ([#13](https://github.com/withsay-ai/withsay/issues/13)).
- Release files have checksums, not a signature. No release decision is recorded for this version.
- No Windows binary.
- An agent with unrestricted shell access as the same user can defeat any local tool.
- The full list is at <https://withsay.ai/docs/limitations>.

### Install

```sh
cargo install withsay --locked   # the CLI, from crates.io (Rust 1.95 or newer)
pip install withsay              # Python client
npm install withsay              # TypeScript client

# or the release binary instead of cargo
curl -fsSLO https://github.com/withsay-ai/withsay/raw/v0.1.1/install.sh
sh install.sh --version v0.1.1 --prefix ~/.local
```

## 0.1.0 (2026-12-13)

Rust crates on crates.io only. No release page, and no Python or TypeScript package.
