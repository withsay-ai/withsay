"""Reproductions of framework-review findings F01, F02 and F04 against a real daemon ($WITHSAY_BIN). Every scenario
runs on the suite's strict fake store and on LangGraph's `InMemoryStore` (when importable), three times each."""

from __future__ import annotations

from typing import Any

import pytest

from tests.langgraph_store.conftest import FakeStore, client, daemon  # noqa: F401  (fixtures)


@pytest.fixture(autouse=True, params=[1, 2, 3], ids=lambda n: f"run{n}")
def run(request: pytest.FixtureRequest) -> int:
    return int(request.param)


@pytest.fixture(params=["fake", "inmemory"])
def store(request: pytest.FixtureRequest) -> Any:
    if request.param == "fake":
        return FakeStore()
    return pytest.importorskip("langgraph.store.memory").InMemoryStore()
