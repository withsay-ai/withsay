"""F04 (unlearn.md §21.3): a hold with a `guard_scope` stops the writers that declare that scope, and every writer that
declares none. The scope is declared by the host; it is not authenticated."""

from __future__ import annotations

import time
from collections.abc import AsyncIterator, Callable, Iterator
from datetime import datetime
from typing import Any

import pytest

from tests.graphiti.conftest import FakeGraphiti
from tests.langgraph_store.conftest import FakeStore
from tests.langgraph_store.test_versions import during_write
from tests.mem0.conftest import FakeMemory
from tests.pgvector.conftest import FakePg
from withsay import AsyncClient, Client, WithsayIncomplete
from withsay.graphiti import GraphitiConnector
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.mem0 import Mem0Connector
from withsay.pgvector import PgvectorConnector
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan

NS = ("memories", "u1")
NAMES = ["langgraph", "pgvector", "mem0", "graphiti"]
FACTS = {
    "tenant-a": "Globex gets the 15% loyalty discount on renewal.",
    "tenant-b": "Initech is billed quarterly in advance.",
    None: "The warehouse is closed on the first Monday of September.",
}
NO_SCOPES = "the daemon cannot scope holds"


@pytest.fixture
def scoped(client: Client) -> Client:
    if "hold_scope" not in client.capabilities():
        pytest.skip("this daemon has no hold_scope (unlearn.md §21.3)")
    return client


def _hold(client: Client, scope: str | None) -> str:
    text = FACTS[scope]
    subject = Subject(id=f"subject-{scope}", text=text, markers=[text], guard_scope=scope)
    return apply(client, plan(client, subject, [], recovery=True), []).id


@pytest.fixture
def pgs() -> Iterator[list[FakePg]]:
    opened: list[FakePg] = []
    yield opened
    for pg in opened:
        pg.db.close()


@pytest.fixture
async def aclient(daemon: Daemon) -> AsyncIterator[AsyncClient]:
    async with AsyncClient(daemon.endpoint) as c:
        yield c


def _build(name: str, client: Client, aclient: AsyncClient, pgs: list[FakePg], **kw: Any) -> tuple[Any, Any]:
    """A connector and `write(text)`, its guarded write."""
    if name == "langgraph":
        c: Any = LangGraphStoreConnector(
            FakeStore(), namespace=NS, text_key="text", session=None, client=client, **kw
        )

        async def write(text: str) -> None:
            c.put(NS, "new", {"text": text})

    elif name == "pgvector":
        pgs.append(FakePg())
        c = PgvectorConnector(
            pgs[-1], table="items", id_column="id", text_column="document", metadata_column="cmetadata",
            where=None, session=None, client=client, **kw,
        )  # fmt: skip

        async def write(text: str) -> None:
            c.check(text)

    elif name == "mem0":
        c = Mem0Connector(FakeMemory(), filters={"user_id": "u1"}, session=None, client=client, **kw)

        async def write(text: str) -> None:
            c.add(text, user_id="u1", infer=False)

    else:
        c = GraphitiConnector(FakeGraphiti(), group_ids=["g1"], session=None, client=aclient, **kw)

        async def write(text: str) -> None:
            await c.add_episode("e", text, "test", datetime(2026, 12, 13))

    return c, write


async def _refused(write: Callable[[str], Any], text: str) -> str | None:
    try:
        await write(text)
    except WithsayStruck as e:
        return e.withheld_id
    return None


@pytest.mark.parametrize("name", NAMES)
async def test_a_b_and_global_holds_through_two_scopes(
    name: str, scoped: Client, aclient: AsyncClient, pgs: list[FakePg]
) -> None:
    holds = {scope: _hold(scoped, scope) for scope in FACTS}
    for writer in ("tenant-a", "tenant-b", None):
        _, write = _build(name, scoped, aclient, pgs, guard_scope=writer)
        got = {scope: await _refused(write, text) for scope, text in FACTS.items()}
        # A scoped hold stops its own scope and every writer that declares none; a hold without a scope stops all.
        assert got == {s: (holds[s] if writer in (s, None) or s is None else None) for s in FACTS}, writer


@pytest.mark.parametrize("on_incomplete", ["stop", "proceed"])
@pytest.mark.parametrize("name", NAMES)
async def test_a_daemon_that_cannot_scope_holds(
    name: str,
    on_incomplete: str,
    scoped: Client,
    aclient: AsyncClient,
    pgs: list[FakePg],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    hold = _hold(scoped, "tenant-a")
    older = scoped.capabilities() - {"hold_scope"}

    async def capabilities() -> frozenset[str]:
        return older

    monkeypatch.setattr(scoped, "capabilities", lambda: older)
    monkeypatch.setattr(aclient, "capabilities", capabilities)
    _, write = _build(name, scoped, aclient, pgs, guard_scope="tenant-b", on_incomplete=on_incomplete)
    # The scan goes unscoped, which every hold matches: stricter than asked.
    assert await _refused(write, FACTS["tenant-a"]) == hold
    if on_incomplete == "stop":
        with pytest.raises(WithsayIncomplete, match=NO_SCOPES):
            await write("an unrelated note")
    else:
        await write("an unrelated note")


@pytest.mark.parametrize("name", NAMES)
@pytest.mark.parametrize("bad", ["", "x" * 129])
def test_a_scope_outside_the_daemons_bounds_is_refused_at_construction(
    name: str, bad: str, client: Client, daemon: Daemon, pgs: list[FakePg]
) -> None:
    # The daemon answers it `bad_request`, which a default connector would let through unchecked.
    with pytest.raises(ValueError, match="guard_scope"):
        _build(name, client, AsyncClient(daemon.endpoint), pgs, guard_scope=bad)


def test_the_subject_scope_is_sent_only_to_a_daemon_that_has_it(
    client: Client, monkeypatch: pytest.MonkeyPatch
) -> None:
    asked: list[Any] = []
    request = client.request

    def recording(op: str, params: Any) -> Any:
        if op == "unlearn_plan":
            asked.append(params["subject"].get("guard_scope"))
        return request(op, params)

    monkeypatch.setattr(client, "request", recording)
    subject = Subject(id="s", text=FACTS["tenant-a"], markers=[FACTS["tenant-a"]], guard_scope="tenant-a")
    monkeypatch.setattr(client, "capabilities", lambda: frozenset({"hold_scope"}))
    plan(client, subject, [])
    monkeypatch.setattr(client, "capabilities", lambda: frozenset())
    plan(client, subject, [])
    assert asked == ["tenant-a", None]


def test_a_reader_between_put_and_recheck_sees_the_value_and_the_recheck_raises(
    scoped: Client,
) -> None:
    store = FakeStore()
    c = LangGraphStoreConnector(
        store, namespace=NS, text_key="text", session=None, client=scoped, on_incomplete="stop",
        guard_scope="tenant-a",
    )  # fmt: skip
    text = FACTS["tenant-a"]
    read: list[Any] = []

    def reader_then_hold() -> None:
        read.append(store.value(NS, "k"))
        _hold(scoped, "tenant-a")  # moves the generation

    during_write(store, reader_then_hold)
    with pytest.raises(WithsayIncomplete, match=r"memories\.u1/k was written and needs review"):
        c.put(NS, "k", {"text": text})
    assert read == [{"text": text}]  # the documented window: detection, not prevention


def test_a_hold_of_another_scope_in_the_same_window_is_not_a_refusal(scoped: Client) -> None:
    store = FakeStore()
    c = LangGraphStoreConnector(
        store, namespace=NS, text_key="text", session=None, client=scoped, on_incomplete="stop",
        guard_scope="tenant-a",
    )  # fmt: skip
    during_write(store, lambda: _hold(scoped, "tenant-b"))
    c.put(NS, "k", {"text": FACTS["tenant-b"]})


def test_a_direct_store_write_is_found_at_the_next_locate(scoped: Client) -> None:
    store = FakeStore()
    c = LangGraphStoreConnector(
        store, namespace=NS, text_key="text", session=None, client=scoped, guard_scope="tenant-a"
    )
    hold = _hold(scoped, "tenant-a")
    started = time.monotonic()
    store.put(NS, "direct", {"text": FACTS["tenant-a"]})  # not the connector's `put`: nothing checks it
    subject = Subject(id="again", text=FACTS["tenant-a"], markers=[FACTS["tenant-a"]], guard_scope="tenant-a")
    found = plan(scoped, subject, [c]).acted
    print(f"a direct write was found by the next locate after {time.monotonic() - started:.3f} s ({hold})")
    assert [o["locator"] for o in found] == ["memories.u1/direct"]
    assert c.SUPPORT["write_interception"] == "fixture-only"
