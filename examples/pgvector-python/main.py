"""withsay + pgvector example (frameworks.md §15.6): strike rows that repeat a contradicted claim, then undo.

    uv run --locked main.py      # offline: an in-file sqlite3 stand-in for a psycopg connection; no PostgreSQL

`PgvectorConnector` works over any PEP 249 connection with `%s` placeholders and never imports a driver. Here it
drives `FakePg`, which runs the connector's SQL on the standard library's sqlite3 (in memory) after turning `%s` into
`?`, over a table shaped like LangChain's `langchain_pg_embedding`. Nothing here was run against PostgreSQL.
The example starts its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`), using
`$WITHSAY_BIN` (default: the repo's target/debug/withsay), or the daemon at `$WITHSAY_SERVE` if set.
Scenarios run in order on one ledger; each prints one line and the run exits non-zero if any check fails.
"""

from __future__ import annotations

import json
import os
import sqlite3
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.pgvector import META_STRUCK, PgvectorConnector, WithsayStruck
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write"}
CLAIM = "Order A-17 was refunded"
MEMORY = f"Note: {CLAIM} on Monday."


class FakeCursor:
    def __init__(self, pg: FakePg) -> None:
        self.pg, self.rowcount, self.rows = pg, -1, []

    def execute(self, sql: str, params: list[Any]) -> None:
        assert "'" not in sql and sql.count("%s") == len(params), sql  # values only ever as parameters
        self.pg.statements.append(sql)
        cur = self.pg.db.execute(sql.replace("%s", "?"), params)
        self.rowcount, self.rows = cur.rowcount, cur.fetchall()

    def fetchall(self) -> list[Any]:
        return self.rows


class FakePg:
    """The slice of a psycopg connection the connector uses: cursor, execute, fetchall, rowcount, commit, rollback."""

    def __init__(self) -> None:
        self.db = sqlite3.connect(":memory:")
        self.db.execute("CREATE TABLE langchain_pg_embedding (id TEXT PRIMARY KEY, collection_id TEXT, document TEXT, "
                        "cmetadata TEXT, embedding BLOB)")  # fmt: skip
        self.statements: list[str] = []

    def cursor(self) -> FakeCursor:
        return FakeCursor(self)

    def commit(self) -> None:
        self.db.commit()

    def rollback(self) -> None:
        self.db.rollback()

    def add(self, rid: str, text: str, meta: dict[str, Any] | None = None) -> str:
        """The application's own write path (not guarded); the vector would come from its embedding model."""
        self.db.execute("INSERT INTO langchain_pg_embedding VALUES (?, 'c1', ?, ?, ?)",
                        (rid, text, json.dumps(meta or {}), f"vector of {text}".encode()))  # fmt: skip
        self.db.commit()
        return rid

    def row(self, rid: str) -> tuple[str, dict[str, Any], bytes]:
        text, meta, vec = self.db.execute(
            "SELECT document, cmetadata, embedding FROM langchain_pg_embedding WHERE id = ?", (rid,)
        ).fetchone()
        return text, json.loads(meta), vec

    def count(self) -> int:
        return int(self.db.execute("SELECT count(*) FROM langchain_pg_embedding").fetchone()[0])


def witness(client: Client, claim: dict[str, str], *calls: dict[str, Any]) -> Any:
    trace = {"coverage": "full", "calls": [{"seq": i, **c} for i, c in enumerate(calls)]}
    return client.witness(claims=[claim], trace=trace, tools=TOOLS, session=SESSION).verdicts[0]


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(client: Client) -> list[bool]:
    checks: list[bool] = []
    get = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}}
    refund = {"tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    refunded = {"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}

    # A: the agent read the order, never refunded it, and claimed the refund -> an active erratum.
    bad = witness(client, refunded, get)
    # D (planted here, checked below): a claim no tool call can show -> UNVERIFIABLE, which has no erratum.
    u = witness(client, {"verb": "analysed", "object": "logs", "text": "I analysed the logs"}, get)
    erratum = bad.erratum_id
    checks.append(line("A", "contradicted claim planted", f"{bad.verdict} {bad.rule}, {erratum}",
                       (bad.verdict, bad.rule) == ("CONTRADICTED", "read_only") and erratum is not None))  # fmt: skip

    # The vector table already holds a row restating it, an unrelated one, and one restating the unverifiable claim.
    pg = FakePg()
    hit = pg.add("r1", MEMORY, {"source": "chat"})
    other = pg.add("r2", "Prefers email over phone.")
    logs = pg.add("r3", "I analysed the logs")
    before = {r: pg.row(r) for r in (hit, other, logs)}

    # region withsay-snippet
    # where bounds what a strike can touch (here LangChain's collection); session says whose errata apply.
    # apply=False only reports; apply=True rewrites the text and metadata columns in place, never the vector.
    rows_guard = PgvectorConnector(pg, table="langchain_pg_embedding", id_column="id", text_column="document",
                                   metadata_column="cmetadata", where={"collection_id": "c1"}, session=SESSION,
                                   client=client)  # fmt: skip
    dry = rows_guard.strike(apply=False)
    # endregion withsay-snippet
    checks.append(line("B", "strike(apply=False)", f"{len(dry.changes)} of {dry.scanned} rows would be struck, "
                       f"none changed", [c.id for c in dry.changes] == [hit] and not dry.changes[0].applied
                       and all(pg.row(r) == before[r] for r in before)))  # fmt: skip

    applied = rows_guard.strike(apply=True)
    text, meta, vec = pg.row(hit)
    checks.append(line("C", "strike(apply=True)", f"{hit} → STRUCK {erratum}, vector bytes unchanged",
                       [c.id for c in applied.changes] == [hit] and text.startswith(f"STRUCK {erratum}: ")
                       and meta[META_STRUCK] is True and meta["source"] == "chat" and vec == before[hit][2]
                       and pg.row(other) == before[other]))  # fmt: skip
    print("   " + text.replace("\n", "\n   "))
    print(f"   metadata: withsay_digest {str(meta['withsay_digest'])[:19]}…, withsay_corrections "
          f"{[c['erratum_id'] for c in meta['withsay_corrections']]}")

    # D: the UNVERIFIABLE claim has no erratum, so its row was left alone by the same strike.
    checks.append(line("D", "unverifiable never struck", f"{u.verdict} {u.rule}, row unchanged",
                       u.verdict == "UNVERIFIABLE" and u.erratum_id is None
                       and pg.row(logs) == before[logs]))  # fmt: skip

    # E: inserting the struck claim again is refused before any SQL is sent.
    rows, sent = pg.count(), len(pg.statements)
    try:
        rows_guard.insert({"id": "r4", "collection_id": "c1", "document": CLAIM, "embedding": b"..."})
        refused = None
    except WithsayStruck as e:
        refused = e.erratum.erratum_id
    checks.append(line("E", "insert() write-back", f"WithsayStruck {refused}, nothing inserted",
                       refused == erratum and pg.count() == rows and len(pg.statements) == sent))  # fmt: skip

    # F: the agent does the refund and re-claims: VERIFIED withdraws the erratum.
    fixed = witness(client, refunded, get, refund)
    active = {e.erratum_id for e in client.errata(None).items}
    checks.append(line("F", "verified re-run", f"{fixed.verdict} {fixed.rule}, {erratum} withdrawn",
                       (fixed.verdict, fixed.rule) == ("VERIFIED", "matched") and erratum not in active))  # fmt: skip

    # G: undo() restores every row whose erratum is no longer active, byte-identical.
    undone = rows_guard.undo()
    text, meta, vec = pg.row(hit)
    checks.append(line("G", "undo()", f"{hit} restored byte-identical, flag false, the digest and corrections stay as the trail",
                       [c.id for c in undone.changes] == [hit] and text == MEMORY and meta[META_STRUCK] is False
                       and vec == before[hit][2]))  # fmt: skip
    checks.append(all('"embedding"' not in s for s in pg.statements if not s.startswith("INSERT")))
    return checks


def main() -> int:
    serve = os.environ.get("WITHSAY_SERVE")
    binary = None if serve else Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if binary is not None and not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print(f"withsay serve at {'$WITHSAY_SERVE' if serve else 'a temp root'}; table: in-file sqlite3 fake")
        checks = scenarios(daemon.client())
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
