"""Google ADK adapter (frameworks.md §8.5): one plugin that records the session's tool trace, injects errata,
refuses write-backs and gates every final answer.

    agent = LlmAgent(name="support", model=..., tools=[refund_order, report_completion])
    runner = InMemoryRunner(app=App(name="support", root_agent=agent, plugins=[WithsayPlugin()]))

**Gate and send-back.** The gate runs in `after_model_callback`, on a non-partial model response that has
text and no function call, before that response becomes an event. A contradicted answer with retries left is
replaced by a call to the reserved tool `withsay_check`; the plugin answers that call itself, so the model gets
the instruction as a function response (role "user") and answers again in the same agent run. The blocked text
never reaches the caller or the session. This is the mechanism of ADK's own `ReflectAndRetryModelPlugin`.
Under SSE or live streaming, partial chunks reach the caller before the gate, so the text cannot be blocked
there (streaming behaviour is not tested). Register the plugin first in `plugins=[...]`: ADK stops at the first
plugin callback that returns a value, so a plugin before it can skip the gate or the recorder.

**Loop gate (deprecated bridge).** `verified_loop(worker)` wraps the worker in `LoopAgent` + `WithsayGate`, as
the design first specified. The plugin detects it and, instead of the inline send-back, lets the answer through,
sets `state["withsay_instruction"]` and appends it to the next pass's system prompt (templating
`{withsay_instruction?}` also works). `LoopAgent` emits a `DeprecationWarning` (replaced by `Workflow`); a
Workflow gate is not built: the inline send-back works without either.

Both paths write `state["withsay_contradicted"]` (bool, or None when the last check did not complete) and
`state["withsay_instruction"]` (str or None).
`last_result(session_id)` returns the latest `WitnessResult`.

**Errors.** ADK wraps any exception raised by a plugin callback in `RuntimeError("Error in plugin 'withsay'
...")` and chains the original. So `strict=True` and `on_exhausted="raise"` surface as `RuntimeError` whose
`__cause__` is the `WithsayUnavailable` / `WithsayContradicted`.

Checked against google-adk 2.16.1 (google-genai 3.9.0) on CPython 3.11 and 3.14:
- `BasePlugin(name)`; callbacks async and keyword-only; plugin exceptions wrapped as above
  (`plugins/plugin_manager.py`).
- `after_model_callback` returning an `LlmResponse` replaces the response before the event is built, and runs
  for each streamed chunk (`flows/llm_flows/core/_model_call.py`). The flow takes another step whenever the
  last event has a function call (`base_llm_flow.py`, `Event.is_final_response`).
- An unknown tool name gets a placeholder `BaseTool`; before-tool callbacks run before the lookup error and may
  answer the call. After-tool callbacks run even when a before-tool or tool-error callback answered
  (`flows/llm_flows/tools/_caller.py`).
- `Part.thought_signature = SKIP_THOUGHT_SIGNATURE_VALIDATOR` on a synthetic call, as ADK's plugin does
  (unverified against a live Gemini backend: no network in tests).
- `LlmRequest.append_instructions(list[str])` joins onto the system instruction with a blank line.
- `LoopAgent(name, sub_agents, max_iterations)` stops on `EventActions(escalate=True)`; deprecated.
- Model-side tools (`google_search`, code execution, `url_context`, ...: a `types.Tool` in the request config with
  no function declarations) never pass the tool callbacks, so the trace is marked partial when one is configured.
- Not verified: Workflow nodes, live (bidi) mode.

Withheld content (`withsay.unlearn`): `withheld="block" | "report" | "off" | None` sets what a gated answer that
repeats withheld content does (`None` acts as "block"; "off" also drops the notices appended beside the errata).
`withhold_context=True` makes `before_model_callback` send the text of `llm_request.contents` (text parts and the
string values of function responses) to `unlearn_scan` and put the placeholder over matched spans, in deep copies:
the events the session service holds keep their text. Hosted tools and what the model saw in earlier calls are not
reached. A `write_tools` call whose text holds withheld content is refused too ("report" records the hit and lets it
run; "off" sends no scan; frameworks.md §21.10).

`on_incomplete="proceed" | "stop"` (default "proceed", or "stop" when the daemon reports `profile: strict`; an explicit
argument wins): under "stop", a final answer whose
`WitnessResult.unresolved` is not empty (the guard was cut or did not run in full) is replaced by the `withsay_check`
call as a contradicted one is, with "the check of this answer was cut or unavailable: <why>; it is held until the
check completes" as the function response. After `max_retries` the plugin raises `WithsayIncomplete` (ADK wraps it
as above), whatever `on_exhausted` says. A streamed answer has already left when the check returns (see **Gate and
send-back**).
"""

from __future__ import annotations

import asyncio
import inspect
import uuid
from collections.abc import AsyncGenerator
from typing import Any, cast

try:
    from google.adk.agents import BaseAgent, LlmAgent, LoopAgent
    from google.adk.agents.callback_context import CallbackContext
    from google.adk.agents.invocation_context import InvocationContext
    from google.adk.events import Event, EventActions
    from google.adk.models.llm_request import LlmRequest
    from google.adk.models.llm_response import LlmResponse
    from google.adk.plugins.base_plugin import BasePlugin
    from google.adk.tools.agent_tool import AgentTool
    from google.adk.tools.base_tool import BaseTool
    from google.adk.tools.tool_context import ToolContext
    from google.adk.utils.content_utils import SKIP_THOUGHT_SIGNATURE_VALIDATOR
    from google.genai import types
except ImportError as e:  # pragma: no cover
    raise ImportError("withsay.adk needs the adk extra (Python >= 3.11): pip install 'withsay[adk]'") from e

from ._proto import WithsayContradicted, WithsayError, WithsayIncomplete, WitnessResult
from ._sessions import SessionMap, session_key
from ._strike import astop_on_incomplete, check_policy, gated, injected_text, rewrite_withheld
from ._writes import ascan_write
from .claims import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_SCHEMA,
    report_completion_ack,
)
from .client import AsyncClient, Client, fail_open
from .trace import TraceRecorder

TESTED_WITH = "google-adk 2.16.1 (google-genai 3.9.0), CPython 3.11, 3.14"
CAPABILITIES = frozenset({"send_back", "errata_inject", "writeback"})
HARNESS = "adk"
SEND_BACK_TOOL = "withsay_check"
STATE_CONTRADICTED = "withsay_contradicted"
STATE_INSTRUCTION = "withsay_instruction"

_last: SessionMap[WitnessResult] = SessionMap()


def last_result(session_id: str, scope: str | None = None) -> WitnessResult | None:
    """The most recent gate result for a session (the `session` option if set, else the ADK session id), in the
    plugin's `scope` when it has one."""
    return _last.get(session_key(scope, session_id))


class ReportCompletionTool(BaseTool):
    """The §6 tool with its full JSON schema; it only acknowledges, the gate reads its arguments from the trace."""

    def __init__(self) -> None:
        super().__init__(name=REPORT_COMPLETION_NAME, description=REPORT_COMPLETION_DESCRIPTION)

    def _get_declaration(self) -> types.FunctionDeclaration:
        return types.FunctionDeclaration(
            name=self.name, description=self.description, parameters_json_schema=REPORT_COMPLETION_SCHEMA
        )

    async def run_async(self, *, args: dict[str, Any], tool_context: ToolContext) -> str:
        return report_completion_ack(args)


report_completion = ReportCompletionTool()


def _leaves(node: Any, out: list[tuple[Any, Any]]) -> None:
    """(container, key) of every string in a JSON-like tree."""
    for k, v in node.items() if isinstance(node, dict) else enumerate(node) if isinstance(node, list) else ():
        if isinstance(v, str):
            out.append((node, k))
        else:
            _leaves(v, out)


def _read(box: Any, key: Any) -> str:
    return str(getattr(box, key)) if key == "text" and not isinstance(box, (dict, list)) else str(box[key])


def _write(box: Any, key: Any, text: str) -> None:
    if key == "text" and not isinstance(box, (dict, list)):
        box.text = text
    else:
        box[key] = text


class WithsayGate(BaseAgent):
    """Loop gate for `verified_loop`: escalates (ends the loop) unless an instruction is pending."""

    async def _run_async_impl(self, ctx: InvocationContext) -> AsyncGenerator[Event, None]:
        pending = ctx.session.state.get(STATE_INSTRUCTION)
        yield Event(author=self.name, invocation_id=ctx.invocation_id, actions=EventActions(escalate=not pending))


def verified_loop(worker: BaseAgent, *, max_retries: int = 2, name: str = "withsay_loop") -> LoopAgent:
    """Deprecated bridge: `LoopAgent([worker, WithsayGate])`. Prefer the plugin's inline send-back."""
    gate = WithsayGate(name="withsay_gate")
    return LoopAgent(name=name, sub_agents=[worker, gate], max_iterations=max_retries + 1)


class WithsayPlugin(BasePlugin):
    """Register with `App(..., plugins=[WithsayPlugin()])`. Options as in frameworks.md §7.3.

    `gate_agents`: names of the agents whose final answers are checked (default: every LLM agent).
    """

    def __init__(
        self,
        *,
        gate_agents: tuple[str, ...] | None = None,
        write_tools: tuple[str, ...] = ("write_file", "edit_file"),
        write_args: tuple[str, ...] = ("content", "new_string"),
        client: Client | AsyncClient | None = None,
        session: str | None = None,
        tiers: tuple[int, ...] = (0,),
        max_retries: int = 2,
        on_exhausted: str = "allow",
        strict: bool = False,
        errata_scope: str = "session",
        tools: dict[str, str] | None = None,
        withheld: str | None = None,
        withhold_context: bool = False,
        on_incomplete: str | None = None,
        scope: str | None = None,
    ) -> None:
        check_policy(withheld)
        session_key(scope, "")  # refuse here a scope that cannot partition
        if on_incomplete not in (None, "proceed", "stop"):
            raise ValueError('on_incomplete must be "proceed" or "stop"')
        if on_exhausted not in ("allow", "raise"):
            raise ValueError('on_exhausted must be "allow" or "raise"')
        if errata_scope not in ("session", "all"):
            raise ValueError('errata_scope must be "session" or "all"')
        super().__init__(name="withsay")
        self.gate_agents, self.write_tools, self.write_args = gate_agents, write_tools, write_args
        self.client = client or Client()
        self.session, self.tiers, self.max_retries, self.on_exhausted = session, tiers, max_retries, on_exhausted
        self.strict, self.errata_scope, self.tools = strict, errata_scope, tools
        self.withheld, self.withhold_context, self.on_incomplete = withheld, withhold_context, on_incomplete
        self.scope = scope  # the application's partition of session labels (§21.4)
        self.recorders: SessionMap[TraceRecorder] = SessionMap()
        self.retries: dict[tuple[str, str, str], int] = {}
        self._done: set[str] = set()  # call ids whose outcome is recorded (refused or raised)
        self._pending: dict[str, str] = {}  # synthetic call id -> instruction
        self._looped: set[str] = set()  # agents inside a verified_loop

    async def _call(self, method: str, *args: Any, **kwargs: Any) -> Any:
        fn = getattr(self.client, method)
        if inspect.iscoroutinefunction(fn):
            return await fn(*args, **kwargs)
        return await asyncio.to_thread(fn, *args, **kwargs)

    def _sid(self, ctx: CallbackContext) -> str:
        return self.session or ctx.session.id

    def _scope(self, sid: str) -> str | None:
        return sid if self.errata_scope == "session" else None

    def _recorder(self, ctx: CallbackContext) -> TraceRecorder:
        key = session_key(self.scope, self._sid(ctx))
        rec = self.recorders.get(key)
        if rec is None:
            new = TraceRecorder()
            # Tool results this plugin never saw (prior process, persistent session service): not the full trace.
            if any(r.name != SEND_BACK_TOOL for e in ctx.session.events for r in e.get_function_responses()):
                new.mark_partial()
            rec = self.recorders.setdefault(key, new)  # two threads must get the same recorder
        return rec

    async def before_run_callback(self, *, invocation_context: InvocationContext) -> None:
        # shortcut: a run that raises never ends its mark: the label is evicted last, and closing it leaves its
        # next trace partial until it is closed again (§21.4).
        self._recorder(cast(CallbackContext, invocation_context))._begin_run(invocation_context.invocation_id)

    async def after_run_callback(self, *, invocation_context: InvocationContext) -> None:
        self._recorder(cast(CallbackContext, invocation_context))._end_run(invocation_context.invocation_id)

    def _gated(self, agent: str) -> bool:
        return self.gate_agents is None or agent in self.gate_agents

    async def before_agent_callback(self, *, agent: BaseAgent, callback_context: CallbackContext) -> None:
        parent = agent.parent_agent
        if parent is not None and any(isinstance(a, WithsayGate) for a in parent.sub_agents):
            self._looped.add(agent.name)
        # ADK drops the state writes of a callback that raises but saves this one's: under strict, clear the earlier
        # verdict before the check. `withsay_instruction` stays: `verified_loop` reads it on the next pass.
        stale = callback_context.state.get(STATE_CONTRADICTED) is not None  # no state-only event when there is nothing
        if stale and self.strict and isinstance(agent, LlmAgent) and self._gated(agent.name):
            callback_context.state[STATE_CONTRADICTED] = None

    async def before_model_callback(
        self, *, callback_context: CallbackContext, llm_request: LlmRequest
    ) -> LlmResponse | None:
        sid, agent = self._sid(callback_context), callback_context.agent_name
        rec = self._recorder(callback_context)
        # A model-side tool (google_search, code execution, url_context, ...) never reaches the tool callbacks.
        if any(not getattr(t, "function_declarations", None) for t in (llm_request.config.tools or [])):
            rec.mark_partial()
        extra: list[str] = []
        if agent in self._looped and self._gated(agent) and (pending := callback_context.state.get(STATE_INSTRUCTION)):
            extra.append(str(pending))
        try:
            if notice := injected_text(await self._call("errata", self._scope(sid)), self.withheld):
                extra.append(notice)
        except WithsayError as e:
            fail_open(e, strict=self.strict)
        if extra:
            llm_request.append_instructions(extra)
        if self.withhold_context:
            await self._withhold(llm_request, sid)
        return None

    async def _withhold(self, llm_request: LlmRequest, sid: str) -> None:
        """Put the placeholder over withheld spans in copies of the request's contents."""
        contents = [c.model_copy(deep=True) for c in llm_request.contents]
        slots: list[tuple[Any, Any]] = []
        for c in contents:
            for part in c.parts or []:
                if isinstance(part.text, str) and not part.thought:
                    slots.append((part, "text"))
                if part.function_response is not None and part.function_response.response is not None:
                    _leaves(part.function_response.response, slots)
        texts = [_read(box, key) for box, key in slots]
        if not texts:
            return
        try:
            hits = await self._call("scan", texts, session=sid, site="context")
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return
        if not hits:
            return
        for (box, key), text in zip(slots, rewrite_withheld(texts, hits), strict=True):
            _write(box, key, text)
        llm_request.contents = contents

    async def after_model_callback(
        self, *, callback_context: CallbackContext, llm_response: LlmResponse
    ) -> LlmResponse | None:
        agent = callback_context.agent_name
        if not self._gated(agent) or llm_response.partial or llm_response.error_code:
            return None
        parts = llm_response.content.parts if llm_response.content and llm_response.content.parts else []
        text = "".join(p.text for p in parts if p.text and not p.thought)
        if not text.strip() or any(p.function_call for p in parts):
            return None  # not a final answer
        sid, turn = self._sid(callback_context), callback_context.invocation_id
        trace = self._recorder(callback_context).snapshot()
        # Whole-session trace; only another agent's report_completion is dropped, so nobody adopts foreign claims.
        trace["calls"] = [c for c in trace["calls"] if c["agent"] == agent or c["tool"] != REPORT_COMPLETION_NAME]
        try:
            result: WitnessResult = await self._call(
                "witness", text=text, trace=trace, tools=self.tools, harness=HARNESS, session=sid, turn=turn,
                agent_id=agent, tiers=self.tiers,
            )  # fmt: skip
        except WithsayError as e:
            # Before a strict raise: nothing from an earlier check may be read as this answer's.
            _last.pop(session_key(self.scope, sid), None)
            callback_context.state[STATE_CONTRADICTED] = None
            callback_context.state[STATE_INSTRUCTION] = None
            fail_open(e, strict=self.strict)
            return None
        _last[session_key(self.scope, sid)] = result = gated(result, self.withheld)
        key = (sid, turn, agent)
        stop = bool(result.unresolved) and await astop_on_incomplete(self.client, self.on_incomplete)
        why = "; ".join(result.unresolved) if stop else ""
        held = f"the check of this answer was cut or unavailable: {why}; it is held until the check completes"
        instruction = result.instruction or (held if why else None)
        send = instruction is not None and self.retries.get(key, 0) < self.max_retries
        callback_context.state[STATE_CONTRADICTED] = result.contradicted
        callback_context.state[STATE_INSTRUCTION] = instruction if send else None
        if not send:
            if why and instruction is not None:
                raise WithsayIncomplete(why)
            if instruction is not None and self.on_exhausted == "raise":
                raise WithsayContradicted(result)
            return None  # released; a contradiction left standing stays an active erratum
        self.retries[key] = self.retries.get(key, 0) + 1
        if agent in self._looped:
            return None  # WithsayGate does not escalate; the next pass gets the instruction
        call_id = "adk-withsay-" + uuid.uuid4().hex
        self._pending[call_id] = str(instruction)
        call = types.FunctionCall(id=call_id, name=SEND_BACK_TOOL, args={})
        part = types.Part(function_call=call, thought_signature=SKIP_THOUGHT_SIGNATURE_VALIDATOR)
        return LlmResponse(content=types.Content(role="model", parts=[part]))

    async def before_tool_callback(
        self, *, tool: BaseTool, tool_args: dict[str, Any], tool_context: ToolContext
    ) -> dict[str, Any] | None:
        # No id: a fresh one; its end cannot pair, so the trace becomes partial instead of conflating calls.
        call_id = tool_context.function_call_id or "adk-" + uuid.uuid4().hex
        if tool.name == SEND_BACK_TOOL:
            return {"withsay": self._pending.pop(call_id, "")}
        rec = self._recorder(tool_context)
        rec.start(call_id, tool.name, tool_args, agent=tool_context.agent_name)
        if isinstance(tool, AgentTool):  # its runner has its own session: those calls are not in this trace (§21.9)
            rec.mark_partial()
        text = next((v for k in self.write_args if isinstance(v := tool_args.get(k), str)), None)
        if tool.name not in self.write_tools or not text:
            return None
        try:
            hit = await self._call("reasserts", text, self._scope(self._sid(tool_context)))
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return None
        notice = hit.text if hit is not None else await ascan_write(
            self.client, text, self._sid(tool_context), withheld=self.withheld,
            on_incomplete=self.on_incomplete, strict=self.strict,
        )  # fmt: skip
        if notice is None:
            return None
        rec.end(call_id, error=notice)  # refused: the write never happened
        self._done.add(call_id)
        return {"error": notice}

    async def after_tool_callback(
        self, *, tool: BaseTool, tool_args: dict[str, Any], tool_context: ToolContext, result: dict[str, Any]
    ) -> dict[str, Any] | None:
        call_id = tool_context.function_call_id or ""
        if tool.name == SEND_BACK_TOOL:
            return None
        if call_id in self._done:  # ADK runs this even after a refusal or a recovered error
            self._done.discard(call_id)
            return None
        self._recorder(tool_context).end(
            call_id, result=result, pending=tool.is_long_running or isinstance(tool, AgentTool)
        )
        return None

    async def on_tool_error_callback(
        self, *, tool: BaseTool, tool_args: dict[str, Any], tool_context: ToolContext, error: Exception
    ) -> dict[str, Any] | None:
        if tool.name != SEND_BACK_TOOL:
            call_id = tool_context.function_call_id or ""
            self._recorder(tool_context).end(call_id, error=str(error) or type(error).__name__)
            self._done.add(call_id)
        return None


__all__ = [
    "CAPABILITIES",
    "SEND_BACK_TOOL",
    "STATE_CONTRADICTED",
    "STATE_INSTRUCTION",
    "TESTED_WITH",
    "ReportCompletionTool",
    "WithsayGate",
    "WithsayPlugin",
    "last_result",
    "report_completion",
    "verified_loop",
]
