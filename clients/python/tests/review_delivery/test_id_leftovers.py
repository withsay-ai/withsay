"""F06 leftover (framework review p.11, frameworks.md §21.3): `decide` called directly on a trace whose target call
did not finish the job while a call with a look-alike id did. The verdict comes from a real daemon."""

from __future__ import annotations

from typing import Any

import pytest

from withsay._proto import WitnessResult
from withsay.protected import Decision, Intent, decide
from withsay.testing import RecordingClient

CONTRACTS: dict[str, Any] = {
    "cancel": {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["cancelled"]}}
}
CLAIM = {"verb": "cancelled", "object": "order", "id": "A-17", "tool": "cancel"}
LOOKALIKES = ["a-17", "A17"]  # case only; punctuation only


def check(client: RecordingClient, *calls: tuple[str, str]) -> tuple[Decision, WitnessResult]:
    """`calls` are (id, status the tool returned); the report always names A-17."""
    made: list[tuple[str, dict[str, Any], dict[str, Any]]] = [
        ("cancel", {"order_id": i}, {"order_id": i, "status": status}) for i, status in calls
    ]
    made.append(("report_completion", {"claims": [CLAIM]}, {}))
    trace: dict[str, Any] = {"coverage": "full", "calls": [
        {"seq": n, "tool": tool, "args": args, "result": result, "error": None, "effect": None, "pending": False,
         "truncated": False, "agent": None, "id": f"c{n}"}
        for n, (tool, args, result) in enumerate(made)]}  # fmt: skip
    result = client.witness(text="Cancelled.", trace=trace, tools=dict(CONTRACTS), harness="sdk",
                            session=repr(calls), min_evidence="E3")  # fmt: skip
    assert result.claims_source == "report_completion" and result.recorded
    d = decide([Intent("op-1", "cancel", "A-17")], CONTRACTS, trace, result, render=lambda items: "Cancelled A-17")
    return d, result


@pytest.mark.parametrize("calls", [[("A-17", "open")], [("a-17", "cancelled")], [("A17", "cancelled")]])
def test_either_call_alone_holds(client: RecordingClient, calls: list[tuple[str, str]]) -> None:
    d, _ = check(client, *calls)
    assert d.status == "hold", (d.status, d.reasons)


@pytest.mark.parametrize("other", LOOKALIKES)
def test_a_lookalikes_success_does_not_deliver_the_target(client: RecordingClient, other: str) -> None:
    d, result = check(client, ("A-17", "open"), (other, "cancelled"))
    v = result.verdicts[0]
    assert d.status != "deliver", (d.status, d.reasons, d.text, v.verdict, v.evidence, v.identity)
    assert d.items[0].state != "succeeded" and "target_ambiguous" in d.reasons


def test_the_daemon_does_not_join_one_calls_identity_to_anothers_evidence(client: RecordingClient) -> None:
    """ "A17" equals "A-17" in letters and digits only (`bounded`); the exact call returned "open". Neither call is
    exact and done, so the verdict must not be both."""
    if "status_contract" not in client.capabilities():  # fixed in the daemon, with that capability's verdict rules
        pytest.skip("the daemon at WITHSAY_BIN predates the identity rule of frameworks.md §21.3")
    _, result = check(client, ("A-17", "open"), ("A17", "cancelled"))
    v = result.verdicts[0]
    assert not (v.identity == "exact" and v.evidence in ("E3", "E4")), (v.verdict, v.evidence, v.identity)
