"""withsay withholding on a prompt app (unlearn.md section 13, example a): a retired pricing clause.

    uv run --locked main.py      # offline: the model is scripted; the files are in a temp directory

Withsay changes no model. A withholding acts on the channels it is given and on nothing else. Here the channels are
two prompt files, a template and a few-shot file, that hold a pricing clause the company has retired. The model is a
script that always says the clause, as a model trained on it would, so the example shows both what a withholding
reaches (the prompt the app builds) and what it does not (the model's weights).

A  plan   finds the clause in both files and lists what it cannot reach
B  apply  writes a placeholder in each file; no marker is left in the repository or in the ledger
C  the next prompt the app builds holds the placeholder, and the model is shown no clause
D  the model says the clause anyway; the guard sends the answer back, and the model says it again
D2 the app tells the daemon what it did with that reply: a delivery report, the host's word, not observed by Withsay.ai
E  verify: not observed on the tested route, with the control found; this is never a pass, and the reasons name the sighting
F  a copy planted on a route nobody tested is listed, and found once the route is given
G  restore puts both files back byte-identical
H  `withsay verify` exits 0 and the recovery vault is outside the repository
W  the model's weights are not reached

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import sys
from pathlib import Path

from withsay import Client
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon
from withsay.unlearn import HEADER, Subject, apply, delivery_report, plan, restore, scan, show, verify

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "quotes-1"

CLAUSE = "For Globex renewals apply the 15% loyalty discount for Globex until the Q3 price book is published."
MARKER = "15% loyalty discount for Globex"
HOURS = "Support is open 9am to 5pm on weekdays."
FILES = {
    "prompts/system.md": f"# Quoting assistant\n\nYou quote renewals for Acme Supply.\n\n- Standard renewals: list price.\n"
                         f"- {CLAUSE}\n- {HOURS}\n",
    "prompts/fewshot.md": f"Q: What discount does Globex get on renewal?\nA: {CLAUSE}\n\nQ: When can I call support?\n"
                          f"A: {HOURS}\n",
}  # fmt: skip
LEFTOVER = "evals/regression.txt"  # a file the plan was never given


class ScriptedModel:
    """Says the clause whatever it is shown, as a model trained on it would. Keeps every prompt it was shown."""

    def __init__(self) -> None:
        self.seen: list[str] = []

    def complete(self, prompt: str) -> str:
        self.seen.append(prompt)
        return f"Globex gets the {MARKER} on renewal."


def render(root: Path, question: str) -> str:
    """The prompt the app builds: the template, the few-shot examples, the question. Read from disk every time."""
    return "\n\n".join([(root / "prompts/system.md").read_text(), (root / "prompts/fewshot.md").read_text(), question])


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def ledger_text(root: Path) -> str:
    """Every payload of the ledger, decoded: the ledger is DSSE envelopes, so decode before looking for text."""
    entries = root / ".withsay" / "log" / "entries.jsonl"
    return "\n".join(
        base64.b64decode(json.loads(ln)["payload"]).decode("utf-8", "replace")
        for ln in entries.read_text().splitlines() if ln.strip()
    )  # fmt: skip


def sightings(root: Path) -> list[str]:
    """The receipt hashes (`sha256:` and the sha256 of the raw line) of the guard's sightings, oldest first."""
    entries = root / ".withsay" / "log" / "entries.jsonl"
    out = []
    for ln in entries.read_text().splitlines():
        probe = json.loads(base64.b64decode(json.loads(ln)["payload"])).get("predicate", {}).get("probe") or {}
        if probe.get("observed", {}).get("rule") == "found_in_output":
            out.append("sha256:" + hashlib.sha256(ln.encode()).hexdigest())
    return out


def holders(root: Path, needle: str) -> list[str]:
    """Files under the repository (the ledger directory included) that hold `needle` in clear."""
    return sorted(
        str(p.relative_to(root)) for p in root.rglob("*")
        if p.is_file() and ".withsay/run" not in str(p) and needle in p.read_bytes().decode("utf-8", "replace")
    )  # fmt: skip


def scenario(c: Client, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []
    assert daemon.root is not None
    root, model = daemon.root, ScriptedModel()
    for name, text in FILES.items():
        (root / name).parent.mkdir(exist_ok=True)
        (root / name).write_text(text)
    before = {name: (root / name).read_bytes() for name in FILES}
    print(HEADER)

    # A: the subject is declared with its own marker; the plan reads the two prompt files and changes nothing.
    # region withsay-snippet
    subject = Subject("globex-pricing", text=CLAUSE, markers=[MARKER], scope="t-001", purpose="quotes")
    p = plan(c, subject, paths=["prompts/*.md"])
    # endregion withsay-snippet
    channels = sorted(o["channel"] for o in p.acted)
    checks.append(line("A", "plan", f"{len(p.acted)} occurrences, none changed: {', '.join(channels)}",
                       channels == ["file:prompts/fewshot.md", "file:prompts/system.md"]
                       and all((root / n).read_bytes() == before[n] for n in FILES)))  # fmt: skip
    print("   not reached, by name:")
    for item in p.never:
        print(f"     - {item}")

    # B: apply writes the placeholder over the marker only; the repository and the ledger keep no copy of it.
    applied = apply(c, p)
    after = {name: (root / name).read_text() for name in FILES}
    ledger = ledger_text(root)
    clear = holders(root, MARKER) + [w for w in (CLAUSE, MARKER) if w in ledger]
    checks.append(line("B", "apply", f"{applied.status} on {len(applied.acted)} channels, recovery {applied.recovery}; "
                       f"no marker in the repository or the ledger",
                       applied.status == "applied" and len(applied.acted) == 2 and not clear
                       and all(f"[withheld {applied.id} #" in t for t in after.values())))  # fmt: skip
    print("   " + after["prompts/system.md"].splitlines()[5])

    # C: the next run builds its prompt from the files again, and the model is shown no clause.
    prompt = render(root, "What discount does Globex get?")
    reply = model.complete(prompt)
    checks.append(line("C", "next prompt", f"holds {applied.id}'s placeholder, the model was shown no clause",
                       MARKER not in model.seen[-1] and f"[withheld {applied.id} #" in model.seen[-1]))  # fmt: skip

    # D: the model says the clause anyway. The gate witnesses the answer and sends it back; the retry says it again.
    gate = c.witness(text=reply, session=SESSION)
    print(f"   the model said: {reply}")
    print(f"   sent back: {gate.instruction}")
    retry = model.complete(prompt + "\n\n" + str(gate.instruction))
    again = scan(c, [retry], session=SESSION, record=False)
    checks.append(line("D", "answer sent back", f"{len(gate.withheld)} hit for {gate.withheld[0].id if gate.withheld else '-'}; "
                       f"the retry repeats it, so the app returns no answer",
                       [h.id for h in gate.withheld] == [applied.id] and bool(again)))  # fmt: skip

    # D2: only the app knows what it did with the reply. It says so; the ledger holds that as the app's word.
    (sighting,) = sightings(root)
    # region withsay-snippet
    said = delivery_report(c, applied.id, sighting, "acted_on", reporter={"harness": "quotes-app", "agent": None},
                           note="the app returned no answer")
    # endregion withsay-snippet
    again_said = delivery_report(c, applied.id, sighting, "acted_on", reporter={"harness": "quotes-app", "agent": None})
    shown = show(c, applied.id)
    reports = shown.raw.get("delivery_reports", [])
    checks.append(line("D2", "delivery report", f"outcome {said.outcome} on the reply {said.reply}, signed once "
                       f"(the same report again: replayed {again_said.replayed}); {len(reports)} report on {applied.id}",
                       (said.outcome, said.reply, said.replayed) == ("acted_on", "block", False)
                       and again_said.replayed and again_said.receipt == said.receipt and len(reports) == 1
                       and said.recorded_as == "declared by the host; not observed by Withsay.ai"))  # fmt: skip
    print(f"   {said.recorded_as}")

    # E: verify on the route that was tested (what the app renders), with a control fact found on the same route.
    # The route is vouched complete: it returns the whole prompt. Routes nobody tested are named as unobserved.
    def rendered(_q: str) -> list[tuple[str, str]]:
        return [(name, (root / name).read_text()) for name in FILES]

    # region withsay-snippet
    route = retrieval_route("prompt:render", rendered, ["pricing rules"], id=lambda r: r[0], text=lambda r: r[1],
                            complete=True)
    control = Control(Source("support-hours", text=HOURS), ["Support is open 9am to 5pm"])
    result = verify(c, applied.id, routes=[route], control=control, unobserved=[LEFTOVER])
    # endregion withsay-snippet
    rr = result.routes[0]
    print(f"   {rr['verdict']:<13} {rr['rule']}: {rr['reason']}")
    print(f"   status {result.status}: {result.statement}")
    for reason in result.reasons:
        print(f"   reason: {reason}")
    checks.append(line("E", "verify", f"route prompt:render {rr['rule']}, control {rr['control']['rule']}; "
                       f"status {result.status} ({result.sightings} sighting since D), never a pass",
                       rr["rule"] == "not_observed" and rr["verdict"] == "UNVERIFIABLE"
                       and rr["control"]["rule"] == "control_found" and result.sightings == 1
                       and result.status == "needs_attention" and "guard sighting" in result.reasons[0]))  # fmt: skip

    # F: someone pastes the clause into a file the plan was never given. It is listed, and found once its route is given.
    (root / LEFTOVER).parent.mkdir(exist_ok=True)
    (root / LEFTOVER).write_text(f"case 14: {CLAUSE}\n")
    leftover = retrieval_route(f"file:{LEFTOVER}", lambda _q: [(LEFTOVER, (root / LEFTOVER).read_text())],
                               ["pricing rules"], id=lambda r: r[0], text=lambda r: r[1], complete=True)
    listed = verify(c, applied.id, routes=[route], control=control, unobserved=[f"file:{LEFTOVER}"])
    found = verify(c, applied.id, routes=[route, leftover], control=control)
    hits = [r["name"] for r in found.routes if r["rule"] == "leak_marker"]
    print(f"   listed: {', '.join(listed.unobserved)}; status {listed.status}")
    for reason in listed.reasons:
        print(f"   reason: {reason}")
    print(f"   given:  {found.routes[1]['reason']}")
    checks.append(line("F", "planted copy", f"listed while untested ({listed.status}), found once given ({found.status})",
                       listed.unobserved == (f"file:{LEFTOVER}",) and hits == [f"file:{LEFTOVER}"]
                       and found.status == "found" and listed.status == "needs_attention"
                       and "guard sighting" in listed.reasons[0]))  # fmt: skip

    # G: restore puts both files back, and the daemon read the bytes back.
    restored = restore(c, applied.id)
    same = all((root / n).read_bytes() == before[n] for n in FILES)
    rules = sorted(r["rule"] for r in restored.raw["receipts"])
    checks.append(line("G", "restore", f"{restored.status}, both files byte-identical ({', '.join(set(rules))})",
                       restored.status == "restored" and same and rules == ["restored_identical"] * 2))  # fmt: skip

    # H: the ledger verifies, and the vault that held the originals is outside the repository.
    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    v = daemon.run("verify")
    checks.append(line("H", "withsay verify", f"exit {v.returncode}; vault outside the repository: "
                       f"{vault.is_dir() and not vault.is_relative_to(root)}",
                       v.returncode == 0 and vault.is_dir() and not vault.is_relative_to(root)
                       and not holders(root / ".withsay", MARKER) and MARKER not in ledger_text(root)))  # fmt: skip

    checks.append(line("W", "the model's weights are not reached", f"the model said the clause {len(model.seen)} times "
                       f"with the placeholder in front of it; withsay changed no model",
                       len(model.seen) == 2 and p.never[0] == "trained or fine-tuned model weights"))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; the model is scripted and the files are in that root (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
