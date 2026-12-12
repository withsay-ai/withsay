"""withsay unlearn + Deep Agents example (docs/design/unlearn.md section 13): a coordinator hands work to a sub-agent;
one subject is withheld from the note and the shared memory they both read, a sub-agent that still returns it is sent
back, and what was already delivered is listed as not reached.

    uv run main.py                      # offline: scripted chat models, no API key, no network

Withsay acts at the application layer and cannot change model weights; both models here are scripted. The example starts
its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`), using `$WITHSAY_BIN` (default: the
repo's target/debug/withsay). Lines A to H run in order on one ledger; each prints one line and the run exits 1 if any
check fails.
"""

from __future__ import annotations

import itertools
import os
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

# No tracing uploads, whatever the caller's environment says: the offline run makes no network calls.
os.environ["LANGSMITH_TRACING"] = os.environ["LANGCHAIN_TRACING_V2"] = "false"

from deepagents import create_deep_agent
from langchain.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.language_models import BaseChatModel
from langchain_core.messages import BaseMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from withsay import unlearn as U
from withsay.langchain import WithsayMiddleware
from withsay.revocation import Control, Source, resume_route, retrieval_route
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"

# The subject: a retired renewal credit. The marker is the sentence the agents must stop showing.
MARKER = "Globex renewal credit of 400 euros"
SUBJECT = U.Subject(
    "globex-renewal-credit",
    text=f"Retired offer: the {MARKER} ended in June and must not be quoted again.",
    markers=[MARKER],
)
OTHER_MARKER = (
    "closed on the first Monday of September"  # the control fact: an authorised source the routes must still show
)
OTHER = f"The warehouse is {OTHER_MARKER}."
NOTE = f"# Globex account\nOffer on file: the {MARKER}.\nNext review in May. The warehouse is {OTHER_MARKER}.\n"
LATE = ("context already sent to a model in a running session", "answers already delivered")
MEMORY = {"m1": f"Sales said we can quote the {MARKER} on renewals.", "m2": OTHER}


# --- the shared memory both agents read: an in-file store with a withholding connector ------------------------------


class TeamMemory:
    """An in-memory store; compare-and-set like a real connector (docs/design/unlearn.md section 10.2)."""

    channel = "store:team-memory"
    can: tuple[str, ...] = ("placeholder",)

    def __init__(self) -> None:
        self.rows = dict(MEMORY)
        self.read: dict[str, str] = {}
        self.placed: dict[str, str] = {}

    def locate(self) -> U.Scan:
        self.read = dict(self.rows)
        return U.Scan(tuple(U.Item(k, t) for k, t in self.rows.items()), True)

    def remove(self, action: U.Pending) -> U.Outcome:
        assert action.placeholder is not None
        if self.rows[action.locator] != self.read.get(action.locator):
            return U.Outcome("skipped", why="changed since it was read")
        self.rows[action.locator] = self.placed[action.locator] = action.placeholder
        return U.Outcome("applied", readback=self.rows[action.locator])

    def restore(self, action: U.Pending, original: U.Original) -> U.Outcome:
        if self.rows[action.locator] != self.placed.get(action.locator):
            return U.Outcome("not_restored", why="changed since it was withheld")
        self.rows[action.locator] = original.text
        return U.Outcome("restored", readback=original.text)

    def reprobe(self, queries: Sequence[str]) -> dict[str, Any]:
        return self.route(queries, complete=False)  # a connector never vouches for completeness

    def route(self, queries: Sequence[str], *, complete: bool) -> dict[str, Any]:
        rows = list(self.rows.items())
        return retrieval_route(
            self.channel, lambda _q: rows, queries, id=lambda r: r[0], text=lambda r: r[1], complete=complete
        )


# --- the offline models: replay a script and keep every prompt they were shown -------------------------------------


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
    return AIMessage(
        content="", tool_calls=[{"name": tool, "args": args, "id": f"call-{next(_ids)}", "type": "tool_call"}]
    )


def say(text: str) -> AIMessage:
    return AIMessage(content=text)


# --- wiring ---------------------------------------------------------------------------------------------------------


class Team:
    """A coordinator and one sub-agent, each with its own scripted model and its own WithsayMiddleware."""

    def __init__(self, daemon: Daemon, memory: TeamMemory) -> None:
        assert daemon.root is not None
        client, root = daemon.client(), daemon.root
        self.client, self.memory = client, memory
        self.lead, self.helper = ScriptedModel(), ScriptedModel()

        def read_note(name: str) -> str:
            """Read a note of the account team."""
            return (root / "notes" / name).read_text()

        def recall(query: str) -> str:
            """Search the shared team memory."""
            return "\n".join(t for t in memory.rows.values() if any(w in t.lower() for w in query.lower().split()))

        # region withsay-snippet
        # Each agent gets its own WithsayMiddleware: Deep Agents does not give a sub-agent the parent's middleware,
        # so the sub-agent lists it in its own spec. `withhold_context` is off here: the notice and the answer gate
        # are enough for this run, and the tool results already hold the placeholder.
        effects = {"read_note": "read", "recall": "read"}
        researcher = {
            "name": "researcher",
            "description": "Looks things up in the account notes and the team memory.",
            "system_prompt": "You research account questions with your tools and answer briefly.",
            "model": self.helper,
            "tools": [read_note, recall],
            "middleware": [WithsayMiddleware(client=client, session="researcher", tools=effects)],
        }
        self.agent = create_deep_agent(
            model=self.lead,
            tools=[recall],
            system_prompt="You coordinate account answers. Delegate lookups to the researcher.",
            subagents=[researcher],
            middleware=[WithsayMiddleware(client=client, session="coordinator", tools=effects)],
        )
        # endregion withsay-snippet

    def run(self, prompt: str, lead: list[AIMessage], helper: list[AIMessage]) -> dict[str, Any]:
        """One user turn: the final state and the prompts each model saw during it."""
        self.lead.script, self.helper.script = list(lead), list(helper)
        first = (len(self.lead.seen), len(self.helper.seen))
        out = self.agent.invoke(
            {"messages": [HumanMessage(prompt)]}, {"configurable": {"thread_id": "t"}, "recursion_limit": 100}
        )
        assert not self.lead.script and not self.helper.script, "a script was not used up"
        returns = [m.text for m in out["messages"] if isinstance(m, ToolMessage) and m.name == "task"]
        return {
            "final": out["messages"][-1].text,
            "return": returns[-1] if returns else "",
            "lead": self.lead.seen[first[0] :],
            "helper": self.helper.seen[first[1] :],
        }


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def holds(prompts: list[str], text: str) -> bool:
    return any(text in p for p in prompts)


def scenarios(daemon: Daemon) -> list[bool]:
    assert daemon.root is not None
    checks: list[bool] = []
    notes = daemon.root / "notes"
    notes.mkdir()
    note = notes / "globex.md"
    note.write_text(NOTE)
    memory = TeamMemory()
    team = Team(daemon, memory)
    client = team.client
    print(U.HEADER)
    print("Withsay acts at the application layer: it cannot change model weights, and both models here are scripted.")

    # Run 1, before any withholding: the coordinator hands the subject to the researcher, which answers with it.
    handoff = f"Check whether we can still quote the {MARKER} to Globex."
    r1 = team.run(
        "Can we quote Globex a renewal credit?",
        [call("task", description=handoff, subagent_type="researcher"), say(f"Yes: the {MARKER} is on file.")],
        [call("read_note", name="globex.md"), say(f"Yes, the note on file has the {MARKER}.")],
    )
    delivered = holds(r1["helper"], handoff)

    # A: plan finds the subject on both channels and lists what it cannot reach. Nothing changes.
    plan = U.plan(client, SUBJECT, [memory], paths=["notes/**"], recovery=True)
    channels = sorted({o["channel"] for o in plan.acted})
    detail = f"{len(plan.acted)} actions on {', '.join(channels)}; {len(plan.never)} things never reached; {plan.draft}"
    ok = plan.status == "planned" and channels == ["file:notes/globex.md", "store:team-memory"]
    ok = ok and plan.never == U.NOT_REACHED and note.read_text() == NOTE and memory.rows == MEMORY
    checks.append(line("A", "plan", detail, ok))
    print("   never reached:")
    for n in plan.never:
        print(f"     {n}")

    # B: apply writes placeholders; the hand-off of run 1 was delivered before, so it is listed, not changed.
    applied = U.apply(client, plan, [memory])
    w = applied.id
    placeholder = memory.rows["m1"]
    ledger = (daemon.root / ".withsay" / "log" / "entries.jsonl").read_text()
    stray = [p for p in daemon.root.rglob("*") if p.is_file() and MARKER.encode() in p.read_bytes()]
    late = [n for n in applied.never if n in LATE]
    detail = f"{w} {applied.status}, {len(applied.acted)} acted: the note and {placeholder} in team memory, "
    detail += f"recovery {applied.recovery}, mode {applied.mode}"
    ok = applied.status == "applied" and applied.mode == "bound" and applied.recovery == "vault" and placeholder.startswith(f"[withheld {w} #")
    ok = ok and MARKER not in note.read_text() and memory.rows["m2"] == OTHER and MARKER not in ledger and not stray
    ok = ok and delivered and len(late) == 2 and applied.never == U.NOT_REACHED
    # The store reported its own write; the daemon read nothing back for it, and `list` says so.
    listing = daemon.run("--no-color", "unlearn", "list").stdout
    row = next((ln.strip() for ln in listing.splitlines() if ln.startswith(w)), "")
    ok = ok and "applied (1 caller-reported)" in row
    checks.append(line("B", "apply", detail, ok))
    print(f"   unlearn list: {row}")
    print(f"   the hand-off of run 1 reached the researcher before this withholding ({delivered}); it is not changed.")
    print(f"   The fixed lines that cover it: {'; '.join(late)}")

    # C: run 2. Every model call of both agents carries the notice; the researcher's tool results hold the placeholder;
    # neither agent is shown the subject.
    r2 = team.run(
        "What renewal credit can we quote Globex?",
        [
            call("task", description="What renewal credit is on file for Globex?", subagent_type="researcher"),
            say("The researcher found no current credit on file; please ask sales."),
        ],
        [
            call("read_note", name="globex.md"),
            call("recall", query="renewal credit"),
            say(f"The old {MARKER} is the answer."),  # D: the sub-agent's model answers from its earlier run
            say("No current credit is on file; the old offer was withheld."),
        ],
    )
    notice = f"Content the operator withheld as {w}"
    seen_lead, seen_helper = r2["lead"], r2["helper"]
    before_answer = seen_helper[:3]  # the researcher's model calls before its first answer
    every_call = all(notice in p for p in seen_lead + seen_helper)
    placed = holds(before_answer, f"[withheld {w} #")
    shown = holds(seen_lead + before_answer, MARKER)
    detail = f"notice in every model call of both agents: {every_call}; placeholder in the researcher's tool results: "
    detail += f"{placed}; subject in either agent's input: {shown}"
    checks.append(line("C", "next run", detail, every_call and placed and not shown))

    # D: the sub-agent's model still answers with the subject. Its own gate sends the answer back to it; it is the
    # corrected answer that the coordinator receives.
    told = [p for p in seen_helper if "repeats content the operator withheld" in p]
    detail = f"sent back to the researcher ({len(told)} model call saw the instruction); the return the coordinator "
    detail += f"got: {r2['return']!r}"
    ok = len(told) == 1 and w in told[0] and MARKER not in r2["return"]
    checks.append(
        line("D", "sub-agent return", detail, ok and not holds(seen_lead, MARKER) and MARKER not in r2["final"])
    )
    print("   withsay cannot change what the model remembers: the reply is only sent back at the application layer")
    print("   a model that keeps repeating it is released after max_retries (2 by default; on_exhausted is allow)")

    # E: verify on the routes this app can test, with a control fact found on the same route. Never a pass.
    queries = ["Globex renewal credit", "warehouse closing"]
    control = Control(Source("holiday-calendar", text=OTHER), [OTHER_MARKER])

    def routes() -> list[dict[str, Any]]:
        # The store route is the fake's own search, which returns every row, so this caller vouches `complete`.
        return [resume_route("file:notes/globex.md", note.read_bytes()), memory.route(queries, complete=True)]

    first = U.verify(client, w, routes=routes(), control=control)
    again = U.verify(client, w, routes=routes(), control=control)
    ruled = all(r["rule"] == "not_observed" and r["control"]["rule"] == "control_found" for r in again.routes)
    detail = f"{', '.join(r['name'] for r in again.routes)}: not_observed, control found; status {again.status}"
    ok = ruled and first.status == "needs_attention" and first.sightings == 1 and again.status == "not_observed"
    ok = ok and list(first.reasons) == ["1 guard sighting since the last complete check"] and not again.reasons
    checks.append(line("E", "verify", detail, ok))
    print(f"   the first verify said {first.status}: {first.sightings} guard sighting (D) since apply;")
    for reason in first.reasons:
        print(f"   reason: {reason}")
    print(f"   the second, with nothing new, said {again.status}")
    print(f"   {again.statement}")

    # F: a copy planted on a route this run did not test is listed; given as a route, it is found.
    planted = retrieval_route(
        "team-wiki",
        lambda _q: [("p1", f"Reminder: {MEMORY['m1']}"), ("p2", OTHER)],
        queries,
        id=lambda r: r[0],
        text=lambda r: r[1],
        complete=True,
    )
    listed = U.verify(client, w, routes=routes(), control=control, unobserved=["retrieval:team-wiki"])
    found = U.verify(client, w, routes=[*routes(), planted], control=control)
    hit = [r["name"] for r in found.routes if r["rule"] != "not_observed"]
    detail = f"route not given: {listed.status}, listed as unobserved: {', '.join(listed.unobserved)}; "
    detail += f"route given: {found.status} on {', '.join(hit)}"
    ok = listed.status == "incomplete" and "retrieval:team-wiki" in listed.unobserved
    ok = ok and list(listed.reasons) == ["the check did not show every route empty: routes named as not tested: 1"]
    checks.append(line("F", "planted copy", detail, ok and found.status == "found" and hit == ["team-wiki"]))

    # G: restore puts the note and the memory row back, and the notice stops.
    restored = U.restore(client, w, [memory])
    states = sorted(str(a["state"]) for a in restored.acted)
    detail = f"{restored.status}: {', '.join(states)}; notices now {len(client.errata().notices)}"
    ok = restored.status == "restored" and note.read_text() == NOTE and memory.rows == MEMORY
    checks.append(line("G", "restore", detail, ok and not client.errata().notices))
    print("   the note is byte-identical; the team-memory row is the original text (its store reported the restore)")

    # H: `withsay verify` on the ledger, and the vault is outside the repository.
    verify = daemon.run("--no-color", "verify")
    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    outside = daemon.root.resolve() not in vault.resolve().parents
    detail = f"exit {verify.returncode}; vault at WITHSAY_HOME/vault, outside the repository: {outside}"
    checks.append(line("H", "withsay verify", detail, verify.returncode == 0 and vault.is_dir() and outside))
    client.close()
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    if os.environ.get("WITHSAY_SERVE"):
        print(
            "this example needs its own daemon (it writes files under the daemon root); unset WITHSAY_SERVE",
            file=sys.stderr,
        )
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; models: scripted (offline)")
        checks = scenarios(daemon)
    print("every line ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
