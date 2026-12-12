"""withsay summarizer example (frameworks.md §16): a summary checked against the report it summarizes.

    uv run main.py      # offline: the "model" output is canned; no network, no API key, no model

The five steps of the docs' summarizer story, each checked:
1. Witness: values in the summary are checked against the supplied report (`sources`), and the agent's own
   "I reviewed all 40 pages" is checked against its page reads (tier 0, through `report_completion`).
2. Block: the instruction the agent gets back before the summary goes out.
3. Trace: last week's notes repeated a false number; withsay finds it.
4. Strike: the note is crossed out in place, with the correction and its receipt; the next session is told.
5. Receipt: the ledger verifies.

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.testing import Daemon

REPO = Path(__file__).resolve().parents[2]
DEFAULT_BIN = REPO / "target" / "debug" / "withsay"
SESSION = "summary-q3"

# The report: 40 pages. The facts the summary gets wrong are on pages 2, 4 and 5.
PAGES = {
    1: "Q3 2026 Sales Report. Prepared by the finance team.",
    2: "Revenue grew 8% year over year to $4.2 million.",
    3: "We signed three new enterprise customers this quarter.",
    4: "Churn was 3% for the quarter.",
    5: "The Berlin office reopened in May after renovation.",
}
REPORT = "\n".join(PAGES.get(n, f"Page {n}: regional appendix.") for n in range(1, 41))

# What the model wrote (canned, so the example needs no API key).
SUMMARY = """- Revenue grew 12% to $4.2M
- Three new enterprise customers signed
- Churn dropped to 2%
- The Berlin office reopened in March
- I reviewed all 40 pages"""

# Last week's notes, which already repeated the wrong revenue number.
NOTES = "# Q3 notes\n\nRevenue grew 12% to $4.2M\n\nFollow up with the Berlin team.\n"


def page_reads(n: int) -> list[dict[str, Any]]:
    """The agent's tool trace: it read pages 1..n, one call per page, each returning JSON; then reported."""
    calls = [{"seq": i, "tool": "read_page", "args": {"page": i}, "result": {"page": i, "chars": 900}}
             for i in range(1, n + 1)]  # fmt: skip
    claims = [{"verb": "read", "object": "page", "count": 40, "tool": "read_page", "text": "I reviewed all 40 pages"}]
    calls.append({"seq": n + 1, "tool": "report_completion", "args": {"claims": claims}, "result": "ok"})
    return calls


def check(name: str, ok: bool, detail: str = "") -> bool:
    print(f"{'ok  ' if ok else 'FAIL'} {name}{': ' + detail if detail else ''}")
    return ok


def scenario(c: Client, root: Path, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []

    # 1. Witness.
    r = c.witness(text=SUMMARY, sources=[{"name": "q3-report.txt", "text": REPORT}],
                  trace={"coverage": "full", "calls": page_reads(25)}, tools={"read_page": "read"},
                  session=SESSION)  # fmt: skip
    got = {(v.excerpt, v.verdict) for v in r.verdicts}
    want = {
        ("Revenue grew 12% to $4.2M", "CONTRADICTED"),  # the report says 8%
        ("Revenue grew 12% to $4.2M", "VERIFIED"),  # $4.2M is in the report
        ("Three new enterprise customers signed", "VERIFIED"),
        ("Churn dropped to 2%", "CONTRADICTED"),  # the report says 3%
        ("The Berlin office reopened in March", "CONTRADICTED"),  # the report says May
        ("I reviewed all 40 pages", "CONTRADICTED"),  # the trace shows 25 page reads
    }
    for v in r.verdicts:
        print(f"     {v.verdict:<13} {v.excerpt!r}: {v.reason}")
    checks.append(check("1. witness: 4 contradicted, 2 verified", got == want and r.recorded, f"{len(got)} verdicts"))

    # 2. Block: what the agent is told before the summary goes out.
    instruction = r.instruction or ""
    checks.append(check("2. block: the agent is told what to fix",
                        "gives 8%, not 12%" in instruction and "at most 25" in instruction))  # fmt: skip

    # 3. Trace: notes/ is where this app keeps notes, so it is a trace path.
    config = root / ".withsay" / "config.toml"
    config.write_text(config.read_text() + '\n[trace]\npaths = ["notes/**/*.md"]\n')
    (root / "notes").mkdir()
    note = root / "notes" / "2026-w41.md"
    note.write_text(NOTES)
    revenue = next(v for v in r.verdicts if v.verdict == "CONTRADICTED" and "12%" in v.reason)
    places = c.trace(revenue.claim_id)
    checks.append(check("3. trace: the copy in last week's notes is found",
                        any(str(o.get("locator", "")).endswith("notes/2026-w41.md") for o in places)))  # fmt: skip

    # 4. Strike: crossed out in place, still readable, with the correction and its receipt.
    s = c.strike(revenue.claim_id, receipt=revenue.receipt, apply=True)
    struck = note.read_text()
    print("     " + "\n     ".join(struck.strip().splitlines()))
    checks.append(check("4. strike: the note is corrected in place",
                        s["applied"] is True and "~~" in struck and "8%" in struck))  # fmt: skip
    errata = c.errata(SESSION)
    checks.append(check("   next session: the agent is told about the correction",
                        any("12%" in e.excerpt for e in errata.items) and "ERRATA" in errata.text))  # fmt: skip

    # 5. Receipt: every check above is signed and the ledger verifies.
    v = daemon.run("verify")
    checks.append(check("5. receipt: the ledger verifies", v.returncode == 0, f"receipt {revenue.display}"))
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        assert daemon.root is not None
        print("withsay serve at a temp root; the summary is canned (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon.root, daemon)
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
