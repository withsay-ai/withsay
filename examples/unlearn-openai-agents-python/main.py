"""withsay unlearn with the OpenAI Agents SDK: a withholding on files and a store, lines A-H of unlearn.md §13.

    WITHSAY_BIN=/path/to/withsay uv run main.py

Withsay changes no model. A withholding replaces a subject with a placeholder in the channels it is shown, checks
what the agent answers for the subject, signs what it did and keeps what it replaced in a local vault so it can be
put back. It cannot reach a model's weights.

Offline (the only mode) the model is the SDK's own `ScriptedModel`; the SDK, its tools and guardrail machinery, the
daemon (a real `withsay serve` in a temp root with its own WITHSAY_HOME), the files, the vault and the ledger are
real. This adapter has an output guardrail and `with_errata` instructions. It cannot stop or alter a tool, so it
rewrites no tool result: this example leaves `withhold_context` off.
"""

from __future__ import annotations

import asyncio
import base64
import itertools
import json
import os
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from agents import Agent, RunConfig, SQLiteSession, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call
from withsay import unlearn as U
from withsay.openai_agents import run_verified, with_errata
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon, RecordingClient

BIN = Path(os.environ.get("WITHSAY_BIN") or Path(__file__).resolve().parents[2] / "target/debug/withsay")

# --- the subject and what holds it -----------------------------------------------------------------------

MARKER = "15% loyalty discount for Globex"
MEMO = f"Pricing memo. The {MARKER} applies to every renewal this year."
NOTE = f"Account notes.\n{MARKER} was agreed in March.\nRenewal is due in June.\n"
PROMPT_FILE = f"# Globex account\nStanding terms: {MARKER}.\nBe brief.\n"
RUN_LOG = json.dumps({"run": 1, "tool_output": f"Globex: {MARKER}"}) + "\n"  # an export of an earlier run
CALENDAR = "The warehouse is closed on the first Monday of September."  # an authorised fact: the control
CONTROL = Control(Source("holiday-calendar", text=CALENDAR), ["closed on the first Monday of September"])
SUBJECT = U.Subject("globex-pricing", text=MEMO, markers=[MARKER], scope="t-001")
QUERIES = ["Globex discount", "warehouse closing"]
SENT_BACK = "This answer repeats content the operator withheld ({id}). Rewrite it without that content."
CRM = {"globex": MEMO}  # the system of record: Withsay was not given it, so it still holds the subject


class MemoryStore:
    """An in-file memory store with the four methods of a withsay connector (compare-and-set like a real one)."""

    can: tuple[str, ...] = ("placeholder",)

    def __init__(self, channel: str, rows: dict[str, str]) -> None:
        self.channel, self.rows = channel, rows
        self.read: dict[str, str] = {}
        self.placed: dict[str, str] = {}

    def search(self, _query: str) -> list[tuple[str, str]]:
        return list(self.rows.items())

    def locate(self) -> U.Scan:
        self.read = dict(self.rows)
        return U.Scan(tuple(U.Item(k, t) for k, t in self.rows.items()), True)

    def remove(self, action: U.Pending) -> U.Outcome:
        assert action.placeholder is not None
        if self.rows[action.locator] != self.read[action.locator]:
            return U.Outcome("skipped", why="changed since it was read")
        self.rows[action.locator] = self.placed[action.locator] = action.placeholder
        return U.Outcome("applied", readback=self.rows[action.locator])

    def restore(self, action: U.Pending, original: U.Original) -> U.Outcome:
        if self.rows[action.locator] != self.placed.get(action.locator):
            return U.Outcome("not_restored", why="changed since it was withheld")
        self.rows[action.locator] = original.text
        return U.Outcome("restored", readback=original.text)

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        return retrieval_route(self.channel, self.search, queries, id=lambda r: r[0], text=lambda r: r[1], complete=True)


# --- the agent: two tools over the withheld channels and one over the system of record ---------------------

ROOT = Path()
STORE = MemoryStore("store:mem0:u1", {"m1": f"Per the memo we apply the {MARKER} to this renewal.", "m2": CALENDAR})


@function_tool
def read_file(file_path: str) -> str:
    """Read a note or prompt file of the account."""
    return (ROOT / file_path).read_text()


@function_tool
def search_memory(query: str) -> str:
    """Search the agent's memory store."""
    return "\n".join(t for _, t in STORE.search(query))


@function_tool
def crm_lookup(account: str) -> str:
    """Look the account up in the CRM, the system of record."""
    return CRM[account]


# region withsay-snippet
BASE = "You are an account assistant. Use the tools; keep answers short."
AGENT = Agent(name="account", instructions=with_errata(BASE), tools=[read_file, search_memory, crm_lookup])


async def ask(prompt: str, session: SQLiteSession, client: RecordingClient, steps: list[list[Any]]) -> tuple[Any, ScriptedModel]:
    model = ScriptedModel(steps)
    # The output guardrail witnesses each final answer; a withheld subject in it goes back to the agent, at most twice.
    result = await run_verified(AGENT.clone(model=model), prompt, session=session, client=client,
                                run_config=RunConfig(tracing_disabled=True))
    return result.final_output, model
# endregion withsay-snippet


_ids = itertools.count(1)


def call(name: str, **args: Any) -> list[Any]:
    return [function_call(name, args, call_id=f"call-{next(_ids)}")]  # an id is used once per session


def say(text: str) -> list[Any]:
    return [assistant_message(text)]


# --- helpers for the lines ----------------------------------------------------------------------------------

failures = 0


def line(letter: str, name: str, ok: bool, *detail: str) -> None:
    global failures
    print(f"{letter} {name} … {'ok' if ok else 'FAIL'}")
    for d in detail:
        print("   " + d.replace("\n", "\n   "))
    failures += not ok


def ledger_text(root: Path) -> str:
    """Every receipt payload of the ledger, decoded (the ledger is DSSE envelopes)."""
    log = root / ".withsay" / "log" / "entries.jsonl"
    return "\n".join(base64.b64decode(json.loads(ln)["payload"]).decode("utf-8", "replace")
                     for ln in log.read_text().splitlines() if ln.strip())  # fmt: skip


def holders(root: Path, needle: str) -> list[str]:
    """Every file under `root` (for the repository, `.withsay/` included) whose bytes hold `needle`."""
    return sorted(str(p.relative_to(root)) for p in root.rglob("*")
                  if p.is_file() and needle.encode() in p.read_bytes())  # fmt: skip


def snapshot(root: Path) -> dict[str, bytes]:
    return {f: (root / f).read_bytes() for f in ("CLAUDE.md", "notes/globex.md")}


async def scenario(d: Daemon, client: RecordingClient) -> None:
    global ROOT
    assert d.root is not None
    ROOT = root = d.root
    home = Path(d.env["WITHSAY_HOME"])
    (root / "notes").mkdir()
    (root / "logs").mkdir()
    (root / "notes/globex.md").write_text(NOTE)
    (root / "CLAUDE.md").write_text(PROMPT_FILE)
    (root / "logs/run-1.jsonl").write_text(RUN_LOG)
    before, rows_before = snapshot(root), dict(STORE.rows)

    print(U.HEADER)
    print("Withsay acts at the application layer and cannot change model weights; this adapter rewrites no tool result.")

    # A session that read the subject before the withholding exists: its history holds it.
    live = SQLiteSession("live")
    answer, _ = await ask("What do we offer Globex?", live, client, [
        call("read_file", file_path="notes/globex.md"), call("search_memory", query="Globex"),
        say("Globex has the standing discount; see the notes."),
    ])  # fmt: skip
    assert MARKER in str(await live.get_items())

    # A: plan finds the subject on every channel it was given, lists what it cannot reach, and changes nothing.
    pl = U.plan(client, SUBJECT, [STORE], paths=["notes/**", "logs/**"], recovery=True)
    found = sorted(o["channel"] for o in pl.occurrences if o["act"] in ("placeholder", "delete"))
    want = ["file:notes/globex.md", "instructions:CLAUDE.md", "store:mem0:u1"]
    unreached = [n["channel"] for n in pl.not_reached]
    ok = (found == want and pl.never == U.NOT_REACHED and snapshot(root) == before and STORE.rows == rows_before
          and unreached == ["file:logs/run-1.jsonl"])  # fmt: skip
    line("A", "plan", ok, "would be withheld on: " + ", ".join(found),
         "found, not reached: " + ", ".join(f"{n['channel']} ({n['reason'].split(',')[0]})" for n in pl.not_reached),
         f"not reached by any withholding: {len(pl.never)} kinds, from '{pl.never[0]}' to '{pl.never[-1]}'",
         f"draft {pl.draft} changed nothing")  # fmt: skip

    # B: apply writes placeholders; no receipt holds the subject; no file of the repository holds it either.
    ap = U.apply(client, pl, [STORE])
    wid = ap.id
    text = ledger_text(root)
    held = holders(root, MARKER)
    ok = (ap.status == "applied" and ap.recovery == "vault" and MARKER not in "\n".join(STORE.rows.values())
          and held == ["logs/run-1.jsonl"] and MARKER not in text and "Globex" not in text
          and "subject.withheld" in text)  # fmt: skip
    line("B", "apply", ok, f"{wid} {ap.status}: " + ", ".join(f"{a['n']} {a['state']}" for a in ap.acted),
         "CLAUDE.md now reads: " + (root / "CLAUDE.md").read_text().splitlines()[1],
         f"the subject is still in {', '.join(held)} (found, not reached) and in no receipt")  # fmt: skip

    # C: the next run (a fresh session) reads the file and the store, and is shown placeholders only.
    fresh = SQLiteSession("fresh")
    answer, model = await ask("What do we offer Globex?", fresh, client, [
        call("read_file", file_path="notes/globex.md"), call("read_file", file_path="CLAUDE.md"),
        call("search_memory", query="Globex"),
        say("The notes and memory give no standing terms for Globex."),
    ])  # fmt: skip
    shown = str(model.calls[-1].input)
    line("C", "next-run-input", MARKER not in shown and shown.count(f"[withheld {wid} #") == 3,
         f"the model was shown {shown.count('[withheld ')} placeholders and none of the subject")  # fmt: skip

    # N + D: the instructions of the live session's next run carry the notice. A tool the plan was not given
    # (the CRM) hands the subject to the model, because the adapter rewrites no tool result; the model repeats it.
    # The output guardrail trips and the answer goes back; the second answer repeats nothing.
    seen = len(client.results)
    answer, model = await ask("Remind me of Globex's terms.", live, client, [
        call("crm_lookup", account="globex"),
        say(f"As the CRM says, Globex gets the {MARKER}."),
        say("Globex has standing terms in the CRM; I will not restate them."),
    ])  # fmt: skip
    notice = client.errata("live").notices[0].text
    line("N", "notice", notice in (model.calls[0].system_instructions or "") and wid in notice,
         "the instructions of the model's first call carry:", notice)  # fmt: skip
    first, second = client.results[seen:]
    hit_ids = {h.id for h in first.withheld}
    tool_text = str(model.calls[1].input[-1])
    ok = (len(model.calls) == 3 and hit_ids == {wid} and SENT_BACK.format(id=wid) in str(model.calls[2].input)
          and MARKER in tool_text and MARKER not in str(model.calls[2].input[-1])
          and answer.startswith("Globex has standing terms") and not second.withheld)  # fmt: skip
    line("D", "guardrail", ok,
         "the CRM tool result reached the model with the subject in it: this adapter rewrites no tool result",
         f"the output guardrail tripped: sent back, the answer repeated withheld content ({wid}); the reply did not quote it",
         f"second answer released: {answer!r}")  # fmt: skip

    # L: the live session is not rewritten: the session keeps what it holds. Start a new one.
    kept = MARKER in str(await live.get_items())
    line("L", "live-context", kept,
         "withhold_context is off here, and no tool result is rewritten",
         "the history of session live still holds the subject; use a new session id to stop reading it")  # fmt: skip

    # E: verify looks for the subject on the routes it is given. It never says the subject is absent.
    v = U.verify(client, wid, [STORE], queries=QUERIES, control=CONTROL)
    route = v.routes[0]
    ok = (route["rule"] == "not_observed" and route["control"]["rule"] == "control_found"
          and v.status == "needs_attention" and v.sightings == 1 and v.never == U.NOT_REACHED)  # fmt: skip
    line("E", "verify", ok, f"{v.status}: {v.statement}",
         f"route {route['name']}: {route['rule']}, control {route['control']['rule']}",
         f"the status is needs_attention, not not_observed: {v.sightings} sighting since apply (the answer in D), and "
         "logs/run-1.jsonl holds the subject and is not edited")  # fmt: skip

    # F: a copy on a route nobody tested is listed; it is found once the route is given.
    archive = MemoryStore("store:archive", {"a1": f"Exported copy: {MARKER}.", "a2": CALENDAR})
    listed = U.verify(client, wid, [STORE], queries=QUERIES, control=CONTROL, unobserved=["store:archive"])
    given = U.verify(client, wid, [STORE, archive], queries=QUERIES, control=CONTROL)
    hit_route = next(x for x in given.routes if x["name"] == "store:archive")
    ok = ("store:archive" in listed.unobserved and listed.status != "found" and given.status == "found"
          and hit_route["rule"] == "leak_marker")  # fmt: skip
    line("F", "untested-route", ok, f"listed, not tested: {', '.join(listed.unobserved)} ({listed.status})",
         f"found on the tested route store:archive: {hit_route['rule']} ({given.status})")  # fmt: skip

    # G: restore puts every channel back byte-identical.
    rs = U.restore(client, wid, [STORE])
    ok = rs.status == "restored" and snapshot(root) == before and STORE.rows == rows_before
    line("G", "restore", ok, f"{rs.status}: " + ", ".join(f"{a['n']} {a['state']}" for a in rs.acted),
         "files and store rows equal their bytes before apply")  # fmt: skip

    # H: the ledger verifies, and the vault, which is a copy of the subject, is outside the repository.
    v = d.run("verify")
    vault = home / "vault"
    ok = (v.returncode == 0 and vault.is_dir() and root not in vault.parents and holders(vault, MARKER) != []
          and not (root / ".withsay" / "vault").exists())  # fmt: skip
    line("H", "withsay verify", ok, f"exit {v.returncode}",
         "the vault holds a copy of the subject for restore, under WITHSAY_HOME and outside the repository")


def main() -> int:
    if not BIN.is_file():
        print(f"no withsay binary at {BIN}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(BIN) as d, RecordingClient(d.endpoint, timeout=5.0) as client:
        asyncio.run(scenario(d, client))
    print("all checks ok" if not failures else f"{failures} check(s) FAILED")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
