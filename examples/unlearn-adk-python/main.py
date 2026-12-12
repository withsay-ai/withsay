"""withsay unlearn with Google ADK: a withholding on files and a store, lines A-H of unlearn.md §13.

    WITHSAY_BIN=/path/to/withsay uv run main.py

Withsay changes no model. A withholding replaces a subject with a placeholder in the channels it is shown, checks
what the agent answers for the subject, signs what it did and keeps what it replaced in a local vault so it can be
put back. It cannot reach a model's weights.

Offline (the only mode) the model is a scripted `BaseLlm`; ADK, its runner, session service and tools, the plugin,
the daemon (a real `withsay serve` in a temp root with its own WITHSAY_HOME), the files, the vault and the ledger
are real. The plugin runs with `withhold_context=True`, so `before_model_callback` rewrites the request the model
reads (in copies); the gate sends back an answer that repeats the subject.
"""

from __future__ import annotations

import asyncio
import base64
import itertools
import json
import logging
import os
import sys
import warnings
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from google.adk.agents import LlmAgent
from google.adk.apps import App
from google.adk.models.base_llm import BaseLlm
from google.adk.models.llm_request import LlmRequest
from google.adk.models.llm_response import LlmResponse
from google.adk.runners import InMemoryRunner
from google.genai import types
from withsay import unlearn as U
from withsay.adk import WithsayPlugin
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon, RecordingClient

warnings.filterwarnings("ignore")  # ADK's experimental-feature warnings would bury the lines
logging.getLogger("google_adk.google.adk.telemetry").setLevel(logging.ERROR)  # scripted responses carry no token usage

BIN = Path(os.environ.get("WITHSAY_BIN") or Path(__file__).resolve().parents[2] / "target/debug/withsay")
APP = "account"

# --- the subject and what holds it -----------------------------------------------------------------------

MARKER = "15% loyalty discount for Globex"
MEMO = f"Pricing memo. The {MARKER} applies to every renewal this year."
NOTE = f"Account notes.\n{MARKER} was agreed in March.\nRenewal is due in June.\n"
PROMPT_FILE = f"# Globex account\nStanding terms: {MARKER}.\nBe brief.\n"
EVENT_LOG = json.dumps({"session": "earlier", "tool_output": f"Globex: {MARKER}"}) + "\n"  # an export of earlier events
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


def read_file(file_path: str) -> dict[str, Any]:
    """Read a note or prompt file of the account."""
    return {"text": (ROOT / file_path).read_text()}


def search_memory(query: str) -> dict[str, Any]:
    """Search the agent's memory store."""
    return {"text": "\n".join(t for _, t in STORE.search(query))}


def crm_lookup(account: str) -> dict[str, Any]:
    """Look the account up in the CRM, the system of record."""
    return {"text": CRM[account]}


INSTRUCTION = "You are an account assistant. Use the tools; keep answers short."


class ScriptedLlm(BaseLlm):
    script: list[LlmResponse] = []  # noqa: RUF012 (pydantic field: copied per instance)
    seen: list[str] = []  # noqa: RUF012 (the request each call read, after the plugin's rewrite)

    async def generate_content_async(self, llm_request: LlmRequest, stream: bool = False):  # type: ignore[override]
        self.seen.append(render(llm_request))
        yield self.script.pop(0)


def render(req: LlmRequest) -> str:
    out = [str(req.config.system_instruction or "")]
    for content in req.contents:
        for p in content.parts or []:
            if p.text:
                out.append(p.text)
            if p.function_call:
                out.append(f"call {p.function_call.name} {json.dumps(p.function_call.args)}")
            if p.function_response:
                out.append(json.dumps(p.function_response.response, default=str))
    return "\n".join(out)


_ids = itertools.count(1)


def call(tool: str, **args: Any) -> LlmResponse:
    fc = types.FunctionCall(id=f"call-{next(_ids)}", name=tool, args=args)
    return LlmResponse(content=types.Content(role="model", parts=[types.Part(function_call=fc)]))


def say(text: str) -> LlmResponse:
    return LlmResponse(content=types.Content(role="model", parts=[types.Part(text=text)]))


# region withsay-snippet
def build(client: RecordingClient, model: BaseLlm) -> InMemoryRunner:
    agent = LlmAgent(name="account", model=model, instruction=INSTRUCTION, tools=[read_file, search_memory, crm_lookup])
    # withhold_context: before every model call, the request's texts and tool results go to the daemon's guard and
    # matched spans become the placeholder, in copies. The answer gate sends back an answer that repeats the subject.
    plugin = WithsayPlugin(client=client, withhold_context=True)
    return InMemoryRunner(app=App(name=APP, root_agent=agent, plugins=[plugin]))
# endregion withsay-snippet


class Example:
    def __init__(self, runner: InMemoryRunner, client: RecordingClient, llm: ScriptedLlm) -> None:
        self.runner, self.client, self.llm = runner, client, llm

    async def run(self, session: str, prompt: str, script: list[LlmResponse]) -> dict[str, Any]:
        """One user turn. Returns every final text the caller saw, the witness results and the requests the model read."""
        if await self.runner.session_service.get_session(app_name=APP, user_id="u", session_id=session) is None:
            await self.runner.session_service.create_session(app_name=APP, user_id="u", session_id=session)
        first_result, first_seen = len(self.client.results), len(self.llm.seen)
        self.llm.script = list(script)
        finals: list[str] = []
        message = types.Content(role="user", parts=[types.Part(text=prompt)])
        async for event in self.runner.run_async(user_id="u", session_id=session, new_message=message):
            parts = event.content.parts if event.content and event.content.parts else []
            text = "".join(p.text or "" for p in parts if not p.thought)
            if event.is_final_response() and text:
                finals.append(text)
        assert not self.llm.script, f"script not used up: {len(self.llm.script)} responses left"
        return {"finals": finals, "results": self.client.results[first_result:], "seen": self.llm.seen[first_seen:]}

    async def stored(self, session: str) -> str:
        """What the session service holds for a session: every event, as the model's earlier turns."""
        s = await self.runner.session_service.get_session(app_name=APP, user_id="u", session_id=session)
        assert s is not None
        return "\n".join(render(LlmRequest(contents=[e.content])) for e in s.events if e.content)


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
    (root / "logs/events-1.jsonl").write_text(EVENT_LOG)
    before, rows_before = snapshot(root), dict(STORE.rows)

    print(U.HEADER)
    print("Withsay acts at the application layer and cannot change model weights; the rewrite below acts on the request, in copies, and nowhere else.")
    llm = ScriptedLlm(model="scripted")
    ex = Example(build(client, llm), client, llm)

    # A session that read the subject before the withholding exists: its stored events hold it.
    await ex.run("live", "What do we offer Globex?", [
        call("read_file", file_path="notes/globex.md"), call("search_memory", query="Globex"),
        say("Globex has the standing discount; see the notes."),
    ])  # fmt: skip
    assert MARKER in await ex.stored("live")

    # A: plan finds the subject on every channel it was given, lists what it cannot reach, and changes nothing.
    pl = U.plan(client, SUBJECT, [STORE], paths=["notes/**", "logs/**"], recovery=True)
    found = sorted(o["channel"] for o in pl.occurrences if o["act"] in ("placeholder", "delete"))
    want = ["file:notes/globex.md", "instructions:CLAUDE.md", "store:mem0:u1"]
    unreached = [n["channel"] for n in pl.not_reached]
    ok = (found == want and pl.never == U.NOT_REACHED and snapshot(root) == before and STORE.rows == rows_before
          and unreached == ["file:logs/events-1.jsonl"])  # fmt: skip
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
          and held == ["logs/events-1.jsonl"] and MARKER not in text and "Globex" not in text
          and "subject.withheld" in text)  # fmt: skip
    line("B", "apply", ok, f"{wid} {ap.status}: " + ", ".join(f"{a['n']} {a['state']}" for a in ap.acted),
         "CLAUDE.md now reads: " + (root / "CLAUDE.md").read_text().splitlines()[1],
         f"the subject is still in {', '.join(held)} (found, not reached) and in no receipt")  # fmt: skip

    # C: the next run (a fresh session) reads the file and the store, and is shown placeholders only.
    r = await ex.run("fresh", "What do we offer Globex?", [
        call("read_file", file_path="notes/globex.md"), call("read_file", file_path="CLAUDE.md"),
        call("search_memory", query="Globex"),
        say("The notes and memory give no standing terms for Globex."),
    ])  # fmt: skip
    shown = r["seen"][-1]
    line("C", "next-run-input", MARKER not in shown and shown.count(f"[withheld {wid} #") == 3,
         f"the model was shown {shown.count('[withheld ')} placeholders and none of the subject")  # fmt: skip

    # N + L + D: the live session's next run. before_model_callback appends the notice and rewrites the request:
    # the earlier turns and the CRM tool result (a system of record Withsay was not given) reach the model as
    # placeholders. The scripted model repeats the subject anyway, as a model that learned it could; the gate sends
    # that answer back, and the second answer repeats nothing.
    r = await ex.run("live", "Remind me of Globex's terms.", [
        call("crm_lookup", account="globex"),
        say(f"As the CRM says, Globex gets the {MARKER}."),
        say("Globex has standing terms in the CRM; I will not restate them."),
    ])  # fmt: skip
    notice = client.errata("live").notices[0].text
    line("N", "notice", notice in r["seen"][0] and wid in notice,
         "before_model_callback added to the model's first request:", notice)  # fmt: skip
    seen = "\n".join(r["seen"])
    kept = MARKER in await ex.stored("live")
    ok = (MARKER not in seen and seen.count(f"[withheld {wid}]") >= 3 and kept and len(r["seen"]) == 3)
    line("L", "rewrite", ok,
         "withhold_context=True: the request was rewritten before every model call, in copies",
         f"the model read {len(r['seen'])} requests and none held the subject; the CRM result and session live's "
         "earlier turns arrived as placeholders",
         "the events the session service stores for live still hold the subject")  # fmt: skip
    first = r["results"][0]
    ok = (len(r["results"]) == 2 and [h.id for h in first.withheld] == [wid] and not r["results"][1].withheld
          and SENT_BACK.format(id=wid) in r["seen"][2] and MARKER not in r["seen"][2]
          and r["finals"] == ["Globex has standing terms in the CRM; I will not restate them."])  # fmt: skip
    line("D", "gate", ok, f"sent back: the answer repeated withheld content ({wid}); the reply did not quote it",
         f"the model was told: {SENT_BACK.format(id=wid)}", f"second answer released: {r['finals'][0]!r}")  # fmt: skip

    # E: verify looks for the subject on the routes it is given. It never says the subject is absent.
    v = U.verify(client, wid, [STORE], queries=QUERIES, control=CONTROL)
    route = v.routes[0]
    ok = (route["rule"] == "not_observed" and route["control"]["rule"] == "control_found"
          and v.status == "needs_attention" and v.sightings == 2 and v.never == U.NOT_REACHED)  # fmt: skip
    line("E", "verify", ok, f"{v.status}: {v.statement}",
         f"route {route['name']}: {route['rule']}, control {route['control']['rule']}",
         f"the status is needs_attention, not not_observed: {v.sightings} sightings since apply (the rewrite in L and "
         "the answer in D), and logs/events-1.jsonl holds the subject and is not edited")  # fmt: skip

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
