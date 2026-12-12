"""The paired cases against LangGraph's own `InMemoryStore`. Needs no service and no key: it runs when `langgraph` is
importable, and is skipped with that reason when it is not. With `WITHSAY_LIVE_DOUBLE=1` it runs on the strict fake of
`BaseStore` instead and the run is a double, not a LangGraph run."""

from __future__ import annotations

from collections.abc import Iterator

import pytest

from tests.live import support
from tests.live.langgraph_glue import harness
from tests.live.paired import Paired, PairedNativeSearch, PairedWriteGuard
from tests.test_strike import Harness

support.gate("langgraph-inmemory", env=(), package="langgraph.store.memory", double_ok=True)


@pytest.fixture
def h() -> Iterator[Harness]:
    if support.is_double():
        from tests.langgraph_store.conftest import FakeStore

        yield from harness(FakeStore())
    else:
        yield from harness(support.load("langgraph.store.memory").InMemoryStore())


class TestLangGraphInMemory(Paired, PairedWriteGuard, PairedNativeSearch):
    pass
