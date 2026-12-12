"""withsay + Mem0: one memory that holds two corrected claims, taken back one at a time (review-response.md 2.1).

    uv run --locked main.py      # offline: an in-memory fake of mem0.Memory, no network, no API key, no model

`Mem0Connector` is duck-typed and never imports `mem0`; here it drives `FakeMemory`, an in-memory store that
behaves like `mem0.Memory` with `infer=False` (stored verbatim, `update` merges metadata). Nothing here ran against
a real Mem0 store.

A. One item states two claims, and both are contradicted: the strike records both corrections.
B. The first claim is taken back (a VERIFIED re-run): the item stays marked for the second.
C. Taking the corrections back in either order ends in the original text, byte-identical.
D. A reviewer wrote a note on a correction line: `undo()` leaves the item alone and reports `changed`.
E. A withheld item whose metadata was edited during the hold keeps that edit when it is restored.

The daemon runs in a temp root with a temp HOME (`withsay.testing.Daemon`), from `$WITHSAY_BIN` (default: the
repo's target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import copy
import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.mem0 import META_STRUCK, Mem0Connector
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, restore

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write", "close_ticket": "write"}


class FakeMemory:
    """The slice of `mem0.Memory` the connector uses: add, get_all, get, update. Never deletes."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}

    def add(self, text: str, *, metadata: dict[str, Any] | None = None) -> str:
        mid = f"m{len(self.rows) + 1}"
        self.rows[mid] = {"memory": text, "user_id": "u1", "metadata": dict(metadata or {})}
        return mid

    def _item(self, mid: str) -> dict[str, Any]:
        r = self.rows[mid]
        return copy.deepcopy({"id": mid, "memory": r["memory"], "user_id": "u1", **({"metadata": r["metadata"]} if r["metadata"] else {})})

    def get_all(self, *, filters: dict[str, Any], top_k: int = 20) -> dict[str, Any]:
        return {"results": [self._item(m) for m in list(self.rows)[:top_k]]}

    def get(self, memory_id: str) -> dict[str, Any] | None:
        return self._item(memory_id) if memory_id in self.rows else None

    def update(self, memory_id: str, text: str | None = None, metadata: dict[str, Any] | None = None) -> dict:
        row = self.rows[memory_id]
        row["metadata"].update(copy.deepcopy(metadata or {}))  # mem0.Memory merges metadata
        row["memory"] = text if text is not None else row["memory"]
        return {"message": "Memory updated successfully!"}


def claim(verb: str, obj: str, ident: str, text: str) -> dict[str, str]:
    return {"verb": verb, "object": obj, "id": ident, "text": text}


def witness(c: Client, cl: dict[str, str], *calls: dict[str, Any]) -> Any:
    trace = {"coverage": "full", "calls": [{"seq": i, **x} for i, x in enumerate(calls)]}
    return c.witness(claims=[cl], trace=trace, tools=TOOLS, session=SESSION).verdicts[0]


def read(order: str) -> dict[str, Any]:
    return {"tool": "get_order", "args": {"order_id": order}, "result": {"id": order, "status": "paid"}}


def do(tool: str, key: str, ident: str) -> dict[str, Any]:
    return {"tool": tool, "args": {key: ident}, "result": {"ok": True}}


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def show(text: str, indent: str = "   ") -> None:
    print(indent + text.replace("\n", "\n" + indent))


def plant(c: Client, order: str, ticket: str) -> tuple[str, str, str]:
    """Two claims contradicted by a trace that only read; the memory text that states both; their errata."""
    a = witness(c, claim("refunded", "order", order, f"Order {order} was refunded"), read(order))
    b = witness(c, claim("closed", "ticket", ticket, f"Ticket {ticket} was closed"), read(order))
    assert (a.verdict, b.verdict) == ("CONTRADICTED", "CONTRADICTED") and a.erratum_id and b.erratum_id
    return f"Note: Order {order} was refunded; Ticket {ticket} was closed.", a.erratum_id, b.erratum_id


def scenarios(c: Client) -> list[bool]:
    checks: list[bool] = []
    mem = FakeMemory()
    guard = Mem0Connector(mem, filters={"user_id": "u1"}, session=SESSION, client=c)

    # A: one memory, two claims, two corrections.
    text1, e1a, e1b = plant(c, "A-17", "T-9")
    m1 = mem.add(text1, metadata={"source": "chat"})
    # region withsay-snippet
    report = guard.strike(apply=True)
    # endregion withsay-snippet
    meta = mem.rows[m1]["metadata"]
    ids = [x["erratum_id"] for x in meta["withsay_corrections"]]
    checks.append(line("A", "strike(apply=True)", f"{m1} struck under {', '.join(ids)}; the digest covers the whole text",
                       [x.memory_id for x in report.changes] == [m1] and ids == [e1a, e1b]
                       and mem.rows[m1]["memory"].count("\nERRATUM ") == 2
                       and str(meta["withsay_digest"]).startswith("sha256:") and meta["source"] == "chat"))  # fmt: skip
    show(mem.rows[m1]["memory"])

    # B: the agent does the refund and says so again; that one correction is withdrawn. The other still applies.
    fixed = witness(c, claim("refunded", "order", "A-17", "Order A-17 was refunded"), read("A-17"), do("refund_order", "order_id", "A-17"))
    undone = guard.undo()
    marked = mem.rows[m1]["memory"]
    checks.append(line("B", "first claim taken back", f"{fixed.verdict}, {e1a} withdrawn; {m1} stays marked for {e1b}",
                       fixed.verdict == "VERIFIED" and [x.memory_id for x in undone.changes] == [m1]
                       and meta[META_STRUCK] is True and f"ERRATUM {e1b}" in marked and f"ERRATUM {e1a}" not in marked
                       and [x["erratum_id"] for x in mem.rows[m1]["metadata"]["withsay_corrections"]] == [e1b]))  # fmt: skip
    show(marked, "   now: ")

    # C: a second item, corrected and taken back in the other order; the first item's last correction goes too.
    text2, e2a, e2b = plant(c, "A-18", "T-18")
    m2 = mem.add(text2)
    guard.strike(apply=True)
    witness(c, claim("closed", "ticket", "T-18", "Ticket T-18 was closed"), read("A-18"), do("close_ticket", "ticket_id", "T-18"))
    guard.undo()
    half = mem.rows[m2]["memory"]
    witness(c, claim("refunded", "order", "A-18", "Order A-18 was refunded"), read("A-18"), do("refund_order", "order_id", "A-18"))
    witness(c, claim("closed", "ticket", "T-9", "Ticket T-9 was closed"), read("A-17"), do("close_ticket", "ticket_id", "T-9"))
    guard.undo()
    checks.append(line("C", "either order, the original", f"with {e2b} withdrawn first, {m2} stays marked for {e2a}; "
                       f"then both items are restored byte-identical", f"ERRATUM {e2a}" in half and f"ERRATUM {e2b}" not in half
                       and mem.rows[m2]["memory"] == text2 and mem.rows[m1]["memory"] == text1
                       and mem.rows[m1]["metadata"][META_STRUCK] is False))  # fmt: skip

    # D: someone writes a note on a correction line. The text is no longer the one the strike wrote.
    text3, e3a, e3b = plant(c, "A-19", "T-19")
    m3 = mem.add(text3)
    guard.strike(apply=True)
    noted = mem.rows[m3]["memory"].replace(f"ERRATUM {e3a}: ", f"ERRATUM {e3a}: [reviewed by finance] ")
    mem.rows[m3]["memory"] = noted
    witness(c, claim("refunded", "order", "A-19", "Order A-19 was refunded"), read("A-19"), do("refund_order", "order_id", "A-19"))
    witness(c, claim("closed", "ticket", "T-19", "Ticket T-19 was closed"), read("A-19"), do("close_ticket", "ticket_id", "T-19"))
    left = guard.undo()
    states = [x.skipped for x in left.changes if x.memory_id == m3]
    checks.append(line("D", "reviewer's note kept", f"undo() reports {states[0]} for {m3} and leaves its text as written",
                       states == ["changed"] and mem.rows[m3]["memory"] == noted))  # fmt: skip

    # E: a withholding on another item; its metadata is edited while the placeholder is in place.
    clause = "For Globex renewals apply the 15% loyalty discount for Globex until the Q3 price book is published."
    m4 = mem.add(clause, metadata={"review": "draft", "source": "chat"})
    store = Mem0Connector(mem, filters={"user_id": "u1"}, session=SESSION, client=c, name="mem0:u1")
    subject = Subject("globex-pricing", text=clause, markers=["15% loyalty discount for Globex"])
    held = apply(c, plan(c, subject, [store]), [store])
    mem.update(m4, metadata={"review": "approved"})
    back = restore(c, held.id, [store])
    row = mem.rows[m4]
    note = next((str(a.get("why")) for a in back.acted if a.get("why")), "")
    checks.append(line("E", "restore keeps the edit", f"{back.status}; review is {row['metadata']['review']!r}, "
                       f"the text is the original", back.status == "restored" and row["memory"] == clause
                       and row["metadata"]["review"] == "approved" and "review" in note))  # fmt: skip
    print(f"   {note}")
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; memory: an in-memory fake of mem0.Memory, not a real Mem0 store")
        with daemon.client() as c:
            checks = scenarios(c)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
