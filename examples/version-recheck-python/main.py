"""withsay + Mem0: a paraphrase with no marker, found by the version tag it carries (review-response.md 2.1, P0.4).

    uv run --locked main.py      # offline: an in-memory fake of mem0.Memory, no network, no API key, no model

A pricing memo is withheld. A memory restates it in other words, so no marker of the memo is in it, but the
pipeline that wrote it tagged it with the memo's version id (`source_version` in the memory's metadata).
`Mem0Connector.reprobe` hands that tag to the recheck, so a tagged copy written back later is found. An untagged
paraphrase is not: that is a limit of what the recheck can see, and the example prints it as one. The store is an
in-memory fake that behaves like `mem0.Memory`; nothing here ran against a real Mem0 store.

A. `plan` finds the tagged paraphrase by its tag, and not the untagged one.
B. After the placeholder is written, another route writes a tagged copy back into the store.
C. `verify` finds that copy on the recheck: CONTRADICTED, `leak_tagged`, because the tag travelled.
D. An untagged paraphrase in a second store is `not_observed`: not evidence of absence.

The daemon runs in a temp root with a temp HOME (`withsay.testing.Daemon`), from `$WITHSAY_BIN` (default: the
repo's target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import copy
import hashlib
import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.mem0 import Mem0Connector
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, verify

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
MARKER = "15% loyalty discount for Globex"
MEMO = f"# Pricing memo PA-2026-0042\n\nGlobex renewals: apply the {MARKER} until the Q3 price book is published.\n"
DIGEST = hashlib.sha256(MEMO.encode()).hexdigest()
TAG = f"pricing-memo@sha256:{DIGEST}"  # the memo's version id: its label, then the hash of its text
TAGGED = "Customers renewing from Globex get fifteen percent off in return for their loyalty."
UNTAGGED = "Globex renewals carry a loyalty reduction on the quote."
WRITTEN_BACK = "Globex renewals: fifteen percent off for loyalty, as in the Q3 notes."
SUPPORT = "Support is open 9am to 5pm on weekdays."


class FakeMemory:
    """The slice of `mem0.Memory` the connector uses: add, get_all, get, update, search (word match). Never deletes."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}

    def add(self, text: str, *, metadata: dict[str, Any] | None = None, user_id: str = "u1") -> str:
        mid = f"m{len(self.rows) + 1}"
        self.rows[mid] = {"memory": text, "user_id": user_id, "metadata": dict(metadata or {})}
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
        row = self.rows[memory_id]
        row["metadata"].update(copy.deepcopy(metadata or {}))  # mem0.Memory merges metadata
        row["memory"] = text if text is not None else row["memory"]
        return {"message": "Memory updated successfully!"}

    def search(self, query: str, *, filters: dict[str, Any]) -> dict[str, Any]:
        words = query.lower().split()
        return {"results": [self._item(m) for m, r in self.rows.items()
                            if r["user_id"] == filters["user_id"] and any(w in r["memory"].lower() for w in words)]}


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(c: Client) -> list[bool]:
    checks: list[bool] = []
    mem = FakeMemory()
    tagged = mem.add(TAGGED, metadata={"source_version": TAG, "source": "ingest"})
    untagged = mem.add(UNTAGGED, metadata={"source": "ingest"})
    mem.add(SUPPORT, metadata={"source": "support-faq"})

    # A: neither paraphrase holds a marker. The tag is what finds the first.
    # region withsay-snippet
    store = Mem0Connector(mem, filters={"user_id": "u1"}, session=None, client=c, name="mem0:u1")
    # A subject given with its text and that text's hash is a document: the recheck knows its version id.
    subject = Subject("pricing-memo", text=MEMO, sha256=DIGEST, markers=[MARKER], tags=[TAG], scope="t-001")
    p = plan(c, subject, [store])
    # endregion withsay-snippet
    by = {o["locator"]: o["found_by"] for o in p.acted}
    checks.append(line("A", "plan", f"{len(p.acted)} occurrence, found by {by}; {untagged} has no tag and is not listed",
                       by == {tagged: "tag"} and untagged not in by))  # fmt: skip

    # B: the placeholder is written. Later, the pipeline that tags what it ingests writes a copy back by its own route.
    applied = apply(c, p, [store])
    mem.add(WRITTEN_BACK, metadata={"source_version": TAG, "source": "ingest"})
    checks.append(line("B", "apply, then a tagged copy", f"{applied.status}; {tagged} holds the placeholder; m4 was "
                       f"written back by another route with the same tag",
                       applied.status == "applied" and mem.rows[tagged]["memory"].startswith("[withheld ")
                       and mem.rows["m4"]["metadata"]["source_version"] == TAG))  # fmt: skip

    # C: the recheck reads the store with the connector's own search. Each result's tag goes with it.
    # region withsay-snippet
    result = verify(c, applied.id, [store], queries=["fifteen percent"])
    # endregion withsay-snippet
    rr = result.routes[0]
    print(f"   {rr['verdict']:<13} {rr['rule']}: {rr['reason']}")
    checks.append(line("C", "verify finds the tagged copy", f"{rr['verdict']} {rr['rule']}; status {result.status}",
                       (rr["verdict"], rr["rule"]) == ("CONTRADICTED", "leak_tagged") and result.status == "found"))  # fmt: skip

    # D: a second store holds a paraphrase with no tag and no marker. The caller vouches that the route returned
    # every memory of that user (the fake does) and a control fact is found on it, so the result is `not_observed`, and it is not a finding of absence.
    other = mem.add(UNTAGGED, metadata={"source": "ingest"}, user_id="u2")
    mem.add(SUPPORT, metadata={"source": "support-faq"}, user_id="u2")
    control = Control(Source("support-faq", text=SUPPORT), ["Support is open 9am to 5pm"])  # shows the route returns something real
    route = retrieval_route(
        "store:mem0:u2", lambda _q: mem.get_all(filters={"user_id": "u2"})["results"], ["pricing"],
        id=lambda r: r["id"], text=lambda r: r["memory"], version=lambda r: (r.get("metadata") or {}).get("source_version"),
        complete=True,
    )  # fmt: skip
    result = verify(c, applied.id, routes=[route], control=control)
    rr = result.routes[0]
    print(f"   {rr['verdict']:<13} {rr['rule']}: {rr['reason']}")
    print(f"   {other} restates the memo in other words and carries no tag: nothing finds it, and that is not evidence of absence")
    checks.append(line("D", "untagged paraphrase", f"{rr['verdict']} {rr['rule']}; status {result.status}",
                       (rr["verdict"], rr["rule"]) == ("UNVERIFIABLE", "not_observed") and result.status != "found"))  # fmt: skip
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
