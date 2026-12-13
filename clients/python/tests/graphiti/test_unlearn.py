"""T18 (unlearn.md §16) for the Graphiti connector, against the strict fakes and an in-process `StubServer`
(no daemon, no database, no network)."""

from __future__ import annotations

from types import SimpleNamespace
from typing import TYPE_CHECKING, Any

import pytest

from withsay import AsyncClient
from withsay.graphiti import META_WITHHELD, GraphitiConnector, WithsayStruck
from withsay.testing import StubServer
from withsay.unlearn import Original, Pending

if TYPE_CHECKING:
    from tests.graphiti.conftest import FakeGraphiti

FACT = "Globex gets the 15% loyalty discount."
PH = "[withheld W-0042 #1]"


def pending(locator: str, act: str = "placeholder") -> Pending:
    return Pending(1, "store:graphiti:g1", locator, act, placeholder=PH, pre_hs="h")


def conn(graphiti: Any, **kw: Any) -> GraphitiConnector:
    return GraphitiConnector(graphiti, group_ids=["g1"], session=None, **kw)


def test_channel_and_modes(graphiti: FakeGraphiti) -> None:
    c = conn(graphiti)
    assert (c.channel, c.can) == ("store:graphiti:g1", ("placeholder",))


def test_not_reached_is_declared(graphiti: FakeGraphiti) -> None:
    assert any("episodes" in n for n in conn(graphiti).not_reached)


async def test_locate_honours_limit_and_carries_the_attributes(graphiti: FakeGraphiti) -> None:
    for i in range(5):
        graphiti.seed(f"fact number {i}", rank=i)
    graphiti.seed("other group", group_id="g2")
    cut = await conn(graphiti, limit=3).locate()
    assert len(cut.items) == 3 and cut.complete is False
    full = await conn(graphiti, limit=50).locate()
    assert len(full.items) == 5 and full.complete is True
    assert {(i.text, i.metadata["rank"]) for i in full.items} == {(f"fact number {i}", i) for i in range(5)}


async def test_locate_fills_source_version_from_the_edge_attribute(graphiti: FakeGraphiti) -> None:
    graphiti.seed("tagged", source_version="v-7")
    graphiti.seed("untagged", rank=1)
    graphiti.seed("not a string", source_version=7)
    found = {i.text: i.source_version for i in (await conn(graphiti).locate()).items}
    assert found == {"tagged": "v-7", "untagged": None, "not a string": None}


async def test_remove_rewrites_the_fact_re_embeds_and_keeps_the_edge(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT, source="chat")
    other = graphiti.seed("Lives in Lisbon.")
    before = dict(graphiti.driver.props[other.uuid])
    c = conn(graphiti)
    await c.locate()
    out = await c.remove(pending(edge.uuid))
    assert (out.state, out.readback, out.why) == ("applied", PH, None)
    stored = graphiti.driver.props[edge.uuid]
    assert stored["fact"] == PH and stored[META_WITHHELD] == "W-0042#1" and stored["source"] == "chat"
    assert stored["fact_embedding"] == await graphiti.embedder.create([PH])
    # temporal fields are left as read: the edge is not expired or invalidated
    assert stored["invalid_at"] == edge.invalid_at and stored["valid_at"] == edge.valid_at
    assert graphiti.driver.props[other.uuid] == before


async def test_remove_is_compare_and_set(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT)
    c = conn(graphiti)
    await c.locate()
    graphiti.driver.props[edge.uuid]["fact"] = FACT + " Edited."
    out = await c.remove(pending(edge.uuid))
    assert (out.state, out.why) == ("skipped", "changed") and graphiti.driver.saves == []
    assert (await c.remove(pending("e-missing"))).state == "skipped"


async def test_remove_is_skipped_when_the_edge_moves_during_the_embedding(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT)
    c = conn(graphiti)
    await c.locate()
    create = graphiti.embedder.create

    async def racing(input_data: list[str]) -> list[float]:
        graphiti.driver.props[edge.uuid]["name"] = "CHANGED"
        return await create(input_data)

    graphiti.embedder.create = racing  # type: ignore[method-assign]
    out = await c.remove(pending(edge.uuid))
    assert (out.state, out.why) == ("skipped", "changed") and graphiti.driver.saves == []


async def test_a_failing_save_is_reported(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT)
    c = conn(graphiti)
    await c.locate()
    graphiti.driver.fail.add(edge.uuid)
    out = await c.remove(pending(edge.uuid))
    assert out.state == "unknown" and "locked" in (out.why or "")  # the save may have landed (§21.1)
    assert graphiti.driver.props[edge.uuid]["fact"] == FACT


async def test_delete_is_refused_and_nothing_is_written(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT)
    c = conn(graphiti)
    await c.locate()
    out = await c.remove(pending(edge.uuid, "delete"))
    assert (out.state, out.why) == ("skipped", "this store does not offer delete")
    assert graphiti.driver.saves == [] and graphiti.driver.props[edge.uuid]["fact"] == FACT
    assert (await c.restore(pending(edge.uuid, "delete"), Original(FACT, {}))).state == "not_restored"


async def test_restore_returns_fact_attributes_and_embedding_exactly(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT, source="chat", n=3)
    c = conn(graphiti)
    scan = await c.locate()
    original = Original(scan.items[0].text, scan.items[0].metadata)
    await c.remove(pending(edge.uuid))
    out = await conn(graphiti).restore(pending(edge.uuid), original)  # a new process: nothing was located
    assert (out.state, out.readback) == ("restored", FACT)
    stored = graphiti.driver.props[edge.uuid]
    assert stored["fact"] == FACT and stored["source"] == "chat" and stored["n"] == 3 and META_WITHHELD not in stored
    assert stored["fact_embedding"] == await graphiti.embedder.create([FACT])


async def test_restore_is_refused_when_the_edge_changed(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(FACT)
    c = conn(graphiti)
    await c.locate()
    await c.remove(pending(edge.uuid))
    graphiti.driver.props[edge.uuid]["fact"] = "Rewritten since."
    saves = len(graphiti.driver.saves)
    out = await c.restore(pending(edge.uuid), Original(FACT, {}))
    assert (out.state, out.why) == ("not_restored", "changed since it was withheld")
    assert len(graphiti.driver.saves) == saves


async def test_restore_will_not_touch_an_edge_outside_the_groups(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(PH, group_id="g2")
    out = await conn(graphiti).restore(pending(edge.uuid), Original(FACT, {}))
    assert out.state == "not_restored" and graphiti.driver.saves == []


async def test_reprobe_is_a_retrieval_route_that_never_claims_to_be_complete(graphiti: FakeGraphiti) -> None:
    edge = graphiti.seed(PH)

    async def search(q: str) -> list[Any]:
        return [edge]

    route = await conn(graphiti, search=search).reprobe(["Globex"])
    assert route == {
        "kind": "retrieval",
        "name": "store:graphiti:g1",
        "queries": ["Globex"],
        "items": [{"id": edge.uuid, "text": PH}],
        "complete": False,
    }


async def test_add_triplet_refuses_withheld_content(graphiti: FakeGraphiti) -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 0, "id": "W-0042", "marker": 0, "range": [0, 12]}]})
        async with AsyncClient(stub.endpoint) as client:
            c = conn(graphiti, client=client)
            edge = SimpleNamespace(fact="repeats the memo")
            with pytest.raises(WithsayStruck) as exc:
                await c.add_triplet("a", edge, "b")
            assert exc.value.withheld_id == "W-0042" and graphiti.calls_to("add_triplet") == []
            assert stub.ops("unlearn_scan")[0]["site"] == "write_back"  # signed as a refused write, not an answer
            stub.on("unlearn_scan", {"hits": []})
            await c.add_triplet("a", edge, "b")
            assert len(graphiti.calls_to("add_triplet")) == 1
