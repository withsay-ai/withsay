"""F05 (framework review p.10, frameworks.md §21.2): three recording results through `decide`."""

from __future__ import annotations

import inspect
from typing import Any

import pytest

from withsay._proto import WitnessResult
from withsay.protected import FALLBACK, Decision, Intent, decide

CONTRACTS = {"cancel": {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["cancelled"]}}}
CLAIM = {"verb": "cancelled", "id": "#W1", "tool": "cancel"}


def decision(*, recorded: bool, receipt: str | None, require: bool) -> Decision:
    """An exact target, verified E3, a full trace and a matching report: only the recording differs."""
    call = {"result": "{}", "error": None, "pending": False}
    cancel = {**call, "tool": "cancel", "args": {"order_id": "#W1"}}
    report = {**call, "tool": "report_completion", "args": {"claims": [CLAIM]}}
    trace = {"coverage": "full", "calls": [cancel, report]}
    verdict = {"claim_id": "c", "type": "action.write", "excerpt": "x", "verdict": "VERIFIED", "reason": "r",
               "rule": None, "tier": 0, "probe": None, "receipt": receipt, "index": None if receipt is None else 1,
               "display": None, "erratum_id": None, "repeat": False, "evidence": "E3", "identity": "exact"}  # fmt: skip
    result = WitnessResult.from_dict({"verdicts": [verdict], "contradicted": False, "instruction": None,
                                      "recorded": recorded, "claims_source": "report_completion",
                                      "trace_sha256": None})  # fmt: skip
    # The requirement of §21.2 is opt-in. `decide` has no such option before the fix, so the call is then today's.
    options: dict[str, Any] = {}
    if require and "evidence" in inspect.signature(decide).parameters:
        options = {"evidence": "receipt_required", "receipts": {}}
    return decide([Intent("op-1", "cancel", "#W1")], CONTRACTS, trace, result,
                  render=lambda items: "cancelled #W1", **options)  # fmt: skip


def test_recorded_with_a_receipt_delivers() -> None:
    d = decision(recorded=True, receipt="sha256:ab", require=False)
    assert (d.status, d.reasons, d.items[0].receipt) == ("deliver", (), "sha256:ab")


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F05, framework review p.10")
def test_an_unrecorded_result_holds() -> None:
    d = decision(recorded=False, receipt=None, require=True)
    assert d.status == "hold", (d.status, d.reasons, d.text)
    assert d.text == FALLBACK
    assert "recording_failed" in d.reasons


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F05, framework review p.10")
def test_a_recorded_flag_without_a_receipt_holds() -> None:
    d = decision(recorded=True, receipt=None, require=True)
    assert d.status == "hold", (d.status, d.reasons, d.text)
    assert d.text == FALLBACK
    assert "missing_receipt" in d.reasons
