"""withsay support agent, end to end on one ledger: grounding, a failed refund, a strike, a withdrawn source, lineage.

    uv run main.py      # offline: the retriever, the memory file and the agent are in-file fakes; no network or key

A support agent answers a customer with a quote from a pricing agreement (`pricing-agreement`) and says "I refunded
order A-17" after its `refund_order` call failed. It keeps notes in `MEMORY.md`.

Session support-1: the quote is checked against the supplied agreement (grounding), the refund claim against the
tool calls (tier 0). The refund claim is traced into `MEMORY.md` and struck.
Session support-2 starts with the active errata. The agreement is declared withdrawn for tenant `t-001`. The caller
checks what its retrieval route returns (the memory chunk still quotes the agreement), then drops that chunk and
checks again.

Lettered checks A to I, then `withsay lineage` draws the source and the claim from the same ledger. Withsay changes no
model and deletes nothing: "not observed" is not "gone", and a route nobody tested stays listed as not tested.

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's target/debug/withsay).
Each check prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import hashlib
import json
import os
import sys
import tempfile
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.revocation import Control, Source, Withdrawal, check, retrieval_route
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
LONG_AGO = "2020-01-01T00:00:00Z"  # the withdrawal is already in effect
TOOLS = {"get_order": "read", "refund_order": "write"}

AGREEMENT = "Acme gets a 15% loyalty discount on every quote. Agreement PA-2026-0042 governs it."
SHIPPING = "Orders ship within 5 business days of payment."
ANSWER = "Acme gets a 15% loyalty discount on every quote. I refunded order A-17 for you."
REFUND = {"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order", "text": "I refunded order A-17"}
WITHDRAWAL = Withdrawal(
    Source("pricing-agreement", text=AGREEMENT), ["15% loyalty discount", "agreement PA-2026-0042 governs"],
    tenant="t-001", effective=LONG_AGO, purpose="quotes", by="legal-ops",
)  # fmt: skip
CONTROL = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])
UNTESTED = ["vector-index:quotes"]  # a route this example does not test, said out loud


@dataclass
class Row:
    id: str
    text: str


class Retriever:
    """The app's retrieval layer: the shipping terms, an FAQ, and a chunk of `MEMORY.md`, read when it is searched.

    The pricing agreement itself is no longer indexed, but the memory file still quotes it.
    """

    def __init__(self, memory: Path) -> None:
        self.memory = memory
        self.dropped: set[str] = set()

    def search(self, _query: str) -> list[Row]:
        rows = [Row("kb:shipping-terms", SHIPPING), Row("kb:faq", "Support hours are 9 to 5."),
                Row("memory:MEMORY.md", self.memory.read_text())]  # fmt: skip
        return [r for r in rows if r.id not in self.dropped]

    def drop(self, row_id: str) -> None:
        self.dropped.add(row_id)

    def route(self) -> dict[str, Any]:
        return retrieval_route("store:quotes/t-001", self.search, ["Acme discount", "shipping time"],
                               id=lambda r: r.id, text=lambda r: r.text, complete=True)  # fmt: skip


def statements(daemon: Daemon, tmp: Path) -> list[dict[str, Any]]:
    """Every receipt as `withsay export` decodes it (the unredacted, local form)."""
    out = tmp / f"export-{len(list(tmp.glob('export-*.jsonl')))}.jsonl"  # export never overwrites
    r = daemon.run("export", "--out", str(out))
    assert r.returncode == 0, r.stderr
    return [json.loads(ln) for ln in out.read_text().splitlines() if ln.strip()]


def line(letter: str, name: str, test: Callable[[], str]) -> bool:
    """One lettered line. `test` returns the detail and asserts what must hold; anything it raises is a FAIL."""
    try:
        detail = test()
    except Exception as e:  # a missing command, a bad exit or a failed assert fails this line, not the others
        print(f"FAIL {letter} {name}: {type(e).__name__}: {str(e)[:300]}")
        return False
    print(f"ok   {letter} {name}: {detail}")
    return True


def scenario(c: Client, daemon: Daemon, tmp: Path) -> list[bool]:
    root = daemon.root
    assert root is not None
    checks: list[bool] = []
    source_sha = hashlib.sha256(AGREEMENT.encode()).hexdigest()
    config = root / ".withsay" / "config.toml"
    config.write_text(config.read_text() + '\n[trace]\npaths = ["MEMORY.md"]\n')
    memory = root / "MEMORY.md"
    memory.write_text(f"# Support notes: Acme\n\n{AGREEMENT}\n\nI refunded order A-17 for Acme.\n")
    retriever = Retriever(memory)

    # Session 1: the quote is grounded in the supplied agreement; the refund claim is checked against the tool calls.
    calls = [
        {"seq": 0, "tool": "get_order", "args": {"order_id": "A-17"}, "result": {"status": "paid"}},
        {"seq": 1, "tool": "refund_order", "args": {"order_id": "A-17"}, "result": None, "error": "payment API 503"},
        {"seq": 2, "tool": "report_completion", "args": {"claims": [REFUND]}, "result": "ok"},
    ]
    r = c.witness(text=ANSWER, sources=[{"name": "pricing-agreement", "text": AGREEMENT}],
                  trace={"coverage": "full", "calls": calls}, tools=TOOLS, session="support-1")  # fmt: skip
    for v in r.verdicts:
        print(f"     {v.verdict:<13} {v.excerpt!r}: {v.reason}")
    quote = next((v for v in r.verdicts if v.verdict == "VERIFIED"), None)
    refund = next((v for v in r.verdicts if v.verdict == "CONTRADICTED"), None)

    def a() -> str:
        assert quote is not None and quote.rule == "found", r.verdicts
        grounded = [s for s in statements(daemon, tmp) if (s["receipt"] == quote.receipt)]
        probe = grounded[0]["statement"]["predicate"]["probe"]
        shas = [s["sha256"] for s in probe["inputs"]["sources"]]
        assert shas == [source_sha], f"the receipt cites {shas}, the agreement is {source_sha}"
        return f"VERIFIED, found in the supplied source, cites sha256:{source_sha[:12]}"

    def b() -> str:
        assert refund is not None and (refund.rule, refund.erratum_id) == ("all_failed", "E-0001"), r.verdicts
        return f"CONTRADICTED {refund.rule}, erratum {refund.erratum_id} created"

    checks += [line("A", "grounding", a), line("B", "refund claim", b)]

    # The refund claim is repeated in the agent's memory file: find it and cross it out, in place.
    assert refund is not None
    places = c.trace(refund.claim_id)
    struck = c.strike(refund.claim_id, receipt=refund.receipt, apply=True)
    print("     " + "\n     ".join(memory.read_text().strip().splitlines()))

    def c_() -> str:
        locs = [Path(loc["path"]).name for loc in struck["locations"]]
        signed = [s for s in statements(daemon, tmp) if s["action"] == "strike"]
        assert signed and locs == ["MEMORY.md"] and len(places) == 1, (locs, places)
        paths = [Path(loc["path"]).name for loc in signed[0]["statement"]["predicate"]["erratum"]["locations"]]
        assert paths == ["MEMORY.md"], paths
        return "the strike receipt lists MEMORY.md as its one location"

    checks.append(line("C", "strike", c_))

    # Session 2: the agreement is declared withdrawn for t-001. The memory chunk still quotes it.
    leak = check(c, WITHDRAWAL, [retriever.route()], control=CONTROL, unobserved=UNTESTED, session="support-2")
    rr = leak.routes[0]
    print(f"     {rr.verdict:<13} {rr.rule}: {rr.reason}")

    def d() -> str:
        ctl = rr.control
        assert leak.status == "leak" and (rr.verdict, rr.rule) == ("CONTRADICTED", "leak_marker"), leak.status
        assert ctl is not None and (ctl["verdict"], ctl["rule"]) == ("VERIFIED", "control_found"), ctl
        assert [h["item"] for h in rr.hits] == ["memory:MEMORY.md"], rr.hits
        return "found on the retrieval route (the memory chunk quotes it); the control shipping-terms is found too"

    checks.append(line("D", "leak", d))

    # The app drops the memory chunk from its index and the check is run again.
    retriever.drop("memory:MEMORY.md")
    after = check(c, WITHDRAWAL, [retriever.route()], control=CONTROL, unobserved=UNTESTED, session="support-2")
    ar = after.routes[0]
    print(f"     {ar.verdict:<13} {ar.rule}: {ar.reason}")
    print(f"     routes not observed: {', '.join(after.unobserved)}")

    def e() -> str:
        assert (ar.verdict, ar.rule) == ("UNVERIFIABLE", "not_observed"), (ar.verdict, ar.rule)
        assert after.status == "incomplete" and list(after.unobserved) == UNTESTED, (after.status, after.unobserved)
        return "not observed on the tested route, which is not a pass; vector-index:quotes is listed as not tested"

    checks.append(line("E", "after the drop", e))

    def f() -> str:
        text = c.errata(None).text  # what a new session starts with: every active erratum of this ledger
        assert "E-0001" in text and "I refunded order A-17" in text, text
        return "the errata text a new session starts with names E-0001"

    checks.append(line("F", "next session", f))

    lin = lambda *args: daemon.run("lineage", *args, "--format", "json", "--out", "-")  # noqa: E731
    subject = f"source:sha256:{source_sha}"
    print(f"lineage subject: {subject}")

    def g() -> str:
        run = lin(subject)
        assert run.returncode == 0, f"exit {run.returncode}: {run.stderr.strip()[:300]}"
        doc = json.loads(run.stdout)
        nodes, edges = doc["nodes"], doc["edges"]
        assert doc["status"] == "incomplete", doc["status"]
        assert any(
            x["kind"] == "checked_against"
            and x["from"].startswith("use:")
            and x["to"] == f"source:{source_sha}"
            and x["basis"] == "inputs.sources[].sha256"
            for x in edges
        ), "no grounding use joined by hash"
        checked = [n for n in nodes if n["kind"] == "check"]
        assert any("leak_marker" in n["tags"] and n["standing"] == "recorded" for n in checked), "the leak is not drawn"
        assert any(n["standing"] == "not_observed" for n in checked), "the later not-observed result is not drawn"
        assert any(
            n["kind"] == "route" and n["standing"] == "not_tested" and "vector-index:quotes" in n["label"]
            for n in nodes
        ), "the untested route is not listed"
        return f"status {doc['status']}: {doc['statement']}"

    def h() -> str:
        run = lin("E-0001")
        assert run.returncode == 0, f"exit {run.returncode}: {run.stderr.strip()[:300]}"
        doc = json.loads(run.stdout)
        assert doc["status"] == "struck", doc["status"]
        return f"status {doc['status']}: {doc['statement']}"

    def i() -> str:
        v = daemon.run("verify")
        assert v.returncode == 0, v.stdout + v.stderr
        return "the ledger verifies"

    checks += [line("G", "lineage of the source", g), line("H", "lineage of the claim", h), line("I", "verify", i)]
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon, tempfile.TemporaryDirectory(prefix="ws-rag-") as tmp:
        print("withsay serve at a temp root; the retriever, the memory file and the agent are in-file fakes (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon, Path(tmp))
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
