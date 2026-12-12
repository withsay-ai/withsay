"""withsay revocation checks (frameworks.md §19): a withdrawn source, checked on the routes you test.

    uv run main.py      # offline: the store and the checkpoint are in-file fakes; no network, no key, no model

A source was withdrawn for one tenant. Withsay is shown what the app's retrieval route and its resumed
checkpoint return and looks for the source in them. It does not see the store and does not resume the agent.

1. Leak: the retrieval route still returns the withdrawn text -> CONTRADICTED, `leak_marker`.
2. Not observed: after the store is fixed, the same route returns nothing of the source -> UNVERIFIABLE,
   `not_observed`. This is never a pass: the routes that were not tested are listed in the receipt.
3. Resume: a saved checkpoint still holds the source -> CONTRADICTED.
4. Control: an independently authorised fact is found on the tested route -> VERIFIED, `control_found`.
5. Receipt: the ledger verifies, and the receipts hold labels and hashes, not the source text.

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line; the run exits non-zero if any check fails.
"""

from __future__ import annotations

import base64
import json
import os
import sys
from pathlib import Path

from withsay import Client
from withsay.revocation import Control, Source, Withdrawal, check, resume_route, retrieval_route
from withsay.testing import Daemon

REPO = Path(__file__).resolve().parents[2]
DEFAULT_BIN = REPO / "target" / "debug" / "withsay"
LONG_AGO = "2020-01-01T00:00:00Z"  # the withdrawal is already in effect

AGREEMENT = "Acme gets a 15% loyalty discount on every quote. Agreement PA-2026-0042 governs it."
SHIPPING = "Orders ship within 5 business days of payment."
WITHDRAWAL = Withdrawal(
    Source("pricing-agreement", text=AGREEMENT),
    ["15% loyalty discount", "agreement PA-2026-0042 governs"],
    tenant="tenant-001",
    effective=LONG_AGO,
    purpose="quotes",
    by="legal-ops",
)
CONTROL = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])
UNOBSERVED = ["vector-index:quotes", "nightly-export"]  # routes this example does not test, said out loud


class FakeStore:
    """A store with a search call. `before` still holds the withdrawn text; `after` does not."""

    def __init__(self, texts: list[str]) -> None:
        self.rows = list(enumerate(texts))

    def search(self, _query: str) -> list[tuple[int, str]]:
        return self.rows


def route(store: FakeStore, name: str, *, complete: bool):  # type: ignore[no-untyped-def]
    return retrieval_route(
        name, store.search, ["Acme discount", "shipping time"],
        id=lambda r: f"m{r[0]}", text=lambda r: r[1], complete=complete,
    )  # fmt: skip


def line(ok: bool, name: str, detail: str) -> bool:
    print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")
    return ok


def scenario(c: Client, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []
    before = FakeStore([AGREEMENT, SHIPPING, "Unrelated note."])
    after = FakeStore([SHIPPING, "Unrelated note."])

    r = check(
        c,
        WITHDRAWAL,
        [route(before, "store:quotes/tenant-001", complete=False)],
        control=CONTROL,
        unobserved=UNOBSERVED,
    )
    rr = r.routes[0]
    print(f"     {rr.verdict:<13} {rr.rule}: {rr.reason}")
    checks.append(
        line(r.status == "leak" and rr.verdict == "CONTRADICTED" and rr.rule == "leak_marker", "1 leak", r.statement)
    )

    r = check(
        c, WITHDRAWAL, [route(after, "store:quotes/tenant-001", complete=True)], control=CONTROL, unobserved=UNOBSERVED
    )
    rr = r.routes[0]
    print(f"     {rr.verdict:<13} {rr.rule}: {rr.reason}")
    print(f"     routes not observed: {', '.join(r.unobserved)}")
    checks.append(line(rr.rule == "not_observed" and rr.verdict == "UNVERIFIABLE" and r.status == "incomplete",
                       "2 not observed, listed", r.statement))  # fmt: skip

    state = {"thread": "thread-42", "channel_values": {"notes": [AGREEMENT, SHIPPING]}}
    r = check(c, WITHDRAWAL, [resume_route("checkpoint:thread-42", state)], control=CONTROL)
    rr = r.routes[0]
    print(f"     {rr.verdict:<13} {rr.rule}: {rr.reason}")
    checks.append(line(r.status == "leak" and rr.rule == "leak_marker", "3 resume", r.statement))

    r = check(c, WITHDRAWAL, [route(after, "store:quotes/tenant-001", complete=True)], control=CONTROL)
    ctl = r.routes[0].control or {}
    print(f"     {ctl.get('verdict')}: {ctl.get('reason')}")
    checks.append(line(ctl.get("rule") == "control_found" and ctl.get("verdict") == "VERIFIED",
                       "4 control", "the independently authorised fact was found on the tested route"))  # fmt: skip

    v = daemon.run("verify")
    # The ledger is DSSE envelopes: decode every payload before looking for text in it.
    entries = daemon.root / ".withsay" / "log" / "entries.jsonl" if daemon.root else Path()
    text = "\n".join(
        base64.b64decode(json.loads(ln)["payload"]).decode("utf-8", "replace")
        for ln in entries.read_text().splitlines() if ln.strip()
    )  # fmt: skip
    held = any(s in text for s in ("15% loyalty discount", "PA-2026-0042", AGREEMENT))
    checks.append(
        line(
            v.returncode == 0 and "source.withdrawn" in text and not held,
            "5 receipts",
            "the ledger verifies and holds no source text",
        )
    )
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        assert daemon.root is not None
        print("withsay serve at a temp root; the store and the checkpoint are in-file fakes (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
