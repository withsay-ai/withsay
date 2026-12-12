## What and why

<!-- What does this change, and why? Link the issue it fixes, e.g. "Fixes #12". -->

## Design

<!-- For a change to a public interface, the receipt format, a verdict rule, the safety rules, or a new adapter or connector: link the agreed docs/design change and the sections it follows. Otherwise write "none". -->

## How it was tested

<!-- List the commands you ran (see CONTRIBUTING.md), e.g. cargo nextest, clippy, fmt, pytest with WITHSAY_BIN, npm test, an example. -->

## Checklist

- [ ] Tests cover the change, and they use no network, no API key and no real `HOME` (contract §1.2)
- [ ] `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass, if Rust changed
- [ ] Docs (README, `docs/book`, `spec/`, `examples/`) updated if user-visible behaviour changed
- [ ] **I have read the [Contributor License Agreement](https://github.com/rushabh31/withsay.ai/blob/main/CLA.md) and I agree to it for this and all my future contributions to this project.** I keep the copyright in my work; I may make this agreement (for example, my employer allows it).
