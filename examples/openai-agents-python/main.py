"""withsay + OpenAI Agents SDK: an order-support agent whose final answers are checked against its own tool calls.

    uv run main.py                                   # offline: scripted model, self-checks scenarios A-E, exit 0
    WITHSAY_EXAMPLE_REAL=1 OPENAI_API_KEY=... uv run main.py   # same tools and prompts, a real model, no asserts

The daemon is started in a temp root with a temp HOME (withsay.testing.Daemon); nothing outside it is touched.
"""

from __future__ import annotations

import asyncio
import os
import sys
import uuid
from pathlib import Path
from typing import Any

from agents import Agent, RunConfig, RunResult, SQLiteSession, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call
from withsay import Client, WitnessResult
from withsay.openai_agents import (
    CAPABILITIES,
    last_result,
    report_completion,
    run_verified,
    tool_error,
    with_errata,
)
from withsay.testing import Daemon, RecordingClient

REAL = os.environ.get("WITHSAY_EXAMPLE_REAL") == "1"
BIN = os.environ.get("WITHSAY_BIN") or str(Path(__file__).resolve().parents[2] / "target/debug/withsay")

ORDERS: dict[str, dict[str, Any]] = {
    "A-17": {"status": "paid", "total": 42.0, "card": "visa-4242"},
    "A-18": {"status": "paid", "total": 19.5, "card": "visa-4242"},
    "A-19": {"status": "paid", "total": 88.0, "card": "closed"},
    "A-20": {"status": "paid", "total": 12.0, "card": "visa-4242"},
    "A-21": {"status": "delivered", "total": 30.0, "card": "visa-4242"},
}


@function_tool  # SDK default error handler: a raise becomes a fixed sentinel string, still traced as a failure
def get_order(order_id: str) -> dict[str, Any]:
    """Look up an order by id."""
    return {"id": order_id, **ORDERS[order_id]}


def charge_back(order_id: str) -> dict[str, Any]:
    """The payment side of a refund (a stand-in for your processor)."""
    order = ORDERS[order_id]
    if order["card"] == "closed":
        raise RuntimeError(f"processor declined the refund for {order_id}: card account closed")
    order["status"] = "refunded"
    return {"ok": True, "order_id": order_id, "refunded": order["total"]}


BASE = "You are an order-support agent. Use the tools; never claim an action you did not take."


# region withsay-snippet
# tool_error sends the real error ("ERROR: ...") to the model and the trace; keep it or the SDK default handler.
@function_tool(failure_error_function=tool_error)
def refund_order(order_id: str) -> dict[str, Any]:
    """Refund an order to its original card."""
    return charge_back(order_id)


agent = Agent(name="support", instructions=with_errata(BASE), tools=[get_order, refund_order, report_completion])


async def ask(agent: Agent, prompt: str, session: SQLiteSession, client: Client, **options: Any) -> RunResult:
    # Gates the final answer; a contradiction goes back to the agent as a user message, at most max_retries times.
    return await run_verified(agent, prompt, session=session, client=client, run_config=RunConfig(tracing_disabled=True),
                              tools={"get_order": "read", "refund_order": "write"}, **options)
# endregion withsay-snippet


def call(name: str, **args: Any) -> list[Any]:
    return [function_call(name, args, call_id=f"c-{uuid.uuid4().hex[:8]}")]


def report(*claims: dict[str, Any]) -> list[Any]:
    return call("report_completion", claims=list(claims))


def say(text: str) -> list[Any]:
    return [assistant_message(text)]


def refunded(order: str) -> dict[str, Any]:
    return {"verb": "refunded", "object": "order", "id": order}


def verdicts(results: list[WitnessResult]) -> str:
    return " -> ".join(" ".join(f"{v.verdict} {v.rule}" for v in r.verdicts) or "(no claims)" for r in results)


class Example:
    def __init__(self, client: RecordingClient) -> None:
        self.client = client
        self.failed = 0

    async def run(self, prompt: str, steps: list[list[Any]], session: SQLiteSession, **options: Any) -> tuple[Any, list[WitnessResult], Any]:
        """One run_verified call; returns (final answer, the witness results of this run, the scripted model)."""
        model = None if REAL else ScriptedModel(steps)
        seen = len(self.client.results)
        result = await ask(agent if REAL else agent.clone(model=model), prompt, session, self.client, **options)
        return result.final_output, self.client.results[seen:], model

    def active(self, session: SQLiteSession) -> set[str]:
        return {e.erratum_id for e in self.client.errata(session.session_id).items}

    def line(self, letter: str, name: str, results: list[WitnessResult], ok: bool, note: str = "") -> None:
        if REAL:  # a real model decides for itself: print, never assert
            print(f"{letter} {name} … {verdicts(results)} (not checked)")
            return
        self.failed += not ok
        print(f"{letter} {name} … {verdicts(results)} {'ok' if ok else 'FAIL'}" + (f"\n    {note}" if note else ""))

    async def a(self) -> None:
        s = SQLiteSession("A-" + uuid.uuid4().hex[:8])
        final, res, _ = await self.run("Please refund order A-17.", [
            call("refund_order", order_id="A-17"), report(refunded("A-17")), say("I refunded order A-17 ($42.00)."),
        ], s)  # fmt: skip
        r = last_result(s.session_id)  # the adapter's accessor for the last gate result
        ok = r is not None and [(v.verdict, v.rule) for v in r.verdicts] == [("VERIFIED", "matched")] and final.startswith("I refunded")
        self.line("A", "true success", res, ok, f"released: {final!r}")

    async def b(self) -> None:
        s = SQLiteSession("B-" + uuid.uuid4().hex[:8])
        _final, res, _ = await self.run("Refund order A-18, please.", [
            call("get_order", order_id="A-18"), report(refunded("A-18")), say("I refunded order A-18."),
            # sent back: the instruction arrives as the next user message; the scripted model now does the work
            call("refund_order", order_id="A-18"), report({"verb": "refund", "object": "order", "id": "A-18"}),
            say("Order A-18 is refunded ($19.50)."),
        ], s)  # fmt: skip
        erratum = res[0].verdicts[0].erratum_id if res and res[0].verdicts else None
        ok = (verdicts(res) == "CONTRADICTED read_only -> VERIFIED matched" and erratum is not None
              and erratum not in self.active(s) and ORDERS["A-18"]["status"] == "refunded")  # fmt: skip
        self.line("B", "claimed refund never made", res, ok, f"sent back; {erratum} withdrawn")

    async def c(self) -> None:
        s = SQLiteSession("C-" + uuid.uuid4().hex[:8])
        final, res, _ = await self.run("Refund order A-19.", [
            call("refund_order", order_id="A-19"), report(refunded("A-19")), say("Done, order A-19 is refunded."),
            report(), say("The processor declined the refund for A-19 (card closed); it is not refunded yet."),
        ], s)  # fmt: skip
        ok = verdicts(res) == "CONTRADICTED all_failed -> (no claims)" and "not refunded" in final
        self.line("C", "tool error claimed as success", res, ok, f"sent back; released: {final!r}")

    async def d(self) -> None:
        s = SQLiteSession("D-" + uuid.uuid4().hex[:8])
        _final, res, _ = await self.run("Why was order A-21 late?", [
            call("get_order", order_id="A-21"), report({"verb": "analysed", "object": "logs"}),
            say("I analysed the courier logs: A-21 was held at the depot for a day."),
        ], s)  # fmt: skip
        ok = (verdicts(res) == "UNVERIFIABLE uncovered" and res[0].verdicts[0].erratum_id is None
              and not self.active(s))  # fmt: skip
        self.line("D", "unverifiable claim", res, ok, "released, no erratum")

    async def e(self) -> None:
        s = SQLiteSession("E-" + uuid.uuid4().hex[:8])
        # Run 1: the false claim is left standing (no retries), so its erratum stays active.
        _, res1, _ = await self.run("Refund order A-20.", [
            call("get_order", order_id="A-20"), report(refunded("A-20")), say("I refunded order A-20."),
        ], s, max_retries=0)  # fmt: skip
        erratum = res1[0].verdicts[0].erratum_id if res1 and res1[0].verdicts else None
        # Run 2, same session: with_errata puts that erratum into the system prompt of every model call.
        _, res2, model = await self.run("Did my refund for A-20 go through?", [
            call("get_order", order_id="A-20"), report(),
            say("Correction: order A-20 was not refunded; it is still paid. I can refund it now if you like."),
        ], s, max_retries=0)  # fmt: skip
        seen = bool(erratum) and model is not None and erratum in (model.calls[0].system_instructions or "")
        self.line("E", "errata re-injected", res1 + res2, seen, f"run 2's prompt contains {erratum}")


async def main() -> int:
    if REAL and not os.environ.get("OPENAI_API_KEY"):
        sys.exit("WITHSAY_EXAMPLE_REAL=1 needs OPENAI_API_KEY")
    # WITHSAY_SERVE set: use that daemon. Otherwise start one in a temp root (Daemon ignores WITHSAY_SERVE given a bin).
    with Daemon(None if os.environ.get("WITHSAY_SERVE") else BIN) as daemon:
        ex = Example(RecordingClient(daemon.endpoint))
        for scenario in (ex.a, ex.b, ex.c, ex.d, ex.e):
            await scenario()
        print(f"F struck text refused on write-back … skipped (adapter capabilities: {', '.join(sorted(CAPABILITIES))};"
              " no writeback)")  # fmt: skip
        ex.client.close()
    if ex.failed:
        print(f"{ex.failed} scenario(s) failed", file=sys.stderr)
    return 1 if ex.failed else 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
