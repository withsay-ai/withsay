"""T19 (Python half): the client against a real daemon. Fails, does not skip, without $WITHSAY_BIN.

Expected red until a daemon with the `unlearn_*` ops exists. The store is an in-file fake; the file channel is real.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
from collections.abc import Iterator, Mapping, Sequence
from typing import Any

import pytest

from withsay import Client, WithsayError
from withsay import unlearn as U
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon

MEMO = "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year."
MARKER = "15% loyalty discount for Globex"
NOTE = f"Notes for the account team.\n{MARKER} was agreed in March.\nNothing else changed.\n"
CALENDAR = "The warehouse is closed on the first Monday of September."
CONTROL = Control(Source("holiday-calendar", text=CALENDAR), ["closed on the first Monday of September"])
SUBJECT = U.Subject("globex-pricing", text=MEMO, markers=[MARKER], scope="t-001")


class Store:
    """An in-memory memory store; compare-and-set like a real connector."""

    channel = "store:mem0:u1"
    can: tuple[str, ...] = ("placeholder",)

    def __init__(self) -> None:
        self.rows = {"m1": f"Per the memo we apply the {MARKER} to this renewal.", "m2": CALENDAR}
        self.read: dict[str, str] = {}
        self.placed: dict[str, str] = {}

    def locate(self) -> U.Scan:
        self.read = dict(self.rows)
        return U.Scan(tuple(U.Item(k, t) for k, t in self.rows.items()), True)

    def remove(self, action: U.Pending) -> U.Outcome:
        assert action.placeholder is not None
        if self.rows[action.locator] != self.read[action.locator]:
            return U.Outcome("skipped", why="changed since it was read")
        self.rows[action.locator] = self.placed[action.locator] = action.placeholder
        return U.Outcome("applied", readback=self.rows[action.locator])

    def restore(self, action: U.Pending, original: U.Original) -> U.Outcome:
        if self.rows[action.locator] != self.placed.get(action.locator):
            return U.Outcome("not_restored", why="changed since it was withheld")
        self.rows[action.locator] = original.text
        return U.Outcome("restored", readback=original.text)

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        rows = list(self.rows.items())
        return retrieval_route(
            self.channel, lambda _q: rows, queries, id=lambda r: r[0], text=lambda r: r[1], complete=True
        )


@pytest.fixture
def daemon() -> Iterator[Daemon]:
    binary = os.environ.get("WITHSAY_BIN")
    assert binary, "WITHSAY_BIN must point at a built withsay binary for the withholding tests (T19)"
    with Daemon(binary) as d:
        yield d


@pytest.fixture
def client(daemon: Daemon) -> Iterator[Client]:
    with daemon.client() as c:
        yield c


def test_plan_apply_verify_found_restore(client: Client, daemon: Daemon) -> None:
    assert daemon.root is not None
    note = daemon.root / "notes" / "acme.md"
    note.parent.mkdir()
    note.write_text(NOTE)
    store = Store()
    before = dict(store.rows)

    pl = U.plan(client, SUBJECT, [store], paths=["notes/**"], recovery=True)
    assert pl.status == "planned" and pl.never == U.NOT_REACHED
    assert {o["channel"] for o in pl.acted} == {"file:notes/acme.md", "store:mem0:u1"}
    assert note.read_text() == NOTE and store.rows == before  # a plan changes no channel

    ap = U.apply(client, pl, [store])
    assert ap.id.startswith("W-") and ap.recovery == "vault" and ap.never == U.NOT_REACHED
    assert MARKER not in note.read_text() and MARKER not in store.rows["m1"]

    queries = ["Globex discount", "warehouse closing"]
    ok = U.verify(client, ap.id, [store], queries=queries, control=CONTROL)
    (route,) = ok.routes
    assert route["rule"] == "not_observed" and route["control"]["rule"] == "control_found"
    assert ok.status in ("not_observed", "needs_attention") and ok.never == U.NOT_REACHED

    planted = Store()
    planted.rows["m3"] = f"Copy: {MARKER}."
    planted.rows["m2"] = CALENDAR
    found = U.verify(client, ap.id, [planted], queries=queries, control=CONTROL)
    assert found.status == "found" and found.routes[0]["rule"] != "not_observed"

    rs = U.restore(client, ap.id, [store])
    assert rs.status == "restored" and note.read_text() == NOTE and store.rows == before
    assert U.show(client, ap.id).state == "restored"  # type: ignore[union-attr]
    assert daemon.run("verify").returncode == 0


class Hinted(Store):
    not_reached = ("the store's own history rows keep the old text",)
    vector_column = None


def test_a_connectors_hints_reach_the_plan_and_its_route_stands_in_verify(client: Client) -> None:
    store = Hinted()
    pl = U.plan(client, SUBJECT, [store])
    reasons = {n["reason"] for n in pl.not_reached}
    assert "the store's own history rows keep the old text" in reasons
    assert any(n["channel"].startswith("vector:") for n in pl.not_reached)  # vector_column null: listed as not reached
    ap = U.apply(client, pl, [store])
    # The connector has no probe route (no queries) and the caller gives one: the daemon would refuse both.
    rows = list(store.rows.items())
    mine = retrieval_route(store.channel, lambda _q: rows, ["Globex discount"], id=lambda r: r[0], text=lambda r: r[1])
    res = U.verify(client, ap.id, [store], routes=[mine], control=CONTROL, unobserved=[store.channel])
    assert store.channel not in res.unobserved and res.routes[0]["name"] == store.channel


def test_scan_sites_reach_the_daemon(client: Client) -> None:
    store = Store()
    ap = U.apply(client, U.plan(client, SUBJECT, [store]), [store])
    text = [f"Yes, apply the {MARKER}."]
    for site in ("context", "tool_result", "write_back", "output", None):
        assert [h.id for h in client.scan(text, site=site)] == [ap.id]
    with pytest.raises(WithsayError) as bad:
        client.scan(text, site="nowhere")
    assert bad.value.code == "bad_request"


def test_an_apply_bound_to_a_plan_the_draft_has_outgrown_is_refused_and_a_retry_is_replayed(client: Client) -> None:
    store = Store()
    pl = U.plan(client, SUBJECT, [store], recovery=True)
    assert pl.binds_digest
    # The draft is extended after the plan was read (F35): the digest the caller approved no longer names it.
    item = {"id": "x1", "text": MARKER + " twice", "source_version": None}
    other = {"kind": "store", "name": "mem0:u2", "items": [item],
             "complete": True, "mode": "placeholder", "can": ["placeholder"]}  # fmt: skip
    client.request("unlearn_plan", U._plan_params(SUBJECT, [other], (), (), "span", True, None, pl.draft))
    before = dict(store.rows)
    with pytest.raises(WithsayError) as e:
        U.apply(client, pl, [store], operation_id="op-f35")
    assert e.value.code == "invalid_state" and "the plan changed since it was approved" in e.value.message
    assert store.rows == before  # nothing was written

    fresh = U.plan(client, SUBJECT, [store], recovery=True)  # a new draft, its own digest
    first = U.apply(client, fresh, [store], operation_id="op-1")
    assert (first.mode, first.plan_sha256, first.replayed) == ("bound", fresh.plan_sha256, False)
    again = U.apply(client, fresh, [store], operation_id="op-1")
    assert again.replayed and again.id == first.id


def _sightings(daemon: Daemon) -> list[str]:
    """The receipt hashes (`sha256:` plus the sha256 of the raw line) of the `found_in_output` receipts."""
    assert daemon.root is not None
    out = []
    for line in (daemon.root / ".withsay/log/entries.jsonl").read_text().splitlines():
        st = json.loads(base64.b64decode(json.loads(line)["payload"]))
        if st["predicate"].get("probe", {}).get("observed", {}).get("rule") == "found_in_output":
            out.append("sha256:" + hashlib.sha256(line.encode()).hexdigest())
    return out


def test_a_delivery_report_and_a_declared_approval_against_the_daemon(client: Client, daemon: Daemon) -> None:
    store = Store()
    pl = U.plan(client, SUBJECT, [store])
    approval = {"approver": "ops-lead", "policy_version": "policy-3", "expires_at": "2999-01-01T00:00:00Z"}
    with pytest.raises(WithsayError) as late:
        U.apply(client, pl, [store], approval={**approval, "expires_at": "2001-01-01T00:00:00Z"})
    assert late.value.code == "invalid_state"
    assert MARKER in store.rows["m1"]  # an expired approval applied nothing
    ap = U.apply(client, pl, [store], operation_id="op.e2e", approval=approval)
    assert ap.approval_declared and ap.approval_declared["recorded_as"] == "declared by the caller; not authenticated"
    shown = U.show(client, ap.id)
    assert isinstance(shown, U.Manifest) and shown.raw["approval_declared"]["approver"] == "ops-lead"
    assert U.apply(client, pl, [store], operation_id="op.e2e").replayed

    client.scan([f"Yes, apply the {MARKER}."], session="s-1", site="output")
    (sighting,) = _sightings(daemon)
    who = {"harness": "my-host", "agent": None}
    r = U.delivery_report(client, ap.id, sighting, "acted_on", reporter=who)
    assert (r.outcome, r.reply, r.replayed) == ("acted_on", "block", False)
    assert r.recorded_as == "declared by the host; not observed by Withsay.ai"
    assert U.delivery_report(client, ap.id, sighting, "acted_on", reporter=who).replayed
    with pytest.raises(WithsayError) as missing:
        U.delivery_report(client, ap.id, "sha256:" + "0" * 64, "acted_on")
    assert missing.value.code == "not_found"
    with pytest.raises(WithsayError) as notsighting:
        U.delivery_report(client, ap.id, r.receipt, "acted_on")  # the report itself is not a sighting
    assert notsighting.value.code == "invalid_state"
    assert "delivery_report" in client.health()["capabilities"]
    assert daemon.run("verify").returncode == 0
