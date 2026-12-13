<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-banner-light.svg">
  <img src="assets/withsay-banner-light.svg" alt="withsay.ai logo beside a receipt where the claim &quot;I refunded your order.&quot; is struck through in red because the refund call failed, stamped CONTRADICTED" width="1000">
</picture>

### Your agent said "done." Withsay checks.

Withsay checks what an AI agent says it did against what actually happened:<br>its own tool calls, Git, the file system, a re-run of the tests.

**[Website](https://withsay.ai/)** · **[Docs](https://withsay.ai/docs/)** · **[Reference](REFERENCE.md)**

<a href="https://github.com/withsay-ai/withsay/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/withsay-ai/withsay/ci.yml?branch=main&label=CI"></a>
<a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-23408E"></a>

</div>

**Who it's for:** developers building agents that act. Coding agents that push and run tests. Support agents that refund and cancel. Any agent whose "done" someone else will rely on.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/withsay-check-demo-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/withsay-check-demo-light.svg">
  <img src="assets/withsay-check-demo-light.svg" alt="withsay check &quot;pushed to origin/main&quot; prints a receipt with the claim struck through, CONTRADICTED, exit 2. After git push origin main, the same check says VERIFIED, exit 0." width="100%">
</picture>

## Try it

Needs Git and Rust 1.95 or newer. No API key.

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

Every result is one of three:

- **VERIFIED**: the evidence matches the claim.
- **CONTRADICTED**: the evidence shows otherwise.
- **UNVERIFIABLE**: nothing it could check settles it. Withsay never guesses.

## Use it with your agent

| Your agent runs in | Start here |
| --- | --- |
| Claude Code or Codex | `withsay init` adds hooks that check the agent's claims when it stops. OpenCode has a [plugin](plugins/opencode). |
| OpenAI Agents SDK | [Guide](https://withsay.ai/docs/frameworks/openai-agents/): hold a false "done" before your user sees it |
| Claude Agent SDK | [Guide](https://withsay.ai/docs/frameworks/claude-agent-sdk/) |
| LangChain and Deep Agents | [Guide](https://withsay.ai/docs/frameworks/langchain/) |
| Google ADK | [Guide](https://withsay.ai/docs/frameworks/google-adk/) (Python) |
| An MCP server | [Guide](https://withsay.ai/docs/frameworks/mcp/) |
| An OpenTelemetry trace | [Guide](https://withsay.ai/docs/frameworks/opentelemetry/) |

Each guide has a runnable example in [withsay-examples](https://github.com/withsay-ai/withsay-examples) that works offline.

## Unlearn

Take a record back out of what your agents can read: a retired price, an old clause, data someone asked you to stop using. Unlearn withholds it from files, prompts, memory stores and tool results, checks answers for it, and can put it back byte for byte. It works in your application. It does not change the model. [How Unlearn works](https://withsay.ai/docs/concepts/unlearn/)

## Good to know

- No model decides a verdict. Checks are fixed rules over recorded evidence.
- It is built for agents that are mistaken, not agents trying to cheat. An agent with full shell access on the same machine can get around it.
- This is pre-release software. You build it from source, and the CLI may change before v1.0. [Status and limits](REFERENCE.md#status)

## Contributing and license

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to build and test everything. Pull requests need the [Contributor License Agreement](CLA.md). Please read the [Code of Conduct](CODE_OF_CONDUCT.md) and [SECURITY.md](SECURITY.md).

The code is licensed under the [Apache License 2.0](LICENSE) and will stay so. The withsay and withsay.ai names and the logo are not; see [TRADEMARKS.md](TRADEMARKS.md).
