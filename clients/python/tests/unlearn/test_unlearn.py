"""T17 (client orchestration, offline, against StubServer and a fake connector) and the Python half of T16.

Every request is compared with spec/conformance/unlearn/wire.json key for key. No store package is imported.
"""

from __future__ import annotations

import codecs
import dataclasses
import re
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

from withsay import AsyncClient, Client, WithsayError
from withsay import unlearn as U
from withsay._proto import Hit
from withsay.revocation import Control, Source
from withsay.testing import StubServer
from withsay.unlearn import Subject

if TYPE_CHECKING:
    from tests.unlearn.conftest import FakeConnector

PLAN, EXTEND, APPLY, REPORT_APPLY, VERIFY, RESTORE, REPORT_RESTORE, SHOW, SHOW_LIST, SCAN, WITNESS, ERRATA = range(12)
Ex = Callable[[int], dict[str, Any]]
Story = Callable[[], "tuple[FakeConnector, FakeConnector]"]


def _subject(ex: Ex) -> Subject:
    s = ex(PLAN)["request"]["subject"]
    return Subject(
        s["id"], text=s["text"], markers=s["markers"], tags=s["tags"], scope=s["scope"], purpose=s["purpose"],
        derived=s["derived"],
    )  # fmt: skip


def _control(ex: Ex) -> Control:
    c = ex(VERIFY)["request"]["control"]
    return Control(Source(c["source"]["id"], text=c["source"]["text"]), c["markers"])


def _script(stub: StubServer, ex: Ex) -> None:
    stub.on("unlearn_plan", [ex(PLAN)["result"], ex(EXTEND)["result"]])
    stub.on("unlearn_apply", ex(APPLY)["result"])
    stub.on("unlearn_report", [ex(REPORT_APPLY)["result"], ex(REPORT_RESTORE)["result"]])
    stub.on("unlearn_verify", ex(VERIFY)["result"])
    stub.on("unlearn_restore", ex(RESTORE)["result"])
    stub.on("unlearn_show", lambda p: ex(SHOW)["result"] if p["id"] else ex(SHOW_LIST)["result"])
    stub.on("unlearn_scan", ex(SCAN)["result"])


def _same_requests(stub: StubServer, ex: Ex) -> None:
    assert stub.ops("unlearn_plan") == [ex(PLAN)["request"], ex(EXTEND)["request"]]
    assert stub.ops("unlearn_apply") == [ex(APPLY)["request"]]
    assert stub.ops("unlearn_report") == [ex(REPORT_APPLY)["request"], ex(REPORT_RESTORE)["request"]]
    assert stub.ops("unlearn_verify") == [ex(VERIFY)["request"]]
    assert stub.ops("unlearn_restore") == [ex(RESTORE)["request"]]
    assert stub.ops("unlearn_show") == [ex(SHOW)["request"], ex(SHOW_LIST)["request"], ex(SHOW)["request"]]
    assert stub.ops("unlearn_scan") == [ex(SCAN)["request"]]


def _story_checks(
    pl: U.Plan, ap: U.Applied, vr: U.Result, rs: U.Restored, one: Any, many: Any, hits: tuple[Hit, ...], ex: Ex
) -> None:
    assert (pl.status, pl.draft) == ("planned", "P-3f9a2c41") and pl.raw == ex(EXTEND)["result"]
    assert [o["n"] for o in pl.acted] == [0, 1, 2] and pl.looked_at == ()
    assert any(r["reason"].startswith("truncated") for r in pl.not_reached)
    assert pl.never == U.NOT_REACHED == tuple(ex(PLAN)["result"]["never"])
    assert (ap.status, ap.id, ap.recovery) == ("applied", "W-0042", "vault")
    assert [a["n"] for a in ap.acted] == [0, 1, 2] and ap.looked_at == ()
    assert ap.never == U.NOT_REACHED and len(ap.not_reached) == 2
    assert (vr.status, vr.sightings) == ("needs_attention", 0)  # as the daemon gave it, not upgraded
    assert vr.unobserved == ("vector-index:quotes", "store:langgraph:memories") and vr.acted == ()
    assert vr.statement == ex(VERIFY)["result"]["statement"] and vr.routes[0]["rule"] == "not_observed"
    assert vr.reasons == tuple(ex(VERIFY)["result"]["reasons"]) and len(vr.reasons) == 2
    assert vr.statement.startswith("needs attention: ") and "does not show the source is gone" not in vr.statement
    assert (rs.status, rs.id) == ("restored", "W-0042") and [a["n"] for a in rs.acted] == [0, 1, 2]
    assert isinstance(one, U.Manifest) and (one.state, one.salt_present, one.last_verify) == (
        "restored",
        True,
        "needs_attention",
    )
    assert [a["n"] for a in one.actions] == [0, 1, 2]
    assert isinstance(many, tuple) and [m.id for m in many] == ["W-0042"] and many[0].raw == one.raw
    assert hits == (Hit(0, "W-0042", 0, (17, 48)),)


def _fresh(ex: Ex, story: Story, monkeypatch: pytest.MonkeyPatch) -> tuple[FakeConnector, FakeConnector]:
    monkeypatch.setattr(U, "_MAX_CHANNELS", 1)  # two channels, so the second goes in with `extend`
    return story()


def test_story_sync(stub: StubServer, exchange: Ex, story: Story, monkeypatch: pytest.MonkeyPatch) -> None:
    mem0, lg = _fresh(exchange, story, monkeypatch)
    originals = {c.channel: dict(c.rows) for c in (mem0, lg)}
    _script(stub, exchange)
    with Client(stub.endpoint) as c:
        pl = U.plan(c, _subject(exchange), [mem0, lg], paths=["scratch/**"], recovery=True, session="ops-1")
        ap = U.apply(c, pl, [mem0, lg])
        assert mem0.rows["m1"][0] == "[withheld W-0042 #1]" and lg.rows["k7"][0] == "[withheld W-0042 #2]"
        assert mem0.rows["m2"] == originals["store:mem0:u1"]["m2"]  # an item no occurrence names is not touched
        vr = U.verify(
            c, "W-0042", [mem0, lg], queries=["Globex discount", "warehouse closing"], control=_control(exchange),
            unobserved=["vector-index:quotes"],
        )  # fmt: skip
        rs = U.restore(c, "W-0042", [mem0, lg])
        one, many = U.show(c, "W-0042"), U.show(c)
        hits = U.scan(c, exchange(SCAN)["request"]["texts"], session="ops-1")
    _story_checks(pl, ap, vr, rs, one, many, hits, exchange)
    _same_requests(stub, exchange)
    assert {c.channel: dict(c.rows) for c in (mem0, lg)} == originals  # byte-exact: text and metadata


async def test_story_async(stub: StubServer, exchange: Ex, story: Story, monkeypatch: pytest.MonkeyPatch) -> None:
    mem0, lg = _fresh(exchange, story, monkeypatch)

    class Async:  # coroutine methods over a fake: the async twins await them
        def __init__(self, c: FakeConnector) -> None:
            self.c, self.channel, self.can = c, c.channel, c.can

        async def locate(self) -> U.Scan:
            return self.c.locate()

        async def remove(self, a: U.Pending) -> U.Outcome:
            return self.c.remove(a)

        async def restore(self, a: U.Pending, o: U.Original) -> U.Outcome:
            return self.c.restore(a, o)

        async def reprobe(self, q: Any) -> Any:
            return self.c.reprobe(q)

    conns: list[Any] = [Async(mem0), Async(lg)]  # coroutine methods are outside the Protocol's sync types
    _script(stub, exchange)
    async with AsyncClient(stub.endpoint) as c:
        pl = await U.aplan(c, _subject(exchange), conns, paths=["scratch/**"], recovery=True, session="ops-1")
        ap = await U.aapply(c, pl, conns)
        vr = await U.averify(
            c, "W-0042", conns, queries=["Globex discount", "warehouse closing"], control=_control(exchange),
            unobserved=["vector-index:quotes"],
        )  # fmt: skip
        rs = await U.arestore(c, "W-0042", conns)
        one, many = await U.ashow(c, "W-0042"), await U.ashow(c)
        hits = await U.ascan(c, exchange(SCAN)["request"]["texts"], session="ops-1")
    _story_checks(pl, ap, vr, rs, one, many, hits, exchange)
    _same_requests(stub, exchange)


def test_async_connector_in_sync_function_is_an_error(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    class Co(fake):  # type: ignore[valid-type, misc]
        async def locate(self) -> U.Scan:
            return U.Scan((), True)

    with Client(stub.endpoint) as c, pytest.raises(TypeError, match="async twin"):
        U.plan(c, _subject(exchange), [Co("a:1", {})])
    assert stub.ops("unlearn_plan") == []


def test_plan_request_shape(stub: StubServer, exchange: Ex, fake: type[FakeConnector]) -> None:
    stub.on("unlearn_plan", exchange(PLAN)["result"])
    with Client(stub.endpoint) as c:
        U.plan(c, Subject("s", sha256="ab" * 32, markers=["twelve chars!"]))
        U.plan(c, Subject("s", text="t", markers=["twelve chars!"]), recovery=False)
    a, b = stub.ops("unlearn_plan")
    assert a["subject"].get("text") is None and a["subject"]["sha256"] == "ab" * 32
    assert (a["recovery"], b["recovery"]) == (None, "none") and a["context"] == {"harness": "sdk"}
    assert (a["channels"], a["extend"], a["scope_file"], a["paths"], a["also"]) == ([], None, "span", [], [])


def test_plan_pages_by_item_and_byte_limits(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector], monkeypatch: pytest.MonkeyPatch
) -> None:
    res = exchange(PLAN)["result"]
    stub.on("unlearn_plan", lambda _p: res)
    items = {f"i{n}": "x" * 10 for n in range(4500)}
    with Client(stub.endpoint) as c:
        U.plan(
            c, Subject("s", text="t", markers=["twelve chars!"]), [fake("big:1", items), fake("small:1", {"a": "b"})]
        )
    reqs = stub.ops("unlearn_plan")
    assert [len(r["channels"][0]["items"]) for r in reqs] == [2000, 2000, 500]
    assert [r["extend"] for r in reqs] == [None, "P-3f9a2c41", "P-3f9a2c41"]
    assert [ch["name"] for r in reqs for ch in r["channels"]] == ["big:1", "big:1", "big:1", "small:1"]
    assert all(ch["complete"] is True for r in reqs for ch in r["channels"])
    monkeypatch.setattr(U, "_MAX_BYTES", 25)
    pages = U._pages([{"name": "n", "items": [{"text": "x" * 10}] * 5}])
    assert [len(p[0]["items"]) for p in pages] == [2, 2, 1]
    assert [len(p[0]["items"]) for p in U._pages([{"name": "n", "items": [{"text": "y" * 99}] * 2}])] == [1, 1]


def test_apply_by_draft_id_sends_every_located_item(stub: StubServer, exchange: Ex, story: Story) -> None:
    mem0, _lg = story()
    stub.on("unlearn_apply", {**exchange(APPLY)["result"], "pending": []})
    with Client(stub.endpoint) as c:
        ap = U.apply(c, "P-3f9a2c41", [mem0])
    (req,) = stub.ops("unlearn_apply")
    assert [(i["channel"], i["id"]) for i in req["items"]] == [("store:mem0:u1", "m1"), ("store:mem0:u1", "m2")]
    assert stub.ops("unlearn_report") == [] and ap.status == "partly_applied"  # nothing pending, nothing to report


def test_connector_that_raises_is_reported_and_the_others_still_are(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    a, b = fake("a:1", {"i1": "one"}, fail="boom " * 100), fake("b:1", {"i2": "two"})
    pend = [
        {"n": n, "channel": ch, "locator": loc, "act": "placeholder", "pre_hs": "h",
         "placeholder": f"[withheld W-1 #{n}]"}
        for n, ch, loc in ((1, "store:a:1", "i1"), (2, "store:b:1", "i2"))
    ]  # fmt: skip
    stub.on("unlearn_apply", {**exchange(APPLY)["result"], "id": "W-1", "actions": [], "pending": pend})
    stub.on("unlearn_report", lambda p: {"id": p["id"], "status": "partly_applied", "actions": [
        {"n": r["n"], "state": r["state"], "receipt": "x"} for r in p["results"]]})  # fmt: skip
    with Client(stub.endpoint) as c:
        ap = U.apply(c, "P-1", [a, b])
    (rep,) = stub.ops("unlearn_report")
    assert [(r["n"], r["state"], r["readback"]) for r in rep["results"]] == [
        (1, "failed", None),
        (2, "applied", "[withheld W-1 #2]"),
    ]
    why = rep["results"][0]["why"]
    assert len(why) == 200 and why.startswith("boom boom")
    assert [x["n"] for x in ap.acted] == [2] and [x["n"] for x in ap.looked_at] == [1]
    assert ap.status == "partly_applied" and b.rows["i2"][0] == "[withheld W-1 #2]"


def test_connector_missing_for_a_pending_action_is_listed_not_reported(
    stub: StubServer, exchange: Ex, story: Story
) -> None:
    mem0, _lg = story()
    stub.on("unlearn_apply", exchange(APPLY)["result"])
    stub.on("unlearn_report", exchange(REPORT_APPLY)["result"])
    with Client(stub.endpoint) as c:
        ap = U.apply(c, "P-3f9a2c41", [mem0])
    (rep,) = stub.ops("unlearn_report")
    assert [r["n"] for r in rep["results"]] == [1]
    assert [(x["n"], x["state"]) for x in ap.looked_at] == [(2, "pending")]


def test_skipped_item_is_reported_skipped(stub: StubServer, exchange: Ex, story: Story) -> None:
    mem0, _lg = story()
    stub.on("unlearn_apply", exchange(APPLY)["result"])
    stub.on("unlearn_report", exchange(REPORT_APPLY)["result"])
    real = mem0.locate

    def stale() -> U.Scan:  # the item changes after `locate` read it
        s = real()
        mem0.rows["m1"] = ("edited by someone else", {})
        return s

    mem0.locate = stale  # type: ignore[method-assign]
    with Client(stub.endpoint) as c:
        U.apply(c, "P-3f9a2c41", [mem0])
    assert stub.ops("unlearn_report")[0]["results"][0]["state"] == "skipped"
    assert mem0.rows["m1"][0] == "edited by someone else"


@pytest.mark.parametrize("op", ["plan", "apply", "verify", "restore", "show", "scan"])
def test_a_daemon_error_reaches_the_caller(stub: StubServer, exchange: Ex, story: Story, op: str) -> None:
    def boom(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError("invalid_state", "no key or ledger")

    stub.on(f"unlearn_{op}", boom)
    mem0, _ = story()
    calls: dict[str, Callable[[Client], Any]] = {
        "plan": lambda c: U.plan(c, _subject(exchange), [mem0]),
        "apply": lambda c: U.apply(c, "P-1", [mem0]),
        "verify": lambda c: U.verify(c, "W-1", [mem0], queries=["q"]),
        "restore": lambda c: U.restore(c, "W-1", [mem0]),
        "show": lambda c: U.show(c, "W-1"),
        "scan": lambda c: U.scan(c, ["t"]),
    }
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        calls[op](c)
    assert e.value.code == "invalid_state"


def test_report_error_after_the_write_reaches_the_caller(stub: StubServer, exchange: Ex, story: Story) -> None:
    mem0, _ = story()
    stub.on("unlearn_apply", exchange(APPLY)["result"])

    def boom(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError("bad_request", "n is not pending")

    stub.on("unlearn_report", boom)
    with Client(stub.endpoint) as c, pytest.raises(WithsayError, match="not pending"):
        U.apply(c, "P-3f9a2c41", [mem0])
    assert mem0.rows["m1"][0] == "[withheld W-0042 #1]"  # the write happened; the caller learns the report failed


def test_unknown_op_is_an_error(stub: StubServer, exchange: Ex) -> None:
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.show(c, "W-1")
    assert e.value.code == "unknown_op"


def test_malformed_result_is_a_daemon_error(stub: StubServer, exchange: Ex) -> None:
    stub.on("unlearn_plan", {"status": "planned"})
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.plan(c, _subject(exchange))
    assert e.value.code == "internal"


def test_verify_sends_routes_as_given_and_lists_what_it_could_not_probe(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    res = exchange(VERIFY)["result"]
    stub.on("unlearn_verify", lambda _p: res)

    class NoComplete(fake):  # type: ignore[valid-type, misc]
        def reprobe(self, queries: Any) -> Any:
            return {"kind": "retrieval", "name": self.channel, "queries": list(queries), "items": []}

    class Broken(fake):  # type: ignore[valid-type, misc]
        def reprobe(self, queries: Any) -> Any:
            raise RuntimeError("search is down")

    a, b, silent = NoComplete("a:1", {}), Broken("b:1", {}), fake("c:1", {}, probe=False)
    with Client(stub.endpoint) as c:
        U.verify(c, "W-1", [a, b, silent], queries=["q"], unobserved=["x"])
        U.verify(c, "W-1", [a], routes=[{"kind": "resume", "name": "r", "checkpoint_b64": ""}])
    first, second = stub.ops("unlearn_verify")
    assert first["routes"] == [
        {"kind": "retrieval", "name": "store:a:1", "queries": ["q"], "items": []}
    ]  # no `complete`
    assert first["unobserved"] == ["x", "store:b:1", "store:c:1"]
    assert first["control"] is None and first["markers"] is None
    assert second["unobserved"] == ["store:a:1"]  # no queries: not probed, so listed
    assert second["routes"] == [{"kind": "resume", "name": "r", "checkpoint_b64": ""}]


def test_a_route_the_caller_gives_for_a_channel_is_not_also_unobserved(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    stub.on("unlearn_verify", exchange(VERIFY)["result"])
    mine = fake("a:1", {"x": "t"}, probe=False)  # a connector with no probe route of its own
    other = fake("b:1", {}, probe=False)
    route = {"kind": "retrieval", "name": "store:a:1", "queries": ["q"], "items": []}
    with Client(stub.endpoint) as c:
        U.verify(c, "W-1", [mine, other], routes=[route], unobserved=["store:a:1", "x"])
        U.verify(c, "W-1", [mine], routes=[route], queries=["q"])
    first, second = stub.ops("unlearn_verify")
    assert first["routes"] == [route] and first["unobserved"] == ["x", "store:b:1"]  # the daemon would refuse both
    assert second["routes"] == [route] and second["unobserved"] == []  # one route per name: the caller's stands
    assert "reprobe" not in mine.calls


async def test_async_verify_drops_a_channel_the_caller_gave_a_route_for(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    stub.on("unlearn_verify", exchange(VERIFY)["result"])
    route = {"kind": "retrieval", "name": "store:a:1", "queries": ["q"], "items": []}
    async with AsyncClient(stub.endpoint) as c:
        await U.averify(c, "W-1", [fake("a:1", {}, probe=False)], routes=[route])
    assert stub.ops("unlearn_verify")[0]["unobserved"] == []


def test_plan_sends_the_connectors_hints_and_nothing_it_does_not_have(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    stub.on("unlearn_plan", exchange(PLAN)["result"])

    class Hinted(fake):  # type: ignore[valid-type, misc]
        not_reached = ("the store's own history rows",)
        vector_column = None

    class Named(fake):  # type: ignore[valid-type, misc]
        vector_column = "embedding"

    with Client(stub.endpoint) as c:
        U.plan(c, _subject(exchange), [Hinted("a:1", {}), Named("b:1", {}), fake("c:1", {})])
    a, b, plain = stub.ops("unlearn_plan")[0]["channels"]
    assert (a["not_reached"], a["vector_column"]) == (["the store's own history rows"], None)  # null: not named
    assert "not_reached" not in b and b["vector_column"] == "embedding"
    assert "not_reached" not in plain and "vector_column" not in plain  # absent says nothing


@pytest.mark.parametrize("status", ["found", "not_observed", "incomplete", "needs_attention"])
def test_verify_status_is_the_daemons(stub: StubServer, exchange: Ex, status: str) -> None:
    stub.on("unlearn_verify", {**exchange(VERIFY)["result"], "status": status})
    with Client(stub.endpoint) as c:
        assert U.verify(c, "W-0042").status == status


def test_restore_gives_the_connector_the_exact_original(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    odd = "  tab\t nbsp" + chr(0xA0) + " crlf\r\n zwj" + chr(0x200D) + " e" + chr(0x301) + " \U0001f600 trailing \n"
    meta = {"k": [1, {"a": None}], "withsay_note": "x"}
    c1 = fake("mem0:u1", {"m1": "[withheld W-0042 #1]"})
    c1.placed["m1"] = "[withheld W-0042 #1]"
    res = exchange(RESTORE)["result"]
    res["pending"] = [{**res["pending"][0], "original": {"text": odd, "metadata": meta, "vector": "[1,2]"}}]
    stub.on("unlearn_restore", res)
    stub.on("unlearn_report", {"id": "W-0042", "status": "restored", "actions": [{"n": 1, "state": "restored"}]})
    with Client(stub.endpoint) as c:
        rs = U.restore(c, "W-0042", [c1])
    assert c1.rows["m1"] == (odd, meta)
    (o,) = c1.restored_with
    assert (o.text, dict(o.metadata), o.vector) == (odd, meta, "[1,2]")
    assert stub.ops("unlearn_report")[0]["results"] == [{"n": 1, "state": "restored", "readback": odd, "why": None}]
    assert "nbsp" not in repr(rs) and "original" not in repr(rs.raw)  # the withheld text is not kept in the result


def test_restore_dry_run_and_release_only_touch_no_channel(stub: StubServer, exchange: Ex, story: Story) -> None:
    mem0, lg = story()
    stub.on("unlearn_restore", exchange(RESTORE)["result"])
    with Client(stub.endpoint) as c:
        a = U.restore(c, "W-0042", [mem0, lg], dry_run=True)
        b = U.restore(c, "W-0042", [mem0, lg], release_only=True, channels=["store:mem0:u1"])
    assert mem0.calls == [] and lg.calls == [] and stub.ops("unlearn_report") == []
    r1, r2 = stub.ops("unlearn_restore")
    assert (r1["dry_run"], r2["release_only"], r2["channels"]) == (True, True, ["store:mem0:u1"])
    for r in (a, b):
        assert "loyalty" not in repr(r) and all(x["state"] == "pending" for x in r.looked_at)


def test_restore_that_found_a_change_is_not_restored(stub: StubServer, exchange: Ex, story: Story) -> None:
    mem0, lg = story()  # never applied, so the item is not the placeholder
    stub.on("unlearn_restore", exchange(RESTORE)["result"])
    stub.on("unlearn_report", lambda p: {"id": "W-0042", "status": "partly_restored", "actions": [
        {"n": r["n"], "state": r["state"]} for r in p["results"]]})  # fmt: skip
    mem0.placed["m1"] = lg.placed["k7"] = "[withheld]"
    with Client(stub.endpoint) as c:
        rs = U.restore(c, "W-0042", [mem0, lg])
    assert [(x["n"], x["state"]) for x in rs.looked_at] == [(1, "not_restored"), (2, "not_restored")]
    assert stub.ops("unlearn_report")[0]["results"][0]["why"] == "changed since it was withheld"


def test_show_one_and_list(stub: StubServer, exchange: Ex) -> None:
    stub.on("unlearn_show", lambda p: exchange(SHOW)["result"] if p["id"] else exchange(SHOW_LIST)["result"])
    with Client(stub.endpoint) as c:
        m = U.show(c, "W-0042")
        assert isinstance(m, U.Manifest) and (m.label, m.recovery, m.sightings) == ("globex-pricing", "vault", 0)
        (only,) = U.show(c)  # type: ignore[misc]
    assert only == m


def test_scan_request_and_withhold_spans(stub: StubServer, exchange: Ex) -> None:
    stub.on("unlearn_scan", exchange(SCAN)["result"])
    texts = exchange(SCAN)["request"]["texts"]
    with Client(stub.endpoint) as c:
        hits = U.scan(c, texts, session="ops-1")
        U.scan(c, ["t"], record=False)
        U.scan(c, ["t"], site="context")
    assert stub.ops("unlearn_scan") == [
        exchange(SCAN)["request"],
        {"texts": ["t"], "session": None, "record": False},
        {"texts": ["t"], "session": None, "record": True, "site": "context"},
    ]
    assert U.withhold_spans(texts[0], hits, 0) == "Yes, you get the [withheld W-0042] on this renewal."
    assert U.withhold_spans(texts[1], hits, 1) == texts[1]


def test_withhold_spans_uses_byte_ranges() -> None:
    text = "café \U0001f600 secret one, secret two."
    raw = text.encode()
    a = raw.index(b"secret one")
    b = raw.index(b"secret two")
    hits = [Hit(0, "W-1", 0, (b, b + 10)), Hit(0, "W-1", 0, (a, a + 10)), Hit(1, "W-9", 0, (0, 4)), Hit(0, "W-3", 1)]
    assert U.withhold_spans(text, hits, 0) == "café \U0001f600 [withheld W-1], [withheld W-1]."
    over = [Hit(0, "W-1", 0, (a, a + 6)), Hit(0, "W-2", 0, (a + 3, a + 10))]
    assert U.withhold_spans(text, over, 0) == "café \U0001f600 [withheld W-1], secret two."
    with pytest.raises(ValueError, match="outside"):
        U.withhold_spans("abc", [Hit(0, "W-1", 0, (1, 9))], 0)
    with pytest.raises(UnicodeDecodeError):
        U.withhold_spans("é", [Hit(0, "W-1", 0, (1, 2))], 0)


def test_two_connectors_for_one_channel_or_a_bad_channel_name_is_an_error(
    stub: StubServer, exchange: Ex, fake: type[FakeConnector]
) -> None:
    with Client(stub.endpoint) as c:
        with pytest.raises(ValueError, match="two connectors"):
            U.plan(c, _subject(exchange), [fake("a:1", {}), fake("a:1", {})])
        bad = fake("a:1", {})
        bad.channel = "mem0:u1"
        with pytest.raises(ValueError, match="store:"):
            U.plan(c, _subject(exchange), [bad])
    assert stub.ops("unlearn_plan") == []


# --- T16 (Python half) and the module's promises ---


RESULTS = (U.Plan, U.Applied, U.Result, U.Restored, U.Manifest)


@pytest.mark.parametrize("cls", RESULTS)
def test_results_have_no_success_flag_and_no_truth_value(cls: type) -> None:
    names = {f.name for f in dataclasses.fields(cls)}
    flags = {"ok", *codecs.decode("cnffrq pyrna qbar", "rot13").split()}
    assert not names & flags and not any(hasattr(cls, n) for n in flags)
    assert not any(hasattr(cls, m) for m in ("__bool__", "__len__"))


@pytest.mark.parametrize("cls", [U.Plan, U.Applied, U.Result, U.Restored])
def test_results_carry_the_three_lists(cls: type) -> None:
    assert {"status", "acted", "looked_at", "not_reached", "never", "raw"} <= {f.name for f in dataclasses.fields(cls)}


def test_header_and_not_reached_are_the_wire_fixture(exchange: Ex) -> None:
    assert tuple(exchange(PLAN)["result"]["never"]) == U.NOT_REACHED and len(U.NOT_REACHED) == 12
    assert U.HEADER == "Withsay changes no model. A withholding acts on the channels listed below and on nothing else."


_ROT13 = (
    "sbetbggra sbetbg sbetrg pbagnvarq qryrgrq pyrna fnsr pbzcyvnag pbzcyvnapr tbar renfrq chetrq erzbirq cnffrq "
    "hayrnearq"
)
_BANNED = codecs.decode(_ROT13, "rot13").split()


def test_wording_t16() -> None:
    src = Path(U.__file__).read_text()
    for (
        fixed
    ) in U.NOT_REACHED:  # the twelve fixed strings are shared with Rust and TypeScript and are not ours to reword
        src = src.replace(fixed, "")
    stems = "|".join(w + r"\w*" if w.startswith("forg") else w for w in _BANNED)
    found = re.findall(rf"\b(?:{stems}|{codecs.decode('qryrgrq rireljurer', 'rot13')})\b", src, re.IGNORECASE)
    assert found == []


def test_importing_the_module_imports_no_store_package() -> None:
    code = (
        "import sys, withsay.unlearn\n"
        "bad = [m for m in sys.modules if m.split('.')[0] in "
        "{'mem0','graphiti_core','langgraph','psycopg','psycopg2','pgvector','langchain','langchain_core','numpy'}]\n"
        "print(bad)\n"
    )
    out = subprocess.run([sys.executable, "-I", "-c", code], capture_output=True, text=True, check=True)
    assert out.stdout.strip() == "[]"
