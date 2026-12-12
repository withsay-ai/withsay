"""Shared fixtures. `server` runs a test against the stub, and also against a real daemon when $WITHSAY_BIN is set."""

from __future__ import annotations

import json
import os
import socket
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pytest

from withsay.testing import Daemon, StubServer


@pytest.fixture
def stub() -> Iterator[StubServer]:
    with StubServer() as s:
        yield s


@pytest.fixture(params=["stub", "daemon"])
def server(request: pytest.FixtureRequest) -> Iterator[Path]:
    """serve.json of a server speaking §5: the stub, or `withsay serve` built at $WITHSAY_BIN."""
    if request.param == "stub":
        with StubServer() as s:
            yield s.endpoint
    else:
        if not os.environ.get("WITHSAY_BIN"):
            pytest.skip("WITHSAY_BIN not set: real-daemon run of the shared protocol tests")
        with Daemon(os.environ["WITHSAY_BIN"]) as d:
            assert d.endpoint is not None
            yield d.endpoint


RawSend = Callable[..., list[dict[str, Any]]]


@pytest.fixture
def raw() -> RawSend:
    return _raw


def _raw(endpoint: Path, *lines: bytes) -> list[dict[str, Any]]:
    """Send raw lines on one connection and read one reply per line."""
    info = json.loads(endpoint.read_text())
    if info["transport"] == "unix":
        sock = socket.socket(socket.AF_UNIX)
        sock.connect(info["path"])
    else:
        host, _, port = info["addr"].rpartition(":")
        sock = socket.create_connection((host, int(port)))
    sock.settimeout(5)
    with sock, sock.makefile("rb") as f:
        out = []
        for line in lines:
            sock.sendall(line)
            out.append(json.loads(f.readline()))
        return out
