"""A fake connector and the wire fixture of the withholding ops (spec/conformance/unlearn/wire.json).

No store package is imported. `FakeConnector` is compare-and-set like a real connector: `remove` writes only if the
item still equals what `locate` returned, `restore` only if it still equals the placeholder it wrote.
"""

from __future__ import annotations

import copy
import json
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any

import pytest

from withsay.revocation import retrieval_route
from withsay.unlearn import Item, Original, Outcome, Pending, Scan

WIRE = json.loads((Path(__file__).resolve().parents[4] / "spec/conformance/unlearn/wire.json").read_text())
EXCHANGES: list[dict[str, Any]] = WIRE["exchanges"]

# Positions in the story of wire.json.
PLAN, EXTEND, APPLY, REPORT_APPLY, VERIFY, RESTORE, REPORT_RESTORE, SHOW, SHOW_LIST, SCAN, WITNESS, ERRATA = range(12)


def ex(i: int) -> dict[str, Any]:
    return copy.deepcopy(EXCHANGES[i])


class FakeConnector:
    """A store scope in memory. `probe=False` makes `reprobe` return nothing, as a connector that cannot search."""

    def __init__(
        self,
        name: str,
        items: Mapping[str, str],
        *,
        can: tuple[str, ...] = ("placeholder",),
        complete: bool = True,
        probe: bool = True,
        fail: str | None = None,
    ) -> None:
        self.channel = f"store:{name}"
        self.can = can
        self.complete = complete
        self.probe = probe
        self.fail = fail  # raise this message from `remove`
        self.rows: dict[str, tuple[str, dict[str, Any]]] = {k: (v, {}) for k, v in items.items()}
        self.located: dict[str, str] = {}
        self.placed: dict[str, str] = {}
        self.calls: list[str] = []
        self.restored_with: list[Original] = []

    def locate(self) -> Scan:
        self.calls.append("locate")
        self.located = {k: t for k, (t, _m) in self.rows.items()}
        return Scan(tuple(Item(k, t, None, m) for k, (t, m) in self.rows.items()), self.complete)

    def remove(self, action: Pending) -> Outcome:
        self.calls.append("remove")
        if self.fail:
            raise RuntimeError(self.fail)
        assert action.placeholder is not None
        if self.rows[action.locator][0] != self.located[action.locator]:
            return Outcome("skipped", why="changed since it was read")
        self.rows[action.locator] = (action.placeholder, self.rows[action.locator][1])
        self.placed[action.locator] = action.placeholder
        return Outcome("applied", readback=self.rows[action.locator][0])

    def restore(self, action: Pending, original: Original) -> Outcome:
        self.calls.append("restore")
        self.restored_with.append(original)
        if self.rows[action.locator][0] != self.placed.get(action.locator):
            return Outcome("not_restored", why="changed since it was withheld")
        self.rows[action.locator] = (original.text, dict(original.metadata))
        return Outcome("restored", readback=original.text)

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        self.calls.append("reprobe")
        if not self.probe:
            return {}
        rows = [(k, t) for k, (t, _m) in self.rows.items()]
        return retrieval_route(
            self.channel, lambda _q: rows, queries, id=lambda r: r[0], text=lambda r: r[1], complete=self.complete
        )


def story_connectors() -> tuple[FakeConnector, FakeConnector]:
    """The two store channels of the wire story: mem0 (two items, complete) and langgraph (one item, cut by a limit)."""
    a = ex(PLAN)["request"]["channels"][0]["items"]
    b = ex(EXTEND)["request"]["channels"][0]["items"]
    mem0 = FakeConnector("mem0:u1", {i["id"]: i["text"] for i in a}, can=("placeholder", "delete"))
    lg = FakeConnector("langgraph:memories", {i["id"]: i["text"] for i in b}, complete=False, probe=False)
    return mem0, lg


@pytest.fixture
def exchange() -> Callable[[int], dict[str, Any]]:
    return ex


@pytest.fixture
def story() -> Callable[[], tuple[FakeConnector, FakeConnector]]:
    return story_connectors


@pytest.fixture
def fake() -> type[FakeConnector]:
    return FakeConnector
