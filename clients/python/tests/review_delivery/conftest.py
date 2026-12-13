"""A real daemon for the delivery reproductions: `withsay serve` built at $WITHSAY_BIN."""

from __future__ import annotations

from collections.abc import Iterator

import pytest

from withsay.testing import Daemon, RecordingClient


@pytest.fixture(scope="module")
def daemon() -> Iterator[Daemon]:
    with Daemon(tcp=True) as server:
        yield server


@pytest.fixture
def client(daemon: Daemon) -> Iterator[RecordingClient]:
    c = RecordingClient(daemon.endpoint, timeout=30)
    yield c
    c.close()
