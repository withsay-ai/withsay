"""Fakes of `graphiti_core.Graphiti` 0.32.1 and `EntityEdge`, as strict as the real ones (framework-apis/graphiti.md).

No database, no model, no `graphiti_core` import. The driver keeps one flat property map per edge, as Neo4j does:
`FakeEdge.save` **replaces** it (`SET e = $edge_data`) with the edge's fields plus its flattened attributes, so a
`None` embedding or a dropped attribute is stored as such. Listing returns fresh edges without `fact_embedding`.
"""

from __future__ import annotations

import itertools
import json
import os
from collections.abc import AsyncIterator, Callable, Iterator
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import pytest

from withsay import AsyncClient, Client, Erratum
from withsay.testing import Daemon, find_conformance

SESSION = "conformance"  # scenario 19's session

T0 = datetime(2026, 1, 5, 9, 30, tzinfo=timezone.utc)
FIELDS = ("uuid", "group_id", "source_node_uuid", "target_node_uuid", "created_at", "name", "fact", "fact_embedding",
          "episodes", "expired_at", "valid_at", "invalid_at", "reference_time")  # fmt: skip
SCALAR = (str, bool, int, float)


class FakeDriver:
    def __init__(self) -> None:
        self.props: dict[str, dict[str, Any]] = {}  # uuid -> the edge's stored property map
        self.saves: list[str] = []
        self.fail: set[str] = set()  # uuids whose save raises


class FakeEmbedder:
    def __init__(self) -> None:
        self.calls: list[list[str]] = []

    async def create(self, input_data: list[str]) -> list[float]:
        self.calls.append(list(input_data))
        return [float(len(input_data[0])), float(sum(map(ord, input_data[0])) % 997)]


@dataclass
class FakeEdge:
    """`EntityEdge`: every field of the notes, `generate_embedding` and `save` as in `edges.py`."""

    uuid: str
    group_id: str
    source_node_uuid: str
    target_node_uuid: str
    created_at: datetime
    name: str
    fact: str
    fact_embedding: list[float] | None = None
    episodes: list[str] = field(default_factory=list)
    expired_at: datetime | None = None
    valid_at: datetime | None = None
    invalid_at: datetime | None = None
    reference_time: datetime | None = None
    attributes: dict[str, Any] = field(default_factory=dict)

    async def generate_embedding(self, embedder: FakeEmbedder) -> list[float]:
        self.fact_embedding = await embedder.create(input_data=[self.fact.replace("\n", " ")])
        return self.fact_embedding

    async def save(self, driver: FakeDriver) -> None:
        driver.saves.append(self.uuid)
        if self.uuid in driver.fail:
            raise RuntimeError(f"Neo.ClientError.Transaction: edge {self.uuid} is locked")
        data = {k: _copy(getattr(self, k)) for k in FIELDS}
        for k, v in self.attributes.items():
            if not isinstance(v, SCALAR):
                raise TypeError(f"Property values can only be of primitive types; {k!r} is {type(v).__name__}")
            if k not in FIELDS:  # the model skips keys that collide with a built-in field
                data[k] = v
        driver.props[self.uuid] = data


class FakeEntityEdges:
    def __init__(self, driver: FakeDriver) -> None:
        self.driver = driver
        self.calls: list[tuple[list[str], int | None, str | None]] = []
        self.reads: list[list[str]] = []  # get_by_uuids calls
        self.on_list: Callable[[], None] = lambda: None

    async def get_by_group_ids(self, group_ids: list[str], limit: int | None = None,
                               uuid_cursor: str | None = None) -> list[FakeEdge]:  # fmt: skip
        self.calls.append((list(group_ids), limit, uuid_cursor))
        self.on_list()
        rows = [p for p in self.driver.props.values() if p["group_id"] in group_ids]
        rows = sorted((p for p in rows if uuid_cursor is None or p["uuid"] < uuid_cursor), key=lambda p: str(p["uuid"]))
        rows.reverse()  # Neo4j: ORDER BY e.uuid DESC
        return [_listed(p) for p in (rows if limit is None else rows[:limit])]

    async def get_by_uuids(self, uuids: list[str]) -> list[FakeEdge]:
        """`WHERE e.uuid IN $uuids`: fresh edges as listed, a missing uuid simply absent (no error)."""
        self.reads.append(list(uuids))
        return [_listed(self.driver.props[u]) for u in uuids if u in self.driver.props]

    async def save(self, *args: Any, **kwargs: Any) -> Any:
        raise AssertionError("graphiti.edges.entity.save drops reference_time; withsay must use edge.save")

    async def delete(self, *args: Any, **kwargs: Any) -> Any:
        raise AssertionError("withsay must never delete an edge")

    async def delete_by_uuids(self, *args: Any, **kwargs: Any) -> Any:
        raise AssertionError("withsay must never delete an edge")


class FakeEdgeNamespace:
    def __init__(self, entity: FakeEntityEdges) -> None:
        self.entity = entity


class FakeGraphiti:
    """`Graphiti`: driver, embedder, `edges.entity`, and the three write paths with their real signatures."""

    def __init__(self) -> None:
        self.driver = FakeDriver()
        self.embedder = FakeEmbedder()
        self.edges = FakeEdgeNamespace(FakeEntityEdges(self.driver))
        self.calls: list[tuple[str, tuple[Any, ...], dict[str, Any]]] = []
        self._ids = itertools.count(1)

    def seed(self, fact: str, *, group_id: str = "g1", uuid: str | None = None, **attributes: Any) -> FakeEdge:
        """Store an edge directly (not a recorded call), with every temporal field and an embedding set."""
        n = next(self._ids)
        edge = FakeEdge(
            uuid=uuid or f"e-{n:05d}", group_id=group_id, source_node_uuid=f"n-{n}a", target_node_uuid=f"n-{n}b",
            created_at=T0, name="CLAIMS", fact=fact, fact_embedding=[0.5, float(n)], episodes=[f"ep-{n}", "ep-0"],
            valid_at=T0, invalid_at=datetime(2026, 2, 1, tzinfo=timezone.utc),
            expired_at=datetime(2026, 2, 2, tzinfo=timezone.utc), reference_time=T0 - timedelta(days=1),
            attributes=dict(attributes),
        )  # fmt: skip
        data = {k: _copy(getattr(edge, k)) for k in FIELDS} | edge.attributes
        self.driver.props[edge.uuid] = data
        return edge

    # Verified parameters only (framework-apis/graphiti.md); the rest of the real keywords land in **kwargs.
    async def add_episode(self, name: str, episode_body: str, source_description: str, reference_time: datetime,
                          source: str = "message", group_id: str | None = None, uuid: str | None = None,
                          **kwargs: Any) -> dict[str, Any]:  # fmt: skip
        self.calls.append(("add_episode", (name, episode_body, source_description, reference_time),
                           {"source": source, "group_id": group_id, "uuid": uuid, **kwargs}))  # fmt: skip
        return {"episode": name}

    async def add_episode_bulk(self, bulk_episodes: list[Any], group_id: str | None = None,
                               **kwargs: Any) -> dict[str, Any]:  # fmt: skip
        self.calls.append(("add_episode_bulk", (bulk_episodes,), {"group_id": group_id, **kwargs}))
        return {"episodes": len(bulk_episodes)}

    async def add_triplet(self, source_node: Any, edge: Any, target_node: Any, episode: Any = None,
                          identity_properties: Any = None) -> dict[str, Any]:  # fmt: skip
        self.calls.append(("add_triplet", (source_node, edge, target_node),
                           {"episode": episode, "identity_properties": identity_properties}))  # fmt: skip
        return {"edges": [edge]}

    async def remove_episode(self, *args: Any, **kwargs: Any) -> Any:
        raise AssertionError("withsay must never remove an episode")

    def calls_to(self, name: str) -> list[tuple[tuple[Any, ...], dict[str, Any]]]:
        return [(a, k) for n, a, k in self.calls if n == name]


def _copy(v: Any) -> Any:
    return list(v) if isinstance(v, list) else v


def _listed(p: dict[str, Any]) -> FakeEdge:
    """What `get_by_group_ids` returns: a fresh edge, attributes = properties minus built-ins, no embedding."""
    kw = {k: _copy(p.get(k)) for k in FIELDS if k != "fact_embedding"}
    return FakeEdge(**kw, attributes={k: v for k, v in p.items() if k not in FIELDS})


def plant(client: Client) -> None:
    """Scenario 19's setup: a read-only trace and a refund claim, which leaves one active erratum."""
    spec = find_conformance(Path(__file__).parent)
    assert spec is not None, "spec/conformance not found"
    scenario = json.loads((spec / "scenarios" / "19-writeback-refused.json").read_text("utf-8"))
    for req in scenario["setup"]:
        client.request(req["op"], req["params"])
    assert len(client.errata(SESSION).items) == 1


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    """A real `withsay serve` in a temp root; fails (does not skip) without $WITHSAY_BIN."""
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the Graphiti tests (test 44)"
    with Daemon(binary) as d:
        yield d


@pytest.fixture
def client(daemon: Daemon) -> Iterator[Client]:
    with daemon.client() as c:
        yield c


@pytest.fixture
async def aclient(daemon: Daemon) -> AsyncIterator[AsyncClient]:
    async with AsyncClient(daemon.endpoint) as c:
        yield c


@pytest.fixture
def erratum(client: Client) -> Erratum:
    """The one active erratum scenario 19 leaves, in session `conformance`."""
    plant(client)
    return client.errata(SESSION).items[0]


@pytest.fixture
def graphiti() -> FakeGraphiti:
    return FakeGraphiti()
