# Withsay core

This is the workspace root. `docs/`, `examples/` and `tools/` are git submodules for
withsay-docs, withsay-examples and withsay-bench; each has its own CLAUDE.md.

@CONTRIBUTING.md
@REPOSITORIES.md

## Never touch the real setup

Withsay hooks into Claude Code and Codex, so a careless run can change the developer's own
agent config. Contract §1.2 in `docs/design/contract.md` has the full rules.

- The SessionStart hook points `WITHSAY_HOME`, `WITHSAY_KEY_DIR` and `WITHSAY_SYSTEM_CONFIG`
  at a scratch directory. If they are unset, set them before any cargo, uv, npm or example run.
- Never run `withsay init`, `withsay uninstall`, `withsay hook ...` installs or key generation
  against the real home.
- Never install or enable `plugins/claude-code` or `plugins/opencode` in your own agent.
- A test that needs the network, an API key or a real model is a bug. Use a stub or fixture.

## Checks by area (run the ones for what you touched)

- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo nextest run --workspace --no-fail-fast -E 'not test(=serve_p95)'`, `cargo test --doc --workspace`.
- `serve_p95` runs alone (`sync && cargo nextest run -p withsay-cli --test serve_p95 --no-capture`).
- Windows CI is build and test only. MSRV is 1.95 (`cargo +1.95 check --workspace`).
- Snapshots: `cargo xtask golden`, then review every changed `.snap` before committing.
- Clients and examples need `WITHSAY_BIN` (absolute path to `target/debug/withsay`).
- The `/check` skill maps changed paths to these commands.

## Changes

- Public interface, receipt format, verdict rule, safety rule, new adapter or connector:
  design change in `docs/design` first (`/design-first`).
- Companion change: branch inside the submodule, merge there, then pin the merged commit in
  core (`/companion-change`, `/pin-bump`).
- Commit subject: `area: plain summary`. One change per PR. Say which checks you ran.
- Pushes to core `main` can redeploy withsay.ai through the Pages workflow. Work on branches.
