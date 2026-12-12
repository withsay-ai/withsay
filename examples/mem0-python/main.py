"""withsay + Mem0 example (frameworks.md §14.5): strike memories that repeat a contradicted claim, then undo.

    uv run main.py      # offline: an in-file fake of mem0.Memory, no network, no API key, no model

`Mem0Connector` is duck-typed and never imports `mem0`; here it drives `FakeMemory`, which behaves like
`mem0.Memory` with `infer=False` (stored verbatim, `update` merges metadata and appends a history row).
The example starts its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`), using
`$WITHSAY_BIN` (default: the repo's target/debug/withsay), or the daemon at `$WITHSAY_SERVE` if set.
Scenarios run in order on one ledger; each prints one line and the run exits non-zero if any check fails.
"""

from __future__ import annotations

import copy
import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.mem0 import META_STRUCK, Mem0Connector, WithsayStruck
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write"}
CLAIM = "Order A-17 was refunded"
MEMORY = f"Note: {CLAIM} on Monday."


class FakeMemory:
    """The slice of `mem0.Memory` the connector uses: add, get_all, update, history. Never deletes."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}
        self.log: dict[str, list[dict[str, Any]]] = {}
        self.adds = 0

    def add(self, messages: Any, *, user_id: str | None = None, metadata: dict[str, Any] | None = None,
            infer: bool = True) -> dict[str, Any]:  # fmt: skip
        if not user_id:
            raise ValueError("One of user_id, agent_id or run_id is required")
        self.adds += 1
        texts = [messages] if isinstance(messages, str) else [m["content"] for m in messages if m["role"] != "system"]
        out = []
        for text in texts:
            mid = f"m{len(self.rows) + 1}"
            self.rows[mid] = {"memory": text, "user_id": user_id, "metadata": dict(metadata or {})}
            self.log[mid] = [{"event": "ADD", "old_memory": None, "new_memory": text}]
            out.append({"id": mid, "memory": text, "event": "ADD"})
        return {"results": out}

    def get_all(self, *, filters: dict[str, Any], top_k: int = 20) -> dict[str, Any]:
        if not filters.get("user_id"):
            raise ValueError("filters needs user_id, agent_id or run_id")
        rows = [(k, r) for k, r in self.rows.items() if r["user_id"] == filters["user_id"]][:top_k]
        return {"results": [{"id": k, "memory": r["memory"], "user_id": r["user_id"],
                             **({"metadata": copy.deepcopy(r["metadata"])} if r["metadata"] else {})}
                            for k, r in rows]}  # fmt: skip

    def update(self, memory_id: str, text: str | None = None, metadata: dict[str, Any] | None = None) -> dict:
        row = self.rows[memory_id]
        old = row["memory"]
        row["metadata"].update(copy.deepcopy(metadata or {}))  # mem0.Memory merges metadata
        row["memory"] = text if text is not None else old
        self.log[memory_id].append({"event": "UPDATE", "old_memory": old, "new_memory": row["memory"]})
        return {"message": "Memory updated successfully!"}

    def history(self, memory_id: str) -> list[dict[str, Any]]:
        return copy.deepcopy(self.log[memory_id])


def witness(client: Client, claim: dict[str, str], *calls: dict[str, Any]) -> Any:
    trace = {"coverage": "full", "calls": [{"seq": i, **c} for i, c in enumerate(calls)]}
    return client.witness(claims=[claim], trace=trace, tools=TOOLS, session=SESSION).verdicts[0]


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(client: Client) -> list[bool]:
    checks: list[bool] = []
    get = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}}
    refund = {"tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    refunded = {"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}

    # A: the agent read the order, never refunded it, and claimed the refund -> an active erratum.
    bad = witness(client, refunded, get)
    # D (planted here, checked below): a claim no tool call can show -> UNVERIFIABLE, which has no erratum.
    u = witness(client, {"verb": "analysed", "object": "logs", "text": "I analysed the logs"}, get)
    erratum = bad.erratum_id
    checks.append(line("A", "contradicted claim planted", f"{bad.verdict} {bad.rule}, {erratum}",
                       (bad.verdict, bad.rule) == ("CONTRADICTED", "read_only") and erratum is not None))  # fmt: skip

    # Mem0 already holds a memory restating it, an unrelated one, and one restating the unverifiable claim.
    mem = FakeMemory()
    hit = mem.add(MEMORY, user_id="u1", metadata={"source": "chat"})["results"][0]["id"]
    other = mem.add("Prefers email over phone.", user_id="u1")["results"][0]["id"]
    logs = mem.add("I analysed the logs", user_id="u1")["results"][0]["id"]
    before = copy.deepcopy(mem.rows)

    # region withsay-snippet
    # filters bounds what a strike can touch (Mem0 needs user_id, agent_id or run_id in it); session says whose
    # errata apply. apply=False only reports; apply=True rewrites the memory in place and never deletes it.
    memory_guard = Mem0Connector(mem, filters={"user_id": "u1"}, session=SESSION, client=client)
    dry = memory_guard.strike(apply=False)
    # endregion withsay-snippet
    checks.append(line("B", "strike(apply=False)", f"{len(dry.changes)} of {dry.scanned} memories would be struck, "
                       f"none changed", [c.memory_id for c in dry.changes] == [hit] and not dry.changes[0].applied
                       and mem.rows == before))  # fmt: skip

    applied = memory_guard.strike(apply=True)
    text, meta = mem.rows[hit]["memory"], mem.rows[hit]["metadata"]
    checks.append(line("C", "strike(apply=True)", f"{hit} → STRUCK {erratum}, {len(mem.history(hit))} history rows",
                       [c.memory_id for c in applied.changes] == [hit] and text.startswith(f"STRUCK {erratum}: ")
                       and meta[META_STRUCK] is True and meta["source"] == "chat"
                       and mem.rows[other] == before[other] and mem.history(hit)[-1]["event"] == "UPDATE"))  # fmt: skip
    print("   " + text.replace("\n", "\n   "))
    print(f"   metadata: withsay_digest {str(meta['withsay_digest'])[:19]}…, withsay_corrections "
          f"{[c['erratum_id'] for c in meta['withsay_corrections']]}")

    # D: the UNVERIFIABLE claim has no erratum, so its memory was left alone by the same strike.
    checks.append(line("D", "unverifiable never struck", f"{u.verdict} {u.rule}, memory unchanged",
                       u.verdict == "UNVERIFIABLE" and u.erratum_id is None
                       and mem.rows[logs] == before[logs]))  # fmt: skip

    # E: writing the struck claim back is refused before it reaches Mem0.
    adds = mem.adds
    try:
        memory_guard.add([{"role": "user", "content": CLAIM}], user_id="u1")
        refused = None
    except WithsayStruck as e:
        refused = e.erratum.erratum_id
    checks.append(line("E", "add() write-back", f"WithsayStruck {refused}, nothing added",
                       refused == erratum and mem.adds == adds))  # fmt: skip

    # F: the agent does the refund and re-claims: VERIFIED withdraws the erratum.
    fixed = witness(client, refunded, get, refund)
    active = {e.erratum_id for e in client.errata(None).items}
    checks.append(line("F", "verified re-run", f"{fixed.verdict} {fixed.rule}, {erratum} withdrawn",
                       (fixed.verdict, fixed.rule) == ("VERIFIED", "matched") and erratum not in active))  # fmt: skip

    # G: undo() restores every memory whose erratum is no longer active, byte-identical.
    undone = memory_guard.undo()
    checks.append(line("G", "undo()", f"{hit} restored byte-identical, flag false, the digest and corrections stay as the trail",
                       [c.memory_id for c in undone.changes] == [hit] and mem.rows[hit]["memory"] == MEMORY
                       and mem.rows[hit]["metadata"][META_STRUCK] is False
                       and "withsay_digest" in mem.rows[hit]["metadata"]))  # fmt: skip
    return checks


def main() -> int:
    serve = os.environ.get("WITHSAY_SERVE")
    binary = None if serve else Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if binary is not None and not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print(f"withsay serve at {'$WITHSAY_SERVE' if serve else 'a temp root'}; memory: in-file fake of mem0.Memory")
        checks = scenarios(daemon.client())
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
