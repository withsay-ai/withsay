"""F01 (unlearn.md §21.1): an apply or restore is interrupted, for each of the four store connectors, against a real
daemon. The four interruption points: before dispatch, after the connector commit (the reply is lost), before the
report, after the report was saved."""

from __future__ import annotations

import copy
import inspect
from collections.abc import AsyncIterator, Callable, Iterator
from typing import Any

import pytest

from tests.graphiti.conftest import FakeEdge, FakeGraphiti
from tests.langgraph_store.conftest import FakeStore
from tests.mem0.conftest import FakeMemory
from tests.pgvector.conftest import VECTOR, FakePg
from withsay import AsyncClient, Client, WithsayError
from withsay.graphiti import GraphitiConnector
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.mem0 import Mem0Connector
from withsay.pgvector import PgvectorConnector
from withsay.testing import Daemon, StubServer
from withsay.unlearn import (
    Original,
    Outcome,
    Pending,
    Plan,
    Subject,
    aapply,
    aplan,
    apply,
    areconcile,
    arestore,
    ashow,
    reconcile,
    restore,
)

NS = ("memories", "u1")
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
EDIT = "An editor rewrote this note while the client was down."
SUBJECT = Subject(id="globex-pricing", text=FACT, markers=["15% loyalty discount for Globex"])


class LangGraphRig:
    def __init__(self, store: Any) -> None:
        self.store = store
        store.allow_delete = True
        store.put(NS, "k1", {"data": {"text": FACT}, "source": "chat"})

    def connector(self, client: AsyncClient) -> Any:
        return LangGraphStoreConnector(self.store, namespace=NS, text_key="data.text", session=None)

    def state(self) -> Any:
        item = self.store.get(NS, "k1")
        return None if item is None else copy.deepcopy(item.value)

    def edit(self) -> None:
        self.store.put(NS, "k1", {"data": {"text": EDIT}, "source": "chat"})


class PgRig:
    def __init__(self, pg: FakePg) -> None:
        self.pg = pg
        pg.allow_vector = True
        pg.seed("r1", FACT, {"source": "chat"})
        pg.db.execute(f"UPDATE items SET {VECTOR} = ? WHERE id = ?", ("[0.5,1.5]", "r1"))
        pg.db.commit()

    def connector(self, client: AsyncClient) -> Any:
        return PgvectorConnector(
            self.pg, table="items", id_column="id", text_column="document", metadata_column="cmetadata",
            where={"collection_id": "c1"}, session=None, vector_column=VECTOR,
        )  # fmt: skip

    def state(self) -> Any:
        if self.pg.db.execute("SELECT 1 FROM items WHERE id = 'r1'").fetchone() is None:
            return None
        row = self.pg.row("r1")
        vector = row["vector"].decode() if isinstance(row["vector"], bytes) else row["vector"]
        del row["tenant"]  # a column the connector does not know is not re-inserted after a delete (its limit)
        return {**row, "vector": vector}

    def edit(self) -> None:
        self.pg.db.execute("UPDATE items SET document = ? WHERE id = 'r1'", (EDIT,))
        self.pg.db.commit()


class Mem0Rig:
    def __init__(self) -> None:
        self.mem = FakeMemory()
        self.mem.allow_delete = True
        self.id = self.mem.seed(FACT, {"source": "chat"})

    def connector(self, client: AsyncClient) -> Any:
        return Mem0Connector(self.mem, filters={"user_id": "u1"}, session=None)

    def state(self) -> Any:
        if not self.mem.rows:
            return None
        (row,) = self.mem.rows.values()
        # OSS `update` merges metadata and cannot drop a key: the flag stays after a restore.
        return (row["memory"], {k: v for k, v in row["metadata"].items() if not k.startswith("withsay_")})

    def edit(self) -> None:
        self.mem.rows[self.id]["memory"] = EDIT


class GraphitiRig:
    def __init__(self) -> None:
        self.graphiti = FakeGraphiti()
        self.id = self.graphiti.seed(FACT, source="chat").uuid

    def connector(self, client: AsyncClient) -> Any:
        return GraphitiConnector(self.graphiti, group_ids=["g1"], session=None, client=client)

    def state(self) -> Any:
        return {k: v for k, v in self.graphiti.driver.props[self.id].items() if k != "fact_embedding"}

    def edit(self) -> None:
        self.graphiti.driver.props[self.id]["fact"] = EDIT


RIGS = ["langgraph", "pgvector", "mem0", "graphiti"]
WITH_DELETE = ["langgraph", "pgvector", "mem0"]


@pytest.fixture
def make() -> Iterator[Callable[[str], Any]]:
    opened: list[FakePg] = []

    def build(name: str) -> Any:
        if name == "langgraph":
            return LangGraphRig(FakeStore())
        if name == "pgvector":
            opened.append(FakePg())
            return PgRig(opened[-1])
        return Mem0Rig() if name == "mem0" else GraphitiRig()

    yield build
    for pg in opened:
        pg.db.close()


@pytest.fixture
async def aclient(daemon: Daemon) -> AsyncIterator[AsyncClient]:
    async with AsyncClient(daemon.endpoint) as c:
        if "unlearn_reconcile" not in await c.capabilities():
            pytest.skip("this daemon has no unlearn_reconcile (unlearn.md §21.1)")
        yield c


class Stop(BaseException):
    """The process stopped. Not an `Exception`: the SDK must not turn it into an outcome."""


async def _interrupted_apply(client: AsyncClient, rig: Any, at: str, act: str) -> Plan:
    """Plan, then an apply that stops at `at`."""
    c = rig.connector(client)
    if act == "delete":
        c.mode = "delete"
    p = await aplan(client, SUBJECT, [c], recovery=True)
    request = client.request

    async def stopping(op: str, params: Any) -> Any:
        if op != "unlearn_report":
            return await request(op, params)
        if at == "after_report":
            await request(op, params)
        raise Stop

    def never(action: Any) -> Any:
        raise Stop

    if at == "before_dispatch":
        c.remove = never
    else:
        client.request = stopping  # type: ignore[method-assign]
    with pytest.raises(Stop):
        await aapply(client, p, [c], operation_id="op-1")
    client.request = request  # type: ignore[method-assign]
    return p


async def _retry(client: AsyncClient, rig: Any, p: Plan, how: str) -> Any:
    c = rig.connector(client)  # a new process: nothing located yet
    kwargs: dict[str, Any] = {"operation_id": "op-1"} if how == "same_id" else {"resume": True}
    return await aapply(client, p, [c], **kwargs)


async def _finish(client: AsyncClient, rig: Any, id: str, original: Any) -> None:
    restored = await arestore(client, id, [rig.connector(client)])
    shown: Any = await ashow(client, id)
    assert restored.status == "restored", (restored.status, shown.actions)
    assert rig.state() == original


@pytest.mark.parametrize("how", ["same_id", "resume"])
@pytest.mark.parametrize("at", ["before_dispatch", "before_report", "after_report"])
@pytest.mark.parametrize("name", RIGS)
async def test_a_retry_after_an_interruption_applies_and_restores(
    make: Callable[[str], Any], aclient: AsyncClient, daemon: Daemon, name: str, at: str, how: str
) -> None:
    rig = make(name)
    original = rig.state()
    p = await _interrupted_apply(aclient, rig, at, "placeholder")
    again = await _retry(aclient, rig, p, how)
    shown: Any = await ashow(aclient, again.id)
    assert [a["state"] for a in shown.actions] == ["applied"]
    assert again.status == "applied" and again.unresolved == ()
    await _finish(aclient, rig, again.id, original)
    assert daemon.run("verify").returncode == 0


@pytest.mark.parametrize("how", ["same_id", "resume"])
@pytest.mark.parametrize("at", ["before_dispatch", "before_report"])
@pytest.mark.parametrize("name", WITH_DELETE)
async def test_an_interrupted_delete_stays_restorable(
    make: Callable[[str], Any], aclient: AsyncClient, name: str, at: str, how: str
) -> None:
    rig = make(name)
    original = rig.state()
    p = await _interrupted_apply(aclient, rig, at, "delete")
    again = await _retry(aclient, rig, p, how)
    assert rig.state() is None and again.status == "applied"
    await _finish(aclient, rig, again.id, original)  # Mem0 puts it back under a new id


@pytest.mark.parametrize("how", ["same_id", "resume"])
@pytest.mark.parametrize("name", RIGS)
async def test_a_retry_keeps_an_edit_made_while_the_client_was_down(
    make: Callable[[str], Any], aclient: AsyncClient, name: str, how: str
) -> None:
    rig = make(name)
    p = await _interrupted_apply(aclient, rig, "before_dispatch", "placeholder")
    rig.edit()
    edited = rig.state()
    again = await _retry(aclient, rig, p, how)
    assert rig.state() == edited
    assert [e["state"] for e in again.looked_at] == ["skipped"]


@pytest.mark.parametrize("name", RIGS)
async def test_a_retried_restore_that_had_already_landed_is_restored(
    make: Callable[[str], Any], aclient: AsyncClient, name: str
) -> None:
    rig = make(name)
    original = rig.state()
    c = rig.connector(aclient)
    applied = await aapply(aclient, await aplan(aclient, SUBJECT, [c], recovery=True), [c])
    request = aclient.request

    async def stopping(op: str, params: Any) -> Any:
        if op == "unlearn_report":
            raise Stop
        return await request(op, params)

    aclient.request = stopping  # type: ignore[method-assign]
    with pytest.raises(Stop):
        await arestore(aclient, applied.id, [c])
    aclient.request = request  # type: ignore[method-assign]
    assert rig.state() == original  # the write landed
    await _finish(aclient, rig, applied.id, original)


# --- after the connector commit: the write lands and the reply is lost (§21.1) -------------------------------------


def _lost(real: Callable[..., Any]) -> Callable[..., Any]:
    def call(*args: Any, **kwargs: Any) -> Any:
        real(*args, **kwargs)
        raise TimeoutError("reply lost")

    return call


def _down(*args: Any, **kwargs: Any) -> Any:
    raise RuntimeError("the store is down")


def break_store(monkeypatch: pytest.MonkeyPatch, rig: Any, part: str) -> None:
    """`part` "read": every read fails, so nothing is written. "write": every write lands and then raises."""
    if isinstance(rig, LangGraphRig):
        for name in ["get"] if part == "read" else ["put", "delete"]:
            monkeypatch.setattr(rig.store, name, _down if part == "read" else _lost(getattr(rig.store, name)))
    elif isinstance(rig, PgRig):
        verbs = ("SELECT",) if part == "read" else ("UPDATE", "DELETE", "INSERT")
        real = rig.pg.commit

        def commit() -> None:
            hit = rig.pg.statements[-1][0].startswith(verbs)
            real()
            if hit:
                raise TimeoutError("reply lost")

        monkeypatch.setattr(rig.pg, "commit", commit)
    elif isinstance(rig, Mem0Rig):
        for name in ["get"] if part == "read" else ["update", "delete", "add"]:
            monkeypatch.setattr(rig.mem, name, _down if part == "read" else _lost(getattr(rig.mem, name)))
    elif part == "read":
        monkeypatch.setattr(rig.graphiti.edges.entity, "get_by_uuids", _async_down)
    else:
        save = FakeEdge.save

        async def lost_save(self: Any, driver: Any) -> None:
            await save(self, driver)
            raise TimeoutError("reply lost")

        monkeypatch.setattr(FakeEdge, "save", lost_save)


async def _async_down(*args: Any, **kwargs: Any) -> Any:
    raise RuntimeError("the store is down")


async def _maybe(value: Any) -> Any:
    return await value if inspect.isawaitable(value) else value


@pytest.mark.parametrize(("name", "act"), [(n, "placeholder") for n in RIGS] + [(n, "delete") for n in WITH_DELETE])
async def test_a_read_failure_before_the_write_is_not_unknown(
    make: Callable[[str], Any], monkeypatch: pytest.MonkeyPatch, name: str, act: str
) -> None:
    rig = make(name)
    c = rig.connector(AsyncClient())  # no request is made
    (item,) = (await _maybe(c.locate())).items
    action = Pending(1, c.channel, item.id, act, placeholder="[withheld W-0001 #1]")
    break_store(monkeypatch, rig, "read")
    assert (await _maybe(c.remove(action))).state == "failed"
    assert (await _maybe(c.restore(action, Original(item.text, item.metadata)))).state == "not_restored"


@pytest.mark.parametrize("name", RIGS)
async def test_a_lost_reply_is_unknown_until_reconciled(
    make: Callable[[str], Any], monkeypatch: pytest.MonkeyPatch, aclient: AsyncClient, daemon: Daemon, name: str
) -> None:
    rig = make(name)
    original = rig.state()
    c = rig.connector(aclient)
    p = await aplan(aclient, SUBJECT, [c], recovery=True)
    with monkeypatch.context() as broken:
        break_store(broken, rig, "write")
        applied = await aapply(aclient, p, [c], operation_id="op-1")
    n = applied.looked_at[0]["n"]
    assert (applied.status, applied.unresolved, applied.acted) == ("partly_applied", (n,), ())
    assert [e["state"] for e in applied.looked_at] == ["unknown"]
    placeheld = rig.state()
    again = await aapply(aclient, p, [c], operation_id="op-1")  # an unknown action is never dispatched again
    assert again.unresolved == (n,) and rig.state() == placeheld != original

    settled = await areconcile(aclient, applied.id, [c])
    assert (settled.status, settled.unresolved, [a["state"] for a in settled.acted]) == ("applied", (), ["applied"])
    assert rig.state() == placeheld  # read, not written

    with monkeypatch.context() as broken:
        break_store(broken, rig, "write")
        restored = await arestore(aclient, applied.id, [c])
    assert restored.unresolved == (n,) and [e["state"] for e in restored.looked_at] == ["unknown"]
    with pytest.raises(WithsayError) as refused:
        await arestore(aclient, applied.id, [c])
    assert refused.value.code == "invalid_state" and "unknown outcome" in refused.value.message
    done = await areconcile(aclient, applied.id, [c])
    assert (done.status, done.unresolved) == ("restored", ())
    assert rig.state() == original
    assert daemon.run("verify").returncode == 0


# --- `reconcile`, each row of the §21.1 table ----------------------------------------------------------------------


async def _unknown(client: AsyncClient, rig: LangGraphRig, phase: str, act: str = "placeholder") -> str:
    """A withholding whose one action is `unknown` in `phase`; the store is as it was before that phase's write."""
    c = rig.connector(client)
    c.mode = act
    p = await aplan(client, SUBJECT, [c], recovery=True)
    lost = lambda *args: Outcome("unknown", why="reply lost")  # noqa: E731
    if phase == "apply":
        c.remove = lost
    applied = await aapply(client, p, [c])
    if phase == "restore":
        c.restore = lost
        await arestore(client, applied.id, [c])
    return applied.id


def _absent(rig: LangGraphRig) -> None:
    rig.store.delete(NS, "k1")


def _other(rig: LangGraphRig) -> None:
    rig.edit()


def _nothing(rig: LangGraphRig) -> None:
    pass


# (phase, act, what happened to the item, state after one `reconcile`, status)
ROWS = [
    ("apply", "placeholder", _nothing, "applied", "applied"),  # the original: sent again and written
    ("apply", "placeholder", _other, "skipped", "partly_applied"),
    ("apply", "placeholder", _absent, "unknown", "partly_applied"),
    ("apply", "delete", _absent, "applied", "applied"),
    ("restore", "placeholder", _nothing, "restored", "restored"),  # the placeholder: sent again and written
    ("restore", "placeholder", _other, "not_restored", "partly_applied"),
    ("restore", "placeholder", _absent, "unknown", "partly_restored"),
    ("restore", "delete", _nothing, "restored", "restored"),  # still absent: sent again
]


@pytest.mark.parametrize(("phase", "act", "happened", "state", "status"), ROWS)
async def test_reconcile_classifies_what_the_store_holds(
    aclient: AsyncClient, daemon: Daemon, phase: str, act: str, happened: Any, state: str, status: str
) -> None:
    rig = LangGraphRig(FakeStore())
    wid = await _unknown(aclient, rig, phase, act)
    happened(rig)
    done = await areconcile(aclient, wid, [rig.connector(aclient)])
    shown: Any = await ashow(aclient, wid)
    assert ([a["state"] for a in shown.actions], done.status) == ([state], status)
    assert bool(done.unresolved) is (state == "unknown")
    assert daemon.run("verify").returncode == 0


@pytest.mark.parametrize(("phase", "word"), [("apply", "not_applied"), ("restore", "restored")])
async def test_an_unreadable_action_stays_unknown_until_declared(
    aclient: AsyncClient, monkeypatch: pytest.MonkeyPatch, phase: str, word: str
) -> None:
    rig = LangGraphRig(FakeStore())
    wid = await _unknown(aclient, rig, phase)
    c = rig.connector(aclient)
    monkeypatch.setattr(c, "read", _down)
    done = await areconcile(aclient, wid, [c])
    assert done.unresolved and [a["state"] for a in done.looked_at] == ["unknown"]
    (n,) = done.unresolved
    declared = await areconcile(
        aclient, wid, [c], declare={n: word}, declared_by={"operator": "ops-lead", "note": "checked by hand"}
    )
    assert declared.unresolved == ()


# --- an older daemon (no `unlearn_reconcile`) ----------------------------------------------------------------------


def _older(stub: StubServer, pending: list[dict[str, Any]], **reply: Any) -> None:
    stub.capabilities.remove("unlearn_reconcile")
    result = {"id": "W-0001", "status": "partly_applied", "actions": [], "pending": pending, **reply}
    stub.on("unlearn_apply", result)
    stub.on("unlearn_restore", result)
    stub.on("unlearn_report", {"id": "W-0001", "status": "partly_applied", "actions": []})


def _entry(c: Any, **extra: Any) -> dict[str, Any]:
    return {"n": 1, "channel": c.channel, "locator": "memories.u1/k1", "act": "placeholder",
            "placeholder": "[withheld W-0001 #1]", **extra}  # fmt: skip


def test_an_older_daemon_is_told_todays_states() -> None:
    rig = LangGraphRig(FakeStore())
    with StubServer() as stub, Client(stub.endpoint) as client:
        c = rig.connector(client)  # type: ignore[arg-type]
        _older(stub, [_entry(c, original={"text": FACT, "metadata": {}})])
        c.remove = _down
        c.restore = lambda *args: Outcome("unknown", why="reply lost")
        apply(client, "P-0001", [c])
        restore(client, "W-0001", [c])
        assert [r["results"][0]["state"] for r in stub.ops("unlearn_report")] == ["failed", "not_restored"]
        with pytest.raises(WithsayError) as refused:
            reconcile(client, "W-0001", [c])
        assert refused.value.code == "unsupported" and stub.ops("unlearn_reconcile") == []


@pytest.mark.parametrize("how", [{"operation_id": "op-1"}, {"resume": True}])
def test_an_older_daemon_is_sent_nothing_again(how: dict[str, Any]) -> None:
    rig = LangGraphRig(FakeStore())
    original = rig.state()
    with StubServer() as stub, Client(stub.endpoint) as client:
        c = rig.connector(client)  # type: ignore[arg-type]
        _older(stub, [_entry(c)], replayed="operation_id" in how)
        result = apply(client, "P-0001", [c], **how)
        assert stub.ops("unlearn_report") == [] and rig.state() == original
        assert [e["state"] for e in result.looked_at] == ["pending"]


def test_acted_leaves_out_what_was_not_done() -> None:
    states = ["applied", "intent", "unknown", "still_withheld"]
    with StubServer() as stub, Client(stub.endpoint) as client:
        stub.on("unlearn_apply", {"id": "W-0001", "status": "partly_applied",
                                  "actions": [{"n": n, "state": s} for n, s in enumerate(states)]})  # fmt: skip
        result = apply(client, "P-0001")
        assert [a["state"] for a in result.acted] == ["applied"]
        assert [a["state"] for a in result.looked_at] == states[1:]


async def test_a_connector_without_read_is_sent_nothing_again(
    make: Callable[[str], Any], aclient: AsyncClient
) -> None:
    rig = make("mem0")
    p = await _interrupted_apply(aclient, rig, "before_dispatch", "placeholder")
    rig.edit()
    edited = rig.state()
    c = rig.connector(aclient)
    c.read = None
    again = await aapply(aclient, p, [c], operation_id="op-1")
    assert rig.state() == edited and again.unresolved == (0,)
    assert [e["state"] for e in again.looked_at] == ["unknown"]


# --- a Mem0 delete is restored by adding the memory again, under a new id ------------------------------------------


@pytest.mark.parametrize("how", ["reconcile", "restore_again"])
async def test_a_mem0_restore_of_a_delete_is_not_added_twice(
    make: Callable[[str], Any], monkeypatch: pytest.MonkeyPatch, aclient: AsyncClient, how: str
) -> None:
    rig = make("mem0")
    rig.mem.seed(FACT, {"source": "chat"})  # two identical memories: both must come back
    c = rig.connector(aclient)
    c.mode = "delete"
    applied = await aapply(aclient, await aplan(aclient, SUBJECT, [c], recovery=True), [c])
    assert applied.status == "applied" and not rig.mem.rows
    done: Any
    if how == "reconcile":  # the add lands and its reply is lost
        with monkeypatch.context() as broken:
            break_store(broken, rig, "write")
            assert len((await arestore(aclient, applied.id, [c])).unresolved) == 2
        done = await areconcile(aclient, applied.id, [rig.connector(aclient)])
    else:  # the client stops before the report
        request = aclient.request

        async def stopping(op: str, params: Any) -> Any:
            if op == "unlearn_report":
                raise Stop
            return await request(op, params)

        aclient.request = stopping  # type: ignore[method-assign]
        with pytest.raises(Stop):
            await arestore(aclient, applied.id, [c])
        aclient.request = request  # type: ignore[method-assign]
        done = await arestore(aclient, applied.id, [rig.connector(aclient)])
    assert done.status == "restored", done
    rows = list(rig.mem.rows.values())
    assert [(r["memory"], r["metadata"]["source"]) for r in rows] == [(FACT, "chat")] * 2
    assert len({r["metadata"]["withsay_restored"] for r in rows}) == 2
