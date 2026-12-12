"""`spec/conformance/clients/profile.json` for the adapters: the daemon's `health` is scripted, the check is cut."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from withsay import WithsayError
from withsay.testing import StubServer

PROFILE: list[dict[str, Any]] = json.loads(
    (Path(__file__).resolve().parents[3] / "spec/conformance/clients/profile.json").read_text("utf-8")
)
IDS = [r["id"] for r in PROFILE]


def script(stub: StubServer, row: dict[str, Any]) -> dict[str, Any]:
    """Script `health` and a cut guard from `row`; returns the keyword arguments the caller gave."""
    health = row["health"]
    if "error" in health:
        err = WithsayError(health["error"]["code"], health["error"]["message"])
        stub.on("health", lambda _p: (_ for _ in ()).throw(err))
    else:
        stub.on("health", health)
    stub.witness_extra = {"guard_truncated": True}
    return {} if row["argument"] is None else {"on_incomplete": row["argument"]}


def health_asked(stub: StubServer, row: dict[str, Any]) -> bool:
    """`health` is read once, and not at all when the caller gave `on_incomplete`."""
    return len(stub.ops("health")) == (0 if row["argument"] else 1)
