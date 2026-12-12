"""A fake store as strict as `BaseStore.search` (frameworks.md §15.8, framework-apis/langgraph-store.md).

No `langgraph` import. `search` lists in insertion order and returns at most `limit` items from `offset`, like a
store that pages; a caller that does not page sees only the first `limit` (10 by default).
"""

from __future__ import annotations

import copy
from dataclasses import dataclass
from typing import Any

import pytest


@dataclass
class FakeItem:
    value: dict[str, Any]
    key: str
    namespace: tuple[str, ...]


class FakeStore:
    def __init__(self) -> None:
        self.data: list[FakeItem] = []
        self.calls: list[dict[str, Any]] = []

    def seed(self, namespace: tuple[str, ...], key: str, value: dict[str, Any]) -> None:
        self.data.append(FakeItem(copy.deepcopy(value), key, namespace))

    def search(self, namespace_prefix: tuple[str, ...], /, *, query: str | None = None, limit: int = 10,
               offset: int = 0) -> list[FakeItem]:  # fmt: skip
        assert isinstance(namespace_prefix, tuple) and all(isinstance(p, str) for p in namespace_prefix)
        assert query is None or isinstance(query, str)
        assert isinstance(limit, int) and limit > 0 and isinstance(offset, int) and offset >= 0
        self.calls.append({"prefix": namespace_prefix, "query": query, "limit": limit, "offset": offset})
        n = len(namespace_prefix)
        hits = [it for it in self.data if it.namespace[:n] == tuple(namespace_prefix)]
        return copy.deepcopy(hits[offset : offset + limit])

    def delete(self, *args: Any, **kwargs: Any) -> None:
        raise AssertionError("a revocation check never deletes an item")

    def put(self, *args: Any, **kwargs: Any) -> None:
        raise AssertionError("a revocation check never writes an item")


@pytest.fixture
def store() -> FakeStore:
    return FakeStore()
