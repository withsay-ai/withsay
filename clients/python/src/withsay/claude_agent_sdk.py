"""Claude Agent SDK adapter (frameworks.md §8.2): the Claude Code Stop gate as in-process hook callbacks.

    options = ClaudeAgentOptions(
        hooks=withsay_hooks(),
        mcp_servers={"withsay": report_completion_server()},
        allowed_tools=["mcp__withsay__report_completion"],
    )

Checked against claude-agent-sdk 0.2.191 (bundled CLI 2.1.341). The notes' unverified items, confirmed in
the installed source:
- PreToolUse refusal: `hookSpecificOutput.permissionDecision: "deny"` with `permissionDecisionReason`
  (`PreToolUseHookSpecificOutput`). The deny behaviour itself lives in the CLI binary (doc-only).
- PostToolUseFailure carries the error text in `error: str` (`PostToolUseFailureHookInput`).
- `tool(name, description, input_schema, annotations)` accepts a full JSON Schema dict, and
  `create_sdk_mcp_server(name, version, tools)` returns `McpSdkServerConfig`; a handler returns
  `{"content": [{"type": "text", "text": ...}]}`.
Python has no SessionStart/PostCompact events: errata are injected on UserPromptSubmit, and after a
PreCompact on the next PostToolUse. A resumed session cannot be detected, so pass `resumed=True`.

Withheld content (`withsay.unlearn`): `withheld="block" | "report" | "off" | None` sets what a Stop or SubagentStop
whose message repeats withheld content does (`None` acts as "block"; "off" also drops the notices injected beside
the errata). `withhold_context=True` is refused with `ValueError`: no hook of this SDK can rewrite the context a model
reads (PreCompact cannot inject or edit), so the adapter does not pretend to. A `write_tools` call whose text holds
withheld content is denied too ("report" records the hit and lets it run; "off" sends no scan; frameworks.md §21.10).

`on_incomplete="proceed" | "stop"` (default "proceed", or "stop" when the daemon reports `profile: strict`; an explicit
argument wins): under "stop", a Stop whose `WitnessResult.unresolved` is not
empty (the guard was cut or did not run in full) is blocked as a contradicted one is, with "the check of this answer
was cut or unavailable: <why>; it is held until the check completes", while retries remain. After them the hook raises
`WithsayIncomplete`; the CLI decides what a hook error does, so this adapter cannot promise the answer is held. A
streamed answer has already left when the check returns: the Stop hook runs after the final message.
"""

from __future__ import annotations

import asyncio
import inspect
import uuid
from typing import Any, cast

try:
    from claude_agent_sdk import HookMatcher, ToolAnnotations, create_sdk_mcp_server, tool
    from claude_agent_sdk.types import HookContext, HookEvent, HookInput, HookJSONOutput, McpSdkServerConfig
except ImportError as e:  # pragma: no cover
    raise ImportError(
        "withsay.claude_agent_sdk needs the claude-agent-sdk extra: pip install 'withsay[claude-agent-sdk]'"
    ) from e

from . import __version__
from ._proto import WithsayError, WithsayIncomplete, WitnessResult
from ._sessions import SessionMap, session_key
from ._strike import astop_on_incomplete, check_policy, gated, injected_text
from ._writes import ascan_write
from .claims import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_SCHEMA,
    report_completion_ack,
)
from .client import AsyncClient, Client, fail_open
from .trace import TraceRecorder

TESTED_WITH = "claude-agent-sdk 0.2.191 (CLI 2.1.341)"
CAPABILITIES = frozenset({"send_back", "errata_inject", "writeback"})
HARNESS = "claude-agent-sdk"

_last: SessionMap[WitnessResult] = SessionMap()


def last_result(session_id: str, scope: str | None = None) -> WitnessResult | None:
    """The most recent gate result for a session, from any hooks built in this process."""
    return _last.get(session_key(scope, session_id))


@tool(
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_SCHEMA,
    annotations=ToolAnnotations(readOnlyHint=True),
)
async def report_completion(args: dict[str, Any]) -> dict[str, Any]:
    # Only acknowledges: the Stop hook reads this call's arguments from the trace.
    return {"content": [{"type": "text", "text": report_completion_ack(args)}]}


def report_completion_server() -> McpSdkServerConfig:
    """SDK MCP server named "withsay"; the model sees the tool as `mcp__withsay__report_completion`."""
    return create_sdk_mcp_server("withsay", version=__version__, tools=[report_completion])


def withsay_hooks(
    *,
    resumed: bool = False,
    tiers: tuple[int, ...] = (0, 1),
    client: Client | AsyncClient | None = None,
    session: str | None = None,
    max_retries: int = 2,
    on_exhausted: str = "allow",
    strict: bool = False,
    errata_scope: str = "session",
    tools: dict[str, str] | None = None,
    write_tools: tuple[str, ...] = ("Write", "Edit"),
    write_args: tuple[str, ...] = ("content", "new_string"),
    withheld: str | None = None,
    withhold_context: bool = False,
    on_incomplete: str | None = None,
    scope: str | None = None,
) -> dict[HookEvent, list[HookMatcher]]:
    """Value for `ClaudeAgentOptions(hooks=...)`. Options as in frameworks.md §7.3."""
    check_policy(withheld)
    session_key(scope, "")  # refuse here a scope that cannot partition
    if withhold_context:
        raise ValueError("withhold_context: no Claude Agent SDK hook can rewrite the context a model reads")
    if on_exhausted != "allow":
        raise ValueError('on_exhausted must be "allow": a Claude Agent SDK hook cannot raise into the caller')
    if errata_scope not in ("session", "all"):
        raise ValueError('errata_scope must be "session" or "all"')
    if on_incomplete not in (None, "proceed", "stop"):
        raise ValueError('on_incomplete must be "proceed" or "stop"')
    # 5 s: the default tiers include tier-1 probes (up to 1.5 s) before recording.
    h = _Hooks(client or Client(timeout=5.0), resumed, tiers, session, max_retries, strict, errata_scope,
               tools, write_tools, write_args, withheld, on_incomplete, scope)  # fmt: skip
    return {
        "UserPromptSubmit": [HookMatcher(hooks=[h.user_prompt_submit])],
        "PreToolUse": [HookMatcher(hooks=[h.pre_tool_use])],
        "PostToolUse": [HookMatcher(hooks=[h.post_tool_use])],
        "PostToolUseFailure": [HookMatcher(hooks=[h.post_tool_use_failure])],
        "PreCompact": [HookMatcher(hooks=[h.pre_compact])],
        "Stop": [HookMatcher(hooks=[h.stop])],
        "SubagentStop": [HookMatcher(hooks=[h.stop])],
    }


_DELEGATION = ("Agent", "Task")  # the tool that runs a subagent, by its current and its earlier name


def _is_report(tool_name: str) -> bool:
    return tool_name == REPORT_COMPLETION_NAME or tool_name.endswith("__" + REPORT_COMPLETION_NAME)


class _Hooks:
    def __init__(
        self,
        client: Client | AsyncClient,
        resumed: bool,
        tiers: tuple[int, ...],
        session: str | None,
        max_retries: int,
        strict: bool,
        errata_scope: str,
        tools: dict[str, str] | None,
        write_tools: tuple[str, ...],
        write_args: tuple[str, ...],
        withheld: str | None,
        on_incomplete: str | None,
        scope: str | None,
    ) -> None:
        self.scope = scope  # the application's partition of session labels (§21.4)
        self.withheld, self.on_incomplete = withheld, on_incomplete
        self.client, self.resumed, self.tiers, self.session = client, resumed, tiers, session
        self.max_retries, self.strict, self.errata_scope, self.tools = max_retries, strict, errata_scope, tools
        self.write_tools, self.write_args = write_tools, write_args
        self.recorders: SessionMap[TraceRecorder] = SessionMap()
        self.injected: dict[str, str] = {}  # last errata text injected, per session
        self.compacted: set[str] = set()  # sessions with a PreCompact since the last injection
        self.retries: dict[tuple[str, str, str | None], int] = {}
        self.prompts: dict[str, int] = {}  # prompts seen per session: the turn key when prompt_id is absent

    async def _call(self, method: str, *args: Any, **kwargs: Any) -> Any:
        fn = getattr(self.client, method)
        if inspect.iscoroutinefunction(fn):
            return await fn(*args, **kwargs)
        return await asyncio.to_thread(fn, *args, **kwargs)

    def _sid(self, d: dict[str, Any]) -> str:
        return self.session or str(d.get("session_id") or "")

    def _scope(self, sid: str) -> str | None:
        return sid if self.errata_scope == "session" else None

    def _recorder(self, sid: str) -> TraceRecorder:
        key = session_key(self.scope, sid)
        rec = self.recorders.get(key)
        if rec is None:
            new = TraceRecorder()
            if self.resumed:
                new.mark_partial()
            rec = self.recorders.setdefault(key, new)  # two threads must get the same recorder
        return rec

    async def _errata(self, sid: str, event: str, *, snapshot: bool = False, force: bool = False) -> HookJSONOutput:
        try:
            text = injected_text(await self._call("errata", self._scope(sid), snapshot=snapshot), self.withheld)
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return {}
        if not text or (text == self.injected.get(sid) and not force):
            self.injected[sid] = text
            return {}
        self.injected[sid] = text
        return cast(HookJSONOutput, {"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}})

    async def user_prompt_submit(self, input: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        sid = self._sid(cast(dict[str, Any], input))
        first = session_key(self.scope, sid) not in self.recorders
        # shortcut: a turn that never reaches Stop keeps its mark: the label is evicted last, and closing it leaves
        # its next trace partial until it is closed again (§21.4).
        self._recorder(sid)._begin_run(id(self))
        self.prompts[sid] = self.prompts.get(sid, 0) + 1
        force = sid in self.compacted
        self.compacted.discard(sid)
        return await self._errata(sid, "UserPromptSubmit", snapshot=first, force=force)

    async def pre_tool_use(self, input: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        d = cast(dict[str, Any], input)
        sid, name, args = self._sid(d), str(d.get("tool_name")), d.get("tool_input") or {}
        call_id = tool_use_id or d.get("tool_use_id") or uuid.uuid4().hex
        rec = self._recorder(sid)
        rec.start(call_id, name, args, agent=d.get("agent_id"))
        text = next((args[k] for k in self.write_args if isinstance(args.get(k), str)), None)
        if name not in self.write_tools or not text:
            return {}
        try:
            hit = await self._call("reasserts", text, self._scope(sid))
        except WithsayError as e:
            fail_open(e, strict=self.strict)
            return {}
        notice = (
            hit.text
            if hit is not None
            else await ascan_write(
                self.client, text, sid, withheld=self.withheld, on_incomplete=self.on_incomplete, strict=self.strict
            )
        )
        if notice is None:
            return {}
        rec.end(call_id, error=notice)  # refused: the write never happened
        return cast(HookJSONOutput, {"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": notice,
        }})  # fmt: skip

    async def post_tool_use(self, input: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        d = cast(dict[str, Any], input)
        sid = self._sid(d)
        self._recorder(sid).end(
            tool_use_id or str(d.get("tool_use_id")), result=d.get("tool_response"),
            # A subagent returned, which is not the claimed effect; its own calls reach these hooks (§21.9).
            pending=d.get("tool_name") in _DELEGATION,
        )  # fmt: skip
        if sid not in self.compacted:
            return {}
        self.compacted.discard(sid)
        return await self._errata(sid, "PostToolUse", force=True)

    async def post_tool_use_failure(
        self, input: HookInput, tool_use_id: str | None, ctx: HookContext
    ) -> HookJSONOutput:
        d = cast(dict[str, Any], input)
        error = str(d.get("error") or "tool failed")
        self._recorder(self._sid(d)).end(tool_use_id or str(d.get("tool_use_id")), error=error)
        return {}

    async def pre_compact(self, input: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        self.compacted.add(self._sid(cast(dict[str, Any], input)))
        return {}

    async def stop(self, input: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        """Stop and SubagentStop: gate the final message and send the agent back while retries remain."""
        d = cast(dict[str, Any], input)
        out: HookJSONOutput = {}
        try:
            out = await self._gate(d)
        finally:  # the turn is over unless the agent is sent back; a subagent's stop never ends it
            if d.get("hook_event_name") != "SubagentStop" and "decision" not in out:
                self._recorder(self._sid(d))._end_run(id(self))
        return out

    async def _gate(self, d: dict[str, Any]) -> HookJSONOutput:
        sid, turn = self._sid(d), d.get("prompt_id")
        agent = d.get("agent_id") if d.get("hook_event_name") == "SubagentStop" else None
        trace = self._recorder(sid).snapshot()
        # Whole-session trace; only another agent's report_completion is dropped, so nobody adopts foreign claims.
        trace["calls"] = [c for c in trace["calls"] if c["agent"] == agent or not _is_report(c["tool"])]
        try:
            result: WitnessResult = await self._call(
                "witness", text=d.get("last_assistant_message") or None, trace=trace, tools=self.tools,
                harness=HARNESS, session=sid, turn=turn, agent_id=agent, tiers=self.tiers,
            )  # fmt: skip
        except WithsayError as e:
            # Before `fail_open`: the SDK hands a strict hook's error to the CLI, so the application reads on.
            _last.pop(session_key(self.scope, sid), None)
            fail_open(e, strict=self.strict)
            return {}
        _last[session_key(self.scope, sid)] = result = gated(result, self.withheld)
        key = (sid, turn or f"#{self.prompts.get(sid, 0)}", agent)
        stop = bool(result.unresolved) and await astop_on_incomplete(self.client, self.on_incomplete)
        why = "; ".join(result.unresolved) if stop else ""
        held = f"the check of this answer was cut or unavailable: {why}; it is held until the check completes"
        instruction = result.instruction or (held if why else None)
        if instruction is None:
            return {}
        if self.retries.get(key, 0) >= self.max_retries:
            if why:
                raise WithsayIncomplete(why)
            return {}  # released; a contradiction left standing stays an active erratum
        self.retries[key] = self.retries.get(key, 0) + 1
        return {"decision": "block", "reason": instruction}
