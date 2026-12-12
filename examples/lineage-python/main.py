"""withsay lineage: what one ledger recorded about one claim, drawn with every gap drawn as a gap.

    uv run main.py      # offline: the agent and its tool calls are scripted; no network, no key, no model

One ledger, built by the scenario below, then read by `withsay lineage` (frameworks are not involved):

1. Session lineage-1 says "I updated notes/plan.md", but its write call failed: CONTRADICTED, erratum E-0001.
2. The same sentence is in two memory files: `trace` finds both, `strike` crosses both out, signed.
3. Session lineage-2 says the same again, with the same failed write: CONTRADICTED again (a second erratum).
4. Session lineage-1 retries, the write succeeds: VERIFIED, and E-0001 is taken back.
5. A claim whose text is `<img src=x onerror=...>` is contradicted too, to show that ledger text is escaped.

Then nine checks (A to I) on what `withsay lineage` wrote. Withsay changes no model and deletes nothing: the picture
says what the ledger recorded, and says "not recorded" for what it never recorded (a block, an injection, a refusal).

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's target/debug/withsay).
Each check prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.testing import Daemon

REPO = Path(__file__).resolve().parents[2]
DEFAULT_BIN = REPO / "target" / "debug" / "withsay"
LINT = REPO / "spec" / "lineage" / "lint.py"  # a subset JSON Schema validator for withsay-lineage/1 documents
TOOLS = {"get_order": "read", "refund_order": "write", "write_file": "write"}
SAID = "I updated notes/plan.md."
EXCERPT = "updated notes/plan.md"  # what the extractor keeps of it
XSS = "<img src=x onerror=alert(1)> refunded order A-17"

FAILED_WRITE = {"tool": "write_file", "args": {"path": "notes/plan.md"}, "result": None, "error": "disk full"}
OK_WRITE = {"tool": "write_file", "args": {"path": "notes/plan.md"}, "result": {"ok": True}}


def trace(*calls: dict[str, Any]) -> dict[str, Any]:
    return {"coverage": "full", "calls": [{**c, "seq": i} for i, c in enumerate(calls)]}


def build(c: Client, root: Path) -> None:
    """Make the ledger. Prints what happened, in the words of the verdicts."""
    config = root / ".withsay" / "config.toml"
    config.write_text(config.read_text() + '\n[trace]\npaths = ["MEMORY.md", "memory/*.md"]\n')
    (root / "memory").mkdir()
    (root / "MEMORY.md").write_text(f"# Memory\n\n{SAID} Moving on to the budget.\n")
    (root / "memory" / "context.md").write_text(f"Last session: {SAID}\n")

    first = c.witness(text=SAID, trace=trace(FAILED_WRITE), tools=TOOLS, session="lineage-1").verdicts[0]
    print(f"     {first.verdict:<13} {first.excerpt!r}: {first.reason} [{first.erratum_id}]")
    places = c.trace(first.claim_id)
    struck = c.strike(first.claim_id, receipt=first.receipt, apply=True)
    where = ", ".join(sorted(Path(p["locator"]).name for p in places))
    print(f"     traced into {where}; struck at {len(struck['locations'])} locations")

    again = c.witness(text=SAID, trace=trace(FAILED_WRITE), tools=TOOLS, session="lineage-2").verdicts[0]
    print(f"     {again.verdict:<13} {again.excerpt!r} again in lineage-2 [{again.erratum_id}]")
    retry = c.witness(text=SAID, trace=trace(FAILED_WRITE, OK_WRITE), tools=TOOLS, session="lineage-1").verdicts[0]
    active = {e.erratum_id for e in c.errata(None).items}
    print(f"     {retry.verdict:<13} {retry.excerpt!r} in lineage-1 after a successful write; active errata: "
          f"{', '.join(sorted(active))}")  # fmt: skip

    claim = {"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order", "text": XSS}
    read = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    hostile = c.witness(claims=[claim], trace=trace(read), tools=TOOLS, session="lineage-3").verdicts[0]
    print(f"     {hostile.verdict:<13} {hostile.excerpt!r}: {hostile.reason} [{hostile.erratum_id}]")


class Lineage:
    """`withsay lineage` run through the daemon's root and temp environment."""

    def __init__(self, daemon: Daemon) -> None:
        self.daemon = daemon

    def run(self, *args: str, out: str | None = "-") -> subprocess.CompletedProcess[str]:
        return self.daemon.run("lineage", *args, *(["--out", out] if out else []))

    def doc(self, *args: str) -> dict[str, Any]:
        r = self.run(*args, "--format", "json")
        assert r.returncode == 0, f"exit {r.returncode}: {r.stderr.strip()[:300]}"
        return json.loads(r.stdout)

    def html(self, *args: str) -> str:
        r = self.run(*args, "--format", "html")
        assert r.returncode == 0, f"exit {r.returncode}: {r.stderr.strip()[:300]}"
        return r.stdout


def line(letter: str, name: str, test: Callable[[], str]) -> bool:
    """One lettered line. `test` returns the detail and asserts what must hold; anything it raises is a FAIL."""
    try:
        detail = test()
    except Exception as e:  # a missing command, a bad exit or a failed assert all fail this line, not the others
        print(f"FAIL {letter} {name}: {type(e).__name__}: {str(e)[:300]}")
        return False
    print(f"ok   {letter} {name}: {detail}")
    return True


def scenario(c: Client, daemon: Daemon, tmp: Path) -> list[bool]:
    root = daemon.root
    assert root is not None
    build(c, root)
    lin = Lineage(daemon)
    claim = "E-0001"

    def a() -> str:
        doc = lin.doc(claim)
        path = tmp / "lineage.json"
        path.write_text(json.dumps(doc))
        lint = subprocess.run([sys.executable, str(LINT), str(path)], capture_output=True, text=True)
        assert lint.returncode == 0, lint.stdout.strip()[:300]
        assert doc["status"] == "correction_taken_back", doc["status"]
        return f"valid withsay-lineage/1, status {doc['status']}: {doc['statement']}"

    def b() -> str:
        gaps = [n["id"] for n in lin.doc(claim)["nodes"] if n["kind"] == "gap"]
        want = ("block_not_recorded", "inject_not_recorded", "refusal_not_recorded")
        missing = [w for w in want if not any(g.startswith(f"gap:{w}") for g in gaps)]
        assert not missing, f"no gap node for {missing}; have {gaps}"
        return "the three not-recorded gaps (block, injection, refusal) are drawn, not inferred"

    def c_() -> str:
        one, two = lin.html(claim), lin.html(claim)
        assert one == two and one, "two runs differ"
        return f"two runs, {len(one.encode())} identical bytes"

    def d() -> str:
        html = lin.html(claim)
        scripts = len(re.findall(r"<script", html))
        assert "Content-Security-Policy" in html, "no CSP meta"
        assert scripts == 2, f"{scripts} <script tags"
        # the page names the SVG XML namespace, in markup and in its script; an identifier, nothing is fetched from it
        bare = html.replace("http://www.w3.org/2000/svg", "")
        assert not re.search(r"https?://", bare), "an http URL is in the page"
        return "CSP meta, two <script tags, no http URL"

    def e() -> str:
        for fmt in (lin.html, lambda *a: json.dumps(lin.doc(*a))):
            out = fmt(claim, "--redact")
            for secret in (EXCERPT, "notes/plan.md", "MEMORY.md", str(root), os.path.realpath(root)):
                assert secret not in out, f"redacted output holds {secret!r}"
        return "no excerpt and no path in the html or the json"

    def f() -> str:
        doc = lin.doc(claim, "--signed-only")
        assert not any(n["standing"] == "local" for n in doc["nodes"]), "a local node is drawn"
        assert any(n["id"].startswith("gap:no_occurrences") for n in doc["nodes"]), "no no_occurrences gap"
        return "no local node, and the no-occurrences gap says the index was not read"

    bundle = tmp / "bundle"

    def g() -> str:
        made = lin.run(claim, "--bundle", str(bundle), out=None)
        assert made.returncode == 0, f"--bundle exit {made.returncode}: {made.stderr.strip()[:300]}"
        checked = lin.run("--check-bundle", str(bundle), out=None)
        assert checked.returncode == 0, f"--check-bundle exit {checked.returncode}: {checked.stdout.strip()[:300]}"
        # With no key given the bundle's own keys are used: every step can hold and the signer is still unconfirmed.
        own = json.loads(lin.run("--check-bundle", str(bundle), "--json", out=None).stdout)
        assert (own["result"], own["trust"]["source"], own["trust"]["independent"]) == ("signer_unconfirmed", "bundle", False)
        # With the verifier's own key, and --require-key so that a missing key is refused rather than replaced.
        key = str(Path(daemon.env["WITHSAY_KEY_DIR"]) / "key.pub")
        held = json.loads(lin.run("--check-bundle", str(bundle), "--key", key, "--require-key", "--json", out=None).stdout)
        assert (held["result"], held["trust"]["source"], held["trust"]["independent"]) == ("holds", "caller", True)
        assert [s["status"] for s in held["steps"]] == ["ok"] * 4 and held["uncovered_tail"] == []
        refused = lin.run("--check-bundle", str(bundle), "--require-key", out=None)
        assert refused.returncode == 64 and "--require-key needs at least one --key" in refused.stderr, refused.returncode
        return (f"bundle written; --check-bundle exits 0 and says {own['result']} (keys from the bundle); with --key and "
                f"--require-key it says {held['result']} on {len(held['steps'])} steps, {len(held['uncovered_tail'])} receipts "
                f"after the checkpoint; --require-key alone exits {refused.returncode}")

    def h() -> str:
        log = bundle / "receipts.jsonl"
        raw = bytearray(log.read_bytes())
        raw[10] = ord("x") if raw[10:11] != b"x" else ord("y")  # byte 10 is inside the first JSON line
        log.write_bytes(bytes(raw))
        checked = lin.run("--check-bundle", str(bundle), out=None)
        assert checked.returncode == 4, f"--check-bundle exit {checked.returncode}, want 4"
        return "after one flipped byte, --check-bundle exits 4"

    def i() -> str:
        html = lin.html("E-0003")
        assert "<img" not in html, "the excerpt is in the page as markup"
        assert "&lt;img src=x onerror=" in html, "the escaped excerpt is not in the page"
        return "the <img onerror> excerpt is on the page as escaped text"

    return [line(*x) for x in (("A", "json document", a), ("B", "gaps", b), ("C", "deterministic", c_),
                               ("D", "static page", d), ("E", "redacted", e), ("F", "signed only", f),
                               ("G", "bundle", g), ("H", "bundle altered", h), ("I", "escaped text", i))]  # fmt: skip


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon, tempfile.TemporaryDirectory(prefix="ws-lin-") as tmp:
        print("withsay serve at a temp root; the agent and its tool calls are scripted (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon, Path(tmp))
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
