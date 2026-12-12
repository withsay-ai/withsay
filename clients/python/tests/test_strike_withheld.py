"""The shared core's withheld-content parts: `refuse` calls `scan`, `WithsayStruck.withheld_id`, the helpers."""

from __future__ import annotations

from pathlib import Path

import pytest

import withsay._strike as core
from withsay import Client, WithsayError, WithsayUnavailable
from withsay._proto import Hit
from withsay.testing import StubServer, capture_warnings
from withsay.unlearn import Pending

HITS = {"hits": [{"text": 1, "id": "W-0042", "marker": 0, "range": [0, 12]}]}


def test_refuse_scans_all_texts_in_one_call_and_names_the_withholding() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", HITS)
        with pytest.raises(core.WithsayStruck) as hit:
            core.refuse(c, iter(["fine", "repeats the memo"]), "s1", strict=False)
        assert hit.value.withheld_id == "W-0042" and hit.value.code == "struck"
        assert "W-0042" in str(hit.value) and "memo" not in str(hit.value)  # never quotes the text
        assert stub.ops("unlearn_scan") == [
            {"texts": ["fine", "repeats the memo"], "session": "s1", "record": True, "site": "write_back"}
        ]  # a refused write is signed as a write_back, not as an answer


def test_an_erratum_is_reported_before_withheld_content_and_nothing_is_scanned_for_no_text() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.add_erratum("Order A-17 was refunded")
        stub.on("unlearn_scan", HITS)
        with pytest.raises(core.WithsayStruck) as hit:
            core.refuse(c, ["Done: Order A-17 was refunded"], None, strict=False)
        assert hit.value.withheld_id is None and hit.value.erratum.erratum_id == "E-0001"
        assert len(stub.ops("unlearn_scan")) == 0
        core.refuse(c, [], None, strict=False)
        assert len(stub.ops("unlearn_scan")) == 0


def test_a_daemon_without_withholdings_or_a_daemon_down_does_not_refuse() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", lambda _p: (_ for _ in ()).throw(WithsayError("unknown_op", "unknown op")))
        core.refuse(c, ["a"], None, strict=True)  # not an error even when strict: there is nothing to scan against
        stub.on("unlearn_scan", lambda _p: (_ for _ in ()).throw(WithsayError("internal", "boom")))
        with capture_warnings() as warnings:
            core.refuse(c, ["a"], None, strict=False)
        assert len(warnings) <= 1
        with pytest.raises(WithsayError):
            core.refuse(c, ["a"], None, strict=True)


def test_a_daemon_that_is_down_fails_open_or_raises(tmp_path: Path) -> None:
    down = Client(tmp_path / "absent" / "serve.json")
    core.refuse(down, ["a"], None, strict=False)
    with pytest.raises(WithsayUnavailable):
        core.refuse(down, ["a"], None, strict=True)


def test_struck_needs_exactly_one_reason() -> None:
    with pytest.raises(ValueError):
        core.WithsayStruck()
    with pytest.raises(AttributeError, match="W-0001"):
        _ = core.WithsayStruck(withheld_id="W-0001").erratum


def test_placeholder_and_tag_round_trip_and_reject_other_forms() -> None:
    assert core.tag_of("[withheld W-0042 #3]") == "W-0042#3"
    assert core.placeholder_of("W-0042#3") == "[withheld W-0042 #3]"
    for bad in (None, "", "[withheld W-42 #3]", "x [withheld W-0042 #3]", "[redacted]"):
        assert core.tag_of(bad) is None
    for other in (None, 3, "W-0042", "W-0042#", "W-42#1"):
        assert core.placeholder_of(other) is None


def test_unsupported_modes_and_placeholders_are_refused() -> None:
    ok = Pending(1, "store:x", "id", "placeholder", placeholder="[withheld W-0001 #1]", pre_hs="h")
    assert core.unsupported(("placeholder",), ok) is None
    out = core.unsupported(("placeholder",), Pending(1, "store:x", "id", "delete", pre_hs="h"))
    assert out is not None and (out.state, out.why) == ("skipped", "this store does not offer delete")
    out = core.unsupported(("placeholder",), Pending(1, "store:x", "id", "placeholder", placeholder="x", pre_hs="h"))
    assert out is not None and out.state == "failed"


@pytest.mark.parametrize(
    ("policy", "instruction", "expected"),
    [(None, None, core.withheld_sentence([Hit(0, "W-0042", 0)])),
     (None, "x", "x\n" + core.withheld_sentence([Hit(0, "W-0042", 0)])),
     ("block", None, core.withheld_sentence([Hit(0, "W-0042", 0)])),
     ("block", "x", "x\n" + core.withheld_sentence([Hit(0, "W-0042", 0)])),
     ("report", core.withheld_sentence([Hit(0, "W-0042", 0)]), None),
     ("off", "x\n" + core.withheld_sentence([Hit(0, "W-0042", 0)]), "x")],
)  # fmt: skip
def test_withheld_instruction(policy: str | None, instruction: str | None, expected: str | None) -> None:
    assert core.withheld_instruction(instruction, [Hit(0, "W-0042", 0)], policy) == expected


def test_no_hits_leave_the_instruction_alone_and_the_sentence_names_each_id_once() -> None:
    assert core.withheld_instruction("x", [], "block") == "x" and core.withheld_instruction(None, [], "block") is None
    hits = [Hit(0, "W-0002", 0), Hit(1, "W-0001", 0), Hit(1, "W-0002", 1)]
    assert core.withheld_sentence(hits) == (
        "This answer repeats content the operator withheld (W-0002, W-0001). Rewrite it without that content."
    )
