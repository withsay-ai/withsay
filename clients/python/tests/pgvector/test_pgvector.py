"""Test 46 (frameworks.md §15.8): the pgvector connector against a real `withsay serve` and the strict `FakePg`."""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest

from tests.pgvector.conftest import FakeCursor, FakePg, Jsonb
from withsay import Client, Erratum, WithsayUnavailable
from withsay.pgvector import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    Change,
    PgvectorConnector,
    Report,
    WithsayStruck,
)
from withsay.testing import capture_warnings

SESSION = "conformance"
CLAIM = "Order A-17 was refunded"
HIT = f"Note: {CLAIM} on Monday."
OTHER = ["Prefers email over phone.", "Lives in Lisbon.", "Order B-9 is paid.", "Allergic to peanuts."]
MAPPING: dict[str, Any] = {
    "table": "items",
    "id_column": "id",
    "text_column": "document",
    "metadata_column": "cmetadata",
}


def marked(text: str, e: Erratum) -> str:
    """The §14.5 struck text, written out independently of the connector."""
    body = "".join(f"STRUCK {e.erratum_id}: {line}\n" for line in text.splitlines())
    return f"{body}ERRATUM {e.erratum_id}: {e.reason}; receipt sha256:{e.receipt[7:19]}…"


def flags(e: Erratum, original: str, **meta: Any) -> dict[str, Any]:
    digest = "sha256:" + hashlib.sha256(marked(original, e).encode()).hexdigest()
    return {**meta, META_STRUCK: True, META_ERRATUM: e.erratum_id, META_RECEIPT: e.receipt, META_ORIGINAL: original,
            "withsay_digest": digest,
            "withsay_corrections": [{"erratum_id": e.erratum_id, "receipt": e.receipt}]}  # fmt: skip


def connector(pg: Any, client: Client, **kwargs: Any) -> PgvectorConnector:
    kwargs.setdefault("session", SESSION)
    kwargs.setdefault("where", {"collection_id": "c1"})
    return PgvectorConnector(pg, client=client, **{**MAPPING, **kwargs})


def only(report: Report) -> Change:
    assert len(report.changes) == 1, report
    return report.changes[0]


def kinds(pg: FakePg) -> list[str]:
    return [sql.split()[0] for sql, _ in pg.statements]


def test_dry_run_changes_nothing(pg: FakePg, client: Client, erratum: Erratum) -> None:
    for i, t in enumerate(OTHER[:2]):
        pg.seed(f"r{i}", t)
    pg.seed("r2", HIT, {"source": "chat"})
    pg.seed("r3", "")  # no text: counted as scanned, never checked
    pg.seed("r4", None)
    before = [pg.row(f"r{i}") for i in range(5)]
    report = connector(pg, client).strike()
    c = only(report)
    assert (c.id, c.erratum_id, c.receipt) == ("r2", erratum.erratum_id, erratum.receipt)
    assert (c.before, c.after, c.applied, c.skipped) == (HIT, marked(HIT, erratum), False, None)
    assert (report.scanned, report.complete) == (5, True)
    assert pg.statements == [('SELECT "id", "document", "cmetadata" FROM "items" WHERE "collection_id" = %s '
                              'ORDER BY "id" LIMIT %s', ["c1", 500])]  # fmt: skip
    assert (pg.commits, pg.rollbacks) == (1, 0)
    assert [pg.row(f"r{i}") for i in range(5)] == before


def test_apply_writes_exactly_the_marker_and_metadata(
    pg: FakePg, client: Client, erratum: Erratum, monkeypatch: pytest.MonkeyPatch
) -> None:
    for i, t in enumerate(OTHER):
        pg.seed(f"o{i}", t)
    pg.seed("r1", HIT, {"source": "chat"})
    c = only(connector(pg, client).strike(apply=True))
    assert (c.applied, c.skipped, c.after) == (True, None, marked(HIT, erratum))
    meta = flags(erratum, HIT, source="chat")
    assert pg.statements[-1] == (
        'UPDATE "items" SET "document" = %s, "cmetadata" = %s WHERE "id" = %s AND "document" = %s '
        'AND CAST("cmetadata" AS jsonb) = CAST(%s AS jsonb) AND "collection_id" = %s',
        [marked(HIT, erratum), json.dumps(meta), "r1", HIT, json.dumps({"source": "chat"}), "c1"])  # fmt: skip
    assert (pg.commits, pg.rollbacks) == (2, 0)  # the scan, then the row
    assert pg.row("r1")["text"] == marked(HIT, erratum) and pg.row("r1")["meta"] == meta
    assert all(pg.row(f"o{i}")["text"] == t and pg.row(f"o{i}")["meta"] is None for i, t in enumerate(OTHER))
    # Idempotent: the struck row is skipped without asking the daemon, so a second run writes nothing.
    asked: list[str] = []
    real = client.reasserts_all

    def reasserts_all(text: str, session: str | None = None) -> tuple[Erratum, ...]:
        asked.append(text)
        return real(text, session)

    monkeypatch.setattr(client, "reasserts_all", reasserts_all)
    pg.statements.clear()
    assert connector(pg, client).strike(apply=True).changes == ()
    assert kinds(pg) == ["SELECT"]
    assert asked == OTHER


def test_multiline_struck_copy_no_longer_reasserts_and_undo_is_exact(
    pg: FakePg, client: Client, erratum: Erratum
) -> None:
    text = f"Call summary\r\n\n- {CLAIM}.\n- Customer happy\n"
    pg.seed("r1", text, {"source": "chat"})
    c = only(connector(pg, client).strike(apply=True))
    struck = pg.row("r1")["text"]
    assert struck == c.after == marked(text, erratum)
    assert client.reasserts(struck, SESSION) is None
    u = only(connector(pg, client).undo(erratum.erratum_id))
    assert (u.id, u.before, u.after, u.applied, u.skipped) == ("r1", struck, text, True, None)
    assert pg.row("r1")["text"] == text
    # the flags stay as the trail, with the digest and the corrections; only the copy of the claim is cleared
    assert pg.row("r1")["meta"] == {**flags(erratum, text, source="chat"), META_STRUCK: False, META_ORIGINAL: ""}
    assert only(connector(pg, client).strike()).id == "r1"  # live again


def test_undo_without_id_waits_for_withdrawal(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    connector(pg, client).strike(apply=True)
    pg.statements.clear()
    assert connector(pg, client).undo().changes == ()  # the erratum is still active
    assert kinds(pg) == ["SELECT"]
    fixed = client.witness(
        claims=[{"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}],
        trace={"coverage": "full", "calls": [
            {"seq": 0, "tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}},
            {"seq": 1, "tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}]},
        tools={"get_order": "read", "refund_order": "write"}, session=SESSION,
    )  # fmt: skip
    assert [v.verdict for v in fixed.verdicts] == ["VERIFIED"]
    u = only(connector(pg, client).undo())
    assert (u.id, u.erratum_id, u.applied) == ("r1", erratum.erratum_id, True)
    assert (pg.row("r1")["text"], pg.row("r1")["meta"][META_STRUCK]) == (HIT, False)


def test_changed_rows_are_skipped_and_edits_survive(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    pg.seed("r2", f"Again: {CLAIM}.")
    # Edited between the scan and the write: the compare-and-set matches no row, nothing is written.
    pg.before_update = lambda: pg.edit("r1", "Edited by the app.")
    report = connector(pg, client).strike(apply=True)
    by_id = {c.id: c for c in report.changes}
    assert (by_id["r1"].applied, by_id["r1"].skipped) == (False, "changed")
    assert by_id["r2"].applied
    assert pg.row("r1")["text"] == "Edited by the app." and pg.row("r1")["meta"] is None
    # Edited after the strike: undo leaves it.
    pg.edit("r2", "Rewritten.")
    pg.statements.clear()
    u = only(connector(pg, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped) == (False, "changed")
    assert kinds(pg) == ["SELECT"]
    assert connector(pg, client).undo("E-9999").changes == ()


def test_unverifiable_claim_is_never_struck(pg: FakePg, client: Client) -> None:
    r = client.witness(claims=[{"verb": "analysed", "object": "logs", "text": "I analysed the logs"}],
                       trace={"coverage": "full", "calls": []}, session=SESSION)  # fmt: skip
    assert [(v.verdict, v.erratum_id) for v in r.verdicts] == [("UNVERIFIABLE", None)]
    pg.seed("r1", "I analysed the logs.")
    for session in (SESSION, None):
        assert connector(pg, client, session=session).strike(apply=True).changes == ()
    assert set(kinds(pg)) == {"SELECT"}


def test_errata_of_another_session_do_not_apply(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    assert connector(pg, client, session="B").strike(apply=True).changes == ()
    assert set(kinds(pg)) == {"SELECT"}
    assert only(connector(pg, client, session=None).strike()).erratum_id == erratum.erratum_id


def test_three_pages_and_limit(pg: FakePg, client: Client, erratum: Erratum) -> None:
    ids = [f"r{i:04d}" for i in range(1200)]
    for n, rid in enumerate(reversed(ids)):  # seeded out of id order
        pg.seed(rid, HIT if rid == "r1150" else f"{OTHER[n % 4]} ({n})")
    report = connector(pg, client).strike(apply=True)
    assert (only(report).id, report.scanned, report.complete) == ("r1150", 1200, True)
    scans = [(sql, p) for sql, p in pg.statements if sql.startswith("SELECT")]
    assert [p for _, p in scans] == [["c1", 500], ["c1", "r0499", 500], ["c1", "r0999", 500]]
    assert scans[1][0].endswith('WHERE "collection_id" = %s AND "id" > %s ORDER BY "id" LIMIT %s')
    cut = connector(pg, client, limit=1000).strike()
    assert (cut.changes, cut.scanned, cut.complete) == ((), 1000, False)
    assert [p[-1] for sql, p in pg.statements[-2:]] == [500, 500]
    exact = connector(pg, client, limit=1200).strike()  # exactly `limit` rows: not shown to be all
    assert (exact.scanned, exact.complete) == (1200, False)
    odd = connector(pg, client, limit=700).strike()
    assert (odd.scanned, odd.complete, pg.statements[-1][1][-1]) == (700, False, 200)


def test_where_restricts_scan_and_write(client: Client, erratum: Erratum) -> None:
    pg = FakePg()
    pg.seed("a", HIT, collection="c1", tenant="t1")
    pg.seed("b", HIT, collection="c2", tenant="t1")  # out of scope: untouched
    pg.seed("c", HIT, collection="c1", tenant="t2")
    conn = connector(pg, client, where={"tenant": "t1", "collection_id": "c1"})
    assert [(c.id, c.applied) for c in conn.strike(apply=True).changes] == [("a", True)]
    assert pg.statements[0][1] == ["t1", "c1", 500]
    assert pg.statements[-1][1][-2:] == ["t1", "c1"]
    assert pg.statements[-1][0].endswith('AND "tenant" = %s AND "collection_id" = %s')
    assert pg.row("b")["text"] == HIT and pg.row("c")["text"] == HIT
    # where=None is the whole table, the caller's explicit choice.
    pg.statements.clear()
    assert sorted(c.id for c in connector(pg, client, where=None).strike().changes) == ["b", "c"]
    assert pg.statements[0] == ('SELECT "id", "document", "cmetadata" FROM "items" ORDER BY "id" LIMIT %s', [500])

    # A row moved out of scope between scan and write is "changed".
    def move() -> None:
        pg.db.execute("UPDATE items SET collection_id = 'c9' WHERE id = 'b'")
        pg.db.commit()

    pg.before_update = move
    c = only(connector(pg, client, where={"collection_id": "c2"}).strike(apply=True))
    assert (c.id, c.skipped) == ("b", "changed")
    with pytest.raises(ValueError):
        connector(pg, client, where={})
    with pytest.raises(ValueError):
        connector(pg, client, where={"tenant": None})
    with pytest.raises(ValueError):
        connector(pg, client, limit=0)


def test_schema_given(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT, schema="app")
    pg.seed("r1", HIT)  # same id in main: untouched
    c = only(connector(pg, client, schema="app").strike(apply=True))
    assert (c.id, c.applied) == ("r1", True)
    assert all('"app"."items"' in sql for sql, _ in pg.statements)
    assert pg.row("r1", "app")["text"] == marked(HIT, erratum) and pg.row("r1")["text"] == HIT
    assert only(connector(pg, client, schema="app").undo(erratum.erratum_id)).applied
    assert pg.row("r1", "app")["text"] == HIT


@pytest.mark.parametrize("meta_as", ["str", "dict"])
def test_metadata_forms(client: Client, erratum: Erratum, meta_as: str) -> None:
    pg = FakePg(meta_as=meta_as)
    pg.seed("a", HIT, {"k": "v"})
    pg.seed("b", HIT, None)
    pg.seed("c", HIT, [1, 2])  # JSON, not an object
    pg.seed("d", HIT, "not json" if meta_as == "str" else "7")
    pg.seed("e", HIT, "null")  # JSON null: not an object as a str; a jsonb reader returns it as None, like SQL NULL
    report = connector(pg, client).strike(apply=True)
    by_id = {c.id: c for c in report.changes}
    assert (by_id["a"].applied, by_id["b"].applied) == (True, True)
    assert pg.row("a")["meta"] == flags(erratum, HIT, k="v") and pg.row("b")["meta"] == flags(erratum, HIT)
    for rid in "cde" if meta_as == "str" else "cd":
        assert (by_id[rid].applied, by_id[rid].skipped, by_id[rid].after) == (False, "metadata", marked(HIT, erratum))
        assert pg.row(rid)["text"] == HIT
    assert kinds(pg).count("UPDATE") == (2 if meta_as == "str" else 3)


def test_failing_update_is_rolled_back_and_the_rest_committed(pg: FakePg, client: Client, erratum: Erratum) -> None:
    for rid in ("r1", "r2", "r3"):
        pg.seed(rid, HIT)
    pg.fail_ids.add("r2")
    report = connector(pg, client).strike(apply=True)
    by_id = {c.id: c for c in report.changes}
    assert (by_id["r2"].applied, by_id["r2"].skipped) == (False, "simulated failure updating r2")
    assert by_id["r1"].applied and by_id["r3"].applied
    assert (pg.commits, pg.rollbacks) == (3, 1)
    pg.db.rollback()  # nothing uncommitted is being relied on
    assert [pg.row(r)["text"] for r in ("r1", "r2", "r3")] == [marked(HIT, erratum), HIT, marked(HIT, erratum)]


def test_vector_bytes_untouched(pg: FakePg, client: Client, erratum: Erratum) -> None:
    for i, t in enumerate([*OTHER, HIT]):
        pg.seed(f"r{i}", t, {"n": i})
    before = pg.vectors()
    assert only(connector(pg, client).strike(apply=True)).applied
    assert pg.vectors() == before
    assert only(connector(pg, client).undo(erratum.erratum_id)).applied
    assert pg.vectors() == before
    assert not any('"embedding"' in sql for sql, _ in pg.statements)


def test_integer_ids_go_back_as_integers(client: Client, erratum: Erratum) -> None:
    pg = FakePg(int_ids=True)
    for i in range(3):
        pg.seed(i + 1, HIT if i == 1 else OTHER[i])
    c = only(connector(pg, client).strike(apply=True))
    assert c.id == "2"
    assert pg.statements[-1][1][2] == 2


HOSTILE = ['x"; DROP TABLE t; --', "a name", "a" * 64, "", "items\n", "1abc", "naïve", None]


FIELDS = ["table", "schema", "id_column", "text_column", "metadata_column", "where"]


@pytest.mark.parametrize(
    ("where", "bad"), [(f, b) for f in FIELDS for b in HOSTILE if (f, b) != ("schema", None)], ids=repr
)  # schema=None means no schema
def test_hostile_identifiers_send_nothing(pg: FakePg, client: Client, bad: Any, where: str) -> None:
    kwargs: dict[str, Any] = {"where": {bad: "c1"}} if where == "where" else {where: bad}
    with pytest.raises(ValueError):
        connector(pg, client, **kwargs)
    assert pg.statements == []


@pytest.mark.parametrize("bad", HOSTILE, ids=repr)
def test_hostile_insert_key_sends_nothing(pg: FakePg, client: Client, bad: Any) -> None:
    with pytest.raises(ValueError):
        connector(pg, client).insert({"id": "n1", bad: "x"})
    with pytest.raises(ValueError):
        connector(pg, client).insert({})
    assert pg.statements == []


def test_identifier_length_bound(client: Client) -> None:
    ok = "a" * 63
    pg = FakePg(table=ok)
    pg.seed("r1", "Lives in Lisbon.")
    assert connector(pg, client, table=ok).strike().scanned == 1
    assert pg.statements[0][0].startswith(f'SELECT "id", "document", "cmetadata" FROM "{ok}"')


def test_sql_text_in_a_claim_is_data(pg: FakePg, client: Client, erratum: Erratum) -> None:
    hostile = f"{CLAIM}'; DROP TABLE items; --"
    pg.seed("r1", hostile, {"q": "'; DROP TABLE items; --"})
    c = only(connector(pg, client).strike(apply=True))
    assert c.applied and pg.row("r1")["text"] == marked(hostile, erratum)
    assert only(connector(pg, client).undo(erratum.erratum_id)).applied
    assert pg.row("r1")["text"] == hostile and pg.row("r1")["meta"]["q"] == "'; DROP TABLE items; --"
    connector(pg, client).insert({"id": "n1", "document": "x'); DROP TABLE items; --", "collection_id": "c1"})
    assert pg.row("n1")["text"] == "x'); DROP TABLE items; --"


def test_insert_refuses_or_inserts_and_commits(pg: FakePg, client: Client, erratum: Erratum) -> None:
    conn = connector(pg, client)
    with pytest.raises(WithsayStruck) as exc:
        conn.insert({"id": "n1", "document": HIT, "collection_id": "c1", "embedding": b"\x00\x01"})
    assert exc.value.erratum.erratum_id == erratum.erratum_id
    assert (exc.value.code, exc.value.message) == ("struck", erratum.text)
    assert pg.statements == []
    values = {"id": "n2", "document": "Lives in Lisbon.", "cmetadata": '{"k": 1}', "collection_id": "c1",
              "embedding": b"\x00\x01"}  # fmt: skip
    conn.insert(values)
    assert pg.statements == [('INSERT INTO "items" ("id", "document", "cmetadata", "collection_id", "embedding") '
                              "VALUES (%s, %s, %s, %s, %s)", list(values.values()))]  # fmt: skip
    assert pg.commits == 1 and pg.row("n2")["vector"] == b"\x00\x01"
    conn.insert({"id": "n3", "document": marked(HIT, erratum)})  # the struck copy is not a re-assertion
    with pytest.raises(Exception, match="UNIQUE"):  # a failing insert is rolled back and re-raised
        conn.insert({"id": "n2", "document": "dup"})
    assert pg.rollbacks == 1 and not pg.poisoned


def test_check(pg: FakePg, client: Client, erratum: Erratum) -> None:
    conn = connector(pg, client)
    with pytest.raises(WithsayStruck):
        conn.check(HIT)
    conn.check("Lives in Lisbon.")
    conn.check(marked(HIT, erratum))
    assert pg.statements == []


def test_daemon_down(pg: FakePg, tmp_path: Path) -> None:
    down = Client(tmp_path / "absent" / "serve.json")
    pg.seed("r1", HIT)
    with capture_warnings() as warnings:
        connector(pg, down).check(HIT)
        connector(pg, down).insert({"id": "n1", "document": HIT})
    assert len(warnings) == 1 and "answers are not being checked" in warnings[0]
    assert pg.row("n1")["text"] == HIT
    with pytest.raises(WithsayUnavailable):
        connector(pg, down, strict=True).check(HIT)
    with pytest.raises(WithsayUnavailable):
        connector(pg, down, strict=True).insert({"id": "n2", "document": HIT})
    with pytest.raises(WithsayUnavailable):
        connector(pg, down).strike()
    with pytest.raises(WithsayUnavailable):
        connector(pg, down).undo()
    assert "UPDATE" not in kinds(pg) and kinds(pg).count("INSERT") == 1


def test_to_json_is_the_metadata_parameter(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT, {"k": "v"})
    seen: list[dict[str, Any]] = []

    def to_json(meta: dict[str, Any]) -> Jsonb:
        seen.append(meta)
        return Jsonb(meta)

    assert only(connector(pg, client, to_json=to_json).strike(apply=True)).applied
    assert seen == [flags(erratum, HIT, k="v")]
    assert isinstance(pg.statements[-1][1][1], Jsonb)
    assert pg.row("r1")["meta"] == flags(erratum, HIT, k="v")


def test_import_loads_no_driver() -> None:
    code = ("import sys, withsay.pgvector\nbad = {'psycopg', 'psycopg2', 'pgvector', 'langchain_postgres'}\n"
            "assert not [m for m in sys.modules if m.split('.')[0] in bad], sorted(sys.modules)\n")  # fmt: skip
    subprocess.run([sys.executable, "-c", code], check=True)


def test_reprobe_version_tag_comes_from_the_metadata_a_search_returns(pg: FakePg, client: Client) -> None:
    rows: list[Any] = [("a", "Refund issued.", '{"source_version": "v3"}'), ("b", "Ticket 88."), ("c", "Other.", None)]
    items = connector(pg, client, search=lambda _q: rows).reprobe(["refund"])["items"]
    assert [i.get("source_version") for i in items] == ["v3", None, None]


def test_undo_skips_a_non_str_erratum_flag(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    connector(pg, client).strike(apply=True)
    older = {k: v for k, v in flags(erratum, HIT).items() if k not in ("withsay_digest", "withsay_corrections")}
    pg.seed("r2", marked(HIT, erratum), {**older, META_ERRATUM: [erratum.erratum_id]})  # an older client's flags
    pg.seed("r3", marked(HIT, erratum), {**older, META_ERRATUM: {"id": 1}})
    pg.statements.clear()
    report = connector(pg, client).undo()  # E-0001 is active: only the bad rows are taken, and reported
    assert sorted((c.id, c.applied, c.skipped) for c in report.changes) == [("r2", False, "changed"),
                                                                           ("r3", False, "changed")]  # fmt: skip
    assert kinds(pg) == ["SELECT"]
    assert only(connector(pg, client).undo(erratum.erratum_id)).id == "r1"  # a list never equals the id


def test_appended_line_after_a_strike_makes_undo_report_changed(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    connector(pg, client).strike(apply=True)
    edited = marked(HIT, erratum) + "\nAdded later by the app."
    pg.edit("r1", edited)
    u = only(connector(pg, client).undo(erratum.erratum_id))
    assert (u.applied, u.skipped, u.after) == (False, "changed", edited)
    assert pg.row("r1")["text"] == edited and pg.row("r1")["meta"][META_STRUCK] is True


@pytest.mark.parametrize("ids", [["r1", "r1", "r2"], [None, "r1"]], ids=["repeated", "null"])
def test_non_unique_or_null_ids_raise_before_any_write(client: Client, erratum: Erratum, ids: list[Any]) -> None:
    pg = FakePg(pk=False)
    for rid in ids:
        pg.seed(rid, HIT)
    with pytest.raises(ValueError, match="unique and NOT NULL"):
        connector(pg, client).strike(apply=True)
    with pytest.raises(ValueError, match="unique and NOT NULL"):
        connector(pg, client).undo()
    assert set(kinds(pg)) == {"SELECT"}
    assert all(r[0] == HIT for r in pg.db.execute("SELECT document FROM items"))


def test_failed_scan_is_rolled_back_and_raised(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("r1", HIT)
    pg.fail_scan = True
    with pytest.raises(Exception, match="simulated failure of the scan"):
        connector(pg, client).strike(apply=True)
    assert (pg.rollbacks, pg.poisoned) == (1, False)
    pg.fail_scan = False
    assert only(connector(pg, client).strike(apply=True)).applied  # the connection is usable again


def test_non_finite_metadata_is_skipped_never_written(pg: FakePg, client: Client, erratum: Erratum) -> None:
    pg.seed("big", HIT, '{"x": 1e400}')  # parses to inf; json.dumps would write Infinity, which is not JSON
    pg.seed("nan", HIT, '{"x": NaN}')
    pg.seed("inf", HIT, '{"x": -Infinity}')
    by_id = {c.id: c for c in connector(pg, client).strike(apply=True).changes}
    big = by_id["big"]
    # Python 3.12+ appends ": inf" to json's message.
    assert not big.applied and (big.skipped or "").startswith("Out of range float values are not JSON compliant")
    for rid in ("nan", "inf"):
        assert (by_id[rid].applied, by_id[rid].skipped) == (False, "metadata")
    assert "UPDATE" not in kinds(pg)
    assert [pg.row(r)["text"] for r in ("big", "nan", "inf")] == [HIT] * 3


def test_unknown_rowcount_is_rolled_back(pg: FakePg, client: Client, erratum: Erratum,
                                         monkeypatch: pytest.MonkeyPatch) -> None:  # fmt: skip
    pg.seed("r1", HIT)
    real = FakeCursor.execute

    def execute(self: FakeCursor, sql: str, params: Any) -> None:
        real(self, sql, params)
        if sql.startswith("UPDATE"):
            self.rowcount = -1

    monkeypatch.setattr(FakeCursor, "execute", execute)
    c = only(connector(pg, client).strike(apply=True))
    assert (c.applied, c.skipped) == (False, "the driver did not report rowcount; rolled back, not written")
    assert pg.rollbacks == 1 and pg.row("r1")["text"] == HIT
