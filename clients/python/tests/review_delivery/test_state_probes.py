"""F07 probes (framework review p.12, frameworks.md §21.4) of `TraceRecorder`, `SessionMap` and the OpenAI adapter's
per-session recorders. Unmarked tests held; each expected failure is a finding."""

from __future__ import annotations

import asyncio
import contextlib
import json
import threading
from collections.abc import Iterator
from typing import Any

import pytest
from agents import Agent, RunConfig, RunHooks, Runner, SQLiteSession, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import Client
from withsay import openai_agents as oa
from withsay._sessions import MAX_SESSIONS, SessionMap
from withsay.testing import RecordingClient, StubServer
from withsay.trace import MAX_CALLS, TraceRecorder


@pytest.fixture(autouse=True)
def clean_sessions() -> Iterator[None]:
    oa.clear_sessions()
    yield
    oa.clear_sessions()


def done(rec: TraceRecorder, n: int) -> None:
    rec.start(str(n), "t", {})
    rec.end(str(n), result="x" * 100)


def state(rec: TraceRecorder) -> tuple[str, list[str]]:
    trace = rec.snapshot()
    return trace["coverage"], [c["id"] for c in trace["calls"]]


@pytest.mark.parametrize("limit", [3, MAX_CALLS])
def test_the_call_limit_is_inclusive(limit: int) -> None:
    rec = TraceRecorder(max_calls=limit)
    for n in range(limit):
        done(rec, n)
    assert state(rec) == ("full", [str(n) for n in range(limit)])
    done(rec, limit)
    assert state(rec) == ("partial", [str(n) for n in range(1, limit + 1)])


def test_the_byte_limit_is_inclusive() -> None:
    rec = TraceRecorder()
    done(rec, 0)
    done(rec, 1)
    total = sum(len(json.dumps(c, ensure_ascii=False).encode()) for c in rec.snapshot()["calls"])
    for limit, expected in ((total, ("full", ["0", "1"])), (total - 1, ("partial", ["1"]))):
        rec = TraceRecorder(max_bytes=limit)
        done(rec, 0)
        done(rec, 1)
        assert state(rec) == expected


def test_pending_calls_under_pressure() -> None:
    rec = TraceRecorder(max_calls=2)
    rec.start("a", "t", {})
    done(rec, 1)
    rec.start("c", "t", {})
    assert state(rec) == ("partial", ["a", "c"])  # the finished call goes first
    rec.start("d", "t", {})
    assert state(rec) == ("partial", ["c", "d"])  # all pending: the oldest goes
    rec.end("a", result="late")  # the outcome of a dropped call changes nothing
    assert [c["pending"] for c in rec.snapshot()["calls"]] == [True, True]


def test_a_label_reused_after_eviction_starts_partial() -> None:
    sessions: SessionMap[TraceRecorder] = SessionMap()
    for n in range(MAX_SESSIONS):
        sessions[f"s{n}"] = TraceRecorder()
    assert next(iter(sessions)) == "s0" and len(sessions) == MAX_SESSIONS  # exactly at the limit: nothing is evicted
    sessions["one-more"] = TraceRecorder()
    assert next(iter(sessions)) == "s1" and len(sessions) == MAX_SESSIONS
    assert sessions.setdefault("s0", TraceRecorder()).snapshot()["coverage"] == "partial"


def meet(barrier: threading.Barrier) -> None:
    """Both threads arrive, or the code under test keeps them apart and this one goes on alone."""
    with contextlib.suppress(threading.BrokenBarrierError):
        barrier.wait(2)


def both(fn: Any) -> list[Any]:
    """`fn()` on two threads: what each returned or raised."""
    out: list[Any] = []

    def one() -> None:
        try:
            out.append(fn())
        except Exception as e:
            out.append(e)

    threads = [threading.Thread(target=one) for _ in range(2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    return out


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F07, framework review p.12")
def test_two_threads_on_one_new_label_get_one_recorder(monkeypatch: pytest.MonkeyPatch) -> None:
    barrier = threading.Barrier(2)

    class Slow(TraceRecorder):
        def __init__(self) -> None:
            super().__init__()
            meet(barrier)

    monkeypatch.setattr(oa, "TraceRecorder", Slow)
    a, b = both(lambda: asyncio.run(oa._session_recorder("s", SQLiteSession("s"))))
    assert a is b  # the other one's calls would be in a recorder no later turn reads


class SlowHistory(SQLiteSession):
    """A session with history whose read takes a while."""

    def __init__(self) -> None:
        super().__init__("s")
        self.asked = 0
        self.release = asyncio.Event()

    async def get_items(self, limit: int | None = None) -> list[Any]:
        self.asked += 1
        await self.release.wait()
        return [{"role": "user", "content": "from before withsay was attached"}]


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F07, framework review p.12")
async def test_a_second_turn_does_not_read_a_recorder_before_its_history_check() -> None:
    session = SlowHistory()

    async def coverage() -> str:
        return str((await oa._session_recorder("s", session)).snapshot()["coverage"])

    first = asyncio.create_task(coverage())
    await asyncio.sleep(0)
    second = asyncio.create_task(coverage())
    await asyncio.wait({second}, timeout=0.2)
    session.release.set()
    assert await second == "partial"
    assert await first == "partial"


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F07, framework review p.12")
def test_two_threads_can_close_one_session(monkeypatch: pytest.MonkeyPatch) -> None:
    barrier = threading.Barrier(2)
    delete = SessionMap.__delitem__

    def slow(self: SessionMap[Any], key: str) -> None:
        meet(barrier)
        delete(self, key)

    monkeypatch.setattr(SessionMap, "__delitem__", slow)
    oa._recorders["s"] = TraceRecorder()
    out = both(lambda: oa.close_session("s"))
    assert out == [None, None], out


def closing_agent(steps: list[Any]) -> Agent[Any]:
    """An agent whose `forget` tool closes the running session."""

    def work() -> str:
        return "ok"

    def forget() -> str:
        oa.close_session("s")
        return "ok"

    return Agent(name="a", instructions="x", tools=[function_tool(work), function_tool(forget)],
                 model=ScriptedModel(steps))  # fmt: skip


STEPS = [[function_call("work", {}, call_id="1")], [function_call("forget", {}, call_id="2")],
         [assistant_message("ok")]]  # fmt: skip
OFFLINE = RunConfig(tracing_disabled=True)


async def test_close_session_during_run_verified(client: RecordingClient) -> None:
    session = SQLiteSession("s")
    await oa.run_verified(closing_agent(STEPS), "go", client=client, session=session, run_config=OFFLINE)
    # The next turn's recorder is new, so it must say that calls are missing.
    assert (await oa._session_recorder("s", session)).snapshot()["coverage"] == "partial"


class CloseBetweenCalls(RunHooks[Any]):
    """Another request closes the session while the model is thinking about its second turn."""

    turns = 0

    async def on_llm_start(self, context: Any, agent: Any, system_prompt: Any, input_items: Any) -> None:
        self.turns += 1
        if self.turns == 2:
            oa.close_session("s")


async def hooked_trace(agent: Agent[Any], inner: RunHooks[Any] | None) -> tuple[str, list[str]]:
    """`Runner.run` with `WithsayHooks` and the guardrail: the trace sent to the daemon."""
    with StubServer() as stub, Client(stub.endpoint) as c:
        agent.output_guardrails = [oa.withsay_guardrail(client=c, session="s")]
        await Runner.run(agent, "go", hooks=oa.WithsayHooks(inner, client=c, session="s"), run_config=OFFLINE)
        trace = stub.ops("witness")[-1]["trace"]
    return trace["coverage"], [call["id"] for call in trace["calls"]]


async def test_a_tool_that_closes_its_own_hooked_session_leaves_a_partial_trace() -> None:
    # The tool's end then has no start, which marks the new recorder.
    assert await hooked_trace(closing_agent(STEPS), None) == ("partial", [])


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F07, framework review p.12")
async def test_close_session_between_calls_of_a_hooked_run_does_not_leave_a_full_trace() -> None:
    steps = [[function_call("work", {}, call_id="1")], [function_call("work", {}, call_id="2")],
             [assistant_message("ok")]]  # fmt: skip
    coverage, ids = await hooked_trace(closing_agent(steps), CloseBetweenCalls())
    assert coverage == "partial" or ids == ["1", "2"], (coverage, ids)


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F07, framework review p.12")
def test_fresh_labels_are_not_partial_after_200_000_labels() -> None:
    sessions: SessionMap[TraceRecorder] = SessionMap()

    def started_partial(label: str) -> bool:
        rec = TraceRecorder()
        sessions[label] = rec
        return str(rec.snapshot()["coverage"]) == "partial"

    during = sum(started_partial(f"session-{n}") for n in range(200_000))
    after = sum(started_partial(f"fresh-{n}") for n in range(10_000))
    # No label is used twice, so every partial start is false.
    assert after / 10_000 < 0.01, f"{during} of 200000 and then {after} of 10000 fresh labels started partial"
