"""The pgvector connector through `withsay.unlearn` against a real daemon (unlearn.md §16, T18 and T19). It fails, not
skips, without $WITHSAY_BIN, and stays red until the Python library and the daemon have the withholding ops."""

from __future__ import annotations

import pytest

from tests.pgvector.conftest import VECTOR, FakePg
from withsay import Client
from withsay.pgvector import PgvectorConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, restore

FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"


def test_plan_apply_restore_through_the_connector(pg: FakePg, client: Client, daemon: Daemon) -> None:
    pg.allow_vector = True
    pg.seed("r1", FACT, {"source": "chat"})
    pg.seed("r2", "The warehouse is closed on the first Monday of September.")
    pg.db.execute(f"UPDATE items SET {VECTOR} = ? WHERE id = ?", ("[0.5,1.5]", "r1"))
    pg.db.commit()
    c = PgvectorConnector(
        pg, table="items", id_column="id", text_column="document", metadata_column="cmetadata",
        where={"collection_id": "c1"}, session=None, client=client, vector_column=VECTOR,
    )  # fmt: skip
    p = plan(client, Subject(id="globex-pricing", text=FACT, markers=[MARKER]), [c])
    assert [o["locator"] for o in p.acted if o["channel"] == c.channel] == ["r1"]
    applied = apply(client, p, [c])
    assert applied.status == "applied"
    assert pg.row("r1")["text"].startswith("[withheld W-") and pg.row("r1")["vector"] is None
    assert pg.row("r2")["text"].startswith("The warehouse")
    with pytest.raises(WithsayStruck) as refused:
        c.check(FACT)
    assert refused.value.withheld_id == applied.id
    assert restore(client, applied.id, [c]).status == "restored"
    row = pg.row("r1")
    assert row["text"] == FACT and row["meta"] == {"source": "chat"} and row["vector"] in ("[0.5,1.5]", b"[0.5,1.5]")
    assert daemon.run("verify").returncode == 0
