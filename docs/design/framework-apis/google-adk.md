# Google ADK: verified API notes for the withsay adapter

Checked on 2026-12-10 against installed source. The ADK sketch in
`docs/source/expansion-report.md` (section "Google ADK plugin plus loop gate") is
the reference this page compares against.

- **VERIFIED**: confirmed in installed source (path given) and/or by the offline probe.
- **DIFFERS-FROM-REPORT**: the report's claim or code is wrong or out of date.

Source paths are relative to
`target/py-adk/lib/python3.14/site-packages/google/adk/` (Python) or
`target/js-adk/node_modules/@google/adk/dist/types/` (JS).

## Versions

| Package | Installed | Notes |
|---|---|---|
| `google-adk` (PyPI) | **2.16.1** (`version.py`) | Requires-Python `>=3.11`, `google-genai>=2.34,<4`. Probe ran on CPython 3.14.3. |
| `@google/adk` (npm) | **2.6.0** | Type definitions only checked. Nothing in JS was executed. |

DIFFERS-FROM-REPORT: the report cites Python 2.14.0. The current release is 2.16.1.

## Python: BasePlugin (`plugins/base_plugin.py`)

VERIFIED: the constructor is `BasePlugin.__init__(self, name: str)`. Every callback is `async`,
keyword-only (`*`), and a no-op by default.

| Callback | Signature (kw-only) | Return semantics |
|---|---|---|
| `on_user_message_callback` | `invocation_context, user_message: types.Content` | `Content` replaces the user message |
| `before_run_callback` | `invocation_context` | non-None halts the runner |
| `on_event_callback` | `invocation_context, event: Event` | `Event` may replace the event before it is persisted |
| `after_run_callback` | `invocation_context` | `None` only |
| `before_agent_callback` | `agent: BaseAgent, callback_context: CallbackContext` | `Content` skips the agent **and ends the invocation** (`end_invocation_on_content=True`, `agents/base_agent.py`) |
| `after_agent_callback` | `agent, callback_context` | `Content` is **appended** as an extra agent event (see below) |
| `before_model_callback` | `callback_context, llm_request: LlmRequest` | `LlmResponse` skips the model call |
| `after_model_callback` | `callback_context, llm_response: LlmResponse` | `LlmResponse` replaces the response |
| `on_model_error_callback` | `callback_context, llm_request, error` | `LlmResponse` recovers. Also called with `CancelledError`, which cannot be recovered. |
| `before_tool_callback` | `tool: BaseTool, tool_args: dict, tool_context: ToolContext` | `dict` skips the tool and is used as its result |
| `after_tool_callback` | `tool, tool_args, tool_context, result: dict` | `dict` replaces the result |
| `on_tool_error_callback` | `tool, tool_args, tool_context, error` | `dict` is used as the result instead of raising |
| `on_agent_error_callback` | `agent, callback_context, error` | **notification only**. The error is always re-raised. |
| `on_run_error_callback` | `invocation_context, error` | notification only |
| `close()` | none | called when the runner closes |

`CallbackContext` is an alias of `agents/context.py:Context`. It has `.state` (delta-aware
and writable), `.session` (which includes `.events`), `.invocation_id` and `.actions`.

Ordering, VERIFIED in `agents/base_agent.py::_handle_agent_callbacks`: plugin callbacks run
first. If a plugin returns content, the agent's own `before_/after_agent_callback` are
**skipped**. This matches the report.

Probe findings that affect the adapter:

1. **DIFFERS-FROM-REPORT: `after_agent_callback` does not replace the output.** The report says
   it "can inspect or replace the agent's final `Content`". In the probe, returning `Content`
   produced the events `('worker','original answer')` then `('worker','[withsay replaced output]')`.
   The original final text had already been yielded to the caller and persisted to the session.
   A caller that streams events, or reads the first final response, still sees the unverified
   claim. To block the claim itself, use `after_model_callback`, which replaces the
   `LlmResponse` before it becomes an event, or `on_event_callback`.
2. **Plugin agent callbacks fire for every agent in the tree**: the LoopAgent, the worker and
   the gate. The report's sketch did not filter. Check `agent.name`.
3. **`on_agent_error_callback` fires once per agent level as the error unwinds.** The probe saw it
   for `worker` and then for `worker_loop`. Treat it as idempotent.
4. **Registration.** VERIFIED: `App(name=..., root_agent=..., plugins=[...])` (`apps/app.py`).
   `Runner(plugins=...)` still exists but its docstring says **"Deprecated. ... use the `app`
   argument"** (`runners.py`). `InMemoryRunner(agent=|app=, app_name=, plugins=)` builds an
   in-memory session service. Prefer `InMemoryRunner(app=app)`.
5. **Python `BasePlugin` has no compaction callbacks.** Compaction is configured with
   `App(events_compaction_config=EventsCompactionConfig(...))` (`apps/_configs.py`), and
   `LlmEventSummarizer` is in `apps/llm_event_summarizer.py`. VERIFIED, and it matches the report.

## Python: LlmRequest and events

- VERIFIED: `LlmRequest.append_instructions(instructions: list[str] | types.Content) -> list[types.Content]`
  (`models/llm_request.py`). A `list[str]` is joined to `system_instruction` with `\n\n`.
  The probe saw `ERRATA: ...` appended after ADK's own `You are an agent...` line.
  `before_model_callback` runs on **every** model call, so the errata are re-sent on each call
  and are never lost to compaction.
- VERIFIED: `Event` subclasses `LlmResponse` (`events/event.py`), which defines
  `get_function_calls() -> list[types.FunctionCall]` and
  `get_function_responses() -> list[types.FunctionResponse]` (`models/llm_response.py`).
  `Event.is_final_response()` exists.
- DIFFERS-FROM-REPORT: `final_text(ctx)` and `session_events(ctx)` are not ADK APIs. The probe
  verified this recipe inside `after_agent_callback`:
  `[e for e in callback_context.session.events if e.invocation_id == callback_context.invocation_id and e.author == agent.name]`.
  At that point the session already holds the current pass's events. Final text is the
  text parts of the last such event with `is_final_response()`.
  Caveat: inside one LoopAgent invocation the events **accumulate across passes**. To judge
  only the latest pass, slice after the last gate event.

## Python: LoopAgent, BaseAgent and escalate

- VERIFIED: subclass `BaseAgent` and implement
  `async def _run_async_impl(self, ctx: InvocationContext) -> AsyncGenerator[Event, None]`
  (`agents/base_agent.py`).
- VERIFIED: `LoopAgent(name, sub_agents, max_iterations: int | None)` (`agents/loop_agent.py`).
  After each sub-agent event it checks `if event.actions.escalate: should_exit = True` and
  finishes the current pass first. `max_iterations=None` loops forever, and `<=0` runs the
  sub-agents zero times.
- VERIFIED: `Event(author=self.name, actions=EventActions(escalate=ok))` works without
  `invocation_id`. In the probe, `escalate=False` continued the loop and `escalate=True`
  stopped it.
- **DIFFERS-FROM-REPORT: LoopAgent is deprecated.** It carries `@deprecated('LoopAgent is
  deprecated in favor of Workflow and will be removed in a future version. Workflow cannot
  yet be used as an LlmAgent sub-agent.')`, and a `DeprecationWarning` is emitted on
  construction. The JS `LoopAgent` is likewise marked `@deprecated Use Workflow`. The
  replacement is `google.adk.workflow` (graph/node based). The adapter should treat the loop
  gate as a bridge and plan a Workflow node later. That Workflow port is **not** verified here.

## Python: state templating in `instruction`

`flows/llm_flows/prompt/_instructions_utils.py`:

- VERIFIED: the `?` optional suffix exists. `{key?}` becomes `''` when the key is missing,
  and a `None` value also becomes `''`. Without `?`, a missing key raises `KeyError`.
- **DIFFERS-FROM-REPORT: `{withsay:instruction?}` is never substituted.** `_is_valid_state_name`
  accepts only a bare identifier or the prefixes `app:`, `user:` and `temp:`. Any other
  placeholder is returned verbatim. In the probe the model received the literal text
  `{withsay:instruction?}`. Use `{withsay_instruction?}` (verified substituted), or
  `{app:...}`, `{user:...}` or `{temp:...}` if those scopes are wanted. Keys such as
  `withsay:verdict` are fine as plain storage keys. They just cannot be templated.

## Minimal skeleton that ran offline

Full runnable file: `target/adk-probe/probe.py`. Run it with
`target/py-adk/bin/python target/adk-probe/probe.py`. It needs no API key. A scripted
`BaseLlm` subclass returns `LlmResponse` objects.

Probe output for case 1, in order:

1. Pass 1 claims "email sent" without a tool call, so the verdict is contradicted and the gate
   sets `escalate=False`.
2. Pass 2's system instruction contains the correction, both from the template and from
   `append_instructions`.
3. The worker calls `send_email`, the verdict is clean, and the gate sets `escalate=True`.
   The loop ends.

```python
from google.adk.agents import BaseAgent, LlmAgent, LoopAgent
from google.adk.apps import App
from google.adk.events import Event, EventActions
from google.adk.models.base_llm import BaseLlm
from google.adk.models.llm_response import LlmResponse
from google.adk.plugins.base_plugin import BasePlugin
from google.adk.runners import InMemoryRunner

class ScriptedLlm(BaseLlm):            # offline model: BaseLlm(model="scripted")
    script: list = []
    async def generate_content_async(self, llm_request, stream=False):
        yield self.script.pop(0)       # scripted LlmResponse objects

class WithsayPlugin(BasePlugin):
    def __init__(self): super().__init__(name="withsay")

    async def before_model_callback(self, *, callback_context, llm_request):
        if (e := callback_context.state.get("withsay_instruction")):
            llm_request.append_instructions([f"ERRATA: {e}"])
        return None

    async def after_agent_callback(self, *, agent, callback_context):
        if agent.name != "worker":     # fires for loop + gate too
            return None
        evs = [e for e in callback_context.session.events
               if e.invocation_id == callback_context.invocation_id and e.author == "worker"]
        finals = [e for e in evs if e.is_final_response() and e.content and e.content.parts]
        final = "".join(p.text or "" for p in finals[-1].content.parts) if finals else ""
        trace = [fr.name for e in evs for fr in e.get_function_responses()]
        bad = witness(final, trace)    # -> ws.witness(...)
        callback_context.state["withsay:verdict"] = {"contradicted": bad}
        callback_context.state["withsay_instruction"] = "..." if bad else None
        return None                    # returning Content would APPEND, not replace

class WithsayGate(BaseAgent):
    async def _run_async_impl(self, ctx):
        ok = not ctx.session.state.get("withsay:verdict", {}).get("contradicted")
        yield Event(author=self.name, actions=EventActions(escalate=ok))

worker = LlmAgent(name="worker", model=ScriptedLlm(model="scripted"),
                  instruction="Do the task. {withsay_instruction?}", tools=[send_email])
root = LoopAgent(name="worker_loop",   # DeprecationWarning: use Workflow
                 sub_agents=[worker, WithsayGate(name="withsay_gate")], max_iterations=3)
runner = InMemoryRunner(app=App(name="probe_app", root_agent=root, plugins=[WithsayPlugin()]))
s = await runner.session_service.create_session(app_name="probe_app", user_id="u")
async for ev in runner.run_async(user_id="u", session_id=s.id, new_message=types.Content(...)):
    ...
```

The probe also verified two more behaviours. A model that raises `RuntimeError` caused
`on_agent_error_callback` to fire for `worker` and then `worker_loop`, and the error then
propagated to the caller. Returning `Content` from `after_agent_callback` appended a second
event and did not replace the first.

## JS: `@google/adk` 2.6.0 (types only, not executed)

From `plugins/base_plugin.d.ts`:

- `constructor(name: string)`.
- The callbacks are camelCase and take a **single params object**. For example,
  `afterAgentCallback({agent, callbackContext}): Promise<Content | undefined>` and
  `beforeModelCallback({callbackContext, llmRequest}): Promise<LlmResponse | undefined>`.
  The set also includes `onAgentErrorCallback`, `onRunErrorCallback` and the
  before/after/onError tool callbacks.
- The JS set has callbacks Python lacks: `beforeNodeCallback` and `afterNodeCallback` for
  Workflow, and `beforeContextCompaction` and `afterContextCompaction`, which take
  `{invocationContext, trigger}`. This matches the report on compaction.
- `appendInstructions` is a **free function**, `appendInstructions(llmRequest, instructions)`
  (`models/llm_request.d.ts`), not a method as in Python.
- `EventActions.escalate?: boolean`. `LoopAgent` is `@deprecated Use Workflow`.
  The `Runner` takes `app` or `plugins`.

## Pinned ranges

- Python: `google-adk>=2.16.1,<3`. Only 2.16.1 was tested. Run CI against the latest 2.x,
  because LoopAgent and `Runner(plugins=)` are both deprecated and may be removed within
  2.x. If that matters more than new fixes, use `<2.17` for a hard pin.
- JS: `@google/adk>=2.6.0,<3`. This range is unexecuted, so re-check it when the JS adapter
  is built.
- Python runtime `>=3.11`, taken from ADK's metadata.

Not verified: a Workflow-based gate, the JS runtime behaviour, and compaction at runtime.
