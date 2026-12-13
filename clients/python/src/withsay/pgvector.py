"""pgvector connector (frameworks.md §15.6, F40): strike rows whose text repeats an active erratum, undo, refuse.

The connector owns the connection's transaction state: give it a dedicated connection with nothing uncommitted on it.

Works over a PEP 249 connection whose placeholder is `%s` and whose rows are sequences (psycopg 3, psycopg2 by their
docs; not run against PostgreSQL) and a caller-given column mapping. Never imports `psycopg`, `psycopg2`, `pgvector`
or `langchain_postgres`, and never names the vector column. A row matches when the daemon's `reasserts` finds an
active erratum in its text.

The only SQL is three statements built from allow-listed, double-quoted identifiers and `%s` parameters:

    SELECT "id", "text", "meta", "meta" IS NULL FROM T [WHERE "k" = %s AND … AND "id" > %s] ORDER BY "id" LIMIT %s
    UPDATE T SET "text" = %s, "meta" = %s WHERE "id" = %s AND "text" = %s
        AND CAST("meta" AS jsonb) = CAST(%s AS jsonb) [AND "k" = %s …]
    INSERT INTO T ("c1", …) VALUES (%s, …)

Mapping for LangChain's `PGVector` table: `table="langchain_pg_embedding", id_column="id", text_column="document",
metadata_column="cmetadata", where={"collection_id": <uuid>}`.

Limits:
1. Tested only on the standard library's sqlite3 behind a strict shim: that proves statement shape and binding, not
   PostgreSQL typing (`jsonb` coercion of a string parameter, a `uuid` id, `rowcount` under a given driver).
2. The vector column is untouched: similarity search still finds a struck row (the model then reads the marker),
   and a row is not re-embedded on undo either. The stored vector encodes the original text throughout.
3. A write requires the text, the metadata and, with `vector_column`, the vector (as text) to be as they were read
   (frameworks.md §20.3); else the row is `"changed"`. Metadata is compared as `jsonb`, so key order and spacing do
   not count and a `json` or text column works too; NULL is compared with `IS NULL`, and a delete compares a JSON null
   as `jsonb`. A driver that decodes JSON loses
   digits beyond a double, so such a row always reads as `"changed"`, never overwritten. A database whose
   `CAST(x AS jsonb)` is not a JSON cast (sqlite makes it a number) does not compare the metadata.
4. Rows inserted by any path other than `insert`, or without `check`, are not guarded.
5. `asyncpg` and other non-`%s` drivers, dict row factories, composite keys and non-orderable id types are not
   supported; tables without a JSON metadata column are out of scope (`ALTER TABLE … ADD COLUMN withsay jsonb`).
   The id column must be unique and NOT NULL (a primary key): keyset paging skips a row whose id repeats the last id
   of a page. A NULL id or two equal ids within one page raise `ValueError`, in `undo` too: fix the rows, then undo;
   a repeat split exactly at a page boundary cannot be seen with `"id" > %s` and goes unreported.
6. A strike is not a ledger receipt (F32): the trail is the `withsay_*` metadata keys, `policy.strike` is not
   consulted and `apply=True` is the caller's consent. Errata stored hashed are never matched. A row restating
   several errata is struck under all of them (`withsay_corrections`), and `undo` takes back one correction at a
   time, re-rendering the row with the rest while any still applies; a daemon that does not send every correction
   (`reasserts_all`) strikes under one, and the report line says so. `undo()` against a daemon for another ledger
   root restores everything.
7. Metadata is round-tripped through Python's `json`: a float is written back as Python's shortest repr of the
   parsed double, so a number with more digits than a double holds loses them. `NaN` / `Infinity` literals make the
   row `skipped: "metadata"`; a number out of double range (`1e400`) cannot be written back and the row is skipped.

Withholding (`withsay.unlearn`): `locate`, `remove`, `restore` and `reprobe` make the connector a channel
`store:pgvector:<table>:<where values>`. Beside the three statements above it uses, and only for these:

    SELECT "id", "text", "meta", "meta" IS NULL [, CAST("vec" AS text)] FROM T WHERE "id" = %s [AND "k" = %s …]
    DELETE FROM T WHERE <unchanged>
    UPDATE T SET "text" = %s, "meta" = %s [, "vec" = %s] WHERE <unchanged>

where <unchanged> is `"id" = %s AND "text" = %s AND CAST("meta" AS jsonb) = CAST(%s AS jsonb)
[AND CAST("vec" AS text) = %s] [AND "k" = %s …]` (`IS NULL` for a NULL metadata or vector).

`SUPPORT` on the instance says what this connector can do; `"fixture-only"` was proven on a sqlite fake only.

`remove` is one compare-and-set UPDATE that writes the daemon's placeholder and the metadata key `withsay_withheld`;
with `vector_column` it also sets the vector to NULL (zeros of the same length when NULL is refused) after saving it
as text. `Item` has no vector field, so the saved vector travels as `Item.metadata["withsay_vector"]` and comes back
in `Original.metadata` (or `Original.vector`); `restore` writes it back and drops the key. `act="delete"` runs the
DELETE; `restore` then INSERTs the row again under the same id (the vector too, with `vector_column`; without it the
row comes back with no vector, which the outcome says). Not reached: the old vector when `vector_column` is not
given, dead tuples until VACUUM, WAL, replicas, backups, rows of other tables that embed the same text. A table with
other NOT NULL columns the connector does not know cannot be re-inserted: `restore` then reports the driver's error.
`reprobe` needs `search=` (this connector has no similarity search) and never sets `complete`. A row carries a
version tag only when the search returns the metadata: a mapping with the `metadata_column` (or `meta`) key, or a
third element; its `source_version` string is the tag, and a row without the metadata carries none.

A write waits when its check was cut or did not run in full only with `on_incomplete="stop"` (`WithsayIncomplete`);
the default `"proceed"` writes as before, unless the daemon reports `profile: strict`, which makes `"stop"` the
default; an explicit argument wins.
`strict` keeps its meaning. `restore` writes the original text and the
row's current metadata minus `withsay_withheld` (and `withsay_vector`), so a key a person edited during the hold is
kept and the outcome names it.

A column that held SQL NULL or a JSON null travels as `Item.metadata["withsay_null"]` (`"sql"` or `"json"`), and
`restore` writes that back when nothing else is in the metadata. A JSON null is not an object: `strike` and a
placeholder `remove` report the row as `metadata` and leave it, while a delete removes it and `restore` brings the
JSON null back.
"""

from __future__ import annotations

import functools
import itertools
import json
import re
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import Any, cast

from ._strike import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    META_VECTOR,
    META_WITHHELD,
    Change,
    OnIncomplete,
    Report,
    WithsayStruck,
    check_guard_scope,
    check_on_incomplete,
    decide_undo,
    held_by_another,
    intact,
    join_notes,
    one_per_item,
    ordered,
    placeholder_of,
    refuse,
    report_conflicts,
    restore_meta,
    route_version,
    struck_meta,
    struck_text,
    tag_of,
    undo_candidate,
    unsupported,
    version_of,
    versions_of,
    why,
)
from .client import Client
from .revocation import retrieval_route
from .unlearn import Item, Original, Outcome, Pending, Read, Scan

TESTED_WITH = "DB-API 2.0, %s placeholders (psycopg 3, psycopg2); not run against PostgreSQL"
META_NULL = "withsay_null"  # in `Item.metadata`: the column held SQL NULL or a JSON null, not an object
PAGE_SIZE = 500
_DUMPS = functools.partial(json.dumps, allow_nan=False)  # NaN / Infinity would be invalid JSON
_IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]{0,62}")
_UNSET: Any = object()  # an UPDATE that leaves the vector column alone


def _q(name: Any) -> str:
    """The identifier double-quoted, or `ValueError`: only `[A-Za-z_][A-Za-z0-9_]{0,62}` is accepted."""
    if not isinstance(name, str) or not _IDENT.fullmatch(name):
        raise ValueError(f"not an accepted SQL identifier: {name!r}")
    return f'"{name}"'


@dataclass(frozen=True)
class _Row:
    raw_id: Any  # what goes back as a parameter
    text: str
    meta: dict[str, Any] | None  # None: the metadata is not a JSON object, so the row can only be reported
    stored: Any = None  # the metadata column as read, which a write requires to be unchanged
    vector: str | None = None  # the vector as text, only with `vector_column`
    null: str | None = None  # "sql" for SQL NULL, "json" for a JSON null: a decoding driver reads both as None


class PgvectorConnector:
    """The connector owns the connection's transaction state: give it a dedicated connection with nothing
    uncommitted on it. It commits after each scan page and after each written row, and rolls back on a failed scan
    or write. The id column must be unique and NOT NULL (a primary key): keyset paging by id relies on it.

    Strike, undo and write-back refusal for one table scope (`where`) and one withsay `session`. `where` is a required
    keyword: `None` is the whole table, the caller's explicit choice; else equality on those columns. `session` is the
    withsay session whose errata apply; `None` means every active erratum of the ledger root. `to_json` turns the
    metadata dict into the metadata parameter (pass `psycopg.types.json.Jsonb` or `psycopg2.extras.Json` if the
    driver refuses a string); the default `json.dumps(…, allow_nan=False)` refuses NaN / Infinity, so such a row is
    skipped, never written. `limit` bounds a scan; `strict` makes `check` / `insert` raise instead of failing open;
    `on_incomplete="stop"` makes them raise `WithsayIncomplete` when the check of the text was cut or did not run in
    full.

    For `withsay.unlearn`: `name` is the channel name (`store:<name>`; default `pgvector:<table>` and the `where`
    values, joined by `:`), `vector_column` names the column to save, null and put back (every scan reads it, so that a
    write can require it unchanged), and
    `search` is the caller's own retrieval (`query -> rows`, each `(id, text)` or a mapping with `id` and `text`).

    `guard_scope` is the host's hold scope (unlearn.md §21.3), sent with every guarded write: declared by the host; not
    authenticated. Take it from trusted configuration, never from user input.
    """

    def __init__(
        self,
        conn: Any,
        *,
        table: str,
        id_column: str,
        text_column: str,
        metadata_column: str,
        where: dict[str, Any] | None,
        session: str | None,
        client: Client | None = None,
        schema: str | None = None,
        to_json: Callable[[dict[str, Any]], Any] = _DUMPS,
        limit: int = 10_000,
        strict: bool = False,
        on_incomplete: OnIncomplete | None = None,
        vector_column: str | None = None,
        name: str | None = None,
        search: Callable[[str], Iterable[Any]] | None = None,
    guard_scope: str | None = None,
    ) -> None:
        if limit < 1:
            raise ValueError("limit must be at least 1")
        check_on_incomplete(on_incomplete)
        self.on_incomplete: OnIncomplete | None = on_incomplete
        check_guard_scope(guard_scope)
        self.guard_scope = guard_scope
        if where is not None and not where:
            raise ValueError("where={} would mean the whole table: pass where=None to say so")
        where = dict(where or {})
        if any(v is None for v in where.values()):
            raise ValueError("a where value may not be None (equality never matches NULL)")
        self._table = (f"{_q(schema)}." if schema is not None else "") + _q(table)
        self._id, self._text, self._meta = _q(id_column), _q(text_column), _q(metadata_column)
        self._where = [f"{_q(k)} = %s" for k in where]
        self._vec = None if vector_column is None else _q(vector_column)
        self.id_column, self.metadata_column, self.vector_column = id_column, metadata_column, vector_column
        label = ":".join([f"pgvector:{schema + '.' if schema else ''}{table}", *(str(v) for v in where.values())])
        self.channel = "store:" + (name or label)[:100]
        self.can: tuple[str, ...] = ("placeholder", "delete")
        self.not_reached: tuple[str, ...] = (  # what `plan` prints beside this channel (unlearn.md §10.2)
            "dead tuples until VACUUM, WAL and replicas",
            "rows of other tables that embed the same text",
            *(() if vector_column else ("the old vector stays: no vector_column was given",)),
        )
        self.SUPPORT: Mapping[str, str] = {
            "discovery": "fixture-only",
            "conditional_mutation": "fixture-only",  # the SQL predicate has not run on PostgreSQL
            "recovery_fidelity": "fixture-only",
            "version_propagation": "fixture-only",
            "write_interception": "fixture-only",  # `insert` and `check` only
            "retrieval_coverage": "unsupported",  # `reprobe` never sets `complete`
            "writers": "conditional",  # every write carries the §20.3 predicate
        }
        self._search = search
        self._located: dict[str, _Row] = {}
        self.conn = conn
        self.text_column = text_column
        self.where = where
        self.session = session
        self.client = client or Client()
        self.to_json = to_json
        self.limit = limit
        self.strict = strict

    def strike(self, *, apply: bool = False) -> Report:
        """Find rows whose text re-asserts an active erratum of `session`; with `apply`, rewrite them in place.

        Every row of the scope is read before the first write. A row already struck (marker intact) is skipped without
        asking the daemon. Raises on a daemon failure or a failed scan; a failed row write is reported as `skipped`.
        `skipped` is None in a dry run, except `"metadata"`: a row whose metadata is not a JSON object is reported
        so in a dry run too, since that is known without writing.
        """
        rows, scanned, complete = self._scan()
        changes: list[Change] = []
        for r in rows:
            if r.meta is not None and intact(r.text, r.meta):
                continue
            found = ordered(self.client.reasserts_all(r.text, self.session))
            if not found:
                continue
            e = found[0]
            after = struck_text(r.text, found)
            if r.meta is None:  # known before any write, so reported in a dry run too
                skipped: str | None = "metadata"
            else:
                skipped = self._try_update(r, after, struck_meta(r.meta, r.text, found)) if apply else None
            changes.append(Change(str(r.raw_id), e.erratum_id, e.receipt, r.text, after, apply and skipped is None,
                                  skipped))  # fmt: skip
        note = one_per_item(self.client) if changes else None
        noted = tuple(replace(c, note=note) for c in changes)
        return Report(noted, scanned, complete, **report_conflicts("strike", changes))

    def undo(self, erratum_id: str | None = None) -> Report:
        """Take back one correction at a time. With `erratum_id`, that correction is withdrawn from the rows struck
        under it; without, every correction that is no longer active. A row that still re-asserts a correction is
        rendered again with the rest and stays marked; otherwise its original text goes back byte-identical and the
        flag is set false. A row changed since the strike, or whose erratum flag is not a string, is skipped as
        `"changed"`. Raises on a daemon failure or a failed scan.
        """
        rows, scanned, complete = self._scan()
        active = {e.erratum_id for e in self.client.errata(None).items} if erratum_id is None else set()
        # a non-str flag (a list is unhashable) is a candidate here and reported "changed" below, never raised
        todo = [(r, r.meta) for r in rows if r.meta is not None and r.meta.get(META_STRUCK) is True]
        todo = [(r, m) for r, m in todo if undo_candidate(m, erratum_id, active)]
        one = one_per_item(self.client) if todo else None
        changes: list[Change] = []
        for r, meta in todo:
            eid, receipt = str(meta.get(META_ERRATUM)), str(meta.get(META_RECEIPT) or "")
            u = decide_undo(self.client, self.session, r.text, meta, erratum_id, active, single=one is not None)
            note = join_notes(u.note, one)
            if u.state == "changed":
                changes.append(Change(str(r.raw_id), eid, receipt, r.text, r.text, False, "changed", note))
                continue
            skipped = self._try_update(r, u.text, {**meta, **u.flags})
            changes.append(Change(str(r.raw_id), eid, receipt, r.text, u.text, skipped is None, skipped, note))
        return Report(tuple(changes), scanned, complete, **report_conflicts("undo", changes))

    def check(self, text: str) -> None:
        """Raise `WithsayStruck` if `text` re-asserts an active erratum; for write paths the connector does not own
        (an ORM, `PGVector.add_texts`). A daemon failure logs one warning per process and passes, unless `strict`."""
        refuse(
            self.client, [text], self.session, strict=self.strict, on_incomplete=self.on_incomplete,
            scope=self.guard_scope,
        )  # fmt: skip

    def insert(self, values: dict[str, Any]) -> None:
        """`INSERT INTO T (<keys>) VALUES (%s, …)` and commit, refused with `WithsayStruck` when the text column's value
        re-asserts an erratum or repeats withheld content, or the metadata's `source_version` is a withheld tag. The
        metadata is read from a dict, a JSON string or a driver wrapper with `.obj` or `.adapted`; anything else leaves
        the check incomplete. The vector value is whatever the driver adapts; the connector does not look at it."""
        text = values.get(self.text_column)
        raw = values.get(self.metadata_column)
        meta = _meta(getattr(raw, "obj", getattr(raw, "adapted", raw)))  # psycopg 3 Jsonb, psycopg2 Json
        versions, malformed = ((), True) if meta is None else versions_of(meta)
        texts = [text] if isinstance(text, str) else []
        if texts or versions or malformed:
            refuse(
                self.client, texts, self.session, strict=self.strict, on_incomplete=self.on_incomplete,
                versions=versions, malformed_version=malformed, scope=self.guard_scope,
            )  # fmt: skip
        self._insert(values)

    def _insert(self, values: dict[str, Any]) -> None:
        if not values:
            raise ValueError("insert needs at least one column")
        cols = ", ".join(_q(k) for k in values)
        sql = f"INSERT INTO {self._table} ({cols}) VALUES ({', '.join(['%s'] * len(values))})"
        try:
            self.conn.cursor().execute(sql, list(values.values()))
            self.conn.commit()
        except Exception:
            self.conn.rollback()
            raise

    def _scan(self) -> tuple[list[_Row], int, bool]:
        """Keyset pages by id over the scope: the rows with text, the row count, and whether that was all of them."""
        rows: list[_Row] = []
        seen, last, first = 0, None, True
        while True:
            n = min(PAGE_SIZE, self.limit - seen)
            conds = self._where + ([] if first else [f"{self._id} > %s"])
            sql = f"SELECT {self._columns()} FROM {self._table}"
            sql += (" WHERE " + " AND ".join(conds) if conds else "") + f" ORDER BY {self._id} LIMIT %s"
            try:
                cur = self.conn.cursor()
                cur.execute(sql, [*self.where.values(), *([] if first else [last]), n])
                page = list(cur.fetchall())
                self.conn.commit()  # end the read transaction
            except Exception:
                self.conn.rollback()
                raise
            ids = [r[0] for r in page]
            if None in ids or any(a == b for a, b in itertools.pairwise(ids)):
                # raise, not complete=False: the keyset cannot be trusted, and nothing has been written yet
                raise ValueError("the id column must be unique and NOT NULL: the scan read a NULL or repeated id")
            seen += len(page)
            rows += [r for r in map(_row, page) if r is not None]
            if len(page) < n:
                return rows, seen, True
            if seen >= self.limit:
                return rows, seen, False
            last, first = page[-1][0], False

    # -- withsay.unlearn connector interface (design unlearn.md §10.2)

    def locate(self) -> Scan:
        """Read the scope again, as it is now. `complete` is false when `limit` cut the scan. With `vector_column`,
        a row's vector (as text) is in `Item.metadata["withsay_vector"]`. A string `source_version` in the row's
        metadata is `Item.source_version`, the tag a plan finds a row by."""
        rows, _, complete = self._scan()
        self._located = {str(r.raw_id): r for r in rows}
        items = []
        for k, r in self._located.items():
            meta = dict(r.meta or {})
            if r.vector is not None:
                meta[META_VECTOR] = r.vector
            if r.null is not None:
                meta[META_NULL] = r.null
            items.append(Item(k, r.text, version_of(meta), meta))
        return Scan(tuple(items), complete)

    def remove(self, action: Pending) -> Outcome:
        """Placeholder (one compare-and-set UPDATE) or delete (one compare-and-set DELETE), only if the row still has
        the text, metadata and vector `locate` read; the outcome carries the text read back after the write."""
        if (refused := unsupported(self.can, action)) is not None:
            return refused
        seen = self._located.get(action.locator)
        if seen is None:
            return Outcome("skipped", why="the row was not in the last locate")
        ph = str(action.placeholder)
        try:  # before the first write: an error here means nothing changed
            now = self._get(seen.raw_id)
        except Exception as e:
            return Outcome("failed", why=why(e))
        if now is None or now.text != seen.text:
            return Outcome("skipped", why="changed")
        if (other := held_by_another(now.text, action)) and "restore_coverage" in self.client.capabilities():
            return Outcome("skipped", why=f"already withheld by {other}")  # §21.2: the first placeholder stays
        try:  # from the write on, the outcome may be unknown (unlearn.md §21.1)
            if action.act == "delete":
                reason = self._delete(seen)
            elif seen.meta is None:
                return Outcome("skipped", why="metadata")
            else:
                reason = self._blank(seen, ph, {**seen.meta, META_WITHHELD: tag_of(ph)})
            if reason is not None:
                return Outcome("skipped" if reason == "changed" else "failed", why=reason)
            back = self._get(seen.raw_id)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        if action.act == "delete":
            return Outcome("applied", why="recreated by another writer after the delete" if back else None)
        return Outcome("applied", readback=back.text if back else None)

    def _blank(self, row: _Row, ph: str, meta: dict[str, Any]) -> str | None:
        """The placeholder write, with the vector set to NULL, or to zeros of the same length when NULL is refused."""
        try:
            reason = self._update(row, ph, meta, vector=None)
        except Exception as first:
            # A refused NULL is rolled back, so the second statement matches. It matches nothing if the first one did
            # land, and then the first error stands.
            if row.vector is None or self._update(row, ph, meta, vector=_zeros(row.vector)) is not None:
                raise first
            return None
        if reason in (None, "changed") or row.vector is None:
            return reason
        return self._update(row, ph, meta, vector=_zeros(row.vector))

    def restore(self, action: Pending, original: Original) -> Outcome:
        """Put the row back (text, metadata and, with `vector_column`, the vector), only if it still holds the
        placeholder; a deleted row is INSERTed again under its id. A row that already holds the original (an earlier
        call wrote it and was not reported) is `restored` without a write."""
        before = {k: v for k, v in original.metadata.items() if k not in (META_VECTOR, META_NULL)}
        null = original.metadata.get(META_NULL)
        meta = before
        vector = original.vector if original.vector is not None else original.metadata.get(META_VECTOR)
        raw_id = self._located[action.locator].raw_id if action.locator in self._located else action.locator
        try:
            now = self._get(raw_id)
            if action.act == "delete":
                if now is not None:
                    if now.text != original.text or ({} if now.null else now.meta) != before:
                        return Outcome("not_restored", why="the id exists again")
                    return Outcome("restored", readback=now.text)
                values: dict[str, Any] = {
                    self.id_column: raw_id, self.text_column: original.text,
                    self.metadata_column: self._encoded(meta, null), **self.where,
                }  # fmt: skip
                if self.vector_column is not None:
                    values[self.vector_column] = vector
            else:
                if now is not None and now.text == original.text and META_WITHHELD not in (now.meta or {}):
                    return Outcome("restored", readback=now.text)
                tag = None if now is None or now.meta is None else now.meta.get(META_WITHHELD)
                if now is None or now.text != placeholder_of(tag) or action.placeholder not in (None, now.text):
                    why_not = "changed since it was withheld" if now else "the row is absent"
                    return Outcome("not_restored", why=why_not)
                meta, kept = restore_meta(now.meta or {}, before)  # `remove` changed only the text and the flag
        except Exception as e:
            return Outcome("not_restored", why=why(e))
        try:
            if action.act == "delete":
                self._insert(values)
                back = self._get(raw_id)
                kept = None if self._vec is not None else "no vector_column: the row came back without its vector"
            else:
                assert now is not None
                reason = self._update(now, original.text, meta, vector=vector, null=null)
                if reason is not None:
                    return Outcome("not_restored", why=reason)
                back = self._get(raw_id)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        return Outcome("restored", readback=back.text if back else None, why=kept)

    def read(self, action: Pending) -> Read | None:
        """What the table holds under the locator's id now, for `reconcile`; None when more than one row matches."""
        raw_id = self._located[action.locator].raw_id if action.locator in self._located else action.locator
        rows = self._fetch(raw_id)
        if len(rows) > 1:
            return None
        return Read(True, rows[0][1] if isinstance(rows[0][1], str) else None) if rows else Read(False)

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        """A retrieval route from the caller's `search`; `complete` is never set. There is no default: a table has no
        similarity search of its own, so without `search=` this raises."""
        if self._search is None:
            raise NotImplementedError("pgvector has no similarity search: pass search= to PgvectorConnector")

        def field(r: Any, i: int, key: str) -> Any:
            return r.get(key) if isinstance(r, Mapping) else r[i]

        def meta(r: Any) -> Any:
            if isinstance(r, Mapping):
                return r.get(self.metadata_column, r.get("meta"))
            return r[2] if len(r) > 2 else None

        return retrieval_route(
            self.channel, self._search, queries, id=lambda r: str(field(r, 0, "id")),
            text=lambda r: field(r, 1, "text"), version=lambda r: route_version(_meta(meta(r))),
        )  # fmt: skip

    def _get(self, raw_id: Any) -> _Row | None:
        """The row with this id in the scope, or None."""
        rows = self._fetch(raw_id)
        return _row(rows[0]) if len(rows) == 1 else None

    def _fetch(self, raw_id: Any) -> list[Any]:
        sql = f"SELECT {self._columns()} FROM {self._table} WHERE {self._id} = %s"
        sql += "".join(f" AND {c}" for c in self._where)
        try:
            cur = self.conn.cursor()
            cur.execute(sql, [raw_id, *self.where.values()])
            rows = list(cur.fetchall())
            self.conn.commit()  # end the read transaction
        except Exception:
            self.conn.rollback()
            raise
        return rows

    def _encoded(self, meta: dict[str, Any], null: str | None) -> Any:
        """`meta` as it is written. An empty object goes back as the NULL it was read from (`null`)."""
        if meta or null is None:
            return self.to_json(meta)
        return None if null == "sql" else self.to_json(cast("dict[str, Any]", None))

    def _unchanged(self, row: _Row, delete: bool = False) -> tuple[str, list[Any]]:
        """The WHERE of a write to `row`: its id and scope, and its text, metadata and vector still as read."""
        conds, params = [f"{self._id} = %s", f"{self._text} = %s"], [row.raw_id, row.text]
        meta = row.stored
        # A decoded JSON null is matched for a delete only; no UPDATE is sent for such a row.
        if meta is None and delete and row.null == "json":
            meta = "null"
        if meta is None:
            conds.append(f"{self._meta} IS NULL")
        else:  # the column is cast too, so that a `json` or text column compares as well as `jsonb`
            conds.append(f"CAST({self._meta} AS jsonb) = CAST(%s AS jsonb)")
            params.append(meta if isinstance(meta, str) else self.to_json(meta))
        if self._vec is not None and row.vector is None:
            conds.append(f"{self._vec} IS NULL")
        elif self._vec is not None:
            conds.append(f"CAST({self._vec} AS text) = %s")
            params.append(row.vector)
        return " AND ".join(conds + self._where), params + list(self.where.values())

    def _delete(self, row: _Row) -> str | None:
        """DELETE compare-and-set on the row as it was read; why it was not deleted, or None."""
        where, params = self._unchanged(row, delete=True)
        return self._cas(f"DELETE FROM {self._table} WHERE {where}", params)

    def _cas(self, sql: str, params: list[Any]) -> str | None:
        """One compare-and-set statement and its commit; why it was rolled back, or None. A driver error is raised
        (after a rollback): the statement may have landed."""
        try:
            cur = self.conn.cursor()
            cur.execute(sql, params)
            if cur.rowcount != 1:  # 0: edited, deleted or moved out of scope since the scan; >1: id not unique
                self.conn.rollback()
                if cur.rowcount == 0:
                    return "changed"
                if cur.rowcount < 0:
                    return "the driver did not report rowcount; rolled back, not written"
                return f"{cur.rowcount} rows matched the id; rolled back, not written"
            self.conn.commit()
        except Exception:
            self.conn.rollback()
            raise
        return None

    def _columns(self) -> str:
        vector = "" if self._vec is None else f", CAST({self._vec} AS text)"
        return f"{self._id}, {self._text}, {self._meta}, {self._meta} IS NULL{vector}"

    def _update(
        self, row: _Row, new: str, meta: dict[str, Any], vector: Any = _UNSET, null: str | None = None
    ) -> str | None:
        """Compare-and-set on the row as it was read, one commit per row; why it was not written, or None.
        `vector` (a value, or None for NULL) is written too when given and the connector has a `vector_column`.
        Raises what `_cas` raises."""
        with_vec = vector is not _UNSET and self._vec is not None
        sql = f"UPDATE {self._table} SET {self._text} = %s, {self._meta} = %s"
        sql += f", {self._vec} = %s" if with_vec else ""
        try:
            where, params = self._unchanged(row)
            args = [new, self._encoded(meta, null), *([vector] if with_vec else []), *params]
        except Exception as e:  # nothing was sent
            return why(e)
        return self._cas(f"{sql} WHERE {where}", args)

    def _try_update(self, row: _Row, new: str, meta: dict[str, Any]) -> str | None:
        """`_update` for `strike` and `undo`, which report a driver error as `skipped`."""
        try:
            return self._update(row, new, meta)
        except Exception as e:
            return why(e)


def _row(raw: Any) -> _Row | None:
    raw_id, text, meta, sql_null = raw[0], raw[1], raw[2], raw[3]
    vec = str(raw[4]) if len(raw) > 4 and raw[4] is not None else None
    if not isinstance(text, str) or not text:
        return None
    json_null = meta is None or (isinstance(meta, str) and meta.strip() == "null")
    null = "sql" if sql_null else "json" if json_null else None
    return _Row(raw_id, text, None if null == "json" else _meta(meta), meta, vec, null)


def _meta(meta: Any) -> dict[str, Any] | None:
    """The metadata column's value as a dict; None when it is not a JSON object."""
    if meta is None:  # SQL NULL only; a JSON null is not an object
        return {}
    if isinstance(meta, str):
        try:
            meta = json.loads(meta, parse_constant=_reject_constant)
        except ValueError:
            return None
    return dict(meta) if isinstance(meta, dict) else None


def _zeros(vector: str) -> str:
    """A vector of the same length with every component 0, for a column that refuses NULL."""
    return "[" + ",".join("0" for _ in vector.strip("[]").split(",")) + "]"


def _reject_constant(name: str) -> Any:
    raise ValueError(f"{name} is not JSON")


def _str_in(value: Any, ids: set[str]) -> bool:
    return isinstance(value, str) and value in ids


__all__ = [
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_VECTOR",
    "META_WITHHELD",
    "TESTED_WITH",
    "Change",
    "PgvectorConnector",
    "Report",
    "WithsayStruck",
]
