"""Conditional connector writes (frameworks.md §20.3): a second writer commits between the connector's read and its
write, on remove (placeholder, delete) and restore (over the placeholder, of a deleted key)."""

from __future__ import annotations

import copy
import itertools
import threading
from collections.abc import Callable
from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.testing import StubServer
from withsay.unlearn import Original, Outcome, Pending

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore

NS = ("memories", "u1")
KEY = (NS, "k1")
FACT = "Order A-17 was refunded"
PH = "[withheld W-0042 #1]"
OLD: dict[str, Any] = {"text": FACT, "source": "chat"}
NEWER: dict[str, Any] = {"text": "Order A-17 was exchanged instead.", "source": "editor"}
CONFLICT = "conflict: changed since it was read"
NO_CAS = "this store offers no conditional write"


class BarrierStore:
    """The suite's fake with a conditional write, and a barrier: an armed `get` returns the state from before a second
    writer's commit. Every put and delete on the inner store bumps the key's revision."""

    def __init__(self, inner: FakeStore) -> None:
        self.inner = inner
        inner.allow_delete = True
        self.direct: list[str] = []  # writes the connector made around `compare_and_set`
        self._revisions: dict[tuple[tuple[str, ...], str], int] = {}
        self._clock = itertools.count(1)
        self._lock = threading.RLock()
        self._armed: dict[tuple[tuple[str, ...], str], Callable[[], None]] = {}
        for name in ("put", "delete"):
            setattr(inner, name, self._bumping(getattr(inner, name)))

    def _bumping(self, write: Callable[..., None]) -> Callable[..., None]:
        def bumped(namespace: tuple[str, ...], key: str, *args: Any, **kwargs: Any) -> None:
            with self._lock:
                write(namespace, key, *args, **kwargs)
                self._revisions[namespace, key] = next(self._clock)

        return bumped

    def _stamp(self, item: Any) -> Any:
        if item is not None:
            item.revision = self._revisions.get((item.namespace, item.key), 0)
        return item

    def arm(self, namespace: tuple[str, ...], key: str, then: Callable[[], None]) -> None:
        self._armed[namespace, key] = then

    def search(self, namespace_prefix: tuple[str, ...], **kwargs: Any) -> list[Any]:
        return [self._stamp(i) for i in self.inner.search(namespace_prefix, **kwargs)]

    def get(self, namespace: tuple[str, ...], key: str) -> Any:
        snapshot = self._stamp(self.inner.get(namespace, key))
        if (then := self._armed.pop((namespace, key), None)) is not None:
            before = self._revisions.get((namespace, key), 0)
            then()
            assert self._revisions[namespace, key] > before, "the second writer did not commit"
        return snapshot

    def put(self, namespace: tuple[str, ...], key: str, value: dict[str, Any], index: Any = None) -> None:
        self.direct.append("put")
        self.inner.put(namespace, key, value, index)

    def delete(self, namespace: tuple[str, ...], key: str) -> None:
        self.direct.append("delete")
        self.inner.delete(namespace, key)

    def compare_and_set(
        self, namespace: tuple[str, ...], key: str, expected: Any, value: dict[str, Any] | None, index: Any
    ) -> bool:
        with self._lock:
            exists = (namespace, key) in self.inner.data
            if expected is None:
                if exists:
                    return False
            elif not exists or self._revisions.get((namespace, key), 0) != expected.revision:
                return False
            if value is None:
                self.inner.delete(namespace, key)
            else:
                self.inner.put(namespace, key, value, index)
            return True


@pytest.fixture
def barrier(store: FakeStore) -> BarrierStore:
    b = BarrierStore(store)
    store.seed(NS, "k1", OLD)
    return b


@pytest.fixture
def client() -> Any:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.add_erratum(FACT)
        yield c


def conn(barrier: BarrierStore, client: Client, *, cas: bool = True, **kw: Any) -> LangGraphStoreConnector:
    return LangGraphStoreConnector(
        barrier, namespace=NS, text_key="text", session=None, client=client,
        compare_and_set=barrier.compare_and_set if cas else None, **kw,
    )  # fmt: skip


def pending(act: str) -> Pending:
    return Pending(1, "store:langgraph:memories.u1", "memories.u1/k1", act, placeholder=PH, pre_hs="h")


def commit_newer(barrier: BarrierStore) -> None:
    barrier.inner.put(NS, "k1", copy.deepcopy(NEWER))


OVERLAPS = [("remove", "placeholder"), ("remove", "delete"), ("restore", "placeholder"), ("restore", "delete")]


def run(c: LangGraphStoreConnector, op: str, act: str) -> Outcome:
    return c.remove(pending(act)) if op == "remove" else c.restore(pending(act), Original(FACT, OLD))


@pytest.mark.parametrize(("op", "act"), OVERLAPS)
def test_an_overlapping_write_ends_in_conflict_with_the_newer_value_intact(
    barrier: BarrierStore, client: Client, op: str, act: str
) -> None:
    c = conn(barrier, client)
    c.locate()
    if op == "restore":
        assert c.remove(pending(act)).state == "applied"
    barrier.arm(NS, "k1", lambda: commit_newer(barrier))
    out = run(c, op, act)
    assert (out.state, out.why) == ("skipped" if op == "remove" else "not_restored", CONFLICT)
    assert barrier.inner.data[KEY].value == NEWER
    assert barrier.direct == []


@pytest.mark.parametrize("enforced", [False, True], ids=["default", "enforced"])
@pytest.mark.parametrize("barriered", [True, False], ids=["during-the-call", "before-the-call"])
@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_a_delete_and_recreate_with_the_same_value_is_a_conflict(
    barrier: BarrierStore, client: Client, act: str, barriered: bool, enforced: bool
) -> None:
    def recreate() -> None:
        barrier.inner.delete(NS, "k1")
        barrier.inner.put(NS, "k1", copy.deepcopy(OLD))

    c = (
        LangGraphStoreConnector.enforced(
            barrier, compare_and_set=barrier.compare_and_set, namespace=NS, text_key="text", session=None, client=client
        )
        if enforced
        else conn(barrier, client)
    )
    c.locate()
    if barriered:
        barrier.arm(NS, "k1", recreate)
    else:
        recreate()
    out = c.remove(pending(act))
    assert (out.state, out.why) == ("skipped", CONFLICT)
    assert barrier.inner.data[KEY].value == OLD


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_without_an_overlap_remove_and_restore_go_through_the_conditional_write(
    barrier: BarrierStore, client: Client, act: str
) -> None:
    c = conn(barrier, client)
    c.locate()
    assert c.remove(pending(act)).state == "applied"
    assert c.restore(pending(act), Original(FACT, OLD)).state == "restored"
    assert barrier.inner.data[KEY].value == OLD and barrier.direct == []


def test_strike_and_undo_go_through_the_conditional_write(barrier: BarrierStore, client: Client) -> None:
    c = conn(barrier, client)
    barrier.arm(NS, "k1", lambda: commit_newer(barrier))
    assert [(x.applied, x.skipped) for x in c.strike(apply=True).changes] == [(False, "changed")]
    assert barrier.inner.data[KEY].value == NEWER
    barrier.inner.put(NS, "k1", copy.deepcopy(OLD))
    assert [x.applied for x in c.strike(apply=True).changes] == [True]
    eid = barrier.inner.data[KEY].value["withsay_erratum"]
    assert [x.applied for x in c.undo(eid).changes] == [True]
    assert barrier.inner.data[KEY].value["text"] == FACT and barrier.direct == []


@pytest.mark.parametrize(("op", "act"), OVERLAPS)
def test_required_but_absent_nothing_is_written(barrier: BarrierStore, client: Client, op: str, act: str) -> None:
    c = conn(barrier, client, cas=False, require_conditional=True)
    c.locate()
    commit_newer(barrier)
    out = run(c, op, act)
    assert (out.state, out.why) == ("skipped" if op == "remove" else "not_restored", NO_CAS)
    assert barrier.inner.data[KEY].value == NEWER and barrier.direct == []


def test_required_but_absent_strike_and_undo_report_each_item(barrier: BarrierStore, client: Client) -> None:
    c = conn(barrier, client, cas=False, require_conditional=True)
    assert [(x.applied, x.skipped) for x in c.strike().changes] == [(False, None)]  # a dry run only reports
    assert [(x.applied, x.skipped) for x in c.strike(apply=True).changes] == [(False, NO_CAS)]
    assert barrier.inner.data[KEY].value == OLD and barrier.direct == []
    conn(barrier, client, cas=False).strike(apply=True)
    struck = copy.deepcopy(barrier.inner.data[KEY].value)
    barrier.direct.clear()
    eid = struck["withsay_erratum"]
    assert [(x.applied, x.skipped) for x in c.undo(eid).changes] == [(False, NO_CAS)]
    assert barrier.inner.data[KEY].value == struck and barrier.direct == []


def test_a_conditional_write_that_raises_is_unknown(barrier: BarrierStore, client: Client) -> None:
    def broken(*_args: Any) -> bool:
        raise RuntimeError("store is read-only")

    c = LangGraphStoreConnector(
        barrier, namespace=NS, text_key="text", session=None, client=client, compare_and_set=broken
    )
    c.locate()
    out = c.remove(pending("placeholder"))
    assert (out.state, out.why) == ("unknown", "store is read-only")  # it may have landed (§21.1)


def test_support_says_what_the_store_can_do(barrier: BarrierStore, client: Client) -> None:
    keys = {"discovery", "conditional_mutation", "recovery_fidelity", "version_propagation", "write_interception",
            "retrieval_coverage"}  # fmt: skip
    plain, conditional = conn(barrier, client, cas=False), conn(barrier, client)
    for c in (plain, conditional):
        assert set(c.SUPPORT) == keys | {"writers"}
        assert {c.SUPPORT[k] for k in keys} <= {"enforced", "fixture-only", "unsupported"}
    assert (plain.SUPPORT["writers"], conditional.SUPPORT["writers"]) == ("single-writer-assumed", "conditional")
    assert plain.SUPPORT["conditional_mutation"] == "unsupported"  # the documented window of limit 7
    assert conditional.SUPPORT["conditional_mutation"] == "enforced"


def test_required_but_absent_says_writers_are_refused(barrier: BarrierStore, client: Client) -> None:
    assert conn(barrier, client, cas=False, require_conditional=True).SUPPORT["writers"] == "refused"
    assert conn(barrier, client, cas=False).SUPPORT["writers"] == "single-writer-assumed"
    assert conn(barrier, client, require_conditional=True).SUPPORT["writers"] == "conditional"
