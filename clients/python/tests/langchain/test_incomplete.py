"""`on_incomplete` of `WithsayMiddleware`: an answer whose guard was cut or did not run in full, against the stub."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from tests.langchain.test_withheld import run
from withsay import WithsayIncomplete
from withsay.langchain import WithsayMiddleware
from withsay.testing import StubServer

ROWS = json.loads((Path(__file__).resolve().parents[4] / "spec/conformance/clients/witness.json").read_text("utf-8"))
HELD = "the check of this answer was cut or unavailable: guard scan was cut; it is held until the check completes"


def test_the_option_is_checked() -> None:
    with pytest.raises(ValueError, match="on_incomplete"):
        WithsayMiddleware(on_incomplete="wait")
    assert WithsayMiddleware().on_incomplete == "proceed"


def test_default_delivers_a_cut_check(stub: StubServer, make_model: Any) -> None:
    stub.witness_extra = {"guard_truncated": True}
    out, _, _ = run(stub, make_model, "Order A-17 was refunded.")
    assert out["messages"][-1].text == "Order A-17 was refunded." and len(stub.ops("witness")) == 1


def test_stop_sends_the_answer_back_then_raises_after_the_retries(stub: StubServer, make_model: Any) -> None:
    stub.witness_extra = {"guard_truncated": True}
    with pytest.raises(WithsayIncomplete) as e:
        run(stub, make_model, "first", "second", on_incomplete="stop", max_retries=1)
    assert e.value.code == "incomplete_check" and e.value.why == "guard scan was cut"
    assert len(stub.ops("witness")) == 2


def test_stop_releases_when_the_check_completes_on_the_retry(stub: StubServer, make_model: Any) -> None:
    stub.on("witness", [ROWS[2]["result"], ROWS[0]["result"]])
    out, model, mw = run(stub, make_model, "first", "second", on_incomplete="stop")
    assert out["messages"][-1].text == "second" and model.seen[1][-1].text == HELD
    last = mw.last_result("t1")
    assert last is not None and last.unresolved == ()


@pytest.mark.parametrize("row", ROWS, ids=[r["id"] for r in ROWS])
def test_shared_witness_rows(stub: StubServer, make_model: Any, row: dict[str, Any]) -> None:
    stub.on("witness", row["result"])
    if why := row["expect"]["unresolved"]:
        with pytest.raises(WithsayIncomplete) as e:
            run(stub, make_model, "ok", on_incomplete="stop", max_retries=0)
        assert e.value.why == "; ".join(why)
    else:
        out, _, _ = run(stub, make_model, "ok", on_incomplete="stop", max_retries=0)
        assert out["messages"][-1].text == "ok"
