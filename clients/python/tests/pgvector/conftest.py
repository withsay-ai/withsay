"""`FakePg`: a strict PEP 249 connection over the standard library's sqlite3 in memory (frameworks.md §15.8).

Every statement is checked before it runs: it must have one of the shapes of §15.6 or of the withholding methods
(written out here, not imported from the connector), carry no quote but `"`, no digit and no literal, name only
columns the table has, never name the vector column outside an INSERT unless `allow_vector` is set (a test that
passes `vector_column`), and hold as many `%s` as parameters. Then it runs with `%s` → `?`.
After a failed statement every further one is refused until `rollback`, as PostgreSQL does. No server, no network.
"""

from __future__ import annotations

import json
import os
import re
import sqlite3
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pytest

from withsay import Client, Erratum
from withsay.testing import Daemon, find_conformance

SESSION = "conformance"  # scenario 19's session
I = r'"[A-Za-z_][A-Za-z0-9_]{0,62}"'  # noqa: E741
T = rf"(?:{I}\.)?{I}"
# what a write requires to be as it was read (frameworks.md §20.3): metadata as JSON, the vector as text
JSONB = rf"CAST\({I} AS jsonb\) = CAST\(%s AS jsonb\)"
UNCHANGED = (
    rf" WHERE {I} = %s AND {I} = %s AND (?:{JSONB}|{I} IS NULL)"
    rf"(?: AND (?:CAST\({I} AS text\) = %s|{I} IS NULL))?(?: AND {I} = %s)*"
)
SHAPES = {
    "scan": re.compile(
        rf"SELECT {I}, {I}, {I}, {I} IS NULL(?:, CAST\({I} AS text\))? FROM {T}"
        rf"(?: WHERE {I} [=>] %s(?: AND {I} [=>] %s)*)? ORDER BY {I} LIMIT %s"
    ),
    "get": re.compile(
        rf"SELECT {I}, {I}, {I}, {I} IS NULL(?:, CAST\({I} AS text\))? FROM {T} WHERE {I} = %s(?: AND {I} = %s)*"
    ),
    "update": re.compile(rf"UPDATE {T} SET {I} = %s, {I} = %s(?:, {I} = %s)?" + UNCHANGED),
    "delete": re.compile(rf"DELETE FROM {T}" + UNCHANGED),
    "insert": re.compile(rf"INSERT INTO {T} \({I}(?:, {I})*\) VALUES \(%s(?:, %s)*\)"),
}
VECTOR = "embedding"


def jsonb(value: str | None) -> str | None:
    """PostgreSQL's `jsonb` equality for sqlite, whose own `CAST(x AS jsonb)` is a number: key order and spacing do
    not matter."""
    if value is None:
        return None
    try:
        return json.dumps(json.loads(value), sort_keys=True)
    except ValueError:
        return value


class Jsonb:
    """Stands in for `psycopg.types.json.Jsonb`: a wrapper the driver adapts; the fake unwraps it."""

    def __init__(self, obj: dict[str, Any]) -> None:
        self.obj = obj


class FakeCursor:
    def __init__(self, pg: FakePg) -> None:
        self.pg = pg
        self.rowcount = -1
        self._rows: list[tuple[Any, ...]] = []

    def execute(self, sql: str, params: Any) -> None:
        pg = self.pg
        pg.statements.append((sql, list(params)))
        assert not pg.poisoned, "current transaction is aborted, commands ignored until end of transaction block"
        kind = next((k for k, rx in SHAPES.items() if rx.fullmatch(sql)), None)
        assert kind is not None, f"not one of the three statements of §15.6: {sql}"
        assert "'" not in sql and "`" not in sql and not re.search(r"\d", re.sub(I, "", sql)), sql
        assert sql.count("%s") == len(params), (sql, params)
        # sqlite reads an unknown "name" as a string literal, so every quoted name must be a real one
        names = set(re.findall(r'"([^"]*)"', sql))
        known = pg.columns() | {"main", "app", pg.table}
        assert names <= known, f"unknown identifier in {sql}: {names - known}"
        if kind != "insert" and not pg.allow_vector:
            assert f'"{VECTOR}"' not in sql, f"the vector column was named: {sql}"
        if kind == "update" and pg.before_update is not None:
            hook, pg.before_update = pg.before_update, None
            hook()
        if kind == "scan" and pg.fail_scan:
            pg.poisoned = True
            raise sqlite3.OperationalError("simulated failure of the scan")
        id_at = 3 if f'"{VECTOR}" = %s' in sql.split(" WHERE ")[0] else 2
        if kind == "update" and params[id_at] in pg.fail_ids:
            pg.poisoned = True
            raise sqlite3.OperationalError(f"simulated failure updating {params[id_at]}")
        if kind == "update" and id_at == 3 and params[2] is None and pg.not_null_vector:
            pg.poisoned = True
            raise sqlite3.IntegrityError(f'null value in column "{VECTOR}" violates not-null constraint')
        bound = [p.obj if isinstance(p, Jsonb) else p for p in params]
        bound = [json.dumps(p) if isinstance(p, dict) else p for p in bound]
        sqlite_sql = re.sub(rf"CAST\(({I}) AS jsonb\) = CAST\(%s AS jsonb\)", r"jsonb(\1) = jsonb(?)", sql)
        try:
            cur = pg.db.execute(sqlite_sql.replace("%s", "?"), bound)
        except sqlite3.Error:
            pg.poisoned = True
            raise
        self.rowcount = cur.rowcount
        if kind in ("update", "delete"):
            pg.rowcounts.append(cur.rowcount)
        rows = cur.fetchall()
        if kind in ("scan", "get") and pg.meta_as == "dict":  # as a jsonb reader returns it
            rows = [(r[0], r[1], None if r[2] is None else json.loads(r[2]), *r[3:]) for r in rows]
        self._rows = rows

    def fetchall(self) -> list[tuple[Any, ...]]:
        rows, self._rows = self._rows, []
        return rows


class FakePg:
    """The six PEP 249 calls the connector may use; nothing else (no context manager, no `close`)."""

    def __init__(self, table: str = "items", *, int_ids: bool = False, meta_as: str = "str", pk: bool = True) -> None:
        self.db = sqlite3.connect(":memory:")
        self.db.create_function("jsonb", 1, jsonb, deterministic=True)
        self.rowcounts: list[int] = []  # affected rows of every UPDATE and DELETE
        self.db.execute("ATTACH DATABASE ':memory:' AS app")
        self.table = table
        idtype = ("INTEGER" if int_ids else "TEXT") + (" PRIMARY KEY" if pk else "")
        for schema in ("main", "app"):
            self.db.execute(f'CREATE TABLE "{schema}"."{table}" (id {idtype}, document TEXT, '
                            f'cmetadata TEXT, collection_id TEXT, tenant TEXT, {VECTOR} BLOB)')  # fmt: skip
        self.db.commit()
        self.meta_as = meta_as
        self.statements: list[tuple[str, list[Any]]] = []
        self.commits = 0
        self.rollbacks = 0
        self.poisoned = False
        self.fail_ids: set[Any] = set()
        self.fail_scan = False
        self.allow_vector = False  # set by a test that passes vector_column
        self.not_null_vector = False  # the vector column refuses NULL
        self.before_update: Callable[[], None] | None = None

    def cursor(self) -> FakeCursor:
        return FakeCursor(self)

    def commit(self) -> None:
        assert not self.poisoned, "commit of an aborted transaction"
        self.commits += 1
        self.db.commit()

    def rollback(self) -> None:
        self.rollbacks += 1
        self.poisoned = False
        self.db.rollback()

    # Test helpers: they go to sqlite directly, are not recorded, and commit.
    def columns(self) -> set[str]:
        return {r[1] for r in self.db.execute(f'PRAGMA main.table_info("{self.table}")')}

    def seed(self, rid: Any, text: Any, meta: Any = None, *, collection: str = "c1", tenant: str = "t1",
             schema: str = "main") -> Any:  # fmt: skip
        raw = json.dumps(meta) if isinstance(meta, dict | list) else meta
        self.db.execute(f'INSERT INTO "{schema}"."{self.table}" VALUES (?, ?, ?, ?, ?, ?)',
                        (rid, text, raw, collection, tenant, f"vec-{rid}".encode()))  # fmt: skip
        self.db.commit()
        return rid

    def row(self, rid: Any, schema: str = "main") -> dict[str, Any]:
        sql = f'SELECT document, cmetadata, collection_id, tenant, {VECTOR} FROM "{schema}"."{self.table}" WHERE id = ?'
        r = self.db.execute(sql, (rid,)).fetchone()
        assert r is not None, rid
        try:
            meta = None if r[1] is None else json.loads(r[1])
        except ValueError:
            meta = r[1]
        return {"text": r[0], "meta": meta, "collection": r[2],
                "tenant": r[3], "vector": r[4]}  # fmt: skip

    def vectors(self, schema: str = "main") -> list[tuple[Any, bytes]]:
        return list(self.db.execute(f'SELECT id, {VECTOR} FROM "{schema}"."{self.table}" ORDER BY id'))

    def edit(self, rid: Any, text: str) -> None:
        self.db.execute(f'UPDATE "{self.table}" SET document = ? WHERE id = ?', (text, rid))
        self.db.commit()


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    """A real `withsay serve` in a temp root; fails (does not skip) without $WITHSAY_BIN."""
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the pgvector tests (test 46)"
    with Daemon(binary) as d:
        yield d


@pytest.fixture
def client(daemon: Daemon) -> Iterator[Client]:
    with daemon.client() as c:
        yield c


@pytest.fixture
def erratum(client: Client) -> Erratum:
    """Scenario 19's setup: a read-only trace and a refund claim, which leaves one active erratum."""
    spec = find_conformance(Path(__file__).parent)
    assert spec is not None, "spec/conformance not found"
    scenario = json.loads((spec / "scenarios" / "19-writeback-refused.json").read_text("utf-8"))
    for req in scenario["setup"]:
        client.request(req["op"], req["params"])
    assert len(client.errata(SESSION).items) == 1
    return client.errata(SESSION).items[0]


@pytest.fixture
def pg() -> FakePg:
    return FakePg()
