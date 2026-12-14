"""LangChain 1.x adapter (frameworks.md §8.3): middleware for `create_agent` and Deep Agents' `create_deep_agent`.

    agent = create_agent(model, tools=[...], middleware=[WithsayMiddleware(tools={"refund_order": "write"})])
    agent.invoke({"messages": [...]}, {"configurable": {"thread_id": "t1"}})

Put it first in `middleware=[...]`: it is then the outermost tool wrapper and its send-back jump skips no other
middleware's `after_model`. It does not apply to hand-built LangGraph `StateGraph`s or the deprecated
`create_react_agent`; call `Client.witness` yourself there.

Checked against langchain 1.6.0, langchain-core 1.9.4, langgraph 1.3.2, deepagents 0.7.49 (see TESTED_WITH):
- Middleware-contributed tools: `create_agent` registers `getattr(m, "tools", [])` of every middleware
  (factory.py `middleware_tools`), so `report_completion` needs no entry in `tools=`.
- With ToolNode's default `handle_tool_errors`, a tool error other than `ToolInvocationError` (or a `ToolException`
  on a tool with `handle_tool_error=True`) propagates out of `handler`; it is recorded as an error and re-raised,
  as without middleware. A `GraphBubbleUp` (interrupt) is recorded as pending.
- Deep Agents does not give user middleware to sub-agents (the general-purpose one, or declarative ones) unless the
  spec is `mode: "fork"` or lists it in its own `middleware`; sub-agent work shows up only as the `task` call.
  A forked sub-agent shares the parent's session and is gated like the parent.
- So a `task` call is recorded as pending and its trace is sent as partial (frameworks.md §21.9): a claim about
  delegated work is UNVERIFIABLE. To check it, give the sub-agent its own middleware.
- Deep Agents' summarisation runs in `wrap_model_call` outside this middleware: errata are appended after it.

Withheld content (`withsay.unlearn`): `withheld="block" | "report" | "off" | None` sets what a witnessed answer that
repeats withheld content does (`None` acts as "block"; "off" also drops the notices that are injected beside the
errata). A `write_tools` call whose text holds withheld content is refused too ("report" records the hit and lets
it run; "off" sends no scan; frameworks.md §21.10).
`withhold_context=True` sends the text of the request's messages to `unlearn_scan` before each model call
(site `context`) and puts the placeholder over matched spans, in copies of the messages: the checkpointed state keeps
what it holds. It also scans the `ToolMessage` a tool returns (site `tool_result`) and returns a copy with the
placeholder over matched spans, so the state and the next model call hold the placeholder; the trace records what the
tool returned. A `Command` a tool returns is not scanned there: the request scan still covers its messages. A daemon
failure leaves the text as it is (one warning), or raises under `strict`.

`on_incomplete="proceed" | "stop"` (default "proceed", or "stop" when the daemon reports `profile: strict`; an explicit
argument wins): under "stop", a final answer whose
`WitnessResult.unresolved` is not empty (the guard was cut or did not run in full) is sent back as a contradicted one
is, with "the check of this answer was cut or unavailable: <why>; it is held until the check completes". After
`max_retries` the middleware raises `WithsayIncomplete`, whatever `on_exhausted` says. A streamed answer has already
left when the check returns: `after_model` runs once the model call is complete, and nothing here buffers chunks.
"""

from __future__ import annotations

import asyncio
import uuid
from collections.abc import Awaitable, Callable
from typing import Annotated, Any

from typing_extensions import NotRequired

try:
    from langchain.agents.middleware import AgentMiddleware, AgentState, hook_config
    from langchain.agents.middleware.types import ModelRequest, ModelResponse, PrivateStateAttr, ToolCallRequest
    from langchain.messages import AIMessage, HumanMessage, SystemMessage, ToolMessage
    from langchain_core.tools import BaseTool, StructuredTool
    from langgraph.errors import GraphBubbleUp
    from langgraph.runtime import Runtime
    from langgraph.types import Command
except ImportError as e:  # pragma: no cover
    raise ImportError("withsay.langchain needs the langchain extra: pip install 'withsay[langchain]'") from e

from ._proto import WithsayContradicted, WithsayError, WithsayIncomplete, WitnessResult
from ._sessions import SessionMap, session_key
from ._strike import astop_on_incomplete, check_policy, gated, injected_text, rewrite_withheld, stop_on_incomplete
from ._writes import ascan_write, scan_write
from .claims import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_SCHEMA,
    report_completion_ack,
)
from .client import AsyncClient, Client, fail_open
from .trace import TraceRecorder

TESTED_WITH = "langchain 1.6.0, langchain-core 1.9.4, langgraph 1.3.2, deepagents 0.7.49"
CAPABILITIES = frozenset({"send_back", "errata_inject", "writeback"})
HARNESS = "langchain"


def _ack(claims: Any = None) -> str:
    return report_completion_ack({"claims": claims})


report_completion: BaseTool = StructuredTool.from_function(
    func=_ack,
    name=REPORT_COMPLETION_NAME,
    description=REPORT_COMPLETION_DESCRIPTION,
    args_schema=REPORT_COMPLETION_SCHEMA,
)
"""Only acknowledges: the gate reads this call's arguments from the trace."""


def _delegated(call: Any) -> bool:
    """Deep Agents' `task`: its result says the sub-agent returned, not that the claimed effect happened."""
    return call["name"] == "task" and "subagent_type" in (call.get("args") or {})


class WithsayState(AgentState[Any]):
    # Private: kept out of the agent's input/output schema. Reset by before_agent on every run.
    withsay_retries: NotRequired[Annotated[int, PrivateStateAttr]]
    withsay_session: NotRequired[Annotated[str, PrivateStateAttr]]
    withsay_turn: NotRequired[Annotated[str, PrivateStateAttr]]


class WithsayMiddleware(AgentMiddleware[WithsayState, Any, Any]):
    """Witnesses the final answer, sends a contradicted one back, re-injects errata, refuses struck write-backs."""

    state_schema = WithsayState

    def __init__(
        self,
        *,
        client: Client | AsyncClient | None = None,
        session: str | None = None,
        tiers: tuple[int, ...] = (0,),
        max_retries: int = 2,
        on_exhausted: str = "allow",
        strict: bool = False,
        errata_scope: str = "session",
        tools: dict[str, str] | None = None,
        write_tools: tuple[str, ...] = ("write_file", "edit_file"),
        write_args: tuple[str, ...] = ("content", "new_string"),
        withheld: str | None = None,
        withhold_context: bool = False,
        on_incomplete: str | None = None,
        scope: str | None = None,
    ) -> None:
        super().__init__()
        check_policy(withheld)
        session_key(scope, "")  # refuse here a scope that cannot partition
        self.scope = scope  # the application's partition of session labels (§21.4)
        if on_incomplete not in (None, "proceed", "stop"):
            raise ValueError('on_incomplete must be "proceed" or "stop"')
        if on_exhausted not in ("allow", "raise"):
            raise ValueError('on_exhausted must be "allow" or "raise"')
        if errata_scope not in ("session", "all"):
            raise ValueError('errata_scope must be "session" or "all"')
        self.client = client or Client()
        self.session, self.tiers, self.max_retries, self.on_exhausted = session, tiers, max_retries, on_exhausted
        self.strict, self.errata_scope, self.effects = strict, errata_scope, tools
        self.write_tools, self.write_args = write_tools, write_args
        self.withheld, self.withhold_context, self.on_incomplete = withheld, withhold_context, on_incomplete
        self.tools = [report_completion]
        self._recorders: SessionMap[TraceRecorder] = SessionMap()
        self._generated: set[str] = set()  # sessions with no thread id: dropped once their run is released
        self._last: SessionMap[WitnessResult] = SessionMap()
        self._latest: WitnessResult | None = None

    @property
    def name(self) -> str:
        return "withsay"

    def last_result(self, session: str | None = None) -> WitnessResult | None:
        """The last gate result of `session` (a thread id or the `session` option), or of any session."""
        return self._latest if session is None else self._last.get(session_key(self.scope, session))

    # -- client calls: fail open (§7.3.6); None means "no opinion"

    def _sync(self, method: str, *args: Any, **kwargs: Any) -> Any:
        if isinstance(self.client, AsyncClient):
            raise TypeError("withsay: an AsyncClient needs ainvoke()/astream(); pass a Client for invoke()")
        try:
            return getattr(self.client, method)(*args, **kwargs)
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return None

    async def _async(self, method: str, *args: Any, **kwargs: Any) -> Any:
        fn = getattr(self.client, method)
        try:
            if isinstance(self.client, AsyncClient):
                return await fn(*args, **kwargs)
            return await asyncio.to_thread(fn, *args, **kwargs)
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return None

    def _scope(self, state: Any) -> str | None:
        return state.get("withsay_session") if self.errata_scope == "session" else None

    def _recorder(self, state: Any) -> TraceRecorder:
        key = session_key(self.scope, state.get("withsay_session") or "")
        rec = self._recorders.get(key)
        if rec is None:  # state from before this middleware was attached, or another process
            new = TraceRecorder()
            new.mark_partial()
            rec = self._recorders.setdefault(key, new)  # two threads must get the same recorder
        return rec

    # -- once per run: session, turn, retry budget (the counter persists per thread with a checkpointer)

    def before_agent(self, state: WithsayState, runtime: Runtime[Any]) -> dict[str, Any] | None:
        info = getattr(runtime, "execution_info", None)
        sid = self.session or getattr(info, "thread_id", None)
        if sid is None:
            sid = "langchain-" + uuid.uuid4().hex
            self._generated.add(sid)
        key = session_key(self.scope, sid)
        rec = self._recorders.get(key)
        if rec is None:
            new = TraceRecorder()
            if any(isinstance(m, (AIMessage, ToolMessage)) for m in state.get("messages", [])):
                new.mark_partial()  # history this recorder never saw
            rec = self._recorders.setdefault(key, new)
        turn = uuid.uuid4().hex
        # shortcut: a run that raises never ends its mark: the label is evicted last, and closing it leaves its
        # next trace partial until it is closed again (§21.4).
        rec._begin_run(turn)
        return {"withsay_retries": 0, "withsay_session": sid, "withsay_turn": turn}

    async def abefore_agent(self, state: WithsayState, runtime: Runtime[Any]) -> dict[str, Any] | None:
        return self.before_agent(state, runtime)

    # -- every model call, including after a jump: errata appended to the system prompt for this call only

    def _with_errata(self, request: ModelRequest[Any], errata: Any) -> ModelRequest[Any]:
        text = injected_text(errata, self.withheld) if errata is not None else ""
        if not text:
            return request
        base = request.system_message.text if request.system_message else ""
        return request.override(system_message=SystemMessage(content=f"{base}\n\n{text}" if base else text))

    @staticmethod
    def _slots(messages: list[Any]) -> list[tuple[int, int | None, str]]:
        """(message, block, text) for every text of the messages; block is None for a plain string content."""
        out: list[tuple[int, int | None, str]] = []
        for i, m in enumerate(messages):
            if isinstance(m.content, str):
                out.append((i, None, m.content))
                continue
            for j, b in enumerate(m.content):
                if isinstance(b, str):
                    out.append((i, j, b))
                elif isinstance(b.get("text"), str):
                    out.append((i, j, b["text"]))
        return out

    @staticmethod
    def _withheld_request(
        request: ModelRequest[Any], slots: list[tuple[int, int | None, str]], hits: Any
    ) -> ModelRequest[Any]:
        """A request whose messages carry the placeholder over the hit spans (copies; the state is not touched)."""
        if not hits:
            return request
        return request.override(messages=WithsayMiddleware._withheld_messages(request.messages, slots, hits))

    @staticmethod
    def _withheld_messages(messages: list[Any], slots: list[tuple[int, int | None, str]], hits: Any) -> list[Any]:
        messages = list(messages)
        for (i, j, old), text in zip(slots, rewrite_withheld([t for _, _, t in slots], hits), strict=True):
            if text == old:
                continue
            if j is None:
                messages[i] = messages[i].model_copy(update={"content": text})
                continue
            content = list(messages[i].content)
            block = content[j]
            content[j] = text if isinstance(block, str) else {**block, "text": text}
            messages[i] = messages[i].model_copy(update={"content": content})
        return messages

    def wrap_model_call(
        self, request: ModelRequest[Any], handler: Callable[[ModelRequest[Any]], ModelResponse[Any]]
    ) -> Any:
        request = self._with_errata(request, self._sync("errata", self._scope(request.state)))
        if slots := (self._slots(request.messages) if self.withhold_context else []):
            hits = self._sync(
                "scan", [t for _, _, t in slots], session=request.state.get("withsay_session"), site="context"
            )
            request = self._withheld_request(request, slots, hits)
        return handler(request)

    async def awrap_model_call(
        self, request: ModelRequest[Any], handler: Callable[[ModelRequest[Any]], Awaitable[ModelResponse[Any]]]
    ) -> Any:
        request = self._with_errata(request, await self._async("errata", self._scope(request.state)))
        if slots := (self._slots(request.messages) if self.withhold_context else []):
            texts = [t for _, _, t in slots]
            hits = await self._async("scan", texts, session=request.state.get("withsay_session"), site="context")
            request = self._withheld_request(request, slots, hits)
        return await handler(request)

    # -- every tool call: record it; refuse a write that re-asserts a struck claim

    def _start(self, request: ToolCallRequest) -> tuple[TraceRecorder, str, str | None]:
        call = request.tool_call
        call_id = call.get("id") or uuid.uuid4().hex
        rec = self._recorder(request.state)
        rec.start(call_id, call["name"], call.get("args"))
        args = call.get("args") or {}
        if _delegated(call):
            rec.mark_partial()  # the sub-agent's own calls are not in this trace (§21.9)
        text = next((args[k] for k in self.write_args if isinstance(args.get(k), str)), None)
        return rec, call_id, text if call["name"] in self.write_tools and text else None

    @staticmethod
    def _refuse(request: ToolCallRequest, rec: TraceRecorder, call_id: str, notice: str) -> ToolMessage:
        rec.end(call_id, error=notice)  # refused: the write never happened
        call = request.tool_call
        return ToolMessage(content=notice, tool_call_id=call.get("id") or "", name=call["name"], status="error")

    def _write_notice(self, request: ToolCallRequest, text: str) -> str | None:
        """Why this write is refused: a struck claim (`reasserts`), else withheld content (§21.10)."""
        if (hit := self._sync("reasserts", text, self._scope(request.state))) is not None:
            return str(hit.text)
        return scan_write(
            self.client, text, request.state.get("withsay_session"), withheld=self.withheld,
            on_incomplete=self.on_incomplete, strict=self.strict,
        )  # fmt: skip

    async def _awrite_notice(self, request: ToolCallRequest, text: str) -> str | None:
        if (hit := await self._async("reasserts", text, self._scope(request.state))) is not None:
            return str(hit.text)
        return await ascan_write(
            self.client, text, request.state.get("withsay_session"), withheld=self.withheld,
            on_incomplete=self.on_incomplete, strict=self.strict,
        )  # fmt: skip

    def _withheld_result(self, out: Any, hits: Any) -> Any:
        return self._withheld_messages([out], self._slots([out]), hits)[0] if hits else out

    def _tool_slots(self, out: Any) -> list[tuple[int, int | None, str]]:
        """The texts of a returned `ToolMessage` when `withhold_context` is on; none for a `Command`."""
        return self._slots([out]) if self.withhold_context and isinstance(out, ToolMessage) else []

    @staticmethod
    def _end(
        rec: TraceRecorder, call_id: str, out: ToolMessage | Command[Any], pending: bool = False
    ) -> ToolMessage | Command[Any]:
        if isinstance(out, Command):
            # Deep Agents' task/write_file answer through a ToolMessage inside the update: record that.
            update = out.update
            pairs = update.items() if isinstance(update, dict) else update if isinstance(update, (list, tuple)) else ()
            msgs = [m for p in pairs if isinstance(p, tuple) and len(p) == 2 and p[0] == "messages"
                    for m in (p[1] if isinstance(p[1], list) else [p[1]])]  # fmt: skip
            msg = next((m for m in msgs if isinstance(m, ToolMessage) and m.tool_call_id == call_id), None)
            if msg is None:  # e.g. a parent-graph Command: what it did is unknown here, never "nothing"
                rec.end(call_id, result={"command": [p[0] for p in pairs if isinstance(p, tuple)]}, pending=True)
                return out
            WithsayMiddleware._end(rec, call_id, msg, pending)
            return out
        failed = out.status == "error"
        rec.end(call_id, result=None if failed else out.content, error=out.text if failed else None,
                pending=pending and not failed)  # fmt: skip
        return out

    def wrap_tool_call(
        self, request: ToolCallRequest, handler: Callable[[ToolCallRequest], ToolMessage | Command[Any]]
    ) -> ToolMessage | Command[Any]:
        rec, call_id, text = self._start(request)
        if text and (notice := self._write_notice(request, text)) is not None:
            return self._refuse(request, rec, call_id, notice)
        try:
            out = handler(request)
        except GraphBubbleUp:  # an interrupt: the outcome is unknown, not a failure
            rec.end(call_id, pending=True)
            raise
        except Exception as e:
            rec.end(call_id, error=str(e) or type(e).__name__)
            raise
        out = self._end(rec, call_id, out, _delegated(request.tool_call))
        if slots := self._tool_slots(out):
            hits = self._sync("scan", [t for _, _, t in slots], session=request.state.get("withsay_session"),
                              site="tool_result")  # fmt: skip
            out = self._withheld_result(out, hits)
        return out

    async def awrap_tool_call(
        self, request: ToolCallRequest, handler: Callable[[ToolCallRequest], Awaitable[ToolMessage | Command[Any]]]
    ) -> ToolMessage | Command[Any]:
        rec, call_id, text = self._start(request)
        if text and (notice := await self._awrite_notice(request, text)) is not None:
            return self._refuse(request, rec, call_id, notice)
        try:
            out = await handler(request)
        except GraphBubbleUp:  # an interrupt: the outcome is unknown, not a failure
            rec.end(call_id, pending=True)
            raise
        except Exception as e:
            rec.end(call_id, error=str(e) or type(e).__name__)
            raise
        out = self._end(rec, call_id, out, _delegated(request.tool_call))
        if slots := self._tool_slots(out):
            hits = await self._async("scan", [t for _, _, t in slots], session=request.state.get("withsay_session"),
                                     site="tool_result")  # fmt: skip
            out = self._withheld_result(out, hits)
        return out

    # -- the final answer: witness it, send it back while retries remain

    def _final(self, state: WithsayState) -> AIMessage | None:
        messages = state.get("messages") or []
        last = messages[-1] if messages else None
        return last if isinstance(last, AIMessage) and not last.tool_calls else None

    def _witness_args(self, state: WithsayState, last: AIMessage) -> dict[str, Any]:
        return {
            "text": last.text or None, "trace": self._recorder(state).snapshot(), "tools": self.effects,
            "harness": HARNESS, "session": state.get("withsay_session"), "turn": state.get("withsay_turn"),
            "tiers": self.tiers,
        }  # fmt: skip

    def _decide(self, state: WithsayState, result: WitnessResult | None, stop: bool) -> dict[str, Any] | None:
        sid, turn = state.get("withsay_session") or "", state.get("withsay_turn")
        if result is not None:
            result = gated(result, self.withheld)
            self._last[session_key(self.scope, sid)] = self._latest = result
        else:
            self._forget(state)
        why = "; ".join(result.unresolved) if result is not None and stop else ""
        held = f"the check of this answer was cut or unavailable: {why}; it is held until the check completes"
        instruction = None if result is None else result.instruction or (held if why else None)
        if result is None or instruction is None:
            self._release(sid, turn)
            return None
        n = state.get("withsay_retries", 0)
        if n < self.max_retries:
            return {
                "messages": [HumanMessage(content=instruction)],
                "withsay_retries": n + 1,
                "jump_to": "model",
            }
        if why:
            self._release(sid, turn)
            raise WithsayIncomplete(why)
        if self.on_exhausted == "raise":
            self._run_over(sid, turn)
            raise WithsayContradicted(result)
        self._release(sid, turn)  # the contradiction stays an active erratum
        return None

    def _forget(self, state: WithsayState) -> None:
        """No check of this answer: an earlier result must not be read as its result."""
        self._last.pop(session_key(self.scope, state.get("withsay_session") or ""), None)
        self._latest = None

    def _run_over(self, sid: str, turn: str | None) -> None:
        if (rec := self._recorders.get(session_key(self.scope, sid))) is not None:
            rec._end_run(turn)

    def _release(self, sid: str, turn: str | None) -> None:
        self._run_over(sid, turn)  # first: a label closed mid-run would be remembered as cut
        if sid in self._generated:
            self._generated.discard(sid)
            self._recorders.pop(session_key(self.scope, sid), None)

    @hook_config(can_jump_to=["model"])
    def after_model(self, state: WithsayState, runtime: Runtime[Any]) -> dict[str, Any] | None:
        last = self._final(state)
        if last is None:
            return None
        try:
            result = self._sync("witness", **self._witness_args(state, last))
        except WithsayError:  # strict
            self._forget(state)
            raise
        stop = result is not None and bool(result.unresolved) and stop_on_incomplete(self.client, self.on_incomplete)
        return self._decide(state, result, stop)

    @hook_config(can_jump_to=["model"])
    async def aafter_model(self, state: WithsayState, runtime: Runtime[Any]) -> dict[str, Any] | None:
        last = self._final(state)
        if last is None:
            return None
        try:
            result = await self._async("witness", **self._witness_args(state, last))
        except WithsayError:  # strict
            self._forget(state)
            raise
        stop = result is not None and bool(result.unresolved)
        stop = stop and await astop_on_incomplete(self.client, self.on_incomplete)
        return self._decide(state, result, stop)


__all__ = ["CAPABILITIES", "HARNESS", "TESTED_WITH", "WithsayMiddleware", "WithsayState", "report_completion"]
