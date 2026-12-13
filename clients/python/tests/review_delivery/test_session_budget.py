"""F07 and the client side of F09 (frameworks.md §21.4, §21.5): the process budget of the session maps, the scope
partition, the churn report, and a `busy` or `timeout` daemon."""

from __future__ import annotations

import asyncio
import dataclasses
import gc
import json
import tracemalloc
from collections.abc import Iterator
from typing import Any

import pytest
from agents import Agent, RunConfig, Runner, SQLiteSession, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import Client, WithsayError, sessions
from withsay import openai_agents as oa
from withsay._sessions import SessionMap, session_key
from withsay.protected import FALLBACK, Intent
from withsay.testing import StubServer
from withsay.trace import TraceRecorder

OFFLINE = RunConfig(tracing_disabled=True)


@pytest.fixture(autouse=True)
def default_limits() -> Iterator[None]:
    oa.clear_sessions()
    yield
    sessions.configure()
    oa.clear_sessions()


def call(rec: TraceRecorder, n: object, size: int = 100) -> None:
    rec.start(str(n), "t", {})
    rec.end(str(n), result="x" * size)


def stored(m: SessionMap[TraceRecorder], label: str, size: int = 100) -> TraceRecorder:
    rec = m.setdefault(label, TraceRecorder())
    call(rec, label, size)
    return rec


def coverage(rec: TraceRecorder) -> str:
    return str(rec.snapshot()["coverage"])


@pytest.mark.parametrize("bad", [{"max_sessions": 0}, {"max_bytes": 0}, {"max_bytes": -1}])
def test_limits_that_hold_nothing_are_refused(bad: dict[str, int]) -> None:
    with pytest.raises(ValueError):
        sessions.configure(**bad)


def test_bytes_are_the_recorders_total() -> None:
    rec = TraceRecorder()
    call(rec, 1)
    assert rec.bytes == sum(len(json.dumps(c, ensure_ascii=False).encode()) for c in rec.snapshot()["calls"])


def test_configure_bounds_maps_that_already_exist() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    sessions.configure(max_sessions=2)
    for label in "abc":
        stored(m, label)
    assert list(m) == ["b", "c"] and coverage(m.setdefault("a", TraceRecorder())) == "partial"


def test_over_the_byte_budget_the_least_recently_used_goes_first() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    one = stored(SessionMap(), "x").bytes
    sessions.configure(max_bytes=3 * one + 10)
    recs = {label: stored(m, label) for label in "abc"}
    m["a"]  # used again: "b" is now the oldest
    stored(m, "d")
    assert list(m) == ["c", "a", "d"]
    assert coverage(recs["a"]) == "full"
    assert coverage(m.setdefault("b", TraceRecorder())) == "partial"


def test_growth_after_insertion_is_counted() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    sessions.configure(max_bytes=2000)
    a, b = stored(m, "a"), stored(m, "b")
    for n in range(8):
        call(b, f"more-{n}")
    assert list(m) == ["b"] and sum(r.bytes for r in (b,)) <= 2000 and a.bytes


def test_a_recorder_in_flight_survives_the_budget() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    sessions.configure(max_bytes=700)
    a = stored(m, "a")
    a._begin_run("run")
    stored(m, "b")
    stored(m, "c", 300)
    assert list(m) == ["a", "c"] and coverage(a) == "full"  # not `in`: that is a use, and would reorder
    a._end_run("run")
    stored(m, "d", 300)
    assert "a" not in list(m)


def test_the_count_limit_also_spares_a_recorder_in_flight() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    sessions.configure(max_sessions=2)
    stored(m, "a")._begin_run("run")
    stored(m, "b")
    stored(m, "c")
    assert list(m) == ["a", "c"]
    m["c"]._begin_run("run")
    stored(m, "d")  # all the others are in flight: the oldest goes, the new one stays
    assert list(m) == ["c", "d"]


def test_with_only_runs_in_flight_the_largest_drops_its_oldest_calls() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    sessions.configure(max_bytes=4000)
    small, large = stored(m, "small"), stored(m, "large")
    small._begin_run("s")
    large._begin_run("l")
    for n in range(40):
        call(large, n)
    assert list(m) == ["small", "large"]
    assert coverage(small) == "full" and coverage(large) == "partial"
    assert small.bytes + large.bytes <= 4000
    kept = [c["id"] for c in large.snapshot()["calls"]]
    assert kept and kept[-1] == "39" and "large" not in kept


def test_closing_a_recorder_in_flight_makes_the_next_one_partial() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    stored(m, "idle")
    stored(m, "busy")._begin_run("run")
    assert m.pop("idle") and m.pop("busy") and m.pop("gone", None) is None
    assert coverage(m.setdefault("idle", TraceRecorder())) == "full"
    assert coverage(m.setdefault("busy", TraceRecorder())) == "partial"
    del m["busy"]  # that one was not running: the label starts again
    assert coverage(m.setdefault("busy", TraceRecorder())) == "full"


def test_clearing_keeps_only_the_cut_traces_of_running_labels() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    stored(m, "idle")
    stored(m, "busy")._begin_run("run")
    m.clear()
    assert list(m) == ["busy"] and coverage(m["busy"]) == "partial" and m["busy"].bytes == 0
    m.clear()
    assert not list(m)


def test_a_scope_is_part_of_the_key() -> None:
    assert (session_key(None, "s"), session_key("t", "s")) == ("s", "t\x1fs")
    with pytest.raises(ValueError):
        session_key("a\x1fb", "s")


def one_tool(order: str) -> Agent[Any]:
    def work(order_id: str) -> str:
        return order_id

    steps = [[function_call("work", {"order_id": order}, call_id=order)], [assistant_message("ok")]]
    return Agent(name="a", instructions="x", tools=[function_tool(work)], model=ScriptedModel(steps))


async def test_two_scopes_do_not_share_a_session(stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        for scope, order in (("acme", "A-1"), ("globex", "G-1"), (None, "N-1")):
            await oa.run_verified(one_tool(order), "go", client=c, session=SQLiteSession("s"), scope=scope,
                                  run_config=OFFLINE)  # fmt: skip
    traces = [w["trace"] for w in stub.ops("witness")]
    assert [[call["id"] for call in t["calls"]] for t in traces] == [["A-1"], ["G-1"], ["N-1"]]
    assert {w["context"]["session"] for w in stub.ops("witness")} == {"s"}  # the daemon gets the session, not the key
    assert oa.last_result("s", scope="acme") is not None and oa.last_result("s", scope="other") is None
    oa.close_session("s", scope="acme")
    assert oa.last_result("s", scope="acme") is None and oa.last_result("s", scope="globex") is not None


async def test_churn_of_100_000_sessions() -> None:
    """Repeated labels, cancelled runs and concurrent turns under both limits. Prints the peak and the memory left."""
    total, labels, wave = 100_000, 60_000, 200
    sessions.configure(max_sessions=1024, max_bytes=256 * 1024)
    m: SessionMap[TraceRecorder] = SessionMap()
    cancelled = partial = fresh = false = 0

    async def turn(n: int) -> None:
        nonlocal partial, fresh, false
        label = f"s{n % labels}" if n % 10 else "hot"  # every tenth turn is on one label, so turns overlap on it
        rec = m.setdefault(label, TraceRecorder())
        if n < labels and n % 10:  # the label's first turn: partial here is the filter's mistake
            fresh, false = fresh + 1, false + rec._partial
        token = object()
        rec._begin_run(token)
        try:
            call(rec, f"{n}", 200)
            await asyncio.sleep(0)
            partial += rec._partial  # not `snapshot()`: it serialises every call of the shared label each time
        finally:
            rec._end_run(token)

    tracemalloc.start()
    try:
        for start in range(0, total, wave):
            tasks = [asyncio.create_task(turn(n)) for n in range(start, start + wave)]
            await asyncio.sleep(0)  # every turn has its call recorded and is waiting
            for t in tasks[::7]:
                cancelled += t.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
        peak = tracemalloc.get_traced_memory()[1]
        kept = [m[label] for label in m]
        assert not any(r._in_flight for r in kept), "a cancelled run stayed in flight"
        assert sum(r.bytes for r in kept) <= 256 * 1024 and len(m) <= 1024
        del kept
        m.clear()
        gc.collect()  # cancelled tasks leave cycles; when they are collected depends on the rest of the process
        left = tracemalloc.get_traced_memory()[0]
    finally:
        tracemalloc.stop()
    print(f"\nchurn: peak {peak / 1e6:.1f} MB, after clear {left / 1e6:.1f} MB, cancelled {cancelled}, "
          f"partial turns {partial / total:.1%}, new labels partial {false} of {fresh}")  # fmt: skip
    assert false / fresh < 0.01
    assert cancelled > 10_000
    # The peak includes uncollected garbage, so it moves with the process; 100,000 kept recorders are far above this.
    assert peak < 64e6 and left < 8e6


async def test_a_hooked_run_is_in_flight_until_the_agent_ends(stub: StubServer) -> None:
    seen: list[bool] = []

    def work() -> str:
        seen.append(oa._recorders["s"]._in_flight)
        return "ok"

    steps = [[function_call("work", {}, call_id="1")], [assistant_message("ok")]]
    agent = Agent(name="a", instructions="x", tools=[function_tool(work)], model=ScriptedModel(steps))
    with Client(stub.endpoint) as c:
        await Runner.run(agent, "go", hooks=oa.WithsayHooks(client=c, session="s"), run_config=OFFLINE)
    assert seen == [True] and not oa._recorders["s"]._in_flight


async def test_run_verified_is_in_flight_only_while_it_runs(stub: StubServer) -> None:
    seen: list[bool] = []

    def work() -> str:
        seen.append(oa._recorders["s"]._in_flight)
        return "ok"

    steps = [[function_call("work", {}, call_id="1")], [assistant_message("ok")]]
    agent = Agent(name="a", instructions="x", tools=[function_tool(work)], model=ScriptedModel(steps))
    with Client(stub.endpoint) as c:
        await oa.run_verified(agent, "go", client=c, session=SQLiteSession("s"), run_config=OFFLINE)
    assert seen == [True] and not oa._recorders["s"]._in_flight


def test_closing_a_session_frees_its_bytes() -> None:
    m: SessionMap[TraceRecorder] = SessionMap()
    one = stored(SessionMap(), "x").bytes
    sessions.configure(max_bytes=2 * one + 10)
    stored(m, "a"), stored(m, "b")
    del m["a"]
    stored(m, "c")
    assert list(m) == ["b", "c"]


# --- busy and timeout (§21.5) ---


class Refusing(Client):
    """A client whose `op` is answered with `code` and `retry_after_ms`, as a loaded daemon does."""

    def __init__(self, endpoint: Any, op: str, code: str) -> None:
        super().__init__(endpoint)
        self.op, self.code = op, code

    def request(self, op: str, params: dict[str, Any]) -> dict[str, Any]:
        if op != self.op:
            return super().request(op, params)
        error = WithsayError(self.code, "later")
        error.retry_after_ms = 250
        raise error


@pytest.mark.parametrize(("op", "code", "ran"), [("health", "busy", False), ("witness", "timeout", True)])
async def test_a_loaded_daemon_holds_and_says_when_to_retry(stub: StubServer, op: str, code: str, ran: bool) -> None:
    stub.capabilities = ["tool_contracts", "min_evidence", "evidence_levels"]
    effects: list[str] = []

    def cancel(order_id: str) -> str:
        effects.append(order_id)
        return "{}"

    steps = [[function_call("cancel", {"order_id": "#W1"}, call_id="c")], [assistant_message("ok")]]
    agent = Agent(name="a", instructions="x", tools=[function_tool(cancel)], model=ScriptedModel(steps))
    contract = {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["cancelled"]}}
    with Refusing(stub.endpoint, op, code) as c:
        d = await oa.run_protected(agent, "go", intents=[Intent("o", "cancel", "#W1")], contracts={"cancel": contract},
                                   render=lambda items: "done", client=c, run_config=OFFLINE)  # fmt: skip
    assert (d.status, d.text, d.retry_after_ms, bool(effects)) == ("hold", FALLBACK, 250, ran)
    assert "witness_unavailable" in d.reasons
    assert dataclasses.replace(d, retry_after_ms=None) != d
