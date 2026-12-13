"""`withsay.protected.decide` (frameworks.md §20.2): the shared rows, and shapes that must never deliver."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import pytest

from withsay._proto import WitnessResult
from withsay.protected import POLICY, Decision, Intent, Item, decide

ROWS = json.loads(
    (Path(__file__).resolve().parents[3] / "spec" / "conformance" / "clients" / "protected.json").read_text()
)
FALLBACK = "We could not confirm the requested change."
ID = "#W1"
DONE = {"effect": "write", "id_arg": "order_id", "done": {"path": "status", "equals": ["cancelled"]}}
CONTRACTS = {"cancel": DONE, "refund": {**DONE, "done": {"path": "status", "equals": ["refunded"]}}}
INTENT = Intent("op-1", "cancel", ID)


def render(items: tuple[Item, ...]) -> str:
    return "done: " + ",".join(i.intent.target for i in items)


@pytest.mark.parametrize("row", ROWS, ids=[r["name"] for r in ROWS])
def test_shared_rows(row: dict[str, Any]) -> None:
    res = None if row["result"] is None else WitnessResult.from_dict(row["result"])
    d = decide([Intent(**i) for i in row["intents"]], row["contracts"], row["trace"], res, render=render,
               exhausted=row["exhausted"], refused=[tuple(x) for x in row["refused"]])  # fmt: skip
    expect = row["expect"]
    assert (d.status, list(d.reasons)) == (expect["status"], expect["reasons"])
    assert [{"target": i.intent.target, "state": i.state} for i in d.items] == expect["items"]
    assert d.text == (render(d.items) if d.status == "deliver" else FALLBACK)
    assert d.response_sha256 == hashlib.sha256(d.text.encode()).hexdigest()
    assert d.policy == POLICY and d.result is res


def call(tool: str, args: Any, **kw: Any) -> dict[str, Any]:
    return {"tool": tool, "args": args, "result": "{}", "error": None, "pending": False, **kw}


def verified(**kw: Any) -> dict[str, Any]:
    return {"claim_id": "c", "type": "action.write", "excerpt": "x", "verdict": "VERIFIED", "reason": "r",
            "rule": None, "tier": 0, "probe": None, "receipt": "sha256:ab", "index": 1, "display": None,
            "erratum_id": None, "repeat": False, "evidence": "E3", "identity": "exact", **kw}  # fmt: skip


def result(*verdicts: dict[str, Any], **kw: Any) -> WitnessResult:
    base = {"verdicts": list(verdicts), "contradicted": False, "instruction": None, "recorded": True,
            "claims_source": "report_completion", "trace_sha256": None}  # fmt: skip
    return WitnessResult.from_dict({**base, **kw})


def run(
    calls: list[dict[str, Any]], claims: Any, res: WitnessResult | None, intents: list[Intent] | None = None
) -> Decision:
    report = [] if claims is None else [call("report_completion", {"claims": claims})]
    trace = {"coverage": "full", "calls": calls + report}
    return decide([INTENT] if intents is None else intents, CONTRACTS, trace, res, render=render)


CLAIM = {"verb": "cancelled", "id": ID, "tool": "cancel"}


def test_the_plain_case_delivers() -> None:
    d = run([call("cancel", {"order_id": ID})], [CLAIM], result(verified()))
    assert d.status == "deliver" and d.items[0].claim_id == "c" and d.items[0].receipt == "sha256:ab"


@pytest.mark.parametrize("args", ["not json", ["#W1"], None, {}, {"order_id": "w1"}])
def test_args_that_do_not_name_the_target_are_no_call(args: Any) -> None:
    d = run([call("cancel", args)], [CLAIM], result(verified()))
    assert d.status == "hold" and "no_matching_call" in d.reasons


def test_a_missing_argument_is_not_the_string_none() -> None:
    d = run([call("cancel", {})], [{**CLAIM, "id": "None"}], result(verified()), [Intent("o", "cancel", "None")])
    assert d.status == "hold" and "no_matching_call" in d.reasons


@pytest.mark.parametrize("claims", ["#W1", {"id": ID}, [None], ["#W1"]])
def test_malformed_claims_never_deliver(claims: Any) -> None:
    d = run([call("cancel", {"order_id": ID})], claims, result(verified()))
    assert d.status == "hold" and d.reasons


def test_a_claim_without_a_tool_cannot_borrow_another_tools_verdict() -> None:
    # The daemon may verify such a claim with the refund call while the cancel did nothing.
    bare = {"verb": "cancelled", "id": ID}
    calls = [call("cancel", {"order_id": ID}), call("refund", {"order_id": ID})]
    d = run(calls, [bare], result(verified()))
    assert d.status == "hold" and "claim_not_verified" in d.reasons
    # With one tool that can prove anything, an unnamed claim is unambiguous.
    assert run(calls[:1], [bare], result(verified())).status == "deliver"


@pytest.mark.parametrize(
    ("intents", "contracts"),
    [
        ([], CONTRACTS),
        ([INTENT, Intent("op-2", "cancel", ID)], CONTRACTS),
        ([Intent("op-1", "cancel", "")], CONTRACTS),
        ([Intent("op-1", "cancel", 7)], CONTRACTS),  # type: ignore[arg-type]
        ([Intent("op-1", "other", ID)], CONTRACTS),
        ([INTENT], {"cancel": "write"}),
        ([INTENT], {"cancel": {"effect": "read"}}),
        ([INTENT], {"cancel": {"effect": "write", "done": DONE["done"]}}),
        ([INTENT], {"cancel": {"effect": "write", "id_arg": "order_id"}}),
        ([INTENT], {**CONTRACTS, "refund": {"effect": "write", "id_arg": "order_id"}}),
        ([INTENT], {**CONTRACTS, "refund": "write"}),
    ],
)
def test_options_that_would_weaken_the_gate_are_refused(intents: list[Intent], contracts: Any) -> None:
    with pytest.raises(ValueError):
        decide(intents, contracts, {"coverage": "full", "calls": []}, None, render=render)


def test_digest() -> None:
    assert Intent("op", "cancel", "é").digest == hashlib.sha256('["op","cancel","é",null]'.encode()).hexdigest()
