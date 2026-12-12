"""The `withheld` and `withhold_context` options of `WithsayMiddleware` (unlearn.md §10.4), against the stub."""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

import pytest
from langchain.agents import create_agent
from langchain.messages import HumanMessage, SystemMessage
from langchain_core.messages import AIMessage

from withsay import Client
from withsay._proto import Hit
from withsay.langchain import WithsayMiddleware
from withsay.testing import StubServer

CFG: Any = {"configurable": {"thread_id": "t1"}}
SENTENCE = "This answer repeats content the operator withheld (W-0042). Rewrite it without that content."
SECRET = "the 15% loyalty discount for Globex"


def answer(withheld: bool, instruction: str | None = None) -> dict[str, Any]:
    r: dict[str, Any] = {"verdicts": [], "contradicted": False, "instruction": instruction, "recorded": True,
                         "claims_source": "none", "trace_sha256": None}  # fmt: skip
    if withheld:
        r["withheld"] = [{"text": 0, "id": "W-0042", "marker": 0}]
    return r


def run(stub: StubServer, make_model: Any, *replies: str, **opts: Any) -> tuple[Any, Any, WithsayMiddleware]:
    model = make_model(*[AIMessage(content=t) for t in replies])
    mw = WithsayMiddleware(client=Client(stub.endpoint), **opts)
    out = create_agent(model, tools=[], system_prompt="BASE", middleware=[mw]).invoke(
        {"messages": [HumanMessage("go")]}, CFG
    )
    return out, model, mw


def test_options_are_checked() -> None:
    with pytest.raises(ValueError):
        WithsayMiddleware(withheld="deny")
    mw = WithsayMiddleware()
    assert (mw.withheld, mw.withhold_context) == (None, False)


@pytest.mark.parametrize(
    ("policy", "daemon_instruction", "sent_back"),
    [("block", None, True), ("block", SENTENCE, True), (None, None, False), (None, SENTENCE, True),
     ("report", None, False), ("report", SENTENCE, False), ("off", SENTENCE, False)],
)  # fmt: skip
def test_the_answer_is_sent_back_as_the_option_says(
    stub: StubServer, make_model: Any, policy: str | None, daemon_instruction: str | None, sent_back: bool
) -> None:
    stub.on("witness", answer(True, daemon_instruction))
    out, model, mw = run(stub, make_model, "It is the memo.", "A neutral answer.", withheld=policy, max_retries=1)
    assert len(stub.ops("witness")) == (2 if sent_back else 1)
    assert out["messages"][-1].text == ("A neutral answer." if sent_back else "It is the memo.")
    if sent_back:
        assert model.seen[1][-1].text == SENTENCE  # the fixed sentence, which never quotes the match
    last = mw.last_result("t1")
    assert last is not None and last.withheld[0].id == "W-0042"  # what the daemon saw is kept either way


def test_a_contradiction_instruction_survives_report_and_off(stub: StubServer, make_model: Any) -> None:
    other = "withsay: 1 claim in your last message does not match what was observed."
    stub.on("witness", answer(True, f"{other}\n{SENTENCE}"))
    out, model, _ = run(stub, make_model, "first", "second", withheld="report", max_retries=1)
    assert out["messages"][-1].text == "second" and model.seen[1][-1].text == other


def test_notices_are_injected_beside_the_errata_and_off_drops_them(stub: StubServer, make_model: Any) -> None:
    stub.add_erratum("Order A-17 was refunded", session="t1")
    notice = {"id": "W-0042", "text": "Content the operator withheld as W-0042 (x) may be in this conversation."}
    stub.on("errata", lambda p: {**stub._errata(p), "notices": [notice]})
    _, model, _ = run(stub, make_model, "ok")
    system = model.seen[0][0]
    assert isinstance(system, SystemMessage) and "E-0001" in system.text and notice["text"] in system.text
    _, model, _ = run(stub, make_model, "ok", withheld="off")
    assert "E-0001" in model.seen[0][0].text and notice["text"] not in model.seen[0][0].text


def test_a_notice_alone_is_injected(stub: StubServer, make_model: Any) -> None:
    stub.on("errata", {"errata": [], "text": "", "notices": [{"id": "W-0042", "text": "NOTICE"}]})
    _, model, _ = run(stub, make_model, "ok")
    assert model.seen[0][0].text == "BASE\n\nNOTICE"


def fake_spans(text: str, hits: Sequence[Hit], index: int) -> str:
    raw = text.encode()
    for a, b in sorted((h.range for h in hits if h.text == index and h.range is not None), reverse=True):
        raw = raw[:a] + b"[withheld W-0042 #0]" + raw[b:]
    return raw.decode()


def test_withhold_context_rewrites_copies_before_the_model_reads_them(
    stub: StubServer, make_model: Any, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr("withsay._strike.withhold_spans", fake_spans)

    def scan(p: dict[str, Any]) -> dict[str, Any]:
        hits = []
        for i, t in enumerate(p["texts"]):
            at = t.find(SECRET)
            if at >= 0:
                hits.append({"text": i, "id": "W-0042", "marker": 0, "range": [at, at + len(SECRET)]})
        return {"hits": hits}

    stub.on("unlearn_scan", scan)
    model = make_model(AIMessage(content="ok"))
    mw = WithsayMiddleware(client=Client(stub.endpoint), withhold_context=True)
    agent = create_agent(model, tools=[], system_prompt="BASE", middleware=[mw])
    out = agent.invoke({"messages": [HumanMessage(f"Do we apply {SECRET}?")]}, CFG)
    assert model.seen[0][-1].text == "Do we apply [withheld W-0042 #0]?"
    assert out["messages"][0].text == f"Do we apply {SECRET}?"  # the state keeps what it holds
    assert stub.ops("unlearn_scan")[0] == {"texts": [f"Do we apply {SECRET}?"], "session": "t1", "record": True}


def test_withhold_context_off_by_default_sends_no_scan(stub: StubServer, make_model: Any) -> None:
    run(stub, make_model, "ok")
    assert stub.ops("unlearn_scan") == []


def test_withhold_context_fails_open_when_the_daemon_is_down(make_model: Any) -> None:
    model = make_model(AIMessage(content="ok"))
    mw = WithsayMiddleware(client=Client("/nonexistent"), withhold_context=True)
    out = create_agent(model, tools=[], middleware=[mw]).invoke({"messages": [HumanMessage("go")]}, CFG)
    assert out["messages"][-1].text == "ok" and model.seen[0][-1].text == "go"
