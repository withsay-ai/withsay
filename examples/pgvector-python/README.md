# withsay + pgvector (Python)

An agent's vector memory keeps a false claim alive long after the run that made it. `withsay.pgvector.PgvectorConnector`
finds the rows of a pgvector table whose text repeats an active erratum and strikes them in place. It refuses to
insert the claim again, and it restores a row once the erratum is withdrawn:

```python
rows_guard = PgvectorConnector(conn, table="langchain_pg_embedding", id_column="id", text_column="document",
                               metadata_column="cmetadata", where={"collection_id": collection_uuid},
                               session=SESSION, client=client)
report = rows_guard.strike(apply=False)   # dry run: what would be struck
rows_guard.strike(apply=True)             # UPDATE of the text and metadata columns only; never DELETE, never the vector
rows_guard.insert({...})                  # INSERT, or WithsayStruck if the text repeats an erratum
rows_guard.check(text)                    # the same refusal, for write paths the connector does not own
rows_guard.undo()                         # restore rows whose erratum has since been withdrawn
```

`conn` is any PEP 249 connection with `%s` placeholders and sequence rows (psycopg 3, psycopg2). **The connector owns
the connection's transaction state**: give it a dedicated connection with nothing uncommitted on it. A row matches
when the daemon's `reasserts` finds an active erratum in its text. UNVERIFIABLE claims have no erratum, so they are
never struck. A strike is not a ledger receipt. The trail is the `withsay_*` keys in the metadata column.

## Run

```sh
WITHSAY_BIN=$PWD/../../target/debug/withsay uv run --locked main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is `../../clients/python`.
No driver, no `pgvector` package and **no PostgreSQL server** is used: `main.py` contains `FakePg`, a PEP 249
connection over the standard library's `sqlite3` in memory that runs the connector's SQL after turning `%s` into
`?`, on a table shaped like LangChain's `langchain_pg_embedding`. The example starts its own `withsay serve` in a
temporary root with a temporary `HOME`, or uses `WITHSAY_SERVE`. It needs no network, no API key and no model.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails. The receipt digest differs on every run.

```
withsay serve at a temp root; table: in-file sqlite3 fake
A contradicted claim planted … CONTRADICTED read_only, E-0001 ok
B strike(apply=False) … 1 of 3 rows would be struck, none changed ok
C strike(apply=True) … r1 → STRUCK E-0001, vector bytes unchanged ok
   STRUCK E-0001: Note: Order A-17 was refunded on Monday.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:dcc8f2c00bef…
   metadata: withsay_digest sha256:<12 hex digits>…, withsay_corrections ['E-0001']
D unverifiable never struck … UNVERIFIABLE uncovered, row unchanged ok
E insert() write-back … WithsayStruck E-0001, nothing inserted ok
F verified re-run … VERIFIED matched, E-0001 withdrawn ok
G undo() … r1 restored byte-identical, flag false, the digest and corrections stay as the trail ok
all checks ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `witness`: the agent read order A-17, never refunded it, and claimed "Order A-17 was refunded". The same session also claims "I analysed the logs". | CONTRADICTED read_only, erratum E-0001. The second claim is UNVERIFIABLE and gets no erratum. |
| B | `strike(apply=False)` over three rows: one restates the claim, one is unrelated, one restates the unverifiable claim | One match is reported and nothing is changed |
| C | `strike(apply=True)` | That row's `document` becomes the `STRUCK` / `ERRATUM` form and its `cmetadata` gains `withsay_struck: true` and keeps `source`, in one compare-and-set `UPDATE` and one commit. The `embedding` bytes are unchanged. The other rows are untouched. |
| D | The same strike, for the row restating the UNVERIFIABLE claim | Never struck |
| E | `insert()` of the claim again | `WithsayStruck` carrying E-0001; no SQL is sent |
| F | The agent refunds A-17 and claims it again | VERIFIED matched, and E-0001 is withdrawn |
| G | `undo()` | The row's text is byte-identical to the original, and `withsay_struck` is false. `withsay_erratum` and `withsay_receipt` stay as the trail. The vector was never touched. |

## Notes

The only SQL the connector sends, built from allow-listed (`[A-Za-z_][A-Za-z0-9_]{0,62}`), always double-quoted
identifiers and `%s` parameters:

```sql
SELECT "id", "text", "meta" FROM T [WHERE "k" = %s AND … AND "id" > %s] ORDER BY "id" LIMIT %s
UPDATE T SET "text" = %s, "meta" = %s WHERE "id" = %s AND "text" = %s [AND "k" = %s …]
INSERT INTO T ("c1", …) VALUES (%s, …)
```

- **The id column must be unique and NOT NULL** (a primary key, as LangChain's `id` is). The scan pages by
  `"id" > <last id of the previous page>`, so a row whose id repeats the last id of a page would never be read. A
  NULL id, or two equal ids within one page, raise `ValueError` before anything is written; a repeat split exactly
  at a page boundary cannot be seen and goes unreported.
- `where` is required. `None` means the whole table. A dict means equality on those columns. No SQL fragment can be
  passed. `session=None` means every active erratum of the ledger root.
- `undo()` without an erratum id restores every struck row whose erratum is not active on the daemon it talks to.
  Against a daemon for a different ledger root, that is all of them, so pass `erratum_id` when unsure.
- `to_json` (default `json.dumps` with `allow_nan=False`) builds the metadata parameter. Pass `psycopg.types.json.Jsonb` or
  `psycopg2.extras.Json` if your driver refuses a string for a `jsonb` column.

Limits (frameworks.md §15.6):

1. **Nothing here was run against PostgreSQL.** The tests and this example run the SQL on `sqlite3`, which proves
   the statement shapes and parameter binding, not PostgreSQL typing (`jsonb` coercion of a string parameter, a
   `uuid` id, `rowcount` under a given driver).
2. The vector column is never read or written. Similarity search still finds a struck row, and the model then reads
   the marker. A row is not re-embedded on undo either, and the stored vector encodes the original text throughout.
3. The metadata column is written whole. A concurrent change to other metadata keys between scan and write is
   overwritten. The compare-and-set covers the text only.
4. Rows written by any path other than `insert`, or without `check`, are not guarded.
5. `asyncpg` and other non-`%s` drivers, dict row factories, composite keys, non-orderable id types and tables
   without a JSON metadata column are not supported. To add a metadata column, run
   `ALTER TABLE … ADD COLUMN withsay jsonb`.
6. The match is `reasserts` (exact or near-exact), so a paraphrase is not caught. A strike is not a ledger receipt,
   and `policy.strike` is not consulted. Errata stored hashed are never matched. A row restating two errata is
   struck under one.
7. Metadata is round-tripped through Python's `json`. A float comes back as the shortest repr of the parsed double,
   so digits beyond a double's precision are lost. A `NaN` / `Infinity` literal makes the row `skipped: "metadata"`,
   and a number out of double range (`1e400`) cannot be written back, so that row is skipped too, never written.
