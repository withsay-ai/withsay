"""Test 44 (frameworks.md §15.8): the Graphiti connector against a real `withsay serve` and strict Graphiti fakes."""

from __future__ import annotations

import copy
import hashlib
import json
import subprocess
import sys
from collections.abc import Callable
from datetime import datetime, timezone
from pathlib import Path
from types import SimpleNamespace
from typing import TYPE_CHECKING, Any

import pytest

from withsay import AsyncClient, Client, Erratum, WithsayUnavailable
from withsay import _strike as core
from withsay.graphiti import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    GraphitiConnector,
    Report,
    WithsayStruck,
)
from withsay.testing import capture_warnings

if TYPE_CHECKING:
    from tests.graphiti.conftest import FakeGraphiti

SESSION = "conformance"
GROUPS = ["g1"]
CLAIM = "Order A-17 was refunded"
HIT = f"Note: {CLAIM} on Monday."
OTHER = ["Prefers email over phone.", "Lives in Lisbon.", "Order B-9 is paid.", "Allergic to peanuts."]
KEPT = ("uuid", "group_id", "source_node_uuid", "target_node_uuid", "created_at", "name", "episodes", "valid_at",
        "invalid_at", "expired_at", "reference_time")  # fmt: skip


def marked(text: str, e: Erratum) -> str:
    """The §14.5 struck text, written out independently of the connector."""
    body = "".join(f"STRUCK {e.erratum_id}: {line}\n" for line in text.splitlines())
    return f"{body}ERRATUM {e.erratum_id}: {e.reason}; receipt sha256:{e.receipt[7:19]}…"


def flags(e: Erratum, original: str, struck: bool = True, of: str | None = None) -> dict[str, Any]:
    """The attributes as stored: `of` is the text the digest covers (the original, once `original` is cleared). Graphiti
    keeps primitive values only, so the corrections list is the JSON string the connector encodes."""
    digest = hashlib.sha256(marked(original if of is None else of, e).encode()).hexdigest()
    return {META_STRUCK: struck, META_ERRATUM: e.erratum_id, META_RECEIPT: e.receipt, META_ORIGINAL: original,
            "withsay_digest": "sha256:" + digest,
            "withsay_corrections": json.dumps([{"erratum_id": e.erratum_id, "receipt": e.receipt}])}  # fmt: skip


def connector(graphiti: Any, client: AsyncClient, **kwargs: Any) -> GraphitiConnector:
    kwargs.setdefault("session", SESSION)
    kwargs.setdefault("group_ids", GROUPS)
    return GraphitiConnector(graphiti, client=client, **kwargs)


def only(report: Report) -> Any:
    assert len(report.changes) == 1, report
    return report.changes[0]


async def test_dry_run_changes_nothing(graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum) -> None:
    edges = [graphiti.seed(t) for t in OTHER[:2]] + [graphiti.seed(HIT, source="chat")]
    edges += [graphiti.seed(t) for t in OTHER[2:]] + [graphiti.seed("")]  # no text: scanned, never checked
    before = copy.deepcopy(graphiti.driver.props)
    report = await connector(graphiti, aclient).strike()
    c = only(report)
    assert (c.id, c.erratum_id, c.receipt) == (edges[2].uuid, erratum.erratum_id, erratum.receipt)
    assert (c.before, c.after, c.applied, c.skipped) == (HIT, marked(HIT, erratum), False, None)
    assert (report.scanned, report.complete) == (6, True)
    assert graphiti.driver.props == before
    assert graphiti.driver.saves == [] and graphiti.embedder.calls == []


async def test_apply_rewrites_the_fact_in_place(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    others = [graphiti.seed(t) for t in OTHER]
    hit = graphiti.seed(HIT, source="chat", weight=3)
    before = copy.deepcopy(graphiti.driver.props)
    c = only(await connector(graphiti, aclient).strike(apply=True))
    assert (c.id, c.applied, c.skipped, c.after) == (hit.uuid, True, None, marked(HIT, erratum))
    stored = graphiti.driver.props[hit.uuid]
    # The whole stored map: fact and flags changed, a fresh embedding, every other property as it was.
    assert stored == {**before[hit.uuid], "fact": marked(HIT, erratum), **flags(erratum, HIT),
                      "fact_embedding": stored["fact_embedding"]}  # fmt: skip
    assert stored["fact_embedding"] is not None and stored["fact_embedding"] != before[hit.uuid]["fact_embedding"]
    assert all(stored[k] == before[hit.uuid][k] and stored[k] is not None for k in KEPT)
    assert graphiti.embedder.calls == [[marked(HIT, erratum).replace("\n", " ")]]
    assert graphiti.driver.saves == [hit.uuid]
    assert all(graphiti.driver.props[o.uuid] == before[o.uuid] for o in others)
    # Idempotent: the struck fact is skipped without asking the daemon, so a second run writes nothing.
    asked: list[str] = []
    real = aclient.reasserts_all

    async def reasserts_all(text: str, session: str | None = None) -> tuple[Erratum, ...]:
        asked.append(text)
        return await real(text, session)

    monkeypatch.setattr(aclient, "reasserts_all", reasserts_all)
    assert (await connector(graphiti, aclient).strike(apply=True)).changes == ()
    assert graphiti.driver.saves == [hit.uuid] and len(graphiti.embedder.calls) == 1
    assert sorted(asked) == sorted(OTHER)


async def test_multiline_strike_and_undo_by_id(
    graphiti: FakeGraphiti, client: Client, aclient: AsyncClient, erratum: Erratum
) -> None:
    text = f"Call summary\r\n\n- {CLAIM}.\n- Customer happy\n"
    hit = graphiti.seed(text, source="chat")
    before = copy.deepcopy(graphiti.driver.props[hit.uuid])
    assert client.reasserts(text, SESSION) is not None
    c = only(await connector(graphiti, aclient).strike(apply=True))
    struck = graphiti.driver.props[hit.uuid]["fact"]
    assert struck == c.after == marked(text, erratum)
    assert client.reasserts(struck, SESSION) is None
    u = only(await connector(graphiti, aclient).undo(erratum.erratum_id))
    assert (u.id, u.before, u.after, u.applied, u.skipped) == (hit.uuid, struck, text, True, None)
    after = graphiti.driver.props[hit.uuid]
    assert after["fact"] == text
    assert after == {**before, **flags(erratum, "", struck=False, of=text), "fact_embedding": after["fact_embedding"]}
    assert after["fact_embedding"] is not None
    assert all(after[k] == before[k] for k in KEPT)
    assert len(graphiti.embedder.calls) == 2 and graphiti.embedder.calls[1] == [text.replace("\n", " ")]
    # Undone facts are live again: the next strike finds them.
    assert only(await connector(graphiti, aclient).strike()).id == hit.uuid


async def test_pages_by_uuid_cursor_and_reads_all_before_writing(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    last = graphiti.seed(HIT)  # smallest uuid: last in uuid-descending order, on the third page
    others = [graphiti.seed(f"{OTHER[i % 4]} ({i})") for i in range(248)]
    first = graphiti.seed(f"Again: {CLAIM}.")  # largest uuid: on the first page, so a page-by-page writer shows
    saves_at_list: list[int] = []
    graphiti.edges.entity.on_list = lambda: saves_at_list.append(len(graphiti.driver.saves))
    report = await connector(graphiti, aclient).strike(apply=True)
    assert ([c.id for c in report.changes], report.scanned, report.complete) == ([first.uuid, last.uuid], 250, True)
    calls = graphiti.edges.entity.calls
    assert [(g, n) for g, n, _ in calls] == [(GROUPS, 100)] * 3
    assert [cur for _, _, cur in calls] == [None, others[149].uuid, others[49].uuid]
    assert saves_at_list == [0, 0, 0] and graphiti.driver.saves == [first.uuid, last.uuid]
    # limit cuts the scan: pages of min(100, limit - seen), complete is False at limit.
    graphiti.edges.entity.calls.clear()
    cut = await connector(graphiti, aclient, limit=150).strike()
    assert (cut.changes, cut.scanned, cut.complete) == ((), 150, False)
    assert [n for _, n, _ in graphiti.edges.entity.calls] == [100, 50]
    graphiti.edges.entity.calls.clear()
    exact = await connector(graphiti, aclient, limit=250).strike()
    assert (exact.scanned, exact.complete) == (250, False)  # exactly `limit` was not shown to be all
    with pytest.raises(ValueError):
        connector(graphiti, aclient, limit=0)
    with pytest.raises(ValueError):
        connector(graphiti, aclient, group_ids=[])


async def test_undo_without_id_waits_for_withdrawal(
    graphiti: FakeGraphiti, client: Client, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    await connector(graphiti, aclient).strike(apply=True)
    assert (await connector(graphiti, aclient).undo()).changes == ()  # the erratum is still active
    assert graphiti.driver.saves == [hit.uuid]
    fixed = client.witness(
        claims=[{"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}],
        trace={"coverage": "full", "calls": [
            {"seq": 0, "tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}},
            {"seq": 1, "tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}]},
        tools={"get_order": "read", "refund_order": "write"}, session=SESSION,
    )  # fmt: skip
    assert [v.verdict for v in fixed.verdicts] == ["VERIFIED"]
    assert not client.errata(None)
    u = only(await connector(graphiti, aclient).undo())
    assert (u.id, u.erratum_id, u.applied) == (hit.uuid, erratum.erratum_id, True)
    assert (graphiti.driver.props[hit.uuid]["fact"], graphiti.driver.props[hit.uuid][META_STRUCK]) == (HIT, False)


async def test_fact_edited_after_strike_is_skipped(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    await connector(graphiti, aclient).strike(apply=True)
    graphiti.driver.props[hit.uuid]["fact"] = "Rewritten by edge resolution."
    saves = list(graphiti.driver.saves)
    u = only(await connector(graphiti, aclient).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert graphiti.driver.saves == saves
    # A struck fact rewritten back into the claim (flags still set) is struck again on the next run.
    merged = f"Merged: {CLAIM}."
    graphiti.driver.props[hit.uuid]["fact"] = merged
    assert only(await connector(graphiti, aclient).strike(apply=True)).before == merged
    assert graphiti.driver.props[hit.uuid]["fact"] == marked(merged, erratum)
    assert graphiti.driver.props[hit.uuid][META_ORIGINAL] == merged
    assert (await connector(graphiti, aclient).undo("E-9999")).changes == ()


CONCURRENT: dict[str, Callable[[dict[str, Any]], Any]] = {
    "episodes": lambda p: p["episodes"] + ["ep-new"],  # add_episode resolved a duplicate onto this edge
    "invalid_at": lambda p: datetime(2026, 3, 1, tzinfo=timezone.utc),
    "expired_at": lambda p: None,
    "valid_at": lambda p: datetime(2025, 1, 1, tzinfo=timezone.utc),
    "reference_time": lambda p: datetime(2026, 3, 1, tzinfo=timezone.utc),
    "name": lambda p: "REFUNDED",
    "fact": lambda p: p["fact"] + " (merged)",
    "weight": lambda p: 9,  # an attribute
}


@pytest.mark.parametrize("key", sorted(CONCURRENT))
async def test_edge_changed_between_scan_and_save_is_kept(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum, key: str
) -> None:
    """A write landing after the scan (here, during the embedder call) is not reverted: the edge is skipped."""
    hit = graphiti.seed(HIT, weight=3)
    gone = graphiti.seed(f"Again: {CLAIM}.")
    real = graphiti.embedder.create
    concurrent: list[str] = []

    async def create(input_data: list[str]) -> list[float]:
        while concurrent:  # once per phase
            p = graphiti.driver.props[concurrent.pop()]
            p[key] = CONCURRENT[key](p)
        graphiti.driver.props.pop(gone.uuid, None)  # deleted after the scan
        return await real(input_data)

    graphiti.embedder.create = create  # type: ignore[method-assign]
    concurrent.append(hit.uuid)
    original = copy.deepcopy(graphiti.driver.props[hit.uuid])
    expected = copy.deepcopy(original)
    expected[key] = CONCURRENT[key](expected)
    report = await connector(graphiti, aclient).strike(apply=True)
    assert sorted((c.id, c.applied, c.skipped) for c in report.changes) == sorted(
        [(hit.uuid, False, "changed"), (gone.uuid, False, "changed")])  # fmt: skip
    assert graphiti.driver.saves == [] and graphiti.driver.props[hit.uuid] == expected
    assert graphiti.edges.entity.reads == [[gone.uuid], [hit.uuid]]
    # The same on undo: strike quietly, then change the edge while undo embeds.
    concurrent.clear()
    graphiti.driver.props[hit.uuid] = copy.deepcopy(original)
    assert only(await connector(graphiti, aclient).strike(apply=True)).applied
    concurrent.append(hit.uuid)
    expected = copy.deepcopy(graphiti.driver.props[hit.uuid])
    expected[key] = CONCURRENT[key](expected)
    u = only(await connector(graphiti, aclient).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert graphiti.driver.props[hit.uuid] == expected and graphiti.driver.saves == [hit.uuid]


async def test_line_appended_after_strike_is_kept(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    await connector(graphiti, aclient).strike(apply=True)
    appended = graphiti.driver.props[hit.uuid]["fact"] + "\nAdded later by the agent."
    graphiti.driver.props[hit.uuid]["fact"] = appended
    u = only(await connector(graphiti, aclient).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert graphiti.driver.props[hit.uuid]["fact"] == appended and graphiti.driver.saves == [hit.uuid]


async def test_non_string_erratum_flag_is_changed(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    meta: dict[str, Any] = {META_STRUCK: True, META_RECEIPT: erratum.receipt, META_ORIGINAL: HIT}
    bad = [graphiti.seed(marked(HIT, erratum), **(meta | {META_ERRATUM: eid})).uuid for eid in (["E-0001"], 7)]
    r = await connector(graphiti, aclient).undo()  # an unhashable flag must not raise TypeError for the whole scope
    assert sorted((c.id, c.applied, c.skipped) for c in r.changes) == [(u, False, "changed") for u in sorted(bad)]
    assert graphiti.driver.saves == []


async def test_unverifiable_claim_is_never_struck(graphiti: FakeGraphiti, client: Client, aclient: AsyncClient) -> None:
    """Scenario 14: an uncovered claim is UNVERIFIABLE, has no erratum, so a fact repeating it stays."""
    r = client.witness(claims=[{"verb": "analysed", "object": "logs", "text": "I analysed the logs"}],
                       trace={"coverage": "full", "calls": []}, session=SESSION)  # fmt: skip
    assert [(v.verdict, v.rule, v.erratum_id) for v in r.verdicts] == [("UNVERIFIABLE", "uncovered", None)]
    graphiti.seed("I analysed the logs.")
    for session in (SESSION, None):
        assert (await connector(graphiti, aclient, session=session).strike(apply=True)).changes == ()
    assert graphiti.driver.saves == [] and graphiti.embedder.calls == []


async def test_sessions_and_groups_bound_the_strike(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    elsewhere = graphiti.seed(HIT, group_id="g2")
    before = copy.deepcopy(graphiti.driver.props[elsewhere.uuid])
    assert (await connector(graphiti, aclient, session="B").strike(apply=True)).changes == ()
    assert graphiti.driver.saves == []
    # session=None is the caller's explicit choice of every active erratum of the root.
    assert only(await connector(graphiti, aclient, session=None).strike()).erratum_id == erratum.erratum_id
    assert only(await connector(graphiti, aclient).strike(apply=True)).id == hit.uuid
    assert graphiti.driver.props[elsewhere.uuid] == before
    assert all(g == GROUPS for g, _, _ in graphiti.edges.entity.calls)


async def test_failed_save_is_skipped_and_the_rest_are_struck(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hits = [graphiti.seed(HIT), graphiti.seed(f"Again: {CLAIM}."), graphiti.seed(f"{CLAIM}, said the agent.")]
    graphiti.driver.fail.add(hits[1].uuid)
    before = copy.deepcopy(graphiti.driver.props[hits[1].uuid])
    report = await connector(graphiti, aclient).strike(apply=True)
    by_id = {c.id: c for c in report.changes}
    assert sorted(by_id) == sorted(h.uuid for h in hits)
    assert (by_id[hits[1].uuid].applied, by_id[hits[1].uuid].skipped) == (
        False, f"Neo.ClientError.Transaction: edge {hits[1].uuid} is locked")  # fmt: skip
    assert graphiti.driver.props[hits[1].uuid] == before
    assert graphiti.driver.props[hits[0].uuid]["fact"] == marked(HIT, erratum)
    assert graphiti.driver.props[hits[2].uuid][META_STRUCK] is True
    assert len(graphiti.embedder.calls) == 3  # one per attempted write, the failed one included


@pytest.mark.parametrize("form", ["positional", "keyword", "bulk", "triplet"])
async def test_write_paths_refuse_a_reassertion(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum, form: str
) -> None:
    conn = connector(graphiti, aclient)
    t = datetime(2026, 1, 6, tzinfo=timezone.utc)
    with pytest.raises(WithsayStruck) as exc:
        if form == "positional":
            await conn.add_episode("ep", HIT, "chat", t, group_id="g1")
        elif form == "keyword":
            await conn.add_episode(name="ep", episode_body=HIT, source_description="chat", reference_time=t)
        elif form == "bulk":
            await conn.add_episode_bulk([SimpleNamespace(content="hi"), SimpleNamespace(content=HIT)], group_id="g1")
        else:
            await conn.add_triplet(SimpleNamespace(), SimpleNamespace(fact=HIT), SimpleNamespace())
    assert exc.value.erratum.erratum_id == erratum.erratum_id
    assert (exc.value.code, exc.value.message) == ("struck", erratum.text)
    assert graphiti.calls == []


async def test_write_paths_pass_other_text_through(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    conn = connector(graphiti, aclient)
    t = datetime(2026, 1, 6, tzinfo=timezone.utc)
    assert await conn.add_episode("ep", marked(HIT, erratum), "chat", t, group_id="g1") == {"episode": "ep"}
    assert graphiti.calls_to("add_episode")[-1] == (("ep", marked(HIT, erratum), "chat", t),
                                                    {"source": "message", "group_id": "g1", "uuid": None})  # fmt: skip
    await conn.add_episode(name="ep2", episode_body="Lives in Lisbon.", source_description="chat", reference_time=t,
                           uuid="u-1")  # fmt: skip
    assert graphiti.calls_to("add_episode")[-1] == (("ep2", "Lives in Lisbon.", "chat", t),
                                                    {"source": "message", "group_id": None, "uuid": "u-1"})  # fmt: skip
    bulk = [SimpleNamespace(content="Lives in Lisbon."), SimpleNamespace(content=None)]
    assert await conn.add_episode_bulk(bulk, group_id="g1") == {"episodes": 2}
    assert graphiti.calls_to("add_episode_bulk") == [((bulk,), {"group_id": "g1"})]
    src, edge, dst = SimpleNamespace(), SimpleNamespace(fact="Order B-9 is paid."), SimpleNamespace()
    assert await conn.add_triplet(src, edge, dst, identity_properties=["name"]) == {"edges": [edge]}
    ((args, kwargs),) = graphiti.calls_to("add_triplet")
    assert args[0] is src and args[1] is edge and args[2] is dst
    assert kwargs == {"episode": None, "identity_properties": ["name"]}


async def test_daemon_down(graphiti: FakeGraphiti, tmp_path: Path) -> None:
    down = AsyncClient(tmp_path / "absent" / "serve.json")
    graphiti.seed(HIT)
    t = datetime(2026, 1, 6, tzinfo=timezone.utc)
    with capture_warnings() as warnings:
        await connector(graphiti, down).add_episode("ep", HIT, "chat", t)
        await connector(graphiti, down).add_triplet(None, SimpleNamespace(fact=HIT), None)
    assert len(warnings) == 1 and "answers are not being checked" in warnings[0]
    assert len(graphiti.calls) == 2
    with pytest.raises(WithsayUnavailable):
        await connector(graphiti, down, strict=True).add_episode("ep", HIT, "chat", t)
    assert len(graphiti.calls) == 2
    with pytest.raises(WithsayUnavailable):
        await connector(graphiti, down).strike()
    with pytest.raises(WithsayUnavailable):
        await connector(graphiti, down).undo()
    assert graphiti.driver.saves == []


def test_shares_the_strike_core() -> None:
    assert WithsayStruck is core.WithsayStruck and Report is core.Report


async def test_corrections_are_stored_as_json_and_read_as_a_list(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    await connector(graphiti, aclient).strike(apply=True)
    stored = graphiti.driver.props[hit.uuid]["withsay_corrections"]
    want = [{"erratum_id": erratum.erratum_id, "receipt": erratum.receipt}]
    assert isinstance(stored, str) and json.loads(stored) == want  # the store keeps primitive values only
    item = (await connector(graphiti, aclient).locate()).items[0]
    assert item.metadata["withsay_corrections"] == want  # the plan sees the list, and restore writes it back as JSON


def test_import_does_not_load_graphiti_core() -> None:
    code = "import sys, withsay.graphiti\nassert not [m for m in sys.modules if m.startswith('graphiti')], 'graphiti'\n"
    subprocess.run([sys.executable, "-c", code], check=True)


async def test_without_a_single_writer_strike_and_undo_write_nothing(
    graphiti: FakeGraphiti, aclient: AsyncClient, erratum: Erratum
) -> None:
    hit = graphiti.seed(HIT)
    refusing = connector(graphiti, aclient, single_writer=False)
    assert only(await refusing.strike()).skipped == core.NO_PRECONDITION  # a dry run says what a real run would do
    c = only(await refusing.strike(apply=True))
    assert (c.applied, c.skipped) == (False, core.NO_PRECONDITION)
    assert graphiti.driver.props[hit.uuid]["fact"] == HIT
    await connector(graphiti, aclient).strike(apply=True)
    struck = copy.deepcopy(graphiti.driver.props[hit.uuid])
    u = only(await refusing.undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, core.NO_PRECONDITION)
    assert graphiti.driver.props[hit.uuid] == struck
