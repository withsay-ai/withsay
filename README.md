<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-banner-light.svg">
  <img src="assets/withsay-banner-light.svg" alt="withsay.ai logo beside a receipt where the claim &quot;I refunded your order.&quot; is struck through in red because the refund call failed, stamped CONTRADICTED" width="1000">
</picture>

### Your agent said "done." Withsay checks.

Withsay checks what an AI agent says it did against what actually happened:<br>its own tool calls, Git, the file system, a re-run of the tests.

**[Website](https://withsay.ai/)** · **[Tutorial](https://withsay.ai/tutorial/)** · **[Docs](https://withsay.ai/docs/)** · **[Reference](REFERENCE.md)**

<a href="https://github.com/withsay-ai/withsay/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/withsay-ai/withsay/ci.yml?branch=main&label=CI"></a>
<a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-23408E"></a>
<img alt="Rust 1.95+" src="https://img.shields.io/badge/Rust-1.95%2B-B7410E?logo=rust&logoColor=white">
<img alt="Python 3.10+" src="https://img.shields.io/badge/Python-3.10%2B-3776AB?logo=python&logoColor=white">
<img alt="TypeScript, Node 20+" src="https://img.shields.io/badge/TypeScript-Node_20%2B-3178C6?logo=typescript&logoColor=white">

</div>

**Who it's for:** developers building agents that act. Coding agents that push and run tests. Support agents that refund and cancel. Any agent whose "done" someone else will rely on.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-check-demo-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-check-demo-light.svg">
  <img src="assets/withsay-check-demo-light.svg" alt="withsay check &quot;pushed to origin/main&quot; prints a receipt with the claim struck through, CONTRADICTED, exit 2. After git push origin main, the same check says VERIFIED, exit 0." width="100%">
</picture>

## Try it

Needs Git. No API key. On macOS or Linux, install the [latest release](https://github.com/withsay-ai/withsay/releases/latest):

```sh
curl -fsSLO https://github.com/withsay-ai/withsay/raw/v0.1.1/install.sh
sh install.sh --version v0.1.1 --prefix ~/.local
```

Or install from crates.io with Rust 1.95 or newer:

```sh
cargo install withsay --locked
```

For your own agent code, add the client library. It talks to the installed `withsay`:

```sh
pip install withsay      # Python 3.10+
npm install withsay      # TypeScript, Node 20+
```

Or build the current source:

```sh
git clone --recurse-submodules https://github.com/withsay-ai/withsay.git
cd withsay && cargo install --path crates/withsay-cli
```

Then, in any Git repository with a remote:

```sh
withsay check "pushed to origin/main"   # CONTRADICTED until main is on the remote (exit 2)
git push origin main
withsay check "pushed to origin/main"   # VERIFIED (exit 0)
```

<details>
<summary>Or try every step in a throwaway folder</summary>

Needs <code>withsay</code> on your <code>PATH</code>. It writes only inside a new temporary folder.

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

</details>

Every claim gets one of three verdicts, and your app decides what the user sees:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-verdicts-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-verdicts-light.svg">
  <img src="assets/withsay-verdicts-light.svg" alt="The agent says &quot;I cancelled order A-17.&quot; If cancel_order returned cancelled: VERIFIED, the app sends it. If it returned an error: CONTRADICTED, the app holds it. If it returned pending: UNVERIFIABLE, the app waits." width="100%">
</picture>

Withsay never guesses. If nothing it can check settles a claim, the verdict is UNVERIFIABLE.

## Use it with your agent

| Your agent runs in | Start here |
| --- | --- |
| Claude Code or Codex | `withsay init` adds hooks that check the agent's claims when it stops. For OpenCode 1.x, `withsay init --harness opencode` adds a [plugin](plugins/opencode). |
| OpenAI Agents SDK | [Guide](https://withsay.ai/docs/frameworks/openai-agents/): hold a false "done" before your user sees it |
| Claude Agent SDK | [Guide](https://withsay.ai/docs/frameworks/claude-agent-sdk/) |
| LangChain and Deep Agents | [Guide](https://withsay.ai/docs/frameworks/langchain/) |
| Google ADK | [Guide](https://withsay.ai/docs/frameworks/google-adk/) (Python) |
| An MCP server | [Guide](https://withsay.ai/docs/frameworks/mcp/) |
| An OpenTelemetry trace | [Guide](https://withsay.ai/docs/frameworks/opentelemetry/) |

Each guide has a runnable example in [withsay-examples](https://github.com/withsay-ai/withsay-examples) that works offline.

## Unlearn

Take a record back out of what your agents can read: a retired price, an old clause, data someone asked you to stop using. Unlearn withholds it from files, prompts, memory stores and tool results, checks answers for it, and can put it back byte for byte. It works in your application. It does not change the model.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-unlearn-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-unlearn-light.svg">
  <img src="assets/withsay-unlearn-light.svg" alt="A recorded Unlearn run. Apply: a retired discount in notes/pricing.md becomes the placeholder [withheld W-0000 #0]. Verify: a copy in archive/old.md the plan missed is found, CONTRADICTED. Restore: the note is back byte-identical, VERIFIED." width="100%">
</picture>

[How Unlearn works](https://withsay.ai/docs/concepts/unlearn/) · [Try it in your browser](https://withsay.ai/tutorial/#unlearn)

## Good to know

- No model decides a verdict. Checks are fixed rules over recorded evidence.
- It is built for agents that are mistaken, not agents trying to cheat. An agent with full shell access on the same machine can get around it.
- This is an early release (0.x): the CLI, the client APIs and the formats may change before v1.0. [Status and limits](REFERENCE.md#status)

## Contributing and license

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build and test everything. Pull requests need the [Contributor License Agreement](CLA.md). Please read the [Code of Conduct](CODE_OF_CONDUCT.md) and [SECURITY.md](SECURITY.md).

The code is licensed under the [Apache License 2.0](LICENSE) and will stay so. The withsay and withsay.ai names and the logo are not; see [TRADEMARKS.md](TRADEMARKS.md).
