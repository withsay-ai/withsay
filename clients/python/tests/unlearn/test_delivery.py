"""`delivery_report` and a declared `approval` on an apply, against the stub (spec/conformance/unlearn/wire.json)."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from withsay import AsyncClient, Client, WithsayError
from withsay import unlearn as U
from withsay.testing import StubServer

Ex = Callable[[int], dict[str, Any]]

SIGHTING = "sha256:" + "ab" * 32
HOST = "declared by the host; not observed by Withsay.ai"
DELIVERY, DELIVERY_AGAIN, DELIVERY_OTHER, APPLY_APPROVED = 15, 16, 17, 18
LATER = {"approver": "ops-lead", "policy_version": "policy-3", "expires_at": "2999-01-01T00:00:00Z"}
DECLARED = {**LATER, "recorded_as": "declared by the caller; not authenticated"}
PAST = {**LATER, "expires_at": "2001-01-01T00:00:00Z"}


def _filled(ex: Ex, i: int) -> dict[str, Any]:
    e = ex(i)
    for part in ("request", "result"):
        for k, v in list(e[part].items()):
            if v == "<computed>":
                e[part][k] = SIGHTING if k == "sighting" else ("sha256:" + "0" * 63 + "1" if k == "receipt" else 41)
    return e


def test_delivery_report_sends_the_request_and_reads_the_result(stub: StubServer, exchange: Ex) -> None:
    e = _filled(exchange, DELIVERY)
    stub.on("delivery_report", e["result"])
    with Client(stub.endpoint) as c:
        r = U.delivery_report(
            c, "W-0042", SIGHTING, "acted_on",
            reporter={"harness": "claude-code", "agent": None}, note=e["request"]["note"],
        )  # fmt: skip
    assert stub.ops("delivery_report") == [e["request"]]
    assert (r.outcome, r.reply, r.replayed, r.index) == ("acted_on", "block", False, 41)
    assert r.recorded_as == HOST and r.raw["receipt"] == r.receipt


def test_reporter_and_note_are_not_sent_unless_given(stub: StubServer, exchange: Ex) -> None:
    stub.on("delivery_report", _filled(exchange, DELIVERY)["result"])
    with Client(stub.endpoint) as c:
        U.delivery_report(c, "W-0042", SIGHTING, "not_known")
    assert stub.ops("delivery_report") == [{"withholding": "W-0042", "sighting": SIGHTING, "outcome": "not_known"}]


def test_the_same_report_again_is_replayed_and_another_outcome_is_signed(stub: StubServer) -> None:
    with Client(stub.endpoint) as c:
        first = U.delivery_report(c, "W-0042", SIGHTING, "acted_on")
        again = U.delivery_report(c, "W-0042", SIGHTING, "acted_on")
        other = U.delivery_report(c, "W-0042", SIGHTING, "not_acted_on")
    assert (first.replayed, again.replayed, other.replayed) == (False, True, False)
    assert again.receipt == first.receipt and other.receipt != first.receipt


@pytest.mark.parametrize(
    ("args", "kw"),
    [
        (("W-0042", SIGHTING, "delivered"), {}),
        (("W-0042", "sha256:xyz", "acted_on"), {}),
        (("W-0042", SIGHTING, "acted_on"), {"note": "x" * 201}),
        (("withholding-1", SIGHTING, "acted_on"), {}),
    ],
)
def test_the_stub_refuses_a_malformed_report_as_the_daemon_does(stub: StubServer, args: Any, kw: Any) -> None:
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.delivery_report(c, *args, **kw)
    assert e.value.code == "bad_request"


def test_a_daemon_error_reaches_the_caller(stub: StubServer) -> None:
    def refuse(_p: dict[str, Any]) -> dict[str, Any]:
        raise WithsayError("not_found", f"no receipt {SIGHTING} in this ledger")

    stub.on("delivery_report", refuse)
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.delivery_report(c, "W-0042", SIGHTING, "acted_on")
    assert e.value.code == "not_found"


def test_a_daemon_without_the_op_says_unknown_op(stub: StubServer) -> None:
    stub.refuse("delivery_report")
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.delivery_report(c, "W-0042", SIGHTING, "acted_on")
    assert e.value.code == "unknown_op"


async def test_the_async_twin_sends_the_same_request(stub: StubServer, exchange: Ex) -> None:
    stub.on("delivery_report", _filled(exchange, DELIVERY_OTHER)["result"])
    async with AsyncClient(stub.endpoint) as c:
        r = await U.adelivery_report(c, "W-0042", SIGHTING, "not_known", reporter={"harness": "claude-code"})
    assert stub.ops("delivery_report")[0]["reporter"] == {"harness": "claude-code"}
    assert (r.outcome, r.replayed) == ("not_known", False)


# --- a declared approval on an apply ---


def _bound(stub: StubServer, exchange: Ex) -> U.Plan:
    stub.enable_plan_binding()
    stub.on("unlearn_plan", {**exchange(12)["result"], "plan_sha256": stub.plan_sha256})
    with Client(stub.endpoint) as c:
        return U.plan(c, U.Subject(id="s", markers=["the retainer rate is 4.75 per cent"]), [])


def test_an_approval_is_sent_as_given_and_comes_back_as_declared(stub: StubServer, exchange: Ex) -> None:
    pl = _bound(stub, exchange)
    with Client(stub.endpoint) as c:
        ap = U.apply(c, pl, [], approval=LATER)
    assert stub.ops("unlearn_apply")[0]["approval"] == LATER
    assert ap.approval_declared == DECLARED


def test_no_approval_is_sent_when_none_is_given(stub: StubServer, exchange: Ex) -> None:
    pl = _bound(stub, exchange)
    with Client(stub.endpoint) as c:
        ap = U.apply(c, pl, [])
    assert "approval" not in stub.ops("unlearn_apply")[0] and ap.approval_declared is None


def test_an_expired_approval_applies_nothing(stub: StubServer, exchange: Ex) -> None:
    pl = _bound(stub, exchange)
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        U.apply(c, pl, [], approval=PAST)
    assert e.value.code == "invalid_state" and "declared by the caller" in e.value.message
    assert "nothing was applied" in e.value.message


async def test_the_async_apply_passes_an_approval_through(stub: StubServer, exchange: Ex) -> None:
    pl = _bound(stub, exchange)
    async with AsyncClient(stub.endpoint) as c:
        ap = await U.aapply(c, pl, [], approval=LATER, operation_id="op.approved")
    req = stub.ops("unlearn_apply")[0]
    assert (req["approval"], req["operation_id"]) == (LATER, "op.approved")
    assert ap.approval_declared == DECLARED


def test_the_wire_exchange_with_an_approval_has_the_declared_member(exchange: Ex) -> None:
    e = exchange(APPLY_APPROVED)
    assert e["request"]["approval"] == LATER
    assert e["result"]["approval_declared"] == DECLARED
    assert exchange(DELIVERY_AGAIN)["result"]["replayed"] is True
