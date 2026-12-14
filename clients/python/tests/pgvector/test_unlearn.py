"""T18 (unlearn.md §16) for the pgvector connector, against the strict `FakePg` and an in-process `StubServer`
(no daemon, no PostgreSQL, no network)."""

from __future__ import annotations

from typing import Any

import pytest

from tests.pgvector.conftest import VECTOR, FakePg
from withsay import Client
from withsay.pgvector import META_VECTOR, META_WITHHELD, PgvectorConnector, WithsayStruck
from withsay.testing import StubServer
from withsay.unlearn import Original, Pending

FACT = "Apply the 15% loyalty discount for Globex."
PH = "[withheld W-0042 #1]"
MAPPING: dict[str, Any] = {
    "table": "items",
    "id_column": "id",
    "text_column": "document",
    "metadata_column": "cmetadata",
}


def pending(locator: str, act: str = "placeholder") -> Pending:
    return Pending(1, "store:pgvector:items:c1", locator, act, placeholder=PH, pre_hs="h")


def conn(pg: Any, **kw: Any) -> PgvectorConnector:
    kw.setdefault("where", {"collection_id": "c1"})
    return PgvectorConnector(pg, session=None, **{**MAPPING, **kw})


def vec(pg: FakePg, rid: str) -> str | None:
    """The stored vector as text, whatever sqlite kept it as."""
    v = pg.row(rid)["vector"]
    return v.decode() if isinstance(v, bytes) else v


def statements(pg: FakePg) -> str:
    return "\n".join(sql for sql, _ in pg.statements)


def test_channel_and_modes(pg: FakePg) -> None:
    c = conn(pg)
    assert (c.channel, c.can) == ("store:pgvector:items:c1", ("placeholder", "delete"))
    assert conn(pg, name="pgvector:docs").channel == "store:pgvector:docs"


def test_not_reached_depends_on_the_vector_column(pg: FakePg) -> None:
    assert any("old vector stays" in n for n in conn(pg).not_reached)
    assert not any("vector" in n for n in conn(pg, vector_column=VECTOR).not_reached)


def test_locate_honours_limit_and_never_names_the_vector_without_vector_column(pg: FakePg) -> None:
    for i in range(5):
        pg.seed(f"r{i}", f"fact number {i}", {"rank": i})
    pg.seed("x", "other collection", collection="c2")
    cut = conn(pg, limit=3).locate()
    assert len(cut.items) == 3 and cut.complete is False
    full = conn(pg, limit=50).locate()
    assert [(i.id, i.text, i.metadata) for i in full.items][1] == ("r1", "fact number 1", {"rank": 1}) and full.complete
    assert VECTOR not in statements(pg)


def test_locate_fills_source_version_from_the_metadata_tag(pg: FakePg) -> None:
    pg.seed("r1", "tagged chunk", {"source_version": "v-7", "page": 1})
    pg.seed("r2", "untagged chunk", {"page": 2})
    pg.seed("r3", "a tag that is no string", {"source_version": 7})
    pg.seed("r4", "no metadata")
    items = {i.id: i for i in conn(pg).locate().items}
    assert [items[k].source_version for k in ("r1", "r2", "r3", "r4")] == ["v-7", None, None, None]
    assert items["r1"].metadata == {"source_version": "v-7", "page": 1}  # the tag stays in the metadata for restore


def test_remove_is_one_compare_and_set_update_and_leaves_the_vector(pg: FakePg) -> None:
    pg.seed("r1", FACT, {"source": "chat"})
    pg.seed("r2", "Lives in Lisbon.")
    c = conn(pg)
    c.locate()
    pg.statements.clear()
    out = c.remove(pending("r1"))
    assert (out.state, out.readback, out.why) == ("applied", PH, None)
    row = pg.row("r1")
    assert row["text"] == PH and row["meta"] == {"source": "chat", META_WITHHELD: "W-0042#1"}
    assert vec(pg, "r1") == "vec-r1"  # without vector_column the old vector stays
    assert pg.row("r2")["text"] == "Lives in Lisbon."
    writes = [s for s, _ in pg.statements if s.startswith(("UPDATE", "DELETE", "INSERT"))]
    assert len(writes) == 1 and writes[0].startswith("UPDATE") and VECTOR not in statements(pg)


def test_remove_is_compare_and_set(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    c = conn(pg)
    c.locate()
    pg.edit("r1", FACT + " Edited.")
    pg.statements.clear()
    out = c.remove(pending("r1"))
    assert (out.state, out.why) == ("skipped", "changed")
    assert pg.row("r1")["text"] == FACT + " Edited." and not any(s.startswith("UPDATE") for s, _ in pg.statements)
    assert c.remove(pending("nope")).state == "skipped"


def test_remove_is_skipped_when_the_row_moves_between_the_read_and_the_write(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    c = conn(pg)
    c.locate()
    pg.before_update = lambda: pg.edit("r1", "Changed in between.")
    out = c.remove(pending("r1"))
    assert (out.state, out.why) == ("skipped", "changed") and pg.row("r1")["text"] == "Changed in between."


def test_remove_reports_a_failing_write_and_a_non_object_metadata_row(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    pg.seed("r2", "Second.", "[1, 2]")
    c = conn(pg)
    c.locate()
    pg.fail_ids.add("r1")
    out = c.remove(pending("r1"))
    assert out.state == "unknown" and "simulated failure" in (out.why or "") and pg.row("r1")["text"] == FACT
    assert c.remove(pending("r2")) == c.remove(pending("r2")) and c.remove(pending("r2")).why == "metadata"


def test_with_a_vector_column_the_vector_is_saved_nulled_and_put_back_exactly(pg: FakePg) -> None:
    pg.allow_vector = True
    pg.seed("r1", FACT, {"source": "chat"})
    pg.db.execute(f"UPDATE items SET {VECTOR} = ? WHERE id = ?", ("[0.5,1.5,2.5]", "r1"))
    pg.db.commit()
    c = conn(pg, vector_column=VECTOR)
    scan = c.locate()
    assert scan.items[0].metadata == {"source": "chat", META_VECTOR: "[0.5,1.5,2.5]"}
    assert c.remove(pending("r1")).state == "applied"
    assert vec(pg, "r1") is None and pg.row("r1")["meta"] == {"source": "chat", META_WITHHELD: "W-0042#1"}
    out = conn(pg, vector_column=VECTOR).restore(pending("r1"), Original(scan.items[0].text, scan.items[0].metadata))
    assert (out.state, out.readback) == ("restored", FACT)
    row = pg.row("r1")
    assert row["text"] == FACT and row["meta"] == {"source": "chat"} and vec(pg, "r1") == "[0.5,1.5,2.5]"


def test_a_column_that_refuses_null_gets_zeros_of_the_same_length(pg: FakePg) -> None:
    pg.allow_vector, pg.not_null_vector = True, True
    pg.seed("r1", FACT)
    pg.db.execute(f"UPDATE items SET {VECTOR} = ? WHERE id = ?", ("[0.5,1.5,2.5]", "r1"))
    pg.db.commit()
    c = conn(pg, vector_column=VECTOR)
    c.locate()
    out = c.remove(pending("r1"))
    assert out.state == "applied" and vec(pg, "r1") == "[0,0,0]"


def test_restore_is_refused_when_the_row_changed(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    c = conn(pg)
    c.locate()
    c.remove(pending("r1"))
    pg.edit("r1", "Rewritten since.")
    pg.statements.clear()
    out = c.restore(pending("r1"), Original(FACT, {}))
    assert (out.state, out.why) == ("not_restored", "changed since it was withheld")
    assert not any(s.startswith("UPDATE") for s, _ in pg.statements)
    pg.db.execute("DELETE FROM items WHERE id = 'r1'")
    assert c.restore(pending("r1"), Original(FACT, {})).state == "not_restored"


def test_delete_then_restore_inserts_the_row_again_with_its_vector(pg: FakePg) -> None:
    pg.allow_vector = True
    pg.seed("r1", FACT, {"source": "chat"}, tenant="t9")
    pg.seed("r2", "Lives in Lisbon.")
    pg.db.execute(f"UPDATE items SET {VECTOR} = ? WHERE id = ?", ("[1,2]", "r1"))
    pg.db.commit()
    c = conn(pg, vector_column=VECTOR)
    scan = c.locate()
    first = next(i for i in scan.items if i.id == "r1")
    out = c.remove(pending("r1", "delete"))
    assert (out.state, out.readback) == ("applied", None)
    assert pg.db.execute("SELECT id FROM items ORDER BY id").fetchall() == [("r2",)]
    out = c.restore(pending("r1", "delete"), Original(first.text, first.metadata))
    assert (out.state, out.new_id, out.readback, out.why) == ("restored", None, FACT, None)
    row = pg.row("r1")
    assert row["text"] == FACT and row["meta"] == {"source": "chat"} and vec(pg, "r1") == "[1,2]"
    assert row["collection"] == "c1"
    assert c.restore(pending("r1", "delete"), Original(FACT, {})).state == "not_restored"  # the id exists again


def test_a_delete_without_vector_column_says_the_vector_does_not_come_back(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    c = conn(pg)
    scan = c.locate()
    c.remove(pending("r1", "delete"))
    out = c.restore(pending("r1", "delete"), Original(scan.items[0].text, scan.items[0].metadata))
    assert out.state == "restored" and "without its vector" in (out.why or "")
    assert vec(pg, "r1") is None


def test_delete_is_compare_and_set(pg: FakePg) -> None:
    pg.seed("r1", FACT)
    c = conn(pg)
    c.locate()
    pg.before_update = None
    pg.edit("r1", FACT + " Edited.")
    out = c.remove(pending("r1", "delete"))
    assert (out.state, out.why) == ("skipped", "changed") and pg.row("r1")["text"] == FACT + " Edited."


def test_reprobe_needs_the_callers_search_and_never_claims_to_be_complete(pg: FakePg) -> None:
    pg.seed("r1", PH)
    with pytest.raises(NotImplementedError):
        conn(pg).reprobe(["Globex"])
    route = conn(pg, search=lambda q: [("r1", PH), {"id": "r2", "text": "x"}]).reprobe(["Globex"])
    assert route == {
        "kind": "retrieval",
        "name": "store:pgvector:items:c1",
        "queries": ["Globex"],
        "items": [{"id": "r1", "text": PH}, {"id": "r2", "text": "x"}],
        "complete": False,
    }


def test_insert_and_check_refuse_withheld_content_but_a_restore_insert_is_not_guarded(pg: FakePg) -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 0, "id": "W-0042", "marker": 0, "range": [0, 12]}]})
        with Client(stub.endpoint) as client:
            c = conn(pg, client=client)
            with pytest.raises(WithsayStruck) as exc:
                c.insert({"id": "n1", "document": "repeats the memo", "cmetadata": "{}", "collection_id": "c1"})
            assert exc.value.withheld_id == "W-0042"
            with pytest.raises(WithsayStruck):
                c.check("repeats the memo")
            assert pg.db.execute("SELECT count(*) FROM items").fetchone() == (0,)
            out = c.restore(pending("n2", "delete"), Original("repeats the memo", {}))
            assert out.state == "restored" and pg.row("n2")["text"] == "repeats the memo"
