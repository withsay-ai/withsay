"""The harness of the Mem0 modules: `mem0.Memory` (OSS) or `mem0.MemoryClient` (platform) behind the Mem0 connector.

Every memory a module makes belongs to one throwaway user id and is deleted when the test ends. Memories are added
with `infer=False`, so Mem0's own model does not rewrite the text the case plants."""

from __future__ import annotations

import uuid
from collections.abc import Iterator
from typing import Any

from tests.live.support import Counting, is_double, settle
from tests.test_strike import Harness
from withsay import Client
from withsay.mem0 import Mem0Connector
from withsay.testing import StubServer
from withsay.unlearn import Original


def _results(res: Any) -> list[dict[str, Any]]:
    rows = res.get("results") if isinstance(res, dict) else res
    return [r for r in rows or [] if isinstance(r, dict)]


def harness(raw: Any, *, platform: bool) -> Iterator[Harness]:
    """A `Harness` over `raw`; the connector's `update` and `add` calls are counted, the glue's are not."""
    user = "withsay-live-" + uuid.uuid4().hex[:12]
    counted = Counting(raw, ("update", "add"))
    made: list[str] = []

    def stored(text: str) -> str | None:
        return next(
            (r["id"] for r in _results(raw.get_all(filters={"user_id": user})) if r.get("memory") == text), None
        )

    with StubServer() as stub, Client(stub.endpoint) as client:

        def make(**kw: Any) -> Mem0Connector:
            return Mem0Connector(
                counted, filters={"user_id": user}, session=None, client=client, platform=platform, **kw
            )

        def seed(text: str, meta: dict[str, Any]) -> str:
            res = raw.add([{"role": "user", "content": text}], user_id=user, metadata=meta or None, infer=False)
            if platform:  # a hosted platform may apply the write after it replies
                settle(lambda: stored(text) is not None, "the seeded memory")
            memory_id = next((str(r["id"]) for r in _results(res) if r.get("id")), None) or stored(text)
            assert memory_id is not None, f"no id for the seeded memory: {res!r}"
            made.append(memory_id)
            return memory_id

        def read(memory_id: str) -> tuple[str, dict[str, Any]]:
            row = raw.get(memory_id)
            assert row is not None, f"memory {memory_id} is not in the store"
            return row["memory"], dict(row.get("metadata") or {})

        def route_rows(rows: list[dict[str, Any]]) -> Any:
            return lambda _q: [{"id": r["id"], "memory": r["text"], "metadata": r["metadata"]} for r in rows]

        try:
            yield Harness(
                stub, make, seed, read, lambda i: i, Original, lambda: counted.count,
                lambda c, t: c.add([{"role": "user", "content": t}], user_id=user, infer=False), route_rows,
                drops_keys=platform,
            )  # fmt: skip
        finally:
            if not is_double():
                for r in _results(raw.get_all(filters={"user_id": user})):
                    raw.delete(r["id"])
