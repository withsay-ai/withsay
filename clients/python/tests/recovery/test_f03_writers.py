"""F03 (frameworks.md §21.1): what each store connector says about other writers, how a lost race is counted, and a
delete whose key another writer creates again."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from typing import Any

import pytest

from tests.recovery.test_f01_interrupted import (  # noqa: F401  (fixtures)
    EDIT,
    FACT,
    NS,
    RIGS,
    SUBJECT,
    Stop,
    _interrupted_apply,
    aclient,
    make,
)
from withsay import AsyncClient, Client
from withsay.graphiti import GraphitiConnector
from withsay.mem0 import Mem0Connector
from withsay.testing import StubServer
from withsay.unlearn import Subject, aapply, aplan, arestore

NO_PRECONDITION = "this store offers no atomic precondition; use a controlled writer"
RECREATED = "recreated by another writer after the delete"
REPLAN = "1 item(s) changed since they were read; plan again"
WRITERS = {
    "langgraph": "single-writer-assumed",
    "pgvector": "conditional",
    "mem0": "single-writer-assumed",
    "graphiti": "single-writer-assumed",
}


def _edit_before(c: Any, method: str, rig: Any) -> None:
    """Another writer commits after the connector located the item and before `method` writes."""
    call = getattr(c, method)
    if isinstance(c, GraphitiConnector):

        async def raced(*args: Any) -> Any:
            rig.edit()
            return await call(*args)

    else:

        def raced(*args: Any) -> Any:  # type: ignore[misc]
            rig.edit()
            return call(*args)

    setattr(c, method, raced)


@pytest.mark.parametrize("name", RIGS)
async def test_every_connector_says_what_it_assumes_about_writers(
    name: str, make: Callable[[str], Any], aclient: AsyncClient  # noqa: F811
) -> None:
    c = make(name).connector(aclient)
    assert c.SUPPORT["writers"] == WRITERS[name]


@pytest.mark.parametrize("name", RIGS)
async def test_a_lost_race_is_counted_and_asks_for_a_new_plan(
    name: str, make: Callable[[str], Any], aclient: AsyncClient  # noqa: F811
) -> None:
    rig = make(name)
    c = rig.connector(aclient)
    p = await aplan(aclient, SUBJECT, [c], recovery=True)
    _edit_before(c, "remove", rig)
    applied = await aapply(aclient, p, [c])
    assert (dict(applied.conflicts), applied.replan) == ({"remove": 1}, REPLAN), applied


@pytest.mark.parametrize("name", RIGS)
async def test_a_restore_that_lost_a_race_is_counted(
    name: str, make: Callable[[str], Any], aclient: AsyncClient  # noqa: F811
) -> None:
    rig = make(name)
    c = rig.connector(aclient)
    p = await aplan(aclient, SUBJECT, [c], recovery=True)
    applied = await aapply(aclient, p, [c])
    assert (applied.status, dict(applied.conflicts), applied.replan) == ("applied", {}, None)
    _edit_before(c, "restore", rig)
    restored = await arestore(aclient, applied.id, [c])
    assert (dict(restored.conflicts), restored.replan) == ({"restore": 1}, REPLAN), restored


@pytest.mark.parametrize("name", RIGS)
async def test_an_edit_found_on_resume_or_reconcile_is_counted(
    name: str, make: Callable[[str], Any], aclient: AsyncClient  # noqa: F811
) -> None:
    rig = make(name)
    p = await _interrupted_apply(aclient, rig, "before_dispatch", "placeholder")
    rig.edit()
    again = await aapply(aclient, p, [rig.connector(aclient)], resume=True)
    assert (dict(again.conflicts), again.replan) == ({"remove": 1}, REPLAN), again


@pytest.mark.parametrize("sent", [True, False], ids=["daemon", "older_daemon"])
@pytest.mark.parametrize("name", RIGS)
async def test_the_plan_carries_what_the_connector_says(
    name: str, sent: bool, make: Callable[[str], Any], aclient: AsyncClient, monkeypatch: pytest.MonkeyPatch  # noqa: F811
) -> None:
    if "channel_support" not in await aclient.capabilities():
        pytest.skip("this daemon has no channel_support (frameworks.md §21.1)")
    c = make(name).connector(aclient)
    if not sent:

        async def capabilities() -> frozenset[str]:
            return frozenset()

        monkeypatch.setattr(aclient, "capabilities", capabilities)
    asked: list[Any] = []
    request = aclient.request

    async def recording(op: str, params: Any) -> Any:
        asked.extend(params["channels"] if op == "unlearn_plan" else ())
        return await request(op, params)

    monkeypatch.setattr(aclient, "request", recording)
    p = await aplan(aclient, SUBJECT, [c])
    assert [ch.get("support") for ch in asked] == [dict(c.SUPPORT) if sent else None]
    assert [ch["support"] for ch in p.raw.get("channels") or ()] == ([dict(c.SUPPORT)] if sent else [])


def _single(name: str, rig: Any, client: AsyncClient, **kw: Any) -> Any:
    if name == "mem0":
        return Mem0Connector(rig.mem, filters={"user_id": "u1"}, session=None, **kw)
    return GraphitiConnector(rig.graphiti, group_ids=["g1"], session=None, client=client, **kw)


@pytest.mark.parametrize("name", ["mem0", "graphiti"])
async def test_without_a_single_writer_nothing_is_written(
    name: str, make: Callable[[str], Any], aclient: AsyncClient  # noqa: F811
) -> None:
    rig = make(name)
    before = rig.state()
    refusing = _single(name, rig, aclient, single_writer=False)
    assert refusing.SUPPORT["writers"] == "refused"
    applied = await aapply(aclient, await aplan(aclient, SUBJECT, [refusing], recovery=True), [refusing])
    assert [(a["state"], a.get("why")) for a in applied.looked_at] == [("skipped", NO_PRECONDITION)], applied
    assert rig.state() == before

    writing = _single(name, rig, aclient)
    subject = Subject(id="again", text=FACT, markers=["15% loyalty discount for Globex"])
    held = await aapply(aclient, await aplan(aclient, subject, [writing], recovery=True), [writing])
    assert held.status == "applied"
    withheld = rig.state()
    await arestore(aclient, applied.id, [], release_only=True)  # the refused hold still covers the same text
    restored = await arestore(aclient, held.id, [refusing])
    assert [(a["state"], a["why"]) for a in restored.looked_at] == [("not_restored", NO_PRECONDITION)]
    assert rig.state() == withheld


@pytest.mark.parametrize("name", ["pgvector", "mem0", "langgraph"])
async def test_a_key_created_again_after_the_delete(
    name: str, make: Callable[[str], Any], aclient: AsyncClient, monkeypatch: pytest.MonkeyPatch  # noqa: F811
) -> None:
    """Only a conditional delete that reported success is still `applied` (pgvector's matched row). Without a
    precondition the item found afterwards may be the one that was never deleted: `unknown`."""
    rig = make(name)
    c = rig.connector(aclient)
    c.mode = "delete"
    p = await aplan(aclient, SUBJECT, [c], recovery=True)
    if name == "pgvector":
        delete = c._delete

        def recreated(row: Any) -> Any:
            reason = delete(row)
            rig.pg.seed("r1", EDIT, {"source": "editor"})
            return reason

        monkeypatch.setattr(c, "_delete", recreated)
    elif name == "mem0":
        monkeypatch.setattr(rig.mem, "delete", lambda *a, **k: None)
    else:
        delete = rig.store.delete

        def put_again(namespace: Any, key: str) -> None:
            delete(namespace, key)
            rig.store.put(NS, key, {"data": {"text": EDIT}})

        monkeypatch.setattr(rig.store, "delete", put_again)
    applied = await aapply(aclient, p, [c])
    (action,) = (*applied.acted, *applied.looked_at)
    if name == "pgvector":
        assert (action["state"], action["why"], applied.status) == ("applied", RECREATED, "applied")
        assert rig.pg.row("r1")["text"] == EDIT
    else:
        assert action["state"] == "unknown", applied


@pytest.fixture
def stubbed() -> Iterator[StubServer]:
    with StubServer() as stub:
        stub.add_erratum(FACT)
        yield stub


def _edit_after_scan(c: Any, rig: Any) -> None:
    """Another writer commits after `strike` or `undo` has read the items and before it writes."""
    scan = c._scan
    if isinstance(c, GraphitiConnector):

        async def raced() -> Any:
            found = await scan()
            rig.edit()
            return found

    else:

        def raced() -> Any:  # type: ignore[misc]
            found = scan()
            rig.edit()
            return found

    c._scan = raced


# Mem0 writes without reading again, so its `strike` cannot see a race; its `undo` sees only that a memory was edited.
@pytest.mark.parametrize(
    ("name", "op"), [(n, op) for n in RIGS for op in ("strike", "undo") if (n, op) != ("mem0", "strike")]
)
async def test_a_strike_or_undo_of_a_changed_item_is_counted(
    name: str, op: str, make: Callable[[str], Any], stubbed: StubServer  # noqa: F811
) -> None:
    rig = make(name)
    async with AsyncClient(stubbed.endpoint) as aclient_:
        with Client(stubbed.endpoint) as client:
            c = rig.connector(aclient_)
            if name != "graphiti":
                c.client = client

            async def call(f: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
                out = f(*args, **kwargs)
                return await out if name == "graphiti" else out

            if op == "undo":
                done = await call(c.strike, apply=True)
                assert (dict(done.conflicts), done.replan) == ({}, None) and done.changes[0].applied, done
            if name == "mem0":
                rig.edit()
            else:
                _edit_after_scan(c, rig)
            lost = await (call(c.strike, apply=True) if op == "strike" else call(c.undo, "E-0001"))
    assert (dict(lost.conflicts), lost.replan) == ({op: 1}, REPLAN), lost
