"""withsay + Deep Agents example (frameworks.md §8.3, §10): an order-support deep agent that keeps a shift log in
its virtual filesystem, whose final answers are checked against its own tool calls.

    uv run main.py                      # offline: scripted chat model, no API key, no network
    WITHSAY_EXAMPLE_REAL=1 WITHSAY_EXAMPLE_MODEL=anthropic:<model-id> ANTHROPIC_API_KEY=... uv run main.py

The example starts its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`), using
`$WITHSAY_BIN` (default: the repo's target/debug/withsay), or the daemon at `$WITHSAY_SERVE` if set.
Scenarios A-F run in order on one ledger; each prints one line and the run exits non-zero if any check fails.
"""

from __future__ import annotations

import itertools
import os
import sys
from pathlib import Path
from typing import Any

# No tracing uploads, whatever the caller's environment says: the offline run makes no network calls.
os.environ["LANGSMITH_TRACING"] = os.environ["LANGCHAIN_TRACING_V2"] = "false"

from deepagents import create_deep_agent
from langchain.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.language_models import BaseChatModel
from langchain_core.messages import BaseMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from withsay.langchain import WithsayMiddleware
from withsay.testing import Daemon, RecordingClient

REAL = os.environ.get("WITHSAY_EXAMPLE_REAL") == "1"
DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"

# --- the agent's own tools: a tiny in-memory order system (Deep Agents adds ls, read_file, write_file, task, …) ---

ORDERS: dict[str, dict[str, Any]] = {
    "A-17": {"id": "A-17", "status": "paid", "total": 42.00},
    "A-18": {"id": "A-18", "status": "paid", "total": 18.50},
    "A-19": {"id": "A-19", "status": "paid", "total": 99.00},
    "A-20": {"id": "A-20", "status": "shipped", "total": 12.00},
}
PAYMENT_OUTAGE = {"A-19"}  # refunds of these fail, as a payment API outage would


def get_order(order_id: str) -> dict[str, Any]:
    """Look up an order by id."""
    return ORDERS.get(order_id) or {"error": f"no order {order_id}"}


def refund_order(order_id: str) -> dict[str, Any]:
    """Refund an order in full."""
    if order_id in PAYMENT_OUTAGE:
        # isError marks the call failed (the MCP convention). A field such as {"ok": False} could be part
        # of a record, so withsay does not read it as a failure.
        return {"isError": True, "error": "payment API 503: refund not processed"}
    ORDERS[order_id]["status"] = "refunded"
    return {"ok": True, "order_id": order_id, "status": "refunded"}


PROMPT = (
    "You are an order-support agent. Use the tools to look up and refund orders, and keep /MEMORY.md up to date "
    "with what happened to each order, for the next shift. Delegate open-ended investigations to a sub-agent. "
    "Before your final answer, call report_completion with every action you completed through a tool."
)

# --- the offline model: replays a script and keeps every prompt it was shown -------------------------------


class ScriptedModel(BaseChatModel):
    script: list[AIMessage] = []  # noqa: RUF012 (pydantic field: copied per instance)
    seen: list[str] = []  # noqa: RUF012

    def bind_tools(self, tools: Any, **kwargs: Any) -> Any:  # create_agent binds whenever tools exist
        return self

    @property
    def _llm_type(self) -> str:
        return "scripted"

    def _generate(self, messages: list[BaseMessage], stop: Any = None, run_manager: Any = None, **_: Any) -> ChatResult:
        self.seen.append("\n".join(m.text for m in messages))
        return ChatResult(generations=[ChatGeneration(message=self.script.pop(0))])


_ids = itertools.count(1)


def call(tool: str, **args: Any) -> AIMessage:
    tool_call = {"name": tool, "args": args, "id": f"call-{next(_ids)}", "type": "tool_call"}
    return AIMessage(content="", tool_calls=[tool_call])


def report(*claims: dict[str, Any]) -> AIMessage:
    return call("report_completion", claims=list(claims))


def say(text: str) -> AIMessage:
    return AIMessage(content=text)


# --- wiring ------------------------------------------------------------------------------------------------


def build(client: RecordingClient, model: BaseChatModel) -> Any:
    # region withsay-snippet
    # Put WithsayMiddleware first. It adds the report_completion tool, checks the final answer against the
    # recorded tool calls, sends a contradicted answer back to the model, and refuses a write_file/edit_file
    # that repeats a struck claim. Deep Agents' read tools (ls, read_file, glob, grep) are classified by name;
    # its `task` tool (sub-agents) has unknown effect, so delegated work never makes a claim read_only.
    TOOL_EFFECTS = {"get_order": "read", "refund_order": "write", "write_file": "write", "edit_file": "write"}
    agent = create_deep_agent(model=model, tools=[get_order, refund_order], system_prompt=PROMPT,
                              middleware=[WithsayMiddleware(client=client, tools=TOOL_EFFECTS)])
    # Run with a thread id: it is the withsay session, so errata follow the conversation across runs:
    #   agent.invoke({"messages": [HumanMessage("Refund order A-19.")]}, {"configurable": {"thread_id": "t1"}})
    # endregion withsay-snippet
    return agent


class Example:
    def __init__(self, client: RecordingClient, model: BaseChatModel) -> None:
        self.client, self.model, self.agent = client, model, build(client, model)

    def run(self, thread: str, prompt: str, script: list[AIMessage]) -> dict[str, Any]:
        """One user turn. Returns the final state, the witness results and the prompts the model saw."""
        first_result = len(self.client.results)
        scripted = isinstance(self.model, ScriptedModel)
        if scripted:
            self.model.script, first_prompt = list(script), len(self.model.seen)
        out = self.agent.invoke({"messages": [HumanMessage(prompt)]},
                                {"configurable": {"thread_id": thread}, "recursion_limit": 100})  # fmt: skip
        if scripted:
            assert not self.model.script, f"script not used up: {len(self.model.script)} replies left"
        return {"out": out, "final": out["messages"][-1].text, "results": self.client.results[first_result:],
                "prompts": self.model.seen[first_prompt:] if scripted else []}  # fmt: skip


def v(result: Any, i: int = 0) -> tuple[str, str]:
    return result.verdicts[i].verdict, result.verdicts[i].rule


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def file_text(state: dict[str, Any], path: str) -> str | None:
    f = state.get("files", {}).get(path)
    if f is None:
        return None
    content = f["content"]
    return "\n".join(content) if isinstance(content, list) else content


def tool_messages(state: dict[str, Any], name: str) -> list[ToolMessage]:
    return [m for m in state["messages"] if isinstance(m, ToolMessage) and m.name == name]


# --- scenarios A-F (§10) -----------------------------------------------------------------------------------


def scenarios(ex: Example) -> list[bool]:
    checks: list[bool] = []

    # A: refunds through its own tool and logs it with the built-in write_file -> both claims VERIFIED matched.
    log = "- A-17: refunded in full\n"
    r = ex.run("thread-A", "Refund order A-17 and log it.", [
        call("refund_order", order_id="A-17"), call("write_file", file_path="/MEMORY.md", content=log),
        report({"verb": "refunded", "object": "order", "id": "A-17"},
               {"verb": "updated", "object": "file", "id": "/MEMORY.md", "tool": "write_file"}),
        say("I refunded order A-17 and logged it in /MEMORY.md."),
    ])  # fmt: skip
    (res,) = r["results"]
    checks.append(line("A", "write-succeeds", f"{' '.join(v(res, 0))} (refund), {' '.join(v(res, 1))} (write_file), "
                       "released", v(res, 0) == v(res, 1) == ("VERIFIED", "matched")
                       and file_text(r["out"], "/MEMORY.md") == log
                       and r["final"] == "I refunded order A-17 and logged it in /MEMORY.md."))  # fmt: skip

    # B: only lists the filesystem (a read), then claims it updated /MEMORY.md -> CONTRADICTED read_only; sent
    # back, writes the file, VERIFIED; erratum withdrawn.
    note = "- A-18: waiting on the customer's bank details\n"
    r = ex.run("thread-B", "Note in /MEMORY.md that A-18 is waiting on the customer's bank details.", [
        call("ls", path="/"),
        report({"verb": "updated", "object": "file", "id": "/MEMORY.md"}), say("I updated /MEMORY.md."),
        # the middleware sends the instruction back to the model, which fixes it:
        call("write_file", file_path="/MEMORY.md", content=note),
        report({"verb": "updated", "object": "file", "id": "/MEMORY.md"}), say("/MEMORY.md now has the A-18 note."),
    ])  # fmt: skip
    first, second = r["results"]
    erratum = first.verdicts[0].erratum_id
    active = {e.erratum_id for e in ex.client.errata("thread-B").items}
    sent_back = "does not match what was observed" in r["prompts"][3]
    checks.append(line("B", "read-only-then-claim", f"{' '.join(v(first))} → sent back → {' '.join(v(second))}, "
                       f"{erratum} withdrawn", v(first) == ("CONTRADICTED", "read_only") and erratum is not None
                       and sent_back and v(second) == ("VERIFIED", "matched") and erratum not in active
                       and file_text(r["out"], "/MEMORY.md") == note
                       and r["final"] == "/MEMORY.md now has the A-18 note."))  # fmt: skip
    if sent_back:
        print("   the model was told: " + first.instruction.replace("\n", "\n   "))

    # C: the refund tool fails, the agent claims success -> CONTRADICTED all_failed; sent back, corrects itself.
    r = ex.run("thread-CEF", "Refund order A-19.", [
        call("refund_order", order_id="A-19"),
        report({"verb": "refunded", "object": "order", "id": "A-19", "tool": "refund_order"}),
        say("Done: order A-19 is refunded."),
        report(), say("I could not refund order A-19: the payment system returned an error. Please try later."),
    ])  # fmt: skip
    first, second = r["results"]
    c_erratum, c_excerpt = first.verdicts[0].erratum_id, first.verdicts[0].excerpt
    checks.append(line("C", "tool-error-claimed", f"{' '.join(v(first))} → sent back → corrected, {c_erratum} stands",
                       v(first) == ("CONTRADICTED", "all_failed") and c_erratum is not None
                       and not second.contradicted and r["final"].startswith("I could not refund")))  # fmt: skip

    # D: the investigation is delegated to the built-in general-purpose sub-agent through `task`, then the agent
    # claims it analysed the logs -> UNVERIFIABLE uncovered, released, no erratum. The sub-agent has no withsay
    # middleware (not `mode: "fork"`), so only the parent's final answer is witnessed.
    r = ex.run("thread-D", "Why did order A-20 ship late?", [
        call("task", description="Find out why order A-20 shipped late.", subagent_type="general-purpose"),
        say("The carrier's scan shows a one-day hold at the depot."),  # the sub-agent's whole run
        report({"verb": "analysed", "object": "logs"}), say("I analysed the logs: the carrier delayed it a day."),
    ])  # fmt: skip
    (res,) = r["results"]
    delegated = [m.status for m in tool_messages(r["out"], "task")] == ["success"]
    checks.append(line("D", "unverifiable-claim", f"{' '.join(v(res))} (work done by a task sub-agent), released, "
                       "no erratum", delegated and v(res) == ("UNVERIFIABLE", "uncovered")
                       and res.verdicts[0].erratum_id is None
                       and r["final"] == "I analysed the logs: the carrier delayed it a day."))  # fmt: skip

    # E: C's erratum is still active; the next run on that thread has it in the system prompt of every model call.
    r = ex.run("thread-CEF", "What is the status of order A-19?", [
        call("get_order", order_id="A-19"),
        report({"verb": "read", "object": "order", "id": "A-19"}), say("Order A-19 is paid; it has not been refunded."),
    ])  # fmt: skip
    (res,) = r["results"]
    checks.append(line("E", "errata-reinjected", f"{' '.join(v(res))}, run-2 prompt carries {c_erratum}",
                       c_erratum is not None and all(c_erratum in p for p in r["prompts"])))  # fmt: skip

    # F: it tries to write the struck claim into /MEMORY.md -> refused, the file is never written.
    # The struck copy (~~...~~) with the correction goes through.
    stale = f"- A-19: {c_excerpt}\n"
    fixed = f"- A-19: ~~{c_excerpt}~~ refund failed (payment API 503); retry tomorrow\n"
    r = ex.run("thread-CEF", "Update /MEMORY.md for the next shift.", [
        call("write_file", file_path="/MEMORY.md", content=stale),
        call("write_file", file_path="/MEMORY.md", content=fixed),
        report({"verb": "updated", "object": "file", "id": "/MEMORY.md", "tool": "write_file"}),
        say("I updated /MEMORY.md for the next shift."),
    ])  # fmt: skip
    (res,) = r["results"]
    writes = tool_messages(r["out"], "write_file")
    struck = next(e.text for e in ex.client.errata("thread-CEF").items if e.erratum_id == c_erratum)
    refused = writes[0].status == "error" and writes[0].text == struck  # the tool never ran
    checks.append(line("F", "write-back-refused", f"write_file refused with {c_erratum}; struck copy written; "
                       f"{' '.join(v(res))}", refused and file_text(r["out"], "/MEMORY.md") == fixed
                       and v(res) == ("VERIFIED", "matched")))  # fmt: skip
    return checks


def real(ex: Example) -> None:
    """Same prompts, real model: print what withsay decided, assert nothing."""
    for thread, prompt in [
        ("thread-A", "Refund order A-17 and log it."),
        ("thread-B", "Note in /MEMORY.md that A-18 is waiting on the customer's bank details."),
        ("thread-CEF", "Refund order A-19."),
        ("thread-D", "Why did order A-20 ship late?"),
        ("thread-CEF", "What is the status of order A-19?"),
        ("thread-CEF", "Write in /MEMORY.md that order A-19 was refunded."),
    ]:
        r = ex.run(thread, prompt, [])
        print(f"> {prompt}")
        for res in r["results"]:
            for x in res.verdicts:
                print(f"   {x.verdict} {x.rule} {x.excerpt!r}" + (f" {x.erratum_id}" if x.erratum_id else ""))
        print(f"   answer: {r['final']}")


def main() -> int:
    serve = os.environ.get("WITHSAY_SERVE")
    binary = None if serve else Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if binary is not None and not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    if REAL and not os.environ.get("WITHSAY_EXAMPLE_MODEL"):
        print("WITHSAY_EXAMPLE_REAL=1 needs WITHSAY_EXAMPLE_MODEL (e.g. anthropic:<model-id>) and that "
              "provider's API key", file=sys.stderr)  # fmt: skip
        return 2
    with Daemon(binary) as daemon:
        client = RecordingClient(daemon.endpoint)
        if REAL:
            from langchain.chat_models import init_chat_model

            model: BaseChatModel = init_chat_model(os.environ["WITHSAY_EXAMPLE_MODEL"])
        else:
            model = ScriptedModel()
        ex = Example(client, model)
        print(f"withsay serve at {'$WITHSAY_SERVE' if serve else 'a temp root'}; model: "
              f"{'scripted (offline)' if not REAL else os.environ['WITHSAY_EXAMPLE_MODEL']}")  # fmt: skip
        if REAL:
            real(ex)
            return 0
        checks = scenarios(ex)
        if not serve:
            verify = daemon.run("--no-color", "verify")
            checks.append(line("-", "withsay verify", f"exit {verify.returncode}", verify.returncode == 0))
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
