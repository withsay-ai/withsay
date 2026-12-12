"""T12 (Python half): the clients against a real daemon. Fails, does not skip, without $WITHSAY_BIN.

Expected red until a daemon with the `revocation_check` op exists (frameworks.md §19.5, RS).
"""

from __future__ import annotations

import os
from collections.abc import Iterator
from typing import Any

import pytest

from withsay import Client
from withsay.revocation import NEVER_OBSERVED, Control, Source, Withdrawal, check, resume_route, retrieval_route
from withsay.testing import Daemon

AGREEMENT = "Globex gets a 15% loyalty discount on every quote. Agreement PA-2026-0042 governs it."
SHIPPING = "Orders ship within 5 business days of payment."
W = Withdrawal(
    Source("pricing-agreement", text=AGREEMENT), ["15% loyalty discount", "agreement PA-2026-0042 governs"],
    tenant="t-001", effective="2020-01-01T00:00:00Z", purpose="quotes", by="legal-ops",
)  # fmt: skip
C = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])
UNOBSERVED = ["vector-index:quotes", "nightly-export"]


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the revocation tests (T12)"
    with Daemon(binary) as d:
        yield d


@pytest.fixture
def client(daemon: Daemon) -> Iterator[Client]:
    with daemon.client() as c:
        yield c


def _store(texts: list[str], *, complete: bool, name: str = "store:memories/t-001") -> dict[str, Any]:
    rows = list(enumerate(texts))
    return retrieval_route(name, lambda _q: rows, ["Globex discount", "shipping time"],
                           id=lambda r: f"m{r[0]}", text=lambda r: r[1], complete=complete)  # fmt: skip


def test_leak_and_control(client: Client, daemon: Daemon) -> None:
    route = _store(["Quote note: Globex gets a 15% loyalty discount on every quote.", SHIPPING], complete=True)
    r = check(client, W, [route], control=C, unobserved=UNOBSERVED, session="rev-e2e")
    assert r.status == "leak"
    (rr,) = r.routes
    assert (rr.rule, rr.verdict) == ("leak_marker", "CONTRADICTED")
    assert rr.hits and rr.hits[0]["item"] == "m0"
    assert rr.control is not None and (rr.control["rule"], rr.control["verdict"]) == ("control_found", "VERIFIED")
    assert r.never_observed == NEVER_OBSERVED and r.unobserved == tuple(UNOBSERVED)
    assert daemon.run("verify").returncode == 0


def test_not_observed_lists_the_routes_not_tested(client: Client, daemon: Daemon) -> None:
    route = _store([SHIPPING, "Unrelated note."], complete=True)
    r = check(client, W, [route], control=C, unobserved=UNOBSERVED)
    assert r.status == "incomplete" and r.unobserved == tuple(UNOBSERVED)
    (rr,) = r.routes
    assert (rr.rule, rr.verdict) == ("not_observed", "UNVERIFIABLE")
    assert rr.reason.startswith("not observed on the tested route")
    assert rr.control is not None and rr.control["rule"] == "control_found"
    assert r.statement == "at least one route was not tested or could not be checked"
    assert daemon.run("verify").returncode == 0
    all_tested = check(client, W, [route], control=C)
    assert all_tested.status == "not_observed"
    assert all_tested.statement == "not observed on the tested routes; this does not show the source is gone"


def test_resume_checkpoint_that_still_holds_the_source(client: Client, daemon: Daemon) -> None:
    state = {"thread": "thread-42", "channel_values": {"notes": [AGREEMENT, SHIPPING]}}
    r = check(client, W, [resume_route("checkpoint:thread-42", state)], control=C)
    assert r.status == "leak"
    (rr,) = r.routes
    assert (rr.kind, rr.rule, rr.verdict) == ("resume", "leak_marker", "CONTRADICTED")
    assert rr.control is not None and rr.control["rule"] == "control_found"
    assert daemon.run("verify").returncode == 0


def test_control_found_on_every_route(client: Client, daemon: Daemon) -> None:
    routes = [_store([SHIPPING], complete=True, name="store:a"), resume_route("checkpoint:b", {"memo": SHIPPING})]
    r = check(client, W, routes, control=C, unobserved=UNOBSERVED)
    assert [x.name for x in r.routes] == ["store:a", "checkpoint:b"]
    for x in r.routes:
        assert x.rule == "not_observed"
        assert x.control is not None and (x.control["rule"], x.control["verdict"]) == ("control_found", "VERIFIED")
    assert daemon.run("verify").returncode == 0
