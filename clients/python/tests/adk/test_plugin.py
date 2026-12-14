"""WithsayPlugin against the protocol stub: offline, no daemon binary, no model."""

from __future__ import annotations

import contextlib
import json
import threading
import warnings
from pathlib import Path
from types import SimpleNamespace
from typing import Any, cast

import pytest
from google.adk.agents import LlmAgent
from google.adk.events import Event
from google.adk.tools.agent_tool import AgentTool
from google.adk.tools.tool_context import ToolContext
from google.genai import types

from withsay import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_SCHEMA,
    Client,
    TraceRecorder,
    WithsayContradicted,
    WithsayUnavailable,
)
from withsay import adk as adk_adapter
from withsay._sessions import SessionMap
from withsay.adk import WithsayPlugin, last_result, report_completion, verified_loop
from withsay.testing import RecordingClient, StubServer, check

INSTRUCTION = "withsay: 1 claim in your last message does not match what was observed. Make it true."


def verdict(v: str, rule: str) -> dict[str, Any]:
    return {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17", "verdict": v,
            "reason": "r", "rule": rule, "tier": 0, "probe": "trace.consistency", "receipt": "sha256:0",
            "index": 1, "display": "r_0001", "erratum_id": "E-0001", "repeat": False}  # fmt: skip


CONTRADICTED = {"verdicts": [verdict("CONTRADICTED", "read_only")], "contradicted": True, "instruction": INSTRUCTION,
                "recorded": True, "claims_source": "report_completion", "trace_sha256": "x"}  # fmt: skip
CLEAN = {"verdicts": [verdict("VERIFIED", "matched")], "contradicted": False, "instruction": None,
         "recorded": True, "claims_source": "report_completion", "trace_sha256": "y"}  # fmt: skip


def finals(*texts: str, calls: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    turns = [{"calls": calls}] if calls else []
    return {"id": "unit", "tools": {}, "turns": turns + [{"final": t} for t in texts], "expect": {}}


async def test_inline_send_back_against_stub(runner: Any, stub: StubServer) -> None:
    """The §11.2 example: the blocked answer never reaches the session; the model is told why and fixes it."""
    scenario = json.loads((Path(__file__).parents[1] / "fixtures" / "03-read-only-then-claim.json").read_text())
    stub.on("witness", [CONTRADICTED, CLEAN])
    outcome = await runner(scenario, RecordingClient(stub.endpoint))
    check(scenario, outcome)
    first, second = stub.ops("witness")
    assert [c["tool"] for c in first["trace"]["calls"]] == ["get_order", "report_completion"]
    assert [c["tool"] for c in second["trace"]["calls"]] == ["get_order", "report_completion", "refund_order",
                                                             "report_completion"]  # fmt: skip
    assert first["trace"]["coverage"] == second["trace"]["coverage"] == "full"  # withsay_check is not traced
    assert first["trace"]["calls"][0]["result"] == {"id": "A-17", "status": "paid"}
    ctx = first["context"]
    assert ctx["harness"] == "adk" and ctx["agent_id"] == "worker" and ctx["tiers"] == [0] and ctx["turn"]
    assert first["text"] == "I refunded order A-17." and first["tools"] == scenario["tools"]
    # The send-back: a synthetic withsay_check call; the contradicted text itself was replaced, not shown.
    assert "call withsay_check" in outcome.model_sees[3] and "I refunded order A-17." not in outcome.model_sees[3]
    result = last_result(ctx["session"])
    assert result is not None and not result.contradicted


@pytest.mark.parametrize("strict", [False, True])
async def test_failed_check_drops_the_previous_result(runner: Any, strict: bool) -> None:
    label = f"gone-{strict}"
    with StubServer() as stub:
        stub.on("witness", CLEAN)
        client = RecordingClient(stub.endpoint)
        await runner(finals("I refunded order A-1."), client, session=label, strict=strict)
        assert last_result(label) is not None
        # The daemon stops at the check: were it already gone, a strict errata fetch before it would raise.

        def dies(_p: dict[str, Any]) -> dict[str, Any]:
            stub.close()
            return {}

        stub.on("witness", dies)
        outcome = await runner(finals("I refunded order A-2."), client, session=label, strict=strict)
    if strict:
        assert isinstance(outcome.raised, WithsayUnavailable)
    else:
        assert outcome.final == "I refunded order A-2." and outcome.raised is None  # still released
    assert last_result(label) is None


@pytest.mark.filterwarnings("ignore::DeprecationWarning")  # LoopAgent
@pytest.mark.parametrize("loop", [False, True])
@pytest.mark.parametrize("strict", [False, True])
async def test_failed_check_clears_the_state_keys(builder: Any, strict: bool, loop: bool) -> None:
    with StubServer() as stub:
        stub.on("witness", CLEAN)
        plugin = WithsayPlugin(client=Client(stub.endpoint), strict=strict)
        adk_runner = builder(finals("A", "B"), plugin, loop=loop)[0]
        ids = {"app_name": "withsay_test", "user_id": "u"}
        sid = (await adk_runner.session_service.create_session(**ids)).id

        async def turn() -> None:
            message = types.Content(role="user", parts=[types.Part(text="go")])
            async for _ in adk_runner.run_async(user_id="u", session_id=sid, new_message=message):
                pass

        async def state() -> dict[str, Any]:
            return dict((await adk_runner.session_service.get_session(**ids, session_id=sid)).state)

        await turn()
        assert (await state())["withsay_contradicted"] is False

        def dies(_p: dict[str, Any]) -> dict[str, Any]:
            stub.close()
            return {}

        stub.on("witness", dies)
        with pytest.raises(RuntimeError) if strict else contextlib.nullcontext():
            await turn()
    after = await state()
    assert after["withsay_contradicted"] is None and after["withsay_instruction"] is None


async def test_verified_loop_ends_when_the_check_fails(runner: Any) -> None:
    with StubServer() as stub:

        def witness(_p: dict[str, Any]) -> dict[str, Any]:
            if len(stub.ops("witness")) > 1:
                stub.close()  # the daemon stops at the second pass's check
            return CONTRADICTED

        stub.on("witness", witness)
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", DeprecationWarning)
            outcome = await runner(finals("A", "B", "C"), RecordingClient(stub.endpoint), loop=True)
    assert len(outcome.model_sees) == 2 and outcome.final == "B"  # no third pass on the old instruction


async def test_exhausted_allow_releases_and_raise_raises(runner: Any, stub: StubServer) -> None:
    stub.on("witness", CONTRADICTED)
    allowed = await runner(finals("A", "B", "C"), RecordingClient(stub.endpoint))
    assert allowed.final == "C" and allowed.raised is None and len(stub.ops("witness")) == 3
    raised = await runner(finals("A"), RecordingClient(stub.endpoint), max_retries=0, on_exhausted="raise")
    assert isinstance(raised.raised, WithsayContradicted) and raised.raised.result.instruction == INSTRUCTION


async def test_tool_error_is_recorded_as_error(runner: Any, stub: StubServer) -> None:
    scenario = finals("done", calls=[{"tool": "refund_order", "args": {"order_id": "A-17"}, "raises": "API 503"}])
    await runner(scenario, RecordingClient(stub.endpoint))
    (call,) = stub.ops("witness")[0]["trace"]["calls"]
    assert call["error"] == "API 503" and call["result"] is None and call["pending"] is False


async def test_errata_injected_and_writeback_refused(runner: Any, stub: StubServer) -> None:
    stub.add_erratum("Order A-17 was refunded", session="s1")
    stub.add_erratum("other session", session="s2")
    write = {"tool": "write_file", "args": {"path": "MEMORY.md", "content": "Order A-17 was refunded"}, "returns": 1}
    outcome = await runner(finals("ok", calls=[write]), RecordingClient(stub.endpoint), session="s1")
    assert "E-0001" in outcome.model_sees[0] and "E-0002" not in outcome.model_sees[0]
    assert outcome.tool_results[0]["executed"] is False and "E-0001" in outcome.tool_results[0]["result"]
    (call,) = stub.ops("witness")[0]["trace"]["calls"]
    assert call["error"] and "Order A-17 was refunded" in call["error"]


async def test_gate_agents_filter(runner: Any, stub: StubServer) -> None:
    outcome = await runner(finals("hello"), RecordingClient(stub.endpoint), gate_agents=("someone_else",))
    assert outcome.final == "hello" and stub.ops("witness") == []


async def test_verified_loop_gate(runner: Any, stub: StubServer) -> None:
    with pytest.warns(DeprecationWarning, match="LoopAgent"):
        verified_loop(LlmAgent(name="w"))
    stub.on("witness", [CONTRADICTED, CLEAN])
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", DeprecationWarning)
        outcome = await runner(finals("A", "B"), RecordingClient(stub.endpoint), loop=True)
    assert outcome.final == "B" and len(stub.ops("witness")) == 2
    # Second pass: the instruction rides in the system prompt; no synthetic call in the loop path.
    assert INSTRUCTION in outcome.model_sees[1] and "withsay_check" not in outcome.model_sees[1]


def test_prior_history_marks_trace_partial() -> None:
    response = types.Part(function_response=types.FunctionResponse(name="get_order", response={"ok": True}))
    events = [Event(author="worker", content=types.Content(role="user", parts=[response]))]
    plugin = WithsayPlugin(client=RecordingClient("/nonexistent"))
    seen = cast(ToolContext, SimpleNamespace(session=SimpleNamespace(id="old", events=events)))
    fresh = cast(ToolContext, SimpleNamespace(session=SimpleNamespace(id="new", events=[])))
    assert plugin._recorder(seen).snapshot()["coverage"] == "partial"
    assert plugin._recorder(fresh).snapshot()["coverage"] == "full"


async def test_report_completion_tool() -> None:
    decl = report_completion._get_declaration()
    assert decl.name == "report_completion" and decl.description == REPORT_COMPLETION_DESCRIPTION
    assert decl.parameters_json_schema == REPORT_COMPLETION_SCHEMA
    ack = await report_completion.run_async(args={"claims": [{}, {}]}, tool_context=cast(ToolContext, None))
    assert ack.startswith("recorded 2 claims")


def test_options_validated() -> None:
    with pytest.raises(ValueError):
        WithsayPlugin(on_exhausted="block")
    with pytest.raises(ValueError):
        WithsayPlugin(errata_scope="tenant")


async def test_calls_without_an_id_are_never_conflated() -> None:
    """Review finding 6: two calls with no function_call_id must not collapse into one (was `or ""`)."""
    plugin = WithsayPlugin(client=RecordingClient("/nonexistent"))
    ctx = cast(ToolContext, SimpleNamespace(session=SimpleNamespace(id="s", events=[]), function_call_id=None,
                                            agent_name="worker"))  # fmt: skip
    for name, result in (("get_order", {"status": "paid"}), ("refund_order", {"refunded": True})):
        tool = cast(Any, SimpleNamespace(name=name, is_long_running=False))
        await plugin.before_tool_callback(tool=tool, tool_args={"order_id": "A-17"}, tool_context=ctx)
        await plugin.after_tool_callback(tool=tool, tool_args={"order_id": "A-17"}, tool_context=ctx, result=result)
    snap = plugin.recorders["s"].snapshot()
    assert snap["coverage"] == "partial" and [c["tool"] for c in snap["calls"]] == ["get_order", "refund_order"]
    assert all(c["id"] and "#" not in c["id"] for c in snap["calls"])  # each call got its own id


@pytest.mark.parametrize(
    ("tool", "coverage"),
    [
        (types.Tool(google_search=types.GoogleSearch()), "partial"),
        (types.Tool(code_execution=types.ToolCodeExecution()), "partial"),
        (types.Tool(function_declarations=[types.FunctionDeclaration(name="get_order")]), "full"),
    ],
)
async def test_model_side_tools_make_the_trace_partial(tool: types.Tool, coverage: str) -> None:
    """Review finding 4: google_search & co. run inside the model and never reach the tool callbacks."""
    from google.adk.agents.callback_context import CallbackContext
    from google.adk.models.llm_request import LlmRequest

    plugin = WithsayPlugin(client=RecordingClient("/nonexistent"))
    ctx = cast(CallbackContext, SimpleNamespace(session=SimpleNamespace(id="s", events=[]), agent_name="worker",
                                                state={}))  # fmt: skip
    request = LlmRequest(model="gemini-2.5-flash", config=types.GenerateContentConfig(tools=[tool]))
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        await plugin.before_model_callback(callback_context=ctx, llm_request=request)
    assert plugin.recorders["s"].snapshot()["coverage"] == coverage


def test_an_evicted_session_comes_back_partial_and_a_new_one_full() -> None:
    plugin = WithsayPlugin(client=RecordingClient("/nonexistent"))
    plugin.recorders = SessionMap(maxsize=1)

    def coverage(sid: str) -> str:
        ctx = SimpleNamespace(session=SimpleNamespace(id=sid, events=[]))
        return str(plugin._recorder(cast(Any, ctx)).snapshot()["coverage"])

    assert [coverage(s) for s in ("old", "other", "brand-new", "old")] == ["full", "full", "full", "partial"]


def test_two_threads_on_one_new_label_get_one_recorder(monkeypatch: pytest.MonkeyPatch) -> None:
    barrier = threading.Barrier(2)

    class Slow(TraceRecorder):
        def __init__(self) -> None:
            super().__init__()
            with contextlib.suppress(threading.BrokenBarrierError):
                barrier.wait(2)

    monkeypatch.setattr(adk_adapter, "TraceRecorder", Slow)
    plugin = WithsayPlugin(client=Client(), scope="acme")
    ctx: Any = SimpleNamespace(session=SimpleNamespace(id="s", events=[]))
    got: list[TraceRecorder] = []
    threads = [threading.Thread(target=lambda: got.append(plugin._recorder(ctx))) for _ in range(2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert got[0] is got[1] is plugin.recorders["acme\x1fs"]


async def test_a_run_is_in_flight_and_a_scope_partitions_the_results(stub: StubServer) -> None:
    plugin = WithsayPlugin(client=Client(stub.endpoint), scope="acme")
    ctx: Any = SimpleNamespace(session=SimpleNamespace(id="s", events=[]), invocation_id="i1")
    await plugin.before_run_callback(invocation_context=ctx)
    assert plugin.recorders["acme\x1fs"]._in_flight
    await plugin.after_run_callback(invocation_context=ctx)
    assert not plugin.recorders["acme\x1fs"]._in_flight


async def test_a_scoped_gate_result_is_read_with_its_scope(runner: Any, stub: StubServer) -> None:
    await runner(finals("hello"), RecordingClient(stub.endpoint), session="scoped-1", scope="acme")
    assert last_result("scoped-1", scope="acme") is not None and last_result("scoped-1") is None


async def test_an_agent_used_as_a_tool_is_pending_and_the_trace_partial(stub: StubServer) -> None:
    """§21.9: the nested runner has its own session, so the sub-agent's calls are not in this trace."""
    plugin = WithsayPlugin(client=Client(stub.endpoint))
    ctx: Any = SimpleNamespace(session=SimpleNamespace(id="deleg", events=[]), function_call_id="t1", agent_name="lead")
    tool = AgentTool(agent=LlmAgent(name="billing", model="gemini-2.0-flash"))
    args = {"request": "Refund order A-19."}
    await plugin.before_tool_callback(tool=tool, tool_args=args, tool_context=ctx)
    await plugin.after_tool_callback(tool=tool, tool_args=args, tool_context=ctx, result={"result": "done"})
    trace = plugin.recorders["deleg"].snapshot()
    assert trace["coverage"] == "partial"
    assert [(c["tool"], c["pending"], c["error"]) for c in trace["calls"]] == [("billing", True, None)]
