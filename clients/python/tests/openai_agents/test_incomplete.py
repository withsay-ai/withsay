"""`on_incomplete` of the OpenAI Agents adapter: an answer whose guard was cut, against the stub."""

from __future__ import annotations

import json
import uuid
from pathlib import Path
from typing import Any

import pytest
from agents import OutputGuardrailTripwireTriggered, Runner, SQLiteSession

from tests.openai_agents.test_withheld import OFFLINE, agent
from tests.profile_rows import IDS, PROFILE, health_asked, script
from withsay import Client, WithsayIncomplete
from withsay.openai_agents import last_result, run_verified, withsay_guardrail
from withsay.testing import StubServer

ROWS = json.loads((Path(__file__).resolve().parents[4] / "spec/conformance/clients/witness.json").read_text("utf-8"))
HELD = "the check of this answer was cut or unavailable: guard scan was cut; it is held until the check completes"


async def verified(stub: StubServer, *texts: str, **kw: Any) -> Any:
    a, model = agent(*texts)
    session = SQLiteSession(f"s-{uuid.uuid4().hex[:8]}")
    result = await run_verified(a, "go", session=session, client=Client(stub.endpoint), run_config=OFFLINE, **kw)
    return result, model, session


async def test_the_option_is_checked() -> None:
    a, _ = agent("x")
    with pytest.raises(ValueError, match="on_incomplete"):
        await run_verified(a, "go", on_incomplete="wait", run_config=OFFLINE)
    with pytest.raises(ValueError, match="on_incomplete"):
        withsay_guardrail(on_incomplete="wait")


async def test_default_delivers_a_cut_check(stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    result, _, _ = await verified(stub, "Order A-17 was refunded.")
    assert result.final_output == "Order A-17 was refunded." and len(stub.ops("witness")) == 1


async def test_stop_sends_the_answer_back_then_raises_after_the_retries(stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    a, model = agent("first", "second")
    with pytest.raises(WithsayIncomplete) as e:
        await run_verified(a, "go", client=Client(stub.endpoint), run_config=OFFLINE, on_incomplete="stop",
                           max_retries=1)  # fmt: skip
    assert e.value.code == "incomplete_check" and e.value.why == "guard scan was cut"
    assert len(stub.ops("witness")) == 2 and HELD in str(model.calls[1].input)


async def test_stop_releases_when_the_check_completes_on_the_retry(stub: StubServer) -> None:
    stub.on("witness", [ROWS[2]["result"], ROWS[0]["result"]])
    result, model, session = await verified(stub, "first", "second", on_incomplete="stop")
    assert result.final_output == "second" and HELD in str(model.calls[1].input)
    last = last_result(session.session_id)
    assert last is not None and last.unresolved == ()


async def test_an_unbound_guardrail_trips_with_the_instruction(stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    a, _ = agent("x", output_guardrails=[withsay_guardrail(client=Client(stub.endpoint), on_incomplete="stop")])
    with pytest.raises(OutputGuardrailTripwireTriggered) as e:
        await Runner.run(a, "go", run_config=OFFLINE)
    assert e.value.guardrail_result.output.output_info.instruction == HELD


@pytest.mark.parametrize("row", ROWS, ids=[r["id"] for r in ROWS])
async def test_shared_witness_rows(stub: StubServer, row: dict[str, Any]) -> None:
    stub.on("witness", row["result"])
    if why := row["expect"]["unresolved"]:
        with pytest.raises(WithsayIncomplete) as e:
            await verified(stub, "ok", on_incomplete="stop", max_retries=0)
        assert e.value.why == "; ".join(why)
    else:
        result, _, _ = await verified(stub, "ok", on_incomplete="stop", max_retries=0)
        assert result.final_output == "ok"
    if not row["result"].get("instruction"):  # the default never holds an answer the daemon did not contradict
        result, _, _ = await verified(stub, "ok", max_retries=0)
        assert result.final_output == "ok"


@pytest.mark.parametrize("row", PROFILE, ids=IDS)
async def test_default_follows_the_daemon_profile(stub: StubServer, row: dict[str, Any]) -> None:
    kw = script(stub, row)
    if row["expect"]["write"] == "stopped":
        with pytest.raises(WithsayIncomplete):
            await verified(stub, "ok", max_retries=0, **kw)
    else:
        result, _, _ = await verified(stub, "ok", max_retries=0, **kw)
        assert result.final_output == "ok"
    assert health_asked(stub, row)
