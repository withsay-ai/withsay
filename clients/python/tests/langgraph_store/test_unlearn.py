"""T18 (unlearn.md §16) for the LangGraph Store connector, against the strict `FakeStore` and an in-process
`StubServer` (no daemon, no network)."""

from __future__ import annotations

import copy
from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client
from withsay.langgraph_store import META_WITHHELD, LangGraphStoreConnector, WithsayStruck
from withsay.testing import StubServer
from withsay.unlearn import Original, Pending

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore

NS = ("memories", "u1")
FACT = "Apply the 15% loyalty discount for Globex."
PH = "[withheld W-0042 #1]"
VALUE: dict[str, Any] = {"data": {"text": FACT, "tags": ["a", "b"]}, "source": "chat"}


def pending(locator: str, act: str = "placeholder") -> Pending:
    return Pending(1, "store:langgraph:memories.u1", locator, act, placeholder=PH, pre_hs="h")


def conn(store: Any, **kw: Any) -> LangGraphStoreConnector:
    return LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, **kw)


def test_channel_and_modes(store: FakeStore) -> None:
    c = conn(store)
    assert (c.channel, c.can) == ("store:langgraph:memories.u1", ("placeholder", "delete"))


def test_not_reached_is_declared(store: FakeStore) -> None:
    assert any("directly" in n for n in conn(store).not_reached)


def test_locate_honours_limit_and_carries_the_whole_value(store: FakeStore) -> None:
    for i in range(5):
        store.seed(NS, f"k{i}", {"data": {"text": f"fact {i}"}, "n": i})
    store.seed(("other",), "x", {"data": {"text": "elsewhere"}})
    cut = conn(store, limit=3).locate()
    assert len(cut.items) == 3 and cut.complete is False
    full = conn(store, limit=50).locate()
    assert len(full.items) == 5 and full.complete is True
    item = next(i for i in full.items if i.id == "memories.u1/k2")
    assert (item.text, item.metadata) == ("fact 2", {"data": {"text": "fact 2"}, "n": 2})


def test_locate_fills_source_version_from_the_value_tag(store: FakeStore) -> None:
    store.seed(NS, "k1", {"data": {"text": "tagged"}, "source_version": "v-7"})
    store.seed(NS, "k2", {"data": {"text": "untagged"}})
    store.seed(NS, "k3", {"data": {"text": "not a string"}, "source_version": 7})
    found = {i.id: i.source_version for i in conn(store).locate().items}
    assert found == {"memories.u1/k1": "v-7", "memories.u1/k2": None, "memories.u1/k3": None}


def test_remove_puts_the_placeholder_and_the_key(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    store.seed(NS, "k2", {"data": {"text": "Lives in Lisbon."}})
    c = conn(store, index=False)
    c.locate()
    store.calls.clear()
    out = c.remove(pending("memories.u1/k1"))
    assert (out.state, out.readback, out.why) == ("applied", PH, None)
    assert store.value(NS, "k1") == {
        "data": {"text": PH, "tags": ["a", "b"]},
        "source": "chat",
        META_WITHHELD: "W-0042#1",
    }
    assert store.value(NS, "k2") == {"data": {"text": "Lives in Lisbon."}}
    puts = store.calls_to("put")
    assert len(puts) == 1 and puts[0][0][3] is False and puts[0][1] == {"ttl_passed": False}


def test_remove_is_compare_and_set(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    c = conn(store)
    c.locate()
    store.seed(NS, "k1", {**VALUE, "source": "edited"})
    store.calls.clear()
    out = c.remove(pending("memories.u1/k1"))
    assert (out.state, out.why) == ("skipped", "changed") and store.calls_to("put") == []
    assert c.remove(pending("memories.u1/zzz")).state == "skipped"
    store.data.pop((NS, "k1"))
    assert c.remove(pending("memories.u1/k1")).state == "skipped"


def test_remove_reports_a_failing_put(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    c = conn(store)
    c.locate()
    store.fail.add("k1")
    out = c.remove(pending("memories.u1/k1"))
    assert out.state == "unknown" and "put failed" in (out.why or "")  # the put may have landed (§21.1)
    assert store.value(NS, "k1") == VALUE


def test_restore_returns_the_exact_value(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    c = conn(store)
    scan = c.locate()
    assert c.remove(pending("memories.u1/k1")).state == "applied"
    original = Original(scan.items[0].text, scan.items[0].metadata)
    out = c.restore(pending("memories.u1/k1"), original)
    assert (out.state, out.readback) == ("restored", FACT)
    assert store.value(NS, "k1") == VALUE and META_WITHHELD not in store.value(NS, "k1")


def test_restore_works_in_a_new_process(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    first = conn(store)
    scan = first.locate()
    first.remove(pending("memories.u1/k1"))
    out = conn(store).restore(pending("memories.u1/k1"), Original(scan.items[0].text, scan.items[0].metadata))
    assert out.state == "restored" and store.value(NS, "k1") == VALUE


def test_restore_is_refused_when_the_item_changed(store: FakeStore) -> None:
    store.seed(NS, "k1", VALUE)
    c = conn(store)
    c.locate()
    c.remove(pending("memories.u1/k1"))
    edited = copy.deepcopy(store.value(NS, "k1"))
    edited["data"]["text"] = "Rewritten since."
    store.seed(NS, "k1", edited)
    store.calls.clear()
    out = c.restore(pending("memories.u1/k1"), Original(FACT, VALUE))
    assert (out.state, out.why) == ("not_restored", "changed since it was withheld")
    assert store.calls_to("put") == []
    store.data.pop((NS, "k1"))
    assert c.restore(pending("memories.u1/k1"), Original(FACT, VALUE)).state == "not_restored"


def test_delete_then_restore_keeps_the_key(store: FakeStore) -> None:
    store.allow_delete = True
    store.seed(NS, "k1", VALUE)
    store.seed(NS, "k2", {"data": {"text": "Lives in Lisbon."}})
    c = conn(store)
    scan = c.locate()
    out = c.remove(pending("memories.u1/k1", "delete"))
    assert (out.state, out.readback) == ("applied", None)
    assert (NS, "k1") not in store.data and (NS, "k2") in store.data
    first = next(i for i in scan.items if i.id == "memories.u1/k1")
    original = Original(first.text, first.metadata)
    out = c.restore(pending("memories.u1/k1", "delete"), original)
    assert (out.state, out.new_id) == ("restored", None) and store.value(NS, "k1") == VALUE
    store.calls.clear()
    assert c.restore(pending("memories.u1/k1", "delete"), original).state == "restored"  # it already holds it
    assert store.calls_to("put") == []
    store.seed(NS, "k1", {"data": {"text": "Another note."}})
    assert c.restore(pending("memories.u1/k1", "delete"), original).state == "not_restored"  # the key exists again


def test_a_label_with_a_slash_round_trips(store: FakeStore) -> None:
    ns = ("a/b", "50%")
    store.seed(ns, "k/1", {"data": {"text": FACT}})
    c = LangGraphStoreConnector(store, namespace=("a/b",), text_key="data.text", session=None)
    item = c.locate().items[0]
    assert item.id == "a%2Fb.50%25/k/1"
    assert c.remove(pending(item.id)).state == "applied" and store.value(ns, "k/1")["data"]["text"] == PH


def test_reprobe_is_a_retrieval_route_that_never_claims_to_be_complete(store: FakeStore) -> None:
    store.seed(NS, "k1", {"data": {"text": PH}})
    hits = [it for it in store.data.values()]
    route = conn(store, search=lambda q: hits).reprobe(["Globex"])
    assert route == {
        "kind": "retrieval",
        "name": "store:langgraph:memories.u1",
        "queries": ["Globex"],
        "items": [{"id": "memories.u1/k1", "text": PH}],
        "complete": False,
    }


def test_put_refuses_withheld_content() -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 0, "id": "W-0042", "marker": 0, "range": [0, 12]}]})
        with Client(stub.endpoint) as client:
            sink = _Sink()
            c = LangGraphStoreConnector(sink, namespace=NS, text_key="data.text", session=None, client=client)
            with pytest.raises(WithsayStruck) as exc:
                c.put(NS, "k", {"data": {"text": "repeats the memo"}})
            assert exc.value.withheld_id == "W-0042" and sink.puts == []
            stub.on("unlearn_scan", {"hits": []})
            c.put(NS, "k", {"data": {"text": "fine"}})
            assert len(sink.puts) == 1


class _Sink:
    def __init__(self) -> None:
        self.puts: list[Any] = []

    def put(self, *args: Any, **kwargs: Any) -> None:
        self.puts.append(args)


def test_reprobe_sends_no_source_version_for_a_held_placeholder(store: FakeStore) -> None:
    tag = "profile@sha256:" + "a" * 64
    store.seed(NS, "held", {"data": {"text": PH}, "source_version": tag, META_WITHHELD: "W-0042#1"})
    store.seed(NS, "live", {"data": {"text": "x"}, "source_version": tag})
    hits = [it for it in store.data.values()]
    items = conn(store, search=lambda q: hits).reprobe(["Globex"])["items"]
    assert {i["id"]: i.get("source_version") for i in items} == {
        "memories.u1/held": None,
        "memories.u1/live": tag,
    }
