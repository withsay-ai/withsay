"""withsay withholding: a plan is approved by its digest, and the apply is bound to it (review-response.md 2.2).

    uv run --locked main.py      # offline: an in-memory fake of mem0.Memory, no network, no API key, no model

A reviewer reads a plan and approves its `plan_sha256`. Before anyone applies it, the same draft is extended with a
second store. A bound apply sends the approved digest and an `operation_id`, and the daemon acts only if the draft
still has that digest. The daemon binds a digest; it does not know who approved it, and it signs no approver. The
store is an in-memory fake that behaves like `mem0.Memory`; nothing here ran against a real Mem0 store.

A. The draft is extended after the review: the bound apply is refused, and neither store changed.
B. The new plan has a new digest. It is reviewed and applied, and the result says `bound`.
C. A retry with the same `operation_id` does nothing twice: `replayed`, and no store call is made.
D. An apply with only a draft id has no digest to check: the result says `local`.

The daemon runs in a temp root with a temp HOME (`withsay.testing.Daemon`), from `$WITHSAY_BIN` (default: the
repo's target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import copy
import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client, WithsayError
from withsay.mem0 import Mem0Connector
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
MARKER = "15% loyalty discount for Globex"
CLAUSE = f"For Globex renewals apply the {MARKER} until the Q3 price book is published."
OTHER = "Acme quotes carry the 12% volume rebate until the Q3 price book is published."
OTHER_MARKER = "12% volume rebate"


class FakeMemory:
    """The slice of `mem0.Memory` the connector uses: add, get_all, get, update. It counts what it was asked to write."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}
        self.updates = 0

    def add(self, text: str, *, user_id: str) -> str:
        mid = f"m{len(self.rows) + 1}"
        self.rows[mid] = {"memory": text, "user_id": user_id, "metadata": {}}
        return mid

    def _item(self, mid: str) -> dict[str, Any]:
        r = self.rows[mid]
        meta = {"metadata": r["metadata"]} if r["metadata"] else {}
        return copy.deepcopy({"id": mid, "memory": r["memory"], "user_id": r["user_id"], **meta})

    def get_all(self, *, filters: dict[str, Any], top_k: int = 20) -> dict[str, Any]:
        rows = [m for m, r in self.rows.items() if r["user_id"] == filters["user_id"]]
        return {"results": [self._item(m) for m in rows[:top_k]]}

    def get(self, memory_id: str) -> dict[str, Any] | None:
        return self._item(memory_id) if memory_id in self.rows else None

    def update(self, memory_id: str, text: str | None = None, metadata: dict[str, Any] | None = None) -> dict:
        self.updates += 1
        row = self.rows[memory_id]
        row["metadata"].update(copy.deepcopy(metadata or {}))  # mem0.Memory merges metadata
        row["memory"] = text if text is not None else row["memory"]
        return {"message": "Memory updated successfully!"}


def extend(c: Client, draft: str, store: Mem0Connector) -> dict[str, Any]:
    """Add one channel to a draft, as another person or tool with access to the daemon can. The client has no helper
    for this, so the `unlearn_plan` request is sent as it is on the wire."""
    items = [{"id": i.id, "text": i.text, "source_version": i.source_version} for i in store.locate().items]
    channel = {"kind": "store", "name": store.channel.removeprefix("store:"), "items": items, "complete": True,
               "mode": "placeholder", "can": list(store.can)}  # fmt: skip
    subject = {"id": "globex-pricing", "text": CLAUSE, "markers": [MARKER], "tags": [], "scope": "t-001",
               "purpose": None, "derived": []}  # fmt: skip
    return c.request("unlearn_plan", {"subject": subject, "channels": [channel], "paths": [], "also": [],
                                      "scope_file": "span", "recovery": None, "extend": draft,
                                      "context": {"harness": "sdk"}})  # fmt: skip


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(c: Client) -> list[bool]:
    checks: list[bool] = []
    mem = FakeMemory()
    sales, support, quotes = (mem.add(t, user_id=u) for t, u in [(CLAUSE, "sales"), (f"Note: {CLAUSE}", "support"),
                                                                 (OTHER, "quotes")])  # fmt: skip
    stores = {u: Mem0Connector(mem, filters={"user_id": u}, session=None, client=c, name=f"mem0:{u}")
              for u in ("sales", "support", "quotes")}  # fmt: skip
    before = copy.deepcopy(mem.rows)

    # A: the reviewer approves the digest of a plan over one store. Then the draft grows by a second store.
    # region withsay-snippet
    subject = Subject("globex-pricing", text=CLAUSE, markers=[MARKER], scope="t-001")
    reviewed = plan(c, subject, [stores["sales"]])
    approved = reviewed.plan_sha256  # what the reviewer signs off on
    # endregion withsay-snippet
    print(f"   reviewed: draft {reviewed.draft}, plan_sha256 {approved}, {len(reviewed.occurrences)} occurrence")
    grown = extend(c, reviewed.draft, stores["support"])
    print(f"   extended: draft {grown['draft']}, plan_sha256 {grown['plan_sha256']}, {len(grown['occurrences'])} occurrences")
    try:
        apply(c, reviewed, list(stores.values()))
        refused = ""
    except WithsayError as e:
        refused = str(e)  # "<code>: <message>"
    print(f"   refused: {refused}")
    checks.append(line("A", "bound apply after the draft grew", "refused before any store call; neither store changed",
                       refused.startswith("invalid_state: the plan changed since it was approved")
                       and grown["draft"] == reviewed.draft and grown["plan_sha256"] != approved
                       and mem.rows == before and mem.updates == 0))  # fmt: skip

    # B: the plan as it stands now has its own digest. That one is reviewed, and the apply carries it.
    new = plan(c, subject, [stores["sales"], stores["support"]])
    done = apply(c, new, list(stores.values()), operation_id="approve-globex-1")
    placeholders = [m for m in (sales, support) if mem.rows[m]["memory"].startswith("[withheld ")]
    checks.append(line("B", "new digest, reviewed and applied", f"mode {done.mode}, plan_sha256 {new.plan_sha256[:12]}… "
                       f"applied on {len(placeholders)} stores; the old digest {approved[:12]}… is not the one applied",
                       done.mode == "bound" and done.plan_sha256 == new.plan_sha256 != approved
                       and done.status == "applied" and placeholders == [sales, support]
                       and mem.rows[quotes] == before[quotes]))  # fmt: skip

    # C: the caller did not see the reply and sends the same request again.
    writes = mem.updates
    again = apply(c, new, list(stores.values()), operation_id="approve-globex-1")
    checks.append(line("C", "retry with the same operation_id", f"replayed {str(again.replayed).lower()}; store writes "
                       f"before {writes}, after {mem.updates}", again.replayed and mem.updates == writes))  # fmt: skip

    # D: a draft id alone has no digest to compare. The daemon acts on what the draft holds when it is applied.
    other = Subject("acme-rebate", text=OTHER, markers=[OTHER_MARKER], scope="t-001")
    draft = plan(c, other, [stores["quotes"]])
    local = apply(c, draft.draft, [stores["quotes"]])
    checks.append(line("D", "apply with only a draft id", f"mode {local.mode}: no digest was checked; it acted on "
                       f"{len(local.acted)} store", local.mode == "local" and len(local.acted) == 1
                       and mem.rows[quotes]["memory"].startswith("[withheld ")))  # fmt: skip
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
