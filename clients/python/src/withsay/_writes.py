"""A write tool's text against the active withholdings (frameworks.md §21.10), shared by the adapters. An adapter
calls this after `reasserts` found nothing, as the connectors' `_strike.refuse` asks the same two questions."""

from __future__ import annotations

from typing import Any

from ._proto import ScanResult, WithsayError
from ._strike import astop_on_incomplete, stop_on_incomplete
from .client import AsyncClient, Client, fail_open
from .protected import _call


async def ascan_write(
    client: Client | AsyncClient, text: str, session: str | None, *, withheld: str | None,
    on_incomplete: str | None, strict: bool,
) -> str | None:  # fmt: skip
    """The notice to refuse the write with, never holding its text; None to let it run."""
    if withheld == "off":
        return None
    try:
        outcome: ScanResult | WithsayError = await _call(
            client, "scan_detailed", [text], session=session, site="write_back"
        )
    except WithsayError as e:
        outcome = e
    why = _unchecked(outcome)
    return _notice(outcome, bool(why) and await astop_on_incomplete(client, on_incomplete), why, withheld, strict)


def scan_write(
    client: Any, text: str, session: str | None, *, withheld: str | None, on_incomplete: str | None, strict: bool
) -> str | None:
    """`ascan_write` for a blocking `Client`."""
    if withheld == "off":
        return None
    try:
        outcome: ScanResult | WithsayError = client.scan_detailed([text], session=session, site="write_back")
    except WithsayError as e:
        outcome = e
    why = _unchecked(outcome)
    return _notice(outcome, bool(why) and stop_on_incomplete(client, on_incomplete), why, withheld, strict)


def _unchecked(outcome: ScanResult | WithsayError) -> str:
    """Why the text was not checked in full; empty when it was."""
    if isinstance(outcome, WithsayError):
        return "the daemon cannot scan for withheld content" if outcome.code == "unknown_op" else outcome.code
    return "; ".join(["guard scan was cut"] * outcome.truncated + [f"guard warning: {w}" for w in outcome.warnings])


def _notice(outcome: ScanResult | WithsayError, stop: bool, why: str, withheld: str | None, strict: bool) -> str | None:
    """`"report"` lets a hit through: the daemon has recorded it. An unchecked text is refused under `stop`; else a
    daemon failure fails open, or raises under `strict`, and a daemon without the op has nothing to check."""
    if isinstance(outcome, ScanResult) and outcome.hits and withheld != "report":
        ids = ", ".join(dict.fromkeys(h.id for h in outcome.hits))
        return f"withsay: this text repeats content the operator withheld ({ids}); it was not written"
    if stop:
        return f"withsay: the check of this write was cut or unavailable ({why}); it was not written"
    if isinstance(outcome, WithsayError) and outcome.code != "unknown_op":
        fail_open(outcome, strict=strict)
    return None
