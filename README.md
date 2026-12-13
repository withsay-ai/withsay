<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-banner-light.svg">
  <img src="assets/withsay-banner-light.svg" alt="withsay.ai logo beside a receipt where the claim &quot;I refunded your order.&quot; is struck through in red because the refund call failed, stamped CONTRADICTED" width="1000">
</picture>

# Withsay

### Check what your AI agent says it did.

**[Website](https://withsay.ai/)** · **[Docs](https://withsay.ai/docs/)** · **[Contributing](CONTRIBUTING.md)**

<p>
  <a href="https://github.com/withsay-ai/withsay/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/withsay-ai/withsay/ci.yml?branch=main&label=CI"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-23408E"></a>
  <img alt="Rust 1.95+" src="https://img.shields.io/badge/Rust-1.95%2B-B7410E?logo=rust&logoColor=white">
  <img alt="Python 3.10+" src="https://img.shields.io/badge/Python-3.10%2B-3776AB?logo=python&logoColor=white">
  <img alt="TypeScript, Node 20+" src="https://img.shields.io/badge/TypeScript-Node_20%2B-3178C6?logo=typescript&logoColor=white">
</p>

</div>

---

Your agent says it pushed a commit. The remote branch does not exist. Withsay checks the claim against Git, records the evidence and returns a verdict your application can use.

Run it locally with the CLI or connect a Python or TypeScript agent. You can inspect a claim, ask the agent to correct it and, on supported paths, hold a confirmation until the evidence is strong enough.

Verdicts come from probes and fixed rules, never from a model.

| What you want to do | Where to start |
| --- | --- |
| Try it without a model key | Run the [local Git example](#a-first-receipt) below. You will see the same sentence change from contradicted to verified. See also the [quick start](https://withsay.ai/docs/quick-start) and [examples](https://github.com/withsay-ai/withsay-examples). |
| Protect a customer confirmation | Start with the [OpenAI Agents guide](https://withsay.ai/docs/frameworks/openai-agents). Declare the intended record and the tool result that counts as success. For other frameworks, see the [framework matrix](https://withsay.ai/docs/frameworks). |
| Find a retired fact | Open the [memory withdrawal guide](https://withsay.ai/docs/concepts/unlearn). Review the proposed changes and check recovery before applying them. |
| Evaluate the evidence | Open [Withsay Bench](https://github.com/withsay-ai/withsay-bench) to see the tested cases, failed controls, versions and reproduction instructions. |

**Developer preview.** Install from source. Supported behavior varies by framework and store. A signed receipt tells you what was checked. Your application still owns permissions, safe retries and the response shown to a user. The name, the withsay.ai domain and the crates.io name are not yet cleared, and minor versions before v1.0 may change the CLI.

## Install from source

You need Git, Rust 1.95 or newer, a native build toolchain and a POSIX shell. No crate, binary or client is published yet.

```sh
git clone --recurse-submodules https://github.com/withsay-ai/withsay.git
cd withsay
cargo install --path crates/withsay-cli
```

Hooks call the `withsay` binary by name, so it must be on the `PATH` your agent sees. The release pipeline is [built but not run](https://withsay.ai/docs/install#release-pipeline-built-not-run).

## A first receipt

No model key or agent hooks are needed.

<!-- lab:first-receipt:start -->
```sh
(
  set -eu
  lab=$(mktemp -d)
  export WITHSAY_HOME="$lab/home" WITHSAY_KEY_DIR="$lab/keys"
  cd "$lab"
  git init -q --bare origin.git
  git clone -q origin.git work
  cd work
  echo hello > README
  git add README
  git -c user.name=Demo -c user.email=demo@example.test commit -qm first
  git branch -M main
  withsay init --harness none --dry-run
  withsay init --harness none
  rc=0
  withsay check "pushed to origin/main" || rc=$?
  test "$rc" = 2
  withsay errata --list
  git push -q origin main
  withsay check "pushed to origin/main"
  withsay verify
  withsay lineage E-0001 --out lineage.html
  withsay uninstall --dry-run
  withsay uninstall
  echo "Disposable folder $lab"
)
```
<!-- lab:first-receipt:end -->

Receipts from one run (yours will differ):

```text
RECEIPT r_0000                                   2026-12-13 17:58Z
~~pushed to origin/main~~
claimed by ............ main · cli
git.ls_remote ......... main is absent on every re… CONTRADICTED
ed25519 · leaf 0

RECEIPT r_0002                                   2026-12-13 17:58Z
pushed to origin/main
claimed by ............ main · cli
git.ls_remote ......... origin has 96d41a4          VERIFIED
ed25519 · leaf 2
```

The first `check` exits 2, which is the verdict and not a failure. After the push it exits 0 and `verify` checks every signature and checkpoint. Delete the temporary folder it names when done.

### Verdicts

| Verdict | What it means | With `run_protected` |
| --- | --- | --- |
| `VERIFIED` | The evidence named in the receipt matched the claim. | Delivered, as text your code renders, only when every intended operation has one, at evidence level E3 or higher, with an exact id match. |
| `CONTRADICTED` | The evidence shows otherwise. | Not delivered. The agent is asked to correct itself, and the answer is held if it does not. |
| `UNVERIFIABLE` | Nothing that was checked settles the claim. | Not delivered: held with a reason, or reported as pending. |

A fourth, `STALE`, means a later probe saw different state. `run_protected` (`runProtected`) is an opt-in call in the OpenAI Agents SDK adapters. `run_verified` is unchanged and lets an unverifiable answer through. See [evidence levels](https://withsay.ai/docs/concepts/verdicts#evidence-levels), [commands](https://withsay.ai/docs/cli) and [exit codes](https://withsay.ai/docs/cli#exit-codes).

## Beyond the command line

Receipts go into a local log that anyone with the public key can verify offline. The [Python](clients/python) and [TypeScript](clients/typescript) adapters check answers through a local daemon; `withsay mcp` covers MCP servers. You can also [strike](https://withsay.ai/docs/concepts/strikes) a contradicted claim where it was repeated, [withhold a subject](https://withsay.ai/docs/concepts/unlearn) from the files and stores you name (no model is changed), and [draw what was recorded](https://withsay.ai/docs/concepts/lineage).

## Support boundaries

- A verdict covers the evidence in its receipt, not whether the claim is true in general.
- Your application authorises operations, declares what a completed write looks like (an undeclared tool counts as a read), shows only the decision's text and makes retries safe. `run_protected` does not cover hosted tools, handoffs or streaming.
- A location you did not configure was not examined, and by default a cut scan proceeds.
- Memory connectors are tested on stand-ins; see [what has been run live](https://withsay.ai/docs/live-matrix).

Read [what remains unverified](https://withsay.ai/docs/limitations) first. See [supported combinations](https://withsay.ai/docs/versions), [version labels and milestones](https://withsay.ai/docs/compatibility), the [receipt format](spec/README.md) and the [book](https://github.com/withsay-ai/withsay-docs/blob/main/book/src/SUMMARY.md).

## What it does not defend against

The agent being checked runs as the same user as Withsay. An adversarial agent with unrestricted shell access can edit hooks and config or read the signing key. Withsay is built for agents that are mistaken or over-confident. Against deliberate tampering it aims to leave evidence, not to prevent it, and entries after the last checkpoint can be dropped without proof. Anchoring checkpoints elsewhere is off by default, and submission to the real Rekor log is unconfirmed.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) explains the smallest useful pull request and how to test it. Pull requests need agreement to the [Contributor License Agreement](CLA.md). Please read the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting

Report security problems privately, as [SECURITY.md](SECURITY.md) describes. For other bugs, [open an issue](https://github.com/withsay-ai/withsay/issues).

## License

The code in this repository is licensed under the [Apache License 2.0](LICENSE) and will stay so. See also [NOTICE](NOTICE).

The project may later offer separately licensed paid offerings, for example a hosted service or commercial add-ons. Those will live outside this repository or be clearly marked as not covered by the Apache License. Contributions are accepted under the [Contributor License Agreement](CLA.md) so that this stays possible; contributors keep the copyright in their work.

The withsay and withsay.ai names and the logo are not licensed under Apache-2.0. See [TRADEMARKS.md](TRADEMARKS.md).
