"""`on_incomplete` of the Claude Agent SDK hooks: a Stop whose guard was cut or did not run in full (stub)."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from tests.claude_agent_sdk.test_hooks import hooks_for
from tests.profile_rows import IDS, PROFILE, health_asked, script
from withsay import WithsayIncomplete
from withsay.claude_agent_sdk import withsay_hooks
from withsay.testing import StubServer

ROWS = json.loads((Path(__file__).resolve().parents[4] / "spec/conformance/clients/witness.json").read_text("utf-8"))
HELD = "the check of this answer was cut or unavailable: guard scan was cut; it is held until the check completes"
STOP = {"last_assistant_message": "Order A-17 was refunded.", "stop_hook_active": False}


def test_the_option_is_checked() -> None:
    with pytest.raises(ValueError, match="on_incomplete"):
        withsay_hooks(on_incomplete="wait")


async def test_default_delivers_a_cut_check(stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    assert await hooks_for(stub)("Stop", **STOP) == {}
    assert await hooks_for(stub, on_incomplete="proceed")("Stop", **STOP) == {}


async def test_stop_blocks_a_cut_check_then_raises_after_the_retries(stub: StubServer) -> None:
    stub.witness_extra = {"guard_truncated": True}
    h = hooks_for(stub, on_incomplete="stop", max_retries=1)
    assert await h("Stop", **STOP) == {"decision": "block", "reason": HELD}
    with pytest.raises(WithsayIncomplete) as e:
        await h("Stop", **{**STOP, "stop_hook_active": True})
    assert e.value.code == "incomplete_check" and e.value.why == "guard scan was cut"
    assert len(stub.ops("witness")) == 2


async def test_stop_releases_when_the_check_completes_on_a_retry(stub: StubServer) -> None:
    stub.on("witness", [ROWS[2]["result"], ROWS[0]["result"]])
    h = hooks_for(stub, on_incomplete="stop")
    assert (await h("Stop", **STOP))["decision"] == "block"
    assert await h("Stop", **{**STOP, "stop_hook_active": True}) == {}


@pytest.mark.parametrize("row", ROWS, ids=[r["id"] for r in ROWS])
async def test_shared_witness_rows(stub: StubServer, row: dict[str, Any]) -> None:
    stub.on("witness", row["result"])
    h = hooks_for(stub, on_incomplete="stop", max_retries=0)
    if why := row["expect"]["unresolved"]:
        with pytest.raises(WithsayIncomplete) as e:
            await h("Stop", **STOP)
        assert e.value.why == "; ".join(why)
    else:
        assert await h("Stop", **STOP) == {}


@pytest.mark.parametrize("row", PROFILE, ids=IDS)
async def test_default_follows_the_daemon_profile(stub: StubServer, row: dict[str, Any]) -> None:
    h = hooks_for(stub, max_retries=0, **script(stub, row))
    if row["expect"]["write"] == "stopped":
        with pytest.raises(WithsayIncomplete):
            await h("Stop", **STOP)
    else:
        assert await h("Stop", **STOP) == {}
    assert health_asked(stub, row)
