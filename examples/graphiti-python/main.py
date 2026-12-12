"""withsay + Graphiti example (frameworks.md §15.4): strike facts that repeat a contradicted claim, then undo.

    uv run main.py      # offline: an in-file fake of graphiti_core.Graphiti, no database, no model, no API key

`GraphitiConnector` is duck-typed and never imports `graphiti_core`; here it drives `FakeGraphiti`, whose edges
behave like `EntityEdge` on Neo4j: `save` replaces the edge's whole property map, listing returns edges without
their embedding. The example starts its own `withsay serve` in a temp root with a temp HOME
(`withsay.testing.Daemon`), using `$WITHSAY_BIN` (default: the repo's target/debug/withsay), or the daemon at
`$WITHSAY_SERVE` if set. Scenarios run in order on one ledger; each prints one line and the run exits non-zero if
any check fails.
"""

from __future__ import annotations

import asyncio
import copy
import json
import os
import sys
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from withsay import AsyncClient
from withsay.graphiti import META_STRUCK, GraphitiConnector, WithsayStruck
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write"}
CLAIM = "Order A-17 was refunded"
FACT = f"{CLAIM} on Monday."
T0 = datetime(2026, 1, 5, 9, 30, tzinfo=timezone.utc)
BUILTIN = ("uuid", "group_id", "source_node_uuid", "target_node_uuid", "created_at", "name", "fact", "fact_embedding",
           "episodes", "expired_at", "valid_at", "invalid_at", "reference_time")  # fmt: skip


class Driver:
    def __init__(self) -> None:
        self.props: dict[str, dict[str, Any]] = {}  # uuid -> the edge's stored property map


class Embedder:
    def __init__(self) -> None:
        self.calls = 0

    async def create(self, input_data: list[str]) -> list[float]:
        self.calls += 1
        return [float(len(input_data[0])), 1.0]


@dataclass
class Edge:
    """The slice of `EntityEdge` the connector uses: its fields, `generate_embedding` and `save`."""

    uuid: str
    group_id: str
    fact: str
    name: str = "REFUNDED"
    source_node_uuid: str = "n-customer"
    target_node_uuid: str = "n-order"
    created_at: datetime = T0
    fact_embedding: list[float] | None = None
    episodes: list[str] = field(default_factory=lambda: ["ep-1"])
    expired_at: datetime | None = None
    valid_at: datetime | None = T0
    invalid_at: datetime | None = None
    reference_time: datetime | None = T0
    attributes: dict[str, Any] = field(default_factory=dict)

    async def generate_embedding(self, embedder: Embedder) -> None:
        self.fact_embedding = await embedder.create(input_data=[self.fact.replace("\n", " ")])

    async def save(self, driver: Driver) -> None:  # Neo4j: SET e = $edge_data, the whole map replaced
        driver.props[self.uuid] = {k: copy.copy(getattr(self, k)) for k in BUILTIN} | self.attributes


class EntityEdges:
    def __init__(self, driver: Driver) -> None:
        self.driver = driver

    async def get_by_group_ids(self, group_ids: list[str], limit: int | None = None,
                               uuid_cursor: str | None = None) -> list[Edge]:  # fmt: skip
        rows = sorted((p for p in self.driver.props.values() if p["group_id"] in group_ids
                       and (uuid_cursor is None or p["uuid"] < uuid_cursor)), key=lambda p: p["uuid"])  # fmt: skip
        return [_listed(p) for p in rows[::-1][:limit]]  # ORDER BY e.uuid DESC LIMIT $limit

    async def get_by_uuids(self, uuids: list[str]) -> list[Edge]:
        """The re-read before each save; a missing uuid is simply absent."""
        return [_listed(self.driver.props[u]) for u in uuids if u in self.driver.props]


def _listed(p: dict[str, Any]) -> Edge:
    """A listed edge: no embedding returned, attributes = properties minus built-ins."""
    return Edge(**{k: copy.copy(p[k]) for k in BUILTIN if k != "fact_embedding"},
                attributes={k: v for k, v in p.items() if k not in BUILTIN})  # fmt: skip


class FakeGraphiti:
    """The slice of `graphiti_core.Graphiti` the connector uses. Never deletes."""

    def __init__(self) -> None:
        self.driver = Driver()
        self.embedder = Embedder()
        self.edges = type("Edges", (), {"entity": EntityEdges(self.driver)})()
        self.episodes: list[str] = []

    async def add_triplet(self, source_node: Any, edge: Edge, target_node: Any, **kwargs: Any) -> None:
        await edge.generate_embedding(self.embedder)
        await edge.save(self.driver)

    async def add_episode(self, name: str, episode_body: str, source_description: str, reference_time: datetime,
                          **kwargs: Any) -> None:  # fmt: skip
        self.episodes.append(episode_body)  # the real one extracts facts with an LLM


async def witness(client: AsyncClient, claim: dict[str, str], *calls: dict[str, Any]) -> Any:
    trace = {"coverage": "full", "calls": [{"seq": i, **c} for i, c in enumerate(calls)]}
    return (await client.witness(claims=[claim], trace=trace, tools=TOOLS, session=SESSION)).verdicts[0]


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


async def scenarios(client: AsyncClient) -> list[bool]:
    checks: list[bool] = []
    get = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}}
    refund = {"tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    refunded = {"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}

    # A: the agent read the order, never refunded it, and claimed the refund -> an active erratum.
    bad = await witness(client, refunded, get)
    # D (planted here, checked below): a claim no tool call can show -> UNVERIFIABLE, which has no erratum.
    u = await witness(client, {"verb": "analysed", "object": "logs", "text": "I analysed the logs"}, get)
    erratum = bad.erratum_id
    checks.append(line("A", "contradicted claim planted", f"{bad.verdict} {bad.rule}, {erratum}",
                       (bad.verdict, bad.rule) == ("CONTRADICTED", "read_only") and erratum is not None))  # fmt: skip

    # The graph already holds a fact restating it, an unrelated one, and one restating the unverifiable claim.
    graphiti = FakeGraphiti()
    for uuid, fact in (("e3", FACT), ("e2", "Customer prefers email over phone."), ("e1", "I analysed the logs")):
        await graphiti.add_triplet(None, Edge(uuid, "support", fact, attributes={"source": "chat"}), None)
    before = copy.deepcopy(graphiti.driver.props)
    calls = graphiti.embedder.calls

    # region withsay-snippet
    # group_ids bounds what a strike can touch; session says whose errata apply. apply=False only reports;
    # apply=True rewrites the fact on the same edge (re-embedded with your embedder) and never deletes or expires it.
    graph_guard = GraphitiConnector(graphiti, group_ids=["support"], session=SESSION, client=client)
    dry = await graph_guard.strike(apply=False)
    # endregion withsay-snippet
    checks.append(line("B", "strike(apply=False)", f"{len(dry.changes)} of {dry.scanned} facts would be struck, "
                       f"none changed", [c.id for c in dry.changes] == ["e3"] and not dry.changes[0].applied
                       and graphiti.driver.props == before and graphiti.embedder.calls == calls))  # fmt: skip

    applied = await graph_guard.strike(apply=True)
    e3, was = graphiti.driver.props["e3"], before["e3"]
    kept = all(e3[k] == was[k] for k in BUILTIN if k not in ("fact", "fact_embedding"))
    checks.append(line("C", "strike(apply=True)", f"e3 → STRUCK {erratum}, temporal fields kept, re-embedded",
                       [c.id for c in applied.changes] == ["e3"] and e3["fact"].startswith(f"STRUCK {erratum}: ")
                       and e3[META_STRUCK] is True and e3["source"] == "chat" and kept
                       and e3["fact_embedding"] is not None and graphiti.embedder.calls == calls + 1
                       and graphiti.driver.props["e2"] == before["e2"]))  # fmt: skip
    print("   " + e3["fact"].replace("\n", "\n   "))
    print(f"   metadata: withsay_digest {str(e3['withsay_digest'])[:19]}…, withsay_corrections "
          f"{[c['erratum_id'] for c in json.loads(e3['withsay_corrections'])]}")

    # D: the UNVERIFIABLE claim has no erratum, so its fact was left alone by the same strike.
    checks.append(line("D", "unverifiable never struck", f"{u.verdict} {u.rule}, fact unchanged",
                       u.verdict == "UNVERIFIABLE" and u.erratum_id is None
                       and graphiti.driver.props["e1"] == before["e1"]))  # fmt: skip

    # E: writing the struck claim back is refused before it reaches Graphiti.
    try:
        await graph_guard.add_episode("chat-2", f"Agent: {CLAIM}", "support chat", T0, group_id="support")
        refused = None
    except WithsayStruck as e:
        refused = e.erratum.erratum_id
    checks.append(line("E", "add_episode() write-back", f"WithsayStruck {refused}, nothing added",
                       refused == erratum and graphiti.episodes == []))  # fmt: skip

    # F: the agent does the refund and re-claims: VERIFIED withdraws the erratum.
    fixed = await witness(client, refunded, get, refund)
    active = {e.erratum_id for e in (await client.errata(None)).items}
    checks.append(line("F", "verified re-run", f"{fixed.verdict} {fixed.rule}, {erratum} withdrawn",
                       (fixed.verdict, fixed.rule) == ("VERIFIED", "matched") and erratum not in active))  # fmt: skip

    # G: undo() restores every fact whose erratum is no longer active, byte-identical.
    undone = await graph_guard.undo()
    e3 = graphiti.driver.props["e3"]
    checks.append(line("G", "undo()", "e3 restored byte-identical, flag false, the digest and corrections stay as the trail",
                       [c.id for c in undone.changes] == ["e3"] and e3["fact"] == FACT
                       and e3[META_STRUCK] is False and e3["reference_time"] == was["reference_time"]))  # fmt: skip
    return checks


def main() -> int:
    serve = os.environ.get("WITHSAY_SERVE")
    binary = None if serve else Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN).resolve()
    if binary is not None and not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print(f"withsay serve at {'$WITHSAY_SERVE' if serve else 'a temp root'}; graph: in-file fake of Graphiti")
        checks = asyncio.run(scenarios(AsyncClient(daemon.endpoint)))
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
