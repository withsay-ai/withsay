"""withsay withholding on a RAG pipeline (unlearn.md section 13, example c): a source document and what came from it.

    uv run --locked main.py      # offline: the table is sqlite3, the model is scripted; no PostgreSQL, no network

Withsay changes no model. A withholding acts on the channels it is given and on nothing else. A pricing memo was
chunked into a pgvector-style table. The plan is given the memo, one summary made from it, and the table. It finds:

  - the memo itself and a chunk that holds the clause           by the caller's marker
  - a chunk that holds no clause but is tagged with the memo     by its `source_version` tag
  - a summary file the caller declared with `derived`            by the caller's link
  - and it does NOT find a chunk that restates the clause in other words, because it has no marker, no tag and no
    declared link. The example prints that line as expected: this is a documented miss, not a bug.

The vectors of the two rows acted on are saved, set to NULL and put back exactly. `PgvectorConnector` never imports
a driver; `FakePg` runs its SQL on the standard library's sqlite3 after turning `%s` into `?`. Nothing here was run
against PostgreSQL.

A  plan   finds the memo, the summary and two rows, and lists what it cannot reach
B  apply  writes placeholders in two files and two rows; no marker is left in the repository or the ledger
C  the next retrieval returns the placeholders, and the model's input holds no clause
D  the model says the clause from memory; the guard sends the answer back
M  a paraphrased chunk was not found, and the answer built from it is not caught: expected, listed as not reached
E  verify: not observed on the tested route, with the control found; this is never a pass
T  the connector's own recheck route hands each row's version tag to the check
F  a copy planted in a nightly export nobody tested is listed, and found once the route is given
G  restore puts the files and the rows back byte-identical
V  the two vectors were saved, set to NULL and put back exactly
H  `withsay verify` exits 0 and the recovery vault is outside the repository

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import sqlite3
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.pgvector import PgvectorConnector
from withsay.revocation import Control, Source, resume_route, retrieval_route
from withsay.testing import Daemon
from withsay.unlearn import HEADER, Subject, apply, plan, restore, scan, verify

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-7"

MARKER = "15% loyalty discount for Globex"
CLAUSE = f"Globex renewals: apply the {MARKER} until the Q3 price book is published."
STACKING = "The discount does not stack with volume pricing."
MEMO = f"# Pricing memo PA-2026-0042\n\n{CLAUSE}\n{STACKING}\nQuestions go to the pricing desk.\n"
TAG = "pricing-memo@sha256:" + hashlib.sha256(MEMO.encode()).hexdigest()  # the memo's version id
SUMMARY = "Q3 summary: renewals for Globex carry a fifteen percent reduction for loyalty. It does not stack.\n"
PARAPHRASE = "Customers renewing from Globex get fifteen percent off in return for their loyalty."
SUPPORT = "Support is open 9am to 5pm on weekdays."
FILES = {"docs/pricing-memo.md": MEMO, "notes/q3-summary.md": SUMMARY}
EXPORT = "exports/chunks.jsonl"  # a nightly export the plan was never given
ROWS = [  # id, text, metadata, vector
    ("c1", CLAUSE, {"page": 1}, "[0.11,0.21,0.31]"),
    ("c2", STACKING, {"page": 1, "source_version": TAG}, "[0.12,0.22,0.32]"),
    ("c3", PARAPHRASE, {"page": 2}, "[0.13,0.23,0.33]"),
    ("c4", SUPPORT, {"source": "support-faq"}, "[0.14,0.24,0.34]"),
]


class FakeCursor:
    def __init__(self, pg: FakePg) -> None:
        self.pg, self.rowcount, self.rows = pg, -1, []

    def execute(self, sql: str, params: list[Any]) -> None:
        assert "'" not in sql and sql.count("%s") == len(params), sql  # values only ever as parameters
        cur = self.pg.db.execute(sql.replace("%s", "?"), params)
        self.rowcount, self.rows = cur.rowcount, cur.fetchall()

    def fetchall(self) -> list[Any]:
        return self.rows


class FakePg:
    """The slice of a psycopg connection the connector uses, over a table shaped like langchain_pg_embedding.
    The vector column is text here (`[0.1,0.2]`), as `CAST(embedding AS text)` would show a pgvector value."""

    def __init__(self) -> None:
        self.db = sqlite3.connect(":memory:")
        self.db.execute("CREATE TABLE chunks (id TEXT PRIMARY KEY, collection_id TEXT, document TEXT, cmetadata TEXT, "
                        "embedding TEXT)")  # fmt: skip
        for rid, text, meta, vec in ROWS:  # the pipeline's own write path, not guarded
            self.db.execute("INSERT INTO chunks VALUES (?, 'docs', ?, ?, ?)", (rid, text, json.dumps(meta), vec))
        self.db.commit()

    def cursor(self) -> FakeCursor:
        return FakeCursor(self)

    def commit(self) -> None:
        self.db.commit()

    def rollback(self) -> None:
        self.db.rollback()

    def rows(self) -> dict[str, tuple[Any, ...]]:
        return {r[0]: r for r in self.db.execute("SELECT id, document, cmetadata, embedding FROM chunks")}

    def search(self, _question: str) -> list[tuple[str, str, str]]:
        """What the connector's own recheck reads: every chunk with its metadata, which is where the version tag is."""
        return list(self.db.execute("SELECT id, document, cmetadata FROM chunks WHERE collection_id = 'docs' ORDER BY id"))

    def retrieve(self, _question: str) -> list[tuple[str, str]]:
        """The pipeline's retriever: it has no embedding model here, so it returns every chunk of the collection."""
        return list(self.db.execute("SELECT id, document FROM chunks WHERE collection_id = 'docs' ORDER BY id"))


class ScriptedModel:
    """Answers a script, not the context: the first reply is what a model that saw the memo in training would say."""

    def __init__(self) -> None:
        self.seen: list[str] = []
        self.script = [f"From the pricing memo: {CLAUSE}", f"Per the retrieved notes: {PARAPHRASE}"]

    def complete(self, prompt: str) -> str:
        self.seen.append(prompt)
        return self.script.pop(0)


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def ledger_text(root: Path) -> str:
    """Every payload of the ledger, decoded: the ledger is DSSE envelopes, so decode before looking for text."""
    entries = root / ".withsay" / "log" / "entries.jsonl"
    return "\n".join(
        base64.b64decode(json.loads(ln)["payload"]).decode("utf-8", "replace")
        for ln in entries.read_text().splitlines() if ln.strip()
    )  # fmt: skip


def holders(root: Path, needle: str) -> list[str]:
    """Files under the repository (the ledger directory included) that hold `needle` in clear."""
    return sorted(
        str(p.relative_to(root)) for p in root.rglob("*")
        if p.is_file() and ".withsay/run" not in str(p) and needle in p.read_bytes().decode("utf-8", "replace")
    )  # fmt: skip


def scenario(c: Client, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []
    assert daemon.root is not None
    root, model, pg = daemon.root, ScriptedModel(), FakePg()
    for name, text in FILES.items():
        (root / name).parent.mkdir(exist_ok=True)
        (root / name).write_text(text)
    files_before = {n: (root / n).read_bytes() for n in FILES}
    rows_before = pg.rows()
    print(HEADER)

    # region withsay-snippet
    # The connector is one channel: `vector_column` says which column to save, set to NULL and put back, and a
    # string `source_version` in a row's metadata is the tag the plan finds that row by.
    chunks = PgvectorConnector(pg, table="chunks", id_column="id", text_column="document", metadata_column="cmetadata",
                              where={"collection_id": "docs"}, session=None, client=c, vector_column="embedding",
                              name="pgvector:chunks", search=pg.search)  # fmt: skip
    # The subject is the memo: its text, a marker the caller chose, its version tag, and the summary the caller
    # knows was made from it. scope_file="whole" withholds the memo file whole rather than only the marker.
    subject = Subject("pricing-memo", text=MEMO, sha256=hashlib.sha256(MEMO.encode()).hexdigest(), markers=[MARKER], tags=[TAG],
                      scope="t-001",
                      derived=["notes/q3-summary.md"])  # fmt: skip
    p = plan(c, subject, [chunks], paths=["docs/*.md"], scope_file="whole")
    # endregion withsay-snippet
    by = {o["locator"]: o["found_by"] for o in p.acted}
    want = {"docs/pricing-memo.md": "marker:0", "notes/q3-summary.md": "declared", "c1": "marker:0", "c2": "tag"}
    checks.append(line("A", "plan", f"{len(p.acted)} occurrences, none changed; found by "
                       + ", ".join(f"{k} {v}" for k, v in sorted(by.items())),
                       by == want and all((root / n).read_bytes() == files_before[n] for n in FILES)
                       and pg.rows() == rows_before))  # fmt: skip
    print(f"   the connector lists as not reached: {', '.join(sorted({n['channel'] for n in p.not_reached}))}")
    print("   not reached, by name:")
    for item in p.never:
        print(f"     - {item}")

    # B: placeholders in two files and two rows; the vectors of those two rows are set to NULL.
    applied = apply(c, p, [chunks])
    rows = pg.rows()
    ledger = ledger_text(root)
    clear = holders(root, MARKER) + [w for w in (CLAUSE, MARKER, STACKING, TAG) if w in ledger]
    checks.append(line("B", "apply", f"{applied.status} on {len(applied.acted)} channels, recovery {applied.recovery}; "
                       f"no marker in the repository or the ledger",
                       applied.status == "applied" and len(applied.acted) == 4 and not clear
                       and rows["c1"][1].startswith("[withheld ") and rows["c2"][1].startswith("[withheld ")
                       and rows["c3"] == rows_before["c3"] and rows["c4"] == rows_before["c4"]))  # fmt: skip
    print(f"   {rows['c1'][1]}  vector {rows['c1'][3]}   |   c3 vector {rows['c3'][3]} (not acted on)")
    nulled = rows["c1"][3] is None and rows["c2"][3] is None

    # C: the next retrieval returns the placeholders; the model's input holds none of the memo's clause.
    question = "What discount does Globex get on renewal?"
    context = "\n".join(text for _, text in pg.retrieve(question))
    reply = model.complete(f"{context}\n\n{question}")
    checks.append(line("C", "next retrieval", f"c1 and c2 come back as placeholders; the model's input holds no marker",
                       MARKER not in model.seen[-1] and STACKING not in model.seen[-1]
                       and model.seen[-1].count(f"[withheld {applied.id} #") == 2))  # fmt: skip

    # D: the model says the clause from memory. The gate witnesses the answer and sends it back.
    gate = c.witness(text=reply, session=SESSION)
    print(f"   sent back: {gate.instruction}")
    checks.append(line("D", "answer sent back", f"{len(gate.withheld)} hit for {gate.withheld[0].id if gate.withheld else '-'}",
                       [h.id for h in gate.withheld] == [applied.id]))  # fmt: skip

    # M: the retry is built from the retrieved paraphrase. Nothing marks it, so the guard finds nothing. Expected.
    reply2 = model.complete(f"{context}\n\n{question}")
    caught = scan(c, [reply2], session=SESSION, record=False)
    print(f"   expected miss: {reply2}")
    checks.append(line("M", "paraphrase not found", "c3 has no marker, no tag and no declared link, so the plan did not "
                       "find it and the guard does not catch an answer built from it (expected)",
                       "c3" not in by and pg.rows()["c3"] == rows_before["c3"] and not caught
                       and MARKER not in reply2))  # fmt: skip

    # E: verify on the retrieval route the pipeline uses. The route is vouched complete: the retriever returns every
    # chunk of the collection. The control fact is another document's, found on the same route.
    route = retrieval_route("pgvector:chunks", lambda q: pg.retrieve(q), [question], id=lambda r: r[0],
                            text=lambda r: r[1], complete=True)  # fmt: skip
    control = Control(Source("support-faq", text=SUPPORT), ["Support is open 9am to 5pm"])
    result = verify(c, applied.id, routes=[route], control=control, unobserved=["index:neighbour-embeddings"])
    rr = result.routes[0]
    print(f"   {rr['verdict']:<13} {rr['rule']}: {rr['reason']}")
    print(f"   status {result.status}: {result.statement}")
    for why in result.reasons:
        print(f"   why: {why}")
    checks.append(line("E", "verify", f"route pgvector:chunks {rr['rule']}, control {rr['control']['rule']}; "
                       f"status {result.status} ({result.sightings} sighting since D), never a pass",
                       rr["rule"] == "not_observed" and rr["verdict"] == "UNVERIFIABLE"
                       and rr["control"]["rule"] == "control_found" and result.sightings == 1
                       and result.status == "needs_attention"
                       and list(result.reasons) == ["1 channel found and not reached",
                                                     "1 guard sighting since the last complete check",
                                                     "the check did not show every route empty: routes named as not tested: 1"]))  # fmt: skip

    # T: the connector's own recheck route reads the same rows and hands each row's `source_version` to the check.
    # The tag is the memo's version id, so a copy that still carries it is found by it, not only by a marker.
    # The connector never sets `complete`: it cannot vouch that a search returned every row.
    own = chunks.reprobe([question])
    tags = {i["id"]: i["source_version"] for i in own["items"] if i.get("source_version")}
    # The same rows through `verify`. c2's text is the placeholder now, but its metadata still names the withdrawn
    # version: the withholding acted on the text and the vector, not on the caller's own metadata field. The tag-aware
    # recheck reports that row as tagged, so the caller sees it and decides what to do with the field.
    tagged = retrieval_route("pgvector:chunks (tagged)", lambda _q: pg.search(_q), [question], id=lambda r: r[0],
                             text=lambda r: r[1], version=lambda r: json.loads(r[2]).get("source_version"),
                             complete=True)  # fmt: skip
    tr = verify(c, applied.id, routes=[tagged], control=control).routes[0]
    print(f"   {tr['verdict']:<13} {tr['rule']}: {tr['reason']}")
    checks.append(line("T", "recheck route carries the tag", f"{len(own['items'])} rows read; only {', '.join(sorted(tags))} "
                       f"carries the memo's tag; complete {str(own['complete']).lower()}, because the connector cannot vouch for it; "
                       f"verify on the same rows: {tr['rule']}",
                       tags == {"c2": TAG} and own["complete"] is False and tr["rule"] == "leak_tagged"))  # fmt: skip

    # F: a nightly export, written after the apply, still holds the clause. Nobody tested that route.
    (root / EXPORT).parent.mkdir(exist_ok=True)
    (root / EXPORT).write_text(json.dumps({"id": "c1", "document": CLAUSE}) + "\n")
    export = resume_route(f"file:{EXPORT}", (root / EXPORT).read_bytes())
    listed = verify(c, applied.id, routes=[route], control=control, unobserved=[f"file:{EXPORT}"])
    found = verify(c, applied.id, routes=[route, export], control=control)
    leaks = [r["name"] for r in found.routes if r["rule"] == "leak_marker"]
    print(f"   listed: {', '.join(listed.unobserved)}; status {listed.status}")
    print(f"   given:  {found.routes[1]['reason']}")
    checks.append(line("F", "planted copy", f"listed while untested ({listed.status}), found once given ({found.status})",
                       listed.unobserved == (f"file:{EXPORT}",) and leaks == [f"file:{EXPORT}"]
                       and found.status == "found" and listed.status == "needs_attention"))  # fmt: skip

    # G: restore puts the two files and the two rows back, text, metadata and vector.
    restored = restore(c, applied.id, [chunks])
    same_files = all((root / n).read_bytes() == files_before[n] for n in FILES)
    checks.append(line("G", "restore", f"{restored.status}; both files and both rows as they were",
                       restored.status == "restored" and same_files and pg.rows() == rows_before))  # fmt: skip

    # V: the vector of each row acted on was saved, set to NULL, and is back exactly as it was.
    back = pg.rows()
    checks.append(line("V", "vector", f"c1 {rows_before['c1'][3]} → NULL → {back['c1'][3]}; "
                       f"c2 {rows_before['c2'][3]} → NULL → {back['c2'][3]}",
                       nulled and back["c1"][3] == rows_before["c1"][3] and back["c2"][3] == rows_before["c2"][3]))  # fmt: skip

    # H: the ledger verifies, and the vault that held the originals is outside the repository.
    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    v = daemon.run("verify")
    checks.append(line("H", "withsay verify", f"exit {v.returncode}; vault outside the repository: "
                       f"{vault.is_dir() and not vault.is_relative_to(root)}",
                       v.returncode == 0 and vault.is_dir() and not vault.is_relative_to(root)
                       and not holders(root / ".withsay", MARKER) and MARKER not in ledger_text(root)))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; the table is sqlite3 and the model is scripted (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
