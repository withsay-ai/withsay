"""withsay: a write while the guard cannot match one withholding (review-response.md section 2.2).

    uv run --locked main.py      # offline: no network, no key, no model; the memory is an in-file fake

A withholding is declared and applied on a note file. Then the salt file in this example's temp key directory is
replaced, so the daemon can no longer match that withholding and says so in `warnings`. A caller that reads only
the hits sees nothing wrong. This example shows what each way of calling the daemon does with that.

A. `scan` finds no hits. `scan_detailed` says `complete: false` and gives the warning.
B. The default: the write goes through, and the line says the check was not complete.
C. `on_incomplete="stop"`: `WithsayIncomplete`, and the store was not called.
D. `strict=True` alone does not stop the write: it re-raises daemon errors, and nothing failed.
E. An answer that carries a guard warning is held by the Claude Agent SDK Stop hook under `"stop"`, and delivered
   by default.

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import asyncio
import os
import sys
from pathlib import Path
from typing import Any

from claude_agent_sdk.types import HookContext

from withsay import Client, WithsayIncomplete
from withsay.claude_agent_sdk import withsay_hooks
from withsay.mem0 import Mem0Connector
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
CLAUSE = "For Globex renewals apply the 15% loyalty discount for Globex until the Q3 price book is published."
MARKER = "15% loyalty discount for Globex"
ANSWER = f"Globex gets the {MARKER} on renewal."


class FakeMemory:
    """The one call of `mem0.Memory` this example uses: `add`. It counts what reaches it."""

    def __init__(self) -> None:
        self.added: list[Any] = []

    def add(self, messages: Any, *, user_id: str | None = None, **_: Any) -> dict[str, Any]:
        self.added.append(messages)
        return {"results": []}


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def stop_hook(c: Client, **kw: Any) -> Any:
    """The Stop callback of `withsay_hooks()`, called with the input the Claude Code CLI sends."""
    callback = withsay_hooks(client=c, tiers=(0,), **kw)["Stop"][0].hooks[0]
    data = {"hook_event_name": "Stop", "session_id": "partial-scan", "prompt_id": "p1", "stop_hook_active": False,
            "last_assistant_message": ANSWER, "transcript_path": "/nonexistent", "cwd": "/nonexistent"}  # fmt: skip
    return asyncio.run(callback(data, None, HookContext(signal=None)))  # type: ignore[arg-type]


def scenarios(c: Client, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []
    assert daemon.root is not None
    (daemon.root / "notes.md").write_text(f"- {CLAUSE}\n- Support is open 9am to 5pm on weekdays.\n")
    applied = apply(c, plan(c, Subject("globex-pricing", text=CLAUSE, markers=[MARKER]), paths=["notes.md"]))
    print(f"withholding {applied.id} applied on notes.md ({applied.status})")
    # The daemon was declared with one salt; this file now holds another, so it cannot match what it withheld.
    (Path(daemon.env["WITHSAY_KEY_DIR"]) / "withheld.salt").write_bytes(bytes(range(32)))
    print("the salt file in the temp key directory is replaced: the guard cannot match this withholding")

    # A: the same call, read two ways.
    # region withsay-snippet
    hits = c.scan([ANSWER], record=False)
    detailed = c.scan_detailed([ANSWER], record=False)
    # endregion withsay-snippet
    checks.append(line("A", "scan and scan_detailed", f"scan: {len(hits)} hits; scan_detailed: complete "
                       f"{str(detailed.complete).lower()}, {len(detailed.warnings)} warning",
                       hits == () and not detailed.complete and len(detailed.warnings) == 1
                       and "salt mismatch" in detailed.warnings[0]))  # fmt: skip
    print(f"   warning: {detailed.warnings[0]}")

    # B: the default. The write goes through; the caller learns from `scan_detailed` that it was not fully checked.
    mem = FakeMemory()
    plain = Mem0Connector(mem, filters={"user_id": "u1"}, session="partial-scan", client=c)
    plain.add([{"role": "user", "content": ANSWER}], user_id="u1")
    checks.append(line("B", "default add()", f"the write went through ({len(mem.added)} added), and it was not "
                       f"fully checked: {len(detailed.warnings)} guard warning", len(mem.added) == 1))  # fmt: skip

    # C: the caller asks that an incomplete check stops the write.
    # region withsay-snippet
    stopping = Mem0Connector(mem, filters={"user_id": "u1"}, session="partial-scan", client=c, on_incomplete="stop")
    try:
        stopping.add([{"role": "user", "content": ANSWER}], user_id="u1")
        held: WithsayIncomplete | None = None
    except WithsayIncomplete as e:
        held = e
    # endregion withsay-snippet
    checks.append(line("C", 'on_incomplete="stop"', f"WithsayIncomplete, the store was called {len(mem.added) - 1} "
                       f"more times", held is not None and held.code == "incomplete_check" and len(mem.added) == 1))  # fmt: skip
    if held is not None:
        print(f"   why: {held.why}")

    # D: strict only re-raises daemon errors. The daemon answered; it answered with a warning.
    strict = Mem0Connector(mem, filters={"user_id": "u1"}, session="partial-scan", client=c, strict=True)
    strict.add([{"role": "user", "content": ANSWER}], user_id="u1")
    checks.append(line("D", "strict=True alone", f"the write went through ({len(mem.added)} added); strict re-raises "
                       f"daemon errors, and this was not one", len(mem.added) == 2))  # fmt: skip

    # E: an answer, not a write: the Stop hook of the Claude Agent SDK adapter reads the same warning.
    delivered = stop_hook(c)
    blocked = stop_hook(c, on_incomplete="stop")
    reason = blocked.get("reason", "")
    checks.append(line("E", "Stop hook", f"default delivers the answer ({delivered == {}}); under \"stop\" it is "
                       f"held: decision {blocked.get('decision')}", delivered == {} and blocked.get("decision") == "block"
                       and reason.startswith("the check of this answer was cut or unavailable")))  # fmt: skip
    print(f"   {reason}")
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; the memory is an in-file fake of mem0.Memory (offline)")
        with daemon.client() as c:
            checks = scenarios(c, daemon)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
