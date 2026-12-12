# Install

The crate is not published on crates.io, and there are no release binaries yet. Install from source.

## Requirements

- Rust 1.95 or newer (edition 2024).
- `git` on your `PATH`. Withsay.ai reads local refs and objects itself, but asks the `git` binary for remote state so your credential helpers and SSH config apply.
- For the test re-run probe [v0.2]: `sandbox-exec` on macOS (present by default) or `bwrap` (bubblewrap) on Linux. Without one, the probe refuses to run unless you allow unsandboxed runs (see [Configuration](configuration.md)). Windows has no sandbox in this version.

## Build and install

```sh
git clone https://github.com/rushabh31/withsay.ai
cd withsay.ai
cargo install --path crates/withsay-cli
```

This installs one binary, `withsay`. Hook configurations call it by name, so it must be on the `PATH` that your agent harness sees, not only your interactive shell.

Check the install:

```sh
withsay --help
```

## Where files go

| What | Where |
| --- | --- |
| User config | `$WITHSAY_HOME/config.toml`, else `$XDG_CONFIG_HOME/withsay/config.toml`, else `~/.config/withsay/config.toml` (Windows: `%APPDATA%\withsay`) |
| Signing key | `<key dir>/key` and `<key dir>/key.pub`; key dir is `$WITHSAY_KEY_DIR`, else the user config directory |
| System config | `$WITHSAY_SYSTEM_CONFIG`, else `/etc/withsay/config.toml` (Windows: `%PROGRAMDATA%\withsay\config.toml`) |
| Per-repository data | `<repo>/.withsay/` (contains its own `.gitignore`, so git ignores it) |
| Claude Code settings | `$CLAUDE_CONFIG_DIR`, else `~/.claude` |
| Codex settings [v0.3] | `$CODEX_HOME`, else `~/.codex` |

Nothing is written until you run `withsay init`. `withsay check` never creates a key or a `.withsay/` directory.

## Preview what `init` would change

`withsay init --dry-run` prints the hook entries and the file each would go in, then says where it would create the ledger and the signing key if none exists. It writes nothing. Use `--harness` and `--scope` with it as you would with `init`.

## Uninstall

*Added 2026-12-12.*

```sh
withsay uninstall --dry-run     # what would be taken out; writes nothing
withsay uninstall               # take out the hook entries init wrote
cargo uninstall withsay-cli     # the binary, if you installed it with cargo
```

`uninstall` takes out the handlers that `init` wrote into the Claude Code settings file and the Codex hooks file, at project scope by default and at user scope with `--scope user`. Every other setting and hook in the file is kept, and a file that held nothing else is deleted.

What stays on disk, and why:

- The ledger, `<repo>/.withsay/` in each repository where `init` ran. It is your record; run `withsay export` first if you want a copy.
- The signing key, in the key directory. The ledger can be verified only with the public key, so keep `key.pub`. Deleting the private key means new receipts cannot be signed with it.
- The vault, `<WITHSAY_HOME>/vault/`, which holds what a withholding replaced if you made one. It is a copy of that text on this machine.
- The user config. `uninstall` does not read or edit it.

Deleting any of these is by hand. `uninstall` does not stop a `withsay serve` that is running, and it does not remove the Python or TypeScript client.
