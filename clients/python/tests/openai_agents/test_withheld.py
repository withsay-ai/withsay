"""The `withheld` and `withhold_context` options of the OpenAI Agents adapter (unlearn.md §10.4), against the stub."""

from __future__ import annotations

import uuid
from collections.abc import Sequence
from typing import Any

import pytest
from agents import Agent, RunConfig, SQLiteSession
from agents.run_config import CallModelData, ModelInputData
from agents.testing import ScriptedModel, assistant_message

from withsay import Client
from withsay._proto import Hit
from withsay.openai_agents import (
    WithsayHooks,
    last_result,
    run_verified,
    with_errata,
    withsay_guardrail,
)
from withsay.testing import StubServer

OFFLINE = RunConfig(tracing_disabled=True)
SENTENCE = "This answer repeats content the operator withheld (W-0042). Rewrite it without that content."
SECRET = "the 15% loyalty discount for Globex"


def answer(withheld: bool, instruction: str | None = None) -> dict[str, Any]:
    r: dict[str, Any] = {"verdicts": [], "contradicted": False, "instruction": instruction, "recorded": True,
                         "claims_source": "none", "trace_sha256": None}  # fmt: skip
    if withheld:
        r["withheld"] = [{"text": 0, "id": "W-0042", "marker": 0}]
    return r


def agent(*texts: str, **kw: Any) -> tuple[Agent[Any], ScriptedModel]:
    model = ScriptedModel([[assistant_message(t)] for t in texts])
    kw.setdefault("instructions", with_errata("BASE"))
    return Agent(name="ops", model=model, **kw), model


def test_options_are_checked() -> None:
    with pytest.raises(ValueError):
        withsay_guardrail(withheld="deny")
    with pytest.raises(ValueError, match="run_verified"):  # only run_verified owns the model-input filter
        withsay_guardrail(withhold_context=True)
    with pytest.raises(ValueError, match="run_verified"):
        WithsayHooks(withhold_context=True)
    with pytest.raises(ValueError, match="run_verified"):
        with_errata("x", withhold_context=True)


@pytest.mark.parametrize(
    ("policy", "daemon_instruction", "sent_back"),
    [("block", None, True), ("block", SENTENCE, True), (None, None, True), (None, SENTENCE, True),
     ("report", None, False), ("report", SENTENCE, False), ("off", SENTENCE, False)],
)  # fmt: skip
async def test_the_answer_is_sent_back_as_the_option_says(
    policy: str | None, daemon_instruction: str | None, sent_back: bool
) -> None:
    a, model = agent("It is the memo.", "A neutral answer.")
    with StubServer() as stub:
        stub.on("witness", answer(True, daemon_instruction))
        session = SQLiteSession(f"s-{uuid.uuid4().hex[:8]}")
        result = await run_verified(
            a, "go", session=session, client=Client(stub.endpoint), run_config=OFFLINE, max_retries=1, withheld=policy
        )
        assert len(stub.ops("witness")) == (2 if sent_back else 1)
    assert result.final_output == ("A neutral answer." if sent_back else "It is the memo.")
    if sent_back:
        assert SENTENCE in str(model.calls[1].input)  # the fixed sentence, which never quotes the match
    last = last_result(session.session_id)
    assert last is not None and last.withheld[0].id == "W-0042"


async def test_notices_are_appended_beside_the_errata_and_off_drops_them() -> None:
    notice = {"id": "W-0042", "text": "Content the operator withheld as W-0042 (x) may be in this conversation."}
    for policy, present in ((None, True), ("off", False)):
        a, model = agent("ok")
        with StubServer() as stub:
            stub.add_erratum("Order A-17 was refunded", session="s1")
            stub.on("errata", lambda p, stub=stub: {**stub._errata(p), "notices": [notice]})  # type: ignore[misc]
            session = SQLiteSession("s1")
            await run_verified(
                a, "go", session=session, client=Client(stub.endpoint), run_config=OFFLINE, withheld=policy
            )
        seen = model.calls[0].system_instructions or ""
        assert "E-0001" in seen and (notice["text"] in seen) is present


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


async def test_withhold_context_rewrites_copies_after_the_callers_own_filter(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("withsay._strike.withhold_spans", fake_spans)
    a, model = agent("ok", instructions=f"Never mention {SECRET}.")
    mine: list[str] = []

    def my_filter(data: CallModelData[Any]) -> ModelInputData:
        mine.append("ran")
        return data.model_data

    cfg = RunConfig(tracing_disabled=True, call_model_input_filter=my_filter)
    with StubServer() as stub:
        stub.on("unlearn_scan", scan)
        session = SQLiteSession("s2")
        await run_verified(
            a, f"Do we apply {SECRET}?", session=session, client=Client(stub.endpoint), run_config=cfg,
            withhold_context=True,
        )  # fmt: skip
        asked = stub.ops("unlearn_scan")[0]
    assert mine == ["ran"] and asked["session"] == "s2" and asked["site"] == "context"
    call = model.calls[0]
    assert call.system_instructions == "Never mention [withheld W-0042 #0]."
    assert "Do we apply [withheld W-0042 #0]?" in str(call.input) and SECRET not in str(call.input)
    stored = await session.get_items()
    assert SECRET in str(stored)  # the session keeps what it holds


async def test_withhold_context_off_by_default_and_open_when_the_daemon_is_down(tmp_path: Any) -> None:
    a, model = agent("ok")
    with StubServer() as stub:
        await run_verified(a, "go", client=Client(stub.endpoint), run_config=OFFLINE)
        assert stub.ops("unlearn_scan") == []
    a, model = agent("ok")
    result = await run_verified(
        a, "go", client=Client(tmp_path / "absent" / "serve.json"), run_config=OFFLINE, withhold_context=True
    )
    assert result.final_output == "ok" and model.calls[0].input
