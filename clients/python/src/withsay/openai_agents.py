"""OpenAI Agents SDK adapter (frameworks.md §8.4): output guardrail gate, hook trace, bounded send-back loop.

    agent = Agent(name="ops", instructions=with_errata(BASE), tools=[refund, report_completion])
    result = await run_verified(agent, "Refund order A-17", session=SQLiteSession("user-42"))

`run_verified` adds the withsay output guardrail at run level (so it also covers handoff targets), records
every tool call through `WithsayHooks` (wrapping any `hooks=` you pass), and on a contradiction re-runs with
the instruction as the next user message on the same local session, at most `max_retries` times. Outside
`run_verified`, attach `withsay_guardrail()` and `WithsayHooks()` yourself with the same `session=` label:
the guardrail then trips on every contradiction and the loop is yours. Pass `resumed=True` when that session
has history from before withsay was attached; without a `session=` label the trace is pooled and partial.

Tool errors: the SDK replaces a raising tool's exception with a fixed sentinel string. The trace still marks
that call as failed, but only `@function_tool(failure_error_function=tool_error)` records the real message.
A custom error function must keep the `ERROR:` prefix, or failed calls look successful.

Checked against openai-agents 0.27.0 (offline, `agents.testing.ScriptedModel`):
- Hook `ctx` is a `ToolContext` (`tool_call_id`, `tool_arguments` JSON) for function tools; `on_tool_start`
  fires in call order, `on_tool_end` in completion order; `on_tool_end` gets the tool's Python value.
- Output guardrails run in `asyncio.create_task`, so a `ContextVar` set before `Runner.run` is visible in
  guardrails, hooks, tools and dynamic instructions; exceptions raised there propagate unwrapped.
- After a tripwire the session keeps the tool calls and drops the rejected answer; dynamic `instructions`
  are called on every model call; `Session.session_id` is the session label.
- Output guardrails with `conversation_id`/`previous_response_id`/`auto_previous_response_id` raise
  `UserError` on Responses models, so `run_verified` refuses them up front.
Unsupported (untested): streaming (`Runner.run_streamed`) and structured `output_type` agents.

An agent used as a tool (`Agent.as_tool`) is recorded as pending and the trace as partial (frameworks.md §21.9). With no
`run_config=` of its own it inherits the run's: `run_verified`'s guardrail then passes the nested agent's answer
unchecked and checks the final one.

Withheld content (`withsay.unlearn`): `withheld="block" | "report" | "off" | None` sets what a witnessed answer that
repeats withheld content does (`None` acts as "block"; "off" also drops the notices that `with_errata` appends).
`withhold_context=True` is an option of `run_verified` only: it chains a `RunConfig.call_model_input_filter` after
yours that sends the text of the model input to `unlearn_scan` and puts the placeholder over matched spans, in copies
(the session keeps what it holds). The guardrail, the hooks and `with_errata` cannot rewrite a model input, so they
refuse the option with `ValueError`. Hosted tools and their results never reach it.

`on_incomplete="proceed" | "stop"` (default "proceed", or "stop" when the daemon reports `profile: strict`; an explicit
argument wins): under "stop", an answer whose `WitnessResult.unresolved` is not
empty (the guard was cut or did not run in full) trips the guardrail as a contradicted one does, with "the check of
this answer was cut or unavailable: <why>; it is held until the check completes" as the instruction. `run_verified`
sends it back and, after `max_retries`, raises `WithsayIncomplete`; outside it the loop is yours. Output guardrails
run on the final output of a non-streamed run: a streamed answer (`Runner.run_streamed`) has already left when the
check returns.

Protected delivery (frameworks.md §20.2): `run_protected` is the opt-in form that returns a `Decision`, not the
model's answer. The host declares `Intent`s and write contracts (`effect`, `id_arg`, `done`); a write tool with a
contract is not run for any other target, and `decision.text` is `render(items)` only when this run's own trace and
the daemon's E3 verdicts prove every intent, else `fallback`. Not covered: a write tool with no contract (treated as
a read), hosted tools, streaming, an action done in an earlier run, a tool result over 4,096 characters, and, without
an `operations` store (§21.3), running one `operation_id` twice. Handoffs, agents used as tools and MCP servers are
refused: their tools cannot be guarded.
"""

from __future__ import annotations

import asyncio
import copy
import dataclasses
import hashlib
import inspect
import json
import logging
import uuid
from collections.abc import Awaitable, Callable, Mapping, Sequence
from contextvars import ContextVar
from datetime import datetime, timezone
from functools import partial
from typing import Any

try:
    from agents import (
        Agent,
        FunctionTool,
        GuardrailFunctionOutput,
        OutputGuardrail,
        OutputGuardrailTripwireTriggered,
        RunConfig,
        RunContextWrapper,
        RunHooks,
        Runner,
        RunResult,
        SQLiteSession,
        Tool,
    )
    from agents.memory import Session
    from agents.run_config import CallModelData, ModelInputData

    # Internal to the tested openai-agents: the only way to see the exception a tool's failure handler turns to text.
    from agents.tool import resolve_function_tool_failure_error_function, set_function_tool_failure_error_function
    from agents.tool_context import ToolContext
except ImportError as e:  # pragma: no cover
    raise ImportError(
        "withsay.openai_agents needs the openai-agents extra: pip install 'withsay[openai-agents]'"
    ) from e

from ._proto import WithsayContradicted, WithsayError, WithsayIncomplete, WitnessResult
from ._sessions import SessionMap, session_key
from ._strike import astop_on_incomplete, check_policy, gated, injected_text, rewrite_withheld
from .claims import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_SCHEMA,
    report_completion_ack,
)
from .client import AsyncClient, Client, fail_open
from .protected import (
    FALLBACK,
    MIN_EVIDENCE,
    POLICY,
    POLICY_2,
    Decision,
    Intent,
    Item,
    OperationStore,
    _call,
    _daemon_contracts,
    _dump,
    _held,
    _load,
    _receipts,
    _uses_options,
    check_intents,
    daemon_name,
    decide,
    operation_of,
)
from .trace import TraceRecorder

TESTED_WITH = "openai-agents 0.27.0"
CAPABILITIES = frozenset({"send_back", "errata_inject"})
HARNESS = "openai-agents"
SDK_TOOL_ERROR = "An error occurred while running the tool."  # agents.tool.default_tool_error_function
_SERVER_MANAGED = ("conversation_id", "previous_response_id", "auto_previous_response_id")

Instructions = Callable[[RunContextWrapper[Any], Agent[Any]], Any]

_recorders: SessionMap[TraceRecorder] = SessionMap()  # per session label, accumulated across runs in this process
_last: SessionMap[WitnessResult] = SessionMap()
log = logging.getLogger("withsay")


def last_result(session: str, scope: str | None = None) -> WitnessResult | None:
    """The most recent gate result for a session label (the SDK `session.session_id` under `run_verified`)."""
    return _last.get(session_key(scope, session))


def close_session(session: str, scope: str | None = None) -> None:
    """Forget the trace and the last result of one session label."""
    _recorders.pop(session_key(scope, session), None)
    _last.pop(session_key(scope, session), None)


def clear_sessions() -> None:
    """Forget every session's trace and last result."""
    _recorders.clear()
    _last.clear()


def tool_error(ctx: RunContextWrapper[Any], err: Exception) -> str:
    """`@function_tool(failure_error_function=tool_error)`: the model and the trace see the real error."""
    return f"ERROR: {err}"


@dataclasses.dataclass
class _State:
    client: Client | AsyncClient
    session: str
    tiers: tuple[int, ...] = (0,)
    tools: dict[str, Any] | None = None
    strict: bool = False
    errata_scope: str = "session"
    on_exhausted: str = "allow"
    withheld: str | None = None
    withhold_context: bool = False
    on_incomplete: str | None = None
    turn: str | None = None
    final: bool = False  # last attempt of run_verified: the guardrail releases unless on_exhausted="raise"
    gated: Any = None  # the run context already witnessed this attempt (agent- and run-level guardrails may both run)
    root: Any = None  # the `context=` run_verified was given
    min_evidence: str | None = None
    rec: TraceRecorder | None = None  # a run's own recorder, held for its whole duration
    context: Mapping[str, Any] = dataclasses.field(default_factory=dict)  # more `witness` members, when set
    unseen: bool = False  # calls of this session were made where no recorder saw them
    scope: str | None = None  # the application's partition of session labels (§21.4)
    stand: Callable[[WitnessResult], bool] | None = None  # true: release this result, do not send it back

    @property
    def key(self) -> str:
        return session_key(self.scope, self.session)

    @property
    def recorder(self) -> TraceRecorder:
        if self.rec is not None:
            return self.rec
        rec = _recorders.setdefault(self.key, TraceRecorder())
        if self.unseen:
            rec.mark_partial()
        return rec


_current: ContextVar[_State | None] = ContextVar("withsay_openai_agents", default=None)


def _state(
    *,
    client: Client | AsyncClient | None = None,
    session: str | None = None,
    tiers: tuple[int, ...] = (0,),
    tools: dict[str, Any] | None = None,
    strict: bool = False,
    errata_scope: str = "session",
    on_exhausted: str = "allow",
    max_retries: int = 2,
    resumed: bool = False,
    withheld: str | None = None,
    withhold_context: bool = False,
    context_ok: bool = False,
    on_incomplete: str | None = None,
    min_evidence: str | None = None,
    scope: str | None = None,
) -> _State:
    """Validated §7.3 options. `max_retries` only matters to run_verified; `resumed` and `session` to unbound use."""
    check_policy(withheld)
    if withhold_context and not context_ok:
        raise ValueError("withhold_context is an option of run_verified: only its model-input filter can rewrite")
    if errata_scope not in ("session", "all"):
        raise ValueError('errata_scope must be "session" or "all"')
    if on_exhausted not in ("allow", "raise"):
        raise ValueError('on_exhausted must be "allow" or "raise"')
    if on_incomplete not in (None, "proceed", "stop"):
        raise ValueError('on_incomplete must be "proceed" or "stop"')
    if min_evidence not in (None, "E1", "E2", "E3", "E4"):
        raise ValueError('min_evidence must be "E1", "E2", "E3", "E4" or None')
    st = _State(client or Client(), session or "default", tiers, tools, strict, errata_scope, on_exhausted,
                withheld, withhold_context, on_incomplete, min_evidence=min_evidence, scope=scope)  # fmt: skip
    session_key(scope, "")  # a scope that cannot partition is refused here, not at the first call
    if resumed or session is None:  # earlier calls unseen, or every unlabelled conversation pooled in one trace
        st.unseen = True
        st.recorder.mark_partial()
    return st


def _check_hosted(rec: TraceRecorder, agent: Agent[Any]) -> None:
    """Hosted tools (WebSearchTool, FileSearchTool, CodeInterpreterTool, HostedMCPTool, ...) run server-side and
    never reach the hooks: an agent that has one cannot have a full trace."""
    if any(not isinstance(t, FunctionTool) for t in agent.tools):
        rec.mark_partial()


def _delegates(tool: Tool) -> bool:
    """`Agent.as_tool`: its result says the nested agent returned, not that the claimed effect happened."""
    return bool(getattr(tool, "_is_agent_tool", False))


class WithsayHooks(RunHooks[Any]):
    """Records every function-tool call into the session trace, then forwards each event to `inner`."""

    def __init__(self, inner: RunHooks[Any] | None = None, **options: Any) -> None:
        self.inner = inner
        self._own = _state(**options)

    def _rec(self) -> TraceRecorder:
        return (_current.get() or self._own).recorder

    async def on_tool_start(self, context: RunContextWrapper[Any], agent: Agent[Any], tool: Tool) -> None:
        call_id = getattr(context, "tool_call_id", None)
        if call_id is None:  # hosted/computer tools carry no call id: the trace is incomplete
            self._rec().mark_partial()
        else:
            self._rec().start(call_id, tool.name, getattr(context, "tool_arguments", None) or "{}")
            if _delegates(tool):  # the nested run's calls are not in this trace (§21.9)
                self._rec().mark_partial()
        if self.inner:
            await self.inner.on_tool_start(context, agent, tool)

    async def on_tool_end(self, context: RunContextWrapper[Any], agent: Agent[Any], tool: Tool, result: Any) -> None:
        call_id = getattr(context, "tool_call_id", None)
        if call_id is not None:
            if isinstance(result, str) and (result.startswith("ERROR:") or result == SDK_TOOL_ERROR):
                self._rec().end(call_id, error=result)
            else:
                self._rec().end(call_id, result=result, pending=_delegates(tool))
        if self.inner:
            await self.inner.on_tool_end(context, agent, tool, result)

    async def on_llm_start(
        self, context: RunContextWrapper[Any], agent: Agent[Any], system_prompt: str | None, input_items: list[Any]
    ) -> None:
        if self.inner:
            await self.inner.on_llm_start(context, agent, system_prompt, input_items)

    async def on_llm_end(self, context: RunContextWrapper[Any], agent: Agent[Any], response: Any) -> None:
        if self.inner:
            await self.inner.on_llm_end(context, agent, response)

    async def on_agent_start(self, context: Any, agent: Agent[Any]) -> None:
        _check_hosted(self._rec(), agent)
        if _current.get() is None:  # `run_verified` marks its own runs
            # shortcut: a run that raises never ends its mark: the label is evicted last, and closing it leaves its
            # next trace partial until it is closed again (§21.4).
            self._rec()._begin_run(id(context.usage))
        if self.inner:
            await self.inner.on_agent_start(context, agent)

    async def on_agent_end(self, context: Any, agent: Agent[Any], output: Any) -> None:
        if _current.get() is None:
            self._rec()._end_run(id(context.usage))
        if self.inner:  # Python fires this before the output guardrails: it does not mean "accepted"
            await self.inner.on_agent_end(context, agent, output)

    async def on_handoff(self, context: RunContextWrapper[Any], from_agent: Agent[Any], to_agent: Agent[Any]) -> None:
        if self.inner:
            await self.inner.on_handoff(context, from_agent, to_agent)


async def _why(client: Client | AsyncClient, result: WitnessResult, on_incomplete: str | None) -> str:
    """Why the answer is held under `on_incomplete="stop"`: the guard's unresolved reasons; empty otherwise."""
    stop = bool(result.unresolved) and await astop_on_incomplete(client, on_incomplete)
    return "; ".join(result.unresolved) if stop else ""


async def _gate(st: _State, ctx: RunContextWrapper[Any], output: Any) -> GuardrailFunctionOutput:
    if ctx is not None and st.gated is ctx:  # per context: a nested run's check does not use up this run's
        return GuardrailFunctionOutput(output_info=None, tripwire_triggered=False)
    st.gated = ctx  # set before the first await: sibling guardrails of this attempt then pass
    try:
        result: WitnessResult = await _call(
            st.client, "witness", text=output if isinstance(output, str) else str(output),
            trace=st.recorder.snapshot(), tools=st.tools, harness=HARNESS, session=st.session, turn=st.turn,
            tiers=st.tiers, **({"min_evidence": st.min_evidence} if st.min_evidence else {}), **st.context,
        )  # fmt: skip
    except WithsayError as e:
        _last.pop(st.key, None)  # an earlier result must not be read as this answer's; before a strict raise
        fail_open(e, strict=st.strict)
        return GuardrailFunctionOutput(output_info=None, tripwire_triggered=False)
    _last[st.key] = result = gated(result, st.withheld)
    if why := await _why(st.client, result, st.on_incomplete):
        if result.instruction is None:
            result = dataclasses.replace(
                result,
                instruction=f"the check of this answer was cut or unavailable: {why}; "
                "it is held until the check completes",
            )
        _last[st.key] = result
    trip = result.instruction is not None and (not st.final or st.on_exhausted == "raise" or bool(why))
    trip = trip and not (st.stand is not None and st.stand(result))
    return GuardrailFunctionOutput(output_info=result, tripwire_triggered=trip)


def withsay_guardrail(**options: Any) -> OutputGuardrail[Any]:
    """Output guardrail that witnesses the final answer; its `output_info` is the `WitnessResult`.

    Under `run_verified` the run's options apply; otherwise these options do, and it trips on every
    contradiction (catch `OutputGuardrailTripwireTriggered` and send `output_info.instruction` back).
    """
    own = _state(**options)

    async def withsay(ctx: RunContextWrapper[Any], agent: Agent[Any], output: Any) -> GuardrailFunctionOutput:
        st = _current.get()
        if st is None:
            own.gated = None  # unbound: every run is its own attempt
            st = own
        _check_hosted(st.recorder, agent)
        return await _gate(st, ctx, output)

    return OutputGuardrail(guardrail_function=withsay, name="withsay")


def with_errata(instructions: str | Instructions | None, **options: Any) -> Callable[..., Awaitable[str]]:
    """Dynamic `instructions`: the base prompt plus the active errata, fetched before every model call."""
    own = _state(**options)

    async def build(ctx: RunContextWrapper[Any], agent: Agent[Any]) -> str:
        base = instructions(ctx, agent) if callable(instructions) else instructions
        if inspect.isawaitable(base):
            base = await base
        base = base or ""
        st = _current.get() or own
        try:
            errata = await _call(st.client, "errata", st.session if st.errata_scope == "session" else None)
        except WithsayError as e:
            fail_open(e, strict=st.strict)
            return str(base)
        notice = injected_text(errata, st.withheld)
        return f"{base}\n\n{notice}" if notice else str(base)

    return build


def _context_filter(st: _State, inner: Any) -> Any:
    """`call_model_input_filter`: `inner` first (if any), then the placeholder over withheld spans, in copies."""

    async def filt(data: CallModelData[Any]) -> ModelInputData:
        md = data.model_data
        if inner is not None:
            md = inner(data)
            md = await md if inspect.isawaitable(md) else md
        items = [_copy_item(i) for i in md.input]
        holder: dict[str, Any] = {"instructions": md.instructions}
        slots: list[tuple[dict[str, Any], str]] = [(holder, "instructions")] if md.instructions else []
        for it in (i for i in items if isinstance(i, dict)):
            slots += [(it, k) for k in ("output", "content") if isinstance(it.get(k), str)]
            if isinstance(it.get("content"), list):
                slots += [(b, "text") for b in it["content"] if isinstance(b, dict) and isinstance(b.get("text"), str)]
        texts = [box[key] for box, key in slots]
        try:
            hits = await _call(st.client, "scan", texts, session=st.session, site="context") if texts else ()
        except WithsayError as e:
            fail_open(e, strict=st.strict)
            return md
        if not hits:
            return md
        for (box, key), text in zip(slots, rewrite_withheld(texts, hits), strict=True):
            box[key] = text
        return dataclasses.replace(md, input=items, instructions=holder["instructions"])

    return filt


def _copy_item(item: Any) -> Any:
    """A copy of an input item with its `content` blocks copied, so a rewrite never reaches the session."""
    if not isinstance(item, dict):
        return item
    out = dict(item)
    if isinstance(out.get("content"), list):
        out["content"] = [dict(b) if isinstance(b, dict) else b for b in out["content"]]
    return out


async def _ack(ctx: Any, args: str) -> str:
    # Only acknowledges: the guardrail reads this call's arguments from the trace.
    try:
        return report_completion_ack(json.loads(args))
    except ValueError:
        return report_completion_ack(None)


report_completion = FunctionTool(
    name=REPORT_COMPLETION_NAME,
    description=REPORT_COMPLETION_DESCRIPTION,
    params_json_schema=copy.deepcopy(REPORT_COMPLETION_SCHEMA),
    on_invoke_tool=_ack,
    strict_json_schema=False,  # optional properties (id, count, ...) are not allowed in strict mode
)

_BOUND = withsay_guardrail()  # it reads the state run_verified binds


async def _run_level(ctx: RunContextWrapper[Any], agent: Agent[Any], output: Any) -> GuardrailFunctionOutput:
    """The guardrail run_verified puts in its `run_config`. A nested run that inherits that config (`Agent.as_tool`)
    runs on a tool's context: its answer is a tool result, not the answer to check."""
    st = _current.get()
    if st is not None and isinstance(ctx, ToolContext) and ctx is not st.root:
        return GuardrailFunctionOutput(output_info=None, tripwire_triggered=False)
    return await _BOUND.guardrail_function(ctx, agent, output)  # type: ignore[no-any-return, misc]


_RUN_GUARD: OutputGuardrail[Any] = OutputGuardrail(guardrail_function=_run_level, name="withsay")


async def _session_recorder(key: str, session: Session) -> TraceRecorder:
    """The recorder `key` accumulates across runs, made on first use: partial when the session already has history
    from before it, or an earlier recorder of the label was evicted."""
    rec = _recorders.get(key)
    if rec is not None:
        return rec
    history = True  # a read that fails does not say there is none
    try:
        history = bool(await session.get_items(limit=1))
    finally:  # stored only now: a run that finds it must find the answer in it
        rec = _recorders.setdefault(key, TraceRecorder())
        if history:
            rec.mark_partial()
    return rec


async def run_verified(
    agent: Agent[Any],
    input: str | list[Any],
    *,
    session: Session | None = None,
    hooks: RunHooks[Any] | None = None,
    run_config: RunConfig | None = None,
    client: Client | AsyncClient | None = None,
    tiers: tuple[int, ...] = (0,),
    max_retries: int = 2,
    on_exhausted: str = "allow",
    strict: bool = False,
    errata_scope: str = "session",
    tools: dict[str, Any] | None = None,
    withheld: str | None = None,
    withhold_context: bool = False,
    on_incomplete: str | None = None,
    min_evidence: str | None = None,
    scope: str | None = None,
    _recorder: TraceRecorder | None = None,
    _context: Mapping[str, Any] | None = None,
    _stand: Callable[[WitnessResult], bool] | None = None,
    **runner_kwargs: Any,
) -> RunResult:
    """`Runner.run` with the withsay gate and a bounded send-back loop (§7.3).

    `session` must be a local `Session` (an in-memory `SQLiteSession` is created when omitted); its
    `session_id` is the withsay session. Remaining keyword arguments go to `Runner.run`. On exhaustion the
    last answer is released (`on_exhausted="allow"`, the erratum stays active) or `WithsayContradicted` is
    raised (`"raise"`); an answer held by `on_incomplete="stop"` raises `WithsayIncomplete`
    instead. The last result is `last_result(session.session_id)`. `scope` partitions session labels inside this
    process (§21.4); pass it to `last_result` and `close_session` too.
    """
    if bad := [k for k in _SERVER_MANAGED if runner_kwargs.get(k)]:
        raise ValueError(f"run_verified needs a local Session; {bad[0]} keeps rejected answers server-side")
    if session is None:
        session = SQLiteSession(uuid.uuid4().hex)
    st = _state(client=client, session=session.session_id, tiers=tiers, tools=tools, strict=strict,
                errata_scope=errata_scope, on_exhausted=on_exhausted, withheld=withheld,
                withhold_context=withhold_context, context_ok=True, on_incomplete=on_incomplete,
                min_evidence=min_evidence, scope=scope)  # fmt: skip
    st.turn = uuid.uuid4().hex
    st.rec = _recorder if _recorder is not None else await _session_recorder(st.key, session)
    st.context, st.stand, st.root = _context or {}, _stand, runner_kwargs.get("context")
    cfg = run_config or RunConfig()
    cfg = dataclasses.replace(cfg, output_guardrails=[*(cfg.output_guardrails or []), _RUN_GUARD])
    if withhold_context:
        cfg = dataclasses.replace(cfg, call_model_input_filter=_context_filter(st, cfg.call_model_input_filter))
    run_hooks = hooks if isinstance(hooks, WithsayHooks) else WithsayHooks(hooks)
    token, run = _current.set(st), object()
    st.rec._begin_run(run)
    try:
        for attempt in range(max_retries + 1):
            st.final, st.gated = attempt == max_retries, None
            try:
                return await Runner.run(agent, input, session=session, hooks=run_hooks, run_config=cfg,
                                        **runner_kwargs)  # fmt: skip
            except OutputGuardrailTripwireTriggered as e:
                result = e.guardrail_result.output.output_info
                if not isinstance(result, WitnessResult) or result.instruction is None:
                    raise  # another guardrail tripped
                if st.final:
                    if why := await _why(st.client, result, on_incomplete):
                        raise WithsayIncomplete(why) from e
                    raise WithsayContradicted(result) from e
                input = result.instruction  # the session already holds this attempt's tool calls
    finally:
        st.rec._end_run(run)
        _current.reset(token)
    raise AssertionError("unreachable")  # pragma: no cover


_NEEDED = ("tool_contracts", "min_evidence", "evidence_levels")
_REFUSAL = "ERROR: withsay: this target is not authorised for the operation"
_REFUSAL_PARAMS = "ERROR: withsay: these arguments are not the approved ones for the operation"


def _unique(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    out = dict(pairs)
    if len(out) != len(pairs):  # parsers differ in which duplicate key wins
        raise ValueError("duplicate key")
    return out


def _same_json(a: Any, b: Any) -> bool:
    """JSON equality: numbers as parsed, and a boolean is not a number."""
    if isinstance(a, bool) or isinstance(b, bool):
        return a is b
    if isinstance(a, dict) or isinstance(b, Mapping):
        return (isinstance(a, dict) and isinstance(b, Mapping) and a.keys() == b.keys()
                and all(_same_json(v, b[k]) for k, v in a.items()))  # fmt: skip
    if isinstance(a, list) or isinstance(b, (list, tuple)):
        return (isinstance(a, list) and isinstance(b, (list, tuple)) and len(a) == len(b)
                and all(map(_same_json, a, b)))  # fmt: skip
    return bool(a == b)


def _is_timeout(err: BaseException) -> bool:
    """`TimeoutError`, or a library's own (`ReadTimeout`, `TimeoutException`, ...)."""
    return any("Timeout" in c.__name__ for c in type(err).__mro__)


def _noting_timeouts(tool: FunctionTool, note: Callable[[str], None]) -> Callable[[Any, str], Awaitable[Any]]:
    """`tool.on_invoke_tool` that reports the call id of a call that got no reply, however it ended: the tool raised
    a timeout, its failure handler turned that into text, or the SDK's own `timeout` cancelled it."""
    handler = resolve_function_tool_failure_error_function(tool)
    if handler is not None:

        def noting(ctx: Any, err: Exception) -> Any:
            if _is_timeout(err):
                note(ctx.tool_call_id)
            return handler(ctx, err)

        tool = set_function_tool_failure_error_function(dataclasses.replace(tool), noting)

    async def invoke(ctx: Any, raw: str) -> Any:
        try:
            return await tool.on_invoke_tool(ctx, raw)
        except BaseException as e:
            if isinstance(e, asyncio.CancelledError) or _is_timeout(e):
                note(ctx.tool_call_id)
            raise

    return invoke


def _guard(
    tool: FunctionTool,
    id_arg: str,
    idempotency_arg: str | None,
    targets: Mapping[str, Intent],
    refused: list[tuple[str, str]],
    mismatched: list[str],
    note: Callable[[str], None] | None,
) -> FunctionTool:
    """`tool` that runs only when `id_arg` is a string naming one of `targets` and, where its intent has `params`,
    the other arguments are those. `idempotency_arg` is set to the intent's operation id."""
    call = tool.on_invoke_tool if note is None else _noting_timeouts(tool, note)

    async def guarded(ctx: Any, raw: str) -> Any:
        try:
            args = json.loads(raw, object_pairs_hook=_unique)
            value = args[id_arg]
        except (ValueError, TypeError, KeyError, RecursionError):
            value = None
        intent = targets.get(value) if isinstance(value, str) else None
        if intent is None:
            refused.append((tool.name, value if isinstance(value, str) else json.dumps(value)))
            return _REFUSAL
        if intent.params is not None:
            given = {k: v for k, v in args.items() if k not in (id_arg, idempotency_arg)}
            if not _same_json(given, intent.params):
                mismatched.append(tool.name)
                return _REFUSAL_PARAMS
        if idempotency_arg is not None:
            raw = json.dumps({**args, idempotency_arg: intent.operation_id})
        return await call(ctx, raw)

    return dataclasses.replace(tool, on_invoke_tool=guarded)


def _guarded_agent(
    agent: Agent[Any],
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    refused: list[tuple[str, str]],
    mismatched: list[str],
    note: Callable[[str], None] | None,
) -> Agent[Any]:
    """A clone of `agent` whose write tools are guarded; `ValueError` when a tool could get past the guard."""
    if agent.handoffs:
        raise ValueError("run_protected does not cover handoff agents yet")
    if agent.mcp_servers:
        raise ValueError("run_protected does not cover MCP servers yet: their tools cannot be guarded")
    if any(getattr(t, "_is_agent_tool", False) for t in agent.tools):
        raise ValueError("run_protected does not cover agents used as tools yet")
    for t in agent.tools:  # the daemon would read its call as the contracted tool's, and it is not guarded as that tool
        if isinstance(t, FunctionTool) and (short := daemon_name(t.name)) != t.name and short in contracts:
            raise ValueError(f"tool {t.name!r} is {short!r} to the daemon, which has a contract: rename one of them")
    tools = list(agent.tools)
    for name, contract in contracts.items():
        if contract.get("effect") != "write":
            continue
        found = [n for n, t in enumerate(tools) if t.name == name]
        if len(found) != 1 or not isinstance(tools[found[0]], FunctionTool):
            raise ValueError(f"write contract {name!r} must name exactly one FunctionTool of the agent")
        tool = tools[found[0]]
        assert isinstance(tool, FunctionTool)
        targets = {i.target: i for i in intents if i.tool == name}
        tools[found[0]] = _guard(tool, contract["id_arg"], contract.get("idempotency_arg"), targets, refused,
                                 mismatched, note)  # fmt: skip
    return agent.clone(tools=tools)


def _blocked(intents: Sequence[Intent], reason: str, fallback: str, evidence: str, policy: str) -> Decision:
    """A hold made before the model ran."""
    items = tuple(Item(i, "not_attempted", (reason,), None, None) for i in intents)
    digest = hashlib.sha256(fallback.encode()).hexdigest()
    return Decision("hold", (reason,), fallback, items, None, None, policy, digest, evidence)


def _check_options(
    agent: Agent[Any],
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    evidence: str,
    classify: str,
    operations: OperationStore | None,
    assurance: str,
) -> None:
    """`ValueError` for the options of §21.2 and §21.3, before anything runs."""
    if evidence not in ("observational", "receipt_required"):
        raise ValueError('evidence must be "observational" or "receipt_required"')
    if classify not in ("declared", "all"):
        raise ValueError('classify must be "declared" or "all"')
    if assurance not in ("standard", "high"):
        raise ValueError('assurance must be "standard" or "high"')
    if assurance == "high":
        missing = [name for name, ok in (
            ('classify="all"', classify == "all"),
            ('evidence="receipt_required"', evidence == "receipt_required"),
            ("operations", operations is not None),
            ("params on every intent", all(i.params is not None for i in intents)),
        ) if not ok]  # fmt: skip
        if missing:
            raise ValueError(f'assurance="high" needs {", ".join(missing)}')
    if classify == "all" and (undeclared := [
        t.name for t in agent.tools
        if t.name != REPORT_COMPLETION_NAME and contracts.get(t.name, {}).get("effect") not in ("read", "write")
    ]):  # fmt: skip
        raise ValueError(f'classify="all" needs effect "read" or "write" for every tool; not: {", ".join(undeclared)}')
    if operations is not None and len({i.operation_id for i in intents}) != len(intents):
        raise ValueError("with an operation store every intent needs its own operation_id")


def _final(decision: Decision) -> bool:
    """Whether the run of these operations is over: nothing in it may still happen."""
    open_item = any(i.state in ("pending", "unknown") for i in decision.items)
    return decision.status in ("deliver", "corrected") or (decision.status == "hold" and not open_item)


def _finish(operations: OperationStore, intents: Sequence[Intent], decision: Decision) -> None:
    if not _final(decision):
        return
    text = _dump(decision)
    for i in intents:
        try:
            operations.finish(i.operation_id, i.digest, text)
        except Exception as e:  # the decision stands; the operation stays in flight, so it does not run again
            log.warning("withsay: could not record operation %r as done: %s", i.operation_id, e)


def _begin(
    operations: OperationStore, intents: Sequence[Intent], blocked: Callable[[str], Decision]
) -> Decision | None:
    """None when every operation is new and the run may start; else the decision to return without running."""
    states = [(i, operations.begin(i.operation_id, i.digest)) for i in intents]
    found = {state for _, state in states}
    if found == {"new"}:
        return None
    if found == {"done"}:
        stored = {operations.get(i.operation_id) for i in intents}
        if len(stored) == 1 and (text := stored.pop()) is not None:
            decision = _load(text)
            if sorted(i.intent.digest for i in decision.items) == sorted(i.digest for i in intents):
                return decision
    if "in_flight" in found and "conflict" not in found:
        return dataclasses.replace(blocked("operation_in_flight"), status="pending")
    # Also a mix of done and new: the run would repeat what is done.
    held = blocked("operation_conflict")
    _finish(operations, [i for i, state in states if state == "new"], held)
    return held


async def run_protected(
    agent: Agent[Any],
    input: str | list[Any],
    *,
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    render: Callable[[tuple[Item, ...]], str],
    fallback: str = FALLBACK,
    session: Session | None = None,
    client: Client | AsyncClient | None = None,
    max_retries: int = 2,
    run_config: RunConfig | None = None,
    hooks: RunHooks[Any] | None = None,
    evidence: str = "observational",
    classify: str = "declared",
    operations: OperationStore | None = None,
    assurance: str = "standard",
    scope: str | None = None,
    **runner_kwargs: Any,
) -> Decision:
    """`run_verified` behind a delivery decision (§20.2): show `decision.text` and nothing else the model said.
    `evidence="receipt_required"` (§21.2) delivers only when every verdict was recorded and signed for this run; a
    hold with `recording_failed` is settled with `withsay.protected.reconcile_evidence`, without running again.

    The options of §21.3, each off by default: an intent's `params` and a contract's `idempotency_arg` bind the
    write's arguments; `classify="all"` wants every tool declared "read" or "write"; `operations` runs an operation id
    once (a finished one returns its stored decision, `replayed=True`); a contract's `status` lets
    `resolve_pending` settle a pending or lost write; `assurance="high"` requires all of the first four.

    With any of these options, an answer is not sent back to the model while a write is neither proved nor known to
    have failed: the decision holds it instead. Without them the send-back is `run_verified`'s, and a model told that
    a timed-out write failed may write again.

    `ValueError` for options under which the gate could not hold. An error that is not a `WithsayError` (the model,
    a tool that raises without a failure handler, `max_turns`) propagates, and nothing is to be delivered.
    """
    contracts = {k: dict(v) if isinstance(v, Mapping) else v for k, v in contracts.items()}
    intents = tuple(intents)
    check_intents(intents, contracts)
    _check_options(agent, intents, contracts, evidence, classify, operations, assurance)
    if not isinstance(input, (str, list)):  # a RunState resumes calls with the tools it was stopped with
        raise ValueError("run_protected takes a string or a list of input items")
    if bad := [k for k in _SERVER_MANAGED if runner_kwargs.get(k)]:  # `run_verified`'s, before an operation begins
        raise ValueError(f"run_verified needs a local Session; {bad[0]} keeps rejected answers server-side")
    check_policy(runner_kwargs.get("withheld"))
    session_key(scope, "")
    opted = (evidence != "observational" or classify == "all" or operations is not None or assurance == "high"
             or _uses_options(intents, contracts))  # fmt: skip
    policy = POLICY_2 if opted else POLICY
    refused: list[tuple[str, str]] = []
    mismatched: list[str] = []
    recorder = TraceRecorder()  # this run's alone: no earlier success can stand in for one of its calls
    clone = _guarded_agent(agent, intents, contracts, refused, mismatched, recorder.mark_ambiguous if opted else None)
    client = client or Client()
    blocked = partial(_blocked, intents, fallback=fallback, evidence=evidence, policy=policy)
    try:
        have = (await _call(client, "health")).get("capabilities") or []
    except WithsayError as e:
        log.warning("withsay: %s; the answer is held", e)
        return dataclasses.replace(blocked("witness_unavailable"), retry_after_ms=e.retry_after_ms)
    needed = (*_NEEDED, "receipt_required") if evidence == "receipt_required" else _NEEDED
    if missing := [c for c in needed if c not in have]:
        log.warning("withsay: the daemon lacks %s; the answer is held", ", ".join(missing))
        return blocked("capability_missing")

    # Taken before the run writes to the session, so that its own items do not count as unrecorded history.
    key = session_key(scope, "default" if session is None else session.session_id or "default")
    shared = None if session is None else await _session_recorder(key, session)
    session = session if session is not None else SQLiteSession(uuid.uuid4().hex)
    label = session.session_id or "default"  # what `run_verified` sends to `witness`
    started_at = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")  # as the daemon writes it
    context = {} if evidence == "observational" else {"evidence": evidence, "operation": operation_of(intents)}
    tools = _daemon_contracts(contracts, have)
    if operations is not None and (stored := _begin(operations, intents, blocked)) is not None:
        return stored

    def may_have_written(result: WitnessResult) -> bool:
        """Whether a write is neither proved nor known to have failed: asking the model to fix its answer then invites
        it to write again, so the result goes to `decide` as it is (§21.3)."""
        made = decide(intents, contracts, recorder.snapshot(), result, render=lambda _: "", refused=refused)
        return any(i.state in ("pending", "unknown") for i in made.items)

    async def decision(result: WitnessResult | None, **kwargs: Any) -> Decision:
        receipts = None if evidence == "observational" else await _receipts(client, result)
        made = decide(intents, contracts, recorder.snapshot(), result, render=render, fallback=fallback,
                      refused=refused, evidence=evidence, receipts=receipts, started_at=started_at,
                      session=label, **kwargs)  # fmt: skip
        made = _held(dataclasses.replace(made, policy=policy), {"params_not_authorized"} if mismatched else set(),
                     fallback)  # fmt: skip
        return made

    async def settled(result: WitnessResult | None, *, unresolved: bool = False, **kwargs: Any) -> Decision:
        made = await decision(result, **kwargs)
        made = _held(made, {"check_incomplete"} if unresolved else set(), fallback)
        if operations is not None:
            _finish(operations, intents, made)
        return made

    running = object()
    if shared is not None:
        shared._begin_run(running)
    try:
        run = await run_verified(
            clone, input, session=session, client=client, hooks=hooks, run_config=run_config,
            max_retries=max_retries, tools=tools, strict=True, on_exhausted="raise", on_incomplete="stop",
            min_evidence=MIN_EVIDENCE, scope=scope, _recorder=recorder, _context=context,
            _stand=may_have_written if opted else None, **runner_kwargs,
        )  # fmt: skip
    except WithsayContradicted as e:
        return await settled(e.result, exhausted=True)
    except WithsayIncomplete as e:
        tripped = getattr(e.__cause__, "guardrail_result", None)
        return await settled(tripped.output.output_info if tripped else None, unresolved=True)
    except WithsayError as e:
        log.warning("withsay: %s; the answer is held", e)
        return dataclasses.replace(await settled(None), retry_after_ms=e.retry_after_ms)
    finally:
        if shared is not None:  # a later `run_verified` turn must know these calls were made, however this run ended
            shared._absorb(recorder)
            shared._end_run(running)
    # The gate's result of this run only; none when the run stopped before the guardrail (a tool awaiting approval).
    seen = [g.output.output_info for g in run.output_guardrail_results if g.guardrail.get_name() == "withsay"]
    result = next((r for r in seen if isinstance(r, WitnessResult)), None)
    final = None if run.final_output is None else str(run.final_output)
    return await settled(result, candidate=final)


__all__ = [
    "CAPABILITIES",
    "HARNESS",
    "SDK_TOOL_ERROR",
    "TESTED_WITH",
    "WithsayHooks",
    "clear_sessions",
    "close_session",
    "last_result",
    "report_completion",
    "run_protected",
    "run_verified",
    "tool_error",
    "with_errata",
    "withsay_guardrail",
]
