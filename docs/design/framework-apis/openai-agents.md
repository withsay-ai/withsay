# OpenAI Agents SDK: verified API notes for the withsay adapter

Checked on 2026-12-10 against the installed source and offline runs. No API key was used, and the only network traffic was the package install. Each fact is marked as follows:

- **VERIFIED**: confirmed in the source (path given) and, where it says "ran", by a script under `target/`.
- **DIFFERS-FROM-REPORT**: contradicts or corrects `docs/source/expansion-report.md` (§ Framework survey, line 19, and the "OpenAI Agents SDK guardrail plus hooks" example near line 256).
- **NEW**: not in the report, but it matters for the adapter.

## Versions

| Package | Installed | Notes |
|---|---|---|
| `openai-agents` (PyPI) | **0.27.0** | Requires Python >= 3.10, `openai>=3.0.0,<4`. Tested on CPython 3.14.3. Env: `target/py-oai` |
| `@openai/agents` (npm) | **0.23.2** | Pins `@openai/agents-core`, `-openai` and `-realtime` to exactly 0.23.2. Needs `openai ^7.71.0`, peer `zod ^4.0.0` (installed 4.6.7). Tested on Node 25.5.0. Dir: `target/js-oai` |

Python source paths below are relative to `target/py-oai/lib/python3.14/site-packages/agents/`. JS source paths are relative to `target/js-oai/node_modules/@openai/agents-core/dist/`.

Probe scripts that were run (all offline):
- `target/oai-probe/probe.py`, `target/oai-probe/skeleton.py`: run with `target/py-oai/bin/python <file>`
- `target/js-oai/probe.mjs`, `target/js-oai/skeleton.mjs`: run with `node <file>` from `target/js-oai`

## Python (`openai-agents` 0.27.0)

### Output guardrails
- **VERIFIED** (`guardrail.py`): `@output_guardrail` works bare (`@output_guardrail`) or with an argument (`@output_guardrail(name=...)`). The function may be sync or async: `(ctx: RunContextWrapper[TContext], agent: Agent, output: Any) -> GuardrailFunctionOutput`. Your own context object is at `ctx.context`. `output` is the final output: a `str` for text agents, or the `output_type` object. Ran: `type(output) == str`.
- **VERIFIED**: `GuardrailFunctionOutput(output_info: Any, tripwire_triggered: bool)` is a dataclass, and positional arguments work.
- **VERIFIED**: guardrails attach through `Agent(output_guardrails=[...])` and/or `RunConfig(output_guardrails=[...])`. Both lists run in parallel (`run_internal/guardrails.py: run_output_guardrails`, which uses `asyncio.as_completed`). On the first tripwire, sibling guardrails are cancelled. Ran: an agent-level guard and a run-level guard both ran.
- **VERIFIED, ran**: output guardrails run **only on the agent that produces the final output**. With A handing off to B, only B's guardrail ran (`run.py:1381`, `current_agent.output_guardrails + run_config.output_guardrails`).
- **NEW** (`run_internal/agent_runner_helpers.py: validate_output_guardrails_with_server_managed_conversation`): output guardrails combined with `conversation_id`, `previous_response_id` or `auto_previous_response_id` raise **`UserError`** on Responses models, because a rejected answer cannot be removed from server-side history. The adapter must use a local `Session`, not server-managed conversations.
- **NEW** (`run_config.py: output_guardrail_blocked_message`): when a tool's result *is* the final output (`tool_use_behavior` other than `run_llm_again`) and a guardrail rejects it, the SDK keeps a data-free placeholder, `"Output withheld by an output guardrail."`, which can be customised. This path was not exercised.

### `OutputGuardrailTripwireTriggered` (`exceptions.py:448`)
- **VERIFIED, ran**: `e.guardrail_result: OutputGuardrailResult` has the fields `.guardrail` (call `.get_name()` for the name), `.agent`, `.agent_output` (the rejected text) and `.output` (the `GuardrailFunctionOutput`, so `output_info` is at `e.guardrail_result.output.output_info`).
- **VERIFIED, ran**: `e.run_data: RunErrorDetails` is filled in. It has `new_items` (including the rejected `MessageOutputItem`), `last_agent`, `output_guardrail_results`, `raw_responses` and `context_wrapper`.
- **VERIFIED, ran**: `str(e)` is `"Guardrail OutputGuardrail triggered tripwire"`. It names the class, not your guardrail.

### Tool guardrails (`tool_guardrails.py`)
- **VERIFIED, ran**: the decorators are `@tool_input_guardrail` and `@tool_output_guardrail`, attached with `@function_tool(tool_input_guardrails=[...], tool_output_guardrails=[...])`. Each guardrail receives one `data` argument. `ToolOutputGuardrailData` has `.context` (a `ToolContext`, with `.tool_name`, `.tool_call_id` and `.tool_arguments`), `.agent` and `.output`.
- **VERIFIED, ran**: a guardrail returns one of three behaviours: `ToolGuardrailFunctionOutput.allow(...)`, `.reject_content(message, output_info)` (replaces the tool result that the model, the hooks and `new_items` see) or `.raise_exception(...)` (raises `ToolOutputGuardrailTripwireTriggered`, with `.guardrail` and `.output`). Results are in `RunResult.tool_output_guardrail_results`.
- **Adapter consequence**: after `reject_content`, the trace shows only the replacement text, not the original output.

### Hooks (`lifecycle.py`)
- **VERIFIED**: `RunHooks = RunHooksBase[TContext, Agent]`, passed as `Runner.run(..., hooks=)`. It has these async methods:
  - `on_llm_start(ctx, agent, system_prompt, input_items)`
  - `on_llm_end(ctx, agent, response)`
  - `on_agent_start(ctx, agent)`
  - `on_agent_end(ctx, agent, output)`
  - `on_handoff(ctx, from_agent, to_agent)`
  - `on_tool_start(ctx, agent, tool)`
  - `on_tool_end(ctx, agent, tool, result)`
- **VERIFIED**: `AgentHooks = AgentHooksBase[TContext, Agent]`, passed as `Agent(hooks=)`. Its methods are `on_start`, `on_end(ctx, agent, output)`, `on_handoff(ctx, agent, source)`, `on_tool_start`, `on_tool_end`, `on_llm_start` and `on_llm_end`.
- **VERIFIED, ran**: for function tools, `ctx` in `on_tool_start` and `on_tool_end` is a **`ToolContext`** with `tool_call_id`, `tool_name` and `tool_arguments` (the JSON string). This is how a hook-based trace gets the arguments; the report's example has no arguments.
- **VERIFIED, ran**: tools run in parallel, and `on_tool_end` fires in **completion order** (refund ended before lookup), not call order. Correlate by `tool_call_id`.
- **NEW, ran**: `on_agent_end` and `AgentHooks.on_end` fire **before** the output guardrails (`run_internal/turn_resolution.py:367`). They also fire for an answer that is later rejected. Do not treat `on_agent_end` as "accepted".

### Collecting a tool trace: `new_items` or hooks
- **VERIFIED, ran**: `RunResult.new_items` (and `e.run_data.new_items` on a tripwire) holds `ToolCallItem` entries, where `raw_item` is a `ResponseFunctionToolCall` with `.name`, `.call_id` and `.arguments` (a JSON string). It also holds `ToolCallOutputItem` entries, with `.output` (the Python value) and `raw_item["call_id"]`. Pair them by `call_id`. These appear in model order, so the order is deterministic.
- **Verdict**: both sources gave identical data in every probe. Use them as follows:
  - Python output guardrails do **not** receive the run items (only `ctx`, `agent`, `output`). To have the trace inside the guardrail you need **hooks** (`on_tool_end` with `ToolContext`), stored in `ctx.context`. `new_items` is only available after the run, or from `e.run_data` once a guardrail has tripped.
  - On a retry run, `new_items` contains **only that run's items**. The earlier tool calls live in the session, not in `new_items`. Keep an accumulated trace across attempts, either in `ctx.context` or by reading `session.get_items()`.
- **NEW, ran (important)**: a raising tool does **not** surface its exception. `default_tool_error_function` (`tool.py:2020`) returns the fixed string `"An error occurred while running the tool."`, and that same string reaches `on_tool_end`, `ToolCallOutputItem.output` and the model. To record real errors, set `@function_tool(failure_error_function=...)` (ran in the skeleton), or check for that sentinel string.

### Fake model, offline
- **VERIFIED, ran**: the SDK ships **`agents.testing.ScriptedModel`** (`testing/model.py`). Its arguments are steps; each step is a list of output items built with `assistant_message(text)` or `function_call(name, args_dict, call_id=...)`. Pass it as `Agent(model=ScriptedModel([...]))`. `model.calls[i]` records `system_instructions`, `input`, `tools` and so on. No hand-written `Model` subclass is needed.
- **VERIFIED** (`models/interface.py`): writing your own model means subclassing `Model` with `async get_response(system_instructions, input, model_settings, tools, output_schema, handoffs, tracing, *, previous_response_id, conversation_id, prompt) -> ModelResponse` and `stream_response(...)`. A `ModelProvider` has `get_model(model_name) -> Model`, used through `RunConfig(model_provider=...)`.
- Use `RunConfig(tracing_disabled=True)` to stop the tracing exporter from trying to reach OpenAI.

### Session after a tripwire
- **VERIFIED, ran** (`SQLiteSession`): after `OutputGuardrailTripwireTriggered`, the session holds the user message, both `function_call` items and both `function_call_output` items. **The rejected assistant message is not saved.** On the retry with the same session, the model's input was `[user, call, call, output, output, new user msg]`.

### Dynamic instructions (errata injection)
- **VERIFIED, ran** (`agent.py:336`): `instructions: str | Callable[[RunContextWrapper[TContext], Agent[TContext]], MaybeAwaitable[str]]`. The callable is called **on every model call**: it was called 3 times across 2 runs. An errata entry appended to `ctx.context` after the tripwire appeared in the next `system_instructions`.

## JavaScript (`@openai/agents` 0.23.2)

### Output guardrails
- **VERIFIED** (`guardrail.d.ts:107-183`): `Agent({ outputGuardrails: OutputGuardrail[] })`, where `OutputGuardrail = { name, execute(args) => Promise<{ tripwireTriggered, outputInfo }> }`. `args` is `{ agent, agentOutput, context: RunContext, details?: { modelResponse?, output?: AgentOutputItem[] } }`, and your context object is at `args.context.context`. Run-level guardrails go in `new Runner({ outputGuardrails })`.
- **DIFFERS / NEW, ran**: do **not** pass `defineOutputGuardrail(...)` results into `Agent.outputGuardrails`. The runner wraps every entry with `defineOutputGuardrail` itself (`runner/guardrails.mjs:201`). A pre-wrapped object has no `execute`, so the run fails with `GuardrailExecutionError: ... execute is not a function`. Pass plain `{ name, execute }`. TypeScript typings would catch this; plain JS does not. `Runner({ outputGuardrails })` is also wrapped (`run.mjs:151`), so plain objects are correct there too.
- **NEW, ran**: `details.output` contains **the current run's generated items**: `function_call`, `function_call_result` and `message`, with `callId`, `name`, `arguments` and `output`. So the JS guardrail gets the tool trace directly, with no hooks needed. On a retry run it contains only that run's items.
- **VERIFIED, ran**: only the final agent's guardrail runs after a handoff (A to B: only `gB` ran).

### `OutputGuardrailTripwireTriggered` (`errors.d.ts:141`)
- **VERIFIED, ran**: it extends `AgentsError`. `e.result` is `{ guardrail: { type: 'output', name }, agent, agentOutput, output: { tripwireTriggered, outputInfo } }`, and `e.state` is the `RunState`. `e.message` is `Output guardrail triggered: <JSON of outputInfo>`. The trace is not exposed publicly on `e.state`; use `details.output` inside the guardrail instead.

### Tool guardrails (`toolGuardrail.d.ts`)
- **VERIFIED, ran**: `defineToolOutputGuardrail({ name, run: async ({ context, agent, toolCall, output }) => ... })` and `defineToolInputGuardrail`, attached with `tool({ ..., inputGuardrails, outputGuardrails })`. Unlike agent guardrails, these **should** be wrapped with `define*`. Their outputs come from `ToolGuardrailFunctionOutputFactory`: `.allow()`, `.rejectContent(msg, info)` or `.throwException(info)` (the last raises `ToolOutputGuardrailTripwireTriggered`, with `.result`). Ran: `rejectContent` replaced the output seen by hooks and `newItems`, and was recorded in `result.toolOutputGuardrailResults`.

### Hooks: event emitters, not classes (`lifecycle.d.ts`)
- **VERIFIED, ran**: `Runner` extends `RunHooks` (an event emitter). Use `runner.on(event, fn)` with these events:
  - `agent_start(ctx, agent, turnInput?)`
  - `agent_end(ctx, agent, output)`
  - `agent_handoff(ctx, from, to)`
  - `agent_tool_start(ctx, agent, tool, { toolCall })`
  - `agent_tool_end(ctx, agent, tool, result: string, { toolCall })`

  `Agent` emits the same events without the `agent` argument, for example `agent.on('agent_end', (ctx, output) => ...)`. The module-level `run()` uses a hidden default runner, so to attach hooks you need `new Runner().run(...)`.
- **NEW, ran (differs from Python)**: JS fires `agent_end` **after** the output guardrails pass (`run.mjs:783`), and **not at all** when a tripwire fires.
- **VERIFIED, ran**: tool errors are hidden here too. The result string is `"An error occurred while running the tool."` unless you set `tool({ errorFunction: (ctx, err) => string })` (ran in the skeleton).

### Trace from `result.newItems`
- **VERIFIED, ran**: `RunToolCallItem.rawItem` has `{ type: 'function_call', name, callId, arguments }`, and `RunToolCallOutputItem` has `.output` (the tool's value) with `.rawItem.callId`. Pair them by `callId`.

### Fake model, session, instructions
- **VERIFIED, ran**: `import { ScriptedModel, assistantMessage, functionCall } from '@openai/agents/testing'`. Build it with `new ScriptedModel([[functionCall(name, args, { callId })], [assistantMessage(text)]])`; recorded calls are in `model.calls[i].request.systemInstructions` and `.input`. For a custom model, implement `Model.getResponse(request)` and `getStreamedResponse`, and `ModelProvider.getModel(name)` (`model.d.ts:533,561`). Call `setTracingDisabled(true)` to stay offline.
- **VERIFIED, ran** (`MemorySession`): the behaviour matches Python. After a tripwire the session keeps the user message, the `function_call` items and the `function_call_result` items, and drops the rejected assistant message.
- **VERIFIED, ran** (`agent.d.ts:189`): `instructions: string | ((runContext: RunContext<T>, agent) => string | Promise<string>)`. It is called on every model call; errata appended to `runContext.context` showed up on the retry.

## Comparison with the report's example (line ~256)

| Report claim or code | Status |
|---|---|
| Output guardrails run only on the final agent | VERIFIED, Py and JS |
| Tripwire raises `OutputGuardrailTripwireTriggered`; the caller re-runs | VERIFIED. Python carries `.guardrail_result` and `.run_data`; JS carries `.result` and `.state` |
| Tool output guardrails can replace a tool's output or trip | VERIFIED: `reject_content`/`rejectContent` and `raise_exception`/`throwException` |
| Handoffs skip the destination agent's input guardrails by default | Not exercised. A `RunConfig.run_handoff_input_guardrails: bool = False` flag exists (`run_config.py:584`), which is consistent with the claim |
| `RunHooks`/`AgentHooks` provide `on_agent_end` | VERIFIED for Python. **DIFFERS** in JS: event emitters (`runner.on('agent_end')`), and the event fires only after the guardrails pass. In Python it fires *before* the guardrails, even for a rejected answer |
| Session keeps tool calls and drops the rejected final answer | **VERIFIED**, ran in both languages |
| Code: `on_tool_end(self, ctx, agent, tool, result)` trace with `{tool, result}` | Signature VERIFIED. **Incomplete**: it misses the arguments and `call_id` (use `ctx.tool_arguments` and `ctx.tool_call_id`), and tool errors arrive as a generic string unless `failure_error_function` is set |
| Code: `@output_guardrail async def g(ctx, agent, output)` returning `GuardrailFunctionOutput(output_info=, tripwire_triggered=)` | VERIFIED |
| Code: `instructions=lambda ctx, a: ... ctx.context[...]` | VERIFIED. It is called on every model call |
| Code: retry passes `msg = ctx["withsay"].instruction` with the same `session` | Works (ran). Caveat: the retry run's `new_items` / `ctx` trace does not include the earlier tool calls unless you accumulate them; the session does include them |
| Code: `Runner.run(..., session=session)` | Works with a local `Session`. **NEW**: `UserError` if combined with `conversation_id` or `previous_response_id` |

## Minimal skeleton, Python (ran: `target/oai-probe/skeleton.py`)

```python
import json
from agents import (Agent, Runner, RunHooks, RunConfig, SQLiteSession, function_tool,
                    output_guardrail, GuardrailFunctionOutput, OutputGuardrailTripwireTriggered)

def tool_error(ctx, err: Exception) -> str:          # SDK default hides the exception text
    return f"ERROR: {err}"

@function_tool(failure_error_function=tool_error)
def refund(order_id: str) -> str:
    """Refund an order."""
    ...

class TraceHooks(RunHooks):
    async def on_tool_end(self, ctx, agent, tool, result):   # ctx is a ToolContext here
        ctx.context["trace"].append({"call_id": ctx.tool_call_id, "tool": tool.name,
                                     "args": json.loads(ctx.tool_arguments or "{}"),
                                     "result": str(result), "error": str(result).startswith("ERROR:")})

@output_guardrail
async def withsay_guard(ctx, agent, output):
    res = witness(str(output), ctx.context["trace"])        # withsay client call
    ctx.context["withsay"] = res
    return GuardrailFunctionOutput(output_info=res, tripwire_triggered=res["contradicted"])

agent = Agent(name="ops", tools=[refund], output_guardrails=[withsay_guard],
              instructions=lambda ctx, a: BASE + "\n".join(ctx.context["errata"]))

async def run_verified(msg, ctx, session, tries=2):        # ctx = {"trace": [], "errata": []}
    for _ in range(tries + 1):
        try:
            return await Runner.run(agent, msg, context=ctx, session=session, hooks=TraceHooks(),
                                    run_config=RunConfig(tracing_disabled=True))
        except OutputGuardrailTripwireTriggered as e:
            info = e.guardrail_result.output.output_info
            ctx["errata"].append(info["instruction"])       # picked up by dynamic instructions
            msg = info["instruction"]                       # session already holds the tool calls
    raise RuntimeError("claim still CONTRADICTED; escalate to human")
```

Offline output: the first answer, "I refunded order A1.", tripped the guardrail. The retry's system prompt contained the errata. Final answer: "The refund for A1 failed (503)." Trace: `[{'call_id': 'c1', 'tool': 'refund', 'args': {'order_id': 'A1'}, 'result': 'ERROR: payment API 503', 'error': True}]`.

## Minimal skeleton, JS (ran: `target/js-oai/skeleton.mjs`)

```js
import { Agent, Runner, tool, MemorySession, OutputGuardrailTripwireTriggered } from '@openai/agents';

const refund = tool({ name: 'refund', description: 'Refund an order', parameters: z.object({ order_id: z.string() }),
  execute: async ({ order_id }) => { /* ... */ },
  errorFunction: (ctx, err) => `ERROR: ${err.message ?? err}` });   // default hides the error

function traceFrom(items) {                     // details.output: this run's items
  const calls = new Map();
  for (const i of items) {
    if (i.type === 'function_call') calls.set(i.callId, { tool: i.name, args: JSON.parse(i.arguments) });
    if (i.type === 'function_call_result') {
      const text = typeof i.output === 'string' ? i.output : i.output?.text;
      Object.assign(calls.get(i.callId), { result: text, error: text?.startsWith('ERROR:') });
    }
  }
  return [...calls.values()];
}

const withsayGuard = {                           // plain object: NOT defineOutputGuardrail(...)
  name: 'withsay',
  execute: async ({ agentOutput, context, details }) => {
    context.context.trace.push(...traceFrom(details?.output ?? []));
    const res = witness(String(agentOutput), context.context.trace);
    return { tripwireTriggered: res.contradicted, outputInfo: res };
  },
};

const agent = new Agent({ name: 'ops', tools: [refund], outputGuardrails: [withsayGuard],
  instructions: (runCtx) => BASE + runCtx.context.errata.join('\n') });

async function runVerified(msg, ctx, session, tries = 2) {   // ctx = { trace: [], errata: [] }
  const runner = new Runner();
  for (let i = 0; i <= tries; i++) {
    try { return await runner.run(agent, msg, { context: ctx, session }); }
    catch (e) {
      if (!(e instanceof OutputGuardrailTripwireTriggered)) throw e;
      const info = e.result.output.outputInfo;
      ctx.errata.push(info.instruction);
      msg = info.instruction;
    }
  }
  throw new Error('claim still CONTRADICTED; escalate to human');
}
```

The offline output matched the Python run.

## Recommended pinned ranges

Both SDKs are pre-1.0 and change quickly. For example, the Python 0.27 output-guardrail persistence code (`run_internal/blocked_output.py`) is new machinery. Pin to the minor version and run the conformance suite before widening:

- Python: `openai-agents>=0.27.0,<0.28`
- JS: `"@openai/agents": "~0.23.2"` (which means >=0.23.2 <0.24), with peer `"zod": "^4.0.0"`

Not checked:
- Streaming (`Runner.run_streamed` / `run(..., { stream: true })`): how the tripwire surfaces and whether session persistence matches.
- Structured `output_type` agents.
- The input-guardrail handoff default (source only).
- The `tool_use_behavior="stop_on_first_tool"` blocked-output path.
