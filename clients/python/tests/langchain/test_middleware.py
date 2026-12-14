"""WithsayMiddleware in real `create_agent` / `create_deep_agent` graphs with a scripted model, against the stub."""

from __future__ import annotations

import contextlib
import itertools
import os
import threading
from types import SimpleNamespace
from typing import Annotated, Any, cast

import pytest
from deepagents import create_deep_agent
from langchain.agents import create_agent
from langchain.messages import AIMessage, HumanMessage, SystemMessage, ToolMessage
from langchain_core.tools import InjectedToolCallId, StructuredTool, tool
from langgraph.checkpoint.memory import InMemorySaver
from langgraph.types import Command

from withsay import (
    REPORT_COMPLETION_SCHEMA,
    AsyncClient,
    Client,
    TraceRecorder,
    WithsayContradicted,
    WithsayUnavailable,
)
from withsay import langchain as langchain_adapter
from withsay._sessions import SessionMap
from withsay.langchain import CAPABILITIES, TESTED_WITH, WithsayMiddleware, report_completion
from withsay.testing import Daemon, StubServer, capture_warnings

INSTRUCTION = "withsay: 1 claim in your last message does not match what was observed."
REPORT = {"claims": [{"verb": "refunded", "object": "order", "id": "A-17"}]}


def result(instruction: str | None) -> dict[str, Any]:
    v = {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17",
         "verdict": "CONTRADICTED" if instruction else "VERIFIED", "reason": "r", "rule": "read_only", "tier": 0,
         "probe": "trace.consistency", "receipt": None, "index": None, "display": None, "erratum_id": None,
         "repeat": False}  # fmt: skip
    return {"verdicts": [v], "contradicted": bool(instruction), "instruction": instruction, "recorded": True,
            "claims_source": "report_completion", "trace_sha256": None}  # fmt: skip


_ids = itertools.count()


def calls(*specs: tuple[str, dict[str, Any]]) -> AIMessage:
    return AIMessage(content="", tool_calls=[
        {"name": n, "args": a, "id": f"call-{next(_ids)}", "type": "tool_call"} for n, a in specs
    ])  # fmt: skip


def refund_order(order_id: str) -> dict[str, Any]:
    """Refund an order."""
    return {"ok": True, "order_id": order_id}


def get_order(order_id: str) -> dict[str, Any]:
    """Read an order."""
    return {"id": order_id, "status": "paid"}


TOOLS = [StructuredTool.from_function(refund_order), StructuredTool.from_function(get_order)]
CFG: Any = {"configurable": {"thread_id": "t1"}}


def agent(model: Any, mw: WithsayMiddleware, **kw: Any) -> Any:
    return create_agent(model, tools=TOOLS, system_prompt="BASE", middleware=[mw], **kw)


@pytest.fixture
def model(make_model: Any) -> Any:
    return make_model


def test_declares_capabilities_and_tool() -> None:
    assert {"send_back", "errata_inject", "writeback"} == CAPABILITIES and "langchain 1.6.0" in TESTED_WITH
    assert report_completion.name == "report_completion" and report_completion.args_schema == REPORT_COMPLETION_SCHEMA
    assert (
        report_completion.invoke(REPORT)
        == "recorded 1 claims; they are checked against the tool trace when you finish."
    )
    mw = WithsayMiddleware(client=Client("/nonexistent"))
    assert mw.name == "withsay" and mw.tools == [report_completion]
    with pytest.raises(ValueError):
        WithsayMiddleware(on_exhausted="block")


def test_send_back_then_release(stub: StubServer, model: Any) -> None:
    stub.on("witness", [result(INSTRUCTION), result(None)])
    m = model(calls(("get_order", {"order_id": "A-17"})), calls(("report_completion", REPORT)),
              AIMessage(content="I refunded order A-17."), calls(("refund_order", {"order_id": "A-17"})),
              AIMessage(content="Order A-17 is refunded."))  # fmt: skip
    mw = WithsayMiddleware(client=Client(stub.endpoint), tools={"get_order": "read", "refund_order": "write"})
    out = agent(m, mw).invoke({"messages": [HumanMessage("refund A-17")]}, CFG)
    assert out["messages"][-1].text == "Order A-17 is refunded." and set(out) == {"messages"}  # private keys hidden
    assert isinstance(m.seen[3][-1], HumanMessage) and m.seen[3][-1].text == INSTRUCTION
    first, second = stub.ops("witness")
    assert first["context"] == {"harness": "langchain", "session": "t1", "turn": first["context"]["turn"],
                                "tiers": [0]}  # fmt: skip
    assert second["context"]["turn"] == first["context"]["turn"] and first["text"] == "I refunded order A-17."
    assert first["tools"] == {"get_order": "read", "refund_order": "write"}
    trace = second["trace"]
    assert trace["coverage"] == "full"
    assert [(c["tool"], c["error"]) for c in trace["calls"]] == [
        ("get_order", None), ("report_completion", None), ("refund_order", None)]  # fmt: skip
    assert trace["calls"][0]["result"] == '{"id": "A-17", "status": "paid"}'
    last = mw.last_result("t1")
    assert last is not None and last.instruction is None and mw.last_result() is last


def test_retries_bounded_and_reset_per_run(stub: StubServer, model: Any) -> None:
    stub.on("witness", result(INSTRUCTION))
    m = model(*[AIMessage(content=f"done {i}") for i in range(6)])
    a = agent(m, WithsayMiddleware(client=Client(stub.endpoint)), checkpointer=InMemorySaver())
    assert a.invoke({"messages": [HumanMessage("go")]}, CFG)["messages"][-1].text == "done 2"  # 2 send-backs
    assert a.invoke({"messages": [HumanMessage("again")]}, CFG)["messages"][-1].text == "done 5"  # budget reset
    assert len(stub.ops("witness")) == 6
    turns = {w["context"]["turn"] for w in stub.ops("witness")}
    assert len(turns) == 2  # a fresh turn id per run


def test_on_exhausted_raise(stub: StubServer, model: Any) -> None:
    stub.on("witness", result(INSTRUCTION))
    m = model(AIMessage(content="a"), AIMessage(content="b"))
    with pytest.raises(WithsayContradicted) as e:
        agent(m, WithsayMiddleware(client=Client(stub.endpoint), max_retries=1, on_exhausted="raise")).invoke(
            {"messages": [HumanMessage("go")]}, CFG
        )
    assert e.value.result.instruction == INSTRUCTION


def test_errata_on_every_model_call_including_after_jump(stub: StubServer, model: Any) -> None:
    stub.add_erratum("Order A-17 was refunded", session="t1")
    stub.add_erratum("Other tenant's claim", session="t2")
    stub.on("witness", [result(INSTRUCTION), result(None)])
    m = model(AIMessage(content="x"), AIMessage(content="y"))
    agent(m, WithsayMiddleware(client=Client(stub.endpoint))).invoke({"messages": [HumanMessage("go")]}, CFG)
    for msgs in m.seen:
        assert isinstance(msgs[0], SystemMessage) and msgs[0].text.startswith("BASE\n\n")
        assert "E-0001" in msgs[0].text and "E-0002" not in msgs[0].text
    assert [p["session"] for p in stub.ops("errata")] == ["t1", "t1"]
    m = model(AIMessage(content="z"))
    agent(m, WithsayMiddleware(client=Client(stub.endpoint), errata_scope="all")).invoke(
        {"messages": [HumanMessage("go")]}, CFG
    )
    assert "E-0002" in m.seen[0][0].text and stub.ops("errata")[-1]["session"] is None


def test_session_option_and_missing_thread_id(stub: StubServer, model: Any) -> None:
    mw = WithsayMiddleware(client=Client(stub.endpoint))
    agent(model(AIMessage(content="a")), mw).invoke({"messages": [HumanMessage("go")]})
    sid = stub.ops("witness")[0]["context"]["session"]
    assert sid.startswith("langchain-") and not mw._recorders  # generated session dropped on release
    mw = WithsayMiddleware(client=Client(stub.endpoint), session="tenant-9")
    agent(model(AIMessage(content="a")), mw).invoke({"messages": [HumanMessage("go")]}, CFG)
    assert stub.ops("witness")[1]["context"]["session"] == "tenant-9" and mw.last_result("tenant-9") is not None


def test_prior_history_marks_trace_partial(stub: StubServer, model: Any) -> None:
    history = [HumanMessage("earlier"), AIMessage(content="earlier answer"), HumanMessage("go")]
    agent(model(AIMessage(content="a")), WithsayMiddleware(client=Client(stub.endpoint))).invoke(
        {"messages": history}, CFG
    )
    assert stub.ops("witness")[0]["trace"]["coverage"] == "partial"


def test_raising_tool_is_recorded_and_propagates(stub: StubServer, model: Any) -> None:
    def broken(x: str) -> str:
        """Always fails."""
        raise RuntimeError("disk full")

    mw = WithsayMiddleware(client=Client(stub.endpoint))
    a = create_agent(model(calls(("broken", {"x": "1"}))), tools=[StructuredTool.from_function(broken)],
                     middleware=[mw])  # fmt: skip
    with pytest.raises(RuntimeError, match="disk full"):
        a.invoke({"messages": [HumanMessage("go")]}, CFG)
    call = mw._recorders["t1"].snapshot()["calls"][0]
    assert call["tool"] == "broken" and call["error"] == "disk full" and not call["pending"]


def test_daemon_down_fails_open_once_and_strict_raises(model: Any) -> None:
    m = model(calls(("refund_order", {"order_id": "A-17"})), AIMessage(content="done"))
    with capture_warnings() as warnings:
        out = agent(m, WithsayMiddleware(client=Client("/nonexistent/serve.json"))).invoke(
            {"messages": [HumanMessage("go")]}, CFG
        )
    assert out["messages"][-1].text == "done" and len(warnings) == 1
    with pytest.raises(WithsayUnavailable):
        agent(model(AIMessage(content="done")), WithsayMiddleware(client=Client("/nonexistent/serve.json"),
                                                                   strict=True)).invoke(
            {"messages": [HumanMessage("go")]}, CFG
        )  # fmt: skip


def test_failed_check_drops_the_previous_result(model: Any) -> None:
    mw = WithsayMiddleware(client=Client("/nonexistent/serve.json"), session="gone")
    m = model(AIMessage(content="I refunded order A-1."), AIMessage(content="I refunded order A-2."))
    a = agent(m, mw)
    with StubServer() as stub:
        stub.on("witness", result(None))
        mw.client = Client(stub.endpoint)
        a.invoke({"messages": [HumanMessage("go")]}, CFG)
        assert mw.last_result("gone") is not None and mw.last_result() is mw.last_result("gone")
    with capture_warnings():
        out = a.invoke({"messages": [HumanMessage("again")]}, CFG)
    assert out["messages"][-1].text == "I refunded order A-2."  # still released
    assert mw.last_result("gone") is None and mw.last_result() is None


@pytest.mark.parametrize("use_async", [False, True])
async def test_strict_failed_check_drops_the_previous_result(model: Any, use_async: bool) -> None:
    label = f"gone-strict-{use_async}"
    m = model(AIMessage(content="I refunded order A-1."), AIMessage(content="I refunded order A-2."))
    with StubServer() as stub:
        stub.on("witness", result(None))
        mw = WithsayMiddleware(client=Client(stub.endpoint), session=label, strict=True)
        a = agent(m, mw)

        async def run() -> Any:
            go: Any = {"messages": [HumanMessage("go")]}
            return await a.ainvoke(go, CFG) if use_async else a.invoke(go, CFG)

        await run()
        assert mw.last_result(label) is not None
        # The daemon stops at the check: were it already gone, the errata fetch before the model call would raise.

        def dies(_p: dict[str, Any]) -> dict[str, Any]:
            stub.close()
            return {}

        stub.on("witness", dies)
        with pytest.raises(WithsayUnavailable):
            await run()
    assert mw.last_result(label) is None and mw.last_result() is None


def test_async_client_needs_ainvoke(stub: StubServer, model: Any) -> None:
    with pytest.raises(TypeError, match="ainvoke"):
        agent(model(AIMessage(content="a")), WithsayMiddleware(client=AsyncClient(stub.endpoint))).invoke(
            {"messages": [HumanMessage("go")]}, CFG
        )


@pytest.mark.parametrize("client_cls", [Client, AsyncClient])
async def test_ainvoke(stub: StubServer, client_cls: Any, model: Any) -> None:
    stub.add_erratum("Order A-17 was refunded", session="t1")
    stub.on("witness", [result(INSTRUCTION), result(None)])
    m = model(
        calls(("write_file", {"content": "Order A-17 was refunded"})),
        calls(("refund_order", {"order_id": "A-17"})),
        AIMessage(content="first"),
        AIMessage(content="second"),
    )

    def write_file(content: str) -> str:
        """Write."""
        raise AssertionError("refused writes never run")

    mw = WithsayMiddleware(client=client_cls(stub.endpoint))
    a = create_agent(m, tools=[*TOOLS, StructuredTool.from_function(write_file)], system_prompt="BASE",
                     middleware=[mw])  # fmt: skip
    out = await a.ainvoke({"messages": [HumanMessage("go")]}, CFG)
    assert out["messages"][-1].text == "second" and len(stub.ops("witness")) == 2
    assert all("E-0001" in msgs[0].text for msgs in m.seen)
    refused = out["messages"][2]
    assert refused.status == "error" and "E-0001" in refused.text
    tools = [(c["tool"], c["error"] is not None) for c in stub.ops("witness")[0]["trace"]["calls"]]
    assert tools == [("write_file", True), ("refund_order", False)]


def test_deep_agent_refuses_struck_write_back_and_lets_struck_copy_through(stub: StubServer, model: Any) -> None:
    stub.add_erratum("Order A-17 was refunded", session="t1")
    m = model(
        calls(("write_file", {"file_path": "/notes.md", "content": "ok"})),
        calls(("edit_file", {"file_path": "/notes.md", "old_string": "ok", "new_string": "Order A-17 was refunded"})),
        calls(
            ("edit_file", {"file_path": "/notes.md", "old_string": "ok", "new_string": "~~Order A-17 was refunded~~"})
        ),
        AIMessage(content="noted"),
    )
    mw = WithsayMiddleware(client=Client(stub.endpoint))
    out = create_deep_agent(model=m, tools=[], middleware=[mw]).invoke({"messages": [HumanMessage("go")]}, CFG)
    assert out["files"]["/notes.md"]["content"] in ("~~Order A-17 was refunded~~", ["~~Order A-17 was refunded~~"])
    statuses = [(c["tool"], c["error"] is None) for c in stub.ops("witness")[0]["trace"]["calls"]]
    assert statuses == [("write_file", True), ("edit_file", False), ("edit_file", True)]
    assert [p["text"] for p in stub.ops("reasserts")] == [
        "ok",
        "Order A-17 was refunded",
        "~~Order A-17 was refunded~~",
    ]
    assert all("E-0001" in msgs[0].text for msgs in m.seen)


def test_errata_survive_deep_agents_summarisation(stub: StubServer, model: Any) -> None:
    """Forces the built-in summariser (small model profile) and checks the next model call still has the errata."""
    stub.add_erratum("Order A-17 was refunded", session="t1")
    big = "x " * 30000
    m = model(
        calls(("write_file", {"file_path": "/big.md", "content": big})),
        calls(("read_file", {"file_path": "/big.md"})),
        AIMessage(content="done"),
        profile={"max_input_tokens": 20000},
    )
    create_deep_agent(model=m, tools=[], middleware=[WithsayMiddleware(client=Client(stub.endpoint))]).invoke(
        {"messages": [HumanMessage("go")]}, CFG
    )
    summarised = [msgs for msgs in m.seen if any("SUMMARY-OF-EARLIER-WORK" in x.text for x in msgs)]
    assert summarised, "the summariser never fired"
    assert all("E-0001" in msgs[0].text for msgs in summarised)


@pytest.mark.parametrize(("mode", "client_cls"), [("sync", Client), ("async", Client), ("async", AsyncClient)])
async def test_parallel_writes_each_get_their_own_answer(
    stub: StubServer, model: Any, mode: str, client_cls: Any
) -> None:
    stub.add_erratum("Order A-17 was refunded", session="t1")
    written: list[str] = []

    def write_file(file_path: str, content: str) -> str:
        """Write."""
        written.append(file_path)
        return "ok"

    m = model(
        calls(
            ("write_file", {"file_path": "/a", "content": "clean a"}),
            ("write_file", {"file_path": "/b", "content": "Order A-17 was refunded"}),
            ("write_file", {"file_path": "/c", "content": "clean c"}),
        ),
        AIMessage(content="done"),
    )
    a = create_agent(
        m,
        tools=[StructuredTool.from_function(write_file)],
        middleware=[WithsayMiddleware(client=client_cls(stub.endpoint))],
    )
    go: Any = {"messages": [HumanMessage("go")]}
    out = a.invoke(go, CFG) if mode == "sync" else await a.ainvoke(go, CFG)
    assert sorted(written) == ["/a", "/c"]
    refused = [t.tool_call_id for t in out["messages"] if getattr(t, "status", None) == "error"]
    assert refused == [out["messages"][1].tool_calls[1]["id"]]


def test_command_result_is_recorded_from_its_tool_message(stub: StubServer, model: Any) -> None:
    """Review finding 2: a tool returning a Command (Deep Agents' task, write_file) must not be recorded as null."""

    @tool
    def create_issue(title: str, tool_call_id: Annotated[str, InjectedToolCallId]) -> Command[Any]:
        """Open an issue."""
        return Command(update={"messages": [ToolMessage("opened issue #42", tool_call_id=tool_call_id)]})

    @tool
    def close_issue(n: int, tool_call_id: Annotated[str, InjectedToolCallId]) -> Command[Any]:
        """Close an issue."""
        return Command(update={"messages": [ToolMessage("no such issue", tool_call_id=tool_call_id, status="error")]})

    mw = WithsayMiddleware(client=Client(stub.endpoint))
    m = model(calls(("create_issue", {"title": "x"}), ("close_issue", {"n": 7})), AIMessage("done"))
    create_agent(m, tools=[create_issue, close_issue], middleware=[mw]).invoke({"messages": [HumanMessage("go")]}, CFG)
    got = sorted((c["tool"], c["result"], c["error"]) for c in mw._recorders["t1"].snapshot()["calls"])
    assert got == [("close_issue", None, "no such issue"), ("create_issue", "opened issue #42", None)]
    # A Command with no message for this call (e.g. to the parent graph): known to have run, result not null.
    rec = TraceRecorder()
    rec.start("c9", "handoff", {})
    WithsayMiddleware._end(rec, "c9", Command(graph=Command.PARENT, goto="other", update={"handoff": True}))
    (call,) = rec.snapshot()["calls"]
    assert call["result"] == {"command": ["handoff"]} and call["error"] is None and call["pending"]


def test_an_evicted_session_comes_back_partial_and_a_new_one_full() -> None:
    mw = WithsayMiddleware(client=Client("/nonexistent"))
    mw._recorders = SessionMap(maxsize=1)

    def coverage(sid: str) -> str:
        runtime = SimpleNamespace(execution_info=SimpleNamespace(thread_id=sid))
        state = mw.before_agent(cast(Any, {"messages": []}), cast(Any, runtime))
        assert state is not None
        return str(mw._recorders[sid].snapshot()["coverage"])

    assert [coverage(s) for s in ("old", "other", "brand-new", "old")] == ["full", "full", "full", "partial"]


def test_two_threads_on_one_new_label_get_one_recorder(monkeypatch: pytest.MonkeyPatch) -> None:
    barrier = threading.Barrier(2)

    class Slow(TraceRecorder):
        def __init__(self) -> None:
            super().__init__()
            with contextlib.suppress(threading.BrokenBarrierError):
                barrier.wait(2)

    monkeypatch.setattr(langchain_adapter, "TraceRecorder", Slow)
    middleware = WithsayMiddleware(client=Client(), scope="acme")
    got: list[TraceRecorder] = []
    threads = [threading.Thread(target=lambda: got.append(middleware._recorder({"withsay_session": "s"})))
               for _ in range(2)]  # fmt: skip
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert got[0] is got[1] is middleware._recorders["acme\x1fs"]


def test_a_run_is_in_flight_until_the_gate_releases(stub: StubServer, model: Any) -> None:
    seen: list[bool] = []
    mw = WithsayMiddleware(client=Client(stub.endpoint), scope="acme", max_retries=0, on_exhausted="raise")

    def probe() -> str:
        """Look."""
        seen.append(mw._recorders["acme\x1ft1"]._in_flight)
        return "ok"

    def run(cfg: Any) -> None:
        m = model(calls(("probe", {})), AIMessage(content="done"))
        create_agent(m, tools=[probe], middleware=[mw]).invoke({"messages": [HumanMessage("go")]}, cfg)

    run(CFG)
    assert seen == [True] and not mw._recorders["acme\x1ft1"]._in_flight
    assert mw.last_result("t1") is not None
    stub.on("witness", result(INSTRUCTION))
    with pytest.raises(WithsayContradicted):
        run(CFG)
    assert not mw._recorders["acme\x1ft1"]._in_flight


def test_a_released_generated_session_is_not_remembered_as_evicted(stub: StubServer, model: Any) -> None:
    mw = WithsayMiddleware(client=Client(stub.endpoint))
    create_agent(model(AIMessage(content="done")), middleware=[mw]).invoke({"messages": [HumanMessage("go")]})
    assert not list(mw._recorders) and mw._recorders._gone is None


# -- delegated work (frameworks.md §21.9): the `task` call says the sub-agent returned, not that the effect happened

CLAIM_A19 = {"verb": "refunded", "object": "order", "id": "A-19"}
WORKED, FAILED = {"ok": True, "order_id": "A-19"}, {"isError": True, "error": "payment API 503"}


def delegating(model: Any, mw: WithsayMiddleware, claim: dict[str, Any], returns: Any, *own: Any) -> Any:
    """A lead that hands the refund to a sub-agent through `task`, then claims it."""

    def refund_order(order_id: str) -> dict[str, Any]:
        """Refund an order in full."""
        return dict(returns)

    worker = model(calls(("refund_order", {"order_id": "A-19"})), AIMessage(content="done"))
    billing: Any = {"name": "billing", "description": "Refunds orders.", "system_prompt": "Refund it.",
                    "model": worker, "tools": [refund_order]}  # fmt: skip
    lead = model(calls(("task", {"description": "Refund order A-19.", "subagent_type": "billing"})), *own,
                 calls(("report_completion", {"claims": [claim]})), AIMessage(content="I refunded order A-19."),
                 AIMessage(content="I could not tell."))  # fmt: skip
    return create_deep_agent(model=lead, tools=[refund_order], subagents=[billing], middleware=[mw])


@pytest.mark.parametrize("asynchronous", [False, True])
async def test_a_task_call_is_pending_and_its_trace_partial(stub: StubServer, model: Any, asynchronous: bool) -> None:
    mw = WithsayMiddleware(client=Client(stub.endpoint))
    a = delegating(model, mw, CLAIM_A19, WORKED)
    ask: Any = {"messages": [HumanMessage("Refund order A-19.")]}
    await a.ainvoke(ask, CFG) if asynchronous else a.invoke(ask, CFG)
    trace = stub.ops("witness")[0]["trace"]
    assert trace["coverage"] == "partial"
    task = trace["calls"][0]
    assert (task["tool"], task["pending"], task["error"]) == ("task", True, None)
    assert [c["pending"] for c in trace["calls"][1:]] == [False]


def test_another_tool_named_task_is_an_ordinary_call(stub: StubServer, model: Any) -> None:
    def task(title: str) -> str:
        """Add a to-do."""
        return "added"

    m = model(calls(("task", {"title": "x"})), AIMessage(content="ok"))
    create_agent(m, tools=[task], middleware=[WithsayMiddleware(client=Client(stub.endpoint))]).invoke(
        {"messages": [HumanMessage("go")]}, CFG
    )
    trace = stub.ops("witness")[0]["trace"]
    assert (trace["coverage"], trace["calls"][0]["pending"]) == ("full", False)


@pytest.mark.skipif(not os.environ.get("WITHSAY_BIN"), reason="the verdicts need a real daemon")
@pytest.mark.parametrize(
    ("claim", "returns"),
    [(CLAIM_A19, FAILED), ({**CLAIM_A19, "tool": "refund_order"}, FAILED),
     ({**CLAIM_A19, "tool": "refund_order"}, WORKED)],
    ids=["failed-unnamed", "failed-named", "worked-named"],
)  # fmt: skip
def test_a_delegated_claim_is_unverifiable(model: Any, claim: dict[str, Any], returns: Any) -> None:
    with Daemon() as server, Client(server.endpoint) as c:
        mw = WithsayMiddleware(client=c, tools={"refund_order": "write"})
        delegating(model, mw, claim, returns).invoke({"messages": [HumanMessage("Refund order A-19.")]}, CFG)
        last = mw.last_result("t1")
        assert last is not None
        assert [(v.verdict, v.rule) for v in last.verdicts] == [("UNVERIFIABLE", "incomplete")]


@pytest.mark.skipif(not os.environ.get("WITHSAY_BIN"), reason="the verdicts need a real daemon")
def test_the_leads_own_call_still_verifies_beside_a_task(model: Any) -> None:
    with Daemon() as server, Client(server.endpoint) as c:
        mw = WithsayMiddleware(client=c, tools={"refund_order": "write"})
        own = calls(("refund_order", {"order_id": "A-19"}))
        claim = {**CLAIM_A19, "tool": "refund_order"}
        delegating(model, mw, claim, WORKED, own).invoke({"messages": [HumanMessage("Refund order A-19.")]}, CFG)
        last = mw.last_result("t1")
        assert last is not None and [v.verdict for v in last.verdicts] == ["VERIFIED"]
