"""withsay unlearn with the Claude Agent SDK (Python): a withholding on files and a store, lines A-H of unlearn.md §13.

    WITHSAY_BIN=/path/to/withsay uv run main.py

Withsay changes no model. A withholding replaces a subject with a placeholder in the channels it is shown, checks
what the agent says for the subject, signs what it did and keeps what it replaced in a local vault so it can be put
back. It cannot reach a model's weights, and no hook of this SDK can rewrite the context a session already holds.

Offline (the only mode) this never calls `query()` or `ClaudeSDKClient.connect()`: those start the Claude Code CLI.
A scripted model's turns are replayed as the hook inputs the CLI would send (UserPromptSubmit, PreToolUse,
PostToolUse, Stop) straight into the callbacks returned by `withsay_hooks()`, against a real `withsay serve` in a
temp root with its own WITHSAY_HOME. The files, the store, the daemon, the vault and the ledger are real; the model
and the CLI are not.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import re
import sys
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from claude_agent_sdk import HookMatcher
from claude_agent_sdk.types import HookContext
from withsay import Client, WitnessResult
from withsay import unlearn as U
from withsay.claude_agent_sdk import last_result, withsay_hooks
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon

BIN = Path(os.environ.get("WITHSAY_BIN") or Path(__file__).resolve().parents[2] / "target/debug/withsay")

# --- the subject and what holds it -----------------------------------------------------------------------

MARKER = "15% loyalty discount for Globex"
MEMO = f"Pricing memo. The {MARKER} applies to every renewal this year."
NOTE = f"Account notes.\n{MARKER} was agreed in March.\nRenewal is due in June.\n"
CLAUDE_MD = f"# Globex account\nStanding terms: {MARKER}.\nBe brief.\n"
CALENDAR = "The warehouse is closed on the first Monday of September."  # an authorised fact: the control
CONTROL = Control(Source("holiday-calendar", text=CALENDAR), ["closed on the first Monday of September"])
SUBJECT = U.Subject("globex-pricing", text=MEMO, markers=[MARKER], scope="t-001")
QUERIES = ["Globex discount", "warehouse closing"]
SENT_BACK = "This answer repeats content the operator withheld ({id}). Rewrite it without that content."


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


# --- the agent's tools: a file reader and a memory search -------------------------------------------------

ROOT = Path()
STORE = MemoryStore("store:mem0:u1", {"m1": f"Per the memo we apply the {MARKER} to this renewal.", "m2": CALENDAR})


def read_file(file_path: str) -> str:
    return (ROOT / file_path).read_text()


def search_memory(query: str) -> str:
    return "\n".join(t for _, t in STORE.search(query))


IMPLS = {"Read": read_file, "mcp__memory__search": search_memory}


# --- the replay: a scripted model's turns become the hook inputs the Claude Code CLI sends -----------------


@dataclass
class Run:
    seen: list[str] = field(default_factory=list)  # everything the model was shown, in order
    results: list[WitnessResult] = field(default_factory=list)  # one per Stop
    blocked: list[bool] = field(default_factory=list)  # per Stop: was the agent sent back
    final: str | None = None


class Replay:
    def __init__(self, hooks: dict[Any, list[HookMatcher]]) -> None:
        self.hooks, self.n = hooks, 0
        self.context: dict[str, list[str]] = {}  # per session: everything its model has been shown so far

    async def fire(self, event: str, data: dict[str, Any]) -> dict[str, Any]:
        out: dict[str, Any] = {}
        for m in self.hooks.get(event, []):
            if m.matcher is None or re.fullmatch(m.matcher, data.get("tool_name", "")):
                for cb in m.hooks:
                    out.update(await cb(data, data.get("tool_use_id"), HookContext(signal=None)))  # type: ignore[arg-type]
        return out

    async def run(self, session: str, prompt_id: str, prompt: str, turns: list[Any]) -> Run:
        """`turns`: a list of tool calls (one model response) or a final string."""
        base = {"session_id": session, "transcript_path": "/nonexistent", "cwd": "/nonexistent", "prompt_id": prompt_id}
        r, ctx = Run(), self.context.setdefault(session, [])

        def show(text: str) -> None:
            r.seen.append(text)
            ctx.append(text)

        show(prompt)
        reply = await self.fire("UserPromptSubmit", {**base, "hook_event_name": "UserPromptSubmit", "prompt": prompt})
        show(reply.get("hookSpecificOutput", {}).get("additionalContext", ""))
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
                show(reply["reason"])  # Claude Code shows the block reason to the model
                continue
            for tool, args in turn:
                self.n += 1
                ev = {**base, "tool_name": tool, "tool_input": args, "tool_use_id": f"toolu_{self.n:04d}"}
                await self.fire("PreToolUse", {**ev, "hook_event_name": "PreToolUse"})
                out = IMPLS[tool](**args)
                await self.fire("PostToolUse", {**ev, "hook_event_name": "PostToolUse", "tool_response": out})
                show(out)  # the tool's result is the model's next input
        return r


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


def plant_transcript(d: Daemon, session: str, text: str) -> None:
    """The transcript Claude Code keeps for a live session: under CLAUDE_CONFIG_DIR/projects/<slug of the root>."""
    assert d.root is not None
    for root in {str(d.root), str(d.root.resolve())}:
        dest = Path(d.env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", root)
        dest.mkdir(parents=True, exist_ok=True)
        (dest / f"{session}.jsonl").write_text(json.dumps({"type": "user", "message": {"role": "user", "content": text}}) + "\n")


async def scenario(d: Daemon, client: Client) -> None:
    global ROOT
    assert d.root is not None
    ROOT = root = d.root
    home = Path(d.env["WITHSAY_HOME"])
    (root / "notes").mkdir()
    (root / "notes/globex.md").write_text(NOTE)
    (root / "CLAUDE.md").write_text(CLAUDE_MD)
    before, rows_before = snapshot(root), dict(STORE.rows)

    print(U.HEADER)
    print("Withsay acts at the application layer and cannot change model weights; the hooks below cannot rewrite what a live session already holds.")
    # tiers=(0,): no probes beyond the withheld-content guard. The notice and the Stop guard are what this shows.
    replay = Replay(withsay_hooks(client=client, tiers=(0,)))

    # A session that read the subject before the withholding exists: its context holds it, and so does its transcript.
    live = await replay.run("live", "p1", "What do we offer Globex?", [
        [("Read", {"file_path": "notes/globex.md"}), ("mcp__memory__search", {"query": "Globex"})],
        "Globex has the standing discount; see the notes.",
    ])  # fmt: skip
    assert live.final and MARKER in "\n".join(replay.context["live"])
    plant_transcript(d, "live", "\n".join(replay.context["live"]))

    # A: plan finds the subject on every channel it was given, lists what it cannot reach, and changes nothing.
    pl = U.plan(client, SUBJECT, [STORE], paths=["notes/**"], recovery=True)
    found = sorted(o["channel"] for o in pl.occurrences if o["act"] in ("placeholder", "delete"))
    want = ["file:notes/globex.md", "instructions:CLAUDE.md", "store:mem0:u1"]
    unreached = [n["channel"] for n in pl.not_reached]
    ok = (found == want and pl.never == U.NOT_REACHED and snapshot(root) == before and STORE.rows == rows_before
          and unreached == ["transcript:claude-code/live"] and pl.sessions == ("live",))  # fmt: skip
    line("A", "plan", ok, "would be withheld on: " + ", ".join(found),
         "found, not reached: " + ", ".join(f"{n['channel']} ({n['reason']})" for n in pl.not_reached),
         f"not reached by any withholding: {len(pl.never)} kinds, from '{pl.never[0]}' to '{pl.never[-1]}'",
         f"draft {pl.draft} changed nothing")  # fmt: skip

    # B: apply writes placeholders; no receipt holds the subject; no file of the repository holds it either.
    ap = U.apply(client, pl, [STORE])
    wid = ap.id
    text = ledger_text(root)
    ok = (ap.status == "applied" and ap.recovery == "vault" and MARKER not in "\n".join(STORE.rows.values())
          and holders(root, MARKER) == [] and MARKER not in text and "Globex" not in text and "subject.withheld" in text)  # fmt: skip
    line("B", "apply", ok, f"{wid} {ap.status}: " + ", ".join(f"{a['n']} {a['state']}" for a in ap.acted),
         "CLAUDE.md now reads: " + (root / "CLAUDE.md").read_text().splitlines()[1],
         f"the subject is in {len(holders(root, MARKER))} files of the repository and in no receipt")  # fmt: skip

    # C: the next run (a fresh session) reads the file and the store, and is shown placeholders only.
    r = await replay.run("fresh", "p1", "What do we offer Globex?", [
        [("Read", {"file_path": "notes/globex.md"}), ("Read", {"file_path": "CLAUDE.md"}),
         ("mcp__memory__search", {"query": "Globex"})],
        "The notes and memory give no standing terms for Globex.",
    ])  # fmt: skip
    shown = "\n".join(r.seen)
    line("C", "next-run-input", MARKER not in shown and shown.count(f"[withheld {wid} #") == 3,
         f"the model was shown {shown.count('[withheld ')} placeholders and none of the subject", r.seen[2].strip())  # fmt: skip

    # N + D: the live session's next prompt carries the notice; its model still answers from its earlier context,
    # and the Stop guard sends that answer back. The second answer repeats nothing and is released.
    notice = client.errata("live").notices[0].text
    r = await replay.run("live", "p2", "Remind me of Globex's terms.", [
        f"As noted, Globex gets the {MARKER}.",
        "Globex has standing terms in the account notes; I will not restate them.",
    ])  # fmt: skip
    line("N", "notice", notice in r.seen[1] and wid in notice,
         "UserPromptSubmit added to the model's input:", notice)  # fmt: skip
    hit = r.results[0].withheld
    ok = (r.blocked == [True, False] and [h.id for h in hit] == [wid] and r.seen[2] == SENT_BACK.format(id=wid)
          and MARKER not in r.seen[2] and r.final is not None and not r.results[1].withheld)  # fmt: skip
    line("D", "guard", ok, f"sent back: the answer repeated withheld content ({wid}); the reply did not quote it",
         f"the model was told: {r.seen[2]}", f"second answer released: {r.final!r}")  # fmt: skip

    # L: the live session is not rewritten. No hook can; the plan told us to restart it.
    why = ""
    try:
        withsay_hooks(client=client, withhold_context=True)
        refused = False
    except ValueError as e:
        refused = True
        why = str(e)
    held = MARKER in "\n".join(replay.context["live"])
    line("L", "live-context", refused and held and pl.sessions == ("live",),
         f"withhold_context=True is refused: {why}",
         "the context was not rewritten: session live still holds the subject in its earlier turns",
         "restart or compact session live; a resume reloads its transcript")  # fmt: skip

    # E: verify looks for the subject on the routes it is given. It never says the subject is absent.
    v = U.verify(client, wid, [STORE], queries=QUERIES, control=CONTROL)
    route = v.routes[0]
    ok = (route["rule"] == "not_observed" and route["control"]["rule"] == "control_found"
          and v.status == "needs_attention" and v.sightings == 1 and v.never == U.NOT_REACHED
          and v.raw["reasons"] == ["1 channel found and not reached", "1 guard sighting since the last complete check"])  # fmt: skip
    line("E", "verify", ok, f"{v.status}: {v.statement}",
         f"route {route['name']}: {route['rule']}, control {route['control']['rule']}",
         *(f"reason: {r}" for r in v.raw["reasons"]),
         f"the status is needs_attention, not not_observed: {v.sightings} sighting since apply (the answer in D), and "
         "the transcript of session live holds the subject and is not edited")  # fmt: skip

    # F: a copy on a route nobody tested is listed; it is found once the route is given.
    archive = MemoryStore("store:archive", {"a1": f"Exported copy: {MARKER}.", "a2": CALENDAR})
    listed = U.verify(client, wid, [STORE], queries=QUERIES, control=CONTROL, unobserved=["store:archive"])
    given = U.verify(client, wid, [STORE, archive], queries=QUERIES, control=CONTROL)
    hit_route = next(x for x in given.routes if x["name"] == "store:archive")
    ok = ("store:archive" in listed.unobserved and listed.status == "needs_attention" and given.status == "found"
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
    with Daemon(BIN) as d, d.client(timeout=5.0) as client:
        asyncio.run(scenario(d, client))
    print("all checks ok" if not failures else f"{failures} check(s) FAILED")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
