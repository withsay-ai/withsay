"""`PgvectorConnector` on a real PostgreSQL through psycopg 3, with the connector's dedicated connection and a second
one that edits the same rows (framework review p.8; frameworks.md §15.6, §20.3). See `pg.py` for where the server
comes from. The vector cases also need the pgvector extension."""

from __future__ import annotations

import json
import threading
import time
import uuid
from collections.abc import Callable, Iterator
from typing import Any

import pytest

from tests.pgvector import pg
from withsay import Client
from withsay import pgvector as connector_module
from withsay.pgvector import PgvectorConnector
from withsay.testing import StubServer
from withsay.unlearn import Original, Outcome, Pending

psycopg = pytest.importorskip("psycopg")
from psycopg import Cursor  # noqa: E402
from psycopg.types.json import Json, Jsonb  # noqa: E402

FACT = "Order A-17 was refunded"
PH = "[withheld W-0042 #1]"
META = {"source": "chat", "n": 1, "nested": {"b": [1, 2], "a": None}}
NEW_META = {"source": "editor"}
SCOPE = uuid.UUID("11111111-1111-1111-1111-111111111111")
JSON_TYPES = ["jsonb", "json", "text"]


@pytest.fixture(scope="module")
def dsn() -> Iterator[str]:
    with pg.server() as value:
        yield value


@pytest.fixture
def stub() -> Iterator[StubServer]:
    with StubServer() as s:
        yield s


@pytest.fixture
def client(stub: StubServer) -> Iterator[Client]:
    with Client(stub.endpoint) as c:
        yield c


class Db:
    """One table in its own schema, the connector's connections and `other`, an autocommitting second writer."""

    def __init__(self, dsn: str, client: Client) -> None:
        self.dsn, self.client = dsn, client
        self.schema = f"withsay_t_{uuid.uuid4().hex[:12]}"
        self.table = f'"{self.schema}"."items"'
        self.rowcounts: list[int] = []  # of every UPDATE and DELETE the connector ran
        self.open: list[Any] = []
        self.other = self.connect(autocommit=True)
        self.other.execute(f'CREATE SCHEMA "{self.schema}"')

    def connect(self, **kw: Any) -> Any:
        conn = psycopg.connect(self.dsn, **kw)
        self.open.append(conn)
        return conn

    def create(self, meta_type: str = "jsonb", id_type: str = "text", extra: str = "") -> None:
        self.meta_type = meta_type
        self.other.execute(
            f"CREATE TABLE {self.table} (id {id_type} PRIMARY KEY, document text, cmetadata {meta_type}, "
            f"collection_id uuid{extra})"
        )

    def seed(self, rid: Any, text: str = FACT, meta: dict[str, Any] | None = META) -> None:
        raw = None if meta is None else json.dumps(meta)
        self.other.execute(f"INSERT INTO {self.table} VALUES (%s, %s, %s, %s)", (rid, text, raw, SCOPE))

    def row(self, rid: Any) -> tuple[str, Any] | None:
        """`(document, metadata as a value)`, None when there is no row."""
        sql = f"SELECT document, cmetadata::text FROM {self.table} WHERE id = %s"
        got = self.other.execute(sql, (rid,)).fetchone()
        return None if got is None else (got[0], None if got[1] is None else json.loads(got[1]))

    def set_meta(self, rid: Any, meta: dict[str, Any] | None, conn: Any = None) -> None:
        raw = None if meta is None else json.dumps(meta)
        (conn or self.other).execute(f"UPDATE {self.table} SET cmetadata = %s WHERE id = %s", (raw, rid))

    def connector(self, **kw: Any) -> PgvectorConnector:
        rowcounts = self.rowcounts

        class Counting(Cursor[Any]):
            def execute(self, query: str, *args: Any, **kwargs: Any) -> Any:  # type: ignore[override]
                out = super().execute(query, *args, **kwargs)
                if query.startswith(("UPDATE", "DELETE")):
                    rowcounts.append(self.rowcount)
                return out

        return PgvectorConnector(
            self.connect(cursor_factory=Counting), table="items", schema=self.schema, id_column="id",
            text_column="document", metadata_column="cmetadata", where={"collection_id": SCOPE}, session=None,
            client=self.client, **kw,
        )  # fmt: skip

    def close(self) -> None:
        for conn in self.open[1:]:
            conn.close()
        self.other.execute(f'DROP SCHEMA "{self.schema}" CASCADE')
        self.other.close()


@pytest.fixture
def db(dsn: str, client: Client) -> Iterator[Db]:
    d = Db(dsn, client)
    try:
        yield d
    finally:
        d.close()


def located(c: PgvectorConnector) -> dict[str, Original]:
    return {i.id: Original(i.text, dict(i.metadata)) for i in c.locate().items}


def pending(c: PgvectorConnector, rid: Any, act: str) -> Pending:
    return Pending(1, c.channel, str(rid), act, placeholder=PH, pre_hs="h")


def state(out: Outcome) -> tuple[str, str | None]:
    return out.state, out.why


def hooked(then: Callable[[], None]) -> Callable[[Any], str]:
    """A `to_json` that runs `then()` once: in `restore`, after the row was read and before it is written."""
    todo = [then]

    def to_json(value: Any) -> str:
        while todo:
            todo.pop()()
        return json.dumps(value)

    return to_json


@pytest.mark.parametrize("act", ["placeholder", "delete"])
@pytest.mark.parametrize("meta_type", JSON_TYPES)
def test_sequential_remove_and_restore_succeed(db: Db, meta_type: str, act: str) -> None:
    db.create(meta_type)
    db.seed("r1")
    c = db.connector()
    originals = located(c)
    assert state(c.remove(pending(c, "r1", act))) == ("applied", None)
    held = db.row("r1")
    assert held == (None if act == "delete" else (PH, {**META, "withsay_withheld": "W-0042#1"}))
    assert c.restore(pending(c, "r1", act), originals["r1"]).state == "restored"
    assert db.row("r1") == (FACT, META)
    assert db.rowcounts == ([1] if act == "delete" else [1, 1])


@pytest.mark.parametrize("to_json", [Jsonb, Json])
def test_the_driver_wrappers_work_as_to_json_on_a_jsonb_column(db: Db, to_json: Any) -> None:
    db.create("jsonb")
    db.seed("r1")
    c = db.connector(to_json=to_json)
    originals = located(c)
    assert c.remove(pending(c, "r1", "placeholder")).state == "applied"
    assert c.restore(pending(c, "r1", "placeholder"), originals["r1"]).state == "restored"
    assert db.row("r1") == (FACT, META)


@pytest.mark.parametrize("act", ["placeholder", "delete"])
@pytest.mark.parametrize("meta_type", JSON_TYPES)
def test_a_metadata_only_change_between_scan_and_remove_is_changed(db: Db, meta_type: str, act: str) -> None:
    db.create(meta_type)
    db.seed("r1")
    c = db.connector()
    c.locate()
    db.set_meta("r1", NEW_META)
    assert state(c.remove(pending(c, "r1", act))) == ("skipped", "changed")
    assert db.row("r1") == (FACT, NEW_META)
    assert db.rowcounts == [0]


@pytest.mark.parametrize("act", ["placeholder", "delete"])
@pytest.mark.parametrize("column", ["document", "cmetadata"])
def test_a_remove_that_waits_for_another_transactions_row_lock_sees_its_commit(db: Db, column: str, act: str) -> None:
    db.create()
    db.seed("r1")
    c = db.connector()
    c.locate()
    writer = db.connect()
    new = "a newer note" if column == "document" else json.dumps(NEW_META)
    writer.execute(f"UPDATE {db.table} SET {column} = %s WHERE id = %s", (new, "r1"))  # not committed: row locked
    out: list[Outcome] = []
    thread = threading.Thread(target=lambda: out.append(c.remove(pending(c, "r1", act))), daemon=True)
    thread.start()
    waiting = "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock' AND pid = %s"
    deadline = time.monotonic() + 10
    while not db.other.execute(waiting, (c.conn.info.backend_pid,)).fetchone()[0]:
        assert time.monotonic() < deadline and thread.is_alive(), "the connector never waited on the lock"
        time.sleep(0.01)
    writer.commit()
    thread.join(10)
    assert [state(o) for o in out] == [("skipped", "changed")]
    assert db.row("r1") == (("a newer note", META) if column == "document" else (FACT, NEW_META))


@pytest.mark.parametrize("meta_type", JSON_TYPES)
def test_a_restore_keeps_a_row_edited_between_its_read_and_its_write(db: Db, meta_type: str) -> None:
    db.create(meta_type)
    db.seed("r1")
    newer = {**NEW_META, "withsay_withheld": "W-0042#1"}
    c = db.connector()
    originals = located(c)
    assert c.remove(pending(c, "r1", "placeholder")).state == "applied"
    c.to_json = hooked(lambda: db.set_meta("r1", newer))
    assert state(c.restore(pending(c, "r1", "placeholder"), originals["r1"])) == ("not_restored", "changed")
    assert db.row("r1") == (PH, newer)


def test_a_restore_of_a_deleted_row_never_overwrites_an_id_inserted_meanwhile(db: Db) -> None:
    db.create()
    db.seed("r1")
    c = db.connector()
    originals = located(c)
    assert c.remove(pending(c, "r1", "delete")).state == "applied"
    c.to_json = hooked(lambda: db.seed("r1", "a newer note", NEW_META))  # after restore saw no row
    out = c.restore(pending(c, "r1", "delete"), originals["r1"])
    assert out.state == "unknown" and "duplicate key" in str(out.why)  # raised by the write (§21.1)
    assert db.row("r1") == ("a newer note", NEW_META)
    assert state(c.restore(pending(c, "r1", "delete"), originals["r1"])) == ("not_restored", "the id exists again")


def stored_kind(db: Db, rid: str) -> tuple[bool, str | None]:
    """`(SQL NULL, the metadata as text)`: a JSON null is `(False, "null")`."""
    sql = f"SELECT cmetadata IS NULL, cmetadata::text FROM {db.table} WHERE id = %s"
    return tuple(db.other.execute(sql, (rid,)).fetchone())


KINDS = {"sql_null": None, "json_null": "null", "empty": "{}"}


# A JSON null row is reported as `metadata` by a placeholder remove (below), so it has no placeholder round trip.
CASES = [(k, a) for k in KINDS for a in ("placeholder", "delete") if (k, a) != ("json_null", "placeholder")]


@pytest.mark.parametrize(("kind", "act"), CASES)
@pytest.mark.parametrize("meta_type", ["jsonb", "json"])
def test_each_kind_of_empty_metadata_comes_back_as_it_was(db: Db, meta_type: str, kind: str, act: str) -> None:
    db.create(meta_type)
    db.seed("r1", meta=None)
    db.other.execute(f"UPDATE {db.table} SET cmetadata = %s", (KINDS[kind],))
    before = stored_kind(db, "r1")
    assert before == (kind == "sql_null", KINDS[kind])
    c = db.connector()
    originals = located(c)
    assert state(c.remove(pending(c, "r1", act))) == ("applied", None)
    assert c.restore(pending(c, "r1", act), originals["r1"]).state == "restored"
    assert (db.row("r1") or ("",))[0] == FACT and stored_kind(db, "r1") == before
    # Already back: a restore that was not reported is `restored` without a write (§21.1).
    assert c.restore(pending(c, "r1", act), originals["r1"]).state == "restored"


def test_a_key_added_during_the_hold_keeps_the_metadata_an_object(db: Db) -> None:
    db.create()
    db.seed("r1", meta=None)
    c = db.connector()
    originals = located(c)
    assert c.remove(pending(c, "r1", "placeholder")).state == "applied"
    db.set_meta("r1", {"withsay_withheld": "W-0042#1", "note": "added by a person"})
    assert c.restore(pending(c, "r1", "placeholder"), originals["r1"]).state == "restored"
    assert db.row("r1") == (FACT, {"note": "added by a person"})


@pytest.mark.parametrize(("before", "after"), [(None, NEW_META), ({}, None)], ids=["null-to-object", "object-to-null"])
def test_a_change_from_or_to_null_metadata_is_changed(
    db: Db, before: dict[str, Any] | None, after: dict[str, Any] | None
) -> None:
    db.create()
    db.seed("r1", meta=before)
    c = db.connector()
    c.locate()
    db.set_meta("r1", after)
    assert state(c.remove(pending(c, "r1", "placeholder"))) == ("skipped", "changed")
    assert db.row("r1") == (FACT, after)


@pytest.mark.parametrize("act", ["placeholder", "delete"])
@pytest.mark.parametrize("id_type", ["uuid", "bigint", "text"])
def test_a_typed_id_restores_through_a_connector_that_never_located_it(
    db: Db, id_type: str, act: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(connector_module, "PAGE_SIZE", 2)  # so the scan pages with `id > %s`
    db.create(id_type=id_type)
    kinds: dict[str, Callable[[int], Any]] = {"uuid": lambda i: uuid.UUID(int=i), "bigint": int, "text": str}
    ids = [kinds[id_type](i) for i in range(1, 6)]
    for rid in ids:
        db.seed(rid)
    c = db.connector()
    originals = located(c)
    assert sorted(originals) == sorted(str(i) for i in ids)
    rid = ids[3]
    assert c.remove(pending(c, rid, act)).state == "applied"
    later = db.connector()  # as a new process would: the id is only the locator string
    assert state(later.restore(pending(later, rid, act), originals[str(rid)]))[0] == "restored"
    assert db.row(rid) == (FACT, META)


def test_a_number_beyond_a_double_is_never_overwritten(db: Db) -> None:
    db.create()
    db.seed("r1", meta={})
    db.other.execute(f"UPDATE {db.table} SET cmetadata = '{{\"x\": 0.12345678901234567890}}'")
    c = db.connector()
    c.locate()
    assert state(c.remove(pending(c, "r1", "placeholder"))) == ("skipped", "changed")  # limit 3


def test_strike_and_undo_on_a_real_table(db: Db, stub: StubServer) -> None:
    stub.add_erratum(FACT)
    db.create()
    db.seed("r1")
    c = db.connector()
    (change,) = c.strike(apply=True).changes
    assert change.applied and db.row("r1") != (FACT, META)
    assert [x.applied for x in c.undo(change.erratum_id).changes] == [True]
    row = db.row("r1")
    assert row is not None and row[0] == FACT and {k: row[1][k] for k in META} == META


def test_strike_skips_a_row_edited_between_the_scan_and_the_write(db: Db, stub: StubServer) -> None:
    stub.add_erratum(FACT)
    db.create()
    db.seed("r1")
    c = db.connector(to_json=hooked(lambda: db.set_meta("r1", NEW_META)))
    assert [(x.applied, x.skipped) for x in c.strike(apply=True).changes] == [(False, "changed")]
    assert db.row("r1") == (FACT, NEW_META)


# A JSON `null` metadata value (not SQL NULL): psycopg decodes it to None, which the connector reads as SQL NULL.


@pytest.mark.parametrize("meta_type", ["jsonb", "json"])
def test_a_row_with_json_null_metadata_is_never_overwritten(db: Db, meta_type: str) -> None:
    db.create(meta_type)
    db.seed("r1", meta=None)
    db.other.execute(f"UPDATE {db.table} SET cmetadata = 'null'")
    c = db.connector()
    c.locate()
    assert c.remove(pending(c, "r1", "placeholder")).state == "skipped"
    assert db.row("r1") == (FACT, None)


@pytest.mark.parametrize("meta_type", ["jsonb", "json"])
def test_a_row_with_json_null_metadata_is_reported_as_such(db: Db, stub: StubServer, meta_type: str) -> None:
    stub.add_erratum(FACT)
    db.create(meta_type)
    db.seed("r1", meta=None)
    db.other.execute(f"UPDATE {db.table} SET cmetadata = 'null'")
    c = db.connector()
    assert [x.skipped for x in c.strike().changes] == ["metadata"]
    c.locate()
    assert state(c.remove(pending(c, "r1", "placeholder"))) == ("skipped", "metadata")


# -- the vector column (needs the pgvector extension)


@pytest.fixture
def vectors(db: Db) -> Db:
    try:
        db.other.execute("CREATE EXTENSION IF NOT EXISTS vector")
    except psycopg.Error as e:
        pytest.skip(f"no pgvector extension: {str(e).splitlines()[0]}")
    return db


def vector_table(db: Db, constraint: str = "") -> None:
    db.create(extra=f", embedding vector(3){constraint}")
    for rid, vec in (("r1", "[1,2,3]"), ("r2", "[9,9,9]")):
        db.other.execute(
            f"INSERT INTO {db.table} VALUES (%s, %s, %s, %s, %s)", (rid, FACT, json.dumps(META), SCOPE, vec)
        )


def vector_of(db: Db, rid: str) -> str | None:
    got = db.other.execute(f"SELECT embedding::text FROM {db.table} WHERE id = %s", (rid,)).fetchone()
    return None if got is None else got[0]


@pytest.mark.parametrize("act", ["placeholder", "delete"])
@pytest.mark.parametrize(("constraint", "held"), [("", None), (" NOT NULL", "[0,0,0]")], ids=["nullable", "not-null"])
def test_the_vector_is_cleared_and_comes_back(vectors: Db, constraint: str, held: str | None, act: str) -> None:
    vector_table(vectors, constraint)
    c = vectors.connector(vector_column="embedding")
    originals = located(c)
    assert state(c.remove(pending(c, "r1", act))) == ("applied", None)
    assert vector_of(vectors, "r1") == (None if act == "delete" else held)
    assert c.restore(pending(c, "r1", act), originals["r1"]).state == "restored"
    assert vector_of(vectors, "r1") == "[1,2,3]" and vectors.row("r1") == (FACT, META)


@pytest.mark.parametrize("act", ["placeholder", "delete"])
def test_a_vector_only_change_between_scan_and_remove_is_changed(vectors: Db, act: str) -> None:
    vector_table(vectors)
    c = vectors.connector(vector_column="embedding")
    c.locate()
    vectors.other.execute(f"UPDATE {vectors.table} SET embedding = '[4,5,6]' WHERE id = 'r1'")
    assert state(c.remove(pending(c, "r1", act))) == ("skipped", "changed")
    assert vector_of(vectors, "r1") == "[4,5,6]" and vectors.row("r1") == (FACT, META)


@pytest.mark.parametrize("method", ["hnsw", "ivfflat"])
def test_the_vector_index_follows_remove_and_restore(vectors: Db, method: str) -> None:
    vector_table(vectors)
    lists = " WITH (lists = 1)" if method == "ivfflat" else ""  # two rows: one list, so the probe sees both
    vectors.other.execute(f"CREATE INDEX ON {vectors.table} USING {method} (embedding vector_l2_ops){lists}")
    vectors.other.execute("SET enable_seqscan = off")

    def nearest() -> str:
        sql = f"SELECT id FROM {vectors.table} ORDER BY embedding <-> '[1,2,3]' LIMIT 1"
        assert "Index Scan" in str(vectors.other.execute(f"EXPLAIN {sql}").fetchall())
        return str(vectors.other.execute(sql).fetchone()[0])

    c = vectors.connector(vector_column="embedding")
    originals = located(c)
    assert nearest() == "r1"
    assert c.remove(pending(c, "r1", "placeholder")).state == "applied"
    assert nearest() == "r2"
    assert c.restore(pending(c, "r1", "placeholder"), originals["r1"]).state == "restored"
    assert nearest() == "r1"
