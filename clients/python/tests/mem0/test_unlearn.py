"""T18 (unlearn.md §16) for the Mem0 connector: locate, remove, restore, reprobe and the guarded `add`, against the
strict Mem0 fakes and an in-process `StubServer` (no daemon, no network)."""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client, WithsayError
from withsay.mem0 import META_WITHHELD, Mem0Connector, WithsayStruck
from withsay.testing import StubServer
from withsay.unlearn import Original, Pending

if TYPE_CHECKING:
    from tests.mem0.conftest import FakeMemory, FakePlatform

USER = {"user_id": "u1"}
FACT = "Apply the 15% loyalty discount for Globex."
PH = "[withheld W-0042 #1]"


def pending(locator: str, act: str = "placeholder", **kw: Any) -> Pending:
    return Pending(n=1, channel="store:mem0:u1", locator=locator, act=act, placeholder=PH, pre_hs="h", **kw)


def conn(memory: Any, **kw: Any) -> Mem0Connector:
    return Mem0Connector(memory, filters=USER, session=None, **kw)


def test_channel_and_modes(mem: FakeMemory) -> None:
    c = conn(mem)
    assert (c.channel, c.can) == ("store:mem0:u1", ("placeholder", "delete"))
    assert conn(mem, name="mem0:custom").channel == "store:mem0:custom"


def test_not_reached_is_declared(mem: FakeMemory) -> None:
    assert any("history" in n for n in conn(mem).not_reached)


def test_a_platform_that_raises_on_a_missing_id_reads_as_absent(plat: FakePlatform) -> None:
    plat.allow_delete = True
    mid = plat.seed(FACT)
    c = conn(plat, platform=True)
    c.locate()
    assert c.remove(pending(mid, "delete")).state == "applied"  # the read-back `get` raises: the memory is absent
    assert c.restore(pending(mid, "delete"), Original(FACT, {})).state == "restored_new_id"


def test_locate_honours_limit_and_says_so(mem: FakeMemory) -> None:
    ids = [mem.seed(f"fact number {i}", {"k": i}) for i in range(5)]
    cut = conn(mem, limit=3).locate()
    assert [i.id for i in cut.items] == ids[:3] and cut.complete is False
    full = conn(mem, limit=10).locate()
    assert [i.id for i in full.items] == ids and full.complete is True
    assert full.items[1].metadata == {"k": 1} and full.items[1].text == "fact number 1"


def test_locate_fills_source_version_from_the_metadata_tag(mem: FakeMemory) -> None:
    mem.seed("tagged", {"source_version": "v-7"})
    mem.seed("untagged", {"k": 1})
    mem.seed("not a string", {"source_version": 7})
    assert [i.source_version for i in conn(mem).locate().items] == ["v-7", None, None]


def test_locate_pages_a_platform(plat: FakePlatform) -> None:
    ids = [plat.seed(f"fact number {i}") for i in range(230)]
    scan = conn(plat, platform=True).locate()
    assert [i.id for i in scan.items] == ids and scan.complete is True
    assert conn(plat, platform=True, limit=150).locate().complete is False


@pytest.mark.parametrize("fake", ["mem", "plat"])
def test_remove_writes_the_placeholder_and_key(fake: str, request: pytest.FixtureRequest) -> None:
    store: Any = request.getfixturevalue(fake)
    mid = store.seed(FACT, {"source": "chat"})
    other = store.seed("Lives in Lisbon.")
    c = conn(store, platform=fake == "plat")
    c.locate()
    store.calls.clear()
    out = c.remove(pending(mid))
    assert (out.state, out.readback, out.why) == ("applied", PH, None)
    assert store.rows[mid]["memory"] == PH
    assert store.rows[mid]["metadata"] == {"source": "chat", META_WITHHELD: "W-0042#1"}
    assert store.rows[other]["memory"] == "Lives in Lisbon."
    assert [n for n, _, _ in store.calls if n in ("update", "delete", "add")] == ["update"]


def test_remove_is_compare_and_set(mem: FakeMemory) -> None:
    mid = mem.seed(FACT)
    c = conn(mem)
    c.locate()
    mem.update(mid, text=FACT + " Edited.")
    mem.calls.clear()
    out = c.remove(pending(mid))
    assert (out.state, out.why) == ("skipped", "changed")
    assert mem.rows[mid]["memory"] == FACT + " Edited." and mem.calls_to("update") == []
    out = c.remove(pending("m-9999"))
    assert out.state == "skipped" and "last locate" in (out.why or "")


def test_remove_reports_an_immutable_memory_as_unknown(plat: FakePlatform) -> None:
    mid = plat.seed(FACT)
    plat.immutable.add(mid)
    c = conn(plat, platform=True)
    c.locate()
    out = c.remove(pending(mid))
    assert out.state == "unknown" and "Immutable" in (out.why or "")  # a raising update may have landed (§21.1)
    assert plat.rows[mid]["memory"] == FACT


def test_remove_needs_a_placeholder_of_the_daemons_form(mem: FakeMemory) -> None:
    mid = mem.seed(FACT)
    c = conn(mem)
    c.locate()
    out = c.remove(Pending(1, "store:mem0:u1", mid, "placeholder", placeholder="[redacted]", pre_hs="h"))
    assert out.state == "failed" and mem.rows[mid]["memory"] == FACT


def test_restore_on_a_replacing_store_is_exact(plat: FakePlatform) -> None:
    mid = plat.seed(FACT, {"source": "chat", "n": 3})
    c = conn(plat, platform=True)
    c.locate()
    assert c.remove(pending(mid)).state == "applied"
    out = c.restore(pending(mid), Original(FACT, {"source": "chat", "n": 3}))
    assert (out.state, out.readback, out.why) == ("restored", FACT, None)
    assert plat.rows[mid]["memory"] == FACT and plat.rows[mid]["metadata"] == {"source": "chat", "n": 3}


def test_restore_on_a_merging_store_reports_the_key_it_cannot_drop(mem: FakeMemory) -> None:
    mid = mem.seed(FACT, {"source": "chat"})
    c = conn(mem)
    c.locate()
    c.remove(pending(mid))
    out = c.restore(pending(mid), Original(FACT, {"source": "chat"}))
    assert out.state == "restored" and out.readback == FACT
    assert META_WITHHELD in (out.why or "")
    assert mem.rows[mid]["memory"] == FACT


def test_restore_is_refused_when_the_item_changed(mem: FakeMemory) -> None:
    mid = mem.seed(FACT)
    c = conn(mem)
    c.locate()
    c.remove(pending(mid))
    mem.update(mid, text="Somebody wrote this since.")
    out = c.restore(pending(mid), Original(FACT, {}))
    assert (out.state, out.why) == ("not_restored", "changed since it was withheld")
    assert mem.rows[mid]["memory"] == "Somebody wrote this since."
    mem.rows.pop(mid)
    assert c.restore(pending(mid), Original(FACT, {})).state == "not_restored"


@pytest.mark.parametrize("fake", ["mem", "plat"])
def test_delete_then_restore_reports_a_new_id(fake: str, request: pytest.FixtureRequest) -> None:
    store: Any = request.getfixturevalue(fake)
    store.allow_delete = True
    mid = store.seed(FACT, {"source": "chat"})
    keep = store.seed("Lives in Lisbon.")
    c = conn(store, platform=fake == "plat")
    c.locate()
    out = c.remove(pending(mid, "delete"))
    assert (out.state, out.readback) == ("applied", None)
    assert mid not in store.rows and keep in store.rows
    out = c.restore(pending(mid, "delete"), Original(FACT, {"source": "chat"}))
    assert out.state == "restored_new_id" and out.new_id and out.new_id != mid
    assert out.readback == FACT
    assert store.rows[out.new_id]["memory"] == FACT
    assert store.rows[out.new_id]["metadata"] == {"source": "chat", "withsay_restored": "W-0042#1"}  # a retry finds it
    assert store.rows[out.new_id]["user_id"] == "u1"
    # the re-insert is not a guarded write, so it is not refused for holding the withheld text
    assert store.calls_to("add")[-1][1]["infer"] is False


def test_reprobe_is_a_retrieval_route_that_never_claims_to_be_complete(mem: FakeMemory) -> None:
    mid = mem.seed(PH)
    mem.seed("Lives in Lisbon.")
    seen: list[str] = []

    def search(q: str) -> list[dict[str, Any]]:
        seen.append(q)
        return [{"id": mid, "memory": PH}]

    route = conn(mem, search=search).reprobe(["Globex discount", "loyalty"])
    assert seen == ["Globex discount", "loyalty"]
    assert route == {
        "kind": "retrieval",
        "name": "store:mem0:u1",
        "queries": ["Globex discount", "loyalty"],
        "items": [{"id": mid, "text": PH}],
        "complete": False,
    }


def test_add_refuses_withheld_content_and_says_which() -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 1, "id": "W-0042", "marker": 0, "range": [0, 12]}]})
        with Client(stub.endpoint) as client:
            mem = _Recorder()
            c = Mem0Connector(mem, filters=USER, session="s1", client=client)
            with pytest.raises(WithsayStruck) as exc:
                c.add([{"role": "user", "content": "fine"}, {"role": "user", "content": "repeats the memo"}])
            assert exc.value.withheld_id == "W-0042" and exc.value.code == "struck"
            with pytest.raises(AttributeError):
                _ = exc.value.erratum
            assert mem.added == []
            req = stub.ops("unlearn_scan")[-1]
            assert req["texts"] == ["fine", "repeats the memo"] and req["session"] == "s1"


def test_add_goes_through_when_nothing_is_withheld_or_the_daemon_predates_withholdings() -> None:
    with StubServer() as stub, Client(stub.endpoint) as client:
        mem = _Recorder()
        c = Mem0Connector(mem, filters=USER, session=None, client=client)
        c.add("ordinary text")
        stub.on("unlearn_scan", lambda _p: (_ for _ in ()).throw(WithsayError("unknown_op", "unknown op")))
        c.add("still ordinary")
        assert mem.added == ["ordinary text", "still ordinary"]


class _Recorder:
    def __init__(self) -> None:
        self.added: list[Any] = []

    def add(self, messages: Any, **kwargs: Any) -> None:
        self.added.append(messages)
