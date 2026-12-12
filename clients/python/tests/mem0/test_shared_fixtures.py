"""`spec/conformance/clients` (strike, restore, recheck, scan `write`) for the Mem0 connector, against the strict Mem0
fakes and an in-process `StubServer` (no daemon, no network)."""

from __future__ import annotations

from collections.abc import Iterator
from typing import TYPE_CHECKING, Any

import pytest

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
from withsay.mem0 import Mem0Connector
from withsay.testing import StubServer
from withsay.unlearn import Original

if TYPE_CHECKING:
    from tests.mem0.conftest import FakeMemory


@pytest.fixture
def h(mem: FakeMemory) -> Iterator[Harness]:
    with StubServer() as stub, Client(stub.endpoint) as client:

        def make(**kw: Any) -> Mem0Connector:
            return Mem0Connector(mem, filters={"user_id": "u1"}, session=None, client=client, **kw)

        def read(i: str) -> tuple[str, dict[str, Any]]:
            return mem.rows[i]["memory"], dict(mem.rows[i]["metadata"])

        def route_rows(rows: list[dict[str, Any]]) -> Any:
            return lambda _q: [{"id": r["id"], "memory": r["text"], "metadata": r["metadata"]} for r in rows]

        def writes() -> int:
            return len(mem.calls_to("update")) + len(mem.calls_to("add"))

        yield Harness(
            stub, make, lambda t, m: mem.seed(t, m), read, lambda i: i, Original, writes,
            lambda c, t: c.add(t, user_id="u1"), route_rows, drops_keys=False,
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
