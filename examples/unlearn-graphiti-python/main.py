"""withsay unlearn on a Graphiti graph (docs/design/unlearn.md sections 10.2 and 13): withhold an edge fact, restore.

    uv run main.py      # offline: an in-file fake of graphiti_core.Graphiti, no database, no model, no API key

`GraphitiConnector` is duck-typed and never imports `graphiti_core`; here it drives `FakeGraphiti`, whose edges behave
like `EntityEdge` on Neo4j. Withholding rewrites the `fact` of one edge to a placeholder and re-embeds it with the
caller's embedder, on the same edge, and keeps the original in a vault outside the repository. The episode that
states the same fact is another channel: the connector does not touch it, and the example says so, then finds it once
a route over the episodes is given to `verify`.

Withsay acts on the edge facts the connector is given. It cannot change model weights, and the example says so.
The example starts its own `withsay serve` in a temp root with a temp HOME (`withsay.testing.Daemon`). Every line
printed below is a check; the run exits 1 if one fails.
"""

from __future__ import annotations

import asyncio
import copy
import os
import sys
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from withsay import AsyncClient
from withsay import unlearn as U
from withsay.graphiti import META_WITHHELD, GraphitiConnector, WithsayStruck
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
FACT = "The 15% loyalty discount for Globex applies to every renewal this year."
MARKER = "15% loyalty discount for Globex"
SHIPPING = "Orders ship within 5 business days of payment."
EPISODE = f"Sales email, Monday: {FACT} Please apply it to the March renewal."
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
        return [float(len(input_data[0])), 1.0]  # deterministic, so a restored fact has its old vector back


@dataclass
class Edge:
    """The slice of `EntityEdge` the connector uses: its fields, `generate_embedding` and `save`."""

    uuid: str
    group_id: str
    fact: str
    name: str = "AGREED"
    source_node_uuid: str = "n-customer"
    target_node_uuid: str = "n-terms"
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


def listed(p: dict[str, Any]) -> Edge:
    """A listed edge: no embedding returned, attributes = properties minus built-ins."""
    return Edge(**{k: copy.copy(p[k]) for k in BUILTIN if k != "fact_embedding"},
                attributes={k: v for k, v in p.items() if k not in BUILTIN})  # fmt: skip


class EntityEdges:
    def __init__(self, driver: Driver) -> None:
        self.driver = driver

    async def get_by_group_ids(self, group_ids: list[str], limit: int | None = None,
                               uuid_cursor: str | None = None) -> list[Edge]:  # fmt: skip
        rows = sorted((p for p in self.driver.props.values() if p["group_id"] in group_ids
                       and (uuid_cursor is None or p["uuid"] < uuid_cursor)), key=lambda p: p["uuid"])  # fmt: skip
        return [listed(p) for p in rows[::-1][:limit]]  # ORDER BY e.uuid DESC LIMIT $limit

    async def get_by_uuids(self, uuids: list[str]) -> list[Edge]:
        return [listed(self.driver.props[u]) for u in uuids if u in self.driver.props]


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

    async def search(self, query: str, group_ids: list[str] | None = None, num_results: int = 2) -> list[Edge]:
        """A top-k search by shared words: a result list that can never be vouched complete."""
        words = {w.lower() for w in query.split()}
        rows = [p for p in self.driver.props.values() if p["group_id"] in (group_ids or [])]
        rows.sort(key=lambda p: (-len(words & {w.lower().strip(".%") for w in p["fact"].split()}), p["uuid"]))
        return [listed(p) for p in rows[:num_results]]


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


async def scenarios(daemon: Daemon, client: AsyncClient) -> list[bool]:
    assert daemon.root is not None
    checks: list[bool] = []
    graphiti = FakeGraphiti()
    for uuid, fact in (("e3", FACT), ("e2", "Globex renews in March."), ("e1", SHIPPING)):
        await graphiti.add_triplet(None, Edge(uuid, "support", fact, attributes={"source": "chat"}), None)
    await graphiti.add_episode("sales-email", EPISODE, "email", T0, group_id="support")
    before = copy.deepcopy(graphiti.driver.props)
    embeds = graphiti.embedder.calls
    print("withsay acts on the edge facts the connector is given. It cannot change model weights.")

    # region withsay-snippet
    # `name` is the channel (`store:graphiti:support`); `search` is the caller's own retrieval, used by verify.
    graph = GraphitiConnector(graphiti, group_ids=["support"], session=None, client=client, name="graphiti:support")
    subject = U.Subject("globex-discount", text=FACT, markers=[MARKER])
    plan = await U.aplan(client, subject, [graph], recovery=True)
    # endregion withsay-snippet
    history = sorted({n["channel"] for n in plan.not_reached})  # the connector lists the graph's history as not reached
    checks.append(line("A", "plan", f"{len(plan.acted)} edge would be withheld ({plan.acted[0]['locator']}), "
                       f"{len(plan.never)} listed as not reached, {len(plan.not_reached)} history items listed "
                       f"under {', '.join(history)}, nothing written",
                       [o["locator"] for o in plan.acted] == ["e3"] and plan.never == U.NOT_REACHED
                       and history == ["history:graphiti:support:history"]
                       and graphiti.driver.props == before and graphiti.embedder.calls == embeds))  # fmt: skip
    weights = "trained or fine-tuned model weights"
    checks.append(line("W", "weights", f"'{weights}' is listed", plan.never[0] == weights))

    applied = await U.aapply(client, plan, [graph])
    wid = applied.id
    e3, was = graphiti.driver.props["e3"], before["e3"]
    kept = all(e3[k] == was[k] for k in BUILTIN if k not in ("fact", "fact_embedding"))
    placeholder = f"[withheld {wid} #"
    checks.append(line("B", "apply", f"{wid} {applied.status}, e3 → placeholder, re-embedded once, "
                       "other edges untouched",
                       applied.status == "applied" and e3["fact"].startswith(placeholder) and MARKER not in e3["fact"]
                       and e3[META_WITHHELD] and e3["source"] == "chat" and kept
                       and graphiti.embedder.calls == embeds + 1
                       and all(graphiti.driver.props[u] == before[u] for u in ("e1", "e2"))))  # fmt: skip
    daemon.run("export", "--out", str(daemon.root.parent / "export.jsonl"), check=True)
    export = daemon.root.parent / "export.jsonl"
    raw = (daemon.root / ".withsay" / "log" / "entries.jsonl").read_text() + export.read_text()
    checks.append(line("B", "receipts", "hold no subject text", "subject.withholding" in raw and MARKER not in raw))

    # C: what the next run retrieves from the graph.
    context = " ".join(e.fact for e in await graphiti.search("Globex discount", group_ids=["support"], num_results=3))
    checks.append(line("C", "next retrieval", f"the model's context holds the placeholder, not the fact: {context!r}",
                       placeholder in context and MARKER not in context))  # fmt: skip

    # E: the whole scope listed again, searched for the subject, with a control fact on the same route. The scan
    # reports it was complete, so this example vouches for the route; the connector's own top-k search cannot.
    # The route carries the connector's channel name, so verify takes it in place of the connector's own probe. The
    # plan listed the graph's history as not reached, and nothing here reads it, so the status is needs_attention even
    # though the route found nothing and the control was found: a route cannot clear a channel it did not read.
    control = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])
    scan = await graph.locate()
    full = retrieval_route(graph.channel, lambda _q: scan.items, ["Globex discount"], id=lambda i: i.id,
                           text=lambda i: i.text, complete=scan.complete)
    ok = await U.averify(client, wid, [graph], routes=[full], control=control)
    rules = sorted({r["rule"] for r in ok.routes})
    control_rules = {r["control"]["rule"] for r in ok.routes}
    checks.append(line("E", "verify", f"{ok.status}, route rules: {', '.join(rules)}, control {', '.join(control_rules)}; "
                       f"sightings since: {ok.sightings}; the plan listed {', '.join(history)} as not reached",
                       ok.status == "needs_attention" and rules == ["not_observed"] and control_rules == {"control_found"}
                       and ok.sightings == 0 and not ok.unobserved
                       and ok.raw["reasons"] == ["2 channels found and not reached"]))  # fmt: skip
    print("   " + ok.statement)
    # The daemon counts the plan's not-reached entries here: the history channel holds two entries, so it says 2.
    print("   why: " + "; ".join(ok.raw["reasons"]))
    via_search = await U.averify(client, wid, [graph], queries=["Globex discount"], control=control)
    checks.append(line("E", "verify through the connector's top-k search", f"{via_search.status}: a top-k result list "
                       "is not vouched complete", via_search.status in ("incomplete", "needs_attention")))  # fmt: skip

    # D: the fact written back is refused before it reaches the graph.
    try:
        await graph.add_episode("chat-2", f"Agent: {FACT}", "support chat", T0, group_id="support")
        refused = None
    except WithsayStruck as e:
        refused = e.withheld_id
    checks.append(line("L", "write-back through add_episode", f"WithsayStruck {refused}, nothing added",
                       refused == wid and graphiti.episodes == [EPISODE]))  # fmt: skip

    # S: the refusal above is a sighting of the subject; verify now says so instead of not observed.
    after = await U.averify(client, wid, [graph], routes=[full], control=control)
    checks.append(line("S", "verify after the write-back", f"{after.status}, sightings since the declaration: "
                       f"{after.sightings}", after.status == "needs_attention" and after.sightings == 1
                       and "1 guard sighting since the last complete check" in after.raw["reasons"]))  # fmt: skip

    # F: the episode states the fact and is another channel. The connector does not reach it: it is listed, and it
    # is found once a route over the episodes is given.
    episodes = "store:graphiti-episodes:support"
    listed_ = await U.averify(client, wid, [graph], routes=[full], control=control, unobserved=[episodes])
    checks.append(line("F", "episode not tested", f"listed under unobserved, status {listed_.status}: the history "
                       "items are still listed as not reached, so the episode being untested changes the list, not the status",
                       episodes in listed_.unobserved and listed_.status == "needs_attention"))  # fmt: skip
    ep_route = retrieval_route(episodes, lambda _q: [("ep-1", EPISODE), ("ctl", SHIPPING)], ["Globex discount"],
                               id=lambda r: r[0], text=lambda r: r[1], complete=True)
    found = await U.averify(client, wid, [graph], routes=[full, ep_route], control=control)
    checks.append(line("F", "episode route given", f"{found.status}: ep-1 still states the fact",
                       found.status == "found" and any(r["rule"] == "leak_marker" for r in found.routes)))  # fmt: skip

    restored = await U.arestore(client, wid, [graph])
    checks.append(line("G", "restore", f"{restored.status}, e3 byte-identical (fact, attributes, embedding), "
                       f"re-embedded again", restored.status == "restored" and graphiti.driver.props == before
                       and graphiti.embedder.calls == embeds + 2))  # fmt: skip

    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    verified = daemon.run("verify")
    outside = vault.is_dir() and daemon.root not in vault.parents
    checks.append(line("H", "ledger verify", f"exit {verified.returncode}, vault {'outside' if outside else 'inside'} "
                       "the repository", verified.returncode == 0 and outside))  # fmt: skip
    return checks


async def amain(daemon: Daemon) -> list[bool]:
    async with AsyncClient(daemon.endpoint) as client:
        return await scenarios(daemon, client)


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN).resolve()
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; graph: in-file fake of Graphiti")
        checks = asyncio.run(amain(daemon))
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
