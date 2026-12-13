"""F05 through `run_protected` and `reconcile_evidence` (frameworks.md §21.2). The stub plays a daemon that can fail
to record; the last test does it with a real daemon whose ledger cannot be written."""

from __future__ import annotations

import dataclasses
import hashlib
import json
import os
import stat
import sys
from collections.abc import Iterator
from datetime import datetime, timezone
from typing import Any

import pytest
from agents import Agent, RunConfig, SQLiteSession, function_tool
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay import AsyncClient, Client, WithsayError
from withsay.openai_agents import report_completion, run_protected
from withsay.protected import FALLBACK, Decision, Intent, operation_of, reconcile_evidence
from withsay.testing import Daemon, StubServer

CONTRACTS: dict[str, Any] = {
    "cancel": {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["cancelled"]}}
}
INTENTS = [Intent("op-1", "cancel", "#W1")]
SHOWN = "Cancelled #W1."
CAPABILITIES = ["tool_contracts", "min_evidence", "evidence_levels", "receipt_required"]


def render(items: Any) -> str:
    return SHOWN


def agent(effects: list[str], *, first: str | None = None) -> Agent[Any]:
    """A model that cancels #W1 (after trying `first`), reports it and says so."""

    def cancel(order_id: str) -> str:
        effects.append(order_id)
        return json.dumps({"order_id": order_id, "status": "cancelled"})

    claim = {"verb": "cancelled", "object": "order", "id": "#W1", "tool": "cancel"}
    steps: list[Any] = [] if first is None else [[function_call("cancel", {"order_id": first}, call_id="c-0")]]
    steps.append([function_call("cancel", {"order_id": "#W1"}, call_id="c-1")])
    for k in range(3):
        steps.append([function_call("report_completion", {"claims": [claim]}, call_id=f"r-{k}")])
        steps.append([assistant_message("done")])
    return Agent(name="a", instructions="x", tools=[function_tool(cancel), report_completion],
                 model=ScriptedModel(steps))  # fmt: skip


class Recorder:
    """The daemon side of §21.2 in a stub: a verdict has a receipt only while `recording`."""

    def __init__(self, stub: StubServer) -> None:
        self.recording, self.entries = True, dict[str, dict[str, Any]]()
        stub.capabilities = list(CAPABILITIES)
        stub.on("witness", self.witness)
        stub.on("receipt_get", self.receipt_get)

    def witness(self, p: dict[str, Any]) -> dict[str, Any]:
        trace = hashlib.sha256(json.dumps(p["trace"], sort_keys=True).encode()).hexdigest()
        receipt = f"sha256:{trace[:8]}" if self.recording else None
        if receipt:
            now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            self.entries[receipt] = {"session": p["context"].get("session"), "trace_sha256": trace,
                                     "operation": p["context"].get("operation"), "recorded_at": now}  # fmt: skip
        verdict = {"claim_id": "c", "type": "action.write", "excerpt": "x", "verdict": "VERIFIED", "reason": "r",
                   "rule": "matched", "tier": 0, "probe": None, "receipt": receipt, "index": None, "display": None,
                   "erratum_id": None, "repeat": False, "evidence": "E3", "identity": "exact"}  # fmt: skip
        return {"verdicts": [verdict], "contradicted": False, "instruction": None, "recorded": self.recording,
                "claims_source": "report_completion", "trace_sha256": trace}  # fmt: skip

    def receipt_get(self, p: dict[str, Any]) -> dict[str, Any]:
        found = {h: self.entries[h] for h in p["receipts"] if h in self.entries}
        return {"receipts": found, "missing": [h for h in p["receipts"] if h not in found]}


@pytest.fixture
def stub() -> Iterator[StubServer]:
    with StubServer() as s:
        yield s


async def protected(client: Client | AsyncClient, effects: list[str], **kwargs: Any) -> Decision:
    model = agent(effects, first=kwargs.pop("first", None))
    return await run_protected(model, "Cancel #W1.", intents=INTENTS, contracts=CONTRACTS, render=render,
                               client=client, run_config=RunConfig(tracing_disabled=True), **kwargs)  # fmt: skip


async def again(client: Client | AsyncClient, d: Decision) -> Decision:
    return await reconcile_evidence(client, d, intents=INTENTS, contracts=CONTRACTS, render=render)


async def test_a_recorded_run_delivers_with_the_run_bound_to_its_receipt(stub: StubServer) -> None:
    Recorder(stub)
    effects: list[str] = []
    with Client(stub.endpoint) as c:
        d = await protected(c, effects, evidence="receipt_required")
    assert (d.status, d.reasons, d.text) == ("deliver", (), SHOWN)
    context = stub.ops("witness")[0]["context"]
    assert (context["evidence"], context["operation"]) == ("receipt_required", operation_of(INTENTS))
    assert (d.evidence, d.session, d.policy) == ("receipt_required", context["session"], "verified-action/2")
    assert d.started_at is not None and d.trace == stub.ops("witness")[0]["trace"]
    assert stub.ops("receipt_get") == [{"receipts": [d.items[0].receipt]}]


async def test_the_default_mode_asks_for_no_receipt(stub: StubServer) -> None:
    Recorder(stub)
    with Client(stub.endpoint) as c:
        d = await protected(c, [])
    assert (d.status, d.evidence, d.policy) == ("deliver", "observational", "verified-action/1")
    assert stub.ops("receipt_get") == []
    assert not {"evidence", "operation"} & set(stub.ops("witness")[0]["context"])


@pytest.mark.parametrize("kind", [Client, AsyncClient])
async def test_an_unrecorded_result_holds_and_is_reconciled_without_a_second_write(
    stub: StubServer, kind: type[Client] | type[AsyncClient]
) -> None:
    daemon = Recorder(stub)
    daemon.recording = False
    effects: list[str] = []
    client = kind(stub.endpoint)
    d = await protected(client, effects, evidence="receipt_required", session=SQLiteSession("caller"))
    assert (d.status, d.text, d.session) == ("hold", FALLBACK, "caller")
    assert d.reasons == ("missing_receipt", "recording_failed")
    daemon.recording = True
    second = await again(client, d)
    assert (second.status, second.reasons, second.text) == ("deliver", (), SHOWN)
    assert effects == ["#W1"]
    first, resent = stub.ops("witness")
    assert resent["trace"] == first["trace"]
    for key in ("session", "operation", "evidence", "min_evidence"):
        assert resent["context"][key] == first["context"][key], key


async def test_a_refused_target_stays_refused_after_reconciling(stub: StubServer) -> None:
    daemon = Recorder(stub)
    daemon.recording = False
    effects: list[str] = []
    with Client(stub.endpoint) as c:
        d = await protected(c, effects, evidence="receipt_required", first="#W2")
        assert "target_not_authorized" in d.reasons
        daemon.recording = True
        second = await again(c, d)
    assert effects == ["#W1"]
    assert (second.status, second.text) == ("hold", FALLBACK)
    assert "target_not_authorized" in second.reasons


async def test_receipts_that_cannot_be_fetched_hold(stub: StubServer) -> None:
    Recorder(stub)

    def busy(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError("busy", "later")

    stub.on("receipt_get", busy)
    with Client(stub.endpoint) as c:
        d = await protected(c, [], evidence="receipt_required")
    assert (d.status, d.reasons, d.text) == ("hold", ("missing_receipt",), FALLBACK)


async def test_a_daemon_that_cannot_record_on_request_holds_before_the_model_runs(stub: StubServer) -> None:
    Recorder(stub)
    stub.capabilities = CAPABILITIES[:-1]
    effects: list[str] = []
    with Client(stub.endpoint) as c:
        d = await protected(c, effects, evidence="receipt_required")
    assert (d.status, d.reasons, effects, stub.ops("witness")) == ("hold", ("capability_missing",), [], [])
    assert d.evidence == "receipt_required"


async def test_reconciling_an_observational_decision_is_an_error(stub: StubServer) -> None:
    Recorder(stub)
    with Client(stub.endpoint) as c:
        d = await protected(c, [])
        with pytest.raises(ValueError, match="receipt_required"):
            await again(c, d)
        kept = dataclasses.replace(d, evidence="receipt_required", trace=None)
        assert await again(c, kept) is kept  # nothing was witnessed, so there is nothing to send again


def set_writable(root: str, writable: bool) -> None:
    for top, _, files in os.walk(root):
        for name in [".", *files]:
            path = os.path.join(top, name)
            mode = os.stat(path).st_mode
            os.chmod(path, mode | stat.S_IWUSR if writable else mode & ~0o222)


@pytest.mark.skipif(sys.platform == "win32", reason="read-only directories are POSIX")
async def test_a_real_daemon_whose_ledger_cannot_be_written() -> None:
    with Daemon(tcp=True) as server, server.client(timeout=30) as c:
        if "receipt_required" not in c.capabilities():
            pytest.skip("the daemon at WITHSAY_BIN has no receipt_required")
        assert server.root is not None
        ledger = str(server.root / ".withsay" / "log")  # the signed log; the daemon cannot start without its index
        effects: list[str] = []
        set_writable(ledger, False)
        try:
            d = await protected(c, effects, evidence="receipt_required")
        finally:
            set_writable(ledger, True)
        assert (d.status, effects) == ("hold", ["#W1"]), (d.status, d.reasons)
        assert "recording_failed" in d.reasons
        second = await again(c, d)
        assert (second.status, second.reasons, effects) == ("deliver", (), ["#W1"])
        third = await again(c, d)
        assert third.items[0].receipt == second.items[0].receipt  # one receipt for the claim
