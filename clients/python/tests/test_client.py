"""Client core (test 27): discovery, framing, reconnect, error codes, unavailability, AsyncClient."""

from __future__ import annotations

import asyncio
import json
import logging
import shutil
import threading
import time
from pathlib import Path
from typing import Any

import pytest

import withsay.client
from withsay import AsyncClient, Client, Errata, WithsayError, WithsayUnavailable, WitnessResult
from withsay._proto import decode
from withsay.client import fail_open
from withsay.testing import StubServer

# Literal examples of frameworks.md §5.4 and §5.5.
WITNESS_RESULT = {
    "verdicts": [
        {"claim_id": "01JF3M8Q2T", "type": "action.write", "excerpt": "refunded order A-17", "verdict": "CONTRADICTED",
         "reason": "no write call in this run: 1 read calls, 0 writes", "rule": "read_only", "tier": 0,
         "probe": "trace.consistency", "receipt": "sha256:ab", "index": 12, "display": "r_0012",
         "erratum_id": "E-0003", "repeat": False}
    ],
    "contradicted": True,
    "instruction": "withsay: 1 claim in your last message does not match what was observed.\n- \"refunded order "
    "A-17\": no write call in this run: 1 read calls, 0 writes (receipt r_0012)\nMake it true or correct the "
    "statement before finishing.",
    "recorded": True,
    "claims_source": "report_completion",
    "trace_sha256": "cd",
}  # fmt: skip
ERRATUM = {"erratum_id": "E-0003", "claim_id": "01JF3M8Q2T", "excerpt": "refunded order A-17", "reason": "r",
           "date": "2026-12-10", "receipt": "sha256:ab", "display": "r_0012",
           "text": "Struck 2026-12-10: x"}  # fmt: skip


def test_result_types_round_trip(stub: StubServer) -> None:
    stub.on("witness", WITNESS_RESULT)
    stub.on("errata", {"errata": [ERRATUM], "text": "WITHSAY ERRATA (1 active in this repository)\n"})
    with Client(stub.endpoint) as c:
        r = c.witness(claims=[{"verb": "refunded", "object": "order", "id": "A-17"}], text="I refunded order A-17.")
        e = c.errata("thread-1")
    assert isinstance(r, WitnessResult) and r.to_dict() == WITNESS_RESULT
    assert r.verdicts[0].rule == "read_only" and r.verdicts[0].index == 12
    assert e and e.items[0].erratum_id == "E-0003" and e.render() == e.text


def test_request_shape(stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        c.witness(trace={"calls": []}, tools={"get_order": "read"}, harness="langchain", session="t-1", turn="r-9",
                  agent_id="support", tiers=(0, 1))  # fmt: skip
        c.errata(snapshot=True)
        c.reasserts("x", "t-1")
        with pytest.raises(WithsayError):
            c.strike("01JF3M8Q", receipt="sha256:ab", apply=True)
        with pytest.raises(WithsayError):
            c.unstrike("01JF3M8Q", "fixed")
    reqs = stub.requests
    assert all(r["v"] == 1 and isinstance(r["id"], str) and "token" not in r for r in reqs)
    assert reqs[0]["params"] == {
        "trace": {"calls": []}, "tools": {"get_order": "read"},
        "context": {"harness": "langchain", "session": "t-1", "turn": "r-9", "agent_id": "support", "tiers": [0, 1]},
    }  # fmt: skip
    assert reqs[1]["params"] == {"session": None, "snapshot": True}
    assert reqs[2]["params"] == {"text": "x", "session": "t-1"}
    assert reqs[3]["params"] == {"claim_id": "01JF3M8Q", "receipt": "sha256:ab", "apply": True}
    assert reqs[4]["params"] == {"claim_id": "01JF3M8Q", "reason": "fixed"}
    assert stub.ops("witness")[0]["context"]["harness"] == "langchain"


def test_sources_passed_through(stub: StubServer) -> None:
    """frameworks.md §16.2: `sources` goes to the daemon unchanged; omitted, it is not sent."""
    docs = [{"name": "q3.txt", "text": "Revenue grew 8%."}]
    with Client(stub.endpoint) as c:
        c.witness(text="Revenue grew 12%.", sources=docs)
        c.witness(text="x")
    assert stub.requests[0]["params"]["sources"] == docs
    assert "sources" not in stub.requests[1]["params"]


def test_trace_sources_sent_only_when_true(stub: StubServer) -> None:
    """frameworks.md §17.2: `trace_sources` is sent only when true."""
    with Client(stub.endpoint) as c:
        c.witness(text="Revenue grew 8%.", trace={"calls": []}, trace_sources=True)
        c.witness(text="Revenue grew 8%.", trace={"calls": []})
    assert stub.requests[0]["params"]["trace_sources"] is True
    assert "trace_sources" not in stub.requests[1]["params"]


def test_other_ops(stub: StubServer) -> None:
    stub.on("strike", {"erratum_id": "E-0003", "applied": False, "plans": [], "locations": [], "receipt": None})
    stub.on("trace", {"occurrences": [{"path": "MEMORY.md"}], "editable": 1})
    stub.add_erratum("pushed to origin/main")
    with Client(stub.endpoint) as c:
        assert c.strike("01JF3M8Q")["erratum_id"] == "E-0003"
        assert c.trace("01JF3M8Q") == [{"path": "MEMORY.md"}]
        hit = c.reasserts("I pushed to origin/main.")
        assert hit is not None and hit.erratum_id == "E-0001"
        assert c.reasserts("~~pushed to origin/main~~") is None


def test_one_connection_reused(stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        for _ in range(3):
            c.health()
    assert stub.connections == 1


def test_reconnects_once_after_daemon_closed_idle_connection(stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        c.health()
        stub.drop_connections()
        time.sleep(0.05)
        assert c.health()["protocol"] == 1
    assert stub.connections == 2


def test_discovery_order(stub: StubServer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("WITHSAY_SERVE", raising=False)
    run = tmp_path / "proj" / ".withsay" / "run"
    run.mkdir(parents=True)
    shutil.copy(stub.endpoint, run / "serve.json")
    (tmp_path / "proj" / "a" / "b").mkdir(parents=True)
    monkeypatch.chdir(tmp_path / "proj" / "a" / "b")
    assert Client().health()["protocol"] == 1  # walked up from the cwd
    monkeypatch.setenv("WITHSAY_SERVE", str(tmp_path / "missing.json"))
    with pytest.raises(WithsayUnavailable):  # $WITHSAY_SERVE outranks the walk
        Client().health()
    assert Client(stub.endpoint).health()["protocol"] == 1  # explicit argument outranks both


def test_discovered_serve_json_needs_local_endpoint_and_owner(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """Review finding 9: a serve.json planted in a checkout must not send traces to a remote host."""
    from withsay._proto import discover

    monkeypatch.delenv("WITHSAY_SERVE", raising=False)
    run = tmp_path / ".withsay" / "run"
    run.mkdir(parents=True)
    f = run / "serve.json"
    monkeypatch.chdir(tmp_path)

    def write(info: dict[str, Any], mode: int = 0o600) -> None:
        f.write_text(json.dumps(info))
        f.chmod(mode)

    def tcp(addr: str) -> dict[str, Any]:
        return {"v": 1, "transport": "tcp", "addr": addr, "token": "t"}

    for addr in ("127.0.0.1:7000", "[::1]:7000"):
        write(tcp(addr))
        assert discover().address == addr
    for addr in ("10.0.0.5:7000", "evil.example:7000", "0.0.0.0:7000"):
        write(tcp(addr))
        with pytest.raises(WithsayUnavailable):
            discover()
    write({"v": 1, "transport": "unix", "path": str(run / "s.sock")}, 0o666)
    with pytest.raises(WithsayUnavailable):  # world-writable
        discover()
    write(tcp("10.0.0.5:7000"))
    assert discover(f).address == "10.0.0.5:7000"  # an explicit endpoint is the caller's choice
    monkeypatch.setenv("WITHSAY_SERVE", str(f))
    assert discover().address == "10.0.0.5:7000"


def test_unavailable(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("WITHSAY_SERVE", raising=False)
    monkeypatch.chdir(tmp_path)
    c = Client()  # construction never raises
    with pytest.raises(WithsayUnavailable) as e:
        c.health()
    assert e.value.code == "unavailable"
    (tmp_path / "bad.json").write_text("{")
    with pytest.raises(WithsayUnavailable):
        Client(tmp_path / "bad.json").health()
    gone = StubServer()
    endpoint = tmp_path / "serve.json"
    shutil.copy(gone.endpoint, endpoint)
    gone.close()
    with pytest.raises(WithsayUnavailable, match="cannot connect"):
        Client(endpoint).health()


def test_timeout_drops_connection(stub: StubServer) -> None:
    def slow(_p: dict[str, Any]) -> dict[str, Any]:
        time.sleep(0.5)
        return {}

    stub.on("strike", slow)
    with Client(stub.endpoint, timeout=0.1) as c:
        with pytest.raises(WithsayUnavailable, match="no reply"):
            c.strike("x")
        assert c.health()["protocol"] == 1
    assert stub.connections == 2


@pytest.mark.parametrize("code", ["not_found", "invalid_state", "internal", "bad_request"])
def test_handler_errors(stub: StubServer, code: str) -> None:
    def fail(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError(code, "m")

    stub.on("strike", fail)
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        c.strike("x")
    assert (e.value.code, e.value.message) == (code, "m")


def test_handler_crash_is_internal(stub: StubServer) -> None:
    stub.on("health", lambda _p: 1 / 0)  # type: ignore[arg-type,return-value]
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        c.health()
    assert e.value.code == "internal"


def test_malformed_result_is_withsay_error(stub: StubServer) -> None:
    stub.on("witness", {"verdicts": "nope"})
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        c.witness(text="x")
    assert e.value.code == "internal" and not isinstance(e.value, WithsayUnavailable)


def test_too_large_is_refused_before_sending(stub: StubServer) -> None:
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        c.witness(text="x" * (8 * 1024 * 1024))
    assert e.value.code == "too_large" and stub.requests == []


def test_too_large_from_server_closes(stub: StubServer, raw: Any) -> None:
    reply = raw(stub.endpoint, b"x" * (8 * 1024 * 1024 + 10) + b"\n")
    assert reply[0]["error"]["code"] == "too_large"


def test_tcp_token() -> None:
    with StubServer(tcp=True) as s:
        with Client(s.endpoint) as c:
            assert c.health()["protocol"] == 1
        assert s.requests[0]["token"] == s.token
        info = json.loads(s.endpoint.read_text())
        info["token"] = "0" * 64
        s.endpoint.write_text(json.dumps(info))
        with Client(s.endpoint) as c:
            with pytest.raises(WithsayError) as e:
                c.health()
            assert e.value.code == "unauthorized"


def test_busy() -> None:
    with StubServer(max_connections=1) as s, Client(s.endpoint) as a, Client(s.endpoint) as b:
        a.health()
        with pytest.raises(WithsayError) as e:
            b.health()
        assert e.value.code == "busy"


def test_threads_share_one_client(stub: StubServer) -> None:
    c = Client(stub.endpoint)
    errors: list[BaseException] = []

    def work() -> None:
        try:
            for _ in range(20):
                assert c.health()["protocol"] == 1
        except BaseException as e:  # pragma: no cover
            errors.append(e)

    threads = [threading.Thread(target=work) for _ in range(8)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    c.close()
    assert errors == [] and stub.connections == 1


def test_async_client(stub: StubServer) -> None:
    stub.on("witness", WITNESS_RESULT)
    stub.add_erratum("refunded order A-17", session="t-1")
    c = AsyncClient(stub.endpoint)

    async def run() -> tuple[WitnessResult, Errata]:
        r, e, _ = await asyncio.gather(c.witness(text="x"), c.errata("t-1"), c.health())
        return r, e

    r, e = asyncio.run(run())
    assert r.to_dict() == WITNESS_RESULT and e.items[0].excerpt == "refunded order A-17"
    assert asyncio.run(c.health())["protocol"] == 1  # a second event loop reconnects
    stub.drop_connections()
    time.sleep(0.05)

    async def again() -> dict[str, Any]:
        h = await c.health()
        await c.close()
        return h

    assert asyncio.run(again())["protocol"] == 1
    assert stub.connections == 3


async def test_async_errors(stub: StubServer, tmp_path: Path) -> None:
    def slow(_p: dict[str, Any]) -> dict[str, Any]:
        time.sleep(0.5)
        return {}

    stub.on("strike", slow)
    async with AsyncClient(stub.endpoint, timeout=0.1) as c:
        with pytest.raises(WithsayUnavailable):
            await c.strike("x")
        with pytest.raises(WithsayError) as e:
            await c.trace("x")
        assert e.value.code == "not_found"
    with pytest.raises(WithsayUnavailable):
        await AsyncClient(tmp_path / "none.json").health()


def test_fail_open(caplog: pytest.LogCaptureFixture, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(withsay.client, "_warned", False)
    err = WithsayUnavailable("down")
    with pytest.raises(WithsayUnavailable):
        fail_open(err, strict=True)
    with caplog.at_level(logging.WARNING, logger="withsay"):
        fail_open(err)
        fail_open(WithsayError("internal", "x"))
    assert len(caplog.records) == 1 and "down" in caplog.records[0].getMessage()


def test_unencodable_request_is_a_withsay_error() -> None:
    """Review finding 11: an encode failure must reach adapters as WithsayError (fail-open), never a raw exception."""
    from withsay._proto import encode

    line = encode("r1", "witness", {"text": "done \ud83d"}, None)
    assert json.loads(line)["params"]["text"] == "done ?"
    with pytest.raises(WithsayError) as e:
        encode("r1", "witness", {"claims": [object()]}, None)
    assert e.value.code == "bad_request"


def test_profile_is_read_once_per_connection_and_defaults_to_standard() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        assert c.profile() == "standard" and len(stub.ops("health")) == 1  # no member: standard
        stub.profile = "strict"
        assert c.profile() == "standard" and len(stub.ops("health")) == 1  # kept for the connection
        stub.drop_connections()
        c.health()  # the old connection is found broken and a new one opened
        assert c.profile() == "strict"  # a new connection reads it again
        assert c.profile() == "strict" and len(stub.ops("health")) == 3
        stub.profile = "lenient"
        stub.drop_connections()
        c.health()
        assert c.profile() == "standard"  # only the exact value `strict` is strict


def test_an_unreachable_daemon_is_standard_and_asked_again() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("health", lambda _p: (_ for _ in ()).throw(WithsayError("internal", "no")))
        assert c.profile() == "standard"
        stub.profile = "strict"
        stub.handlers["health"] = stub._health  # the daemon recovers
        assert c.profile() == "strict"


def test_async_client_reads_the_profile_once() -> None:
    async def run() -> tuple[str, str, int]:
        with StubServer() as stub:
            stub.profile = "strict"
            c = AsyncClient(stub.endpoint)
            first, second = await c.profile(), await c.profile()
            await c.close()
            return first, second, len(stub.ops("health"))

    assert asyncio.run(run()) == ("strict", "strict", 1)


def test_the_members_of_section_21_are_sent_only_when_set(stub: StubServer) -> None:
    for op in ("receipt_get", "delivery_ack"):
        stub.on(op, lambda _p: {})
    stub.on("witness", WITNESS_RESULT)
    stub.on("unlearn_scan", {"hits": []})
    with Client(stub.endpoint) as c:
        c.witness(text="x")
        c.witness(text="x", evidence="receipt_required", operation="op", scope="tenant-a", timing=True)
        c.scan_detailed(["x"])
        c.scan_detailed(["x"], scope="tenant-a")
        c.receipt_get(["sha256:ab"])
        c.delivery_ack("op", "cd", "email", "delivered")
    w, s = stub.ops("witness"), stub.ops("unlearn_scan")
    assert w[0]["context"] == {"harness": "sdk", "tiers": [0]}
    assert w[1]["context"] == {"harness": "sdk", "tiers": [0], "evidence": "receipt_required", "operation": "op",
                               "scope": "tenant-a", "timing": True}  # fmt: skip
    assert "scope" not in s[0] and s[1]["scope"] == "tenant-a"
    assert stub.ops("receipt_get") == [{"receipts": ["sha256:ab"]}]
    assert stub.ops("delivery_ack") == [
        {"operation": "op", "response_sha256": "cd", "sink": "email", "outcome": "delivered"}
    ]


def test_the_async_client_has_the_section_21_ops(stub: StubServer) -> None:
    stub.on("receipt_get", {"receipts": {}, "missing": ["a"]})
    stub.on("delivery_ack", lambda _p: {"replayed": True})
    stub.on("witness", WITNESS_RESULT)
    stub.on("unlearn_scan", {"hits": []})

    async def run() -> tuple[dict[str, Any], dict[str, Any]]:
        async with AsyncClient(stub.endpoint) as c:
            await c.witness(text="x", evidence="receipt_required", operation="op")
            await c.scan_detailed(["x"], scope="t")
            return await c.receipt_get(["a"]), await c.delivery_ack("op", "cd", "s", "failed")

    got, ack = asyncio.run(run())
    assert got["missing"] == ["a"] and ack == {"replayed": True}
    assert stub.ops("witness")[0]["context"]["operation"] == "op" and stub.ops("unlearn_scan")[0]["scope"] == "t"


def test_new_result_members_round_trip_and_stay_absent_when_unset(stub: StubServer) -> None:
    verdict = {**WITNESS_RESULT["verdicts"][0], "replayed": True}  # type: ignore[index]
    new = {**WITNESS_RESULT, "verdicts": [verdict], "recorded": False, "record_error": "read_only",
           "timing": {"queue_ms": 0, "check_ms": 1, "record_ms": 2, "encode_ms": 0}}  # fmt: skip
    r = WitnessResult.from_dict(new)
    assert (r.record_error, r.verdicts[0].replayed, r.to_dict()) == ("read_only", True, new)
    old = WitnessResult.from_dict(WITNESS_RESULT)
    assert (old.record_error, old.timing, old.verdicts[0].replayed) == (None, None, False)
    assert old.to_dict() == WITNESS_RESULT


@pytest.mark.parametrize(
    ("data", "expected"),
    [({"retry_after_ms": 250}, 250), ({"retry_after_ms": "soon"}, None), ({}, None), (None, None), ("x", None)],
)
def test_retry_after_is_kept_on_the_raised_error(data: Any, expected: int | None) -> None:
    error = {"code": "busy", "message": "m"} | ({} if data is None else {"data": data})
    with pytest.raises(WithsayError) as e:
        decode(json.dumps({"v": 1, "id": "1", "ok": False, "error": error}).encode(), "1")
    assert (e.value.code, e.value.message, e.value.retry_after_ms) == ("busy", "m", expected)
    assert WithsayUnavailable("x").retry_after_ms is None
