"""F02 (unlearn.md §21.2), one item held twice, for each of the four store connectors against a real daemon: the second
withdrawal writes nothing, so the first placeholder stays and both release orders end with the original."""

from __future__ import annotations

import json
from collections.abc import AsyncIterator, Callable
from typing import Any

import pytest

from tests.recovery.test_f01_interrupted import FACT, NS, RIGS, aclient, make  # noqa: F401  (fixtures)
from withsay import AsyncClient, Client, WithsayError
from withsay.testing import Daemon
from withsay.unlearn import Pending, Subject, aapply, aplan, arestore

TAG = "globex-pricing@v1"
MARKERS = ["15% loyalty discount for Globex"]


def _tag(name: str, rig: Any) -> Callable[[], str]:
    """Record the source version on the item, so that a plan made after a hold still finds it (by tag), and return how
    to read its text."""
    if name == "langgraph":
        rig.store.put(NS, "k1", {"data": {"text": FACT}, "source_version": TAG})
        return lambda: str(rig.store.get(NS, "k1").value["data"]["text"])
    if name == "pgvector":
        rig.pg.db.execute("UPDATE items SET cmetadata = ? WHERE id = 'r1'", (json.dumps({"source_version": TAG}),))
        rig.pg.db.commit()
        return lambda: str(rig.pg.row("r1")["text"])
    if name == "mem0":
        rig.mem.rows[rig.id]["metadata"]["source_version"] = TAG
        return lambda: str(rig.mem.rows[rig.id]["memory"])
    rig.graphiti.driver.props[rig.id]["source_version"] = TAG
    return lambda: str(rig.graphiti.driver.props[rig.id]["fact"])


@pytest.fixture
async def guard(daemon: Daemon, aclient: AsyncClient) -> AsyncIterator[Client]:  # noqa: F811
    if "restore_coverage" not in await aclient.capabilities():
        pytest.skip("this daemon has no restore_coverage (unlearn.md §21.2)")
    with Client(daemon.endpoint) as c:
        yield c


def _connector(name: str, rig: Any, aclient: AsyncClient, guard: Client) -> Any:  # noqa: F811
    c = rig.connector(aclient)
    if name != "graphiti":
        c.client = guard
    return c


async def _hold(client: AsyncClient, c: Any, label: str) -> Any:
    subject = Subject(id=label, text=FACT, markers=MARKERS, tags=[TAG], scope="local")
    p = await aplan(client, subject, [c], recovery=True)
    assert [o["channel"] for o in p.acted] == [c.channel], p.occurrences
    return await aapply(client, p, [c])


async def _nothing_to_restore(client: AsyncClient, wid: str, c: Any) -> None:
    with pytest.raises(WithsayError, match="nothing to restore"):
        await arestore(client, wid, [c])


@pytest.mark.parametrize("order", ["first_hold_first", "second_hold_first"])
@pytest.mark.parametrize("name", RIGS)
async def test_both_release_orders(
    name: str, order: str, make: Callable[[str], Any], aclient: AsyncClient, guard: Client  # noqa: F811
) -> None:
    rig = make(name)
    text = _tag(name, rig)
    c = _connector(name, rig, aclient, guard)
    one = await _hold(aclient, c, "globex-pricing")
    assert one.status == "applied", one
    placeholder = text()

    two = await _hold(aclient, c, "globex-renewal")
    assert (two.status, two.acted, text()) == ("partly_applied", (), placeholder)
    assert [a["state"] for a in two.looked_at] == ["skipped"]
    assert [a["why"] for a in two.looked_at] == [f"already withheld by {one.id}"]

    if order == "first_hold_first":
        first = await arestore(aclient, one.id, [c])
        assert [a["by"] for a in first.still_withheld] == [[two.id]]
        assert (first.status, first.acted, text()) == ("released", (), placeholder)
    await _nothing_to_restore(aclient, two.id, c)  # it wrote nothing: ended with release_only
    released = await arestore(aclient, two.id, [c], release_only=True)
    assert (released.status, text()) == ("released", placeholder)

    again = await arestore(aclient, one.id, [c])
    assert (again.status, again.still_withheld, text()) == ("restored", (), FACT)


@pytest.mark.parametrize("name", RIGS)
async def test_without_restore_coverage_the_second_hold_overwrites(
    name: str, make: Callable[[str], Any], aclient: AsyncClient, guard: Client, monkeypatch: pytest.MonkeyPatch  # noqa: F811
) -> None:
    rig = make(name)
    text = _tag(name, rig)
    c = _connector(name, rig, aclient, guard)
    older = frozenset({"unlearn_reconcile"})
    if name == "graphiti":

        async def capabilities() -> frozenset[str]:
            return older

        monkeypatch.setattr(c.client, "capabilities", capabilities)
    else:
        monkeypatch.setattr(guard, "capabilities", lambda: older)
    one = await _hold(aclient, c, "globex-pricing")
    two = await _hold(aclient, c, "globex-renewal")
    assert (two.status, text()) == ("applied", f"[withheld {two.id} #{two.acted[0]['n']}]"), (one, two)


@pytest.mark.parametrize("name", RIGS)
async def test_its_own_placeholder_is_not_another_holds(
    name: str, make: Callable[[str], Any], aclient: AsyncClient, guard: Client  # noqa: F811
) -> None:
    rig = make(name)
    text = _tag(name, rig)
    c = _connector(name, rig, aclient, guard)
    one = await _hold(aclient, c, "globex-pricing")
    (done,) = one.acted
    action = Pending(
        n=done["n"], channel=c.channel, locator=c.locate().items[0].id if name != "graphiti" else rig.id,
        act="placeholder", placeholder=text(),
    )  # fmt: skip
    if name == "graphiti":
        await c.locate()
        out = await c.remove(action)
    else:
        out = c.remove(action)
    assert (out.state, out.why or "") != ("skipped", f"already withheld by {one.id}")
    assert out.state == "applied", out
