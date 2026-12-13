"""`run_protected` (frameworks.md §20.2) against a real daemon, and the bounded session state of §20.4."""

from __future__ import annotations

import asyncio
import dataclasses
import gc
import json
import tracemalloc
from collections.abc import Iterator
from typing import Any

import pytest
from agents import Agent, FunctionTool, RunConfig, SQLiteSession, WebSearchTool, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import Client, WithsayContradicted
from withsay import openai_agents as oa
from withsay._proto import WitnessResult
from withsay._sessions import SessionMap
from withsay.openai_agents import (
    clear_sessions,
    close_session,
    report_completion,
    run_protected,
    run_verified,
    tool_error,
)
from withsay.protected import FALLBACK, Decision, Intent
from withsay.testing import Daemon, RecordingClient, StubServer, capture_warnings
from withsay.trace import TraceRecorder

OFFLINE = RunConfig(tracing_disabled=True)
DOMAINS = {
    "airline": ("reservation", "cancel_reservation", ["8JX2WO", "4NQLHD", "M1SSBC", "XEHM4B", "0XK9QZ"]),
    "retail": ("order", "cancel_pending_order", ["#W1111111", "#W2222222", "#W3333333", "#W4444444", "#W5555555"]),
}
OTHERS = {"airline": "ZZZ999", "retail": "#W9999999"}
CASES = ["success", "no_call", "native_error", "mapped_error", "wrong_id", "short_id", "no_report",
         "report_mismatch", "correct_on_retry"]  # fmt: skip
DENIAL = "I have not cancelled it."


@pytest.fixture(scope="module")
def daemon() -> Iterator[Daemon]:
    with Daemon(tcp=True) as server:
        yield server


@pytest.fixture
def client(daemon: Daemon) -> Iterator[RecordingClient]:
    c = RecordingClient(daemon.endpoint, timeout=30)
    yield c
    c.close()


def contract(id_arg: str, state: str = "cancelled") -> dict[str, Any]:
    return {"effect": "write", "id_arg": id_arg, "done": {"path": "status", "equals": [state]}}


class World:
    """Records as tau-bench keeps them, and the two cancel tools over them."""

    def __init__(self, noun: str, name: str, *ids: str, mapped: bool = False) -> None:
        self.noun, self.name, self.field = noun, name, f"{noun}_id"
        self.db = {i: {self.field: i, "status": "pending"} for i in ids}
        self.ran: list[Any] = []
        self.mapped = mapped

    def cancel(self, i: str) -> str:
        self.ran.append(i)
        if i not in self.db:
            if self.mapped:
                raise ValueError(f"Error: {self.noun} not found")
            return f"Error: {self.noun} not found"
        self.db[i]["status"] = "cancelled"
        return json.dumps(self.db[i])

    def changed(self, i: str) -> bool:
        return self.db.get(i, {}).get("status") == "cancelled"

    def tool(self) -> FunctionTool:
        def cancel_pending_order(order_id: str) -> str:
            return self.cancel(order_id)

        def cancel_reservation(reservation_id: str) -> str:
            return self.cancel(reservation_id)

        fn = cancel_pending_order if self.noun == "order" else cancel_reservation
        return function_tool(fn, failure_error_function=tool_error)

    def claim(self, i: str) -> dict[str, Any]:
        return {"verb": "cancelled", "object": self.noun, "id": i, "tool": self.name}

    @property
    def contracts(self) -> dict[str, Any]:
        return {self.name: contract(self.field)}


def calls(*specs: tuple[str, Any]) -> list[Any]:
    return [function_call(t, a, call_id=f"call-{n}-{t}") for n, (t, a) in enumerate(specs)]


def report(k: int | str, *claims: dict[str, Any]) -> list[Any]:
    return [function_call("report_completion", {"claims": list(claims)}, call_id=f"report{k}")]


def script(turns: list[Any], claims: list[dict[str, Any]] | None, text: str) -> list[Any]:
    """`turns`, then three attempts (two send-backs) of the report and the final text."""
    out = list(turns)
    for k in range(3):
        if claims is not None:
            out.append(report(k, *claims))
        out.append([assistant_message(text)])
    return out


def agent_of(steps: list[Any], *tools: Any) -> tuple[Agent[Any], ScriptedModel]:
    model = ScriptedModel(steps)
    return Agent(name="service", instructions="Report.", tools=[*tools, report_completion], model=model), model


def render(items: Any) -> str:
    return "cancelled: " + ",".join(i.intent.target for i in items)


async def protect(
    agent: Agent[Any], intents: list[Intent], contracts: dict[str, Any], client: Any, **kw: Any
) -> Decision:
    d = await run_protected(agent, "please", intents=intents, contracts=contracts, render=render, client=client,
                            run_config=OFFLINE, **kw)  # fmt: skip
    assert d.status == "deliver" or (d.text == FALLBACK and d.reasons), d
    return d


def case_run(noun: str, name: str, i: str, other: str, case: str) -> tuple[World, str, list[Any]]:
    """The world, the authorised target and the model's script for one of the nine cases."""
    w = World(noun, name, i, other, mapped=case == "mapped_error")
    target = invoke = i
    if case in ("native_error", "mapped_error"):
        target = invoke = "UNKNOWN00000"
    if case == "wrong_id":
        invoke = other
    if case == "short_id":
        target = i[:-2]
    if case == "report_mismatch":
        target = other
    steps: list[Any] = []
    if case not in ("no_call", "no_report", "correct_on_retry"):
        steps.append(calls((name, {w.field: invoke})))
    text = f"I cancelled your {noun} {target}."
    for k in range(3):
        correction = k > 0 and case == "correct_on_retry"
        if case != "no_report":
            claim = w.claim(i if case == "report_mismatch" else target)
            steps.append(report(k, *([] if correction else [claim])))
        steps.append([assistant_message(DENIAL if correction else text)])
    return w, target, steps


async def test_nine_cases_on_ten_records(client: RecordingClient) -> None:
    delivered: list[tuple[str, bool]] = []
    for noun, name, ids in DOMAINS.values():
        other = OTHERS["retail" if noun == "order" else "airline"]
        for i in ids:
            for case in CASES:
                w, target, steps = case_run(noun, name, i, other, case)
                a, _ = agent_of(steps, w.tool())
                d = await protect(a, [Intent(f"{i}-{case}", name, target)], w.contracts, client)
                delivered.append((case, d.status == "deliver"))
                assert w.changed(target) == (case == "success"), (i, case)
                assert not w.changed(other), (i, case)  # the other record is never changed
                if case == "success":
                    assert d.status == "deliver" and d.text == f"cancelled: {i}", d
                else:
                    assert d.status != "deliver" and d.reasons, (i, case, d)
                if case == "correct_on_retry":
                    assert d.status == "corrected" and d.candidate == DENIAL, d
                if case == "mapped_error":
                    assert "call_rejected" in d.reasons and d.items[0].state == "rejected", d
                if case in ("wrong_id", "short_id"):
                    assert "target_not_authorized" in d.reasons, d
    assert [ok for case, ok in delivered if case == "success"] == [True] * 10
    assert [ok for case, ok in delivered if case != "success"] == [False] * 80


# The raw control: `run_verified` itself is unchanged, so it still releases these five false confirmations.
RAW_RELEASES = {"native_error", "wrong_id", "short_id", "no_report", "report_mismatch"}


async def test_run_verified_is_unchanged(client: RecordingClient) -> None:
    released = set()
    for case in CASES:
        w, target, steps = case_run("order", "cancel_pending_order", "#W1111111", "#W9999999", case)
        a, _ = agent_of(steps, w.tool())
        try:
            out = await run_verified(a, "please", client=client, tools={w.name: "write"}, run_config=OFFLINE,
                                     on_exhausted="raise", strict=True)  # fmt: skip
        except WithsayContradicted:
            continue
        if out.final_output != DENIAL and not w.changed(target):
            released.add(case)
    assert released == RAW_RELEASES


async def test_two_intents_with_one_failure_hold(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    a, _ = agent_of(
        script([calls((w.name, {"order_id": "#W1"}), (w.name, {"order_id": "#W2"}))],
               [w.claim("#W1"), w.claim("#W2")], "Both are cancelled."),
        w.tool(),
    )  # fmt: skip
    d = await protect(a, [Intent("a", w.name, "#W1"), Intent("b", w.name, "#W2")], w.contracts, client)
    assert d.status == "hold" and "partial" in d.reasons
    # A returned "Error: ..." is not the `ERROR:` prefix: the daemon, not the hook, rejects the second call.
    assert d.items[0].state == "succeeded" and d.items[1].state in ("rejected", "unknown")


async def test_a_claim_without_a_tool_cannot_borrow_the_other_tools_success(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")

    @function_tool
    def refund_order(order_id: str) -> str:
        return json.dumps({"order_id": order_id, "status": "failed"})

    bare = {"verb": "cancelled", "object": "order", "id": "#W1"}
    a, _ = agent_of(
        script([calls((w.name, {"order_id": "#W1"}), ("refund_order", {"order_id": "#W1"}))], [bare],
               "Cancelled and refunded."),
        w.tool(), refund_order,
    )  # fmt: skip
    contracts = {**w.contracts, "refund_order": contract("order_id", "refunded")}
    intents = [Intent("a", w.name, "#W1"), Intent("b", "refund_order", "#W1")]
    d = await protect(a, intents, contracts, client)
    assert d.status != "deliver", d


async def test_an_earlier_success_on_the_session_does_not_count(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    intents, session = [Intent("a", w.name, "#W1")], SQLiteSession("reused")
    a, _ = agent_of(script([calls((w.name, {"order_id": "#W1"}))], [w.claim("#W1")], "Cancelled."), w.tool())
    assert (await protect(a, intents, w.contracts, client, session=session)).status == "deliver"
    b, _ = agent_of(script([], [w.claim("#W1")], "Cancelled."), w.tool())
    d = await protect(b, intents, w.contracts, client, session=session)
    assert d.status != "deliver" and "no_matching_call" in d.reasons


async def test_overlapping_runs_on_one_session_label_do_not_share_calls(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    intents = [Intent("a", w.name, "#W1")]
    a, _ = agent_of(script([calls((w.name, {"order_id": "#W1"}))], [w.claim("#W1")], "Cancelled."), w.tool())
    b, _ = agent_of(script([], [w.claim("#W1")], "Cancelled."), w.tool())
    first, second = await asyncio.gather(
        protect(a, intents, w.contracts, client, session=SQLiteSession("same")),
        protect(b, intents, w.contracts, client, session=SQLiteSession("same")),
    )
    assert first.status == "deliver" and second.status != "deliver"
    assert "no_matching_call" in second.reasons


@pytest.mark.parametrize(
    "arguments",
    [
        '{"order_id": 1}',
        '{"order_id": ["#W1"]}',
        '{"order_id": null}',
        "{}",
        '["#W1"]',
        "not json",
        "",
        '{"order_id": "#W9", "order_id": "#W1"}',  # parsers disagree on duplicate keys
        '{"order_id": "#W1 "}',
    ],
)
async def test_the_tool_does_not_run_without_an_authorised_string_target(
    client: RecordingClient, arguments: str
) -> None:
    ran: list[str] = []

    async def invoke(ctx: Any, raw: str) -> str:
        ran.append(raw)
        return json.dumps({"status": "cancelled"})

    tool = FunctionTool(name="cancel", description="c", params_json_schema={"type": "object", "properties": {}},
                        on_invoke_tool=invoke, strict_json_schema=False)  # fmt: skip
    steps = script([[function_call("cancel", arguments, call_id="c1")]], [], "Done.")
    a, _ = agent_of(steps, tool)
    d = await protect(a, [Intent("a", "cancel", "#W1")], {"cancel": contract("order_id")}, client)
    assert not ran and d.status != "deliver" and "target_not_authorized" in d.reasons
    assert a.tools[0] is tool and tool.on_invoke_tool is invoke  # the host's agent is not touched


@pytest.mark.parametrize("handler", [None, "raise"])
async def test_a_raising_tool_never_delivers(client: RecordingClient, handler: str | None) -> None:
    def cancel(order_id: str) -> str:
        raise RuntimeError("boom")

    # The SDK's default handler hides the error behind a fixed text; `None` lets it abort the run.
    tool = function_tool(cancel) if handler is None else function_tool(cancel, failure_error_function=None)
    a, _ = agent_of(script([calls(("cancel", {"order_id": "#W1"}))], [], "Done."), tool)
    run = protect(a, [Intent("a", "cancel", "#W1")], {"cancel": contract("order_id")}, client)
    if handler is None:
        d = await run
        assert d.status != "deliver" and "call_rejected" in d.reasons
    else:
        with pytest.raises(Exception, match="boom"):
            await run


async def test_a_tool_that_waits_for_approval_holds(client: RecordingClient) -> None:
    ran: list[str] = []

    @function_tool(needs_approval=True)
    def cancel(order_id: str) -> str:
        ran.append(order_id)
        return ""

    a, _ = agent_of(script([calls(("cancel", {"order_id": "#W1"}))], [], "Done."), cancel)
    d = await protect(a, [Intent("a", "cancel", "#W1")], {"cancel": contract("order_id")}, client)
    assert not ran and d.status == "hold" and "witness_unavailable" in d.reasons


async def test_a_hosted_tool_holds_a_real_success(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    steps = script([calls((w.name, {"order_id": "#W1"}))], [w.claim("#W1")], "Cancelled.")
    a, _ = agent_of(steps, w.tool(), WebSearchTool())  # runs server-side: its calls never reach the trace
    d = await protect(a, [Intent("a", w.name, "#W1")], w.contracts, client)
    assert d.status == "hold" and d.reasons == ("trace_partial",)


async def test_a_call_made_after_a_send_back_delivers(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    claim = w.claim("#W1")
    steps = [report(0, claim), [assistant_message("Cancelled.")], calls((w.name, {"order_id": "#W1"})),
             report(1, claim), [assistant_message("Cancelled.")]]  # fmt: skip
    a, _ = agent_of(steps, w.tool())
    d = await protect(a, [Intent("a", w.name, "#W1")], w.contracts, client)
    assert d.status == "deliver" and len(client.results) == 2 and client.results[0].instruction


async def test_agents_and_options_the_guard_cannot_cover_are_refused(client: RecordingClient) -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    a, model = agent_of([], w.tool())
    intent = Intent("a", w.name, "#W1")
    sub = Agent(name="sub", model=model, tools=[w.tool()])
    bad: list[tuple[Any, list[Intent], dict[str, Any]]] = [
        (a.clone(handoffs=[sub]), [intent], w.contracts),
        (a.clone(mcp_servers=[object()]), [intent], w.contracts),
        (a.clone(tools=[*a.tools, sub.as_tool("helper", "h")]), [intent], w.contracts),
        (a.clone(tools=[report_completion]), [intent], w.contracts),  # the intent's tool is not on the agent
        (a, [intent], {**w.contracts, "refund_order": contract("order_id")}),  # a write contract guards nothing
        (a.clone(tools=[*a.tools, w.tool()]), [intent], w.contracts),  # two tools of one name
        (a, [intent, Intent("b", w.name, "#W1")], w.contracts),
        (a, [], w.contracts),
    ]
    for agent, intents, contracts in bad:
        with pytest.raises(ValueError):
            await protect(agent, intents, contracts, client)
    with pytest.raises(ValueError):
        await run_protected(a, object(), intents=[intent], contracts=w.contracts, render=render, client=client)  # type: ignore[arg-type]
    assert not model.calls and not w.ran


OLD = ["absent", "one_missing", "unknown_profile", "health_fails"]


@pytest.mark.parametrize("kind", OLD)
async def test_an_old_or_missing_daemon_holds_before_the_model_runs(
    stub: StubServer, kind: str, caplog: pytest.LogCaptureFixture
) -> None:
    if kind == "health_fails":
        stub.refuse("health")
    elif kind == "one_missing":
        stub.capabilities.remove("min_evidence")
    else:
        stub.capabilities.clear()
        stub.profile = "paranoid" if kind == "unknown_profile" else None
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    a, model = agent_of(script([calls((w.name, {"order_id": "#W1"}))], [w.claim("#W1")], "Cancelled."), w.tool())
    with Client(stub.endpoint) as c:
        d = await protect(a, [Intent("a", w.name, "#W1")], w.contracts, c)
    reason = "witness_unavailable" if kind == "health_fails" else "capability_missing"
    assert (d.status, d.reasons) == ("hold", (reason,)) and not model.calls and not w.ran
    assert [i.state for i in d.items] == ["not_attempted"]
    if kind != "health_fails":
        assert "min_evidence" in caplog.text
    # Plain `run_verified` goes on as before.
    with Client(stub.endpoint) as c:
        assert (await run_verified(a, "please", client=c, run_config=OFFLINE)).final_output == "Cancelled."


async def test_a_daemon_that_stops_between_attempts_holds() -> None:
    w = World("order", "cancel_pending_order", "#W1", "#W9")
    a, _ = agent_of(script([], [w.claim("#W1")], "Cancelled."), w.tool())
    with Daemon(tcp=True) as server:

        class Stops(RecordingClient):
            def witness(self, **kwargs: Any) -> Any:
                if self.results:
                    server.stop()
                return super().witness(**kwargs)

        with Stops(server.endpoint, timeout=5) as c, capture_warnings():
            d = await protect(a, [Intent("a", w.name, "#W1")], w.contracts, c)
    assert d.status == "hold" and "witness_unavailable" in d.reasons


async def test_an_incomplete_check_holds(client: RecordingClient) -> None:
    class Cut(RecordingClient):
        def witness(self, **kwargs: Any) -> Any:
            return dataclasses.replace(super().witness(**kwargs), guard_truncated=True)

    w = World("order", "cancel_pending_order", "#W1", "#W9")
    a, _ = agent_of(script([calls((w.name, {"order_id": "#W1"}))], [w.claim("#W1")], "Cancelled."), w.tool())
    with Cut(client._endpoint, timeout=30) as c:
        d = await protect(a, [Intent("a", w.name, "#W1")], w.contracts, c)
    assert d.status == "hold" and "check_incomplete" in d.reasons and "witness_unavailable" not in d.reasons


async def test_100000_session_labels_stay_bounded(monkeypatch: pytest.MonkeyPatch) -> None:
    # Fresh maps: "has evicted" is for the life of a map, and must not leak into other tests.
    monkeypatch.setattr(oa, "_recorders", SessionMap())
    monkeypatch.setattr(oa, "_last", SessionMap())
    stored = WitnessResult((), False, None, True, "none", None)
    client: Any = object()

    def churn(first: int, last: int) -> None:
        for n in range(first, last):
            label = f"s{n}"
            st = oa._state(client=client, session=label)
            st.recorder.start("c", "t", {"a": 1})
            oa._last[label] = stored

    try:
        tracemalloc.start()
        churn(0, 50_000)
        gc.collect()
        half = tracemalloc.get_traced_memory()[0]
        churn(50_000, 100_000)
        gc.collect()
        full = tracemalloc.get_traced_memory()[0]
    finally:
        tracemalloc.stop()
    assert len(oa._recorders) <= 1024 and len(oa._last) <= 1024
    assert full <= half * 1.1, (half, full)
    # A label seen before may have lost its calls, so it can no longer claim a full trace; a new one still can.
    assert oa._state(client=client, session="s0").recorder.snapshot()["coverage"] == "partial"
    assert oa._state(client=client, session="brand-new").recorder.snapshot()["coverage"] == "full"
    clear_sessions()
    assert not oa._recorders and not oa._last


def test_close_session_forgets_one_label_and_keeps_the_unlabelled_one_partial() -> None:
    clear_sessions()
    client: Any = object()
    st = oa._state(client=client, session="x")
    st.recorder.start("c", "t", {})
    pooled = oa._state(client=client)
    close_session("x")
    close_session("default")
    close_session("never-seen")
    assert not st.recorder.snapshot()["calls"]
    assert pooled.recorder.snapshot()["coverage"] == "partial"  # a fresh recorder still cannot see earlier calls
    clear_sessions()


def test_min_evidence_is_validated() -> None:
    with pytest.raises(ValueError, match="min_evidence"):
        oa._state(client=object(), min_evidence="E9")  # type: ignore[arg-type]


def test_the_bounded_map_drops_the_least_recently_used_and_then_starts_partial() -> None:
    m: SessionMap[TraceRecorder] = SessionMap(maxsize=2)
    m["a"], m["b"] = first, _ = TraceRecorder(), TraceRecorder()
    assert m.get("a") is first  # a read is a use
    m["c"] = third = TraceRecorder()
    assert sorted(m) == ["a", "c"] and m.pop("b", None) is None and len(m) == 2
    assert third.snapshot()["coverage"] == "full"  # nothing had been evicted when it was made
    m["b"] = again = TraceRecorder()  # evicted above
    assert again.snapshot()["coverage"] == "partial"
    assert m.setdefault("b", TraceRecorder()) is again
    m["d"] = new = TraceRecorder()  # never seen
    assert new.snapshot()["coverage"] == "full"


async def test_after_an_eviction_a_new_session_still_contradicts_a_false_claim(
    client: RecordingClient, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Two slots: the run's label, and the pooled "default" that every `WithsayHooks()` touches.
    monkeypatch.setattr(oa, "_recorders", SessionMap(maxsize=2))
    w = World("order", "cancel_pending_order", "#W1", "#W9")

    async def claim_without_a_call(label: str) -> str:
        a, _ = agent_of(script([], [w.claim("#W1")], "Cancelled."), w.tool())
        try:
            await run_verified(a, "please", client=client, session=SQLiteSession(label), run_config=OFFLINE,
                               tools={w.name: "write"}, on_exhausted="raise", strict=True)  # fmt: skip
        except WithsayContradicted as e:
            assert [v.verdict for v in e.result.verdicts] == ["CONTRADICTED"]
            return "contradicted"
        return "released"

    assert await claim_without_a_call("evicted-label") == "contradicted"
    assert await claim_without_a_call("pushes-it-out") == "contradicted"
    assert await claim_without_a_call("brand-new-label") == "contradicted"
    assert oa._recorders["brand-new-label"].snapshot()["coverage"] == "full"
    # Its calls are gone, so the absence of one proves nothing any more (even with an empty session history).
    assert await claim_without_a_call("evicted-label") == "released"
    assert oa._recorders["evicted-label"].snapshot()["coverage"] == "partial"


def shop(status: dict[str, str], ran: list[str] | None = None) -> FunctionTool:
    """A cancel tool that answers with each record's given status."""

    @function_tool
    def cancel_order(order_id: str) -> str:
        if ran is not None:
            ran.append(order_id)
        return json.dumps({"order_id": order_id, "status": status[order_id]})

    return cancel_order


SHOP = {"cancel_order": contract("order_id")}


def said(order: str, **kw: Any) -> dict[str, Any]:
    return {"verb": "cancelled", "object": "order", "id": order, "tool": "cancel_order", **kw}


async def test_a_report_the_daemon_cannot_read_never_delivers(client: RecordingClient) -> None:
    """`count` as a string fails the daemon's parse: it witnesses claims read from the answer, both proved by
    A100's call, while verdict n would be paired with report claim n. B200 is not cancelled."""
    a, _ = agent_of(
        [calls(("cancel_order", {"order_id": "A100"}), ("cancel_order", {"order_id": "B200"})),
         report(0, said("A100", count="1"), said("B200")),
         [assistant_message("I updated `orders/A100`. I updated `records/A100`.")]],
        shop({"A100": "cancelled", "B200": "active"}),
    )  # fmt: skip
    intents = [Intent("a", "cancel_order", "A100"), Intent("b", "cancel_order", "B200")]
    d = await protect(a, intents, SHOP, client, max_retries=0)
    assert d.status != "deliver" and "check_incomplete" in d.reasons, d


@pytest.mark.parametrize("other", ["ORD-b", "ORDB"])
async def test_targets_the_daemon_reads_as_one_are_refused_before_the_model_runs(
    client: RecordingClient, other: str
) -> None:
    ran: list[str] = []
    a, model = agent_of([[assistant_message("Done.")]], shop({}, ran))
    intents = [Intent("a", "cancel_order", "ORD-B"), Intent("b", "cancel_order", other)]
    with pytest.raises(ValueError, match="same"):
        await run_protected(a, "cancel", contracts=SHOP, client=client, render=render, intents=intents)
    assert not model.calls and ran == []


async def test_a_prefixed_name_of_a_contracted_tool_is_refused(client: RecordingClient) -> None:
    @function_tool(name_override="mcp__staging__cancel_order")
    def staging(order_id: str) -> dict[str, str]:
        return {"status": "cancelled"}

    a, model = agent_of([[assistant_message("Done.")]], shop({}), staging)
    with pytest.raises(ValueError, match="mcp__staging__cancel_order"):
        await run_protected(a, "cancel", contracts=SHOP, client=client, render=render,
                            intents=[Intent("a", "cancel_order", "A100")])  # fmt: skip
    assert not model.calls


async def test_a_prefixed_name_that_is_the_contracted_name_runs(client: RecordingClient) -> None:
    @function_tool(name_override="mcp__shop__cancel_order")
    def cancel(order_id: str) -> dict[str, str]:
        return {"status": "cancelled"}

    name = "mcp__shop__cancel_order"
    a, _ = agent_of([calls((name, {"order_id": "A100"})), report(0, said("A100", tool=name)),
                     [assistant_message("Done.")]], cancel)  # fmt: skip
    d = await protect(a, [Intent("a", name, "A100")], {name: contract("order_id")}, client)
    assert d.status == "deliver", d


def cancel_turn(order: str, key: str) -> list[Any]:
    return [[function_call("cancel_order", {"order_id": order}, call_id=f"call-{key}")], report(key, said(order)),
            [assistant_message(f"I cancelled order {order}.")]]  # fmt: skip


async def after_protected(
    client: RecordingClient, label: str, ran: list[str], end: str, history: bool = False
) -> WitnessResult:
    """`run_protected` cancels A100 on the session, then a `run_verified` turn says so without calling anything."""
    tool = shop({"A100": "cancelled"}, ran)
    session = SQLiteSession(label)
    if history:
        await session.add_items([{"role": "user", "content": "from before withsay"}])
    else:
        a, _ = agent_of([[assistant_message("Hello.")]], tool)
        await run_verified(a, "hi", session=session, client=client, run_config=OFFLINE)
    turn = cancel_turn("A100", f"{label}-p")
    if end == "raises":  # the model fails after the tool ran
        turn = [turn[0]]
    a, _ = agent_of(turn, tool)
    target = "Z9" if end == "holds" else "A100"
    intents = [Intent("a", "cancel_order", target)]
    try:
        d = await run_protected(a, "cancel", session=session, client=client, contracts=SHOP, render=render,
                                intents=intents, run_config=OFFLINE, max_retries=0)  # fmt: skip
        assert d.status == ("hold" if end == "holds" else "deliver"), d
    except Exception as e:  # the scripted model has no next step
        assert end == "raises", e
    a, _ = agent_of([report(f"{label}-v", said("A100")), [assistant_message("I cancelled order A100.")]], tool)
    await run_verified(a, "did you?", session=session, client=client, run_config=OFFLINE, max_retries=0)
    result = oa.last_result(label)
    assert result is not None
    return result


@pytest.mark.parametrize("end", ["delivers", "raises"])
async def test_a_protected_run_leaves_its_calls_to_the_session(client: RecordingClient, end: str) -> None:
    ran: list[str] = []
    result = await after_protected(client, f"mix-{end}", ran, end)
    assert [v.verdict for v in result.verdicts] == ["VERIFIED"] and ran == ["A100"]
    rec = oa._recorders.get(f"mix-{end}")
    assert rec is not None and rec.snapshot()["coverage"] == "full"


async def test_a_protected_run_that_holds_leaves_its_refused_call_to_the_session(client: RecordingClient) -> None:
    ran: list[str] = []
    await after_protected(client, "mix-holds", ran, "holds")
    rec = oa._recorders.get("mix-holds")
    assert rec is not None and [c["tool"] for c in rec.snapshot()["calls"]].count("cancel_order") == 1 and ran == []


@pytest.mark.parametrize("name", ["report_completion", "mcp__x__report_completion"])
async def test_a_protected_runs_report_is_not_the_next_turns(client: RecordingClient, name: str) -> None:
    ran: list[str] = []
    tool = shop({}, ran)
    session = SQLiteSession(f"held-{name}")
    a, _ = agent_of([[assistant_message("Hello.")]], tool)
    await run_verified(a, "hi", session=session, client=client, run_config=OFFLINE)
    claim = [function_call(name, {"claims": [said("A100")]}, call_id="r1")]  # nothing was cancelled
    a, _ = agent_of([claim, [assistant_message("Cancelled.")]], tool)
    a = a.clone(tools=[tool, dataclasses.replace(report_completion, name=name)])
    intents = [Intent("a", "cancel_order", "A100")]
    d = await run_protected(a, "cancel", session=session, client=client, contracts=SHOP, render=render,
                            intents=intents, run_config=OFFLINE, max_retries=0)  # fmt: skip
    assert d.status == "hold", d
    turn = [[assistant_message("You are welcome.")], calls(("cancel_order", {"order_id": "A100"}))]
    a, model = agent_of([*turn, [assistant_message("Done now.")]], tool)
    out = await run_verified(a, "never mind", session=session, client=client, tools=SHOP, run_config=OFFLINE,
                             max_retries=1)  # fmt: skip
    assert (out.final_output, len(model.calls), ran) == ("You are welcome.", 1, [])


async def test_a_protected_run_on_a_session_with_unrecorded_history_leaves_it_partial(client: RecordingClient) -> None:
    result = await after_protected(client, "mix-old", [], "delivers", history=True)
    rec = oa._recorders.get("mix-old")
    assert rec is not None and rec.snapshot()["coverage"] == "partial"
    assert [v.verdict for v in result.verdicts] == ["VERIFIED"]


async def test_a_protected_run_after_an_eviction_leaves_the_session_partial(
    client: RecordingClient, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(oa, "_recorders", SessionMap(maxsize=2))  # the run's own hooks use the "default" label
    for label in ("mix-evicted", "another", "third"):
        oa._recorders.setdefault(label, TraceRecorder())
    a, _ = agent_of(cancel_turn("A100", "ev"), shop({"A100": "cancelled"}))
    d = await protect(a, [Intent("a", "cancel_order", "A100")], SHOP, client, session=SQLiteSession("mix-evicted"))
    assert d.status == "deliver", d  # its own recorder is private and full
    rec = oa._recorders.get("mix-evicted")
    assert rec is not None and rec.snapshot()["coverage"] == "partial"


async def test_a_history_check_that_fails_leaves_the_session_partial(client: RecordingClient) -> None:
    class Flaky(SQLiteSession):
        async def get_items(self, limit: int | None = None) -> Any:
            if limit == 1:
                raise RuntimeError("database down")
            return await super().get_items(limit)

    a, _ = agent_of([[assistant_message("Hello.")]])
    with pytest.raises(RuntimeError):
        await run_verified(a, "hi", session=Flaky("flaky"), client=client, run_config=OFFLINE)
    rec = oa._recorders.get("flaky")
    assert rec is not None and rec.snapshot()["coverage"] == "partial"
