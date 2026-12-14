# withsay

Withsay checks what an AI agent says it did against what actually happened: its own tool calls, Git, the file system, a re-run of the tests.

This crate installs the `withsay` command. It needs Git and Rust 1.95 or newer. No API key.

```sh
cargo install withsay-cli --locked
```

Then, in any Git repository with a remote:

```sh
withsay check "pushed to origin/main"   # CONTRADICTED until main is on the remote (exit 2)
git push origin main
withsay check "pushed to origin/main"   # VERIFIED (exit 0)
```

This is pre-release software; the CLI may change before v1.0. The other `withsay-*` crates are its internal parts and make no API stability promise.

[Website](https://withsay.ai/) · [Docs](https://withsay.ai/docs/) · [Source](https://github.com/withsay-ai/withsay) · [Trademarks](https://github.com/withsay-ai/withsay/blob/main/TRADEMARKS.md)
