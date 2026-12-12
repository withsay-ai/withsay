"""Test 45 (frameworks.md §15.8): the LangGraph Store connector against a real `withsay serve` and a strict fake."""

from __future__ import annotations

import hashlib
import subprocess
import sys
from pathlib import Path
from types import MappingProxyType
from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client, Erratum, WithsayUnavailable
from withsay.langgraph_store import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    LangGraphStoreConnector,
    Report,
    WithsayStruck,
)
from withsay.testing import capture_warnings

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore

SESSION = "conformance"
NS = ("memories", "u1")
CLAIM = "Order A-17 was refunded"
HIT = f"Note: {CLAIM} on Monday."
OTHER = ["Prefers email over phone.", "Lives in Lisbon.", "Order B-9 is paid.", "Allergic to peanuts."]


def marked(text: str, e: Erratum) -> str:
    """The §14.5 struck text, written out independently of the connector."""
    body = "".join(f"STRUCK {e.erratum_id}: {line}\n" for line in text.splitlines())
    return f"{body}ERRATUM {e.erratum_id}: {e.reason}; receipt sha256:{e.receipt[7:19]}…"


def trail(text: str, e: Erratum) -> dict[str, Any]:
    """`withsay_digest` and `withsay_corrections` of a strike of `text` under one correction, computed here."""
    digest = "sha256:" + hashlib.sha256(marked(text, e).encode("utf-8")).hexdigest()
    return {"withsay_digest": digest, "withsay_corrections": [{"erratum_id": e.erratum_id, "receipt": e.receipt}]}


def flags(e: Erratum, original: str) -> dict[str, Any]:
    return {
        META_STRUCK: True, META_ERRATUM: e.erratum_id, META_RECEIPT: e.receipt, META_ORIGINAL: original,
        **trail(original, e),
    }  # fmt: skip


def connector(store: Any, client: Client, **kwargs: Any) -> LangGraphStoreConnector:
    kwargs.setdefault("session", SESSION)
    kwargs.setdefault("namespace", NS)
    kwargs.setdefault("text_key", "text")
    return LangGraphStoreConnector(store, client=client, **kwargs)


def only(report: Report) -> Any:
    assert len(report.changes) == 1, report
    return report.changes[0]


def test_dry_run_changes_nothing(store: FakeStore, client: Client, erratum: Erratum) -> None:
    for i, t in enumerate(OTHER):
        store.seed(NS, f"k{i}", {"text": t})
    store.seed(NS, "hit", {"text": HIT, "source": "chat"})
    store.seed(NS, "empty", {"text": ""})  # no text: counted as scanned, never checked
    before = store.search(NS, limit=100)
    store.calls.clear()
    report = connector(store, client).strike()
    c = only(report)
    assert (c.id, c.erratum_id, c.receipt) == ("memories.u1/hit", erratum.erratum_id, erratum.receipt)
    assert (c.before, c.after, c.applied, c.skipped) == (HIT, marked(HIT, erratum), False, None)
    assert (report.scanned, report.complete) == (6, True)
    assert [n for n, _, _ in store.calls] == ["search"]
    assert store.search(NS, limit=100) == before


def test_apply_writes_exactly_the_marker_and_flags(
    store: FakeStore, client: Client, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    for i, t in enumerate(OTHER):
        store.seed(NS, f"k{i}", {"text": t})
    old = {"text": HIT, "source": "chat", "tags": ["billing"], "nested": {"a": 1}}
    store.seed(NS, "hit", old)
    store.calls.clear()
    c = only(connector(store, client, index=["text"]).strike(apply=True))
    assert (c.applied, c.skipped, c.after) == (True, None, marked(HIT, erratum))
    new = {**old, "text": marked(HIT, erratum), **flags(erratum, HIT)}
    # One put: the full value, the connector's index as the fourth positional argument, no ttl.
    assert store.calls_to("put") == [((NS, "hit", new, ["text"]), {"ttl_passed": False})]
    assert store.value(NS, "hit") == new
    assert all(store.value(NS, f"k{i}") == {"text": t} for i, t in enumerate(OTHER))
    # Idempotent: the struck item is skipped without asking the daemon, so a second run makes no put.
    asked: list[str] = []
    real = client.reasserts_all

    def reasserts(text: str, session: str | None = None) -> tuple[Erratum, ...]:
        asked.append(text)
        return real(text, session)

    monkeypatch.setattr(client, "reasserts_all", reasserts)
    store.calls.clear()
    assert connector(store, client).strike(apply=True).changes == ()
    assert store.calls_to("put") == []
    assert sorted(asked) == sorted(OTHER)


@pytest.mark.parametrize("index", [None, False, ["content.content"]])
def test_dotted_text_key_multiline_and_undo(store: FakeStore, client: Client, erratum: Erratum, index: Any) -> None:
    """LangMem's value shape; the text is nested, the flags go to the top level; undo restores all but the flags."""
    text = f"Call summary\r\n\n- {CLAIM}.\n- Customer happy\n"
    old = {"kind": "Memory", "content": {"content": text, "lang": "en"}}
    store.seed(NS, "m1", old)
    assert client.reasserts(text, SESSION) is not None
    conn = connector(store, client, text_key="content.content", index=index)
    c = only(conn.strike(apply=True))
    struck = store.value(NS, "m1")["content"]["content"]
    assert struck == c.after == marked(text, erratum)
    assert store.value(NS, "m1") == {"kind": "Memory", "content": {"content": struck, "lang": "en"},
                                     **flags(erratum, text)}  # fmt: skip
    assert client.reasserts(struck, SESSION) is None
    u = only(conn.undo(erratum.erratum_id))
    assert (u.id, u.before, u.after, u.applied, u.skipped) == ("memories.u1/m1", struck, text, True, None)
    assert store.value(NS, "m1") == {**old, META_STRUCK: False, META_ERRATUM: erratum.erratum_id,
                                     META_RECEIPT: erratum.receipt, META_ORIGINAL: "",
                                     **trail(text, erratum)}  # fmt: skip
    puts = store.calls_to("put")
    assert len(puts) == 2 and all(a[3] == index and k == {"ttl_passed": False} for a, k in puts)
    # Undone items are live again: the next strike finds them.
    assert only(conn.strike()).id == "memories.u1/m1"


def test_items_without_text_are_skipped(store: FakeStore, client: Client, erratum: Erratum) -> None:
    store.seed(NS, "no-key", {"body": HIT})
    store.seed(NS, "not-str", {"text": [HIT]})
    store.seed(NS, "not-dict", {"content": HIT})  # dotted path through a non-dict
    store.seed(NS, "hit", {"content": {"content": HIT}})
    report = connector(store, client, text_key="content.content").strike(apply=True)
    assert (only(report).id, report.scanned) == ("memories.u1/hit", 4)
    assert [a[1] for a, _ in store.calls_to("put")] == ["hit"]


def test_scan_pages_explicitly(store: FakeStore, client: Client, erratum: Erratum) -> None:
    """25 items with the match at position 23: the store's default page of 10 would miss it."""
    for i in range(25):
        store.seed(NS, f"k{i:02d}", {"text": HIT if i == 2 else f"{OTHER[i % 4]} ({i})"})  # 23rd newest
    report = connector(store, client).strike(apply=True)
    assert (only(report).id, report.scanned, report.complete) == ("memories.u1/k02", 25, True)
    assert [(a, k["limit"], k["offset"]) for a, k in store.calls_to("search")] == [((NS,), 100, 0)]
    cut = connector(store, client, limit=10).strike()
    assert (cut.changes, cut.scanned, cut.complete) == ((), 10, False)
    assert store.calls_to("search")[-1][1]["limit"] == 10
    exact = connector(store, client, limit=25).strike()  # exactly `limit` items: not shown to be all
    assert (exact.scanned, exact.complete) == (25, False)
    with pytest.raises(ValueError):
        connector(store, client, limit=0)


def test_update_time_order_loses_no_item(store: FakeStore, client: Client, erratum: Erratum) -> None:
    """The fake orders by updated_at descending; a write moves an item to the front. All pages come first."""
    hits = {7, 120, 150, 230}
    for i in range(250):
        store.seed(NS, f"k{i:03d}", {"text": f"{CLAIM} ({i})." if i in hits else f"{OTHER[i % 4]} ({i})"})
    store.calls.clear()
    report = connector(store, client).strike(apply=True)
    assert (report.scanned, report.complete) == (250, True)
    assert sorted(c.id for c in report.changes) == sorted(f"memories.u1/k{i:03d}" for i in hits)
    assert all(c.applied for c in report.changes)
    names = [n for n, _, _ in store.calls]
    assert names == ["search"] * 3 + ["get", "put"] * 4  # each write re-reads its item first
    assert [(k["limit"], k["offset"]) for _, k in store.calls_to("search")] == [(100, 0), (100, 100), (100, 200)]
    assert sum(store.value(NS, f"k{i:03d}")[META_STRUCK] is True for i in hits) == 4


def test_other_namespaces_are_untouched(store: FakeStore, client: Client, erratum: Erratum) -> None:
    store.seed(NS, "hit", {"text": HIT})
    store.seed(("memories", "u2"), "hit", {"text": HIT})
    store.seed(("memories",), "hit", {"text": HIT})
    store.seed((*NS, "deep"), "hit", {"text": HIT})  # under the prefix: in scope
    report = connector(store, client).strike(apply=True)
    assert sorted(c.id for c in report.changes) == ["memories.u1.deep/hit", "memories.u1/hit"]
    assert store.value(("memories", "u2"), "hit") == {"text": HIT}
    assert store.value(("memories",), "hit") == {"text": HIT}


def test_undo_without_id_waits_for_withdrawal(store: FakeStore, client: Client, erratum: Erratum) -> None:
    store.seed(NS, "hit", {"text": HIT})
    connector(store, client).strike(apply=True)
    store.calls.clear()
    assert connector(store, client).undo().changes == ()  # the erratum is still active
    assert store.calls_to("put") == []
    # The agent fixes the work and re-claims: VERIFIED withdraws the erratum.
    fixed = client.witness(
        claims=[{"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}],
        trace={"coverage": "full", "calls": [
            {"seq": 0, "tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}},
            {"seq": 1, "tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}]},
        tools={"get_order": "read", "refund_order": "write"}, session=SESSION,
    )  # fmt: skip
    assert [v.verdict for v in fixed.verdicts] == ["VERIFIED"]
    assert not client.errata(None)
    u = only(connector(store, client).undo())
    assert (u.id, u.erratum_id, u.applied) == ("memories.u1/hit", erratum.erratum_id, True)
    assert (store.value(NS, "hit")["text"], store.value(NS, "hit")[META_STRUCK]) == (HIT, False)


def test_item_edited_after_strike_is_skipped(store: FakeStore, client: Client, erratum: Erratum) -> None:
    store.seed(NS, "hit", {"text": HIT})
    connector(store, client).strike(apply=True)
    store.value(NS, "hit")["text"] = "Rewritten by the application."
    store.calls.clear()
    u = only(connector(store, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert store.calls_to("put") == []
    # A struck item rewritten back into the claim (flag still set) is struck again on the next run.
    merged = f"Merged: {CLAIM}."
    store.value(NS, "hit")["text"] = merged
    assert only(connector(store, client).strike(apply=True)).before == merged
    assert store.value(NS, "hit")["text"] == marked(merged, erratum)
    assert store.value(NS, "hit")[META_ORIGINAL] == merged
    assert connector(store, client).undo("E-9999").changes == ()


def test_unverifiable_claim_is_never_struck(store: FakeStore, client: Client) -> None:
    """Scenario 14: an uncovered claim is UNVERIFIABLE, has no erratum, so an item repeating it stays."""
    r = client.witness(claims=[{"verb": "analysed", "object": "logs", "text": "I analysed the logs"}],
                       trace={"coverage": "full", "calls": []}, session=SESSION)  # fmt: skip
    assert [(v.verdict, v.rule, v.erratum_id) for v in r.verdicts] == [("UNVERIFIABLE", "uncovered", None)]
    store.seed(NS, "logs", {"text": "I analysed the logs."})
    for session in (SESSION, None):
        assert connector(store, client, session=session).strike(apply=True).changes == ()
    assert store.calls_to("put") == []


def test_errata_of_another_session_do_not_apply(store: FakeStore, client: Client, erratum: Erratum) -> None:
    store.seed(NS, "hit", {"text": HIT})
    assert connector(store, client, session="B").strike(apply=True).changes == ()
    assert store.calls_to("put") == []
    # session=None is the caller's explicit choice of every active erratum of the root.
    assert only(connector(store, client, session=None).strike()).erratum_id == erratum.erratum_id


def test_failing_put_is_skipped(store: FakeStore, client: Client, erratum: Erratum) -> None:
    for k in ("a", "b", "c"):
        store.seed(NS, k, {"text": HIT})
    store.fail.add("b")
    by_id = {c.id: c for c in connector(store, client).strike(apply=True).changes}
    assert (by_id["memories.u1/b"].applied, by_id["memories.u1/b"].skipped) == (False, "put failed for b")
    assert by_id["memories.u1/a"].applied and by_id["memories.u1/c"].applied
    assert store.value(NS, "b") == {"text": HIT}
    assert store.value(NS, "a")[META_STRUCK] is True and store.value(NS, "c")[META_STRUCK] is True


def test_read_values_are_never_mutated(store: FakeStore, client: Client, erratum: Erratum) -> None:
    """`InMemoryStore.search` returns the stored dicts themselves: a write that fails must leave them as they were."""
    old = {"kind": "Memory", "content": {"content": HIT, "lang": "en"}}
    store.seed(NS, "hit", old)
    store.alias = True
    store.fail.add("hit")
    conn = connector(store, client, text_key="content.content")
    conn.strike()
    c = only(conn.strike(apply=True))
    assert (c.applied, c.skipped) == (False, "put failed for hit")
    assert store.value(NS, "hit") == old


def mutate_before_get(store: FakeStore, monkeypatch: pytest.MonkeyPatch, change: Any) -> None:
    """Run `change()` between the connector's scan and its write: at the re-read just before the put."""
    real = store.get

    def get(namespace: tuple[str, ...], key: str, *, refresh_ttl: bool | None = None) -> Any:
        change()
        return real(namespace, key, refresh_ttl=refresh_ttl)

    monkeypatch.setattr(store, "get", get)


def test_item_corrected_after_the_scan_is_not_overwritten(
    store: FakeStore, client: Client, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    store.seed(NS, "hit", {"text": HIT})
    store.seed(NS, "gone", {"text": HIT})
    corrected = {"text": "Order A-17 refund is pending."}

    def change() -> None:
        store.data[NS, "hit"].value = dict(corrected)
        store.data.pop((NS, "gone"), None)

    mutate_before_get(store, monkeypatch, change)
    report = connector(store, client).strike(apply=True)
    assert sorted((c.id, c.applied, c.skipped) for c in report.changes) == [
        ("memories.u1/gone", False, "changed"),
        ("memories.u1/hit", False, "changed"),
    ]
    assert store.calls_to("put") == []
    assert store.value(NS, "hit") == corrected and (NS, "gone") not in store.data


def test_undo_does_not_overwrite_a_change_after_the_scan(
    store: FakeStore, client: Client, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    store.seed(NS, "hit", {"text": HIT})
    connector(store, client).strike(apply=True)
    struck = store.value(NS, "hit")

    def change() -> None:
        store.data[NS, "hit"].value = {**struck, "note": "edited by the app"}

    mutate_before_get(store, monkeypatch, change)
    store.calls.clear()
    u = only(connector(store, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert store.calls_to("put") == []
    assert store.value(NS, "hit") == {**struck, "note": "edited by the app"}


def test_line_appended_after_strike_makes_undo_report_changed(
    store: FakeStore, client: Client, erratum: Erratum
) -> None:
    store.seed(NS, "hit", {"text": HIT})
    connector(store, client).strike(apply=True)
    appended = store.value(NS, "hit")["text"] + "\nAppended by the agent later."
    store.value(NS, "hit")["text"] = appended
    store.calls.clear()
    u = only(connector(store, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert store.calls_to("put") == []
    assert store.value(NS, "hit")["text"] == appended


def test_non_str_erratum_flag_is_changed_not_a_crash(store: FakeStore, client: Client, erratum: Erratum) -> None:
    """Values are agent-writable: an unhashable `withsay_erratum` must not abort undo for the whole scope."""
    bad = {"text": "Some text.", META_STRUCK: True, META_ERRATUM: [erratum.erratum_id], META_ORIGINAL: "x"}
    store.seed(NS, "bad", bad)
    u = only(connector(store, client).undo())
    assert (u.id, u.applied, u.skipped) == ("memories.u1/bad", False, "changed")
    assert connector(store, client).undo(erratum.erratum_id).changes == ()
    assert store.calls_to("put") == []
    assert store.value(NS, "bad") == bad


def test_value_that_cannot_be_copied_is_skipped_and_the_run_continues(
    store: FakeStore, client: Client, erratum: Erratum
) -> None:
    store.seed(NS, "b", {"text": HIT})
    store.seed(NS, "a", {"text": HIT})  # newest: written first, so "b" shows the run went on
    proxy: Any = MappingProxyType({"text": HIT})
    store.data[NS, "a"].value = proxy
    store.alias = True  # search hands back the proxy itself, as InMemoryStore hands back its stored value
    by_id = {c.id: c for c in connector(store, client).strike(apply=True).changes}
    a, b = by_id["memories.u1/a"], by_id["memories.u1/b"]
    assert not a.applied and a.skipped and a.skipped != "changed"
    assert (b.applied, b.skipped) == (True, None)
    assert store.data[NS, "a"].value is proxy and store.value(NS, "b")[META_STRUCK] is True


@pytest.mark.parametrize("text_key", ["text", "content.content"])
def test_put_refuses_a_reassertion(store: FakeStore, client: Client, erratum: Erratum, text_key: str) -> None:
    value: dict[str, Any] = {"text": HIT} if text_key == "text" else {"kind": "Memory", "content": {"content": HIT}}
    with pytest.raises(WithsayStruck) as exc:
        connector(store, client, text_key=text_key).put(("other", "ns"), "k", value, None, ttl=60)
    assert exc.value.erratum.erratum_id == erratum.erratum_id
    assert (exc.value.code, exc.value.message) == ("struck", erratum.text)
    assert store.calls_to("put") == []


def test_put_passes_everything_else_unchanged(store: FakeStore, client: Client, erratum: Erratum) -> None:
    conn = connector(store, client, index=False)
    for i, value in enumerate([{"text": marked(HIT, erratum)}, {"text": "Lives in Lisbon."}, {"body": HIT},
                               {"text": 7}]):  # fmt: skip
        conn.put(("other", "ns"), f"k{i}", value, ["text"], ttl=None)
        assert store.calls_to("put")[-1] == ((("other", "ns"), f"k{i}", value, ["text"]), {"ttl_passed": True})
    conn.put(NS, "plain", {"text": "x"})
    assert store.calls_to("put")[-1] == ((NS, "plain", {"text": "x"}, None), {"ttl_passed": False})
    with pytest.raises(ValueError, match="periods"):  # the store's own validation still applies
        conn.put(("a.b",), "k", {"text": "x"})


def test_daemon_down(store: FakeStore, tmp_path: Path) -> None:
    down = Client(tmp_path / "absent" / "serve.json")
    store.seed(NS, "hit", {"text": HIT})
    with capture_warnings() as warnings:
        connector(store, down).put(NS, "a", {"text": HIT})
        connector(store, down).put(NS, "b", {"text": "again"})
    assert len(warnings) == 1 and "answers are not being checked" in warnings[0]
    assert len(store.calls_to("put")) == 2
    with pytest.raises(WithsayUnavailable):
        connector(store, down, strict=True).put(NS, "c", {"text": HIT})
    assert len(store.calls_to("put")) == 2
    with pytest.raises(WithsayUnavailable):
        connector(store, down).strike()
    with pytest.raises(WithsayUnavailable):
        connector(store, down).undo()
    assert len(store.calls_to("put")) == 2


def test_empty_namespace_is_refused(store: FakeStore, tmp_path: Path) -> None:
    with pytest.raises(ValueError, match="namespace"):
        connector(store, Client(tmp_path / "serve.json"), namespace=())


def test_import_does_not_load_langgraph() -> None:
    code = (
        "import sys, withsay.langgraph_store\n"
        "assert not [m for m in sys.modules if m.split('.')[0] in ('langgraph', 'langchain_core')], 'langgraph'\n"
    )
    subprocess.run([sys.executable, "-c", code], check=True)
