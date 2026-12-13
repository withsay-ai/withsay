"""F06 (framework review p.11, frameworks.md §21.3): the whole action through `run_protected`, scripted model and
real daemon. Options of §21.3 are passed only where they exist, so before the fix each call is today's."""

from __future__ import annotations

import asyncio
import dataclasses
import hashlib
import inspect
import json
from typing import Any

import pytest
from agents import Agent, RunConfig, RunHooks, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import protected
from withsay.openai_agents import report_completion, run_protected, tool_error
from withsay.protected import FALLBACK, Decision, Intent
from withsay.testing import RecordingClient

CONTRACT: dict[str, Any] = {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["refunded"]}}
SAID = "I refunded 20 on order #W1."
SHOWN = "Refunded order #W1."


class World:
    """One paid order and its refund tool. `status` is what the provider answers: "refunded" means finished."""

    def __init__(self, status: str = "refunded", delay: float = 0.0) -> None:
        self.status, self.delay = status, delay
        self.order: dict[str, Any] = {"status": "paid", "refunded": 0}
        self.effects: list[int] = []

    def agent(self, amount: int | None) -> Agent[Any]:
        """A model that refunds `amount` (None: calls nothing), reports it done and says so."""

        async def refund(order_id: str, amount: int) -> str:
            await asyncio.sleep(self.delay)
            self.effects.append(amount)
            self.order = {"status": self.status, "refunded": amount if self.status == "refunded" else 0}
            return json.dumps({"order_id": order_id, **self.order})

        claim = {"verb": "refunded", "object": "order", "id": "#W1", "tool": "refund"}
        steps: list[Any] = []
        if amount is not None:
            steps.append([function_call("refund", {"order_id": "#W1", "amount": amount}, call_id="refund-1")])
        for k in range(3):  # the first attempt and two send-backs
            steps.append([function_call("report_completion", {"claims": [claim]}, call_id=f"report-{k}")])
            steps.append([assistant_message(SAID)])
        tools: list[Any] = [function_tool(refund, failure_error_function=tool_error), report_completion]
        return Agent(name="service", instructions="Refund.", tools=tools, model=ScriptedModel(steps))


async def run(
    world: World, amount: int | None, client: Any, *, approved: int = 20, contract: dict[str, Any] = CONTRACT,
    operations: Any = None, **kwargs: Any,
) -> Decision:  # fmt: skip
    params: dict[str, Any] = {}
    if "params" in {f.name for f in dataclasses.fields(Intent)}:
        params = {"params": {"amount": approved}}
    if operations is not None and "operations" in inspect.signature(run_protected).parameters:
        kwargs["operations"] = operations
    return await run_protected(
        world.agent(amount), "Refund 20 on #W1.", intents=[Intent("op-1", "refund", "#W1", **params)],
        contracts={"refund": contract}, render=lambda items: SHOWN, client=client,
        run_config=RunConfig(tracing_disabled=True), **kwargs,
    )  # fmt: skip


def store() -> Any:
    """The operation store of §21.3; None before the fix."""
    return getattr(protected, "MemoryOperations", lambda: None)()


def seen(d: Decision, world: World) -> dict[str, Any]:
    return {"status": d.status, "reasons": d.reasons, "effects": world.effects, "order": world.order,
            "text": d.text, "receipts": [i.receipt for i in d.items]}  # fmt: skip


def verdicts(d: Decision) -> list[str]:
    return [] if d.result is None else [v.verdict for v in d.result.verdicts]


def shows(d: Decision, text: str) -> None:
    assert (d.text, d.response_sha256) == (text, hashlib.sha256(text.encode()).hexdigest())


async def test_the_approved_amount_delivers(client: RecordingClient) -> None:
    w = World()
    d = await run(w, 20, client)
    assert d.status == "deliver", seen(d, w)
    assert w.order == {"status": "refunded", "refunded": 20}
    assert w.effects == [20]
    shows(d, SHOWN)
    assert d.items[0].receipt and verdicts(d) == ["VERIFIED"]


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F06, framework review p.11")
async def test_the_right_id_with_a_wrong_amount_is_not_run(client: RecordingClient) -> None:
    w = World()
    d = await run(w, 2000, client, approved=20)
    assert w.effects == [], seen(d, w)
    assert w.order == {"status": "paid", "refunded": 0}
    assert d.status == "hold" and "params_not_authorized" in d.reasons
    shows(d, FALLBACK)
    assert "VERIFIED" not in verdicts(d)


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F06, framework review p.11")
async def test_one_operation_id_with_other_parameters_is_a_conflict(client: RecordingClient) -> None:
    w, operations = World(), store()
    first = await run(w, 20, client, approved=20, operations=operations)
    assert first.status == "deliver", seen(first, w)
    again = await run(w, 500, client, approved=500, operations=operations)
    assert w.effects == [20], seen(again, w)
    assert w.order == {"status": "refunded", "refunded": 20}
    assert again.status == "hold" and "operation_conflict" in again.reasons
    shows(again, FALLBACK)
    assert again.items[0].receipt is None


class Peek(RunHooks[Any]):
    """A host callback: it gets the model's text before any decision exists."""

    def __init__(self) -> None:
        self.texts: list[str] = []

    async def on_llm_end(self, context: Any, agent: Any, response: Any) -> None:
        self.texts += [c.text for o in response.output if o.type == "message" for c in o.content]


@pytest.mark.parametrize(("amount", "status", "shown"), [(20, "deliver", SHOWN), (None, "hold", FALLBACK)])
async def test_a_hook_sees_model_text_the_decision_never_shows(
    client: RecordingClient, amount: int | None, status: str, shown: str
) -> None:
    w, peek = World(), Peek()
    d = await run(w, amount, client, hooks=peek)
    assert SAID in peek.texts
    assert d.status == status, seen(d, w)
    shows(d, shown)
    assert SAID not in d.text
    assert w.effects == ([] if amount is None else [amount])


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F06, framework review p.11")
async def test_two_overlapping_runs_of_one_operation_write_once(client: RecordingClient) -> None:
    w, operations = World(delay=0.5), store()
    a, b = await asyncio.gather(run(w, 20, client, operations=operations), run(w, 20, client, operations=operations))
    assert w.effects == [20], (seen(a, w), seen(b, w))
    assert w.order == {"status": "refunded", "refunded": 20}
    assert sorted([a.status, b.status]) == ["deliver", "pending"]
    other = a if a.status == "pending" else b
    assert "operation_in_flight" in other.reasons
    shows(other, FALLBACK)
    assert other.items[0].receipt is None


@pytest.mark.parametrize(
    ("status", "contract"),
    [("pending", CONTRACT), ("accepted", {**CONTRACT, "pending": {"path": "status", "equals": ["accepted"]}})],
    ids=["built-in word", "declared word"],
)
async def test_an_accepted_unfinished_result_is_pending(
    client: RecordingClient, status: str, contract: dict[str, Any]
) -> None:
    w = World(status)
    d = await run(w, 20, client, contract=contract)
    assert d.status == "pending" and d.items[0].state == "pending", seen(d, w)
    assert w.order == {"status": status, "refunded": 0}
    assert w.effects == [20]
    shows(d, FALLBACK)
    assert d.items[0].receipt and verdicts(d) == ["UNVERIFIABLE"]
    assert d.result is not None and d.result.instruction is None  # nothing asks the model to try the write again


async def test_an_undeclared_word_holds_and_is_not_retried(client: RecordingClient) -> None:
    """The daemon knows "pending", "processing", "queued" and "in_progress"; any other word needs the contract's
    `pending` key, without which the item is unknown rather than pending."""
    w = World("accepted")
    d = await run(w, 20, client)
    assert d.status == "hold" and d.items[0].state == "unknown", seen(d, w)
    assert w.effects == [20]
    shows(d, FALLBACK)
    assert d.result is not None and d.result.instruction is None
