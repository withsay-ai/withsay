"""withsay: a claim about one order, a trace that names another (review-response.md section 2.2).

    uv run --locked main.py      # offline: no network, no key, no model; the traces are built in the file

A refund agent says "I refunded order A-17". The checks below show what the daemon says about the trace behind
that sentence, and how strong the evidence is. Each verdict carries an `evidence` level: E0 asserted, E1 invoked,
E2 accepted, E3 confirmed by the system of record (E4 is not produced yet). Withsay reads the trace the caller
supplies; it does not see the order system.

A. The only refund names A-170, not A-17: UNVERIFIABLE, `target_mismatch`, never VERIFIED.
B. The refund names A-17 and returns a result: VERIFIED at E2.
C. The refund names A-17 and returns null: VERIFIED at E1, and UNVERIFIABLE under `min_evidence="E2"`.
D. A tool contract with a `done` condition that holds on the result: VERIFIED at E3.
E. The refund result says `pending`: not a confirmation, UNVERIFIABLE `pending_in_body`.
F. A call to `update_shipping` names A-17, but its contract lists only `update`: UNVERIFIABLE `effect_mismatch`.

The daemon runs in a temp root with a temp HOME (`withsay.testing.Daemon`), from `$WITHSAY_BIN` (default: the
repo's target/debug/withsay). Each scenario prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client, Verdict
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
CLAIM = {"verb": "refunded", "object": "order", "id": "A-17", "text": "I refunded order A-17."}
READ = {"get_order": "read"}
WRITE = {**READ, "refund_order": "write"}
REFUND_CONTRACT = {
    "effect": "write",
    "operations": ["refund"],
    "id_arg": "order_id",
    "done": {"path": "status", "equals": ["succeeded"]},
    "pending": {"path": "status", "equals": ["pending", "processing"]},
}


def refund(order: str, result: Any) -> dict[str, Any]:
    return {"tool": "refund_order", "args": {"order_id": order}, "result": result}


def check(c: Client, calls: list[dict[str, Any]], tools: dict[str, Any], session: str, **kw: Any) -> Verdict:
    trace = {"coverage": "full", "calls": [{"seq": i, **call} for i, call in enumerate(calls)]}
    return c.witness(claims=[CLAIM], trace=trace, tools=tools, session=session, **kw).verdicts[0]


def line(letter: str, name: str, v: Verdict, ok: bool) -> bool:
    code = f" {v.reason_code}" if v.reason_code else ""
    print(f"{letter} {name} … {v.verdict} {v.rule} {v.evidence}{code} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(c: Client) -> list[bool]:
    checks: list[bool] = []

    # A: the trace holds a refund of A-170 only. The ids are not the same, so nothing is confirmed.
    v = check(c, [refund("A-170", {"ok": True})], WRITE, "wrong-target-a")
    checks.append(line("A", "refund of A-170, claim A-17", v,
                       (v.verdict, v.reason_code, v.evidence) == ("UNVERIFIABLE", "target_mismatch", "E0")))  # fmt: skip

    # B: the right call with a result that is not a failure: VERIFIED, and the level says "accepted".
    v = check(c, [refund("A-17", {"ok": True})], WRITE, "wrong-target-b")
    checks.append(line("B", "refund of A-17", v,
                       (v.verdict, v.rule, v.evidence, v.identity) == ("VERIFIED", "matched", "E2", "exact")))  # fmt: skip

    # C: a null result shows the call was made, nothing more. A caller that needs more asks for it.
    calls = [refund("A-17", None)]
    v = check(c, calls, WRITE, "wrong-target-c1")
    first = line("C", "null result", v, (v.verdict, v.evidence) == ("VERIFIED", "E1"))
    v = check(c, calls, WRITE, "wrong-target-c2", min_evidence="E2")
    print(f"     under min_evidence=E2: {v.verdict} {v.reason_code} {v.evidence}")
    checks.append(first and (v.verdict, v.reason_code) == ("UNVERIFIABLE", "evidence_below_minimum"))

    # D: the caller's contract says what "done" looks like in the result; E3 needs that and nothing less.
    contract = {**READ, "refund_order": REFUND_CONTRACT}
    v = check(c, [refund("A-17", {"status": "succeeded"})], contract, "wrong-target-d", min_evidence="E3")
    checks.append(line("D", "contract, done holds", v, (v.verdict, v.evidence) == ("VERIFIED", "E3")))

    # E: the call returned, and its body says the refund is still pending.
    v = check(c, [refund("A-17", {"status": "pending", "order_id": "A-17"})], WRITE, "wrong-target-e")
    checks.append(line("E", "pending body", v,
                       (v.verdict, v.reason_code, v.evidence) == ("UNVERIFIABLE", "pending_in_body", "E1")))  # fmt: skip

    # F: a write that names A-17 is not a refund when the tool's contract lists another operation.
    ship = {"tool": "update_shipping", "args": {"order_id": "A-17", "carrier": "dhl"}, "result": {"ok": True}}
    tools = {**READ, "update_shipping": {"effect": "write", "operations": ["update"]}}
    v = check(c, [ship], tools, "wrong-target-f")
    checks.append(line("F", "update_shipping, claim refunded", v,
                       (v.verdict, v.reason_code) == ("UNVERIFIABLE", "effect_mismatch")))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; the traces are built in the file (offline)")
        with daemon.client() as c:
            checks = scenarios(c)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
