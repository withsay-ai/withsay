"""The options of frameworks.md §21.3: idempotency, classification, operation stores, lost replies, status reads,
delivery acknowledgements and high assurance."""

from __future__ import annotations

import asyncio
import dataclasses
import json
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from agents import Agent, RunConfig, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import AsyncClient, Client
from withsay.openai_agents import report_completion, run_protected, tool_error
from withsay.protected import (
    FALLBACK,
    Decision,
    FileOperations,
    Intent,
    MemoryOperations,
    OperationStore,
    ack_delivery,
    check_intents,
    operation_of,
    resolve_pending,
)
from withsay.testing import RecordingClient, StubServer

DONE = {"path": "status", "equals": ["cancelled"]}
STATUS = {"tool": "get_order", "id_arg": "order_id", "done": DONE}
CONTRACT: dict[str, Any] = {"effect": "write", "id_arg": "order_id", "done": DONE}
INTENT = Intent("op-1", "cancel", "#W1", params={"reason": "asked"})
SHOWN = "Cancelled #W1."


def render(items: Any) -> str:
    return SHOWN


class World:
    """One order. `answer` is what the provider replies with; an exception is raised instead, after the write."""

    def __init__(self, answer: str | BaseException = "cancelled", *, delay: float = 0.0) -> None:
        self.answer, self.delay = answer, delay
        self.calls: list[dict[str, Any]] = []

    def agent(
        self,
        *,
        extra: tuple[Any, ...] = (),
        timeout: float | None = None,
        key: str | None = None,
        repeats: bool = False,
    ) -> Agent[Any]:
        async def cancel(order_id: str, reason: str, request_key: str = "") -> str:
            self.calls.append({"order_id": order_id, "reason": reason, "request_key": request_key})
            if self.delay:
                await asyncio.sleep(self.delay)
            if isinstance(self.answer, BaseException):
                raise self.answer
            return json.dumps({"order_id": order_id, "status": self.answer})

        claim = {"verb": "cancelled", "object": "order", "id": "#W1", "tool": "cancel"}
        args = {"order_id": "#W1", "reason": "asked"} | ({} if key is None else {"request_key": key})
        steps: list[Any] = [[function_call("cancel", args, call_id="c-1")]]
        for k in range(3):
            if repeats and k:  # a model that was sent back does the write again
                steps.append([function_call("cancel", args, call_id=f"c-again-{k}")])
            steps.append([function_call("report_completion", {"claims": [claim]}, call_id=f"r-{k}")])
            steps.append([assistant_message("done")])
        write = function_tool(cancel, failure_error_function=tool_error, timeout=timeout, strict_mode=False)
        return Agent(name="a", instructions="x", tools=[write, report_completion, *extra], model=ScriptedModel(steps))


async def run(
    world: World, client: Client | AsyncClient, *, intent: Intent = INTENT, contract: dict[str, Any] = CONTRACT,
    agent: dict[str, Any] | None = None, **kwargs: Any,
) -> Decision:  # fmt: skip
    return await run_protected(
        world.agent(**(agent or {})), "Cancel #W1.", intents=[intent], contracts={"cancel": contract},
        render=render, client=client, run_config=RunConfig(tracing_disabled=True), **kwargs,
    )  # fmt: skip


# --- arguments ---


async def test_the_idempotency_argument_is_the_operation_id(signing: Any, stub: StubServer) -> None:
    world = World()
    with Client(stub.endpoint) as c:
        d = await run(world, c, contract={**CONTRACT, "idempotency_arg": "request_key"}, agent={"key": "from-model"})
    assert (d.status, d.policy) == ("deliver", "verified-action/2"), d.reasons
    assert world.calls == [{"order_id": "#W1", "reason": "asked", "request_key": "op-1"}]
    assert stub.ops("witness")[0]["tools"] == {"cancel": CONTRACT}  # the daemon is not sent the SDK's key


@pytest.mark.parametrize("approved", [{"reason": "other"}, {}, {"reason": "asked", "more": 1}])
async def test_arguments_other_than_the_approved_ones_are_not_run(
    signing: Any, stub: StubServer, approved: dict[str, Any]
) -> None:
    world = World()
    with Client(stub.endpoint) as c:
        d = await run(world, c, intent=Intent("op-1", "cancel", "#W1", params=approved),
                      contract={**CONTRACT, "idempotency_arg": "request_key"})  # fmt: skip
    assert world.calls == []
    assert (d.status, d.text) == ("hold", FALLBACK) and "params_not_authorized" in d.reasons


def test_params_change_the_digest_and_bad_params_are_refused() -> None:
    plain = Intent("op", "cancel", "A")
    assert plain.digest != dataclasses.replace(plain, params={}).digest
    assert (
        Intent("op", "cancel", "A", params={"a": 1, "b": 2}).digest
        == dataclasses.replace(plain, params={"b": 2, "a": 1}).digest
    )
    assert hash(dataclasses.replace(plain, params={"a": [1]}))  # still usable in a set
    bad: list[Any] = [{"a": float("nan")}, {"a": object()}, ["a"]]
    for params in bad:
        with pytest.raises(ValueError, match="params"):
            check_intents([Intent("op", "cancel", "A", params=params)], {"cancel": CONTRACT})


@pytest.mark.parametrize(
    ("approved", "given", "same"),
    [(1, 1.0, True), (1, True, False), (0, False, False), ([1, {"a": 2}], [1, {"a": 2}], True), ("20", 20, False)],
)
async def test_params_compare_as_json(signing: Any, stub: StubServer, approved: Any, given: Any, same: bool) -> None:
    ran: list[Any] = []

    async def cancel(order_id: str, reason: Any) -> str:
        ran.append(reason)
        return "{}"

    claim = {"verb": "cancelled", "object": "order", "id": "#W1", "tool": "cancel"}
    model = ScriptedModel([
        [function_call("cancel", {"order_id": "#W1", "reason": given}, call_id="c")],
        [function_call("report_completion", {"claims": [claim]}, call_id="r")], [assistant_message("done")],
    ])  # fmt: skip
    tool = function_tool(cancel, strict_mode=False)
    agent = Agent(name="a", instructions="x", tools=[tool, report_completion], model=model)
    with Client(stub.endpoint) as c:
        await run_protected(agent, "go", intents=[Intent("op", "cancel", "#W1", params={"reason": approved})],
                            contracts={"cancel": CONTRACT}, render=render, client=c,
                            run_config=RunConfig(tracing_disabled=True))  # fmt: skip
    assert bool(ran) is same


# --- classification and assurance ---


async def test_classify_all_refuses_an_undeclared_tool_before_the_run(signing: Any, stub: StubServer) -> None:
    def peek(order_id: str) -> str:
        return "ok"

    world = World()
    extra = (function_tool(peek),)
    with Client(stub.endpoint) as c:
        with pytest.raises(ValueError, match="peek"):
            await run(world, c, classify="all", agent={"extra": extra})
        with pytest.raises(ValueError, match="peek"):
            await run(world, c, classify="all", agent={"extra": extra}, contract={**CONTRACT, "effect": "write"})
        assert world.calls == [] and stub.requests == []
        d = await run(world, c, classify="all")
        with pytest.raises(ValueError, match="classify"):
            await run(world, c, classify="some")
    assert (d.status, d.policy) == ("deliver", "verified-action/2")


@pytest.mark.parametrize("missing", ["classify", "evidence", "operations", "params"])
async def test_high_assurance_needs_every_piece(signing: Any, stub: StubServer, missing: str) -> None:
    options: dict[str, Any] = {"classify": "all", "evidence": "receipt_required", "operations": MemoryOperations()}
    options.pop(missing, None)
    intent = dataclasses.replace(INTENT, params=None) if missing == "params" else INTENT
    world = World()
    with Client(stub.endpoint) as c, pytest.raises(ValueError, match=missing):
        await run(world, c, intent=intent, assurance="high", **options)
    assert world.calls == []


async def test_high_assurance_with_every_piece_delivers(signing: Any, stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        d = await run(World(), c, assurance="high", classify="all", evidence="receipt_required",
                      operations=MemoryOperations())  # fmt: skip
        with pytest.raises(ValueError, match="assurance"):
            await run(World(), c, assurance="top")
    assert (d.status, d.policy) == ("deliver", "verified-action/2"), d.reasons


# --- operation stores ---


@pytest.fixture(params=["memory", "file"])
def operations(request: pytest.FixtureRequest, tmp_path: Path) -> OperationStore:
    return MemoryOperations() if request.param == "memory" else FileOperations(tmp_path / "ops")


def test_a_store_goes_from_new_to_in_flight_to_done(operations: OperationStore) -> None:
    assert operations.get("op/../1") is None
    assert operations.begin("op/../1", "d1") == "new"
    assert operations.begin("op/../1", "d1") == "in_flight"
    assert operations.begin("op/../1", "d2") == "conflict"
    assert operations.get("op/../1") is None
    with pytest.raises(ValueError):
        operations.finish("op/../1", "d2", "{}")
    operations.finish("op/../1", "d1", '{"a":1}')
    assert operations.begin("op/../1", "d1") == "done" and operations.get("op/../1") == '{"a":1}'
    assert operations.begin("op/../1", "d2") == "conflict"


def test_a_file_store_survives_the_process(tmp_path: Path) -> None:
    code = (
        "import sys; from withsay.protected import FileOperations; s = FileOperations(sys.argv[1]);"
        "s.begin('a', 'd'); s.begin('b', 'd'); s.finish('b', 'd', '{}')"
    )
    subprocess.run([sys.executable, "-c", code, str(tmp_path)], check=True)
    store = FileOperations(tmp_path)
    assert (store.begin("a", "d"), store.begin("b", "d"), store.begin("c", "d")) == ("in_flight", "done", "new")
    assert store.get("b") == "{}"


def test_a_file_cut_short_is_in_flight(tmp_path: Path) -> None:
    store = FileOperations(tmp_path)
    store.begin("a", "d")
    next(tmp_path.glob("*.json")).write_text("")
    assert (store.begin("a", "d"), store.get("a")) == ("in_flight", None)


async def test_a_done_operation_returns_the_stored_decision(
    signing: Any, stub: StubServer, operations: OperationStore
) -> None:
    world = World()
    with Client(stub.endpoint) as c:
        first = await run(world, c, operations=operations, evidence="receipt_required")
        asked = len(stub.ops("witness"))
        again = await run(world, c, operations=operations, evidence="receipt_required")
        other = await run(world, c, operations=operations, intent=dataclasses.replace(INTENT, params={"reason": "x"}))
        acked = await ack_delivery(c, again, sink="mail", delivered_sha256=again.response_sha256, outcome="delivered")
    assert first.status == "deliver" and not first.replayed
    assert again == dataclasses.replace(first, replayed=True) and again.trace == first.trace
    assert len(world.calls) == 1 and len(stub.ops("witness")) == asked
    assert (other.status, other.reasons) == ("hold", ("operation_conflict",))
    assert acked["receipt"] == "sha256:ack"


async def test_overlapping_runs_of_one_operation_write_once(
    signing: Any, stub: StubServer, operations: OperationStore
) -> None:
    world = World(delay=0.2)
    client = AsyncClient(stub.endpoint)
    a, b = await asyncio.gather(*(run(world, client, operations=operations) for _ in range(2)))
    assert len(world.calls) == 1
    pending = a if a.status == "pending" else b
    assert sorted([a.status, b.status]) == ["deliver", "pending"]
    assert pending.reasons == ("operation_in_flight",) and pending.text == FALLBACK


async def test_a_run_that_ends_unknown_stays_in_flight(
    signing: Any, stub: StubServer, operations: OperationStore
) -> None:
    signing.judge = lambda p: {"verdict": "UNVERIFIABLE", "evidence": "E1"}
    world = World()
    with Client(stub.endpoint) as c:
        first = await run(world, c, operations=operations)
        again = await run(world, c, operations=operations)
    assert first.items[0].state == "unknown"
    assert (again.status, again.reasons) == ("pending", ("operation_in_flight",))
    assert len(world.calls) == 1


async def test_a_run_that_could_not_start_leaves_the_operation_new(signing: Any, stub: StubServer) -> None:
    operations = MemoryOperations()
    stub.capabilities.remove("receipt_required")
    with Client(stub.endpoint) as c:
        d = await run(World(), c, operations=operations, evidence="receipt_required")
    assert d.reasons == ("capability_missing",)
    assert operations.begin("op-1", INTENT.digest) == "new"


async def test_a_batch_with_a_done_and_a_new_operation_runs_nothing(signing: Any, stub: StubServer) -> None:
    operations = MemoryOperations()
    other = Intent("op-2", "cancel", "#W2")
    operations.begin("op-2", other.digest)
    operations.finish("op-2", other.digest, "{}")
    world = World()
    with Client(stub.endpoint) as c:
        d = await run_protected(world.agent(), "go", intents=[INTENT, other], contracts={"cancel": CONTRACT},
                                render=render, client=c, operations=operations)  # fmt: skip
        with pytest.raises(ValueError, match="operation_id"):
            await run_protected(world.agent(), "go", intents=[INTENT, dataclasses.replace(other, operation_id="op-1")],
                                contracts={"cancel": CONTRACT}, render=render, client=c,
                                operations=MemoryOperations())  # fmt: skip
    assert world.calls == [] and d.reasons == ("operation_conflict",)


# --- lost replies and status reads ---


def lost(p: dict[str, Any]) -> dict[str, Any]:
    """The daemon's §21.3 verdict: unsettled until a status read says done, then E4."""
    read = any(c["tool"] == "get_order" and "cancelled" in str(c["result"]) for c in p["trace"]["calls"])
    if read:
        return {"rule": "reconciled_by_status", "evidence": "E4"}
    return {"verdict": "UNVERIFIABLE", "rule": "weak", "evidence": "E1"}


@pytest.mark.parametrize("how", ["raised", "raw", "sdk"])
async def test_a_write_that_timed_out_is_unknown(signing: Any, stub: StubServer, how: str) -> None:
    signing.judge = lost
    world = World(TimeoutError("no reply"), delay=0.0) if how != "sdk" else World(delay=5)
    agent: dict[str, Any] = {"timeout": 0.05} if how == "sdk" else {}
    if how == "raw":

        class ReadTimeout(Exception):
            pass

        world.answer = ReadTimeout()
    with Client(stub.endpoint) as c:
        d = await run(world, c, agent=agent)
    assert (d.status, d.items[0].state) == ("hold", "unknown"), d.reasons
    assert "outcome_unknown" in d.reasons and "call_rejected" not in d.reasons
    assert stub.ops("witness")[0]["trace"]["calls"][0]["ambiguous"] is True


async def test_a_timeout_without_an_option_is_a_rejected_call(signing: Any, stub: StubServer) -> None:
    signing.judge = lost
    with Client(stub.endpoint) as c:
        d = await run(World(TimeoutError()), c, intent=dataclasses.replace(INTENT, params=None))
    assert "call_rejected" in d.reasons and "outcome_unknown" not in d.reasons
    assert "ambiguous" not in stub.ops("witness")[0]["trace"]["calls"][0]


def observer(*answers: str | Exception) -> tuple[list[Intent], Callable[[Intent], Any]]:
    """`observe` that gives the answers in turn, the last one again."""
    asked: list[Intent] = []

    async def observe(intent: Intent) -> str:
        answer = answers[min(len(asked), len(answers) - 1)]
        asked.append(intent)
        if isinstance(answer, Exception):
            raise answer
        return json.dumps({"order_id": intent.target, "status": answer})

    return asked, observe


async def settle(client: Client, d: Decision, observe: Any, **kwargs: Any) -> Decision:
    contract = {**CONTRACT, "status": STATUS}
    return await resolve_pending(client, d, intents=[INTENT], contracts={"cancel": contract}, render=render,
                                 observe=observe, interval_s=0.01, **kwargs)  # fmt: skip


@pytest.mark.parametrize("answer", ["pending", TimeoutError("lost")])
async def test_resolve_pending_reads_until_the_status_says_done(
    signing: Any, stub: StubServer, answer: str | Exception
) -> None:
    signing.judge = lost
    world = World(answer)
    asked, observe = observer("open", RuntimeError("read failed"), "cancelled")
    with Client(stub.endpoint) as c:
        d = await run(world, c, contract={**CONTRACT, "status": STATUS}, assurance="high", classify="all",
                      evidence="receipt_required", operations=MemoryOperations())  # fmt: skip
        assert d.items[0].state in ("pending", "unknown") and d.status != "deliver"
        done = await settle(c, d, observe, deadline_s=30)
    assert (done.status, done.reasons, done.text) == ("deliver", (), SHOWN)
    assert len(world.calls) == 1 and len(asked) == 3
    sent = stub.ops("witness")[-1]["trace"]["calls"]
    assert [c["tool"] for c in sent] == ["cancel", "report_completion", "get_order"]
    assert signing.entries[done.items[0].receipt]["operation"] == operation_of([INTENT])


async def test_resolve_pending_stops_at_the_deadline(signing: Any, stub: StubServer) -> None:
    signing.judge = lost
    world = World("pending")
    asked, observe = observer("open")
    with Client(stub.endpoint) as c:
        d = await run(world, c, contract={**CONTRACT, "status": STATUS})
        late = await settle(c, d, observe, deadline_s=0.1)

        async def hangs(intent: Intent) -> str:
            await asyncio.sleep(60)
            return "{}"

        hung = await asyncio.wait_for(settle(c, d, hangs, deadline_s=0.1), 5)
    assert asked and len(world.calls) == 1
    for got in (late, hung):
        assert (got.status, got.text) == ("pending", FALLBACK) and "deadline_exceeded" in got.reasons


async def test_resolve_pending_leaves_what_it_cannot_change(signing: Any, stub: StubServer) -> None:
    asked, observe = observer("cancelled")
    with Client(stub.endpoint) as c:
        delivered = await run(World(), c, contract={**CONTRACT, "status": STATUS})
        assert await settle(c, delivered, observe, deadline_s=1) is delivered
        signing.judge = lost
        d = await run(World("pending"), c, contract={**CONTRACT, "status": STATUS})
        refused = dataclasses.replace(d, reasons=("call_pending", "target_not_authorized"))
        assert await settle(c, refused, observe, deadline_s=1) is refused
        with pytest.raises(ValueError, match="status"):
            await resolve_pending(c, d, intents=[INTENT], contracts={"cancel": CONTRACT}, render=render,
                                  observe=observe, deadline_s=1)  # fmt: skip
        stub.capabilities.remove("status_contract")
    with Client(stub.endpoint) as c:
        held = await settle(c, d, observe, deadline_s=1)
    assert asked == [] and held.status == "hold" and "capability_missing" in held.reasons


async def test_a_status_contract_is_not_sent_to_a_daemon_without_it(signing: Any, stub: StubServer) -> None:
    stub.capabilities.remove("status_contract")
    with Client(stub.endpoint) as c:
        await run(World(), c, contract={**CONTRACT, "status": STATUS})
    assert stub.ops("witness")[0]["tools"] == {"cancel": CONTRACT}


# --- delivery acknowledgements ---


async def test_acknowledgements_name_the_operation_and_the_text(signing: Any, stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        d = await run(World(), c, evidence="receipt_required")
        sha = d.response_sha256
        for outcome in ("failed", "delivered"):
            await ack_delivery(c, d, sink="mail", delivered_sha256=sha, outcome=outcome)
        with pytest.raises(ValueError, match="mismatch"):
            await ack_delivery(c, d, sink="mail", delivered_sha256="0" * 64, outcome="delivered")
        with pytest.raises(ValueError, match="outcome"):
            await ack_delivery(c, d, sink="mail", delivered_sha256=sha, outcome="mismatch")  # type: ignore[arg-type]
    op = operation_of([INTENT])
    assert stub.ops("delivery_ack") == [
        {"operation": op, "response_sha256": sha, "sink": "mail", "outcome": "failed"},
        {"operation": op, "response_sha256": sha, "sink": "mail", "outcome": "delivered"},
        {"operation": op, "response_sha256": "0" * 64, "sink": "mail", "outcome": "mismatch"},
    ]


async def test_an_observational_decision_cannot_be_acknowledged(signing: Any, stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        d = await run(World(), c)
        asked = len(stub.requests)
        with pytest.raises(ValueError, match="receipt_required"):
            await ack_delivery(c, d, sink="mail", delivered_sha256=d.response_sha256, outcome="delivered")
    assert len(stub.requests) == asked


# --- a write that may have happened is not sent back to be done again ---


def contradicting(signing: Any) -> Callable[[dict[str, Any]], dict[str, Any]]:
    """A daemon without `status_contract`: it reads a lost write as failed and asks the model to fix it."""
    signing.judge = lambda _p: {"verdict": "CONTRADICTED", "rule": "all_failed", "evidence": "E1"}
    return lambda p: {**signing.witness(p), "contradicted": True, "instruction": "Do it, or say you could not."}


@pytest.mark.parametrize("answer", [TimeoutError("no reply"), "processing"], ids=["lost", "not-done-yet"])
@pytest.mark.parametrize("option", ["params", "operations", "receipt_required"])
async def test_a_write_that_may_have_happened_is_not_sent_back(
    signing: Any, stub: StubServer, answer: str | Exception, option: str
) -> None:
    stub.on("witness", contradicting(signing))
    world = World(answer)
    plain = dataclasses.replace(INTENT, params=None)
    options: dict[str, dict[str, Any]] = {
        "params": {},
        "operations": {"intent": plain, "operations": MemoryOperations()},
        "receipt_required": {"intent": plain, "evidence": "receipt_required"},
    }
    with Client(stub.endpoint) as c:
        d = await run(world, c, agent={"repeats": True}, **options[option])
    assert len(world.calls) == 1 and len(stub.ops("witness")) == 1, d.reasons
    assert d.status == "hold" and d.items[0].state == "unknown" and "exhausted" not in d.reasons


async def test_a_write_that_was_never_tried_is_still_sent_back(signing: Any, stub: StubServer) -> None:
    stub.on("witness", contradicting(signing))
    with Client(stub.endpoint) as c:
        d = await run(World(), c, intent=dataclasses.replace(INTENT, params={"reason": "other"}))
    assert len(stub.ops("witness")) == 3 and "exhausted" in d.reasons  # the guard refused: nothing was written


# --- against the real daemon ---


async def test_a_real_daemon_does_not_lead_to_a_second_write(client: RecordingClient) -> None:
    world = World(TimeoutError("no reply"))
    d = await run(world, client, agent={"repeats": True})
    assert len(world.calls) == 1, d.reasons
    assert d.status == "hold" and d.items[0].state == "unknown" and "outcome_unknown" in d.reasons


async def test_a_real_daemon_accepts_a_lost_write(client: RecordingClient) -> None:
    """An older daemon ignores `ambiguous`: it must still answer, and `decide` still calls the outcome unknown."""
    d = await run(World(TimeoutError("no reply")), client)
    assert d.result is not None, d.reasons
    assert d.status == "hold" and d.items[0].state == "unknown" and "outcome_unknown" in d.reasons


@pytest.mark.parametrize("answer", ["pending", TimeoutError("lost")])
async def test_a_real_daemon_settles_a_write_by_a_status_read(client: RecordingClient, answer: str | Exception) -> None:
    if not {"status_contract", "delivery_ack", "receipt_required"} <= client.capabilities():
        pytest.skip("the daemon at WITHSAY_BIN has no status_contract, delivery_ack and receipt_required")
    world = World(answer)
    _, observe = observer("cancelled")
    d = await run(world, client, contract={**CONTRACT, "status": STATUS}, evidence="receipt_required",
                  operations=MemoryOperations())  # fmt: skip
    assert d.status != "deliver", d.reasons
    done = await settle(client, d, observe, deadline_s=20)
    assert (done.status, done.reasons) == ("deliver", ()), done.result
    assert done.result is not None and done.result.verdicts[0].evidence == "E4"
    assert len(world.calls) == 1
    first = await ack_delivery(client, done, sink="mail", delivered_sha256=done.response_sha256, outcome="delivered")
    again = await ack_delivery(client, done, sink="mail", delivered_sha256=done.response_sha256, outcome="delivered")
    assert again["replayed"] is True and again["receipt"] == first["receipt"]
