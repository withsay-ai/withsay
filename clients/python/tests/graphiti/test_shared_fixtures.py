"""`spec/conformance/clients` (strike, restore, recheck, scan `write`) for the Graphiti connector, against the strict
Graphiti fakes and an in-process `StubServer` (no daemon, no network). The connector is async; the shared checks are
sync, so each call runs in its own event loop (`AsyncClient` is safe to reuse across loops). Graphiti keeps primitive
attribute values only: the fixtures' `withsay_corrections` list is seeded and read as the JSON string stored."""

from __future__ import annotations

import asyncio
import inspect
import json
from collections.abc import Iterator
from types import SimpleNamespace
from typing import TYPE_CHECKING, Any

import pytest

from tests.graphiti.conftest import FIELDS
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
from withsay import AsyncClient
from withsay.graphiti import GraphitiConnector
from withsay.testing import StubServer
from withsay.unlearn import Original

if TYPE_CHECKING:
    from tests.graphiti.conftest import FakeGraphiti


class Sync:
    """The connector with every coroutine method run to completion, as the shared checks call them."""

    def __init__(self, conn: GraphitiConnector) -> None:
        self._conn = conn

    def __getattr__(self, name: str) -> Any:
        attr = getattr(self._conn, name)
        return (lambda *a, **k: asyncio.run(attr(*a, **k))) if inspect.iscoroutinefunction(attr) else attr


def _stored(meta: dict[str, Any]) -> dict[str, Any]:
    return {k: json.dumps(v) if isinstance(v, list) else v for k, v in meta.items()}


@pytest.fixture
def h(graphiti: FakeGraphiti) -> Iterator[Harness]:
    with StubServer() as stub:
        client = AsyncClient(stub.endpoint)

        def make(**kw: Any) -> Sync:
            return Sync(GraphitiConnector(graphiti, group_ids=["g1"], session=None, client=client, **kw))

        def seed(text: str, meta: dict[str, Any]) -> str:
            return graphiti.seed(text, **_stored(meta)).uuid

        def read(uuid: str) -> tuple[str, dict[str, Any]]:
            props = graphiti.driver.props[uuid]
            attrs = {k: v for k, v in props.items() if k not in FIELDS}
            if isinstance(attrs.get("withsay_corrections"), str):
                attrs["withsay_corrections"] = json.loads(attrs["withsay_corrections"])
            return props["fact"], attrs

        def route_rows(rows: list[dict[str, Any]]) -> Any:
            return lambda _q: [SimpleNamespace(uuid=r["id"], fact=r["text"], attributes=r["metadata"]) for r in rows]

        def add(conn: Sync, text: str) -> Any:
            return conn.add_triplet(SimpleNamespace(), SimpleNamespace(fact=text), SimpleNamespace())

        yield Harness(
            stub, make, seed, read, lambda i: i, Original,
            lambda: len(graphiti.driver.saves) + len(graphiti.calls), add, route_rows, drops_keys=True,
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
