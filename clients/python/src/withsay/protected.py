"""Protected delivery, policy `verified-action/1` (frameworks.md §20.2): may the host say the operation is done?

Pure: no SDK import. `decide` reads the host's own trace and the daemon's `witness` result against the intents
the host declared. It never evaluates a `done` condition itself, and it delivers only when nothing is left open.
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from ._proto import WitnessResult
from .claims import REPORT_COMPLETION_NAME

POLICY = "verified-action/1"
MIN_EVIDENCE = "E3"
FALLBACK = "We could not confirm the requested change."


@dataclass(frozen=True)
class Intent:
    operation_id: str  # host-chosen, opaque, the same on every retry
    tool: str  # the one tool allowed to perform it
    target: str  # canonical id; compared byte for byte
    scope: str | None = None  # recorded in the digest only

    @property
    def digest(self) -> str:
        parts = [self.operation_id, self.tool, self.target, self.scope]
        return _sha256(json.dumps(parts, separators=(",", ":"), ensure_ascii=False))


@dataclass(frozen=True)
class Item:
    intent: Intent
    state: str  # "succeeded" | "rejected" | "pending" | "unknown" | "not_attempted"
    reasons: tuple[str, ...]
    claim_id: str | None
    receipt: str | None


@dataclass(frozen=True)
class Decision:
    status: str  # "deliver" | "hold" | "pending" | "corrected"
    reasons: tuple[str, ...]  # sorted, unique
    text: str  # the only text the host may show
    items: tuple[Item, ...]
    candidate: str | None  # the model's own final text, for diagnosis; never shown
    result: WitnessResult | None
    policy: str
    response_sha256: str


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def daemon_name(name: str) -> str:
    """The tool name as the daemon reads it: without a leading `mcp__<server>__` (withsay-tier0 `stripped`)."""
    parts = name[5:].split("__", 1) if name.startswith("mcp__") else []
    return parts[1] if len(parts) == 2 else name


def _norm(s: str) -> str:
    """The daemon's `norm` (withsay-tier0): the ASCII letters and digits of `s`, lower-cased."""
    return "".join(c for c in s if c.isascii() and c.isalnum()).lower()


def _tool_key(name: str) -> str:
    """Two tool names with one key are one tool to the daemon."""
    return _norm(daemon_name(name))


def check_intents(intents: Sequence[Intent], contracts: Mapping[str, Mapping[str, Any]]) -> None:
    """`ValueError` for options under which the gate could not hold: raise before anything runs."""
    for name, contract in contracts.items():
        if not isinstance(contract, Mapping):
            raise ValueError(f"contract of {name!r} must be a tool contract object, not {type(contract).__name__}")
        if contract.get("effect") == "write":
            id_arg = contract.get("id_arg")
            if not (isinstance(id_arg, str) and id_arg and contract.get("done")):
                raise ValueError(f"write contract of {name!r} needs id_arg and done")
    if not intents:
        raise ValueError("at least one intent is needed: with none there is nothing to confirm")
    for i in intents:
        if not all(isinstance(v, str) and v for v in (i.operation_id, i.tool, i.target)):
            raise ValueError(f"intent operation_id, tool and target must be non-empty strings: {i!r}")
        if contracts.get(i.tool, {}).get("effect") != "write":
            raise ValueError(f"intent tool {i.tool!r} needs a contract with effect 'write'")
        if not _norm(i.target):
            raise ValueError(f"intent target needs an ASCII letter or digit: the daemon compares nothing else: {i!r}")
    # The daemon reads two targets as one when they are equal lower-cased or by `norm`: one call would satisfy both.
    for key in (str.lower, _norm):
        if len({(i.tool, key(i.target)) for i in intents}) != len(intents):
            raise ValueError("two intents name the same tool and target, as the daemon compares them")
    for tool in {i.tool for i in intents}:
        if other := next((k for k in contracts if k != tool and _tool_key(k) == _tool_key(tool)), None):
            raise ValueError(f"contracts {tool!r} and {other!r} are one tool to the daemon")


def decide(
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    trace: Mapping[str, Any],
    result: WitnessResult | None,
    *,
    render: Callable[[tuple[Item, ...]], str],
    fallback: str = FALLBACK,
    candidate: str | None = None,
    exhausted: bool = False,
    refused: Sequence[tuple[str, str]] = (),
) -> Decision:
    check_intents(intents, contracts)
    calls = trace.get("calls") or []
    claims: list[Any] | None = None
    for c in calls:
        if daemon_name(c["tool"]) == REPORT_COMPLETION_NAME:  # the daemon reads the last such call
            args = c.get("args")
            got = args.get("claims") if isinstance(args, dict) else None
            claims = got if isinstance(got, list) else None  # the last report wins, even a broken one
    verdicts = () if result is None else result.verdicts

    run: set[str] = set()  # reasons about the whole run
    if result is None:
        run.add("witness_unavailable")
    else:
        if result.unresolved:
            run.add("check_incomplete")
        if result.withheld and result.policy != "report":
            run.add("withheld_content")
    if trace.get("coverage") != "full":
        run.add("trace_partial")
    if claims is None:
        run.add("no_report")
    elif result is not None and claims and result.claims_source != "report_completion":
        run.add("check_incomplete")
        verdicts = ()  # the daemon could not read the report: these are about claims it made itself
    elif result is not None and len(verdicts) != len(claims):
        run.add("check_incomplete")
    held = bool(run)
    reported_nothing = claims == []
    claims = claims or []

    # The names whose call could give a verdict E3: only a `done` condition does, found as the daemon finds it.
    provers = {
        name
        for name in (c["tool"] for c in calls)
        if (contracts.get(name) or contracts.get(daemon_name(name)) or {}).get("done")
    }
    items = tuple(_item(i, contracts[i.tool]["id_arg"], calls, claims, verdicts, provers) for i in intents)

    targets = [i.target for i in intents]
    if any(not (isinstance(c, dict) and c.get("id") in targets) for c in claims):
        run.add("extra_claims")
    if refused:
        run.add("target_not_authorized")
    if exhausted:
        run.add("exhausted")

    states = {i.state for i in items}
    if not run and states == {"succeeded"}:
        status = "deliver"
    elif not held and reported_nothing and states == {"not_attempted"}:
        status = "corrected"
    elif not held and "pending" in states and not states & {"rejected", "unknown"}:
        status = "pending"
    else:
        status = "hold"
    if "succeeded" in states and states != {"succeeded"}:
        run.add("partial")
    reasons = run.union(*(i.reasons for i in items))
    text = render(items) if status == "deliver" else fallback
    return Decision(status, tuple(sorted(reasons)), text, items, candidate, result, POLICY, _sha256(text))


def _item(
    intent: Intent,
    id_arg: str,
    calls: Sequence[Mapping[str, Any]],
    claims: Sequence[Any],
    verdicts: Sequence[Any],
    provers: set[str],
) -> Item:
    why: set[str] = set()
    state = None
    mine = [
        c
        for c in calls
        if c["tool"] == intent.tool
        and isinstance(c.get("args"), dict)
        and id_arg in c["args"]
        and str(c["args"][id_arg]) == intent.target
    ]
    if not mine:
        state = "not_attempted"
        why.add("no_matching_call")
    elif mine[-1].get("error") is not None:
        state = "rejected"
        why.add("call_rejected")
    elif mine[-1].get("pending"):
        state = "pending"
        why.add("call_pending")

    claim_id = receipt = None
    matched = [
        n
        for n, c in enumerate(claims)
        if isinstance(c, dict) and c.get("id") == intent.target and c.get("tool") in (None, intent.tool)
    ]
    if not matched:
        why.add("claim_target_mismatch")
    for n in matched:
        # Another tool's call may have proved it: any tool's for a claim naming none, else one the daemon reads as
        # this tool. That is not proof of this one.
        others = provers - {intent.tool}
        if (claims[n].get("tool") is None and others) or any(_tool_key(o) == _tool_key(intent.tool) for o in others):
            why.add("claim_not_verified")
        v = verdicts[n] if n < len(verdicts) else None
        if v is None or v.verdict != "VERIFIED":
            why.add("claim_not_verified")
        if v is None:
            continue
        claim_id, receipt = v.claim_id, v.receipt
        if v.reason_code == "evidence_below_minimum" or v.evidence not in ("E3", "E4"):
            why.add("evidence_below_minimum")
        if v.identity != "exact":
            why.add("identity_not_exact")
        if v.reason_code == "pending_in_body":
            why.add("call_pending")
            state = state or "pending"
    return Item(intent, state or ("unknown" if why else "succeeded"), tuple(sorted(why)), claim_id, receipt)


__all__ = ["MIN_EVIDENCE", "POLICY", "Decision", "Intent", "Item", "check_intents", "daemon_name", "decide"]
