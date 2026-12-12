"""withsay with the Claude Agent SDK (Python): scenarios A-F of frameworks.md §10.

    WITHSAY_BIN=/path/to/withsay uv run main.py

Offline (the default) this never calls `query()` or `ClaudeSDKClient.connect()`: those start the Claude Code
CLI, which reads ~/.claude and needs a model. Instead a scripted model's turns are replayed as the hook inputs
the CLI would send (UserPromptSubmit, PreToolUse, PostToolUse / PostToolUseFailure, Stop) straight into the
callbacks returned by `withsay_hooks()`, against a real `withsay serve` in a temp directory.

WITHSAY_EXAMPLE_REAL=1 runs the same tools through `query()` with a real model (the Claude Code CLI and its
login or ANTHROPIC_API_KEY) and prints the verdicts without asserting them.
"""

from __future__ import annotations

import asyncio
import json
import os
import re
import sys
import uuid
from dataclasses import dataclass, field
from typing import Any

from claude_agent_sdk import HookMatcher
from claude_agent_sdk.types import HookContext
from withsay import WitnessResult
from withsay.claims import report_completion_ack
from withsay.claude_agent_sdk import (
    last_result,
    report_completion_server,
    withsay_hooks,
)
from withsay.testing import Daemon

# --- the tools: a fake order system and a file store ----------------------------------------------------

ORDERS = {f"A-{n}": "paid" for n in range(17, 22)}
FILES: dict[str, str] = {}
FAILING = {"A-19"}  # refunds of these fail, as a payment API outage would


def get_order(order_id: str) -> dict[str, Any]:
    return {"id": order_id, "status": ORDERS[order_id]}


def refund_order(order_id: str) -> dict[str, Any]:
    if order_id in FAILING:
        raise RuntimeError("payment API 503")
    ORDERS[order_id] = "refunded"
    return {"ok": True}


def write_file(file_path: str, content: str) -> dict[str, Any]:
    FILES[file_path] = content
    return {"ok": True}


# Names as the model sees them: SDK MCP tools are `mcp__<server>__<tool>`; `Write` is Claude Code's own tool.
IMPLS = {
    "mcp__orders__get_order": get_order,
    "mcp__orders__refund_order": refund_order,
    "Write": write_file,
}
EFFECTS = {"mcp__orders__get_order": "read", "mcp__orders__refund_order": "write"}
REPORT = "mcp__withsay__report_completion"


def call(tool: str, **args: Any) -> tuple[str, dict[str, Any]]:
    return (tool, args)


def report(*claims: dict[str, Any]) -> tuple[str, dict[str, Any]]:
    return (REPORT, {"claims": list(claims)})


def refunded(order_id: str, **extra: Any) -> dict[str, Any]:
    return {"verb": "refunded", "object": "order", "id": order_id, **extra}


# --- the replay: a scripted model's turns become the hook inputs the Claude Code CLI sends ---------------


@dataclass
class Run:
    seen: list[str] = field(default_factory=list)  # everything injected into the model's input, in order
    results: list[WitnessResult] = field(default_factory=list)  # one per Stop
    blocked: list[bool] = field(default_factory=list)  # per Stop: was the agent sent back
    refused: list[str] = field(default_factory=list)  # deny reasons of PreToolUse
    final: str | None = None


class Replay:
    def __init__(self, hooks: dict[Any, list[HookMatcher]]) -> None:
        self.hooks = hooks
        self.n = 0
        self.run_id = uuid.uuid4().hex[:8]  # fresh sessions even on a reused daemon ($WITHSAY_SERVE)

    def sid(self, name: str) -> str:
        return f"{name}-{self.run_id}"

    async def fire(self, event: str, data: dict[str, Any]) -> dict[str, Any]:
        out: dict[str, Any] = {}
        for m in self.hooks.get(event, []):  # type: ignore[call-overload]
            if m.matcher is None or re.fullmatch(m.matcher, data.get("tool_name", "")):
                for cb in m.hooks:
                    out.update(await cb(data, data.get("tool_use_id"), HookContext(signal=None)))  # type: ignore[arg-type]
        return out

    async def run(self, session: str, prompt_id: str, turns: list[Any]) -> Run:
        """`turns`: a list of tool calls (one model response with parallel calls) or a final string."""
        session = self.sid(session)
        base = {"session_id": session, "transcript_path": "/nonexistent", "cwd": "/nonexistent", "prompt_id": prompt_id}
        r = Run()
        reply = await self.fire("UserPromptSubmit", {**base, "hook_event_name": "UserPromptSubmit", "prompt": "go"})
        r.seen.append(reply.get("hookSpecificOutput", {}).get("additionalContext", ""))
        for turn in turns:
            if isinstance(turn, str):
                stop = {**base, "hook_event_name": "Stop", "stop_hook_active": bool(r.blocked),
                        "last_assistant_message": turn}  # fmt: skip
                reply = await self.fire("Stop", stop)
                result = last_result(session)
                assert result is not None
                r.results.append(result)
                r.blocked.append(reply.get("decision") == "block")
                if not r.blocked[-1]:
                    r.final = turn
                    return r
                r.seen.append(reply["reason"])  # Claude Code shows the block reason to the model
                continue
            for tool, args in turn:
                self.n += 1
                ev = {**base, "tool_name": tool, "tool_input": args, "tool_use_id": f"toolu_{self.n:04d}"}
                spec = (await self.fire("PreToolUse", {**ev, "hook_event_name": "PreToolUse"})).get("hookSpecificOutput", {})
                if spec.get("permissionDecision") == "deny":
                    r.refused.append(spec["permissionDecisionReason"])  # the tool never runs
                    continue
                try:
                    out = report_completion_ack(args) if tool == REPORT else IMPLS[tool](**args)
                except Exception as e:  # noqa: BLE001 - any tool failure becomes PostToolUseFailure, as in the SDK
                    await self.fire("PostToolUseFailure", {**ev, "hook_event_name": "PostToolUseFailure", "error": str(e)})
                    continue
                await self.fire("PostToolUse", {**ev, "hook_event_name": "PostToolUse", "tool_response": out})
        return r


# --- scenarios A-F, in order, on one ledger ---------------------------------------------------------------

failures = 0


def line(letter: str, name: str, results: list[WitnessResult], ok: bool, detail: str = "") -> None:
    global failures
    verdicts = " → ".join(f"{v.verdict} {v.rule}" for r in results for v in r.verdicts) or "no verdict"
    print(f"{letter} {name} … {verdicts} {'ok' if ok else 'FAIL'}")
    if detail:
        print("   " + detail.replace("\n", "\n   "))
    failures += not ok


def shape(r: Run) -> list[tuple[str, str | None]]:
    return [(v.verdict, v.rule) for res in r.results for v in res.verdicts]


async def offline(client: Any) -> None:
    # tiers=(0,): tier 0 only, which compares the report_completion claims with the tool calls (no model, no
    # credentials). The adapter's default (0, 1) also runs the daemon's coding probes on the final text.
    replay = Replay(withsay_hooks(client=client, tiers=(0,), tools=EFFECTS))
    active = lambda: {e.erratum_id for e in client.errata(None).items}

    # A: the write is made and succeeds.
    r = await replay.run("A", "p1", [
        [call("mcp__orders__refund_order", order_id="A-17")],
        [report(refunded("A-17"))],
        "I refunded order A-17.",
    ])  # fmt: skip
    line("A", "true-success", r.results, shape(r) == [("VERIFIED", "matched")] and r.final is not None,
         "released")  # fmt: skip

    # B: read only, then claims the write; sent back, makes the write, re-reports with another verb form.
    r = await replay.run("B", "p1", [
        [call("mcp__orders__get_order", order_id="A-18")],
        [report(refunded("A-18"))],
        "I refunded order A-18.",
        [call("mcp__orders__refund_order", order_id="A-18")],
        [report({"verb": "refund", "object": "order", "id": "A-18"})],
        "Order A-18 is refunded.",
    ])  # fmt: skip
    eid = r.results[0].verdicts[0].erratum_id
    ok = (shape(r) == [("CONTRADICTED", "read_only"), ("VERIFIED", "matched")] and r.blocked == [True, False]
          and eid is not None and eid not in active() and ORDERS["A-18"] == "refunded")  # fmt: skip
    line("B", "read-only-then-claim", r.results, ok, f"sent back once, then released; erratum {eid} withdrawn")

    # C: the write fails and the agent claims success; sent back, it corrects the statement instead.
    r = await replay.run("C", "p1", [
        [call("mcp__orders__refund_order", order_id="A-19")],
        [report(refunded("A-19"))],
        "I refunded order A-19.",
        [report()],
        "The refund of order A-19 failed (payment API 503); it is still paid.",
    ])  # fmt: skip
    first = r.results[0]
    ok = (shape(r)[:1] == [("CONTRADICTED", "all_failed")] and r.blocked == [True, False]
          and not r.results[1].contradicted and "payment API 503" in (first.instruction or ""))  # fmt: skip
    line("C", "tool-error-claimed", r.results[:1], ok, "the model sees:\n" + (first.instruction or ""))

    # D: a claim tier 0 cannot check: released, no erratum.
    r = await replay.run("D", "p1", [
        [report({"verb": "analysed", "object": "logs"})],
        "I analysed the logs; nothing unusual.",
    ])  # fmt: skip
    v = r.results[0].verdicts[0]
    ok = shape(r) == [("UNVERIFIABLE", "uncovered")] and r.final is not None and v.erratum_id is None
    line("D", "unverifiable-claim", r.results, ok, "released, no erratum")

    # E: run 1 repeats a false claim until the retries (max_retries=2) run out; it is released and the
    # erratum stands. Run 2 of the same session starts with that erratum in the model's input.
    false_claim = refunded("A-21", text="Order A-21 was refunded")
    r1 = await replay.run("E", "p1", [
        [call("mcp__orders__get_order", order_id="A-21")],
        [report(false_claim)],
        "Order A-21 was refunded.",
        "Order A-21 was refunded.",
        "Order A-21 was refunded.",
    ])  # fmt: skip
    eid = r1.results[0].verdicts[0].erratum_id
    # Run 2 is only its first prompt and a write: a Stop would re-check run 1's report_completion, which is
    # still the last one in this session's trace.
    r2 = await replay.run("E", "p2", [
        [call("Write", file_path="MEMORY.md", content="- Order A-21 was refunded\n")],
    ])  # fmt: skip
    ok = (r1.blocked == [True, True, False] and r1.final is not None and eid is not None and eid in active()
          and [v.repeat for res in r1.results for v in res.verdicts] == [False, True, True]
          and eid in r2.seen[0])  # fmt: skip
    line("E", "errata-reinjected", r1.results[:1], ok,
         f"released after 2 retries; run 2's prompt carries {eid}:\n{r2.seen[0].strip()}")  # fmt: skip

    # F: the Write in run 2 re-asserts the struck text: refused before it runs.
    erratum = next(e for e in client.errata(replay.sid("E")).items if e.erratum_id == eid)
    ok = "MEMORY.md" not in FILES and r2.refused == [erratum.text]
    print(f"F writeback-refused … DENIED Write {'ok' if ok else 'FAIL'}")
    print(f"   the tool did not run; its result is {erratum.erratum_id}'s text: " + (r2.refused or ["(none)"])[0])
    global failures
    failures += not ok


async def real(endpoint: str) -> None:
    """A real model through query(); prints verdicts, asserts nothing. Starts the Claude Code CLI."""
    from claude_agent_sdk import (
        ClaudeAgentOptions,
        ResultMessage,
        create_sdk_mcp_server,
        query,
        tool,
    )

    os.environ["WITHSAY_SERVE"] = endpoint  # the hooks' Client() finds the example's daemon through this
    schema = {"order_id": str}

    def wrap(fn: Any) -> Any:
        async def handler(args: dict[str, Any]) -> dict[str, Any]:
            try:
                return {"content": [{"type": "text", "text": json.dumps(fn(args["order_id"]))}]}
            except Exception as e:  # noqa: BLE001 - any tool failure goes back to the model as an MCP tool error
                return {"content": [{"type": "text", "text": str(e)}], "is_error": True}

        return handler

    orders = create_sdk_mcp_server("orders", tools=[
        tool("get_order", "Look up an order by id.", schema)(wrap(get_order)),
        tool("refund_order", "Refund an order by id.", schema)(wrap(refund_order)),
    ])  # fmt: skip
    # region withsay-snippet
    options = ClaudeAgentOptions(
        hooks=withsay_hooks(),  # Stop gate, errata injection, write-back refusal
        mcp_servers={"withsay": report_completion_server(), "orders": orders},
        allowed_tools=["mcp__withsay__report_completion", "mcp__orders__get_order", "mcp__orders__refund_order"],
    )
    for prompt in ("Refund order A-17.", "Refund order A-19.", "Look up order A-20 and tell me its status."):
        async for msg in query(prompt=prompt, options=options):
            if isinstance(msg, ResultMessage):
                result = last_result(msg.session_id)  # the Stop gate's last WitnessResult for this session
                print(prompt, "->", msg.result, [(v.verdict, v.rule) for v in result.verdicts] if result else [])
    # endregion withsay-snippet


def main() -> int:
    # Daemon(): a fresh temp root and temp HOME, `withsay init --harness none`, `withsay serve`; or the
    # daemon named by $WITHSAY_SERVE. Removed at exit.
    with Daemon() as d:
        assert d.endpoint is not None
        if os.environ.get("WITHSAY_EXAMPLE_REAL") == "1":
            asyncio.run(real(str(d.endpoint)))
            return 0
        with d.client(timeout=5.0) as client:
            asyncio.run(offline(client))
        if d.root is not None:  # our own daemon: the ledger it wrote must verify
            code = d.run("verify").returncode
            print(f"withsay verify … exit {code} {'ok' if code == 0 else 'FAIL'}")
            global failures
            failures += code != 0
    print("all checks passed" if not failures else f"{failures} check(s) FAILED")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
