# withsay withholding on a RAG pipeline (Python)

A pricing memo was chunked into a pgvector-style table and summarised. `withsay.unlearn` withholds the memo, the chunk
that holds the clause (by marker), a chunk tagged with the memo (by tag) and the summary the caller declared (by link).
For the two rows it acts on, the vector is saved, set to NULL and put back exactly on restore.

Withsay changes no model. A chunk that restates the clause in other words has no marker, no tag and no declared link, so
the plan does not find it. The example prints that line (M) as expected: it is a documented miss, listed in what the
plan cannot reach.

```python
subject = Subject("pricing-memo", text=memo, sha256=sha256_of_memo, markers=["15% loyalty discount for Globex"],
                  tags=[version_id], derived=["notes/q3-summary.md"])
chunks = PgvectorConnector(conn, table="chunks", id_column="id", text_column="document",
                           metadata_column="cmetadata", where={"collection_id": "docs"}, session=None,
                           vector_column="embedding")
p = plan(client, subject, [chunks], paths=["docs/*.md"], scope_file="whole")
applied = apply(client, p, [chunks])
```

The shipped connector reads a string `source_version` in a row's metadata as the item's tag, so the plan finds the chunk
tagged with the memo (c2) by tag without a subclass; an earlier version of this example carried a `PgvectorConnector`
subclass for that. The connector also lists its own history (`history:pgvector:chunks:history`: dead tuples until
VACUUM, WAL and replicas) as not reached, which the plan prints and the daemon signs.

| Line | What it shows |
| --- | --- |
| A | the plan finds the memo, the summary and two rows, each with how it was found |
| B | apply writes placeholders in two files and two rows; no marker is left in the repository or the ledger |
| C | the next retrieval returns the placeholders; the model's input holds no clause |
| D | the model says the clause from memory; the answer is sent back |
| M | the paraphrased chunk was not found, and an answer built from it is not caught (expected) |
| E | verify: not observed on the retrieval route, control found; never a pass. The status is `needs_attention` and `reasons` is asserted: 1 channel found and not reached (the table's history, which holds two entries; an earlier daemon counted the entries and said 2), 1 guard sighting (D) and 1 route listed as untested |
| T | the connector's own recheck route reads each row's `source_version`; sent through `verify`, the row that still carries the memo's tag is reported as tagged, because the withholding replaced its text and vector and left the caller's metadata field alone |
| F | a nightly export nobody tested is listed, and the status stays `needs_attention` (earlier the line only required it not to be `found`); then found once the route is given |
| G | restore puts the files and the rows back |
| V | each vector was saved, set to NULL and is back exactly |
| H | `withsay verify` exits 0 and the vault is outside the repository |

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the table is sqlite3 behind a PEP 249 shim, and the model is a script. Nothing here ran against PostgreSQL. The
script exits non-zero if a check fails.
