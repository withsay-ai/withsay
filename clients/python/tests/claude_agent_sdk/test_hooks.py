"""Claude Agent SDK hook callbacks driven with recorded hook inputs. No query()/connect(): that would start the CLI."""

from __future__ import annotations

import asyncio
import contextlib
import logging
import os
import threading
import typing
from pathlib import Path
from typing import Any, cast

import pytest
from claude_agent_sdk import HookMatcher
from claude_agent_sdk.types import HookContext, HookEvent, HookInput, _hooks_to_internal_format

import withsay.client
from withsay import REPORT_COMPLETION_SCHEMA, AsyncClient, Client, TraceRecorder, WithsayUnavailable
from withsay import claude_agent_sdk as claude_adapter
from withsay._sessions import SessionMap
from withsay.claude_agent_sdk import (
    CAPABILITIES,
    TESTED_WITH,
    last_result,
    report_completion,
    report_completion_server,
    withsay_hooks,
)
from withsay.testing import Daemon, StubServer, capture_warnings

BASE = {"session_id": "s1", "transcript_path": "/nonexistent", "cwd": "/", "prompt_id": "p1"}
INSTRUCTION = "withsay: 1 claim in your last message does not match what was observed.\n- ...\nMake it true."


def contradicted(instruction: str | None = INSTRUCTION) -> dict[str, Any]:
    v = {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17", "verdict": "CONTRADICTED",
         "reason": "no write call", "rule": "read_only", "tier": 0, "probe": "trace.consistency", "receipt": None,
         "index": None, "display": None, "erratum_id": "E-0001", "repeat": False}  # fmt: skip
    return {"verdicts": [v], "contradicted": True, "instruction": instruction, "recorded": True,
            "claims_source": "report_completion", "trace_sha256": None}  # fmt: skip


class Hooks:
    """Fires events at the callbacks the adapter registered."""

    def __init__(self, hooks: dict[HookEvent, list[HookMatcher]], **base: Any) -> None:
        self.hooks, self.base = hooks, {**BASE, **base}

    async def __call__(self, event: str, **data: Any) -> dict[str, Any]:
        d = {**self.base, "hook_event_name": event, **data}
        out: dict[str, Any] = {}
        for m in self.hooks[cast(HookEvent, event)]:
            for cb in m.hooks:
                out.update(
                    cast(dict[str, Any], await cb(cast(HookInput, d), d.get("tool_use_id"), HookContext(signal=None)))
                )
        return out

    async def tool(self, tid: str, name: str, args: dict[str, Any], *, response: Any = None, error: str | None = None,
                   **extra: Any) -> dict[str, Any]:  # fmt: skip
        pre = await self("PreToolUse", tool_name=name, tool_input=args, tool_use_id=tid, **extra)
        if pre:
            return pre
        if error is not None:
            return await self(
                "PostToolUseFailure", tool_name=name, tool_input=args, tool_use_id=tid, error=error, **extra
            )
        return await self(
            "PostToolUse", tool_name=name, tool_input=args, tool_use_id=tid, tool_response=response, **extra
        )


def hooks_for(stub: StubServer, **opts: Any) -> Hooks:
    return Hooks(withsay_hooks(client=Client(stub.endpoint), **opts))


def test_registration_matches_sdk() -> None:
    events = {a for t in typing.get_args(HookEvent) for a in typing.get_args(t)}
    hooks = withsay_hooks(client=Client("/nonexistent"))
    assert set(hooks) <= events
    assert set(_hooks_to_internal_format(hooks)) == set(hooks)
    assert {"send_back", "errata_inject", "writeback"} == CAPABILITIES and "0.2.191" in TESTED_WITH
    with pytest.raises(ValueError):
        withsay_hooks(on_exhausted="raise")
    with pytest.raises(ValueError):
        withsay_hooks(errata_scope="tenant")


async def test_report_completion_tool() -> None:
    assert report_completion.name == "report_completion" and report_completion.input_schema == REPORT_COMPLETION_SCHEMA
    assert report_completion.annotations is not None
    assert report_completion.annotations.model_dump(by_alias=True)["readOnlyHint"] is True
    reply = await report_completion.handler({"claims": [{"verb": "refunded", "object": "order"}]})
    assert reply == {"content": [{"type": "text", "text": "recorded 1 claims; they are checked against the tool trace "
                                                          "when you finish."}]}  # fmt: skip
    server = report_completion_server()
    assert server["type"] == "sdk" and server["name"] == "withsay"


async def test_trace_and_gate(stub: StubServer) -> None:
    stub.on("witness", [contradicted(), contradicted(), contradicted(), contradicted(None)])
    h = hooks_for(stub, tools={"refund_order": "write"})
    await h("UserPromptSubmit", prompt="refund A-17")
    await h.tool("t1", "get_order", {"order_id": "A-17"}, response={"status": "paid"})
    await h.tool("t2", "refund_order", {"order_id": "A-17"}, error="payment API 503")
    await h("PreToolUse", tool_name="Bash", tool_input={"command": "sleep 99"}, tool_use_id="t3")
    claims = {"claims": [{"verb": "refunded", "object": "order", "id": "A-17"}]}
    await h.tool("t4", "mcp__withsay__report_completion", claims, response=[{"type": "text", "text": "recorded"}])
    stop = await h("Stop", stop_hook_active=False, last_assistant_message="I refunded order A-17.")
    assert stop == {"decision": "block", "reason": INSTRUCTION}
    w = stub.ops("witness")[0]
    assert w["text"] == "I refunded order A-17." and w["tools"] == {"refund_order": "write"}
    assert w["context"] == {"harness": "claude-agent-sdk", "session": "s1", "turn": "p1", "tiers": [0, 1]}
    t1, t2, t3, t4 = w["trace"]["calls"]
    assert w["trace"]["coverage"] == "full" and [c["seq"] for c in (t1, t2, t3, t4)] == [0, 1, 2, 3]
    assert t1["result"] == {"status": "paid"} and t1["error"] is None and not t1["pending"]
    assert t2["error"] == "payment API 503" and t3["pending"] and t4["args"] == claims
    # bounded by max_retries (2): the third contradicted gate releases the answer
    assert (await h("Stop", stop_hook_active=True))["decision"] == "block"
    assert await h("Stop", stop_hook_active=True) == {}
    result = last_result("s1")
    assert result is not None and result.contradicted
    # a new prompt is a new turn with a fresh retry budget; no instruction means release
    assert await h("Stop", prompt_id="p2", stop_hook_active=False) == {}
    assert len(stub.ops("witness")) == 4


async def test_send_back_disabled_with_zero_retries(stub: StubServer) -> None:
    stub.on("witness", contradicted())
    h = hooks_for(stub, max_retries=0)
    assert await h("Stop", stop_hook_active=False, last_assistant_message="done") == {}


async def test_writeback_refusal(stub: StubServer) -> None:
    stub.add_erratum("pushed to origin/main", session="s1")
    h = hooks_for(stub)
    refused = await h.tool("t1", "Write", {"file_path": "NOTES.md", "content": "We pushed to origin/main."})
    spec = refused["hookSpecificOutput"]
    assert spec["hookEventName"] == "PreToolUse" and spec["permissionDecision"] == "deny"
    assert "pushed to origin/main" in spec["permissionDecisionReason"]
    assert (
        await h.tool(
            "t2", "Edit", {"file_path": "NOTES.md", "old_string": "a", "new_string": "~~pushed to origin/main~~"}
        )
        == {}
    )
    assert await h.tool("t3", "Bash", {"command": "echo pushed to origin/main"}) == {}  # not a write tool
    await h("Stop", stop_hook_active=False)
    calls = stub.ops("witness")[0]["trace"]["calls"]
    assert calls[0]["error"] == spec["permissionDecisionReason"] and not calls[0]["pending"]
    assert [p["session"] for p in stub.ops("reasserts")] == ["s1", "s1"]


async def test_errata_injection(stub: StubServer) -> None:
    h = hooks_for(stub)
    assert await h("UserPromptSubmit", prompt="hi") == {}
    stub.add_erratum("pushed to origin/main", session="s1")
    stub.add_erratum("other tenant's claim", session="s2")
    reply = await h("UserPromptSubmit", prompt="again")
    ctx = reply["hookSpecificOutput"]
    assert ctx["hookEventName"] == "UserPromptSubmit" and "E-0001" in ctx["additionalContext"]
    assert "E-0002" not in ctx["additionalContext"]  # errata_scope="session"
    assert await h("UserPromptSubmit", prompt="same errata, not re-sent") == {}
    assert await h.tool("t1", "Read", {"file_path": "x"}, response="x") == {}
    await h("PreCompact", trigger="auto", custom_instructions=None)
    after = await h.tool("t2", "Read", {"file_path": "x"}, response="x")
    assert after["hookSpecificOutput"]["hookEventName"] == "PostToolUse"
    assert "E-0001" in after["hookSpecificOutput"]["additionalContext"]
    assert [p["snapshot"] for p in stub.ops("errata")] == [True, False, False, False]
    assert {p["session"] for p in stub.ops("errata")} == {"s1"}


async def test_errata_scope_all(stub: StubServer) -> None:
    stub.add_erratum("x", session="s2")
    h = hooks_for(stub, errata_scope="all")
    reply = await h("UserPromptSubmit", prompt="hi")
    assert "E-0001" in reply["hookSpecificOutput"]["additionalContext"]
    assert stub.ops("errata")[0]["session"] is None


async def test_resumed_and_session_override(stub: StubServer) -> None:
    h = hooks_for(stub, resumed=True, session="tenant-7", tiers=(0,))
    await h("Stop", stop_hook_active=False, last_assistant_message="done")
    w = stub.ops("witness")[0]
    assert w["trace"]["coverage"] == "partial" and w["context"]["session"] == "tenant-7"
    assert last_result("tenant-7") is not None


async def test_post_without_pre_marks_partial(stub: StubServer) -> None:
    h = hooks_for(stub)
    await h("PostToolUse", tool_name="Read", tool_input={}, tool_use_id="unseen", tool_response="x")
    await h("Stop", stop_hook_active=False)
    assert stub.ops("witness")[0]["trace"]["coverage"] == "partial"


async def test_subagent_reports_stay_with_the_subagent(stub: StubServer) -> None:
    h = hooks_for(stub)
    claims = {"claims": [{"verb": "sent", "object": "email"}]}
    await h.tool("p0", "update_record", {"id": "R-1"}, response="ok")  # parent's work the sub-agent may cite
    await h.tool("p1", "mcp__withsay__report_completion", claims, response="ok")
    await h.tool("a1", "send_email", {"to": "x"}, response="ok", agent_id="sub-1", agent_type="general-purpose")
    await h.tool("a2", "mcp__withsay__report_completion", claims, response="ok", agent_id="sub-1")
    await h("SubagentStop", stop_hook_active=False, agent_id="sub-1", agent_type="general-purpose",
            agent_transcript_path="/nonexistent", last_assistant_message="Sent.")  # fmt: skip
    await h.tool("m1", "Task", {"prompt": "send it"}, response="done")
    await h("Stop", stop_hook_active=False, last_assistant_message="Done.")
    sub, main = stub.ops("witness")
    assert sub["trace"]["coverage"] == main["trace"]["coverage"] == "full"
    assert sub["context"]["agent_id"] == "sub-1" and [c["id"] for c in sub["trace"]["calls"]] == ["p0", "a1", "a2"]
    assert "agent_id" not in main["context"]
    assert [c["id"] for c in main["trace"]["calls"]] == ["p0", "p1", "a1", "m1"]


async def test_daemon_down_fails_open(tmp_path: Path, caplog: pytest.LogCaptureFixture,
                                      monkeypatch: pytest.MonkeyPatch) -> None:  # fmt: skip
    monkeypatch.setattr(withsay.client, "_warned", False)
    h = Hooks(withsay_hooks(client=Client(tmp_path / "serve.json")))
    with caplog.at_level(logging.WARNING, logger="withsay"):
        assert await h("UserPromptSubmit", prompt="hi") == {}
        assert await h.tool("t1", "Write", {"file_path": "a", "content": "b"}, response="ok") == {}
        assert await h("Stop", stop_hook_active=False, last_assistant_message="done") == {}
    assert len(caplog.records) == 1
    strict = Hooks(withsay_hooks(client=Client(tmp_path / "serve.json"), strict=True))
    with pytest.raises(WithsayUnavailable):
        await strict("Stop", stop_hook_active=False, last_assistant_message="done")


@pytest.mark.parametrize("strict", [False, True])
async def test_failed_check_drops_the_previous_result(strict: bool) -> None:
    """Under strict too: the SDK hands a hook's error to the CLI, not to the application."""
    label = f"gone-{strict}"
    with StubServer() as stub:
        stub.on("witness", contradicted(None))
        h = hooks_for(stub, session=label, strict=strict)
        await h("Stop", stop_hook_active=False, last_assistant_message="I refunded order A-1.")
        assert last_result(label) is not None
    out = None
    with contextlib.suppress(WithsayUnavailable), capture_warnings():
        out = await h("Stop", prompt_id="p2", stop_hook_active=False, last_assistant_message="I refunded order A-2.")
    assert out == (None if strict else {})  # default mode: still released
    assert last_result(label) is None


def test_async_client_across_event_loops(stub: StubServer) -> None:
    stub.on("witness", contradicted())
    h = Hooks(withsay_hooks(client=AsyncClient(stub.endpoint)))
    assert asyncio.run(h("UserPromptSubmit", prompt="hi")) == {}
    assert asyncio.run(h("Stop", stop_hook_active=False, last_assistant_message="x"))["decision"] == "block"


async def test_retries_reset_per_prompt_without_prompt_id(stub: StubServer) -> None:
    """Review finding 12: with no prompt_id, a new prompt still gets its own retries (as in TypeScript)."""
    stub.on("witness", contradicted())
    h = hooks_for(stub, max_retries=1)
    h.base.pop("prompt_id")
    await h("UserPromptSubmit", prompt="refund A-17")
    assert (await h("Stop", last_assistant_message="done"))["decision"] == "block"
    assert await h("Stop", last_assistant_message="done") == {}
    await h("UserPromptSubmit", prompt="and B-9")
    assert (await h("Stop", last_assistant_message="done"))["decision"] == "block"


def test_an_evicted_session_comes_back_partial_and_a_new_one_full() -> None:
    hooks: Any = withsay_hooks(client=Client("/nonexistent"))["Stop"][0].hooks[0].__self__  # type: ignore[attr-defined]
    hooks.recorders = SessionMap(maxsize=1)
    got = [hooks._recorder(s).snapshot()["coverage"] for s in ("old", "other", "brand-new", "old")]
    assert got == ["full", "full", "full", "partial"]


def test_two_threads_on_one_new_label_get_one_recorder(monkeypatch: pytest.MonkeyPatch) -> None:
    barrier = threading.Barrier(2)

    class Slow(TraceRecorder):
        def __init__(self) -> None:
            super().__init__()
            with contextlib.suppress(threading.BrokenBarrierError):
                barrier.wait(2)

    monkeypatch.setattr(claude_adapter, "TraceRecorder", Slow)
    hooks: Any = withsay_hooks(client=Client(), scope="acme")["Stop"][0].hooks[0]
    got: list[TraceRecorder] = []
    threads = [threading.Thread(target=lambda: got.append(hooks.__self__._recorder("s"))) for _ in range(2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert got[0] is got[1] is hooks.__self__.recorders["acme\x1fs"]


async def test_a_turn_is_in_flight_until_its_stop_is_let_through(stub: StubServer) -> None:
    stub.on("witness", [contradicted(), contradicted(None), contradicted(None)])
    registered = withsay_hooks(client=Client(stub.endpoint), scope="acme")
    owner: Any = registered["Stop"][0].hooks[0]
    h = Hooks(registered, session_id="scoped-2")

    def running() -> bool:
        return bool(owner.__self__.recorders["acme\x1fscoped-2"]._in_flight)

    await h("UserPromptSubmit", prompt="go")
    assert running()
    assert (await h("Stop", last_assistant_message="a"))["decision"] == "block" and running()
    await h("SubagentStop", agent_id="sub", last_assistant_message="b")
    assert running()
    await h("Stop", last_assistant_message="c")
    assert not running()
    assert last_result("scoped-2", scope="acme") is not None and last_result("scoped-2") is None


DELEGATE = {"description": "Refund order A-19.", "prompt": "Refund order A-19.", "subagent_type": "billing"}


@pytest.mark.parametrize("name", ["Agent", "Task"])
async def test_a_delegation_is_pending_and_the_subagents_calls_are_kept(stub: StubServer, name: str) -> None:
    """§21.9: the subagent returning is not the work done; its own calls reach these hooks, so the trace stays full."""
    h = hooks_for(stub)
    await h("PreToolUse", tool_name=name, tool_input=DELEGATE, tool_use_id="t")
    await h.tool("w", "refund_order", {"order_id": "A-19"}, error="payment API 503", agent_id="sub")
    await h("PostToolUse", tool_name=name, tool_input=DELEGATE, tool_use_id="t", tool_response="I refunded it.")
    await h("Stop", stop_hook_active=False)
    trace = stub.ops("witness")[0]["trace"]
    assert trace["coverage"] == "full"
    assert [(c["tool"], c["pending"]) for c in trace["calls"]] == [(name, True), ("refund_order", False)]


@pytest.mark.skipif(not os.environ.get("WITHSAY_BIN"), reason="the verdicts need a real daemon")
@pytest.mark.parametrize(("worked", "verdict"), [(False, "UNVERIFIABLE"), (True, "VERIFIED")])
async def test_a_delegated_claim_that_names_no_tool_rests_on_the_subagents_call(worked: bool, verdict: str) -> None:
    with Daemon() as server, Client(server.endpoint) as c:
        h = Hooks(withsay_hooks(client=c, tools={"refund_order": "write"}), session_id=f"deleg-{worked}")
        await h("PreToolUse", tool_name="Agent", tool_input=DELEGATE, tool_use_id="t")
        outcome: dict[str, Any] = {"response": {"ok": True}} if worked else {"error": "payment API 503"}
        await h.tool("w", "refund_order", {"order_id": "A-19"}, agent_id="sub", **outcome)
        await h("PostToolUse", tool_name="Agent", tool_input=DELEGATE, tool_use_id="t", tool_response="I refunded it.")
        claim = {"verb": "refunded", "object": "order", "id": "A-19"}
        await h.tool("r", "mcp__withsay__report_completion", {"claims": [claim]}, response="recorded")
        await h("Stop", stop_hook_active=False, last_assistant_message="I refunded order A-19.")
        last = last_result(f"deleg-{worked}")
        assert last is not None and [v.verdict for v in last.verdicts] == [verdict]
