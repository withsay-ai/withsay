"""The paired cases of `test_shared_fixtures.py` against LangGraph's own `InMemoryStore`, not the strict fake.

Opt-in: skipped unless `langgraph` is importable (`pip install langgraph`; it is not a dependency of this package, so
this module has not run in the client environment). The stub daemon is in process; no network.
"""

from __future__ import annotations

from typing import Any

import pytest

pytest.importorskip("langgraph.store.memory")

from langgraph.store.memory import InMemoryStore  # type: ignore[import-not-found,unused-ignore]

from tests.langgraph_store.test_shared_fixtures import (  # noqa: F401  (fixture and the paired cases)
    h,
    test_a_daemon_that_sends_one_correction_says_so,
    test_item_without_a_digest,
    test_recheck_carries_the_version_tag,
    test_restore_keeps_what_was_edited,
    test_strict_write_with_a_truncated_scan,
    test_strike_writes_the_fixture,
    test_undo_takes_back_one_correction,
    test_withdraw_in_every_order,
    test_write_waits_on_an_incomplete_check,
)


class CountingStore:
    """An `InMemoryStore` that counts the connector's `put` calls and offers the fake's `seed` and `value`."""

    def __init__(self) -> None:
        self.inner = InMemoryStore()
        self.puts = 0

    def seed(self, namespace: tuple[str, ...], key: str, value: dict[str, Any]) -> None:
        self.inner.put(namespace, key, value)

    def value(self, namespace: tuple[str, ...], key: str) -> dict[str, Any]:
        item = self.inner.get(namespace, key)
        assert item is not None
        return dict(item.value)

    def calls_to(self, name: str) -> list[int]:
        assert name == "put"
        return list(range(self.puts))

    def put(self, *args: Any, **kwargs: Any) -> None:
        self.puts += 1
        self.inner.put(*args, **kwargs)

    def __getattr__(self, name: str) -> Any:
        return getattr(self.inner, name)


@pytest.fixture
def store() -> CountingStore:
    return CountingStore()
