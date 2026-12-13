"""The `withheld` and `withhold_context` options of `WithsayPlugin` (unlearn.md §10.4), against the stub."""

from __future__ import annotations

from collections.abc import Sequence
from types import SimpleNamespace
from typing import Any, cast

import pytest
from google.adk.agents.callback_context import CallbackContext
from google.adk.models.llm_request import LlmRequest
from google.genai import types

from withsay import Client
from withsay._proto import Hit
from withsay.adk import WithsayPlugin, last_result
from withsay.testing import RecordingClient, StubServer

SENTENCE = "This answer repeats content the operator withheld (W-0042). Rewrite it without that content."
NOTICE = {"id": "W-0042", "text": "Content the operator withheld as W-0042 (x) may be in this conversation."}
SECRET = "the 15% loyalty discount for Globex"


def answer(withheld: bool, instruction: str | None = None) -> dict[str, Any]:
    r: dict[str, Any] = {"verdicts": [], "contradicted": False, "instruction": instruction, "recorded": True,
                         "claims_source": "none", "trace_sha256": None}  # fmt: skip
    if withheld:
        r["withheld"] = [{"text": 0, "id": "W-0042", "marker": 0}]
    return r


def finals(*texts: str, calls: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    turns = [{"calls": calls}] if calls else []
    return {"id": "unit", "tools": {}, "turns": turns + [{"final": t} for t in texts], "expect": {}}


def test_options_are_checked() -> None:
    with pytest.raises(ValueError):
        WithsayPlugin(withheld="deny")
    plugin = WithsayPlugin(client=Client("/nonexistent"))
    assert (plugin.withheld, plugin.withhold_context) == (None, False)


@pytest.mark.parametrize(
    ("policy", "daemon_instruction", "sent_back"),
    [("block", None, True), ("block", SENTENCE, True), (None, None, True), (None, SENTENCE, True),
     ("report", None, False), ("report", SENTENCE, False), ("off", SENTENCE, False)],
)  # fmt: skip
async def test_the_answer_is_sent_back_as_the_option_says(
    runner: Any, stub: StubServer, policy: str | None, daemon_instruction: str | None, sent_back: bool
) -> None:
    stub.on("witness", answer(True, daemon_instruction))
    outcome = await runner(
        finals("It is the memo.", "A neutral answer."),
        RecordingClient(stub.endpoint),
        session="s1",
        withheld=policy,
        max_retries=1,
    )
    assert len(stub.ops("witness")) == (2 if sent_back else 1)
    assert outcome.final == ("A neutral answer." if sent_back else "It is the memo.")
    if sent_back:
        assert SENTENCE in outcome.model_sees[1] and "It is the memo." not in outcome.model_sees[1]
    last = last_result("s1")
    assert last is not None and last.withheld[0].id == "W-0042"


async def test_notices_ride_with_the_errata_and_off_drops_them(runner: Any, stub: StubServer) -> None:
    stub.add_erratum("Order A-17 was refunded", session="s1")
    stub.on("errata", lambda p: {**stub._errata(p), "notices": [NOTICE]})
    seen = await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1")
    assert "E-0001" in seen.model_sees[0] and NOTICE["text"] in seen.model_sees[0]
    seen = await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1", withheld="off")
    assert "E-0001" in seen.model_sees[0] and NOTICE["text"] not in seen.model_sees[0]


async def test_a_notice_alone_is_appended(runner: Any, stub: StubServer) -> None:
    stub.on("errata", {"errata": [], "text": "", "notices": [NOTICE]})
    seen = await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1")
    assert NOTICE["text"] in seen.model_sees[0]


def fake_spans(text: str, hits: Sequence[Hit], index: int) -> str:
    raw = text.encode()
    for a, b in sorted((h.range for h in hits if h.text == index and h.range is not None), reverse=True):
        raw = raw[:a] + b"[withheld W-0042 #0]" + raw[b:]
    return raw.decode()


def scan(p: dict[str, Any]) -> dict[str, Any]:
    hits = []
    for i, t in enumerate(p["texts"]):
        at = t.find(SECRET)
        if at >= 0:
            hits.append({"text": i, "id": "W-0042", "marker": 0, "range": [at, at + len(SECRET)]})
    return {"hits": hits}


async def test_withhold_context_rewrites_what_the_next_model_call_reads(
    runner: Any, stub: StubServer, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr("withsay._strike.withhold_spans", fake_spans)
    stub.on("unlearn_scan", scan)
    read = {"tool": "get_order", "args": {}, "returns": {"note": f"Apply {SECRET} to renewals."}}
    outcome = await runner(
        finals("ok", calls=[read]), RecordingClient(stub.endpoint), session="s1", withhold_context=True
    )
    assert outcome.final == "ok"
    assert "Apply [withheld W-0042 #0] to renewals." in outcome.model_sees[1] and SECRET not in outcome.model_sees[1]
    assert stub.ops("unlearn_scan")[-1]["session"] == "s1" and stub.ops("unlearn_scan")[-1]["site"] == "context"


async def test_withhold_context_edits_copies_of_the_contents(stub: StubServer, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("withsay._strike.withhold_spans", fake_spans)
    stub.on("unlearn_scan", scan)
    held = types.Content(role="user", parts=[types.Part(text=f"Do we apply {SECRET}?")])
    req = LlmRequest(contents=[held])
    plugin = WithsayPlugin(client=RecordingClient(stub.endpoint), withhold_context=True)
    ctx = cast(
        CallbackContext,
        SimpleNamespace(session=SimpleNamespace(id="s1", events=[]), agent_name="a", state={}),
    )
    await plugin.before_model_callback(callback_context=ctx, llm_request=req)
    assert req.contents[0].parts is not None and req.contents[0].parts[0].text == "Do we apply [withheld W-0042 #0]?"
    assert held.parts is not None and held.parts[0].text == f"Do we apply {SECRET}?"  # the stored event is untouched


async def test_withhold_context_is_off_by_default_and_opens_when_the_daemon_is_down(
    runner: Any, stub: StubServer, tmp_path: Any
) -> None:
    await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1")
    assert stub.ops("unlearn_scan") == []
    out = await runner(finals("ok"), RecordingClient(tmp_path / "absent" / "serve.json"), withhold_context=True)
    assert out.final == "ok" and out.raised is None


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
    plugin = WithsayPlugin(client=Client(stub.endpoint), **options)
    ctx: Any = SimpleNamespace(session=SimpleNamespace(id="s1", events=[]), function_call_id="w1", agent_name="a")
    tool: Any = SimpleNamespace(name="write_file")
    out = await plugin.before_tool_callback(tool=tool, tool_args={"content": MEMO}, tool_context=ctx)
    assert scanned(stub) == ([] if options.get("withheld") == "off" else [[MEMO]])
    if not refused:
        assert out is None
        return
    assert out is not None and "not written" in out["error"] and "loyalty" not in out["error"]
