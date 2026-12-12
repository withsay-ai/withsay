"""A fake of `langgraph.store.base.BaseStore` (langgraph-checkpoint 4.3.2), as strict as the real class
(framework-apis/langgraph-store.md).

No `langgraph` import. `search` orders by `updated_at` descending (as `PostgresStore` is believed to), so a writer
that pages while it writes re-reads items. Every public call is recorded in `calls`; reads return deep copies.
"""

from __future__ import annotations

import copy
import itertools
import json
import os
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pytest

from withsay import Client, Erratum
from withsay.testing import Daemon, find_conformance

SESSION = "conformance"  # scenario 19's session
NOT_PROVIDED: Any = object()  # stands in for `langgraph.store.base.NOT_PROVIDED`


@dataclass
class FakeItem:
    """`langgraph.store.base.SearchItem`: value, key, namespace, created_at, updated_at, score."""

    value: dict[str, Any]
    key: str
    namespace: tuple[str, ...]
    created_at: int
    updated_at: int
    score: float | None = None


def validate_namespace(namespace: tuple[str, ...]) -> None:
    """`BaseStore._validate_namespace` (base/__init__.py:1315-1343)."""
    if not namespace:
        raise ValueError("Namespace cannot be empty.")
    for label in namespace:
        if not isinstance(label, str):
            raise TypeError(f"Namespace labels must be strings, but got {type(label).__name__}.")
        if "." in label:
            raise ValueError(f"Namespace labels cannot contain periods ('.'). Got {label}")
        if not label:
            raise ValueError(f"Namespace labels cannot be empty strings. Got {label} in {namespace}")
    if namespace[0] == "langgraph":
        raise ValueError(f'Root label for namespace cannot be "langgraph". Got: {namespace}')


class FakeStore:
    def __init__(self) -> None:
        self.data: dict[tuple[tuple[str, ...], str], FakeItem] = {}
        self.calls: list[tuple[str, tuple[Any, ...], dict[str, Any]]] = []
        self.fail: set[str] = set()  # keys whose put raises
        self.allow_delete = False  # the strike tests keep the guard: only withholding may delete
        self.alias = False  # search hands back the stored value dicts themselves, as InMemoryStore does
        self._clock = itertools.count(1)

    def seed(self, namespace: tuple[str, ...], key: str, value: dict[str, Any]) -> None:
        """Plant an item directly (not a recorded call)."""
        validate_namespace(namespace)
        now = next(self._clock)
        self.data[namespace, key] = FakeItem(copy.deepcopy(value), key, namespace, now, now)

    def value(self, namespace: tuple[str, ...], key: str) -> dict[str, Any]:
        return self.data[namespace, key].value

    def calls_to(self, name: str) -> list[tuple[tuple[Any, ...], dict[str, Any]]]:
        return [(a, k) for n, a, k in self.calls if n == name]

    def search(self, namespace_prefix: tuple[str, ...], /, *, query: str | None = None,
               filter: dict[str, Any] | None = None, limit: int = 10, offset: int = 0,
               refresh_ttl: bool | None = None) -> list[FakeItem]:  # fmt: skip
        self.calls.append(("search", (namespace_prefix,), {"query": query, "filter": filter, "limit": limit,
                                                          "offset": offset, "refresh_ttl": refresh_ttl}))  # fmt: skip
        assert query is None and filter is None, "the connector lists; it does not query or filter"
        n = len(namespace_prefix)
        hits = [it for (ns, _), it in self.data.items() if ns[:n] == tuple(namespace_prefix)]
        hits.sort(key=lambda it: it.updated_at, reverse=True)
        page = hits[offset : offset + limit]
        if self.alias:
            return [FakeItem(it.value, it.key, it.namespace, it.created_at, it.updated_at) for it in page]
        return copy.deepcopy(page)

    def get(self, namespace: tuple[str, ...], key: str, *, refresh_ttl: bool | None = None) -> FakeItem | None:
        self.calls.append(("get", (namespace, key), {"refresh_ttl": refresh_ttl}))
        return copy.deepcopy(self.data.get((tuple(namespace), key)))

    def put(self, namespace: tuple[str, ...], key: str, value: dict[str, Any], index: Any = None, *,
            ttl: Any = NOT_PROVIDED) -> None:  # fmt: skip
        self.calls.append(
            ("put", (namespace, key, copy.deepcopy(value), index), {"ttl_passed": ttl is not NOT_PROVIDED})
        )
        if value is None:
            raise AssertionError("put(value=None) is a delete; withsay must never delete")
        validate_namespace(namespace)
        if not (index is None or index is False or isinstance(index, list)):
            raise TypeError("index must be None, False or a list of field paths")
        if key in self.fail:
            raise RuntimeError(f"put failed for {key}")
        now = next(self._clock)  # a put replaces the item whole and, like InMemoryStore, resets created_at
        self.data[tuple(namespace), key] = FakeItem(copy.deepcopy(dict(value)), key, tuple(namespace), now, now)

    def delete(self, namespace: tuple[str, ...], key: str) -> None:
        assert self.allow_delete, "withsay must never delete an item"
        self.calls.append(("delete", (namespace, key), {}))
        self.data.pop((tuple(namespace), key), None)

    def aput(self, *args: Any, **kwargs: Any) -> None:
        raise AssertionError("the connector is sync only")

    def batch(self, *args: Any, **kwargs: Any) -> None:
        raise AssertionError("the connector uses search, get and put only")


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    """A real `withsay serve` in a temp root; fails (does not skip) without $WITHSAY_BIN."""
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the LangGraph Store tests (test 45)"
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
def store() -> FakeStore:
    return FakeStore()
