"""The harness of the LangGraph modules: one `BaseStore` (the in-memory one, the SQLite one, or the strict fake when
`WITHSAY_LIVE_DOUBLE=1`) behind the LangGraph Store connector. The text is at `text`; the rest of the value is the
fixtures' metadata."""

from __future__ import annotations

import uuid
from collections.abc import Iterator
from types import SimpleNamespace
from typing import Any

from tests.live.support import Counting
from tests.test_strike import Harness
from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector, _loc
from withsay.testing import StubServer
from withsay.unlearn import Original


def harness(store: Any) -> Iterator[Harness]:
    """A `Harness` over `store`; the connector's `put` calls are counted, the seeding and reading are not."""
    ns = ("memories", "live-" + uuid.uuid4().hex[:12])
    counted = Counting(store, ("put",))
    keys = iter(f"k{n}" for n in range(1, 1000))
    with StubServer() as stub, Client(stub.endpoint) as client:

        def make(**kw: Any) -> LangGraphStoreConnector:
            return LangGraphStoreConnector(counted, namespace=ns, text_key="text", session=None, client=client, **kw)

        def seed(text: str, meta: dict[str, Any]) -> str:
            key = next(keys)
            store.put(ns, key, {**meta, "text": text})
            return key

        def read(key: str) -> tuple[str, dict[str, Any]]:
            item = store.get(ns, key)
            assert item is not None, f"item {key} is not in the store"
            value = dict(item.value)
            return value.pop("text"), value

        def route_rows(rows: list[dict[str, Any]]) -> Any:
            return lambda _q: [
                SimpleNamespace(namespace=ns, key=r["id"], value={**r["metadata"], "text": r["text"]}) for r in rows
            ]

        yield Harness(
            stub, make, seed, read, lambda k: _loc(ns, k), lambda t, m: Original(t, {**m, "text": t}),
            lambda: counted.count, lambda c, t: c.put(ns, "new", {"text": t}), route_rows, drops_keys=True,
        )  # fmt: skip
