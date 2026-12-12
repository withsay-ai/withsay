"""The paired cases against PostgreSQL with the pgvector extension, over `psycopg` (version 3). Skipped with a stated
reason unless `WITHSAY_LIVE_PGVECTOR_DSN` is set and `psycopg` is importable. `tools/live-stores/compose.yml` starts a
database for it. The module makes its own schema (a random name) with a table of the shape the connector documents and
drops the schema when each test ends; it touches nothing else in the database. It needs the privilege to
`CREATE EXTENSION IF NOT EXISTS vector`. This repository's doubles cannot carry its glue, so `WITHSAY_LIVE_DOUBLE=1`
skips it."""

from __future__ import annotations

import os
import uuid
from collections.abc import Iterator
from typing import Any

import pytest

from tests.live import support
from tests.live.paired import Paired, PairedWriteGuard
from tests.test_strike import Harness
from withsay import Client
from withsay.pgvector import PgvectorConnector
from withsay.testing import StubServer
from withsay.unlearn import Original

support.gate("pgvector", env=("WITHSAY_LIVE_PGVECTOR_DSN",), package="psycopg", double_ok=False)

COLLECTION = "c1"


class CountedConnection:
    """The connector's connection, counting the UPDATE and INSERT statements it runs."""

    def __init__(self, conn: Any) -> None:
        self.inner = conn
        self.count = 0

    def cursor(self) -> Any:
        outer, cur = self, self.inner.cursor()

        class Cursor:
            def execute(self, sql: str, params: Any = None) -> Any:
                outer.count += sql.startswith(("UPDATE", "INSERT"))
                return cur.execute(sql, params)

            def __getattr__(self, name: str) -> Any:
                return getattr(cur, name)

        return Cursor()

    def __getattr__(self, name: str) -> Any:
        return getattr(self.inner, name)


@pytest.fixture
def h() -> Iterator[Harness]:
    psycopg = support.load("psycopg")
    jsonb = support.load("psycopg.types.json").Jsonb
    schema = "withsay_live_" + uuid.uuid4().hex[:12]
    dsn = os.environ["WITHSAY_LIVE_PGVECTOR_DSN"]
    ids = iter(f"r{n}" for n in range(1, 1000))
    with psycopg.connect(dsn, autocommit=True) as admin, psycopg.connect(dsn) as raw:
        admin.execute("CREATE EXTENSION IF NOT EXISTS vector")
        admin.execute(f'CREATE SCHEMA "{schema}"')
        admin.execute(
            f'CREATE TABLE "{schema}"."items" (id text PRIMARY KEY, document text NOT NULL, '
            "cmetadata jsonb NOT NULL DEFAULT '{}', collection_id text NOT NULL, embedding vector(3))"
        )
        conn = CountedConnection(raw)
        try:
            with StubServer() as stub, Client(stub.endpoint) as client:

                def make(**kw: Any) -> PgvectorConnector:
                    return PgvectorConnector(
                        conn, table="items", schema=schema, id_column="id", text_column="document",
                        metadata_column="cmetadata", where={"collection_id": COLLECTION}, session=None,
                        client=client, to_json=jsonb, **kw,
                    )  # fmt: skip

                def seed(text: str, meta: dict[str, Any]) -> str:
                    row = next(ids)
                    admin.execute(
                        f'INSERT INTO "{schema}"."items" (id, document, cmetadata, collection_id) '
                        "VALUES (%s, %s, %s, %s)",
                        [row, text, jsonb(meta), COLLECTION],
                    )
                    return row

                def read(row: str) -> tuple[str, dict[str, Any]]:
                    got = admin.execute(f'SELECT document, cmetadata FROM "{schema}"."items" WHERE id = %s', [row])
                    found = got.fetchone()
                    assert found is not None, f"row {row} is not in the table"
                    return found[0], dict(found[1])

                def route_rows(rows: list[dict[str, Any]]) -> Any:
                    return lambda _q: [{"id": r["id"], "text": r["text"], "meta": r["metadata"]} for r in rows]

                def add(c: PgvectorConnector, text: str) -> None:
                    c.insert({"id": next(ids), "document": text, "cmetadata": jsonb({}), "collection_id": COLLECTION})

                yield Harness(
                    stub, make, seed, read, lambda i: i, Original, lambda: conn.count, add, route_rows,
                    drops_keys=True,
                )  # fmt: skip
        finally:
            raw.rollback()
            admin.execute(f'DROP SCHEMA "{schema}" CASCADE')


class TestPgvector(Paired, PairedWriteGuard):
    pass
