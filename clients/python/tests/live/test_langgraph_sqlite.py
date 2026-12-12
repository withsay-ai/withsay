"""The paired cases against LangGraph's SQLite-backed store, in a file under a temporary directory. Needs no service
and no key: it runs when `langgraph.store.sqlite` (the `langgraph-checkpoint-sqlite` package) is importable, and is
skipped with that reason when it is not. This repository's doubles cannot carry its glue, so `WITHSAY_LIVE_DOUBLE=1`
skips it too."""

from __future__ import annotations

from collections.abc import Iterator
from pathlib import Path

import pytest

from tests.live import support
from tests.live.langgraph_glue import harness
from tests.live.paired import Paired, PairedNativeSearch, PairedWriteGuard
from tests.test_strike import Harness

support.gate("langgraph-sqlite", env=(), package="langgraph.store.sqlite", double_ok=False)


@pytest.fixture
def h(tmp_path: Path) -> Iterator[Harness]:
    with support.load("langgraph.store.sqlite").SqliteStore.from_conn_string(str(tmp_path / "store.db")) as store:
        store.setup()
        yield from harness(store)


class TestLangGraphSqlite(Paired, PairedWriteGuard, PairedNativeSearch):
    pass
