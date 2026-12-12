"""The client-side additions for withheld content: `Client.scan`, `WitnessResult.withheld`, `Errata.notices`."""

from __future__ import annotations

from typing import Any

import pytest

from withsay import AsyncClient, Client, Errata, WitnessResult
from withsay._proto import Hit, Notice
from withsay.testing import StubServer


def test_scan_sends_the_wire_params_and_parses_hits() -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 0, "id": "W-0042", "marker": 1, "range": [17, 48]}]})
        with Client(stub.endpoint) as c:
            hits = c.scan(["a text", "another"], session="s1", record=False)
        assert hits == (Hit(0, "W-0042", 1, (17, 48)),)
        assert stub.requests[-1]["op"] == "unlearn_scan"
        assert stub.requests[-1]["params"] == {"texts": ["a text", "another"], "session": "s1", "record": False}


def test_the_stub_finds_nothing_by_default() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        assert c.scan(["text"]) == ()
        assert stub.requests[-1]["params"] == {"texts": ["text"], "session": None, "record": True}


def test_scan_sends_a_site_only_when_given() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        c.scan(["a"], site="write_back")
        assert stub.requests[-1]["params"] == {"texts": ["a"], "session": None, "record": True, "site": "write_back"}
        c.scan(["a"])
        assert "site" not in stub.requests[-1]["params"]  # the daemon's default stands


async def test_async_scan_sends_the_site() -> None:
    with StubServer() as stub:
        c = AsyncClient(stub.endpoint)
        await c.scan(["a"], site="tool_result")
        assert stub.requests[-1]["params"]["site"] == "tool_result"
        await c.close()


async def test_async_scan() -> None:
    with StubServer() as stub:
        stub.on("unlearn_scan", {"hits": [{"text": 0, "id": "W-0001", "marker": 0, "range": [0, 12]}]})
        c = AsyncClient(stub.endpoint)
        assert await c.scan(["twelve chars"]) == (Hit(0, "W-0001", 0, (0, 12)),)
        await c.close()


def test_witness_result_carries_withheld_hits_without_ranges_and_round_trips() -> None:
    wire: dict[str, Any] = {
        "verdicts": [], "contradicted": False, "instruction": None, "recorded": True,
        "claims_source": "none", "trace_sha256": None,
        "withheld": [{"text": 0, "id": "W-0042", "marker": 0}],
    }  # fmt: skip
    r = WitnessResult.from_dict(wire)
    assert r.withheld == (Hit(0, "W-0042", 0, None),)
    assert r.to_dict() == wire
    old = {k: v for k, v in wire.items() if k != "withheld"}
    assert WitnessResult.from_dict(old).withheld == ()
    assert "withheld" not in WitnessResult.from_dict(old).to_dict()


def test_errata_carries_notices_and_stays_falsy_without_errata() -> None:
    e = Errata.from_dict({"errata": [], "text": "", "notices": [{"id": "W-0042", "text": "a fixed notice"}]})
    assert e.notices == (Notice("W-0042", "a fixed notice"),)
    assert not e
    assert Errata.from_dict({"errata": [], "text": ""}).notices == ()


@pytest.mark.parametrize("bad", [{"hits": [{"text": 0}]}, {}])
def test_a_malformed_scan_result_is_a_withsay_error(bad: dict[str, Any]) -> None:
    from withsay import WithsayError

    with StubServer() as stub:
        stub.on("unlearn_scan", bad)
        with Client(stub.endpoint) as c, pytest.raises(WithsayError):
            c.scan(["x"])
