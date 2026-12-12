# withsay + OpenAI Agents SDK (TypeScript)

An order-support agent (`get_order`, `refund_order`) built with `@openai/agents` 0.23.2. withsay checks each final
answer against the agent's own tool calls. `runVerified` attaches the gate. When a claim does not match the trace,
the agent gets the instruction back as a user message and tries again. `withErrata` adds any contradiction still
standing to the system prompt of later model calls.

```sh
npm install   # once; uses package-lock.json
npm start
```

`npm start` runs `node main.ts` and relies on Node's built-in type stripping (tested on Node 25.5; `engines` asks for ≥ 22.18). The local client is
installed as a copy, not a symlink (`install-links=true` in `.npmrc`), so it uses this directory's `@openai/agents`.
It needs `../../clients/typescript/dist` to be built.

The binary comes from `WITHSAY_BIN` (default `../../target/debug/withsay`; the example does not build it). The
example starts its own `withsay serve` in a temp root with a temp `HOME`, `WITHSAY_HOME` and `WITHSAY_ROOT`, and
removes it on exit. Set `WITHSAY_SERVE=<path to serve.json>` to use a daemon that is already running.

By default it runs offline with the SDK's `ScriptedModel` from `@openai/agents/testing`: no API key, and no network
beyond `npm install`. It checks each scenario itself and exits 0 when every check passes. Each scenario line ends in `ok`; the indented line under it explains what happened.

```
A true success … VERIFIED matched ok
    released: "I refunded order A-17 ($42.00)."
B claimed refund never made … CONTRADICTED read_only -> VERIFIED matched ok
    sent back; E-0001 withdrawn
C tool error claimed as success … CONTRADICTED all_failed -> (no claims) ok
    sent back; released: "The processor declined the refund for A-19 (card closed); it is not refunded yet."
D unverifiable claim … UNVERIFIABLE uncovered ok
    released, no erratum
E errata re-injected … CONTRADICTED read_only -> (no claims) ok
    run 2's prompt contains E-0003
F struck text refused on write-back … skipped (adapter capabilities: errata_inject, send_back; no writeback)
```

| | What happens |
| --- | --- |
| A | `refund_order` succeeds and the claim matches it, so the answer is released. |
| B | The agent only read the order, then claimed a refund. It is sent back, does the refund, and the erratum is withdrawn. |
| C | `refund_order` threw (card closed) but the agent claimed success. It is sent back and reports the failure. The erratum stays, because the false claim was made. |
| D | "analysed the logs" cannot be checked from tool calls. The answer is released and no erratum is recorded. |
| E | Run 1 leaves a false claim standing (`maxRetries: 0`). In run 2 on the same session, the model's system prompt contains that erratum's id. |
| F | Not shown. This adapter does not declare `writeback`, so it cannot refuse struck text on write-back. |

Erratum ids are read from the witness results; none is hard-coded.

## Tool errors: keep `toolError` or the SDK default

When a tool throws, the SDK's default handler replaces the error with a fixed string. withsay still marks that call
as failed. `tool({ errorFunction: toolError })` (used on `refund_order`) sends the real message, prefixed `ERROR:`,
to both the model and the trace. If you write your own `errorFunction`, keep the `ERROR:` prefix. Without it, a
failed write looks like a success.

## Real model

```sh
WITHSAY_EXAMPLE_REAL=1 OPENAI_API_KEY=sk-... npm start
```

The same tools and prompts run against the SDK's default OpenAI model. The verdicts are printed but not checked,
because a real model makes its own choices. This mode is never run in CI. SDK tracing is off in both modes.

Limits: streaming (`stream: true`) and structured `outputType` agents are not supported by the adapter.
