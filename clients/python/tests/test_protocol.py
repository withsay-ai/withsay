"""§5 behaviour shared by the stub and the real daemon: every test runs on both when $WITHSAY_BIN is set."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

from withsay import Client, WithsayError


def test_health(server: Path) -> None:
    with Client(server) as c:
        h = c.health()
    assert h["protocol"] == 1
    assert isinstance(h["version"], str) and isinstance(h["tiers"], list)


def test_empty_ledger(server: Path) -> None:
    with Client(server) as c:
        errata = c.errata("thread-1")
        assert not errata and errata.items == () and errata.render() == ""
        assert c.errata(None, snapshot=True).text == ""
        assert c.reasserts("I refunded order A-17.") is None


def test_witness_without_claims(server: Path) -> None:
    with Client(server) as c:
        r = c.witness(trace={"coverage": "full", "calls": []}, harness="claude-agent-sdk", session="s1")
    assert r.verdicts == () and r.claims_source == "none" and r.instruction is None and not r.contradicted


@pytest.mark.parametrize(
    ("op", "params", "code"),
    [
        ("witness", {}, "bad_request"),
        ("strike", {"claim_id": "ZZZZZZZZZZ"}, "not_found"),
        ("trace", {"claim_id": "ZZZZZZZZZZ"}, "not_found"),
        ("no_such_op", {}, "unknown_op"),
    ],
)
def test_error_keeps_connection(server: Path, op: str, params: dict[str, Any], code: str) -> None:
    with Client(server) as c:
        with pytest.raises(WithsayError) as e:
            c.request(op, params)
        assert e.value.code == code and type(e.value) is WithsayError
        assert c.health()["protocol"] == 1  # same connection still usable


def test_framing_errors(server: Path, raw: Any) -> None:
    replies = raw(
        server,
        b"not json\n",
        b'{"v":2,"id":"a","op":"health","params":{}}\n',
        b'{"v":1,"id":"b","params":{}}\n',
        b'{"v":1,"id":"c","op":"health","params":{},"extra":1}\n',
    )
    assert [r["ok"] for r in replies] == [False, False, False, True]
    assert replies[0]["id"] is None and replies[0]["error"]["code"] == "bad_request"
    assert replies[1]["id"] == "a" and replies[1]["error"]["code"] == "unsupported_version"
    assert replies[2]["error"]["code"] == "bad_request"
    assert replies[3]["id"] == "c" and replies[3]["result"]["protocol"] == 1
