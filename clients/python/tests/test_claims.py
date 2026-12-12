from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

import pytest

from withsay import REPORT_COMPLETION_ACK, REPORT_COMPLETION_DESCRIPTION, REPORT_COMPLETION_SCHEMA
from withsay.claims import report_completion_ack
from withsay.testing import find_conformance

FRAMEWORKS = ["claude_agent_sdk", "langchain", "langchain_core", "langgraph", "deepagents", "agents", "google.adk"]


def test_schema_equals_spec_copy() -> None:
    spec = find_conformance(Path(__file__).parent)
    path = spec / "report_completion.schema.json" if spec else None
    if path is None or not path.is_file():
        pytest.skip("spec/conformance/report_completion.schema.json not written yet (agent T)")
    assert json.loads(path.read_text("utf-8")) == REPORT_COMPLETION_SCHEMA


def test_texts() -> None:
    assert REPORT_COMPLETION_DESCRIPTION.startswith("Call this once, immediately before your final answer.")
    assert REPORT_COMPLETION_DESCRIPTION.endswith("Each claim is checked against your own tool calls.")
    assert (
        REPORT_COMPLETION_ACK.format(n=2)
        == "recorded 2 claims; they are checked against the tool trace when you finish."
    )
    assert report_completion_ack({"claims": [{}, {}, {}]}).startswith("recorded 3 claims;")
    assert report_completion_ack("garbage").startswith("recorded 0 claims;")


def test_import_loads_no_framework() -> None:
    code = (
        "import sys, withsay, withsay.testing, withsay.client, withsay.trace, withsay.claims\n"
        f"bad = [m for m in {FRAMEWORKS!r} if m in sys.modules]\n"
        "assert not bad, bad\n"
    )
    subprocess.run([sys.executable, "-c", code], check=True)
