"""The client-side additions for withheld content: `Client.scan`, `WitnessResult.withheld`, `Errata.notices`."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path
from typing import Any

import pytest

from withsay import AsyncClient, Client, Errata, ScanResult, WithsayError, WitnessResult
from withsay._proto import Hit, Notice, VersionHit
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


# -- §20.1 version-aware write check --------------------------------------------------------------------------------

_WIRE = json.loads((Path(__file__).resolve().parents[3] / "spec/conformance/unlearn/wire.json").read_text("utf-8"))
VERSIONED = [e for e in _WIRE["exchanges"] if e.get("name", "").startswith("scan versions:")]


def test_the_wire_fixture_has_the_versioned_exchanges() -> None:
    assert len(VERSIONED) == 6


@pytest.mark.parametrize("ex", VERSIONED, ids=[e["name"] for e in VERSIONED])
def test_scan_detailed_speaks_the_versioned_wire_exchange(ex: dict[str, Any]) -> None:
    error = ex["result"].get("error")

    def answer(_params: dict[str, Any]) -> dict[str, Any]:
        if error:
            raise WithsayError(error["code"], error["message"])
        return dict(ex["result"])

    req = ex["request"]
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", answer)

        def call() -> ScanResult:
            return c.scan_detailed(
                req["texts"],
                session=req["session"],
                record=req["record"],
                site=req["site"],
                versions=req["versions"],
            )

        if error:
            with pytest.raises(WithsayError) as e:
                call()
            assert e.value.code == error["code"]
        else:
            result = call()
            assert result.version_hits == tuple(VersionHit(**h) for h in ex["result"].get("version_hits", []))
            assert result.generation == ex["result"]["generation"]
        assert stub.ops("unlearn_scan") == [req]


def test_versions_is_left_out_of_the_request_when_empty_and_an_older_reply_has_no_generation() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", {"hits": []})  # a reply without `generation`
        result = c.scan_detailed(["a"], versions=[])
        assert (result.version_hits, result.generation) == ((), None)
        assert stub.ops("unlearn_scan") == [{"texts": ["a"], "session": None, "record": True}]


def test_capabilities_are_read_once_per_connection() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        assert "version_guard" in c.capabilities() and "version_guard" in c.capabilities()
        assert len(stub.ops("health")) == 1
        c.close()
        stub.capabilities.remove("version_guard")
        assert "version_guard" not in c.capabilities()
        assert len(stub.ops("health")) == 2


def test_an_unreachable_daemon_has_no_capabilities_and_is_asked_again(tmp_path: Path) -> None:
    with Client(tmp_path / "serve.json") as c:
        assert c.capabilities() == frozenset()
        assert c._capabilities is None


def test_the_async_client_has_the_same_two_additions() -> None:
    async def go(endpoint: Path) -> None:
        c = AsyncClient(endpoint)
        try:
            assert "version_guard" in await c.capabilities() and "version_guard" in await c.capabilities()
            await c.scan_detailed([], versions=["v1"])
        finally:
            await c.close()

    with StubServer() as stub:
        asyncio.run(go(stub.endpoint))
        assert len(stub.ops("health")) == 1
        assert stub.ops("unlearn_scan") == [{"texts": [], "session": None, "record": True, "versions": ["v1"]}]
