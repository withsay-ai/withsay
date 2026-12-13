"""F03 (framework review p.8): the four overlapping writes against the default connector, which has no
`compare_and_set` (limit 7 of `withsay.langgraph_store`, frameworks.md §20.3). The first tests pin today's documented
window; the last states the exit criterion for the advertised configuration (`enforced`, §21.1)."""

from __future__ import annotations

import pytest

from tests.langgraph_store import test_overlap
from tests.langgraph_store.test_overlap import (
    CONFLICT,
    KEY,
    NEWER,
    NS,
    OLD,
    OVERLAPS,
    PH,
    BarrierStore,
    commit_newer,
    conn,
    pending,
    run,
)
from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector

barrier, client = test_overlap.barrier, test_overlap.client  # its fixtures


@pytest.mark.parametrize(("op", "act"), OVERLAPS)
def test_today_the_default_connector_loses_the_newer_edit(
    barrier: BarrierStore, client: Client, op: str, act: str
) -> None:
    c = conn(barrier, client, cas=False)
    c.locate()
    if op == "restore":
        assert c.remove(pending(act)).state == "applied"
    barrier.direct.clear()
    barrier.arm(NS, "k1", lambda: commit_newer(barrier))  # asserts that the second writer committed
    out = run(c, op, act)
    assert out.state == ("applied" if op == "remove" else "restored")
    left = barrier.inner.data.get(KEY)
    if (op, act) == ("remove", "delete"):
        assert left is None
    elif op == "remove":
        assert left is not None and left.value["text"] == PH and left.value["source"] == OLD["source"]
    else:
        assert left is not None and left.value == OLD
    assert barrier.direct == ["delete" if (op, act) == ("remove", "delete") else "put"]
    assert c.SUPPORT["conditional_mutation"] == "unsupported"


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_control_without_an_overlap_the_default_connector_removes_and_restores(
    barrier: BarrierStore, client: Client, act: str
) -> None:
    c = conn(barrier, client, cas=False)
    c.locate()
    assert c.remove(pending(act)).state == "applied"
    assert run(c, "restore", act).state == "restored"
    assert barrier.inner.data[KEY].value == OLD


def enforced(barrier: BarrierStore, client: Client) -> LangGraphStoreConnector:
    return LangGraphStoreConnector.enforced(
        barrier, compare_and_set=barrier.compare_and_set, namespace=NS, text_key="text", session=None, client=client
    )


def test_an_enforced_connector_needs_compare_and_set(barrier: BarrierStore, client: Client) -> None:
    with pytest.raises(ValueError, match="an enforced connector needs compare_and_set"):
        LangGraphStoreConnector.enforced(
            barrier, compare_and_set=None, namespace=NS, text_key="text", session=None, client=client  # type: ignore[arg-type]
        )
    c = enforced(barrier, client)
    assert (c.strict, c.on_incomplete) == (True, "stop")
    assert (c.SUPPORT["writers"], c.SUPPORT["conditional_mutation"]) == ("conditional", "enforced")
    # `compare_and_set` alone is enough for the writers claim; without it one writer is assumed.
    assert conn(barrier, client).SUPPORT["writers"] == "conditional"
    assert conn(barrier, client, cas=False).SUPPORT["writers"] == "single-writer-assumed"


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_without_an_overlap_an_enforced_connector_removes_and_restores(
    barrier: BarrierStore, client: Client, act: str
) -> None:
    c = enforced(barrier, client)
    c.locate()
    assert c.remove(pending(act)).state == "applied"
    assert run(c, "restore", act).state == "restored"
    assert barrier.inner.data[KEY].value == OLD
    assert barrier.direct == []


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_delete_then_recreate_with_equal_text_is_a_conflict(barrier: BarrierStore, client: Client, act: str) -> None:
    c = enforced(barrier, client)
    c.locate()

    def recreate() -> None:
        barrier.inner.delete(NS, "k1")
        barrier.inner.put(NS, "k1", dict(OLD))

    barrier.arm(NS, "k1", recreate)
    out = c.remove(pending(act))
    assert (out.state, out.why) == ("skipped", CONFLICT)
    assert barrier.inner.data[KEY].value == OLD and barrier.direct == []


@pytest.mark.parametrize(("op", "act"), OVERLAPS)
def test_the_advertised_configuration_preserves_the_newer_edit(
    barrier: BarrierStore, client: Client, op: str, act: str
) -> None:
    c = enforced(barrier, client)
    c.locate()
    if op == "restore":
        assert c.remove(pending(act)).state == "applied"
    barrier.arm(NS, "k1", lambda: commit_newer(barrier))
    out = run(c, op, act)
    assert (out.state, out.why) == ("skipped" if op == "remove" else "not_restored", CONFLICT)
    assert barrier.inner.data[KEY].value == NEWER
    assert barrier.direct == []
