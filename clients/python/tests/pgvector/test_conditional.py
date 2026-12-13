"""A write by `PgvectorConnector` requires the row's metadata and vector, not only its text, to be as they were read
(frameworks.md §20.3)."""

from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterator
from typing import Any

import pytest

from tests.pgvector.conftest import VECTOR, FakePg
from withsay import Client
from withsay.pgvector import META_WITHHELD, PgvectorConnector
from withsay.testing import StubServer
from withsay.unlearn import Original, Outcome, Pending

FACT = "Order A-17 was refunded"
PH = "[withheld W-0042 #1]"
META: dict[str, Any] = {"source": "chat", "score": 0.1234567890123456789}
MAPPING: dict[str, Any] = {"table": "items", "id_column": "id", "text_column": "document",
                           "metadata_column": "cmetadata", "where": {"collection_id": "c1"}}  # fmt: skip


@pytest.fixture
def client() -> Iterator[Client]:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.add_erratum(FACT)
        yield c


def conn(pg: Any, client: Client, **kw: Any) -> PgvectorConnector:
    return PgvectorConnector(pg, session=None, client=client, **{**MAPPING, **kw})


def pending(act: str) -> Pending:
    return Pending(1, "store:pgvector:items:c1", "r1", act, placeholder=PH, pre_hs="h")


def edit(pg: FakePg, column: str, value: Any) -> None:
    pg.db.execute(f"UPDATE items SET {column} = ? WHERE id = 'r1'", (value,))
    pg.db.commit()


EDITS = [("cmetadata", json.dumps({"source": "editor"})), ("cmetadata", None), (VECTOR, b"a newer vector")]


@pytest.mark.parametrize(("column", "value"), EDITS, ids=["metadata", "metadata-to-null", "vector"])
@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_an_edit_between_the_scan_and_remove_leaves_the_row(client: Client, act: str, column: str, value: Any) -> None:
    pg = FakePg()
    pg.allow_vector = True
    pg.seed("r1", FACT, META)
    c = conn(pg, client, vector_column=VECTOR)
    c.locate()
    edit(pg, column, value)
    before = pg.row("r1")
    out = c.remove(pending(act))
    assert (out.state, out.why) == ("skipped", "changed")
    assert pg.row("r1") == before and set(pg.rowcounts) == {0}


@pytest.mark.parametrize(("column", "value"), EDITS, ids=["metadata", "metadata-to-null", "vector"])
def test_an_edit_before_the_write_of_restore_leaves_the_row(client: Client, column: str, value: Any) -> None:
    pg = FakePg()
    pg.allow_vector = True
    pg.seed("r1", FACT, META)
    c = conn(pg, client, vector_column=VECTOR)
    c.locate()
    assert c.remove(pending("placeholder")).state == "applied"
    pg.before_update = lambda: edit(pg, column, value)
    out = c.restore(pending("placeholder"), Original(FACT, META))
    assert (out.state, out.why) == ("not_restored", "changed")
    assert pg.row("r1")["text"] == PH and pg.rowcounts[-1] == 0


@pytest.mark.parametrize(("column", "value"), EDITS, ids=["metadata", "metadata-to-null", "vector"])
def test_an_edit_during_strike_and_undo_leaves_the_row(client: Client, column: str, value: Any) -> None:
    pg = FakePg()
    pg.allow_vector = True
    pg.seed("r1", FACT, META)
    c = conn(pg, client, vector_column=VECTOR)
    pg.before_update = lambda: edit(pg, column, value)
    assert [(x.applied, x.skipped) for x in c.strike(apply=True).changes] == [(False, "changed")]
    assert pg.row("r1")["text"] == FACT
    edit(pg, "cmetadata", json.dumps(META))  # put the row back as it was seeded
    edit(pg, VECTOR, b"vec-r1")
    assert [x.applied for x in c.strike(apply=True).changes] == [True]
    eid = pg.row("r1")["meta"]["withsay_erratum"]
    pg.before_update = lambda: edit(pg, column, value)
    assert [(x.applied, x.skipped) for x in c.undo(eid).changes] == [(False, "changed")]
    assert pg.row("r1")["text"] != FACT


UNCHANGED_ROWS = [(None, "str"), (META, "str"), (META, "dict"), ({}, "dict")]


@pytest.mark.parametrize(("meta", "meta_as"), UNCHANGED_ROWS, ids=["null", "str", "decoded", "empty"])
@pytest.mark.parametrize("vector_column", [None, VECTOR])
def test_an_unchanged_row_is_struck_undone_removed_and_restored(
    client: Client, meta: dict[str, Any] | None, meta_as: str, vector_column: str | None
) -> None:
    # a driver that decodes jsonb loses digits beyond a double, so only the string read keeps this one exact
    meta = {"source": "chat"} if meta and meta_as == "dict" else meta
    pg = FakePg(meta_as=meta_as)
    pg.allow_vector = vector_column is not None
    pg.seed("r1", FACT, meta)
    c = conn(pg, client, vector_column=vector_column)
    assert [x.applied for x in c.strike(apply=True).changes] == [True]
    eid = pg.row("r1")["meta"]["withsay_erratum"]
    assert [x.applied for x in c.undo(eid).changes] == [True]
    original = c.locate().items[0]
    assert c.remove(pending("placeholder")) == Outcome("applied", readback=PH)
    assert pg.row("r1")["meta"][META_WITHHELD] == "W-0042#1"
    assert c.restore(pending("placeholder"), Original(FACT, original.metadata)).state == "restored"
    c.locate()
    assert c.remove(pending("delete")).state == "applied"
    assert pg.db.execute("SELECT count(*) FROM items").fetchone() == (0,)


def test_the_same_id_under_another_filter_is_untouched(client: Client) -> None:
    pg = FakePg(pk=False)
    pg.seed("r1", FACT, META, collection="c1")
    pg.seed("r1", FACT, META, collection="c2")
    c = conn(pg, client)
    c.locate()
    assert c.remove(pending("placeholder")).state == "applied"
    assert pg.rowcounts == [1]
    left = pg.db.execute("SELECT collection_id, document FROM items ORDER BY collection_id").fetchall()
    assert left == [("c1", PH), ("c2", FACT)]


class PlainSqlite:
    """What `examples/` do: the connector's SQL on sqlite3 with only `%s` turned into `?`, no jsonb function."""

    def __init__(self) -> None:
        self.db = sqlite3.connect(":memory:")
        self.db.execute("CREATE TABLE items (id TEXT PRIMARY KEY, document TEXT, cmetadata TEXT, collection_id TEXT, "
                        f"{VECTOR} TEXT)")  # fmt: skip

    def cursor(self) -> Any:
        db = self.db

        class Cursor:
            rowcount, rows = -1, []

            def execute(self, sql: str, params: list[Any]) -> None:
                cur = db.execute(sql.replace("%s", "?"), params)
                self.rowcount, self.rows = cur.rowcount, cur.fetchall()

            def fetchall(self) -> list[Any]:
                return self.rows

        return Cursor()

    def commit(self) -> None:
        self.db.commit()

    def rollback(self) -> None:
        self.db.rollback()


@pytest.mark.parametrize("raw", [None, "{}", json.dumps(META)], ids=["null", "empty", "object"])
def test_on_plain_sqlite_an_unchanged_row_is_still_written(client: Client, raw: str | None) -> None:
    pg = PlainSqlite()
    pg.db.execute("INSERT INTO items VALUES ('r1', ?, ?, 'c1', '[0.5,0.1]')", (FACT, raw))
    c = conn(pg, client, vector_column=VECTOR)
    assert [x.applied for x in c.strike(apply=True).changes] == [True]
    eid = json.loads(pg.db.execute("SELECT cmetadata FROM items").fetchone()[0])["withsay_erratum"]
    assert [x.applied for x in c.undo(eid).changes] == [True]
    original = c.locate().items[0]
    assert c.remove(pending("placeholder")).state == "applied"
    assert c.restore(pending("placeholder"), Original(FACT, original.metadata)).state == "restored"


def test_support_labels_nothing_enforced(client: Client) -> None:
    support = conn(FakePg(), client).SUPPORT
    assert support == {
        "discovery": "fixture-only",
        "conditional_mutation": "fixture-only",  # the predicate has never run on PostgreSQL
        "recovery_fidelity": "fixture-only",
        "version_propagation": "fixture-only",
        "write_interception": "fixture-only",
        "retrieval_coverage": "unsupported",
        "writers": "conditional",  # every write carries the §20.3 predicate (frameworks.md §21.1)
    }
