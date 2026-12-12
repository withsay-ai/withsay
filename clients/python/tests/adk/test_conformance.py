"""Conformance (test 28) at loop level against a real `withsay serve`, one fresh daemon per scenario.

Every scenario runs through the default inline send-back; the send-back scenarios run again through the
deprecated `verified_loop` gate. With $WITHSAY_BIN unset the tests fail, as §11.2 requires.
"""

from __future__ import annotations

import os
import warnings
from pathlib import Path
from typing import Any

import pytest

from withsay.adk import CAPABILITIES
from withsay.testing import Daemon, RecordingClient, check, find_conformance, load_scenarios

SPEC = find_conformance(Path(__file__).parent)
SCENARIOS = load_scenarios(SPEC / "scenarios", CAPABILITIES) if SPEC and (SPEC / "scenarios").is_dir() else []
CASES = [(s, False) for s in SCENARIOS] + [(s, True) for s in SCENARIOS if "send_back" in s.get("requires", [])]


@pytest.mark.parametrize(("scenario", "loop"), CASES, ids=[s["id"] + ("-loop" if lp else "") for s, lp in CASES])
async def test_scenario(scenario: dict[str, Any], loop: bool, runner: Any, tmp_path: Path) -> None:
    warnings.simplefilter("ignore", DeprecationWarning)  # LoopAgent
    if scenario.get("daemon") == "down":
        absent = tmp_path / "absent" / "serve.json"
        outcome = await runner(scenario, RecordingClient(absent), loop=loop)
        if "strict_raised" in scenario["expect"]:
            outcome.strict_raised = (await runner(scenario, RecordingClient(absent), loop=loop, strict=True)).raised
        check(scenario, outcome)
        return
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the conformance suite"
    with Daemon(binary) as d:
        outcome = await runner(scenario, RecordingClient(d.endpoint), loop=loop)
        check(scenario, outcome)
