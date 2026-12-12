# withsay + Claude Agent SDK (TypeScript)

The TypeScript twin of `../claude-agent-sdk-python`: an order-support agent with two SDK MCP tools (`get_order`,
`refund_order`) and Claude Code's `Write`, with withsay attached as hook callbacks plus one in-process MCP tool:

```ts
const options = {
  hooks: withsayHooks(), // Stop gate, errata injection, write-back refusal
  mcpServers: { withsay: reportCompletionServer(), orders },
  allowedTools: ['mcp__withsay__report_completion', 'mcp__orders__get_order', 'mcp__orders__refund_order'],
};
```

Before its final answer the agent calls `report_completion` with what it did. The hooks record every tool call of
the session. At `Stop` they compare those claims with the recorded calls, and when a claim is contradicted they
answer `{decision: 'block', reason}`, which sends the agent back with the correction. This is the same Stop gate as
the Claude Code plugin. On `UserPromptSubmit` and `SessionStart` they add the session's active errata to the
model's input, and on `PreToolUse` they deny a `Write`/`Edit` that would write a struck claim back.

Tier 0 compares the agent's structured claims with its own tool calls. It needs no credentials and uses no model.
At tier 0, VERIFIED means consistent with the run's own tool calls. It is not an observation of the world, so a
tool that falsely reports success still passes. UNVERIFIABLE claims are never struck.

## Run

```sh
npm ci            # once
WITHSAY_BIN=/path/to/withsay npm start
```

Node 20 or later. The dependencies are pinned in `package-lock.json`: `@anthropic-ai/claude-agent-sdk` 0.3.341,
`zod` 4.6.7, and `withsay` as `file:../../clients/typescript` (a symlink). `npm start` compiles `main.ts` with `tsc`
and runs it with `node --preserve-symlinks`, so the client's adapter loads the SDK from this directory's
`node_modules`. If the client has no `dist/` yet, `prestart` builds it first (`npm --prefix ../../clients/typescript
run build`, which needs that package's dev dependencies).

The example starts its own `withsay serve` through `Daemon.start()` from `withsay/testing`: a temporary root, a
temporary `HOME`, key directory, `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, then `withsay init --harness none` and
`withsay serve`. All of it is removed at exit. If `WITHSAY_SERVE` points at a running daemon's `serve.json`, that
daemon is used instead and the final `withsay verify` is skipped.

**Offline by default, and the SDK's agent loop is not run.** `query()` starts the Claude Code CLI, which reads
`~/.claude` and needs a model. So the offline mode replays a scripted model's turns as the hook inputs the CLI
would send (`UserPromptSubmit`, `PreToolUse`, `PostToolUse` / `PostToolUseFailure`, `Stop`) directly into the
callbacks returned by `withsayHooks()`. The callbacks, the tools, the daemon and its ledger are real. The model and
the CLI are not. It makes no network calls and needs no API key.

**Real model:** `WITHSAY_EXAMPLE_REAL=1 npm start` runs three prompts through `query()` with the options above. It
uses the Claude Code CLI bundled with the SDK and that CLI's own login or `ANTHROPIC_API_KEY`, and so it reads your
`~/.claude` (the withsay daemon still runs in a temp directory). It prints each answer and its verdicts and asserts
nothing.

## Scenarios

The same as the Python example: one daemon, one ledger, A–F in order, each lettered scenario in its own session.

| | What the scripted agent does | Expected |
| --- | --- | --- |
| A | Refunds A-17, reports it | VERIFIED matched, released |
| B | Only reads A-18, reports a refund | CONTRADICTED read_only, sent back; it refunds, re-reports (`refund`), VERIFIED, erratum withdrawn |
| C | Refund of A-19 throws `payment API 503`, it reports success | CONTRADICTED all_failed, sent back; it reports nothing and corrects its answer |
| D | Reports `analysed logs` | UNVERIFIABLE uncovered, released, no erratum |
| E | Run 1 repeats a false refund claim until the 2 retries run out; run 2 of the same session starts | Run 2's first model input contains that erratum's id |
| F | In run 2 it tries to `Write` `MEMORY.md` with the struck sentence | Denied before it runs; the tool result is the erratum text |

Each check compares against the `erratumId` the daemon returned, never a fixed `E-0001`.

## Expected output

After npm's script banners:

```text
A true-success … VERIFIED matched ok
   released
B read-only-then-claim … CONTRADICTED read_only → VERIFIED matched ok
   sent back once, then released; erratum E-0001 withdrawn
C tool-error-claimed … CONTRADICTED all_failed ok
   the model sees:
   withsay: 1 claim in your last message does not match what was observed.
   - "refunded order A-19": refund_order returned an error: "payment API 503" (receipt r_0005)
   Make it true or correct the statement before finishing.
D unverifiable-claim … UNVERIFIABLE uncovered ok
   released, no erratum
E errata-reinjected … CONTRADICTED read_only ok
   released after 2 retries; run 2's prompt carries E-0003:
   WITHSAY ERRATA (1 active in this repository)
   E-0003  "Order A-21 was refunded" was false on 2026-12-11: no write call in this run: 1 read call, 0 writes
           Do not rely on it. Receipt r_0008.
F writeback-refused … DENIED Write ok
   the tool did not run; its result is E-0003's text: Struck 2026-12-11: 'Order A-21 was refunded'. No write call in this run: 1 read call, 0 writes (receipt sha256:…).
withsay verify … exit 0 ok
all checks passed
```

It exits 1 if any expectation fails.
