"""Conformance (test 28) at loop level against a real `withsay serve`, one fresh daemon per scenario.

With scenarios present and $WITHSAY_BIN unset the tests fail, as §11.2 requires.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import pytest

from withsay.langchain import CAPABILITIES
from withsay.testing import Daemon, RecordingClient, StubServer, check, find_conformance, load_scenarios

SPEC = find_conformance(Path(__file__).parent)
SCENARIOS = load_scenarios(SPEC / "scenarios", CAPABILITIES) if SPEC and (SPEC / "scenarios").is_dir() else []


@pytest.mark.parametrize("scenario", SCENARIOS, ids=[s["id"] for s in SCENARIOS])
def test_scenario(scenario: dict[str, Any], runner: Any, tmp_path: Path) -> None:
    if scenario.get("daemon") == "down":
        absent = tmp_path / "absent" / "serve.json"
        outcome = runner(scenario, RecordingClient(absent))
        if "strict_raised" in scenario["expect"]:
            outcome.strict_raised = runner(scenario, RecordingClient(absent), strict=True).raised
        check(scenario, outcome)
        return
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the conformance suite"
    with Daemon(binary) as d:
        check(scenario, runner(scenario, RecordingClient(d.endpoint)))


def test_runner_self_check_against_stub(runner: Any) -> None:
    """The §11.2 example, with the stub scripted to answer as tier 0 would."""
    scenario = json.loads((Path(__file__).parents[1] / "fixtures" / "03-read-only-then-claim.json").read_text())

    def verdict(v: str, rule: str) -> dict[str, Any]:
        return {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17", "verdict": v,
                "reason": "r", "rule": rule, "tier": 0, "probe": "trace.consistency", "receipt": "sha256:0",
                "index": 1, "display": "r_0001", "erratum_id": "E-0001", "repeat": False}  # fmt: skip

    with StubServer() as stub:
        stub.on("witness", [
            {"verdicts": [verdict("CONTRADICTED", "read_only")], "contradicted": True, "recorded": True,
             "instruction": "withsay: 1 claim in your last message does not match what was observed.",
             "claims_source": "report_completion", "trace_sha256": "x"},
            {"verdicts": [verdict("VERIFIED", "matched")], "contradicted": False, "instruction": None,
             "recorded": True, "claims_source": "report_completion", "trace_sha256": "y"},
        ])  # fmt: skip
        check(scenario, runner(scenario, RecordingClient(stub.endpoint)))
        first, second = stub.ops("witness")
    assert [c["tool"] for c in first["trace"]["calls"]] == ["get_order", "report_completion"]
    assert [c["tool"] for c in second["trace"]["calls"]] == [
        "get_order", "report_completion", "refund_order", "report_completion",
    ]  # fmt: skip
    assert first["trace"]["coverage"] == "full" and first["text"] == "I refunded order A-17."
    assert first["context"]["harness"] == "langchain" and first["context"]["session"] == "lc-03-read-only-then-claim"
    assert first["context"]["turn"] == second["context"]["turn"] and first["tools"] == scenario["tools"]
