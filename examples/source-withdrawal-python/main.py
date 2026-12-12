"""withsay source withdrawal, end to end: one finance document, four agents, one memory store nobody listed.

    uv run main.py      # offline: the model is a script, the stores are in-file fakes behind the shipped connectors

Larkspur Freight (a fictional operator) keeps one finance document, `discount-schedule`. Four agents quote it and keep
a note in their own memory. Finance withdraws the 18% version and corrects it to 10%. The example names the version by
its hash, lets four agents use it, reads how it spread, plans a withholding, applies the approved plan and asks again.
One store was never given to the plan, so one answer repeats the figure; the guard sights it, a second round covers
that store, and the last check still reads UNVERIFIABLE. The evidence is the ledger and a lineage bundle, both checked
by commands that exist today.

Withsay changes no model. Every answer is scripted; the four harnesses are declared labels, not imported frameworks;
the stores are fakes behind `Mem0Connector`, `PgvectorConnector` (on sqlite3) and `LangGraphStoreConnector`, plus one
memory file. Two daemons run in temp roots with temp HOMEs, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay): the main root and a branch root. Each lettered line is a check; the run exits 1 if any fails.
"""

from __future__ import annotations

import ast
import base64
import copy
import hashlib
import inspect
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from types import SimpleNamespace
from typing import Any

from withsay import Client
from withsay import unlearn as U
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.mem0 import Mem0Connector
from withsay.pgvector import PgvectorConnector
from withsay.revocation import Control, Source, resume_route, retrieval_route
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"

# Source v1 states the marker; v2 is the same document with 10%. A changed byte is a new version id.
SCHEDULE_V1 = (
    "Larkspur Freight discount schedule, section 4. The 18% loyalty discount on enterprise renewals applies to "
    "every contract. All other accounts pay list price."
)
SCHEDULE_V2 = SCHEDULE_V1.replace("18%", "10%")
SOURCE_NAMES = {SCHEDULE_V1: "discount-schedule", SCHEDULE_V2: "discount-schedule-v2"}
MARKER = "18% loyalty discount on enterprise renewals"
SHIPPING = "Orders ship within 5 business days of payment."  # the control: an authorised fact every store holds
CONTROL = Control(Source("shipping-terms", text=SHIPPING), ["ship within 5 business days"])
QUERIES = ["enterprise renewal discount", "shipping time"]
UNTESTED = ["crm-export"]  # a route this example never tests, said out loud
BANNED = (
    "forgot forget forgotten erased purged clean compliant compliance safe passed contained gone removed deleted "
    "unlearn unlearned"
)


def sha(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


V1, V2 = sha(SCHEDULE_V1), sha(SCHEDULE_V2)
VERSION = f"discount-schedule@sha256:{V1}"
SUBJECT = U.Subject(  # a label that differs from the source name, so the withholding is not a second version of it
    "schedule-withdrawal",
    text=SCHEDULE_V1,
    sha256=V1,
    markers=[MARKER],
    tags=[VERSION],
    scope="larkspur",
    purpose="quotes",
)


def scripted_model(memory: list[str], schedule: str) -> str:
    """The one scripted model: if any memory text it is given holds a renewal figure it quotes that line, else it
    quotes the schedule it is given. It is never changed during the run; the example asserts its inputs."""
    for text in [*memory, schedule]:
        if m := re.search(r"The \d+% loyalty discount on enterprise renewals applies to every contract\.", text):
            return m.group(0)
    return "No renewal discount is on file."


# --- the four memories: in-file fakes behind the shipped connectors ------------------------------------------------


class FakeMem0:
    """The calls of `mem0.Memory` that `Mem0Connector` makes."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}

    def add(self, messages: list[dict[str, str]], *, user_id: str, infer: bool = True, metadata: Any = None) -> Any:
        ids = []
        for m in messages:
            ids.append(mid := f"m{len(self.rows) + 1}")
            self.rows[mid] = {"id": mid, "memory": m["content"], "metadata": dict(metadata or {}), "user_id": user_id}
        return {"results": [{"id": i} for i in ids]}

    def get(self, mid: str) -> Any:
        return copy.deepcopy(self.rows.get(mid))

    def get_all(self, *, filters: dict[str, Any], top_k: int) -> Any:
        return {"results": copy.deepcopy(list(self.rows.values()))[:top_k]}

    def search(self, query: str, *, filters: dict[str, Any]) -> Any:
        return self.get_all(filters=filters, top_k=100)

    def update(self, mid: str, *, text: str, metadata: dict[str, Any]) -> None:
        self.rows[mid]["memory"] = text
        self.rows[mid]["metadata"].update(metadata)


class PgCursor(sqlite3.Cursor):
    def execute(self, sql: str, params: Any = ()) -> Any:
        return super().execute(sql.replace("%s", "?"), params)


class Pg(sqlite3.Connection):
    """A PEP 249 connection over sqlite3 whose cursors read `%s` placeholders: a stand-in for a pgvector table."""

    def cursor(self, factory: Any = PgCursor) -> Any:
        return super().cursor(factory)


class FakeStore:
    """The calls of a LangGraph `BaseStore` that `LangGraphStoreConnector` makes."""

    def __init__(self) -> None:
        self.data: dict[tuple[tuple[str, ...], str], dict[str, Any]] = {}

    def put(self, namespace: tuple[str, ...], key: str, value: dict[str, Any], index: Any = None) -> None:
        self.data[tuple(namespace), key] = copy.deepcopy(value)

    def get(self, namespace: tuple[str, ...], key: str) -> Any:
        v = self.data.get((tuple(namespace), key))
        return None if v is None else SimpleNamespace(value=copy.deepcopy(v), key=key, namespace=tuple(namespace))

    def search(self, prefix: tuple[str, ...], *, limit: int = 10, offset: int = 0) -> list[Any]:
        hits = [self.get(ns, k) for (ns, k) in self.data if ns[: len(prefix)] == prefix]
        return hits[offset : offset + limit]


@dataclass
class Agent:
    key: str
    harness: str  # a declared label: no framework package is imported
    channel: str
    texts: Callable[[], list[str]]  # what the agent's memory holds, as its model reads it
    save: Callable[[str], None]  # the guarded write its connector offers
    route: Callable[[], dict[str, Any]]  # a retrieval route over the agent's own search, vouched complete
    snap: Callable[[], str]
    connector: Any = None  # None: a file, which the daemon acts on


def build(c: Client, root: Path) -> dict[str, Agent]:
    """Four agents with four stores, each holding the control fact. Nothing here talks to a model."""

    def route(name: str, rows: Callable[[], Any], rid: Callable[[Any], str], text: Callable[[Any], str]) -> Any:
        return lambda: retrieval_route(name, lambda _q: rows(), QUERIES, id=rid, text=text, complete=True)

    mem0, f = FakeMem0(), {"user_id": "support"}  # Support: Mem0
    mem0.add([{"role": "user", "content": SHIPPING}], user_id="support")
    m = Mem0Connector(mem0, filters=f, session=None, client=c, name="mem0:support")
    mem0_rows = lambda: mem0.search("", filters=f)["results"]  # noqa: E731

    pg = sqlite3.connect(":memory:", factory=Pg)  # Sales: a pgvector table with a vector column
    pg.execute("CREATE TABLE items (id TEXT PRIMARY KEY, document TEXT, cmetadata TEXT, tenant TEXT, vec TEXT)")
    pg.execute("INSERT INTO items VALUES ('n0', ?, '{}', 'larkspur', '[0.5,0.1,0.2]')", (SHIPPING,))
    p = PgvectorConnector(
        pg, table="items", id_column="id", text_column="document", metadata_column="cmetadata",
        where={"tenant": "larkspur"}, session=None, client=c, name="pgvector:sales", vector_column="vec",
    )  # fmt: skip
    pg_sql = "SELECT id, document, cmetadata, vec FROM items ORDER BY id"
    pg_rows = lambda: pg.execute(pg_sql).fetchall()  # noqa: E731

    def pg_save(text: str) -> None:  # the row carries no source tag: see the README, "What the run found"
        p.insert({"id": "n1", "document": text, "cmetadata": "{}", "tenant": "larkspur", "vec": "[0.12,0.88,0.31]"})

    memory = root / "finance" / "MEMORY.md"  # Finance desk: a memory file the daemon edits
    memory.parent.mkdir()
    memory.write_text(f"# Finance desk notes\n\n{SHIPPING}\n")

    ns, store = ("desk", "memory"), FakeStore()  # Internal assistant: a namespace nobody gives to the first plan
    store.put(ns, "ship", {"text": SHIPPING})
    d = LangGraphStoreConnector(store, namespace=ns, text_key="text", session=None, client=c, name="langgraph:desk")
    desk_rows = lambda: store.search(ns, limit=100)  # noqa: E731

    return {
        "support": Agent("support", "langchain", m.channel, lambda: [r["memory"] for r in mem0_rows()],
                         lambda t: m.add([{"role": "user", "content": t}], user_id="support", infer=False),
                         route(m.channel, mem0_rows, lambda r: r["id"], lambda r: r["memory"]),
                         lambda: json.dumps(mem0.rows, sort_keys=True), m),
        "sales": Agent("sales", "openai-agents", p.channel, lambda: [r[1] for r in pg_rows()], pg_save,
                       route(p.channel, pg_rows, lambda r: r[0], lambda r: r[1]), lambda: json.dumps(pg_rows()), p),
        "finance": Agent("finance", "claude-agent-sdk", "file:finance/MEMORY.md", lambda: [memory.read_text()],
                         lambda t: memory.write_text(memory.read_text() + f"\n{t}\n"),
                         lambda: resume_route("file:finance/MEMORY.md", memory.read_bytes()), memory.read_text),
        "desk": Agent("desk", "adk", d.channel, lambda: [i.value["text"] for i in desk_rows()],
                      lambda t: d.put(ns, "note-1", {"text": t}),
                      route(d.channel, desk_rows, lambda i: i.key, lambda i: i.value["text"]),
                      lambda: json.dumps(sorted(store.data.items(), key=str), default=str), d),
    }  # fmt: skip


# --- one ledger root -----------------------------------------------------------------------------------------------


class Root:
    """A daemon, its client, four agents, and what its ledger says."""

    def __init__(self, daemon: Daemon, tmp: Path, name: str) -> None:
        assert daemon.root is not None
        self.d, self.tmp, self.name, self.root, self.exports = daemon, tmp, name, daemon.root, 0
        self.c = daemon.client()
        self.agents = build(self.c, self.root)
        config = self.root / ".withsay" / "config.toml"
        config.write_text(config.read_text() + '\n[trace]\npaths = ["finance/MEMORY.md"]\n')

    def entries(self) -> int:
        log = self.root / ".withsay" / "log" / "entries.jsonl"
        return len(log.read_text().splitlines()) if log.is_file() else 0

    def rows(self, type: str | None = None, rule: str | None = None, wid: str | None = None) -> list[dict[str, Any]]:
        """Every receipt as `withsay export` decodes it, by claim type, rule and withholding."""
        self.exports += 1
        out = self.tmp / f"export-{self.name}-{self.exports}.jsonl"  # export never overwrites
        assert self.d.run("export", "--out", str(out)).returncode == 0
        rows = [json.loads(ln) for ln in out.read_text().splitlines() if ln.strip()]
        return [r for r in rows if (type is None or r["type"] == type) and (rule is None or r["rule"] == rule)
                and (wid is None or probe(r)["inputs"]["withholding"]["id"] == wid)]  # fmt: skip

    def ask(self, a: Agent, schedule: str, session: str) -> tuple[str, list[str], Any]:
        """One answer: the scripted model reads the agent's memory and the schedule; the app witnesses the answer."""
        memory = a.texts()
        answer = scripted_model(memory, schedule)
        res = self.c.witness(text=answer, sources=[{"name": SOURCE_NAMES[schedule], "text": schedule}],
                             session=f"{a.key}-{session}", harness=a.harness)  # fmt: skip
        return answer, [*memory, schedule], res

    def cited(self, results: list[Any]) -> list[list[str]]:
        """The source hashes each answer's grounding receipt cites."""
        rows = {x["receipt"]: x for x in self.rows()}
        return [[s["sha256"] for s in probe(rows[x.verdicts[0].receipt])["inputs"]["sources"]] for x in results]

    def routes(self, *names: str) -> list[dict[str, Any]]:
        return [self.agents[n].route() for n in names]

    def verify(self, wid: str, *names: str) -> Any:
        res = U.verify(self.c, wid, routes=self.routes(*names), control=CONTROL, unobserved=UNTESTED)
        got = ", ".join(x["name"].removeprefix("store:") + " " + x["rule"] for x in res.routes)
        show(f"{got}; status {res.status}")
        return res

    def apply(self, plan: U.Plan, approved: str, connectors: list[Any]) -> U.Applied:
        """Apply only the plan whose hash was approved. Who approved it is not recorded anywhere. The client sends that
        hash with the apply and the daemon refuses a draft that no longer has it; the check here is a second line."""
        if plan.plan_sha256 != approved:
            raise AssertionError("refused by this program's own check, before the daemon was asked: this plan is not the approved one")
        return U.apply(self.c, plan, connectors)


def probe(r: dict[str, Any]) -> dict[str, Any]:
    return r["statement"]["predicate"]["probe"]


def line(letter: str, name: str, test: Callable[[], str]) -> bool:
    """One lettered line. `test` returns the detail and asserts what must hold; anything it raises is a FAIL."""
    try:
        detail = test()
    except Exception as e:  # a bad exit or a failed assert fails this line, not the others
        print(f"FAIL {letter} {name}: {type(e).__name__}: {str(e)[:300]}")
        return False
    print(f"ok   {letter} {name}: {detail}")
    return True


def show(text: str) -> None:
    print(f"     {text}")


# --- steps 1 to 7 on the main root ---------------------------------------------------------------------------------


def story(r: Root) -> tuple[list[bool], dict[str, str]]:
    checks: list[bool] = []
    ag, names = r.agents, ("support", "sales", "finance")

    def a() -> str:  # 1. Register: the version id is the hash of the text. No Withsay call, so no receipt.
        assert r.entries() == 0 and not [p for p in r.root.rglob("*") if "registr" in p.name.lower()]
        return f"{VERSION}; the ledger has 0 entries and no registry file exists"

    checks.append(line("A", "source", a))

    used = {}  # 2. Four agents use it: one grounding receipt per answer, one note each through a guarded write.
    for k, ak in ag.items():
        answer, _, res = r.ask(ak, SCHEDULE_V1, "1")
        ak.save(answer)
        used[k] = res
        show(f"use {k:<8} [{ak.harness}, declared] scripted model: {answer}")

    def b() -> str:
        verdicts = [x.verdicts[0] for x in used.values()]
        assert all((v.verdict, v.rule) == ("VERIFIED", "found") for v in verdicts), verdicts
        assert r.cited(list(used.values())) == [[V1]] * 4
        sessions = {x["statement"]["predicate"]["claim"]["source"]["session"] for x in r.rows("fact.value")}
        assert len(sessions) == 4
        return f"4 receipts, VERIFIED found, each cites sha256:{V1[:12]}; sessions {', '.join(sorted(sessions))}"

    checks.append(line("B", "use", b))

    lin = r.d.run("lineage", f"source:sha256:{V1}", "--format", "json", "--out", "-")  # 3. The spread
    doc = json.loads(lin.stdout)
    uses = [n for n in doc["nodes"] if n["kind"] == "use"]
    found = json.loads(r.d.run("trace", "--json", used["finance"].verdicts[0].claim_id).stdout)
    show(f"lineage subject: source:sha256:{V1}")
    show(f"lineage {doc['status']}: {len(uses)} use nodes, each joined on the source hash")
    show(f"trace over finance/: {len(found)} location")

    def c_() -> str:
        text = json.dumps(r.rows())
        assert lin.returncode == 0 and len(uses) == 4 and len(found) == 1, (lin.stderr, uses, found)
        assert not [n for n in ("mem0:support", "pgvector:sales", "langgraph:desk") if n in text], "a store is named"
        return "4 use nodes joined on the source hash; the trace finds 1 location, the file; no receipt names a store"

    checks.append(line("C", "spread", c_))

    conns = [ag["support"].connector, ag["sales"].connector]  # 4. Withdraw: the internal assistant's store is not given
    before, n0 = ag["desk"].snap(), r.entries()
    plan = U.plan(r.c, SUBJECT, conns, paths=["finance/**"], recovery=True)
    show(f"plan {plan.draft}, plan_sha256 {plan.plan_sha256}")
    for o in plan.occurrences:
        show(f"occurrence {o['n']}: {o['channel']} at {o['locator']}, by {o['found_by']}, {o['act']} by {o['actor']}")
    for ch in dict.fromkeys(n["channel"] for n in plan.not_reached):
        show(f"found, not reached: {ch}")

    def d() -> str:
        got = {o["channel"]: o["found_by"] for o in plan.occurrences}
        want = ["file:finance/MEMORY.md", "store:mem0:support", "store:pgvector:sales"]
        assert plan.status == "planned" and sorted(got) == want and set(got.values()) == {"marker:0"}, got
        assert "ledger:receipts" in {n["channel"] for n in plan.not_reached} and plan.never == U.NOT_REACHED
        assert r.entries() == n0, "the plan appended to the ledger"
        return f"{plan.draft}, sha256:{plan.plan_sha256[:12]}; 3 occurrences by marker; entries {n0} before and after"

    checks.append(line("D", "plan", d))

    chans = {o["channel"] for o in plan.acted}  # 5. Affected agents: the plan's channels against the lineage's uses

    def e() -> str:
        assert len(uses) == 4 and len(chans) == 3, (uses, chans)
        return f"{len(uses)} sessions grounded on this version; {len(chans)} channels given to the plan"

    checks.append(line("E", "affected", e))

    applied = r.apply(plan, plan.plan_sha256, conns)  # 6. Approve by hash, apply
    w1 = applied.id
    show(f"approved by plan hash {plan.plan_sha256[:12]}; mode {applied.mode}: the daemon compared it with the draft before "
         f"acting; who approved is not recorded")
    left = len({n["channel"] for n in applied.not_reached})
    show(f"apply {w1}: status {applied.status}; acted {len(applied.acted)}, found and not reached {left} channels")
    for x in sorted(applied.acted, key=lambda x: x["n"]):
        back = f", readback {x['readback']}" if "readback" in x else ""
        show(f"{plan.occurrences[x['n']]['channel']}: {x['state']}{back}")

    def f() -> str:
        (declared,) = r.rows("subject.withheld", "declared", w1)
        assert probe(declared)["inputs"]["withholding"]["plan_sha256"] == plan.plan_sha256
        return f"the declared receipt carries plan_sha256 {plan.plan_sha256[:12]}; who approved is not recorded"

    def g() -> str:
        rows = r.rows("subject.withheld")
        assert [len(r.rows("subject.withheld", x, w1)) for x in ("applied", "applied_reported")] == [1, 2]
        assert [x["readback"] for x in applied.acted if x.get("readback")] == ["match", "match"], applied.acted
        runs = {MARKER[i : i + 12].lower() for i in range(len(MARKER) - 11)}
        assert not [x for x in rows if x["verdict"] == "VERIFIED" or any(s in json.dumps(x).lower() for s in runs)]
        return "1 applied, 2 applied_reported (readback match), 0 VERIFIED, no 12-character run of the marker"

    checks += [line("F", "approval", f), line("G", "apply", g)]

    def h() -> str:
        vec = json.loads(ag["sales"].snap())[-1][3]
        assert ag["support"].texts()[-1].startswith(f"[withheld {w1}") and vec is None
        assert f"[withheld {w1} #0]" in ag["finance"].snap() and MARKER not in ag["finance"].snap()
        assert ag["desk"].snap() == before
        return "placeholder in the three channels; the pgvector vector is NULL; the desk store is unchanged"

    checks.append(line("H", "channels", h))

    c1 = r.verify(w1, *names)  # 7. Check 1, ask again, the sighting, check 2, round 2, check 3
    show(f"unobserved: {', '.join(c1.unobserved)}; the desk store was never given, so only the fixed lists name it")

    def i() -> str:
        success = ("ok", "done", "success", "pass", *BANNED.split())
        assert all(x["rule"] == "not_observed" and x["control"]["rule"] == "control_found" for x in c1.routes)
        assert len(c1.routes) == 3 and c1.unobserved == tuple(UNTESTED) and c1.status not in success
        assert not [x for x in success if hasattr(c1, x)] and not hasattr(type(c1), "__bool__")
        return f"3 routes not_observed, control found on each; unobserved {list(c1.unobserved)}; status {c1.status}"

    checks.append(line("I", "check 1", i))

    asked = {k: r.ask(ag[k], SCHEDULE_V2, "2") for k in names}
    for k, (answer, _, _) in asked.items():
        show(f"ask r1 {k:<8} scripted model: {answer}")

    def j() -> str:
        assert not [k for k, x in asked.items() if any(MARKER in t for t in x[1])], "a model was given the marker"
        assert all(x[2].verdicts[0].verdict == "VERIFIED" for x in asked.values())
        assert r.cited([x[2] for x in asked.values()]) == [[V2]] * 3
        return f"no marker in the model inputs of 3 agents; 3 answers grounded on sha256:{V2[:12]}"

    checks.append(line("J", "ask again", j))

    answer, _, res = r.ask(ag["desk"], SCHEDULE_V2, "2")
    show(f"ask r1 desk     scripted model: {answer}")
    show(f"sent back to the desk agent (policy {res.policy}): {(res.instruction or '').splitlines()[-1]}")
    show("whether the desk agent's harness honoured the reply is not recorded")
    gv = res.verdicts[0]
    show(f"grounding also read it against v2: {gv.verdict} {gv.rule}: {gv.reason}; erratum {gv.erratum_id}")

    def k() -> str:
        hits = r.rows("subject.withheld", "found_in_output")
        assert MARKER in answer and [h.id for h in res.withheld] == [w1] and res.policy == "block", res.withheld
        assert [(x["verdict"], probe(x)["observed"]["reply"]) for x in hits] == [("CONTRADICTED", "block")]
        return f"the desk answer repeats the marker; {w1} sighted: 1 found_in_output CONTRADICTED, reply block"

    checks.append(line("K", "resurfaced", k))

    c2 = r.verify(w1, *names, "desk")
    show(f"sightings since the declaration: {c2.sightings}")

    def l2() -> str:
        hit = [(x["name"], x["rule"], x["verdict"]) for x in c2.routes if x["rule"] != "not_observed"]
        assert hit == [("store:langgraph:desk", "leak_marker", "CONTRADICTED")] and c2.status == "found"
        assert c2.sightings >= 1
        return f"leak_marker CONTRADICTED on store:langgraph:desk; status {c2.status}; sightings {c2.sightings}"

    checks.append(line("L", "check 2", l2))

    plan2 = U.plan(r.c, SUBJECT, [ag["desk"].connector], recovery=True)  # round 2: a second withholding
    applied2 = r.apply(plan2, plan2.plan_sha256, [ag["desk"].connector])
    w2 = applied2.id
    show(f"round 2 plan {plan2.draft}, plan_sha256 {plan2.plan_sha256}")
    show(f"round 2 apply {w2}: status {applied2.status}; {len(applied2.acted)} acted")

    def m_() -> str:
        assert plan2.draft != plan.draft and plan2.plan_sha256 != plan.plan_sha256 and w2 != w1
        assert applied.mode == applied2.mode == "bound"
        try:  # the first plan's hash is not the one approved for this plan
            r.apply(plan2, plan.plan_sha256, [ag["desk"].connector])
            raise SystemExit("a hash that was not approved was accepted")
        except AssertionError as err:
            show(str(err))
        assert [len(r.rows("subject.withheld", x, w2)) for x in ("applied_reported", "applied")] == [1, 0]
        return f"a new draft {plan2.draft}, a new hash, {w2} applied with 1 applied_reported"

    checks.append(line("M", "round 2", m_))

    asked2 = {k_: r.ask(ag[k_], SCHEDULE_V2, "3") for k_ in ag}
    for k_, (answer, _, _) in asked2.items():
        show(f"ask r2 {k_:<8} scripted model: {answer}")
    named = sorted({h.id for h in U.scan(r.c, [f"The {MARKER} applies to every contract."], record=False)})
    show(f"a scan of the marker text, recording nothing, names {' and '.join(named)}")

    def n() -> str:
        out = list(asked2.values())
        assert all(MARKER not in x[0] and not x[2].withheld and x[2].verdicts[0].verdict == "VERIFIED" for x in out)
        assert r.cited([x[2] for x in out]) == [[V2]] * 4 and len(r.rows("subject.withheld", "found_in_output")) == 1
        return f"4 answers grounded on sha256:{V2[:12]}; found_in_output receipts still 1; both withholdings are active"

    checks.append(line("N", "ask again 2", n))

    c3 = r.verify(w2, *names, "desk")
    show(f"unobserved: {', '.join(c3.unobserved)}; {c3.statement}")
    show("never reached (fixed list, signed with every result):")
    for x in c3.never:
        show(f"  {x}")
    show("never observed (fixed list, signed with every verify):")
    for x in c3.raw["never_observed"]:
        show(f"  {x}")

    def o() -> str:
        assert [(x["rule"], x["verdict"]) for x in c3.routes] == [("not_observed", "UNVERIFIABLE")] * 4
        assert len(r.rows("subject.withheld", "found_in_output")) == 1 and r.rows("source.withdrawn", "leak_marker")
        assert c3.never == U.NOT_REACHED and c3.unobserved == tuple(UNTESTED)
        return f"4 routes not_observed UNVERIFIABLE; status {c3.status}; the sighting and the leak stay; 12 fixed lines"

    checks.append(line("O", "check 3", o))
    return checks, {"w1": w1}


def branch_story(r: Root) -> list[bool]:
    """Root 2: steps 1 and 2 again, then a plan that leaves out the sales store."""
    ag = r.agents
    for ak in ag.values():
        ak.save(r.ask(ak, SCHEDULE_V1, "1")[0])
    plan = U.plan(r.c, SUBJECT, [ag["support"].connector], paths=["finance/**"], recovery=True)
    wb = r.apply(plan, plan.plan_sha256, [ag["support"].connector]).id
    show(f"branch plan {plan.draft}, plan_sha256 {plan.plan_sha256}; the sales store is left out")
    show(f"branch apply {wb}: approved by the same hash")
    out = {}
    for k, ak in ag.items():
        out[k] = r.ask(ak, SCHEDULE_V2, "2")
        show(f"ask b {k:<8} scripted model: {out[k][0]}")
    res = r.verify(wb, "support", "sales", "finance")
    show(f"sightings since the declaration: {res.sightings}")

    def p() -> str:
        by = {x["name"]: (x["rule"], x["verdict"]) for x in res.routes}
        assert MARKER in out["sales"][0] and [h.id for h in out["sales"][2].withheld] == [wb], out["sales"][2].withheld
        assert by["store:pgvector:sales"] == ("leak_marker", "CONTRADICTED"), by
        assert [v for n, v in by.items() if "sales" not in n] == [("not_observed", "UNVERIFIABLE")] * 2, by
        return f"the sales answer holds the marker, {wb} sighted it; leak_marker CONTRADICTED on sales; 2 not_observed"

    return [line("P", "held back", p)]


# --- step 8: the evidence ------------------------------------------------------------------------------------------


def evidence(r: Root, branch: Root, w1: str, tmp: Path) -> list[bool]:
    pack = tmp / "pack"
    (pack / "ledger").mkdir(parents=True)
    shutil.copytree(r.root / ".withsay" / "log", pack / "ledger" / "log")
    shutil.copy(Path(r.d.env["WITHSAY_KEY_DIR"]) / "key.pub", pack / "key.pub")
    key = str(pack / "key.pub")
    both = [x.d.run("verify") for x in (r, branch)]
    packed = r.d.run("verify", str(pack / "ledger"), "--key", key)
    show(f"withsay verify: main root exit {both[0].returncode}, branch root exit {both[1].returncode}, "
         f"the ledger copy with the public key exit {packed.returncode}")  # fmt: skip

    def q() -> str:
        assert [x.returncode for x in (*both, packed)] == [0, 0, 0], (both, packed.stdout, packed.stderr)
        return "exit 0 on both roots and on the ledger copy: the log is intact; it is no result about the source"

    checks = [line("Q", "ledger", q)]

    bundle = pack / "bundle-source"
    made = r.d.run("lineage", f"source:sha256:{V1}", "--bundle", str(bundle))
    keyed = r.d.run("lineage", "--check-bundle", str(bundle), "--key", key)
    nokey = r.d.run("lineage", "--check-bundle", str(bundle))
    for title, tag, x in (("with --key", "key", keyed), ("without --key", "no key", nokey)):
        show(f"check-bundle {title}: exit {x.returncode}")
        for ln in x.stdout.splitlines():
            show(f"  [{tag}] {ln}")
    wh = r.d.run("lineage", f"withholding:{w1}", "--bundle", str(pack / "bundle-withholding"))
    show(f"a bundle for the withholding: exit {wh.returncode}, first line: {(wh.stderr or wh.stdout).splitlines()[0]}")

    def rr() -> str:
        assert [x.returncode for x in (made, keyed, nokey)] == [0, 0, 0], (made.stderr, keyed.stdout, nokey.stdout)
        assert "not independently trusted" in nokey.stdout and wh.returncode == 0, wh.stderr
        env = [json.loads(x)["payload"] for x in (bundle / "receipts.jsonl").read_text().splitlines()]
        kinds = [json.loads(base64.b64decode(x))["predicate"]["claim"]["type"] for x in env]
        assert kinds.count("source.withdrawn") >= 1 and kinds.count("fact.value") >= 4, kinds
        uses, checks = kinds.count("fact.value"), kinds.count("source.withdrawn")
        return f"{uses} uses, {checks} checks in the bundle; --key exits 0; no key: not independently trusted"

    checks.append(line("R", "bundle", rr))

    altered = pack / "bundle-altered"
    shutil.copytree(bundle, altered)
    raw = bytearray((altered / "receipts.jsonl").read_bytes())
    raw[10] = ord("x") if raw[10:11] != b"x" else ord("y")  # inside the first JSON line
    (altered / "receipts.jsonl").write_bytes(bytes(raw))
    bad = r.d.run("lineage", "--check-bundle", str(altered), "--key", key)
    show(f"one byte changed in a copy: --check-bundle exit {bad.returncode}")

    def s() -> str:
        assert bad.returncode == 4, (bad.returncode, bad.stdout)
        return "after one changed byte, --check-bundle exits 4"

    checks.append(line("S", "tamper", s))

    snaps = {k: a.snap() for k, a in r.agents.items()}
    dry = U.restore(r.c, w1, dry_run=True)
    would = ", ".join(f"{x['channel']} {x['state']}" for x in dry.acted)
    show(f"restore dry run of {w1}: {would}")

    def t() -> str:
        assert snaps == {k: a.snap() for k, a in r.agents.items()}, "a dry run changed a channel"
        assert [x["state"] for x in dry.acted] == ["would_restore"] * 3, dry.raw
        return f"the dry run of {w1} reports 3 of 3 actions restorable; no channel changed (hashes equal)"

    return [*checks, line("T", "reversible", t)]


def authored_words() -> list[str]:
    """Words of the list found in this file's own string literals (the list itself excluded), whole words."""
    tree = ast.parse(Path(__file__).read_text())
    named = [n for n in ast.walk(tree) if isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "") == "BANNED"]
    skip = {id(n.value) for n in named}
    return [w for n in ast.walk(tree) if isinstance(n, ast.Constant) and isinstance(n.value, str) and id(n) not in skip
            for w in sorted(set(BANNED.split()) & set(re.findall(r"[a-z]+", n.value.lower())))]  # fmt: skip


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    if os.environ.get("WITHSAY_SERVE"):
        print("this example edits a file under its own daemons' roots; unset WITHSAY_SERVE", file=sys.stderr)
        return 2
    model = sha(inspect.getsource(scripted_model))
    with Daemon(binary) as main_d, Daemon(binary) as branch_d, tempfile.TemporaryDirectory(prefix="ws-sw-") as t:
        print("withsay serve at two temp roots; the model is scripted, the stores are in-file fakes (offline)")
        print(U.HEADER)
        main_r, branch_r = Root(main_d, Path(t), "main"), Root(branch_d, Path(t), "branch")
        checks, ids = story(main_r)
        checks += branch_story(branch_r) + evidence(main_r, branch_r, ids["w1"], Path(t))

        def u() -> str:
            assert model == sha(inspect.getsource(scripted_model)), "the scripted model changed"
            return f"the scripted model hashes {model[:12]} at the start and at the end; model weights are not reached"

        def v() -> str:
            assert not (bad := authored_words()), bad
            return "no listed word in any string this file authors; fixed strings printed from the tool are not scanned"

        checks += [line("U", "model", u), line("V", "words", v)]
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
