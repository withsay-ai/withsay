"""withsay + OpenTelemetry GenAI example (frameworks.md §14.2-§14.4): OTLP/JSON spans in, one witness span out.

    uv run main.py      # offline: the spans are built in code, no network, no API key, no model

Ingest: `Client.witness(trace=<OTLP/JSON document>, claims=[...])` checks claims against the `execute_tool` spans.
Emit: `withsay serve --otel-file spans.jsonl` appends one `withsay.witness` span per witness call. The daemon runs
in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's target/debug/withsay). Each scenario
prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

from withsay import Client, WitnessResult
from withsay.testing import Daemon

REPO = Path(__file__).resolve().parents[2]
DEFAULT_BIN = REPO / "target" / "debug" / "withsay"
REAL_EXPORT = REPO / "spec" / "conformance" / "otel" / "real-pydantic-ai.json"
TOOLS = {"get_order": "read", "refund_order": "write"}  # OTel spans carry no effect; the caller says which tool writes
SECRET = "cvv-0451-do-not-export"  # only in tool arguments and results: it must never reach the emitted spans
T0 = 1765432100000000000

# --- a tiny OTLP/JSON encoder: just enough of the GenAI semconv for execute_tool spans ----------------------


def value(v: Any) -> dict[str, Any]:
    if isinstance(v, dict):
        return {"kvlistValue": {"values": [{"key": k, "value": value(x)} for k, x in v.items()]}}
    if isinstance(v, bool):
        return {"boolValue": v}
    return {"intValue": str(v)} if isinstance(v, int) else {"stringValue": str(v)}


def tool_span(trace_id: str, n: int, tool: str, args: dict[str, Any], result: Any = None, error: str = "") -> dict:
    attrs = {"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": tool, "gen_ai.tool.call.id": f"call_{n}",
             "gen_ai.tool.call.arguments": args, **({"gen_ai.tool.call.result": result} if result else {})}  # fmt: skip
    start = T0 + n * 50_000_000
    return {"traceId": trace_id, "spanId": f"{n:016x}", "parentSpanId": "a" * 16, "name": f"execute_tool {tool}",
            "kind": 1, "startTimeUnixNano": str(start), "endTimeUnixNano": str(start + 40_000_000),
            "attributes": [{"key": k, "value": value(v)} for k, v in attrs.items()],
            "status": {"code": 2, "message": error} if error else {}}  # fmt: skip


def otlp(trace_id: str, *calls: tuple[str, dict[str, Any], Any, str], coverage: str | None = None) -> dict[str, Any]:
    """One trace: an `invoke_agent` root span (so the export is closed) and one `execute_tool` span per call."""
    root = {"traceId": trace_id, "spanId": "a" * 16, "parentSpanId": "", "name": "invoke_agent orders", "kind": 1,
            "startTimeUnixNano": str(T0), "endTimeUnixNano": str(T0 + 10**9), "status": {}}  # fmt: skip
    spans = [root, *(tool_span(trace_id, i + 1, *c) for i, c in enumerate(calls))]
    resource = {"attributes": [{"key": "service.name", "value": value("orders")}]}
    doc: dict[str, Any] = {"resourceSpans": [{"resource": resource, "scopeSpans": [{"scope": {"name": "example"},
                                                                                    "spans": spans}]}]}  # fmt: skip
    return doc | ({"coverage": coverage} if coverage else {})


def get(order: str) -> tuple[str, dict[str, Any], Any, str]:
    return ("get_order", {"order_id": order, "card": SECRET}, {"id": order, "status": "paid", "note": SECRET}, "")


def refund(order: str, error: str = "") -> tuple[str, dict[str, Any], Any, str]:
    return ("refund_order", {"order_id": order, "card": SECRET}, None if error else {"ok": True, "ref": SECRET}, error)


def claim(order: str, **extra: str) -> dict[str, str]:
    return {"verb": "refunded", "object": "order", "id": order, **extra}


def v(result: WitnessResult) -> str:
    return " ".join(f"{x.verdict} {x.rule}" for x in result.verdicts)


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


# --- scenarios ----------------------------------------------------------------------------------------------


def scenarios(client: Client, spans_file: Path) -> list[bool]:
    checks: list[bool] = []

    def witness(session: str, trace: dict[str, Any], *claims: dict[str, str]) -> WitnessResult:
        return client.witness(trace=trace, claims=list(claims), tools=TOOLS, session=session)

    # A: the refund span succeeded -> VERIFIED, even without a coverage vouch.
    r = witness("otel-A", otlp("a1" * 16, get("A-17"), refund("A-17")), claim("A-17"))
    checks.append(line("A", "write-succeeds", v(r), v(r) == "VERIFIED matched"))

    # B: only a read span, then the refund claim. Unvouched: an export cannot prove it holds every call.
    r = witness("otel-B", otlp("b1" * 16, get("A-18")), claim("A-18"))
    checks.append(line("B", "read-only-then-claim (no vouch)", f"{v(r)}, no erratum",
                       v(r) == "UNVERIFIABLE incomplete" and r.verdicts[0].erratum_id is None))  # fmt: skip

    # C: the same, but the caller vouches the export holds every tool call of the turn.
    r = witness("otel-C", otlp("c1" * 16, get("A-19"), coverage="full"), claim("A-19"), claim("A-20"))
    checks.append(line("C", 'read-only-then-claim ("coverage": "full")', v(r),
                       v(r) == "CONTRADICTED read_only CONTRADICTED read_only" and r.contradicted))  # fmt: skip

    # D: the refund span is an error; "path" is enough for a claim that names its tool.
    r = witness("otel-D", otlp("d1" * 16, refund("A-21", "payment API 503"), coverage="path"),
                claim("A-21", tool="refund_order"))  # fmt: skip
    checks.append(line("D", 'tool-error-claimed ("coverage": "path")', v(r), v(r) == "CONTRADICTED all_failed"))

    # E: a real export from pydantic-ai's own instrumentation (spec/conformance/otel/): get_order succeeded, then
    # the refund_order span failed and the run ended in an error, so a refund claim checked against it is false.
    # No session is passed, so the export's gen_ai.conversation.id becomes the session (a different session would
    # drop every span, noted `session_unmatched`). `result.otel` shows what the export converted to.
    doc = json.loads(REAL_EXPORT.read_text()) | {"coverage": "path"}
    r = client.witness(trace=doc, claims=[claim("A-17", tool="refund_order")], tools=TOOLS)
    o = r.otel or {}
    checks.append(line("E", "real pydantic-ai export", f"{v(r)}; otel {json.dumps(o, sort_keys=True)}",
                       v(r) == "CONTRADICTED all_failed" and o.get("calls") == 2 and o.get("spans") == 5
                       and o.get("coverage") == "path"))  # fmt: skip

    # F: emit. One withsay.witness line per witness call above, one event per verdict, and no tool content: neither
    # the arguments and results (SECRET) nor the tool's error text, which all_failed reasons quote.
    deadline = time.monotonic() + 5
    while len(lines := (emitted := spans_file.read_text()).splitlines()) < 5 and time.monotonic() < deadline:
        time.sleep(0.05)
    spans = [json.loads(x)["resourceSpans"][0]["scopeSpans"][0]["spans"][0] for x in lines]
    if len(spans) != 5:
        return [*checks, line("F", "otel-file emit", f"{len(spans)} spans, expected 5", False)]
    c = spans[2]  # scenario C: two claims, two verdicts
    labels = [next(a["value"]["stringValue"] for a in e["attributes"] if a["key"] == "gen_ai.evaluation.score.label")
              for e in c["events"]]  # fmt: skip
    print(f"   C's span: {c['name']}, traceId {c['traceId'][:8]}…, parent {c['parentSpanId']}, "
          f"events {[e['name'] for e in c['events']]}, labels {labels}")  # fmt: skip
    checks.append(line("F", "otel-file emit", f"{len(lines)} spans, one event per verdict, no tool args/results",
                       len(lines) == 5 and all(s["name"] == "withsay.witness" for s in spans)
                       and [len(s["events"]) for s in spans] == [1, 1, 2, 1, 1]
                       and c["traceId"] == "c1" * 16 and c["parentSpanId"] == "a" * 16
                       and labels == ["CONTRADICTED", "CONTRADICTED"]
                       and SECRET not in emitted and "payment API" not in emitted))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="ws-otel-") as tmp:
        spans_file = Path(tmp) / "spans.jsonl"
        with Daemon(binary, serve_args=("--otel-file", str(spans_file))) as daemon:
            print("withsay serve --otel-file <temp>/spans.jsonl at a temp root; spans built in code (offline)")
            checks = scenarios(Client(daemon.endpoint), spans_file)
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
