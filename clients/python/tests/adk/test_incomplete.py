"""`on_incomplete` of `WithsayPlugin`: an answer whose guard was cut or did not run in full, against the stub."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from tests.adk.test_withheld import finals
from tests.profile_rows import IDS, PROFILE, health_asked, script
from withsay import WithsayIncomplete
from withsay.adk import WithsayPlugin
from withsay.testing import RecordingClient, StubServer

ROWS = json.loads((Path(__file__).resolve().parents[4] / "spec/conformance/clients/witness.json").read_text("utf-8"))
HELD = "the check of this answer was cut or unavailable: guard scan was cut; it is held until the check completes"


def test_the_option_is_checked() -> None:
    with pytest.raises(ValueError, match="on_incomplete"):
        WithsayPlugin(on_incomplete="wait")
    assert WithsayPlugin().on_incomplete is None  # follows the daemon's profile


async def test_default_delivers_a_cut_check(runner: Any, stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    out = await runner(finals("Order A-17 was refunded."), RecordingClient(stub.endpoint), session="s1")
    assert out.final == "Order A-17 was refunded." and len(stub.ops("witness")) == 1


async def test_stop_sends_the_answer_back_then_raises_after_the_retries(runner: Any, stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    out = await runner(finals("first", "second"), RecordingClient(stub.endpoint), session="s1",
                       on_incomplete="stop", max_retries=1)  # fmt: skip
    assert isinstance(out.raised, WithsayIncomplete)  # the runner fixture unwraps ADK's RuntimeError
    assert out.raised.why == "guard scan was cut" and HELD in out.model_sees[1]
    assert out.final is None and len(stub.ops("witness")) == 2


async def test_stop_releases_when_the_check_completes_on_the_retry(runner: Any, stub: StubServer) -> None:
    stub.on("witness", [ROWS[2]["result"], ROWS[0]["result"]])
    out = await runner(finals("first", "second"), RecordingClient(stub.endpoint), session="s1", on_incomplete="stop")
    assert out.final == "second" and HELD in out.model_sees[1]


@pytest.mark.parametrize("row", ROWS, ids=[r["id"] for r in ROWS])
async def test_shared_witness_rows(runner: Any, stub: StubServer, row: dict[str, Any]) -> None:
    stub.on("witness", row["result"])
    out = await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1", on_incomplete="stop", max_retries=0)
    if why := row["expect"]["unresolved"]:
        assert isinstance(out.raised, WithsayIncomplete) and out.raised.why == "; ".join(why)
    else:
        assert out.raised is None and out.final == "ok"


@pytest.mark.parametrize("row", PROFILE, ids=IDS)
async def test_default_follows_the_daemon_profile(runner: Any, stub: StubServer, row: dict[str, Any]) -> None:
    kw = script(stub, row)
    out = await runner(finals("ok"), RecordingClient(stub.endpoint), session="s1", max_retries=0, **kw)
    if row["expect"]["write"] == "stopped":
        assert isinstance(out.raised, WithsayIncomplete)
    else:
        assert out.raised is None and out.final == "ok"
    assert health_asked(stub, row)
