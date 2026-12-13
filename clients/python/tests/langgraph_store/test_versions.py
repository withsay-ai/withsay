"""Version-aware writes through `LangGraphStoreConnector.put` (frameworks.md §20.1), against the strict `FakeStore`
and a stub daemon that keeps its own holds, so every verdict is decided from what the client sent."""

from __future__ import annotations

from collections.abc import Iterator
from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client, WithsayError, WithsayIncomplete
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import StubServer

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore

NS = ("memories", "u1")


class Holds:
    """The daemon's side of `unlearn_scan`: active withholdings, each with one literal marker and one version tag."""

    def __init__(self) -> None:
        self.active: dict[str, tuple[str, str]] = {}
        self.generation = 0

    def declare(self, hold: str, marker: str, tag: str) -> None:
        self.active[hold] = (marker, tag)
        self.generation += 1

    def release(self, hold: str) -> None:
        del self.active[hold]
        self.generation += 1

    def __call__(self, p: dict[str, Any]) -> dict[str, Any]:
        if any(len(v.encode()) > 4096 for v in p.get("versions", [])):
            raise WithsayError("bad_request", "params.versions: at most 64 strings of 1 to 4096 bytes")
        holds = sorted(self.active.items())
        hits = [
            {"text": i, "id": h, "marker": 0, "range": [0, 1]}
            for i, t in enumerate(p["texts"])
            for h, (marker, _) in holds
            if marker in t
        ]
        found = [
            {"version": i, "id": h} for i, v in enumerate(p.get("versions", [])) for h, (_, tag) in holds if v == tag
        ]
        return {"hits": hits, "generation": self.generation} | ({"version_hits": found} if found else {})


@pytest.fixture
def holds() -> Holds:
    return Holds()


@pytest.fixture
def stub_holds(holds: Holds) -> Iterator[StubServer]:
    with StubServer() as stub:
        stub.on("unlearn_scan", holds)
        yield stub


@pytest.fixture
def stub_client(stub_holds: StubServer) -> Iterator[Client]:
    with Client(stub_holds.endpoint) as c:
        yield c


def conn(store: Any, client: Client, **kw: Any) -> LangGraphStoreConnector:
    return LangGraphStoreConnector(store, namespace=NS, text_key="text", session=None, client=client, **kw)


def admitted(c: LangGraphStoreConnector, key: str, value: dict[str, Any], ns: tuple[str, ...] = NS) -> int:
    """1 when the write landed, 0 when it was refused and nothing was written."""
    try:
        c.put(ns, key, value)
    except WithsayStruck:
        assert (ns, key) not in c.store.data
        return 0
    assert c.store.value(ns, key) == value
    return 1


def test_70_histories_admit_no_withheld_write_and_every_control(
    store: FakeStore, stub_client: Client, holds: Holds
) -> None:
    c = conn(store, stub_client)
    tagged = literal = controls = 0
    for i in range(70):
        marker, tag = f"a {i}% renewal discount for account {i:03d}", f"pricing-{i:03d}@v1"
        holds.declare(f"W-{i + 1:04d}", marker, tag)
        literal += admitted(c, f"literal-{i}", {"text": f"Remember: {marker}."})
        tagged += admitted(c, f"tagged-{i}", {"text": f"Note {i}, in other words.", "source_version": tag})
        controls += admitted(c, f"control-{i}", {"text": f"Note {i}, newer.", "source_version": f"pricing-{i:03d}@v2"})
    assert (tagged, literal, controls) == (0, 0, 70)


def test_two_holds_on_one_tag_then_release(store: FakeStore, stub_client: Client, holds: Holds) -> None:
    c = conn(store, stub_client)
    holds.declare("W-0001", "first marker text", "doc@v1")
    holds.declare("W-0002", "second marker text", "doc@v1")
    value = {"text": "paraphrase", "source_version": "doc@v1"}
    holds.release("W-0001")
    with pytest.raises(WithsayStruck) as refused:
        c.put(NS, "k", value)
    assert refused.value.withheld_id == "W-0002"
    holds.release("W-0002")
    assert admitted(c, "k", value) == 1  # the restored version is admitted again


def test_a_neighbouring_namespace_is_checked_the_same_way(store: FakeStore, stub_client: Client, holds: Holds) -> None:
    c = conn(store, stub_client)
    holds.declare("W-0001", "first marker text", "doc@v1")
    other = ("memories", "u2")
    assert admitted(c, "k", {"text": "unrelated", "source_version": "other@v1"}, other) == 1
    assert admitted(c, "j", {"text": "paraphrase", "source_version": "doc@v1"}, other) == 0  # root-wide, §20.1


def test_a_write_with_only_a_version_is_checked(store: FakeStore, stub_client: Client, holds: Holds) -> None:
    c = conn(store, stub_client)
    holds.declare("W-0001", "first marker text", "doc@v1")
    assert admitted(c, "k", {"source_version": "doc@v1"}) == 0


def test_an_overlong_version_does_not_let_a_literal_marker_through(
    store: FakeStore, stub_client: Client, holds: Holds
) -> None:
    holds.declare("W-0001", "first marker text", "doc@v1")
    long = "v" * 4097
    proceed = conn(store, stub_client, on_incomplete="proceed")
    assert admitted(proceed, "k", {"text": "the first marker text", "source_version": long}) == 0
    assert admitted(proceed, "j", {"text": "unrelated", "source_version": long}) == 1
    with pytest.raises(WithsayIncomplete):
        conn(store, stub_client, on_incomplete="stop").put(NS, "i", {"text": "unrelated", "source_version": long})
    assert (NS, "i") not in store.data


def test_a_delete_through_put_is_passed_on(stub_client: Client) -> None:
    calls: list[tuple[Any, ...]] = []

    class Deleting:
        def put(self, *args: Any) -> None:
            calls.append(args)

    conn(Deleting(), stub_client).put(NS, "k", None)
    assert calls == [(NS, "k", None)]


def during_write(store: FakeStore, then: Any) -> None:
    """Run `then()` right after the next `store.put`, as a withholding declared while the write was in flight."""
    put = store.put

    def hooked(*args: Any, **kwargs: Any) -> None:
        put(*args, **kwargs)
        store.put = put  # type: ignore[method-assign]
        then()

    store.put = hooked  # type: ignore[method-assign]


def test_a_hold_that_starts_during_the_write_is_reported_under_stop(
    store: FakeStore, stub_client: Client, stub_holds: StubServer, holds: Holds
) -> None:
    c = conn(store, stub_client, on_incomplete="stop")
    during_write(store, lambda: holds.declare("W-0001", "first marker text", "doc@v1"))
    with pytest.raises(WithsayIncomplete) as e:
        c.put(NS, "k", {"text": "paraphrase", "source_version": "doc@v1"})
    assert "a withholding became active during this write; memories.u1/k was written and needs review" in str(e.value)
    assert (NS, "k") in store.data
    first, again = stub_holds.ops("unlearn_scan")
    assert again == {**first, "record": False}


def test_the_recheck_is_quiet_without_a_new_hit_and_absent_under_proceed(
    store: FakeStore, stub_client: Client, stub_holds: StubServer, holds: Holds
) -> None:
    value = {"text": "paraphrase", "source_version": "doc@v1"}
    stop = conn(store, stub_client, on_incomplete="stop")
    during_write(store, lambda: holds.declare("W-0001", "unrelated marker", "other@v1"))
    stop.put(NS, "a", value)  # the generation moved, but nothing matches
    stop.put(NS, "b", value)  # nothing moved
    assert len(stub_holds.ops("unlearn_scan")) == 4
    during_write(store, lambda: holds.declare("W-0002", "second marker", "doc@v1"))
    conn(store, stub_client, on_incomplete="proceed").put(NS, "c", value)  # the documented window
    assert len(stub_holds.ops("unlearn_scan")) == 5


def test_a_recheck_that_cannot_run_holds_under_stop(
    store: FakeStore, stub_client: Client, stub_holds: StubServer
) -> None:
    def fail(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError("internal", "boom")

    c = conn(store, stub_client, on_incomplete="stop")
    during_write(store, lambda: stub_holds.on("unlearn_scan", fail))
    with pytest.raises(WithsayIncomplete, match=r"memories\.u1/k was written and needs review"):
        c.put(NS, "k", {"text": "fine"})
    assert (NS, "k") in store.data
