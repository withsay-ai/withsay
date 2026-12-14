"""Test 41 (frameworks.md §14.7): the Mem0 connector against a real `withsay serve` and strict Mem0 fakes."""

from __future__ import annotations

import hashlib
import subprocess
import sys
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client, Erratum, WithsayUnavailable
from withsay._strike import NO_PRECONDITION
from withsay.mem0 import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    Mem0Connector,
    Mem0Report,
    WithsayStruck,
)
from withsay.testing import capture_warnings

if TYPE_CHECKING:
    from tests.mem0.conftest import FakeMemory, FakePlatform

SESSION = "conformance"
USER = {"user_id": "u1"}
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


def connector(memory: Any, client: Client, **kwargs: Any) -> Mem0Connector:
    kwargs.setdefault("session", SESSION)
    return Mem0Connector(memory, filters=USER, client=client, **kwargs)


def only(report: Mem0Report) -> Any:
    assert len(report.changes) == 1, report
    return report.changes[0]


def test_dry_run_changes_nothing(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    ids = [mem.seed(t) for t in OTHER[:2]] + [mem.seed(HIT, {"source": "chat"})] + [mem.seed(t) for t in OTHER[2:]]
    mem.seed("")  # no text: counted as scanned, never checked
    before = mem.get_all(filters=USER, top_k=100)
    mem.calls.clear()
    report = connector(mem, client).strike()
    c = only(report)
    assert (c.memory_id, c.erratum_id, c.receipt) == (ids[2], erratum.erratum_id, erratum.receipt)
    assert (c.before, c.after, c.applied, c.skipped) == (HIT, marked(HIT, erratum), False, None)
    assert (report.scanned, report.complete) == (6, True)
    assert [n for n, _, _ in mem.calls] == ["get_all"]
    assert mem.get_all(filters=USER, top_k=100) == before


def test_apply_writes_exactly_the_marker_and_metadata(
    mem: FakeMemory, client: Client, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    others = [mem.seed(t) for t in OTHER]
    mid = mem.seed(HIT, {"source": "chat"})
    mem.calls.clear()
    c = only(connector(mem, client).strike(apply=True))
    assert (c.applied, c.skipped, c.after) == (True, None, marked(HIT, erratum))
    meta = {"source": "chat", META_STRUCK: True, META_ERRATUM: erratum.erratum_id, META_RECEIPT: erratum.receipt,
            META_ORIGINAL: HIT, **trail(HIT, erratum)}  # fmt: skip
    assert mem.calls_to("update") == [((mid,), {"text": marked(HIT, erratum), "metadata": meta})]
    assert mem.rows[mid]["memory"] == marked(HIT, erratum)
    assert mem.rows[mid]["metadata"] == meta
    assert all(mem.rows[o]["memory"] == t and mem.rows[o]["metadata"] == {} for o, t in zip(others, OTHER, strict=True))
    assert [(h["event"], h["old_memory"]) for h in mem.history(mid)] == [("ADD", None), ("UPDATE", HIT)]
    # Idempotent: the struck memory is skipped without asking the daemon, so a second run makes no update call.
    asked: list[str] = []
    real = client.reasserts_all

    def reasserts(text: str, session: str | None = None) -> tuple[Erratum, ...]:
        asked.append(text)
        return real(text, session)

    monkeypatch.setattr(client, "reasserts_all", reasserts)
    mem.calls.clear()
    assert connector(mem, client).strike(apply=True).changes == ()
    assert mem.calls_to("update") == []
    assert asked == OTHER


def test_multiline_struck_copy_no_longer_reasserts(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    text = f"Call summary\r\n\n- {CLAIM}.\n- Customer happy\n"
    mid = mem.seed(text, {"source": "chat"})
    assert client.reasserts(text, SESSION) is not None
    c = only(connector(mem, client).strike(apply=True))
    struck = mem.rows[mid]["memory"]
    assert struck == c.after == marked(text, erratum)
    assert client.reasserts(struck, SESSION) is None
    # undo(erratum_id) restores byte-identical, flag false, other metadata intact, the trail kept.
    u = only(connector(mem, client).undo(erratum.erratum_id))
    assert (u.memory_id, u.before, u.after, u.applied, u.skipped) == (mid, struck, text, True, None)
    assert mem.rows[mid]["memory"] == text
    assert mem.rows[mid]["metadata"] == {"source": "chat", META_STRUCK: False, META_ERRATUM: erratum.erratum_id,
                                         META_RECEIPT: erratum.receipt, META_ORIGINAL: "",
                                         **trail(text, erratum)}  # fmt: skip
    # Undone memories are live again: the next strike finds them.
    assert only(connector(mem, client).strike()).memory_id == mid


def test_scan_is_bounded_explicitly(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    ids = [mem.seed(f"{OTHER[i % 4]} ({i})") for i in range(40)] + [mem.seed(HIT)]
    ids += [mem.seed(OTHER[0]) for _ in range(4)]
    report = connector(mem, client).strike(apply=True)
    assert (only(report).memory_id, report.scanned, report.complete) == (ids[40], 45, True)
    assert all(k["top_k"] == 10_000 for _, k in mem.calls_to("get_all"))
    cut = connector(mem, client, limit=10).strike()
    assert (cut.changes, cut.scanned, cut.complete) == ((), 10, False)
    with pytest.raises(ValueError):
        connector(mem, client, limit=0)


def test_undo_without_id_waits_for_withdrawal(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    mid = mem.seed(HIT)
    connector(mem, client).strike(apply=True)
    mem.calls.clear()
    assert connector(mem, client).undo().changes == ()  # the erratum is still active
    assert mem.calls_to("update") == []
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
    u = only(connector(mem, client).undo())
    assert (u.memory_id, u.erratum_id, u.applied) == (mid, erratum.erratum_id, True)
    assert (mem.rows[mid]["memory"], mem.rows[mid]["metadata"][META_STRUCK]) == (HIT, False)


def test_memory_edited_after_strike_is_skipped(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    mid = mem.seed(HIT)
    connector(mem, client).strike(apply=True)
    mem.rows[mid]["memory"] = "Rewritten by Mem0 consolidation."
    mem.calls.clear()
    u = only(connector(mem, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert mem.calls_to("update") == []
    # A struck memory rewritten back into the claim (flag still set) is struck again on the next run.
    merged = f"Merged: {CLAIM}."
    mem.rows[mid]["memory"] = merged
    assert only(connector(mem, client).strike(apply=True)).before == merged
    assert mem.rows[mid]["memory"] == marked(merged, erratum)
    assert mem.rows[mid]["metadata"][META_ORIGINAL] == merged
    assert connector(mem, client).undo("E-9999").changes == ()


def test_line_appended_after_strike_is_kept(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    mid = mem.seed(HIT)
    connector(mem, client).strike(apply=True)
    appended = mem.rows[mid]["memory"] + "\nAdded later by the agent."
    mem.rows[mid]["memory"] = appended
    mem.calls.clear()
    u = only(connector(mem, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert mem.calls_to("update") == [] and mem.rows[mid]["memory"] == appended


def test_non_string_erratum_flag_is_changed(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    meta = {META_STRUCK: True, META_RECEIPT: erratum.receipt, META_ORIGINAL: HIT}
    bad = [mem.seed(marked(HIT, erratum), {**meta, META_ERRATUM: eid}) for eid in (["E-0001"], {"id": 1}, 7)]
    mem.calls.clear()
    r = connector(mem, client).undo()  # unhashable flags must not raise TypeError for the whole scope
    assert sorted((c.memory_id, c.applied, c.skipped) for c in r.changes) == [(m, False, "changed") for m in bad]
    assert mem.calls_to("update") == []


def test_unverifiable_claim_is_never_struck(mem: FakeMemory, client: Client) -> None:
    """Scenario 14: an uncovered claim is UNVERIFIABLE, has no erratum, so a memory repeating it stays."""
    r = client.witness(claims=[{"verb": "analysed", "object": "logs", "text": "I analysed the logs"}],
                       trace={"coverage": "full", "calls": []}, session=SESSION)  # fmt: skip
    assert [(v.verdict, v.rule, v.erratum_id) for v in r.verdicts] == [("UNVERIFIABLE", "uncovered", None)]
    mem.seed("I analysed the logs.")
    for session in (SESSION, None):
        assert connector(mem, client, session=session).strike(apply=True).changes == ()
    assert mem.calls_to("update") == []


def test_errata_of_another_session_do_not_apply(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    mem.seed(HIT)
    assert connector(mem, client, session="B").strike(apply=True).changes == ()
    assert mem.calls_to("update") == []
    # session=None is the caller's explicit choice of every active erratum of the root.
    assert only(connector(mem, client, session=None).strike()).erratum_id == erratum.erratum_id


@pytest.mark.parametrize(
    "messages",
    [HIT, {"role": "user", "content": HIT}, [{"role": "user", "content": "hi"}, {"role": "assistant", "content": HIT}]],
    ids=["str", "dict", "list"],
)
def test_add_refuses_a_reassertion(mem: FakeMemory, client: Client, erratum: Erratum, messages: Any) -> None:
    with pytest.raises(WithsayStruck) as exc:
        connector(mem, client).add(messages, user_id="u1", infer=False)
    assert exc.value.erratum.erratum_id == erratum.erratum_id
    assert (exc.value.code, exc.value.message) == ("struck", erratum.text)
    assert mem.calls_to("add") == []


def test_add_lets_struck_copies_and_other_text_through(mem: FakeMemory, client: Client, erratum: Erratum) -> None:
    conn = connector(mem, client)
    for messages in (
        marked(HIT, erratum),
        "Lives in Lisbon.",
        [{"role": "system", "content": HIT}, {"role": "user", "content": [{"type": "text", "text": HIT}]}],
    ):
        out = conn.add(messages, user_id="u1", metadata={"k": "v"}, infer=False)
        assert out == {"results": out["results"]}
        args, kwargs = mem.calls_to("add")[-1]
        assert args == (messages,)
        assert kwargs == {"user_id": "u1", "agent_id": None, "run_id": None, "metadata": {"k": "v"}, "infer": False}
    assert len(mem.calls_to("add")) == 3


def test_daemon_down(mem: FakeMemory, tmp_path: Path) -> None:
    down = Client(tmp_path / "absent" / "serve.json")
    mem.seed(HIT)
    with capture_warnings() as warnings:
        connector(mem, down).add(HIT, user_id="u1")
        connector(mem, down).add("again", user_id="u1")
    assert len(warnings) == 1 and "answers are not being checked" in warnings[0]
    assert len(mem.calls_to("add")) == 2
    with pytest.raises(WithsayUnavailable):
        connector(mem, down, strict=True).add(HIT, user_id="u1")
    assert len(mem.calls_to("add")) == 2
    with pytest.raises(WithsayUnavailable):
        connector(mem, down).strike()
    with pytest.raises(WithsayUnavailable):
        connector(mem, down).undo()
    assert mem.calls_to("update") == []


def test_platform_pages_replaces_metadata_and_skips_immutable(
    plat: FakePlatform, client: Client, erratum: Erratum
) -> None:
    ids = [plat.seed(f"{OTHER[i % 4]} ({i})") for i in range(230)]
    hits = [plat.seed(HIT, {"source": "chat"}), plat.seed(f"Again: {CLAIM}."), plat.seed(f"{CLAIM}, said the agent.")]
    plat.immutable.add(hits[1])
    report = connector(plat, client, platform=True).strike(apply=True)
    assert (report.scanned, report.complete) == (233, True)
    assert [k["page"] for _, k in plat.calls_to("get_all")] == [1, 2, 3]
    assert all(k["page_size"] == 100 and k["filters"] == USER for _, k in plat.calls_to("get_all"))
    by_id = {c.memory_id: c for c in report.changes}
    assert sorted(by_id) == sorted(hits)
    assert (by_id[hits[1]].applied, by_id[hits[1]].skipped) == (False, "Immutable memories must be deleted and "
                                                                       "re-added instead of updated.")  # fmt: skip
    assert plat.rows[hits[0]]["metadata"]["source"] == "chat"  # survived a replacing update
    assert plat.rows[hits[0]]["memory"] == marked(HIT, erratum)
    assert plat.rows[hits[1]]["memory"] == f"Again: {CLAIM}."
    assert all(plat.rows[i]["memory"].startswith(OTHER[n % 4]) for n, i in enumerate(ids))
    undone = connector(plat, client, platform=True).undo(erratum.erratum_id)
    assert sorted(c.memory_id for c in undone.changes if c.applied) == sorted([hits[0], hits[2]])
    assert plat.rows[hits[0]] == {"memory": HIT, "user_id": "u1", "metadata": {
        "source": "chat", META_STRUCK: False, META_ERRATUM: erratum.erratum_id, META_RECEIPT: erratum.receipt,
        META_ORIGINAL: "", **trail(HIT, erratum)}}  # fmt: skip
    cut = connector(plat, client, platform=True, limit=150).strike()
    assert (cut.scanned, cut.complete) == (150, False)


def test_platform_is_detected_by_module(plat: FakePlatform, client: Client) -> None:
    hosted = type("MemoryClient", (type(plat),), {"__module__": "mem0.client.main"})()
    assert connector(hosted, client).platform is True
    assert connector(plat, client).platform is False


def test_import_does_not_load_mem0() -> None:
    code = "import sys, withsay.mem0\nassert not [m for m in sys.modules if m.split('.')[0] == 'mem0'], 'mem0'\n"
    subprocess.run([sys.executable, "-c", code], check=True)


@pytest.mark.parametrize("page", [{"count": 0}, None, {"results": "nope"}])
def test_platform_page_without_results_list_raises(plat: FakePlatform, client: Client, page: Any) -> None:
    plat.get_all = lambda **_: page  # type: ignore[method-assign]
    with pytest.raises(TypeError, match="no results list"):
        connector(plat, client, platform=True).strike()


def test_without_a_single_writer_strike_and_undo_write_nothing(
    mem: FakeMemory, client: Client, erratum: Erratum
) -> None:
    mem.seed(HIT)
    refusing = connector(mem, client, single_writer=False)
    assert only(refusing.strike()).skipped == NO_PRECONDITION  # a dry run says what a real run would do
    c = only(refusing.strike(apply=True))
    assert (c.applied, c.skipped) == (False, NO_PRECONDITION)
    assert mem.calls_to("update") == []
    connector(mem, client).strike(apply=True)
    mem.calls.clear()
    u = only(refusing.undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, NO_PRECONDITION)
    assert mem.calls_to("update") == []
    refusing.add(OTHER[1], user_id="u1")  # a new write needs no precondition
    assert len(mem.calls_to("add")) == 1
