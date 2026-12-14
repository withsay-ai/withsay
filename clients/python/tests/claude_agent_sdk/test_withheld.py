"""The `withheld` and `withhold_context` options of the Claude Agent SDK hooks (unlearn.md §10.4), against the stub."""

from __future__ import annotations

from typing import Any

import pytest
from claude_agent_sdk.types import HookContext

from tests.claude_agent_sdk.test_hooks import Hooks, hooks_for
from withsay import Client
from withsay.claude_agent_sdk import last_result, withsay_hooks
from withsay.testing import StubServer

SENTENCE = "This answer repeats content the operator withheld (W-0042). Rewrite it without that content."
NOTICE = {"id": "W-0042", "text": "Content the operator withheld as W-0042 (x) may be in this conversation."}


def answer(withheld: bool, instruction: str | None = None) -> dict[str, Any]:
    r: dict[str, Any] = {"verdicts": [], "contradicted": False, "instruction": instruction, "recorded": True,
                         "claims_source": "none", "trace_sha256": None}  # fmt: skip
    if withheld:
        r["withheld"] = [{"text": 0, "id": "W-0042", "marker": 0}]
    return r


def test_options_are_checked() -> None:
    with pytest.raises(ValueError):
        withsay_hooks(withheld="deny")
    with pytest.raises(ValueError, match="rewrite the context"):  # no hook can; the adapter says so
        withsay_hooks(withhold_context=True)
    withsay_hooks(withheld="report", withhold_context=False, client=Client("/nonexistent"))


@pytest.mark.parametrize(
    ("policy", "daemon_instruction", "reply"),
    [("block", None, {"decision": "block", "reason": SENTENCE}),
     ("block", SENTENCE, {"decision": "block", "reason": SENTENCE}),
     (None, None, {"decision": "block", "reason": SENTENCE}),
     (None, SENTENCE, {"decision": "block", "reason": SENTENCE}),
     ("report", None, {}), ("report", SENTENCE, {}), ("off", SENTENCE, {})],
)  # fmt: skip
async def test_stop_replies_as_the_option_says(
    stub: StubServer, policy: str | None, daemon_instruction: str | None, reply: dict[str, Any]
) -> None:
    stub.on("witness", answer(True, daemon_instruction))
    h = hooks_for(stub, withheld=policy)
    assert await h("Stop", last_assistant_message="It is the memo.", stop_hook_active=False) == reply
    last = last_result("s1")
    assert last is not None and last.withheld[0].id == "W-0042"


async def test_notices_ride_with_the_errata_and_off_drops_them(stub: StubServer) -> None:
    stub.add_erratum("Order A-17 was refunded", session="s1")
    stub.on("errata", lambda p: {**stub._errata(p), "notices": [NOTICE]})
    out = await hooks_for(stub)("UserPromptSubmit", prompt="hi")
    text = out["hookSpecificOutput"]["additionalContext"]
    assert "E-0001" in text and NOTICE["text"] in text
    out = await hooks_for(stub, withheld="off")("UserPromptSubmit", prompt="hi")
    text = out["hookSpecificOutput"]["additionalContext"]
    assert "E-0001" in text and NOTICE["text"] not in text


async def test_a_notice_alone_is_injected(stub: StubServer) -> None:
    stub.on("errata", {"errata": [], "text": "", "notices": [NOTICE]})
    h: Hooks = hooks_for(stub)
    assert (await h("UserPromptSubmit", prompt="hi"))["hookSpecificOutput"]["additionalContext"] == NOTICE["text"]
    assert await h("UserPromptSubmit", prompt="again") == {}  # unchanged text is not injected twice


# -- a write tool's text against the withholdings (frameworks.md §21.10)

MEMO = "Globex gets the 15% loyalty discount."
HIT = {"hits": [{"text": 0, "id": "W-0042", "marker": 0, "range": [0, 6]}]}
CUT = {"hits": [], "truncated": True}
WRITES = [
    ({"withheld": None}, HIT, True),
    ({"withheld": "block"}, HIT, True),
    ({"withheld": "report"}, HIT, False),
    ({"withheld": "off"}, HIT, False),
    ({}, {"hits": []}, False),
    ({"on_incomplete": "stop"}, CUT, True),
    ({"on_incomplete": "stop"}, None, True),  # a daemon without `unlearn_scan`
    ({"on_incomplete": "proceed"}, CUT, False),
    ({}, None, False),
]


def script(stub: StubServer, scan: dict[str, Any] | None) -> None:
    stub.refuse("unlearn_scan") if scan is None else stub.on("unlearn_scan", scan)


def scanned(stub: StubServer) -> list[list[str]]:
    return [p["texts"] for p in stub.ops("unlearn_scan") if p.get("site") == "write_back"]


@pytest.mark.parametrize(("options", "scan", "refused"), WRITES)
async def test_a_write_tool_and_a_withholding(
    stub: StubServer, options: dict[str, Any], scan: Any, refused: bool
) -> None:
    script(stub, scan)
    pre = withsay_hooks(client=Client(stub.endpoint), **options)["PreToolUse"][0].hooks[0]
    event: Any = {"hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": "Write",
                  "tool_input": {"content": MEMO}, "tool_use_id": "w1"}  # fmt: skip
    out: Any = await pre(event, "w1", HookContext(signal=None))
    assert scanned(stub) == ([] if options.get("withheld") == "off" else [[MEMO]])
    if not refused:
        assert out == {}
        return
    reason = out["hookSpecificOutput"]["permissionDecisionReason"]
    assert out["hookSpecificOutput"]["permissionDecision"] == "deny"
    assert "not written" in reason and "loyalty" not in reason
