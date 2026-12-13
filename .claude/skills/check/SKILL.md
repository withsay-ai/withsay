---
name: check
description: Run the CI checks that match the files changed on this branch (Rust, clients, examples, docs, bench) and report what passed. Use before opening a pull request or when asked to "run the checks".
---

# Run the checks for what changed

1. List changed paths: `git diff --name-only origin/main...HEAD` plus `git status --porcelain`.
   For submodules, also run the same inside `docs`, `examples` and `tools` if they have changes.
2. Confirm `WITHSAY_HOME` points at a scratch directory. If not, `export WITHSAY_HOME="$(mktemp -d)/withsay-home"`.
3. Run only the matching groups, using the exact commands in CONTRIBUTING.md:
   - `crates/`, `xtask/`, `Cargo.*`: fmt check, clippy `-D warnings`, nextest without `serve_p95`, doc tests.
     Add `cargo deny check` if `Cargo.lock` or `deny.toml` changed.
   - `clients/python/`: build the CLI, set `WITHSAY_BIN`, then ruff, mypy, pytest via `uv run --all-extras`.
   - `clients/typescript/`: build the CLI, set `WITHSAY_BIN`, `npm ci`, `npm test`, `npm run test:conformance`.
   - `examples/<name>/`: build the CLI (and the TypeScript client for `-typescript` examples), then the
     example's own command (`sh run.sh`, `npm ci && npm start`, or `uv run --locked main.py`).
   - `docs/site/` or `docs/website/`: see docs/CLAUDE.md. `docs/book/`: `mdbook build docs/book`.
   - `tools/`: see tools/CLAUDE.md (smoke profile).
   - `spec/`: the Rust tests that read the vectors, plus `python3 scripts/test_versions.py` if versions changed.
4. Report one line per group: command, pass or fail, and the first failing test with its error.
   Do not fix failures unless asked; say what you would change.
