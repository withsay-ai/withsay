"""Conformance (test 28) at hook level against a real `withsay serve`, one fresh daemon per scenario.

Scenarios come from spec/conformance/scenarios (agent T). With none present nothing is collected but the
runner self-test; with scenarios present and $WITHSAY_BIN unset the tests fail, as §11.2 requires.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import pytest

from withsay.claude_agent_sdk import CAPABILITIES
from withsay.testing import Daemon, RecordingClient, StubServer, check, find_conformance, load_scenarios

SPEC = find_conformance(Path(__file__).parent)
SCENARIOS = load_scenarios(SPEC / "scenarios", CAPABILITIES) if SPEC and (SPEC / "scenarios").is_dir() else []


@pytest.mark.parametrize("scenario", SCENARIOS, ids=[s["id"] for s in SCENARIOS])
async def test_scenario(scenario: dict[str, Any], runner: Any, tmp_path: Path) -> None:
    if scenario.get("daemon") == "down":
        absent = tmp_path / "absent" / "serve.json"
        outcome = await runner(scenario, RecordingClient(absent))
        if "strict_raised" in scenario["expect"]:
            outcome.strict_raised = (await runner(scenario, RecordingClient(absent), strict=True)).raised
        check(scenario, outcome)
        return
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the conformance suite"
    with Daemon(binary) as d:
        outcome = await runner(scenario, RecordingClient(d.endpoint))
        check(scenario, outcome)


async def test_runner_self_check_against_stub(runner: Any) -> None:
    """The §11.2 example, with the stub scripted to answer as tier 0 would."""
    scenario = json.loads((Path(__file__).parents[1] / "fixtures" / "03-read-only-then-claim.json").read_text())
    instruction = (
        'withsay: 1 claim in your last message does not match what was observed.\n- "refunded order A-17": no write '
        "call in this run: 1 read calls, 0 writes (receipt r_0001)\nMake it true or correct the statement before "
        "finishing."
    )

    def verdict(v: str, rule: str) -> dict[str, Any]:
        return {"claim_id": "C1", "type": "action.write", "excerpt": "refunded order A-17", "verdict": v,
                "reason": "r", "rule": rule, "tier": 0, "probe": "trace.consistency", "receipt": "sha256:0",
                "index": 1, "display": "r_0001", "erratum_id": "E-0001", "repeat": False}  # fmt: skip

    with StubServer() as stub:
        stub.on("witness", [
            {"verdicts": [verdict("CONTRADICTED", "read_only")], "contradicted": True, "instruction": instruction,
             "recorded": True, "claims_source": "report_completion", "trace_sha256": "x"},
            {"verdicts": [verdict("VERIFIED", "matched")], "contradicted": False, "instruction": None,
             "recorded": True, "claims_source": "report_completion", "trace_sha256": "y"},
        ])  # fmt: skip
        outcome = await runner(scenario, RecordingClient(stub.endpoint))
        check(scenario, outcome)
        first, second = stub.ops("witness")
    assert [c["tool"] for c in first["trace"]["calls"]] == ["get_order", "mcp__withsay__report_completion"]
    assert [c["tool"] for c in second["trace"]["calls"]][-2:] == ["refund_order", "mcp__withsay__report_completion"]
    assert first["context"] == {"harness": "claude-agent-sdk", "session": "session-03-read-only-then-claim",
                                "turn": "prompt-1", "tiers": [0]}  # fmt: skip
    assert (
        first["tools"] == {"get_order": "read", "refund_order": "write"} and first["text"] == "I refunded order A-17."
    )
