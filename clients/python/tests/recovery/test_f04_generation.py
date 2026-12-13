"""frameworks.md §21.1: a scan reply without its `generation` leaves nothing to recheck a write against. Under
`on_incomplete="stop"` the write is refused before it is made; under "proceed" it is made, with one warning."""

from __future__ import annotations

import logging
from collections.abc import AsyncIterator, Iterator
from typing import Any

import pytest

from tests.pgvector.conftest import FakePg
from tests.recovery.test_f04_scope import NAMES, NS, _build, pgs  # noqa: F401  (fixtures)
from withsay import AsyncClient, Client, WithsayIncomplete, _strike
from withsay.testing import StubServer

NO_GENERATION = "the daemon reports no hold generation; the write cannot be rechecked"


def test_a_daemon_reports_the_generation_before_any_hold(client: Client) -> None:
    assert client.scan_detailed(["an ordinary note"], site="write_back").generation is not None


@pytest.fixture
def old() -> Iterator[StubServer]:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": []})  # no `generation`
        yield stub


@pytest.fixture
async def clients(old: StubServer) -> AsyncIterator[tuple[Client, AsyncClient]]:
    async with AsyncClient(old.endpoint) as a:
        with Client(old.endpoint) as c:
            yield c, a


def _written(name: str, c: Any) -> bool:
    if name == "langgraph":
        return c.store.get(NS, "new") is not None
    if name == "mem0":
        return bool(c.memory.rows)
    return name == "graphiti" and bool(c.graphiti.calls)  # pgvector's `check` writes nothing


@pytest.mark.parametrize("name", NAMES)
async def test_under_stop_the_write_is_refused_before_it_is_made(
    name: str, clients: tuple[Client, AsyncClient], pgs: list[FakePg]  # noqa: F811
) -> None:
    c, write = _build(name, *clients, pgs, on_incomplete="stop")
    with pytest.raises(WithsayIncomplete, match=NO_GENERATION):
        await write("an ordinary note")
    assert not _written(name, c)


@pytest.mark.parametrize("name", NAMES)
async def test_under_proceed_the_write_is_made_and_warned_about_once(
    name: str,
    clients: tuple[Client, AsyncClient],
    pgs: list[FakePg],  # noqa: F811
    caplog: pytest.LogCaptureFixture,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(_strike, "_warned_no_generation", False)
    c, write = _build(name, *clients, pgs, on_incomplete="proceed")
    with caplog.at_level(logging.WARNING, logger="withsay"):
        await write("an ordinary note")
        await write("another ordinary note")
    assert sum(NO_GENERATION in r.getMessage() for r in caplog.records) == 1
    assert name == "pgvector" or _written(name, c)
