"""A real daemon for the delivery reproductions: `withsay serve` built at $WITHSAY_BIN."""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Iterator
from datetime import datetime, timezone
from typing import Any

import pytest

from withsay.testing import Daemon, RecordingClient, StubServer

CAPABILITIES = ["tool_contracts", "min_evidence", "evidence_levels", "receipt_required", "status_contract",
                "delivery_ack"]  # fmt: skip


@pytest.fixture(scope="module")
def daemon() -> Iterator[Daemon]:
    with Daemon(tcp=True) as server:
        yield server


@pytest.fixture
def client(daemon: Daemon) -> Iterator[RecordingClient]:
    c = RecordingClient(daemon.endpoint, timeout=30)
    yield c
    c.close()


class Signing:
    """The daemon side of §21.2 and §21.3 in a stub: a verdict has a receipt only while `recording`, and `judge`
    says what the verdict is (VERIFIED at E3 unless a test replaces it)."""

    def __init__(self, stub: StubServer) -> None:
        self.recording, self.entries = True, dict[str, dict[str, Any]]()
        self.judge: Callable[[dict[str, Any]], dict[str, Any]] = lambda params: {}
        stub.capabilities = list(CAPABILITIES)
        stub.on("witness", self.witness)
        stub.on("receipt_get", self.receipt_get)
        stub.on("delivery_ack", lambda p: {"receipt": "sha256:ack", "index": 1})

    def witness(self, p: dict[str, Any]) -> dict[str, Any]:
        trace = hashlib.sha256(json.dumps(p["trace"], sort_keys=True).encode()).hexdigest()
        receipt = f"sha256:{trace[:8]}" if self.recording else None
        if receipt:
            now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            self.entries[receipt] = {"session": p["context"].get("session"), "trace_sha256": trace,
                                     "operation": p["context"].get("operation"), "recorded_at": now}  # fmt: skip
        verdict = {"claim_id": "c", "type": "action.write", "excerpt": "x", "verdict": "VERIFIED", "reason": "r",
                   "rule": "matched", "tier": 0, "probe": None, "receipt": receipt, "index": None, "display": None,
                   "erratum_id": None, "repeat": False, "evidence": "E3", "identity": "exact",
                   **self.judge(p)}  # fmt: skip
        return {"verdicts": [verdict], "contradicted": False, "instruction": None, "recorded": self.recording,
                "claims_source": "report_completion", "trace_sha256": trace}  # fmt: skip

    def receipt_get(self, p: dict[str, Any]) -> dict[str, Any]:
        found = {h: self.entries[h] for h in p["receipts"] if h in self.entries}
        return {"receipts": found, "missing": [h for h in p["receipts"] if h not in found]}


@pytest.fixture
def stub() -> Iterator[StubServer]:
    with StubServer() as s:
        yield s


@pytest.fixture
def signing(stub: StubServer) -> Signing:
    return Signing(stub)
