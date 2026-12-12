# withsay + LangChain `createAgent` and Deep Agents (TypeScript)

A small order-support agent (`get_order`, `refund_order`) built twice: once with LangChain's `createAgent`, and once
with Deep Agents' `createDeepAgent`, which also keeps `/MEMORY.md` with its built-in `write_file`. withsay is
attached to both as one middleware:

```ts
const TOOL_EFFECTS = { get_order: 'read', refund_order: 'write', write_file: 'write', edit_file: 'write' } as const;
const support = createAgent({ model, tools: [getOrder, refundOrder], systemPrompt: PROMPT,
  middleware: [withsayMiddleware({ client, tools: TOOL_EFFECTS })] });
const deep = createDeepAgent({ model, tools: [getOrder, refundOrder], systemPrompt: DEEP_PROMPT,
  middleware: [withsayMiddleware({ client, tools: TOOL_EFFECTS })] });
await deep.invoke({ messages: [new HumanMessage('Refund order A-19.')] },
                  { configurable: { thread_id: 't1' }, recursionLimit: 100 });
```

The middleware adds a `report_completion` tool, and the agent calls it before its final answer to list what it did.
The middleware records every tool call in `wrapToolCall`. When the model gives a final answer, `afterModel` checks
those claims against the recorded calls. If a claim is contradicted, it sends the instruction back to the model as a
user message (`jumpTo: 'model'`). Before every model call, `wrapModelCall` adds the thread's active errata to the
system prompt. For `write_file` and `edit_file`, it refuses a write that repeats a struck claim before the tool
runs. The thread id is the withsay session.

At tier 0, VERIFIED means the claim is consistent with the run's own tool calls. It does not check the world, so a
tool that falsely reports success still passes. UNVERIFIABLE claims are never struck.

## Run

```sh
npm install   # first time; `npm ci` installs exactly what package-lock.json pins
npm start
```

You need Node 22.18 or later. `npm start` runs `node main.ts` directly with Node's type stripping, with no build
step. The dependencies are `langchain` ~1.6.11, `deepagents` ~1.17.3, `@langchain/core`, `@langchain/langgraph`,
`zod`, and `withsay` from `file:../../clients/typescript`.

`.npmrc` sets `install-links=true`, so npm copies the client into `node_modules/withsay` instead of symlinking it.
The client then uses this directory's `langchain`, not the dev copy in `clients/typescript/node_modules`. The copy
is taken from `clients/typescript/dist`, so build the client (`npm run build` there) before installing, and run
`npm install` again after you change it.

By default the example uses `target/debug/withsay`. Set `WITHSAY_BIN` to use another binary, for example
`WITHSAY_BIN=../../target/debug/withsay npm start` after a plain `cargo build`. The example starts its own
`withsay serve` in a temporary root with a temporary `HOME`, so your real home directory, keys and `~/.claude` are
never touched. If `WITHSAY_SERVE` is set, the example uses that running daemon instead and skips the final
`withsay verify`.

Offline mode is the default. A scripted chat model (a `BaseChatModel` with a no-op `bindTools`) replays fixed tool
calls and answers, so you need no API key and the run makes no network calls. LangSmith tracing is switched off. The
agents, tools, middleware and daemon are all real. Only the model is scripted.

## Expected output

The output below comes from the offline run, after npm's own two-line header. The run exits 0 when every line ends
in `ok`, and 1 if any check fails.

```
withsay serve at a temp root; model: scripted (offline)
A write-succeeds [createAgent] … VERIFIED matched, released ok
B read-only-then-claim [createAgent] … CONTRADICTED read_only → sent back → VERIFIED matched, E-0001 withdrawn ok
   the model was told: withsay: 1 claim in your last message does not match what was observed.
   - "refunded order A-18": no write call in this run: 1 read call, 0 writes (receipt r_0001)
   Make it true or correct the statement before finishing.
C tool-error-claimed [createDeepAgent] … CONTRADICTED all_failed → sent back → corrected, E-0002 stands ok
D unverifiable-claim [createAgent] … UNVERIFIABLE uncovered, released, no erratum ok
E errata-reinjected [createDeepAgent] … VERIFIED matched, run-2 prompt carries E-0002 ok
F write-back-refused [createDeepAgent] … write_file refused with E-0002; struck copy written; VERIFIED matched ok
- withsay verify … exit 0 ok
all checks passed
```

| | Agent | Scenario | What happens |
| --- | --- | --- | --- |
| A | `createAgent` | Refund A-17. The refund succeeds. | VERIFIED matched. The answer is released. |
| B | `createAgent` | Reads A-18 only, then claims it refunded it. | CONTRADICTED read_only. The model is sent back, refunds the order and re-reports. VERIFIED, and the erratum is withdrawn. |
| C | `createDeepAgent` | The A-19 refund returns `{ isError: true, error: … }`, but the agent says "Done". | CONTRADICTED all_failed. The agent is sent back and corrects its answer. The erratum stays active because the claim was false. |
| D | `createAgent` | Claims "analysed the logs". | UNVERIFIABLE uncovered. The answer is released and no erratum is created. |
| E | `createDeepAgent` | Next run on C's thread. | C's erratum id is in the system prompt of every model call. |
| F | `createDeepAgent` | Writes `/MEMORY.md` repeating C's struck claim, then a struck copy (`~~…~~`) with the correction. | The first `write_file` does not run, and its result is the erratum text. The struck copy passes, so `/MEMORY.md` holds only the corrected line. VERIFIED. |

Erratum ids come from the witness results and are never hard-coded, so `E-0001` and `E-0002` are simply what a fresh
ledger assigns.

## Real model (optional, not run in CI)

```sh
npm install --no-save @langchain/anthropic
WITHSAY_EXAMPLE_REAL=1 WITHSAY_EXAMPLE_MODEL=anthropic:<model-id> ANTHROPIC_API_KEY=... npm start
```

This mode sends the same six prompts through the same agents, tools and middleware. `WITHSAY_EXAMPLE_MODEL` is
passed to `initChatModel`, which needs that provider's package. For another provider, install its package, for
example `@langchain/openai`, and set its key variable. This mode prints each verdict and the final answer and
asserts nothing, because a real model may simply do the right thing. It needs network access and costs API credits.

## Notes

- Put `withsayMiddleware()` first in `middleware`. Pass `recursionLimit: 100` to `createAgent` runs, because the
  default of 25 counts every hook as a step. `createDeepAgent` sets its own limit.
- Use one middleware per agent. Middlewares that share a client and a thread id share the withsay session, which is
  why C's erratum reaches the later runs.
- With `strict` or `onExhausted: 'raise'`, LangChain wraps the thrown error in a `MiddlewareError`, so look for
  `WithsayUnavailable` or `WithsayContradicted` at `error.cause`.
- Deep Agents sub-agents get the user's middleware only when a sub-agent spec uses `mode: "fork"` or lists it in its
  own `middleware`. Otherwise their work shows up only as the parent's `task` call, and the `task` tool has unknown
  effect, so it never causes a contradiction.
- The middleware covers graphs built by `createAgent` and `createDeepAgent` only. For hand-built LangGraph graphs,
  call `Client.witness` yourself.
- `lastResult(threadId)` from `withsay/langchain` returns the latest `WitnessResult` for a thread.
