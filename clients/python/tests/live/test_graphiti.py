"""The paired cases against Graphiti over a Neo4j database. Skipped with a stated reason unless
`WITHSAY_LIVE_GRAPHITI_URI`, `WITHSAY_LIVE_GRAPHITI_USER` and `WITHSAY_LIVE_GRAPHITI_PASSWORD` are set and
`graphiti_core` is importable. `tools/live-stores/compose.yml` starts a database for it. This repository's doubles
cannot carry its glue, so `WITHSAY_LIVE_DOUBLE=1` skips it.

What this module does not do: it calls no language model. Graphiti is built with an embedder that makes a fixed
vector from the text and a model client that raises if it is ever used, so `add_episode` is out of reach and the write
guard cases (`PairedWriteGuard`) are not run here. Every edge belongs to one random `group_id` and its nodes and edges
are deleted when the test ends. The write count is the number of statements the connector sent that carry the
`$edge_data` parameter of Graphiti's edge save; that is an assumption about the driver, to be confirmed by the first
run."""

from __future__ import annotations

import asyncio
import json
import os
import uuid
from collections.abc import Iterator
from datetime import datetime, timezone
from typing import Any

import pytest

from tests.live import support
from tests.live.paired import Paired
from tests.test_strike import Harness
from withsay import AsyncClient
from withsay.graphiti import GraphitiConnector
from withsay.testing import StubServer
from withsay.unlearn import Original

support.gate(
    "graphiti",
    env=("WITHSAY_LIVE_GRAPHITI_URI", "WITHSAY_LIVE_GRAPHITI_USER", "WITHSAY_LIVE_GRAPHITI_PASSWORD"),
    package="graphiti_core",
    double_ok=False,
)


class Counted:
    """The Graphiti driver, counting the statements that save an edge."""

    def __init__(self, driver: Any) -> None:
        self.inner = driver
        self.count = 0

    def __getattr__(self, name: str) -> Any:
        attr = getattr(self.inner, name)
        if name != "execute_query":
            return attr

        async def counted(query: Any, *args: Any, **kwargs: Any) -> Any:
            self.count += "$edge_data" in str(query)
            return await attr(query, *args, **kwargs)

        return counted


class Facade:
    """What the connector is given: the real edge namespace and embedder, the counted driver, no write methods."""

    def __init__(self, graphiti: Any, driver: Counted) -> None:
        self.edges, self.embedder, self.driver = graphiti.edges, graphiti.embedder, driver


class Sync:
    """The connector with every coroutine method run to completion on one event loop (a Neo4j driver keeps its loop)."""

    def __init__(self, conn: GraphitiConnector, loop: asyncio.AbstractEventLoop) -> None:
        self._conn, self._loop = conn, loop

    def __getattr__(self, name: str) -> Any:
        attr = getattr(self._conn, name)
        if not asyncio.iscoroutinefunction(attr):
            return attr
        return lambda *a, **k: self._loop.run_until_complete(attr(*a, **k))


def _stored(meta: dict[str, Any]) -> dict[str, Any]:
    """Graphiti keeps primitive attribute values only: a list is stored as the JSON text of it."""
    return {k: json.dumps(v) if isinstance(v, list) else v for k, v in meta.items()}


@pytest.fixture
def h(monkeypatch: pytest.MonkeyPatch) -> Iterator[Harness]:
    core = support.load("graphiti_core")
    embedder_base = support.load("graphiti_core.embedder.client").EmbedderClient
    llm_base = support.load("graphiti_core.llm_client.client").LLMClient
    llm_config = support.load("graphiti_core.llm_client.config").LLMConfig
    edges_mod, nodes_mod = support.load("graphiti_core.edges"), support.load("graphiti_core.nodes")

    class Embedder(embedder_base):  # type: ignore[misc,valid-type]
        async def create(self, input_data: Any) -> list[float]:
            text = input_data[0] if isinstance(input_data, list) else str(input_data)
            return [float(len(text)), float(sum(map(ord, text)) % 997)]

    class NoModel(llm_base):  # type: ignore[misc,valid-type]
        async def _generate_response(self, *args: Any, **kwargs: Any) -> Any:
            raise RuntimeError("this module calls no language model")

    # Graphiti builds an OpenAI reranker when none is given and that needs a key set to construct; it is never called.
    monkeypatch.setenv("OPENAI_API_KEY", os.environ.get("OPENAI_API_KEY", "not-used"))
    group = "withsay-live-" + uuid.uuid4().hex[:12]
    loop = asyncio.new_event_loop()
    graphiti = core.Graphiti(
        os.environ["WITHSAY_LIVE_GRAPHITI_URI"], os.environ["WITHSAY_LIVE_GRAPHITI_USER"],
        os.environ["WITHSAY_LIVE_GRAPHITI_PASSWORD"], llm_client=NoModel(llm_config()), embedder=Embedder(),
    )  # fmt: skip
    driver = Counted(graphiti.driver)
    now = datetime(2026, 1, 5, 9, 30, tzinfo=timezone.utc)

    async def seed_edge(text: str, meta: dict[str, Any]) -> str:
        a = nodes_mod.EntityNode(name="a-" + uuid.uuid4().hex[:6], group_id=group, labels=["Entity"], created_at=now)
        b = nodes_mod.EntityNode(name="b-" + uuid.uuid4().hex[:6], group_id=group, labels=["Entity"], created_at=now)
        edge = edges_mod.EntityEdge(
            group_id=group, source_node_uuid=a.uuid, target_node_uuid=b.uuid, created_at=now, name="CLAIMS",
            fact=text, episodes=[], attributes=_stored(meta),
        )  # fmt: skip
        await edge.generate_embedding(graphiti.embedder)
        for node in (a, b):
            await node.save(graphiti.driver)
        await edge.save(graphiti.driver)
        return str(edge.uuid)

    async def read_edge(uuid_: str) -> tuple[str, dict[str, Any]]:
        found = await graphiti.edges.entity.get_by_uuids([uuid_])
        assert found, f"edge {uuid_} is not in the graph"
        attrs = dict(found[0].attributes)
        if isinstance(attrs.get("withsay_corrections"), str):
            attrs["withsay_corrections"] = json.loads(attrs["withsay_corrections"])
        return found[0].fact, attrs

    try:
        with StubServer() as stub:
            client = AsyncClient(stub.endpoint)

            def make(**kw: Any) -> Sync:
                facade = Facade(graphiti, driver)
                return Sync(GraphitiConnector(facade, group_ids=[group], session=None, client=client, **kw), loop)

            def route_rows(rows: list[dict[str, Any]]) -> Any:
                from types import SimpleNamespace

                return lambda _q: [
                    SimpleNamespace(uuid=r["id"], fact=r["text"], attributes=r["metadata"]) for r in rows
                ]

            yield Harness(
                stub, make, lambda t, m: loop.run_until_complete(seed_edge(t, m)),
                lambda i: loop.run_until_complete(read_edge(i)), lambda i: i, Original, lambda: driver.count,
                lambda c, t: None, route_rows, drops_keys=True,
            )  # fmt: skip
    finally:
        loop.run_until_complete(graphiti.driver.execute_query("MATCH (n {group_id: $g}) DETACH DELETE n", g=group))
        loop.run_until_complete(graphiti.close())
        loop.close()


class TestGraphiti(Paired):
    pass
