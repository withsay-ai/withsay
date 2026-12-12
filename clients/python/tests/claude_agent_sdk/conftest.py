"""Hook-level scenario runner (frameworks.md §11.2): scripted turns become the hook inputs Claude Code sends."""

from __future__ import annotations

import json
import re
from collections.abc import Awaitable, Callable
from typing import Any, cast

import pytest
from claude_agent_sdk import HookMatcher
from claude_agent_sdk.types import HookContext, HookInput

from withsay.claims import report_completion_ack
from withsay.claude_agent_sdk import withsay_hooks
from withsay.testing import Outcome, RecordingClient, capture_warnings

# Scenario tool names that map onto Claude Code's built-in file tools.
CLAUDE_TOOL = {"write_file": "Write", "edit_file": "Edit", "report_completion": "mcp__withsay__report_completion"}
Fire = Callable[[str, dict[str, Any]], Awaitable[dict[str, Any]]]
Runner = Callable[..., Awaitable[Outcome]]


def make_fire(hooks: dict[Any, list[HookMatcher]]) -> Fire:
    """Call every callback registered for an event, as the CLI would; later replies are merged over earlier ones."""

    async def fire(event: str, data: dict[str, Any]) -> dict[str, Any]:
        out: dict[str, Any] = {}
        for m in hooks.get(event, []):
            if m.matcher is None or re.fullmatch(m.matcher, data.get("tool_name", "")):
                for cb in m.hooks:
                    reply = await cb(cast(HookInput, data), data.get("tool_use_id"), HookContext(signal=None))
                    out.update(cast(dict[str, Any], reply))
        return out

    return fire


def _context(reply: dict[str, Any]) -> str:
    return str(reply.get("hookSpecificOutput", {}).get("additionalContext", ""))


async def run_scenario(scenario: dict[str, Any], client: RecordingClient, **overrides: Any) -> Outcome:
    with capture_warnings() as warnings:
        outcome = await _run(scenario, client, {**scenario.get("options", {}), **overrides})
    outcome.warnings = len(warnings)
    return outcome


async def _run(scenario: dict[str, Any], client: RecordingClient, options: dict[str, Any]) -> Outcome:
    opts = {k: v for k, v in options.items() if k != "tiers"}
    sid = "session-" + scenario["id"]
    base = {"session_id": sid, "transcript_path": "/nonexistent", "cwd": "/", "prompt_id": "prompt-1"}
    outcome = Outcome(client=client)
    try:
        for req in scenario.get("setup", []):
            client.request(req["op"], req["params"])
        fire = make_fire(withsay_hooks(client=client, tiers=(0,), tools=scenario.get("tools"), **opts))
        seen = _context(await fire("UserPromptSubmit", {**base, "hook_event_name": "UserPromptSubmit", "prompt": "go"}))
        blocked = False
        for t, turn in enumerate(scenario["turns"]):
            outcome.model_sees[t], seen = seen, ""
            if "final" in turn:
                stop = {**base, "hook_event_name": "Stop", "stop_hook_active": blocked,
                        "last_assistant_message": turn["final"]}  # fmt: skip
                reply = await fire("Stop", stop)
                if reply.get("decision") != "block":
                    outcome.final = turn["final"]
                    break
                blocked, seen = True, str(reply["reason"])
                continue
            for c, call in enumerate(turn["calls"]):
                name = CLAUDE_TOOL.get(call["tool"], call["tool"])
                ev = {**base, "tool_name": name, "tool_input": call.get("args", {}), "tool_use_id": f"toolu_{t}_{c}"}
                pre = await fire("PreToolUse", {**ev, "hook_event_name": "PreToolUse"})
                spec = pre.get("hookSpecificOutput", {})
                if spec.get("permissionDecision") == "deny":
                    result, executed = str(spec["permissionDecisionReason"]), False
                elif "raises" in call:
                    result, executed = str(call["raises"]), True
                    seen += _context(await fire("PostToolUseFailure", {**ev, "hook_event_name": "PostToolUseFailure",
                                                                       "error": result}))  # fmt: skip
                else:
                    ret = (
                        report_completion_ack(call.get("args"))
                        if call["tool"] == "report_completion"
                        else call.get("returns")
                    )
                    result, executed = json.dumps(ret), True
                    seen += _context(await fire("PostToolUse", {**ev, "hook_event_name": "PostToolUse",
                                                                "tool_response": ret}))  # fmt: skip
                outcome.tool_results.append({"turn": t, "call": c, "executed": executed, "result": result})
                seen += "\n" + result
    except Exception as e:
        outcome.raised = e
    return outcome


@pytest.fixture
def runner() -> Runner:
    return run_scenario
