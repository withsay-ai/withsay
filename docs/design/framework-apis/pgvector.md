# pgvector: verified notes for the withsay memory connector

Checked on 2026-12-11 against the wheels of **`pgvector` 0.5.1** (PyPI, https://pypi.org/project/pgvector/0.5.1/) and **`langchain-postgres` 0.0.19** (PyPI, https://pypi.org/project/langchain-postgres/0.0.19/), downloaded without dependencies, unpacked under `target/` and deleted afterwards, and the pages https://www.psycopg.org/psycopg3/docs/basic/params.html, https://www.psycopg.org/psycopg3/docs/basic/adapt.html and https://www.psycopg.org/docs/extras.html (fetched the same day). **Nothing was installed, imported or run; no PostgreSQL server was started or contacted.** Marks: **VERIFIED**, **(u)** (the implementing agent checks it and records the result here, `frameworks.md` §8.1).

## The surface: a DB-API 2.0 connection, not `langchain_postgres`

pgvector is a PostgreSQL extension (a `vector` column type and distance operators). There is no "pgvector store" object: the store is the application's own table. The Python package `pgvector` only registers type adapters (`pgvector/psycopg/register.py`: `register_vector(conn)`), which a connector that never touches the vector column does not need.

| | DB-API connection + column mapping (chosen) | over `langchain_postgres.PGVector` |
| --- | --- | --- |
| Lists rows | `SELECT` | no listing API (`get_by_ids` only, `vectorstores.py:2230`) |
| Changes text | `UPDATE` of the text and metadata columns; **the vector column is not read or written** | `add_embeddings` upserts (`on_conflict_do_update`, `:791`, VERIFIED); `add_texts(ids=…)` is believed to embed the texts through the embedding model and call it ((u): its body was not read) |
| Imports | none (duck-typed `conn`) | `langchain_postgres`, SQLAlchemy, `langchain-core` |
| Covers | any table, including LangChain's | LangChain's two tables only |

Raw SQL is needed either way, so the smaller sound surface is the first. LangChain's tables are then just a mapping (VERIFIED, `langchain_postgres/vectorstores.py:201-216`): table `langchain_pg_embedding`, id `id` (`String`, primary key), text `document` (`String`, nullable), metadata `cmetadata` (`JSONB`, nullable), scope `collection_id` (UUID of the row in `langchain_pg_collection`). The newer `langchain_postgres.v2` store uses caller-named tables with defaults `langchain_id`, `content`, `langchain_metadata` (`v2/async_vectorstore.py`).

## DB-API facts the connector relies on

- VERIFIED (psycopg 3 params page): values are passed with `%s` placeholders and a sequence; "the query and the parameters are sent to the server separately". The psycopg2 extras page shows the same `%s` style (`curs.execute("insert into mytable (jsondata) values (%s)", [Json({'a': 100})])`). (u) That a placeholder can never stand for a table or column name (believed; the sentence was not located). Not load-bearing: the connector never passes an identifier as a parameter.
- VERIFIED (psycopg 3 adapt page; psycopg2 extras page): `json` / `jsonb` values **read** from the database are converted to Python objects (psycopg2 for `jsonb` since 2.5.4). To **write** a Python object as JSON both drivers want a wrapper (`psycopg.types.json.Jsonb`, `psycopg2.extras.Json`).
- (u) Writing the metadata as a **`json.dumps` string parameter** into a `json` / `jsonb` column without a wrapper (believed to work on both drivers: an untyped string literal is coerced to the column type). The connector takes a `to_json` callable (default `json.dumps`) so a caller can pass the driver's wrapper instead.
- (u) PEP 249 details used: `conn.cursor()`, `cursor.execute(sql, params)`, `cursor.fetchall()`, `cursor.rowcount` after an `UPDATE`, `conn.commit()`, `conn.rollback()`; rows as sequences (the default row factory). `asyncpg` is not DB-API (`$1` placeholders) and is out of scope. (u) `pg8000.dbapi` (believed `paramstyle = "format"`, i.e. `%s`).
- (u) After a failed statement PostgreSQL rejects every further statement of the transaction until `ROLLBACK` (standard behaviour, not re-read today). The connector commits or rolls back after each write for that reason.
- (u) Identifier quoting: `"name"` with an embedded `"` doubled (SQL standard; the PostgreSQL lexical-structure page was fetched but the sentence was not located). **Not load-bearing:** the connector only accepts identifiers matching `[A-Za-z_][A-Za-z0-9_]{0,62}` and then always double-quotes them, so no accepted name contains a quote. Quoting makes names case-sensitive: the caller gives the name exactly as stored.

## What a fake cannot show

The connector's tests run its SQL through the standard library's `sqlite3` (in memory, behind a strict shim that turns `%s` into `?`). That proves the statements parse, bind the right number of parameters and never build a value into the SQL text. It does **not** prove PostgreSQL type behaviour (`jsonb` coercion, a `uuid` id column, `rowcount` under a given driver). Those stay (u) until someone runs the connector against a real server, which this round does not allow.

## Status of the (u) items after implementation (agent PG, 2026-12-11)

No package was installed, no page was fetched and no PostgreSQL server was started for the implementation; nothing under `target/` holds psycopg or pgvector source. So **no (u) above is resolved**. What the sqlite3 runs show is listed against each, and it is not a resolution.

| (u) | Status |
| --- | --- |
| `add_texts(ids=…)` re-embeds through the model | Not resolved. Not load-bearing: the connector does not use `langchain_postgres`. |
| A placeholder cannot stand for an identifier | Not resolved. Not load-bearing: identifiers are never parameters. |
| A `json.dumps` string parameter is accepted by a `json` / `jsonb` column | Not resolved; shown on sqlite3 only (a `TEXT` column). `to_json` remains the escape hatch. |
| PEP 249 calls (`cursor`, `execute`, `fetchall`, `rowcount`, `commit`, `rollback`), sequence rows | Not resolved for psycopg; the connector uses exactly these six and nothing else (no context manager, no `close`, no `executemany`), shown on sqlite3 only. |
| `pg8000.dbapi` is `%s` | Not resolved. |
| A failed statement aborts the transaction until `ROLLBACK` | Not resolved; `FakePg` simulates it (every statement after an error is refused until `rollback`, a commit of the aborted transaction fails) and the connector rolls back after a failed write. |
| Identifier quoting rules | Not resolved. Not load-bearing: accepted names contain no `"`. |

Implementation choices where §15.6 is silent (also in the agent report): `rowcount == 0` rolls back before reporting `"changed"`; `rowcount > 1` (a non-unique id) rolls back and reports `"<n> rows matched the id; rolled back, not written"`; `rowcount == -1` (the driver cannot tell) rolls back and reports `"the driver did not report rowcount; rolled back, not written"`; a failed scan `SELECT` rolls back and re-raises; a NULL id or two equal adjacent ids in a scan page raise `ValueError` (chosen over `complete=False` because nothing is written yet and a report could be mistaken for a full one; a repeat split exactly at a page boundary is invisible to `"id" > %s` and is a documented limit); `to_json` defaults to `json.dumps(…, allow_nan=False)` and a metadata `str` is parsed with a `parse_constant` that rejects `NaN` / `Infinity`, so such rows are skipped, never written (float digits beyond a double are lost: a documented limit); a struck row whose `withsay_erratum` is not a `str` is reported by `undo()` as `"changed"`, never raised; `where={}` raises `ValueError` (say `where=None` for the whole table); `insert({})` raises `ValueError`; a failing `insert` rolls back and re-raises; a metadata `str` that is not valid JSON, or is the JSON `null`, is treated as a non-object (`skipped: "metadata"`), while a `None` from the driver (SQL `NULL`, or a `jsonb` reader's JSON `null`) is `{}`; a `"metadata"` row is reported with `skipped: "metadata"` in a dry run too.
