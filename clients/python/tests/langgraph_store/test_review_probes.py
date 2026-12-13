"""Write-path probes of `LangGraphStoreConnector` (framework review p.8 and p.9): the conditional write (frameworks.md
§20.3) and the recheck after `put` (§20.1). Beside `test_overlap.py` and `test_versions.py`, which cover the rest.

A test named `today_...` pins behaviour that matches the documents and still lets something through."""

from __future__ import annotations

import copy
from collections.abc import Callable, Iterator
from typing import TYPE_CHECKING, Any

import pytest

from tests.langgraph_store import test_overlap
from tests.langgraph_store.test_overlap import (
    CONFLICT,
    FACT,
    KEY,
    NEWER,
    NS,
    OLD,
    BarrierStore,
    commit_newer,
    conn,
    pending,
    run,
)
from tests.langgraph_store.test_versions import Holds, during_write
from withsay import Client, WithsayIncomplete
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon, StubServer
from withsay.unlearn import Original, Subject, apply, plan

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore

barrier = test_overlap.barrier  # its fixture
ORIGINAL = Original(FACT, OLD)
MARKER = "15% loyalty discount for Globex"
CLAIM = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."


@pytest.fixture
def holds() -> Holds:
    return Holds()


@pytest.fixture
def stub(holds: Holds) -> Iterator[StubServer]:
    with StubServer() as s:
        s.on("unlearn_scan", holds)
        yield s


@pytest.fixture
def stubbed(stub: StubServer) -> Iterator[Client]:
    with Client(stub.endpoint) as c:
        yield c


def recreate(barrier: BarrierStore, value: dict[str, Any]) -> None:
    barrier.inner.delete(NS, "k1")
    barrier.inner.put(NS, "k1", copy.deepcopy(value))


def broken(*_args: Any) -> bool:
    raise RuntimeError("store is read-only")


# -- the conditional write


@pytest.mark.parametrize("value", [NEWER, OLD], ids=["newer-value", "original-value"])
@pytest.mark.parametrize("when", ["before-the-read", "between-read-and-write"])
def test_restore_of_a_deleted_item_never_overwrites_a_key_that_reappears(
    barrier: BarrierStore, stubbed: Client, when: str, value: dict[str, Any]
) -> None:
    expected: list[Any] = []

    def cas(namespace: tuple[str, ...], key: str, seen: Any, new: dict[str, Any] | None, index: Any) -> bool:
        expected.append(seen)
        return barrier.compare_and_set(namespace, key, seen, new, index)

    c = LangGraphStoreConnector(barrier, namespace=NS, text_key="text", session=None, client=stubbed,
                                compare_and_set=cas)  # fmt: skip
    c.locate()
    assert c.remove(pending("delete")).state == "applied"
    expected.clear()

    def write() -> None:
        barrier.inner.put(NS, "k1", copy.deepcopy(value))

    if when == "before-the-read":
        write()
    else:
        barrier.arm(NS, "k1", write)
    out = c.restore(pending("delete"), ORIGINAL)
    late = when == "between-read-and-write"
    if not late and value == OLD:  # it already holds the original: restored, with no write (§21.1)
        assert (out.state, out.why) == ("restored", None)
    else:
        assert (out.state, out.why) == ("not_restored", CONFLICT if late else "the key exists again")
    assert expected == ([None] if late else [])
    assert barrier.inner.data[KEY].value == value and barrier.direct == []


@pytest.mark.parametrize(("op", "act"), [("remove", "delete"), ("restore", "placeholder"), ("restore", "delete")])
def test_a_conditional_write_that_raises_is_unknown_without_a_fallback_write(
    barrier: BarrierStore, stubbed: Client, op: str, act: str
) -> None:
    good = conn(barrier, stubbed)
    good.locate()
    if op == "restore":
        assert good.remove(pending(act)).state == "applied"
    before = copy.deepcopy(barrier.inner.data.get(KEY))
    good._cas = broken
    out = run(good, op, act)
    assert (out.state, out.why) == ("unknown", "store is read-only")  # it may have landed (§21.1)
    assert barrier.inner.data.get(KEY) == before and barrier.direct == []


def test_strike_and_undo_report_a_conditional_write_that_raises(
    barrier: BarrierStore, stub: StubServer, stubbed: Client
) -> None:
    stub.add_erratum(FACT)
    c = conn(barrier, stubbed)
    c._cas = broken
    assert [(x.applied, x.skipped) for x in c.strike(apply=True).changes] == [(False, "store is read-only")]
    assert barrier.inner.data[KEY].value == OLD
    c._cas = barrier.compare_and_set
    assert [x.applied for x in c.strike(apply=True).changes] == [True]
    struck = copy.deepcopy(barrier.inner.data[KEY].value)
    c._cas = broken
    undone = c.undo(struck["withsay_erratum"]).changes
    assert [(x.applied, x.skipped) for x in undone] == [(False, "store is read-only")]
    assert barrier.inner.data[KEY].value == struck and barrier.direct == []


@pytest.mark.parametrize("writer", ["edit", "recreate-same-value"])
@pytest.mark.parametrize("op", ["strike", "undo"])
def test_strike_and_undo_keep_a_write_that_lands_between_read_and_write(
    barrier: BarrierStore, stub: StubServer, stubbed: Client, op: str, writer: str
) -> None:
    stub.add_erratum(FACT)
    c = conn(barrier, stubbed)
    if op == "undo":
        assert [x.applied for x in c.strike(apply=True).changes] == [True]
    before = copy.deepcopy(barrier.inner.data[KEY].value)
    then = (lambda: commit_newer(barrier)) if writer == "edit" else (lambda: recreate(barrier, before))
    barrier.arm(NS, "k1", then)
    report = c.strike(apply=True) if op == "strike" else c.undo(before["withsay_erratum"])
    assert [(x.applied, x.skipped) for x in report.changes] == [(False, "changed")]
    assert barrier.inner.data[KEY].value == (NEWER if writer == "edit" else before) and barrier.direct == []


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_a_recreate_during_restore_is_a_conflict_even_with_the_same_value(
    barrier: BarrierStore, stubbed: Client, act: str
) -> None:
    c = conn(barrier, stubbed)
    c.locate()
    assert c.remove(pending(act)).state == "applied"
    held = barrier.inner.data.get(KEY)
    value = copy.deepcopy(held.value if held else OLD)
    then = (lambda: recreate(barrier, value)) if held else (lambda: barrier.inner.put(NS, "k1", value))
    barrier.arm(NS, "k1", then)
    out = run(c, "restore", act)
    assert (out.state, out.why) == ("not_restored", CONFLICT)
    assert barrier.inner.data[KEY].value == value and barrier.direct == []


def test_today_restore_writes_into_an_item_recreated_with_the_placeholder_before_the_call(
    barrier: BarrierStore, stubbed: Client
) -> None:
    """Restore has no revision from `remove`: it takes the one it reads, so a new item that holds the placeholder is
    taken for the withheld one (the other keys of the new item are kept and named)."""
    c = conn(barrier, stubbed)
    c.locate()
    assert c.remove(pending("placeholder")).state == "applied"
    other = {**barrier.inner.data[KEY].value, "source": "another record"}
    recreate(barrier, other)
    out = run(c, "restore", "placeholder")
    assert out.state == "restored" and "source" in str(out.why)
    assert barrier.inner.data[KEY].value == {"text": FACT, "source": "another record"}


def test_a_recreate_right_after_a_conditional_delete_is_applied(
    barrier: BarrierStore, stubbed: Client
) -> None:
    def cas(namespace: tuple[str, ...], key: str, seen: Any, value: dict[str, Any] | None, index: Any) -> bool:
        done = barrier.compare_and_set(namespace, key, seen, value, index)
        commit_newer(barrier)
        return done

    c = LangGraphStoreConnector(barrier, namespace=NS, text_key="text", session=None, client=stubbed,
                                compare_and_set=cas)  # fmt: skip
    c.locate()
    out = c.remove(pending("delete"))
    assert (out.state, out.why) == ("applied", "recreated by another writer after the delete")
    assert barrier.inner.data[KEY].value == NEWER


# -- the recheck after `put`


def before_write(store: FakeStore, then: Callable[[], object]) -> None:
    """Run `then()` after the connector's check and before the next `store.put` takes effect."""
    put = store.put

    def hooked(*args: Any, **kwargs: Any) -> None:
        store.put = put  # type: ignore[method-assign]
        then()
        put(*args, **kwargs)

    store.put = hooked  # type: ignore[method-assign]


def writer(store: Any, client: Client, **kw: Any) -> LangGraphStoreConnector:
    return LangGraphStoreConnector(store, namespace=NS, text_key="text", session=None, client=client, **kw)


@pytest.mark.parametrize("on_incomplete", ["stop", "proceed"])
def test_a_hold_declared_between_check_and_put_on_a_real_daemon(
    store: FakeStore, client: Client, on_incomplete: Any
) -> None:
    store.seed(NS, "earlier", {"text": CLAIM})  # something for `apply` to act on
    c = writer(store, client, on_incomplete=on_incomplete)

    def declare() -> None:
        subject = Subject(id="globex-pricing", text=CLAIM, markers=[MARKER])
        assert apply(client, plan(client, subject, [c]), [c]).status == "applied"

    before_write(store, declare)
    if on_incomplete == "stop":
        with pytest.raises(WithsayIncomplete, match=r"memories\.u1/k was written and needs review"):
            c.put(NS, "k", {"text": CLAIM})
    else:
        c.put(NS, "k", {"text": CLAIM})  # the documented window: not seen
    assert store.value(NS, "k") == {"text": CLAIM}  # written either way: detection, not prevention
    with pytest.raises(WithsayStruck):
        c.put(NS, "k2", {"text": CLAIM})


def test_an_ordinary_put_of_an_enforced_connector_that_races_a_new_hold_raises(
    store: FakeStore, client: Client
) -> None:
    store.seed(NS, "earlier", {"text": CLAIM})
    c = LangGraphStoreConnector.enforced(
        store, compare_and_set=lambda *a: True, namespace=NS, text_key="text", session=None, client=client
    )

    def declare() -> None:
        subject = Subject(id="globex-pricing", text=CLAIM, markers=[MARKER])
        apply(client, plan(client, subject, [c]), [c])

    before_write(store, declare)
    with pytest.raises(WithsayIncomplete, match=r"memories\.u1/k was written and needs review"):
        c.put(NS, "k", {"text": CLAIM})


def test_a_daemon_that_dies_between_put_and_recheck_holds_under_stop(
    store: FakeStore, client: Client, daemon: Daemon
) -> None:
    c = writer(store, client, on_incomplete="stop")
    during_write(store, daemon.stop)
    with pytest.raises(WithsayIncomplete, match=r"could not be rechecked; memories\.u1/k was written"):
        c.put(NS, "k", {"text": "fine"})
    assert store.value(NS, "k") == {"text": "fine"}


def test_a_recheck_answered_unknown_op_holds_under_stop(store: FakeStore, stub: StubServer, stubbed: Client) -> None:
    c = writer(store, stubbed, on_incomplete="stop")
    during_write(store, lambda: stub.refuse("unlearn_scan"))
    with pytest.raises(WithsayIncomplete, match="could not be rechecked"):
        c.put(NS, "k", {"text": "fine"})
    assert (NS, "k") in store.data


def test_a_cut_recheck_holds_only_when_the_generation_moved(
    store: FakeStore, stub: StubServer, stubbed: Client
) -> None:
    c = writer(store, stubbed, on_incomplete="stop")

    def cut(generation: int) -> Callable[[], None]:
        return lambda: stub.on("unlearn_scan", {"hits": [], "generation": generation, "truncated": True})

    during_write(store, cut(1))
    with pytest.raises(WithsayIncomplete, match="became active"):
        c.put(NS, "k", {"text": "fine"})
    stub.on("unlearn_scan", Holds())
    during_write(store, cut(0))
    c.put(NS, "k2", {"text": "fine"})


def test_the_recheck_is_quiet_for_a_new_hit_at_an_unchanged_generation(
    store: FakeStore, stub: StubServer, stubbed: Client
) -> None:
    """§20.1 asks for a changed generation and a hit. The daemon changes the generation with every change of the
    active set (`declared`, `released`, a last restore)."""
    c = writer(store, stubbed, on_incomplete="stop")
    hit = {"hits": [{"text": 0, "id": "W-0001", "marker": 0, "range": [0, 1]}], "generation": 0}
    during_write(store, lambda: stub.on("unlearn_scan", hit))
    c.put(NS, "k", {"text": "fine"})
    assert len(stub.ops("unlearn_scan")) == 2 and (NS, "k") in store.data


def test_a_daemon_without_a_generation_refuses_the_write_under_stop(
    store: FakeStore, stub: StubServer, stubbed: Client
) -> None:
    stub.on("unlearn_scan", {"hits": []})
    with pytest.raises(WithsayIncomplete, match="the write cannot be rechecked"):
        writer(store, stubbed, on_incomplete="stop").put(NS, "k", {"text": "fine"})
    assert len(stub.ops("unlearn_scan")) == 1 and (NS, "k") not in store.data


def test_today_a_correction_recorded_between_check_and_put_is_not_seen_under_stop(
    store: FakeStore, stub: StubServer, stubbed: Client
) -> None:
    """The recheck asks `unlearn_scan` (withholdings) only, not `reasserts` (corrections)."""
    c = writer(store, stubbed, on_incomplete="stop")
    before_write(store, lambda: stub.add_erratum(FACT))
    c.put(NS, "k", {"text": FACT})
    assert len(stub.ops("reasserts")) == 1 and store.value(NS, "k") == {"text": FACT}
    with pytest.raises(WithsayStruck):
        c.put(NS, "k2", {"text": FACT})
