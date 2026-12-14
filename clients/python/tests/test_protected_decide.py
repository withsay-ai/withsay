"""`withsay.protected.decide` (frameworks.md §20.2): the shared rows, and shapes that must never deliver."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import pytest

from withsay._proto import WitnessResult
from withsay.protected import POLICY, POLICY_2, Decision, Intent, Item, decide, operation_of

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
    if "error" in row["expect"]:
        with pytest.raises(ValueError, match=row["expect"]["error"]):
            decide([Intent(**i) for i in row["intents"]], row["contracts"], row["trace"], res, render=render)
        return
    options = {k: row[k] for k in ("evidence", "receipts", "started_at", "session") if k in row}
    d = decide([Intent(**i) for i in row["intents"]], row["contracts"], row["trace"], res, render=render,
               exhausted=row["exhausted"], refused=[tuple(x) for x in row["refused"]], **options)  # fmt: skip
    expect = row["expect"]
    assert (d.status, list(d.reasons)) == (expect["status"], expect["reasons"])
    assert [{"target": i.intent.target, "state": i.state} for i in d.items] == expect["items"]
    assert d.text == (render(d.items) if d.status == "deliver" else FALLBACK)
    assert d.response_sha256 == hashlib.sha256(d.text.encode()).hexdigest()
    opted = "evidence" in row or any("status" in c for c in row["contracts"].values())  # an option of §21
    assert d.policy == (POLICY_2 if opted else POLICY) and d.result is res
    assert d.trace is row["trace"] and d.session == row.get("session")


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


def test_operation_is_the_fixtures() -> None:
    intent = Intent("op-1", "cancel_order", "#W0000001")
    assert operation_of([intent]) == "e9ed3fbaefa42c8ab5e98e5f1e037e87"


def test_an_unknown_evidence_requirement_is_refused() -> None:
    with pytest.raises(ValueError, match="evidence"):
        decide([INTENT], CONTRACTS, {"coverage": "full", "calls": []}, None, render=render,
               evidence="receipts")  # fmt: skip


def test_digest() -> None:
    assert Intent("op", "cancel", "é").digest == hashlib.sha256('["op","cancel","é",null]'.encode()).hexdigest()


@pytest.mark.parametrize("source", ["text", "none", "explicit"])
def test_verdicts_that_are_not_the_reports_claims_never_deliver(source: str) -> None:
    """A report the daemon cannot parse makes it witness claims from the answer: verdict n is then not claim n."""
    d = run([call("cancel", {"order_id": ID})], [CLAIM], result(verified(), claims_source=source))
    assert d.status == "hold" and "check_incomplete" in d.reasons
    assert d.items[0].state == "unknown" and d.items[0].receipt is None  # nothing is taken from a mispaired verdict


def test_the_report_is_the_one_the_daemon_reads() -> None:
    calls = [
        call("cancel", {"order_id": ID}),
        call("report_completion", {"claims": [CLAIM]}),
        call("mcp__x__report_completion", {"claims": [{**CLAIM, "id": "#W2"}]}),  # later: the daemon reads this one
    ]
    d = decide([INTENT], CONTRACTS, {"coverage": "full", "calls": calls}, result(verified()), render=render)
    assert d.status == "hold" and "claim_target_mismatch" in d.reasons


@pytest.mark.parametrize(
    ("a", "b"),
    [("ORD-B", "ORD-b"), ("A-12", "A12"), ("é-1", "è-1"), ("\u212a-17", "k-17")],
    ids=["case", "punctuation", "non-ascii", "kelvin-lowercases-to-k"],
)
def test_two_targets_the_daemon_reads_as_one_are_refused(a: str, b: str) -> None:
    with pytest.raises(ValueError, match="same"):
        run([], None, None, [Intent("a", "cancel", a), Intent("b", "cancel", b)])


@pytest.mark.parametrize("target", ["#", "--", "é"])
def test_a_target_that_names_nothing_to_the_daemon_is_refused(target: str) -> None:
    with pytest.raises(ValueError, match="letter or digit"):
        run([], None, None, [Intent("a", "cancel", target)])


def test_leading_zeros_and_other_tools_keep_targets_apart() -> None:
    run([], None, None, [Intent("a", "cancel", "007"), Intent("b", "cancel", "7"), Intent("c", "refund", "007")])


@pytest.mark.parametrize(
    ("tool", "other"), [("cancel", "Cancel"), ("cancel_order", "cancelOrder"), ("refund", "mcp__x__refund")]
)
def test_two_contract_names_the_daemon_reads_as_one_tool_are_refused(tool: str, other: str) -> None:
    contracts = {tool: DONE, other: {**DONE, "effect": "read"}}
    with pytest.raises(ValueError, match="one tool"):
        decide([Intent("a", tool, ID)], contracts, {"coverage": "full", "calls": []}, None, render=render)


@pytest.mark.parametrize("tool", [None, "cancel"])
def test_a_call_under_a_prefixed_name_is_not_proof(tool: str | None) -> None:
    """The daemon drops `mcp__<server>__`, so that call may be what it verified."""
    name = "mcp__x__refund" if tool is None else "mcp__x__cancel"
    calls = [call("cancel", {"order_id": ID}), call(name, {"order_id": ID})]
    claim = {k: v for k, v in CLAIM.items() if k != "tool"} if tool is None else CLAIM
    d = run(calls, [claim], result(verified()))
    assert d.status == "hold" and "claim_not_verified" in d.reasons


@pytest.mark.parametrize("other", ["#w1", "W1", "w-1"])
def test_a_lookalike_beside_the_exact_call_is_ambiguous(other: str) -> None:
    calls = [call("cancel", {"order_id": ID}), call("cancel", {"order_id": other})]
    d = run(calls, [CLAIM], result(verified()))
    assert (d.status, d.reasons, d.items[0].state) == ("hold", ("target_ambiguous",), "unknown")
    alone = run(calls[1:], [CLAIM], result(verified()))  # no byte-equal call: as before
    assert "no_matching_call" in alone.reasons and "target_ambiguous" not in alone.reasons


def test_another_id_or_another_tool_is_not_ambiguous() -> None:
    calls = [call("cancel", {"order_id": ID}), call("cancel", {"order_id": "#W10"}), call("cancel", {})]
    assert run([*calls, call("lookup", {"order_id": "#w1"})], [CLAIM], result(verified())).status == "deliver"
