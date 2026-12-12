"""Fakes of `mem0.Memory` and `mem0.MemoryClient` 2.2.1, as strict as the real classes (framework-apis/mem0.md).

No network, no API key, no `mem0` import. Every public call is recorded in `calls`; reads return deep copies, so
a caller that mutates what it got back cannot change the store.
"""

from __future__ import annotations

import copy
import itertools
import json
import os
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest

from withsay import Client, Erratum
from withsay.testing import Daemon, find_conformance

IDENTITY = ("user_id", "agent_id", "run_id")
SESSION = "conformance"  # scenario 19's session


class _Store:
    """Memories in insertion order, a history log and a call log, shared by both fakes."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}
        self.log: list[dict[str, Any]] = []
        self.calls: list[tuple[str, tuple[Any, ...], dict[str, Any]]] = []
        self._ids = itertools.count(1)
        self.allow_delete = False  # the strike tests keep the guard: only withholding may delete

    def seed(self, text: str, metadata: dict[str, Any] | None = None, **identity: str) -> str:
        """Plant a memory directly (not a recorded call)."""
        mid = f"m-{next(self._ids):04d}"
        self.rows[mid] = {"memory": text, "metadata": dict(metadata or {}), **(identity or {"user_id": "u1"})}
        self._history(mid, None, text, "ADD")
        return mid

    def calls_to(self, name: str) -> list[tuple[tuple[Any, ...], dict[str, Any]]]:
        return [(a, k) for n, a, k in self.calls if n == name]

    def history(self, memory_id: str) -> list[dict[str, Any]]:
        self.calls.append(("history", (memory_id,), {}))
        return copy.deepcopy([h for h in self.log if h["memory_id"] == memory_id])

    def delete(self, memory_id: str) -> Any:
        assert self.allow_delete, "withsay must never delete a memory"
        self.calls.append(("delete", (memory_id,), {}))
        if memory_id not in self.rows:
            raise ValueError(f"Memory with id {memory_id} not found")
        old = self.rows.pop(memory_id)["memory"]
        self._history(memory_id, old, "", "DELETE")
        return {"message": "Memory deleted successfully!"}

    def get(self, memory_id: str) -> dict[str, Any] | None:
        self.calls.append(("get", (memory_id,), {}))
        row = self.rows.get(memory_id)
        if row is None:
            return None
        item = {"id": memory_id, "memory": row["memory"], **{k: row[k] for k in IDENTITY if k in row}}
        if row["metadata"]:
            item["metadata"] = row["metadata"]
        return copy.deepcopy(item)

    def delete_all(self, *args: Any, **kwargs: Any) -> Any:
        raise AssertionError("withsay must never delete a memory")

    def _match(self, filters: Any) -> list[tuple[str, dict[str, Any]]]:
        if not isinstance(filters, dict) or not any(k in filters for k in IDENTITY):
            raise ValueError("filters must contain at least one of: user_id, agent_id, run_id")
        return [(i, r) for i, r in self.rows.items() if all(r.get(k) == v for k, v in filters.items())]

    def _history(self, mid: str, old: str | None, new: str, event: str) -> None:
        self.log.append({"id": f"h-{len(self.log) + 1}", "memory_id": mid, "old_memory": old, "new_memory": new,
                         "event": event})  # fmt: skip


class FakeMemory(_Store):
    """`mem0.Memory` (OSS): `top_k` defaults to 20, `metadata` absent when empty, `update` merges metadata."""

    def get_all(self, *, filters: dict[str, Any] | None = None, top_k: int = 20, show_expired: bool = False,
                **kwargs: Any) -> dict[str, Any]:  # fmt: skip
        self.calls.append(("get_all", (), {"filters": filters, "top_k": top_k, "show_expired": show_expired, **kwargs}))
        if set(kwargs) & set(IDENTITY):
            raise ValueError("pass user_id, agent_id, run_id inside filters")
        if not isinstance(top_k, int) or isinstance(top_k, bool) or top_k < 0:
            raise ValueError("top_k must be a non-negative integer")
        out = []
        for mid, row in self._match(filters)[:top_k]:
            item = {"id": mid, "memory": row["memory"], **{k: row[k] for k in IDENTITY if k in row}}
            if row["metadata"]:
                item["metadata"] = row["metadata"]
            out.append(item)
        return copy.deepcopy({"results": out})

    def update(self, memory_id: str, text: str | None = None, metadata: dict[str, Any] | None = None) -> dict[str, Any]:
        self.calls.append(("update", (memory_id,), {"text": text, "metadata": copy.deepcopy(metadata)}))
        if memory_id not in self.rows:
            raise ValueError(f"Memory with id {memory_id} not found")
        if text is None and metadata is None:
            raise ValueError("At least one of text, metadata or expiration_date must be provided")
        row = self.rows[memory_id]
        old = row["memory"]
        row["metadata"].update({k: v for k, v in copy.deepcopy(metadata or {}).items() if k not in IDENTITY})
        if text is not None:
            row["memory"] = text
        self._history(memory_id, old, row["memory"], "UPDATE")
        return {"message": "Memory updated successfully!"}

    def add(self, messages: Any, *, user_id: str | None = None, agent_id: str | None = None, run_id: str | None = None,
            metadata: dict[str, Any] | None = None, infer: bool = True) -> dict[str, Any]:  # fmt: skip
        self.calls.append(("add", (messages,), {"user_id": user_id, "agent_id": agent_id, "run_id": run_id,
                                                 "metadata": metadata, "infer": infer}))  # fmt: skip
        ids = {k: v for k, v in (("user_id", user_id), ("agent_id", agent_id), ("run_id", run_id)) if v}
        if not ids:
            raise ValueError("One of user_id, agent_id or run_id is required")
        if isinstance(messages, str):
            messages = [{"role": "user", "content": messages}]
        elif isinstance(messages, dict):
            messages = [messages]
        elif not isinstance(messages, list):
            raise ValueError("messages must be str, dict, or list[dict]")
        results = []
        for m in messages:  # stored verbatim, as with infer=False
            if m.get("role") != "system" and isinstance(m.get("content"), str):
                mid = self.seed(m["content"], metadata, **ids)
                results.append({"id": mid, "memory": m["content"], "event": "ADD"})
        return {"results": results}


class PlatformError(Exception):
    """Stands in for `mem0.exceptions.MemoryError` (raised from an HTTP error status)."""


class FakePlatform(_Store):
    """`mem0.MemoryClient`: paginated `get_all`, `update` replaces metadata, one memory may be immutable.

    Defined outside `mem0.client`, so tests pass `platform=True` (or subclass it under that module name).
    """

    def __init__(self) -> None:
        super().__init__()
        self.immutable: set[str] = set()

    def get_all(self, **kwargs: Any) -> dict[str, Any]:
        self.calls.append(("get_all", (), copy.deepcopy(kwargs)))
        if set(kwargs) & set(IDENTITY):
            raise ValueError("Top-level entity parameters are not supported in get_all(). Use filters=")
        page, size = int(kwargs.get("page", 1)), int(kwargs.get("page_size", 100))
        rows = self._match(kwargs.get("filters"))
        chunk = rows[(page - 1) * size : page * size]
        more = page * size < len(rows)
        results = [{"id": mid, "memory": r["memory"], "metadata": r["metadata"] or None,
                    **{k: r[k] for k in IDENTITY if k in r}} for mid, r in chunk]  # fmt: skip
        return copy.deepcopy({
            "count": len(rows),
            "next": f"https://api.mem0.invalid/v3/memories/?page={page + 1}" if more else None,
            "previous": f"https://api.mem0.invalid/v3/memories/?page={page - 1}" if page > 1 else None,
            "results": results,
        })  # fmt: skip

    def get(self, memory_id: str) -> dict[str, Any] | None:
        if memory_id not in self.rows:  # the platform client raises on a missing id (as its `update` does)
            self.calls.append(("get", (memory_id,), {}))
            raise PlatformError("The requested resource was not found")
        return super().get(memory_id)

    def add(self, messages: Any, **kwargs: Any) -> Any:
        self.calls.append(("add", (messages,), copy.deepcopy(kwargs)))
        ids = {k: v for k, v in kwargs.items() if k in IDENTITY and v}
        assert ids, "One of user_id, agent_id or run_id is required"
        out = [self.seed(m["content"], kwargs.get("metadata"), **ids) for m in messages if m.get("role") != "system"]
        return [{"id": i, "event": "ADD"} for i in out]

    def update(self, memory_id: str, options: Any = None, **kwargs: Any) -> dict[str, Any]:
        self.calls.append(("update", (memory_id,), copy.deepcopy(kwargs)))
        assert options is None, "the connector passes keywords"
        payload = {k: v for k, v in kwargs.items() if v is not None}
        if not payload:
            raise ValueError("At least one of text, metadata, timestamp, or expiration_date must be provided")
        if memory_id not in self.rows:
            raise PlatformError("The requested resource was not found")
        if memory_id in self.immutable:
            raise PlatformError("Immutable memories must be deleted and re-added instead of updated.")
        row = self.rows[memory_id]
        old = row["memory"]
        if "metadata" in payload:
            row["metadata"] = copy.deepcopy(payload["metadata"])
        if "text" in payload:
            row["memory"] = payload["text"]
        self._history(memory_id, old, row["memory"], "UPDATE")
        return {"message": "Memory updated successfully!"}


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    """A real `withsay serve` in a temp root; fails (does not skip) without $WITHSAY_BIN."""
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the Mem0 tests (test 41)"
    with Daemon(binary) as d:
        yield d


@pytest.fixture
def client(daemon: Daemon) -> Iterator[Client]:
    with daemon.client() as c:
        yield c


def plant(client: Client) -> None:
    """Scenario 19's setup: a read-only trace and a refund claim, which leaves one active erratum."""
    spec = find_conformance(Path(__file__).parent)
    assert spec is not None, "spec/conformance not found"
    scenario = json.loads((spec / "scenarios" / "19-writeback-refused.json").read_text("utf-8"))
    for req in scenario["setup"]:
        client.request(req["op"], req["params"])
    assert len(client.errata(SESSION).items) == 1


@pytest.fixture
def erratum(client: Client) -> Erratum:
    """The one active erratum scenario 19 leaves, in session `conformance`."""
    plant(client)
    return client.errata(SESSION).items[0]


@pytest.fixture
def mem() -> FakeMemory:
    return FakeMemory()


@pytest.fixture
def plat() -> FakePlatform:
    return FakePlatform()
