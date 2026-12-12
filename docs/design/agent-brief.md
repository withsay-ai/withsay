# Brief for every crate agent

Repo: the repository root (all paths below are relative to it). Design: docs/source/tsd.md. Interface contract (authoritative for every seam): docs/design/contract.md. Read §0, §1 and your own section(s) fully, plus §2 (withsay-core) for the shared types and §11 (acceptance tests) for your rows.

Parallel work: ~10 agents are editing this workspace at the same time, each in its own directories (listed in your task). Rules:

1. Edit only the paths your task gives you. Never edit the root Cargo.toml, Cargo.lock, docs/, or another crate. If you need a workspace dependency that is not in the root `[workspace.dependencies]`, do not add it: name it in your final report and work around it.
2. `withsay-core` is being finished by another agent right now. Code against the literal Rust in contract §2. Before compiling, check `cargo build -p withsay-core` succeeds; if it does not yet, write your code first and retry later (sleep via a short loop of `cargo build -p withsay-core` attempts every ~60 s, at most 20 min). If core's real API differs from the contract, follow the real core and report the difference. Never edit core.
3. Use your own build dir so agents do not block each other: prefix every cargo command with `CARGO_TARGET_DIR=target/<your-agent-letter>` (e.g. target/B). Build only your own packages (`-p <crate>`), not the whole workspace.
4. Other crates you depend on may not compile yet. Depend on them only as the contract's dependency table allows. If a sibling crate you need is not ready, write against the contract and verify with your own unit tests; report what you could not compile.
5. Safety (contract §1.2): never run `withsay init`, key generation, hook installation, or any test against the real $HOME, ~/.claude, ~/.codex, ~/.config or the OS keychain. Tests use tempdirs and set HOME, WITHSAY_HOME, XDG_CONFIG_HOME, WITHSAY_KEY_DIR, CLAUDE_CONFIG_DIR, CODEX_HOME, WITHSAY_SYSTEM_CONFIG into the tempdir. Fixture git repos set GIT_CONFIG_GLOBAL/GIT_CONFIG_SYSTEM to an empty temp file. No network in tests.
6. Style (Karpathy guidelines): minimum code that meets the contract and the TSD; no speculative abstractions, options or "for later" code; comment only non-obvious why. Every non-trivial branch gets a test. State assumptions in your report rather than guessing silently.
7. Done when, for each of your crates: `cargo build -p X`, `cargo test -p X`, `cargo clippy -p X --all-targets -- -D warnings`, `cargo fmt -p X --check` pass. Run them and report the real output. Do not git commit.
8. Final reply under 20 lines: what is implemented per milestone ([v0.1]/[v0.2]/[v0.3]), test count and result, every deviation from the contract, anything not verified.
