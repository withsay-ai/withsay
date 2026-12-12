"""`spec/conformance/clients` (strike, restore, recheck, scan `write`) for the pgvector connector, against the strict
`FakePg` and an in-process `StubServer` (no daemon, no network). The metadata column is JSON text, so the fixtures'
metadata is stored as it is; a search row carries its metadata under `meta`."""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any

import pytest

from tests.pgvector.conftest import FakePg
from tests.test_strike import (
    PROFILE,
    RECHECK,
    RESTORE,
    SCAN,
    STRIKE,
    Harness,
    check_daemon_without_all_corrections,
    check_legacy,
    check_older_daemon_undo,
    check_profile_write,
    check_recheck,
    check_restore,
    check_scan_write,
    check_strict_truncated_scan,
    check_strike_writes_the_fixture,
    check_undo_one_correction,
    check_withdraw,
    ids_of,
)
from withsay import Client
from withsay.pgvector import PgvectorConnector
from withsay.testing import StubServer
from withsay.unlearn import Original


@pytest.fixture
def h(pg: FakePg) -> Iterator[Harness]:
    with StubServer() as stub, Client(stub.endpoint) as client:
        n = iter(range(1, 1000))

        def make(**kw: Any) -> PgvectorConnector:
            return PgvectorConnector(
                pg, table="items", id_column="id", text_column="document", metadata_column="cmetadata",
                where={"collection_id": "c1"}, session=None, client=client, **kw,
            )  # fmt: skip

        def seed(text: str, meta: dict[str, Any]) -> str:
            return str(pg.seed(f"r{next(n)}", text, meta))

        def read(rid: str) -> tuple[str, dict[str, Any]]:
            row = pg.row(rid)
            return row["text"], row["meta"]

        def route_rows(rows: list[dict[str, Any]]) -> Any:
            return lambda _q: [{"id": r["id"], "text": r["text"], "meta": r["metadata"]} for r in rows]

        def writes() -> int:
            return sum(1 for sql, _ in pg.statements if sql.startswith(("UPDATE", "INSERT")))

        def add(conn: PgvectorConnector, text: str) -> None:
            conn.insert({"id": f"r{next(n)}", "document": text, "cmetadata": "{}", "collection_id": "c1"})

        yield Harness(
            stub, make, seed, read, lambda i: i, Original, writes, add, route_rows, drops_keys=True,
        )  # fmt: skip


@pytest.mark.parametrize("case", STRIKE["render"], ids=ids_of(STRIKE["render"]))
def test_strike_writes_the_fixture(h: Harness, case: dict[str, Any]) -> None:
    check_strike_writes_the_fixture(h, case)


@pytest.mark.parametrize("case", STRIKE["withdraw"], ids=ids_of(STRIKE["withdraw"]))
def test_withdraw_in_every_order(h: Harness, case: dict[str, Any]) -> None:
    check_withdraw(h, case)


@pytest.mark.parametrize("case", STRIKE["legacy"], ids=ids_of(STRIKE["legacy"]))
def test_item_without_a_digest(h: Harness, case: dict[str, Any]) -> None:
    check_legacy(h, case)


def test_undo_takes_back_one_correction(h: Harness) -> None:
    check_undo_one_correction(h)


def test_a_daemon_that_sends_one_correction_says_so(h: Harness) -> None:
    check_daemon_without_all_corrections(h)


def test_a_daemon_that_sends_one_correction_restores_on_undo(h: Harness) -> None:
    check_older_daemon_undo(h)


@pytest.mark.parametrize("case", RESTORE, ids=ids_of(RESTORE))
def test_restore_keeps_what_was_edited(h: Harness, case: dict[str, Any]) -> None:
    check_restore(h, case)


@pytest.mark.parametrize("case", RECHECK, ids=ids_of(RECHECK))
def test_recheck_carries_the_version_tag(h: Harness, case: dict[str, Any]) -> None:
    check_recheck(h, case)


@pytest.mark.parametrize("mode", ["proceed", "stop"])
@pytest.mark.parametrize("case", SCAN, ids=ids_of(SCAN))
def test_write_waits_on_an_incomplete_check(h: Harness, case: dict[str, Any], mode: str) -> None:
    check_scan_write(h, case, mode)


def test_strict_write_with_a_truncated_scan(h: Harness) -> None:
    check_strict_truncated_scan(h)


@pytest.mark.parametrize("case", PROFILE, ids=ids_of(PROFILE))
def test_default_follows_the_daemon_profile(h: Harness, case: dict[str, Any]) -> None:
    check_profile_write(h, case)
