"""Version-aware writes through `PgvectorConnector.insert` (frameworks.md §20.1), against the strict `FakePg` and an
in-process `StubServer`."""

from __future__ import annotations

import json
from typing import Any

import pytest

from tests.pgvector.conftest import FakePg, Jsonb
from withsay import Client, WithsayIncomplete
from withsay.pgvector import PgvectorConnector, WithsayStruck
from withsay.testing import StubServer

MAPPING: dict[str, Any] = {"table": "items", "id_column": "id", "text_column": "document",
                           "metadata_column": "cmetadata", "where": {"collection_id": "c1"}}  # fmt: skip
TAG = {"source_version": "doc@v1"}


def answer(p: dict[str, Any]) -> dict[str, Any]:
    found = [{"version": i, "id": "W-0042"} for i, v in enumerate(p.get("versions", [])) if v == "doc@v1"]
    return {"hits": [], "generation": 1} | ({"version_hits": found} if found else {})


def row(meta: Any, text: str | None = "paraphrase") -> dict[str, Any]:
    values = {"id": "n1", "cmetadata": meta, "collection_id": "c1"}
    return values if text is None else values | {"document": text}


def count(pg: FakePg) -> int:
    return int(pg.db.execute("SELECT count(*) FROM items").fetchone()[0])


@pytest.mark.parametrize("meta", [json.dumps(TAG), TAG, Jsonb(TAG)], ids=["str", "dict", "wrapper"])
@pytest.mark.parametrize("text", ["paraphrase", "", None], ids=["text", "empty", "absent"])
def test_insert_refuses_a_withheld_version(pg: FakePg, meta: Any, text: str | None) -> None:
    with StubServer() as stub, Client(stub.endpoint) as client:
        stub.on("unlearn_scan", answer)
        with pytest.raises(WithsayStruck) as refused:
            PgvectorConnector(pg, session=None, client=client, **MAPPING).insert(row(meta, text))
    assert refused.value.withheld_id == "W-0042" and count(pg) == 0


def test_insert_admits_another_version_and_an_untagged_row(pg: FakePg) -> None:
    with StubServer() as stub, Client(stub.endpoint) as client:
        stub.on("unlearn_scan", answer)
        c = PgvectorConnector(pg, session=None, client=client, **MAPPING)
        c.insert(row(json.dumps({"source_version": "doc@v2"})))
        c.insert({**row("{}"), "id": "n2"})
    assert count(pg) == 2


def test_insert_holds_metadata_it_cannot_read_only_under_stop(pg: FakePg) -> None:
    class Opaque:
        pass

    with StubServer() as stub, Client(stub.endpoint) as client:
        c = PgvectorConnector(pg, session=None, client=client, on_incomplete="stop", **MAPPING)
        with pytest.raises(WithsayIncomplete, match="source_version"):
            c.insert(row(Opaque()))
        with pytest.raises(WithsayIncomplete, match="source_version"):
            c.insert(row(json.dumps({"source_version": 7})))
    assert count(pg) == 0
