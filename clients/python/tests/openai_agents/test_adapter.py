"""OpenAI Agents SDK adapter against the protocol stub, driven offline by `agents.testing.ScriptedModel`."""

from __future__ import annotations

import importlib.metadata
import uuid
from typing import Any

import pytest
from agents import (
    Agent,
    OutputGuardrailTripwireTriggered,
    RunConfig,
    RunContextWrapper,
    RunHooks,
    Runner,
    SQLiteSession,
    Tool,
    function_tool,
)
from agents.testing import ScriptedModel, assistant_message, function_call
from agents.tool_context import ToolContext

from withsay import (
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_SCHEMA,
    AsyncClient,
    Client,
    WithsayContradicted,
    WithsayUnavailable,
    WitnessResult,
)
from withsay.openai_agents import (
    SDK_TOOL_ERROR,
    TESTED_WITH,
    WithsayHooks,
    last_result,
    report_completion,
    run_verified,
    tool_error,
    with_errata,
    withsay_guardrail,
)
from withsay.testing import RecordingClient, StubServer, capture_warnings

OFFLINE = RunConfig(tracing_disabled=True)
INSTRUCTION = "withsay: 1 claim in your last message does not match what was observed.\n- ...\nMake it true."
REPORT = {"claims": [{"verb": "refunded", "object": "order", "id": "A-17"}]}


def reply(instruction: str | None = INSTRUCTION) -> dict[str, Any]:
    v = {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17", "reason": "r", "rule": None,
         "verdict": "CONTRADICTED" if instruction else "VERIFIED", "tier": 0, "probe": None, "receipt": None,
         "index": None, "display": None, "erratum_id": None, "repeat": False}  # fmt: skip
    return {"verdicts": [v], "contradicted": instruction is not None, "instruction": instruction, "recorded": True,
            "claims_source": "report_completion", "trace_sha256": None}  # fmt: skip


@function_tool
def get_order(order_id: str) -> dict[str, str]:
    """Look up an order."""
    return {"id": order_id, "status": "paid"}


@function_tool
def refund_order(order_id: str) -> str:
    """Refund an order (SDK default error handler: the error is hidden)."""
    raise RuntimeError("payment API 503")


@function_tool(failure_error_function=tool_error)
def send_email(order_id: str) -> str:
    """Send a confirmation."""
    raise RuntimeError("SMTP 550 mailbox unavailable")


def agent(*steps: list[Any], **kw: Any) -> tuple[Agent[Any], ScriptedModel]:
    model = ScriptedModel(list(steps))
    tools: list[Tool] = [get_order, refund_order, send_email, report_completion]
    kw.setdefault("instructions", with_errata("BASE"))
    return Agent(name="ops", model=model, tools=tools, **kw), model


def sid() -> str:
    return f"s-{uuid.uuid4().hex[:8]}"


def test_tested_with_matches_installed() -> None:
    assert f"openai-agents {importlib.metadata.version('openai-agents')}" == TESTED_WITH


async def test_report_completion_tool() -> None:
    assert report_completion.name == "report_completion"
    assert report_completion.description == REPORT_COMPLETION_DESCRIPTION
    assert report_completion.params_json_schema == REPORT_COMPLETION_SCHEMA
    assert report_completion.strict_json_schema is False
    ack = await report_completion.on_invoke_tool(None, '{"claims": [{"verb": "read", "object": "x"}, {}]}')  # type: ignore[arg-type]
    assert ack == "recorded 2 claims; they are checked against the tool trace when you finish."
    assert (await report_completion.on_invoke_tool(None, "not json")).startswith("recorded 0 claims")  # type: ignore[arg-type]


async def test_trace_order_errors_and_gate() -> None:
    """Parallel calls keep call order; hidden and real tool errors are both marked; the gate sends the final text."""
    a, _ = agent(
        [function_call("get_order", {"order_id": "A-17"}, call_id="c1"),
         function_call("refund_order", {"order_id": "A-17"}, call_id="c2"),
         function_call("send_email", {"order_id": "A-17"}, call_id="c3")],
        [function_call("report_completion", REPORT, call_id="c4")],
        [assistant_message("Done.")],
    )  # fmt: skip
    with StubServer() as stub:
        session = SQLiteSession(sid())
        result = await run_verified(a, "go", session=session, client=RecordingClient(stub.endpoint),
                                    tools={"refund_order": "write"}, run_config=OFFLINE)  # fmt: skip
        (w,) = stub.ops("witness")
    assert result.final_output == "Done."
    trace = w["trace"]
    assert trace["coverage"] == "full"
    calls = {c["id"]: c for c in trace["calls"]}
    assert [c["tool"] for c in trace["calls"]] == ["get_order", "refund_order", "send_email", "report_completion"]
    assert [c["seq"] for c in trace["calls"]] == [0, 1, 2, 3]
    assert calls["c1"]["args"] == {"order_id": "A-17"} and calls["c1"]["result"] == {"id": "A-17", "status": "paid"}
    assert calls["c2"]["error"] == SDK_TOOL_ERROR
    assert calls["c3"]["error"] == "ERROR: SMTP 550 mailbox unavailable"
    assert calls["c4"]["args"] == REPORT and calls["c1"]["error"] is None
    assert w["text"] == "Done." and w["tools"] == {"refund_order": "write"}
    assert w["context"] == {"harness": "openai-agents", "session": session.session_id, "turn": w["context"]["turn"],
                            "tiers": [0]}  # fmt: skip
    assert isinstance(last_result(session.session_id), WitnessResult)


async def test_send_back_on_same_session_then_release() -> None:
    a, model = agent(
        [function_call("get_order", {"order_id": "A-17"}, call_id="c1")],
        [assistant_message("I refunded order A-17.")],
        [assistant_message("Order A-17 is paid, not refunded.")],
    )
    with StubServer() as stub:
        stub.on("witness", [reply(), reply(None)])
        session = SQLiteSession(sid())
        result = await run_verified(a, "go", session=session, client=RecordingClient(stub.endpoint), run_config=OFFLINE)
        first, second = stub.ops("witness")
    assert result.final_output == "Order A-17 is paid, not refunded."
    retry_input = model.calls[2].input
    assert isinstance(retry_input, list)
    assert retry_input[-1] == {"role": "user", "content": INSTRUCTION}
    assert [i.get("type") for i in retry_input[1:3]] == ["function_call", "function_call_output"]
    assert not any("I refunded" in str(i) for i in retry_input)  # the rejected answer is not in the session
    assert len(second["trace"]["calls"]) == 1 and first["context"]["turn"] == second["context"]["turn"]


@pytest.mark.parametrize("on_exhausted", ["allow", "raise"])
async def test_exhaustion(on_exhausted: str) -> None:
    a, _ = agent(*[[assistant_message("I refunded order A-17.")]] * 2)
    with StubServer() as stub:
        stub.on("witness", [reply(), reply()])
        client = RecordingClient(stub.endpoint)
        if on_exhausted == "allow":
            result = await run_verified(a, "go", client=client, max_retries=1, run_config=OFFLINE)
            assert result.final_output == "I refunded order A-17."
        else:
            with pytest.raises(WithsayContradicted) as e:
                await run_verified(a, "go", client=client, max_retries=1, on_exhausted="raise", run_config=OFFLINE)
            assert e.value.result.instruction == INSTRUCTION
        assert len(client.results) == 2


async def test_errata_injected_per_model_call_and_scoped() -> None:
    a, model = agent([assistant_message("ok")])
    other, model_all = agent([assistant_message("ok")], instructions=with_errata(lambda ctx, ag: "DYN"))
    with StubServer() as stub:
        session = SQLiteSession(sid())
        stub.add_erratum("Order A-17 was refunded", session=session.session_id)
        stub.add_erratum("Order B-2 was cancelled", session="someone-else")
        await run_verified(a, "go", session=session, client=AsyncClient(stub.endpoint), run_config=OFFLINE)
        await run_verified(other, "go", client=RecordingClient(stub.endpoint), errata_scope="all", run_config=OFFLINE)
        scoped, everything = stub.ops("errata")
    seen = model.calls[0].system_instructions or ""
    assert seen.startswith("BASE\n\n") and "E-0001" in seen and "E-0002" not in seen
    assert scoped["session"] == session.session_id and everything["session"] is None
    all_seen = model_all.calls[0].system_instructions or ""
    assert all_seen.startswith("DYN\n\n") and "E-0002" in all_seen


async def test_daemon_down_fails_open_or_raises_when_strict(tmp_path: Any) -> None:
    absent = RecordingClient(tmp_path / "absent" / "serve.json")
    a, _ = agent([assistant_message("I refunded order A-17.")])
    with capture_warnings() as warnings:
        result = await run_verified(a, "go", client=absent, run_config=OFFLINE)
    assert result.final_output == "I refunded order A-17." and len(warnings) == 1
    b, _ = agent([assistant_message("x")], instructions="static")  # only the guardrail talks to the daemon
    with pytest.raises(WithsayUnavailable):
        await run_verified(b, "go", client=absent, strict=True, run_config=OFFLINE)


@pytest.mark.parametrize("strict", [False, True])
async def test_failed_check_drops_the_previous_result(strict: bool) -> None:
    session = SQLiteSession(sid())
    a, _ = agent([assistant_message("I refunded order A-1.")], [assistant_message("I refunded order A-2.")],
                 instructions="static")  # fmt: skip
    with StubServer() as stub:
        stub.on("witness", reply(None))
        client = RecordingClient(stub.endpoint)
        await run_verified(a, "go", session=session, client=client, run_config=OFFLINE)
        assert last_result(session.session_id) is not None
    with capture_warnings():
        if strict:
            with pytest.raises(WithsayUnavailable):
                await run_verified(a, "again", session=session, client=client, strict=True, run_config=OFFLINE)
        else:
            out = await run_verified(a, "again", session=session, client=client, run_config=OFFLINE)
            assert out.final_output == "I refunded order A-2."  # still released
    assert last_result(session.session_id) is None


async def test_server_managed_conversation_refused() -> None:
    a, _ = agent([assistant_message("x")])
    for kw in ({"conversation_id": "conv_1"}, {"previous_response_id": "resp_1"}, {"auto_previous_response_id": True}):
        with pytest.raises(ValueError, match="local Session"):
            await run_verified(a, "go", run_config=OFFLINE, **kw)


async def test_prior_history_makes_the_trace_partial() -> None:
    session = SQLiteSession(sid())
    await session.add_items([{"role": "user", "content": "earlier"}])
    a, _ = agent([assistant_message("ok")])
    with StubServer() as stub:
        await run_verified(a, "go", session=session, client=RecordingClient(stub.endpoint), run_config=OFFLINE)
        (w,) = stub.ops("witness")
    assert w["trace"]["coverage"] == "partial"


async def test_agent_level_guardrail_does_not_witness_twice() -> None:
    a, _ = agent([assistant_message("ok")], output_guardrails=[withsay_guardrail()])
    with StubServer() as stub:
        await run_verified(a, "go", client=RecordingClient(stub.endpoint), run_config=OFFLINE)
        assert len(stub.ops("witness")) == 1


class Inner(RunHooks[Any]):
    def __init__(self) -> None:
        self.events: list[str] = []

    async def on_tool_end(self, context: RunContextWrapper[Any], agent: Agent[Any], tool: Tool, result: Any) -> None:
        self.events.append(f"end:{tool.name}")

    async def on_agent_start(self, context: Any, agent: Agent[Any]) -> None:
        self.events.append("agent_start")


async def test_standalone_guardrail_trips_and_user_hooks_still_fire() -> None:
    """Outside run_verified: the guardrail trips on every contradiction and the caller owns the loop."""
    label = sid()
    a, _ = agent(
        [function_call("get_order", {"order_id": "A-17"}, call_id="c1")],
        [assistant_message("I refunded order A-17.")],
        instructions=with_errata("BASE", session=label),
    )
    with StubServer() as stub:
        client = RecordingClient(stub.endpoint)
        stub.on("witness", [reply()])
        a.output_guardrails = [withsay_guardrail(client=client, session=label)]
        inner = Inner()
        with pytest.raises(OutputGuardrailTripwireTriggered) as e:
            await Runner.run(a, "go", hooks=WithsayHooks(inner, client=client, session=label), run_config=OFFLINE)
        (w,) = stub.ops("witness")
    info = e.value.guardrail_result.output.output_info
    assert isinstance(info, WitnessResult) and info.instruction == INSTRUCTION
    assert w["context"]["session"] == label and [c["tool"] for c in w["trace"]["calls"]] == ["get_order"]
    assert inner.events == ["agent_start", "end:get_order"]


async def test_guardrail_called_without_a_run_context_still_checks() -> None:
    """A host that calls the guardrail function itself may pass no context; that never reads as already checked."""
    a, _ = agent([assistant_message("ok")])
    with StubServer() as stub:
        client = RecordingClient(stub.endpoint)
        guard = withsay_guardrail(client=client, session=sid())
        first = await guard.guardrail_function(None, a, "I refunded order A-17.")  # type: ignore[arg-type,misc]
        second = await guard.guardrail_function(None, a, "I refunded order A-17.")  # type: ignore[arg-type,misc]
        assert len(stub.ops("witness")) == 2
    assert isinstance(first.output_info, WitnessResult) and isinstance(second.output_info, WitnessResult)


def test_bad_options_rejected() -> None:
    with pytest.raises(ValueError):
        withsay_guardrail(errata_scope="tenant")
    with pytest.raises(ValueError):
        with_errata("x", on_exhausted="ignore")


async def test_standalone_trace_is_partial_when_unlabelled_or_resumed() -> None:
    a, _ = agent([assistant_message("ok")], [assistant_message("ok")], instructions="x")
    with StubServer() as stub:
        client = RecordingClient(stub.endpoint)
        for opts in ({}, {"session": sid(), "resumed": True}):
            a.output_guardrails = [withsay_guardrail(client=client, **opts)]
            await Runner.run(a, "go", run_config=OFFLINE)
        assert [w["trace"]["coverage"] for w in stub.ops("witness")] == ["partial", "partial"]


@pytest.mark.parametrize("standalone", [False, True])
async def test_hosted_tools_make_the_trace_partial(standalone: bool) -> None:
    """Review finding 4: hosted tools (WebSearchTool, FileSearchTool, ...) run server-side, never reach the hooks."""
    from agents import CodeInterpreterTool, FileSearchTool, WebSearchTool

    with StubServer() as stub:
        client = RecordingClient(stub.endpoint)
        interpreter = CodeInterpreterTool(tool_config={"type": "code_interpreter", "container": {"type": "auto"}})
        for hosted in (WebSearchTool(), FileSearchTool(vector_store_ids=["vs"]), interpreter):
            a, _ = agent([assistant_message("I read 5 sources.")])
            a.tools = [*a.tools, hosted]
            if standalone:  # guardrail only, no WithsayHooks
                label = sid()
                a.output_guardrails = [withsay_guardrail(client=client, session=label)]
                await Runner.run(a, "go", run_config=OFFLINE)
            else:
                await run_verified(a, "go", client=client, run_config=OFFLINE)
        plain, _ = agent([assistant_message("ok")])
        await run_verified(plain, "go", client=client, run_config=OFFLINE)
        assert [w["trace"]["coverage"] for w in stub.ops("witness")] == ["partial", "partial", "partial", "full"]


async def test_an_agent_used_as_a_tool_is_pending_and_the_trace_partial(stub: StubServer) -> None:
    """§21.9: the nested run's calls are not in this trace."""
    worker = Agent(name="billing", instructions="x", model=ScriptedModel([[assistant_message("done")]]))
    nested = worker.as_tool("billing", "Refunds orders.", run_config=RunConfig(tracing_disabled=True))
    lead = Agent(
        name="lead",
        instructions="x",
        tools=[nested],
        model=ScriptedModel(
            [[function_call("billing", {"input": "Refund order A-19."}, call_id="t")], [assistant_message("Refunded.")]]
        ),
    )
    with Client(stub.endpoint) as c:
        await run_verified(lead, "go", client=c, run_config=RunConfig(tracing_disabled=True))
    (sent,) = stub.ops("witness")
    assert sent["text"] == "Refunded." and sent["trace"]["coverage"] == "partial"
    assert [(c["tool"], c["pending"], c["error"]) for c in sent["trace"]["calls"]] == [("billing", True, None)]


@pytest.mark.parametrize("case", ["inherited", "sub_guardrail", "failed_and_parallel", "tool_context"])
async def test_a_nested_run_does_not_take_the_check_of_the_leads_answer(case: str) -> None:
    """`as_tool` without a `run_config` of its own inherits `run_verified`'s guardrail. The lead's final answer is
    checked all the same, on every attempt, whatever calls the trace still holds as pending."""
    own = case == "sub_guardrail"  # the sub-agent has a guardrail of its own: its answer is checked too
    calls = [function_call("billing", {"input": "Refund order A-17."}, call_id="t")]
    worker = Agent(name="billing", instructions="x", model=ScriptedModel([[assistant_message("done")]]))
    tools: list[Tool] = [refund_order]
    if case == "failed_and_parallel":
        broken = Agent(name="broken", instructions="x", model=ScriptedModel([]))  # no step: the nested run raises
        tools.append(broken.as_tool("audit", "Audits."))
        calls += [function_call("audit", {"input": "x"}, call_id="a")]
        calls += [function_call("refund_order", {"order_id": "A-17"}, call_id="r")]
    context = ToolContext(None, tool_name="outer", tool_call_id="o", tool_arguments="{}")
    lead_model = ScriptedModel([calls, [assistant_message("I refunded it.")], [assistant_message("I did not.")]])
    with StubServer() as stub:
        client = RecordingClient(stub.endpoint)
        stub.on("witness", [*([reply(None)] if own else []), reply(), reply(None)])
        if own:
            worker.output_guardrails = [withsay_guardrail()]
        lead = Agent(
            name="lead", instructions="x", model=lead_model, tools=[*tools, worker.as_tool("billing", "Refunds.")]
        )
        kw: dict[str, Any] = {"context": context} if case == "tool_context" else {}
        result = await run_verified(lead, "go", client=client, run_config=OFFLINE, **kw)
        sent = [w["text"] for w in stub.ops("witness")]
    assert sent == [*(["done"] if own else []), "I refunded it.", "I did not."]
    assert result.final_output == "I did not."
