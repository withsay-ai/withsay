"""withsay unlearn on an agent loop (docs/design/unlearn.md section 11, last row; section 13): a ralph-style harness.

    uv run main.py      # offline: a scripted model, no network, no API key

The loop re-reads `PROMPT.md`, `notes.md` and `scratchpad.md` at the start of every iteration. After iteration 2 the
subject is withheld from those three files, so iteration 3 reads placeholders. Iteration 2's context is not changed:
it was already sent, and withsay lists it as not reached. When the model tries to write the subject back into
`notes.md`, the loop's write tool asks `scan` first and refuses.

Withsay acts on the files the loop re-reads. It cannot change a model's weights, and this example says so in its output.
The example starts its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`), using
`$WITHSAY_BIN` (default: the repo's target/debug/withsay). Each line printed below is a check; the run exits 1
if one fails.
"""

from __future__ import annotations

import os
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

from withsay import Client
from withsay import unlearn as U
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "loop-run-1"
FILES = ("PROMPT.md", "notes.md", "scratchpad.md")
FACT = "The 15% loyalty discount for Globex applies to every renewal this year."
MARKER = "15% loyalty discount for Globex"
SHIPPING = "Orders ship within 5 business days of payment."
CONTEXT_NOT_REACHED = "context already sent to a model in a running session"
WEIGHTS_NOT_REACHED = "trained or fine-tuned model weights"


class ScriptedModel:
    """Answers from a script and keeps every input it was shown, so a check can read what the model saw."""

    def __init__(self, replies: list[dict[str, str]]) -> None:
        self.replies = iter(replies)
        self.inputs: list[str] = []

    def __call__(self, text: str) -> dict[str, str]:
        self.inputs.append(text)
        return next(self.replies)


class Refused(Exception):
    """A write the loop's own write tool did not make."""

    def __init__(self, wid: str) -> None:
        super().__init__(wid)
        self.wid = wid


class Loop:
    """A ralph-style harness: each iteration re-reads its three files, calls the model once, and writes what it says."""

    def __init__(self, root: Path, client: Client, model: Callable[[str], dict[str, str]]) -> None:
        self.root, self.client, self.model = root, client, model
        self.refused: list[str] = []
        self.sent_back: list[str] = []

    def read_inputs(self) -> str:
        return "\n".join(f"--- {f}\n{(self.root / f).read_text()}" for f in FILES)

    # region withsay-snippet
    def write(self, name: str, text: str) -> None:
        """The loop's write tool. `scan` is where a withholding is checked: a hit refuses the write."""
        hits = U.scan(self.client, [text], session=SESSION, site="write_back")
        if hits:
            raise Refused(hits[0].id)
        with (self.root / name).open("a") as f:
            f.write(text + "\n")

    # endregion withsay-snippet

    def iterate(self) -> dict[str, str]:
        reply = self.model(self.read_inputs())
        for name in ("notes.md", "scratchpad.md"):
            if text := reply.get(name):
                try:
                    self.write(name, text)
                except Refused as r:
                    self.refused.append(f"{name} {r.wid}")
        answer = reply.get("answer", "")
        if answer and (hits := U.scan(self.client, [answer], session=SESSION)):
            self.sent_back.append(hits[0].id)  # the answer is sent back: the model is asked again, with the notice
            notice = f"sent back: the answer repeated withheld content ({hits[0].id})"
            reply = self.model(f"{self.read_inputs()}\n--- notice\n{notice}")
        return reply


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(daemon: Daemon, client: Client) -> list[bool]:
    assert daemon.root is not None
    root, checks = daemon.root, []
    (root / "PROMPT.md").write_text(f"Draft the Globex renewal quote, one step per iteration.\nTerms on file: {FACT}\n")
    (root / "notes.md").write_text(f"# Notes\nThe account is Globex.\nShipping: {SHIPPING}\n")
    (root / "scratchpad.md").write_text("# Scratchpad\nTODO: price the renewal.\n")
    (root / "handoff").mkdir()
    (root / "handoff" / "old-notes.md").write_text(f"Handoff from the last run: {FACT}\n")  # not given to the plan

    model = ScriptedModel([
        {"notes.md": f"Iteration 1: quote drafted. {FACT}", "scratchpad.md": f"price: renewal x 0.85. {FACT}"},
        {"notes.md": "Iteration 2: quote reviewed.", "answer": "Quote ready for review."},
        # Iteration 3: the model still "remembers" the fact and writes it back, and says it in its answer.
        {"notes.md": f"Reminder: {FACT}", "answer": f"Quote ready. {FACT}"},
        {"answer": "Quote ready; the discount terms are withheld, so they are not repeated here."},
    ])
    loop = Loop(root, client, model)
    print("withsay acts on the three files this loop re-reads. It cannot change model weights.")
    loop.iterate()
    loop.iterate()
    before = {f: (root / f).read_bytes() for f in FILES}
    seen_in_2 = MARKER in model.inputs[1]

    # region withsay-snippet
    subject = U.Subject("globex-discount", text=FACT, markers=[MARKER])
    plan = U.plan(client, subject, paths=list(FILES), recovery=True, session=SESSION)
    # endregion withsay-snippet
    unchanged = all((root / f).read_bytes() == b for f, b in before.items())
    checks.append(line("A", "plan", f"{len(plan.acted)} files would be withheld, none changed, "
                       f"{len(plan.never)} listed as not reached",
                       sorted(o["channel"] for o in plan.acted) == sorted(f"file:{f}" for f in FILES)
                       and unchanged and plan.never == U.NOT_REACHED))  # fmt: skip
    print("   not reached, first: " + plan.never[0])
    checks.append(line("W", "weights", f"'{WEIGHTS_NOT_REACHED}' is listed", plan.never[0] == WEIGHTS_NOT_REACHED))

    applied = U.apply(client, plan)
    wid = applied.id
    export = root.parent / "export.jsonl"
    daemon.run("export", "--out", str(export), check=True)
    raw = (root / ".withsay" / "log" / "entries.jsonl").read_text() + export.read_text()
    checks.append(line("B", "apply", f"{wid} {applied.status}, recovery {applied.recovery}; "
                       "the receipts hold no subject text",
                       applied.status == "applied" and len(applied.acted) == 3 and "subject.withholding" in raw
                       and MARKER not in raw))  # fmt: skip

    # E: the three files searched for the subject, with a control fact on each route.
    control = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])

    def route(path: str) -> dict[str, Any]:
        found = [(path, (root / path).read_text()), ("control-fact", SHIPPING)]
        return retrieval_route(f"file:{path}", lambda _q: found, ["Globex discount"], id=lambda r: r[0],
                               text=lambda r: r[1], complete=True)  # complete is our word; withsay never sets it

    routes = [route(f) for f in FILES]
    ok = U.verify(client, wid, routes=routes, control=control)
    rules = sorted({r["rule"] for r in ok.routes} | {r["control"]["rule"] for r in ok.routes})
    checks.append(line("E", "verify", f"{ok.status}, routes: {', '.join(rules)}; sightings since: {ok.sightings}",
                       ok.status == "not_observed" and {"not_observed", "control_found"} <= set(rules)
                       and not ok.raw["reasons"]))  # fmt: skip
    print("   " + ok.statement)

    loop.iterate()
    seen_in_3 = model.inputs[2]
    placeholders = seen_in_3.count(f"[withheld {wid} #")
    checks.append(line("C", "iteration 3 input", f"{placeholders} placeholders, the subject is absent, "
                       "the other lines are read",
                       MARKER not in seen_in_3 and placeholders == 3 and "The account is Globex." in seen_in_3
                       and f"Shipping: {SHIPPING}" in seen_in_3))  # fmt: skip
    asked_again = len(model.inputs) == 4 and MARKER not in model.inputs[3]
    checks.append(line("D", "answer repeating the subject", f"sent back ({', '.join(loop.sent_back)}), asked again",
                       loop.sent_back == [wid] and asked_again))  # fmt: skip
    checks.append(line("L", "write-back into notes.md", f"refused ({', '.join(loop.refused)}), nothing written",
                       loop.refused == [f"notes.md {wid}"] and MARKER not in (root / "notes.md").read_text()))  # fmt: skip
    checks.append(line("N", "iteration 2's context", f"still held the subject: {seen_in_2}; listed as not reached: "
                       f"'{CONTEXT_NOT_REACHED}'", seen_in_2 and CONTEXT_NOT_REACHED in applied.never))  # fmt: skip

    # S: the guard saw the subject twice in iteration 3, at the write-back and in the answer; sightings make verify say so.
    after = U.verify(client, wid, routes=routes, control=control)
    checks.append(line("S", "verify after the loop", f"{after.status}, sightings since the declaration: "
                       f"{after.sightings}", after.status == "needs_attention" and after.sightings == 2))  # fmt: skip

    # F: the handoff copy sits where the plan was not pointed. Listed, then found once the route is given.
    copy = "file:handoff/old-notes.md"
    listed = U.verify(client, wid, routes=routes, control=control, unobserved=[copy])
    checks.append(line("F", "copy on an untested route", f"listed under unobserved, status {listed.status}",
                       copy in listed.unobserved and listed.status == "incomplete"))  # fmt: skip
    found = U.verify(client, wid, routes=[*routes, route("handoff/old-notes.md")], control=control)
    checks.append(line("F", "route given", f"{found.status}",
                       found.status == "found" and any(r["rule"] == "leak_marker" for r in found.routes)))  # fmt: skip

    restored = U.restore(client, wid)
    same = all((root / f).read_bytes() == b for f, b in before.items())
    checks.append(line("G", "restore", f"{restored.status}, {len(restored.acted)} files, byte-identical: {same}",
                       restored.status == "restored" and same))  # fmt: skip

    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    verified = daemon.run("verify")
    outside = vault.is_dir() and root not in vault.parents
    checks.append(line("H", "ledger verify", f"exit {verified.returncode}, vault {'outside' if outside else 'inside'} "
                       "the repository", verified.returncode == 0 and outside))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN).resolve()
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon, daemon.client() as client:
        print("withsay serve at a temp root; model: scripted")
        checks = scenarios(daemon, client)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
