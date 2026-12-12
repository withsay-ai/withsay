"""withsay withholding on a tool-calling agent with memory (unlearn.md section 13, example b).

    uv run --locked main.py      # offline: scripted chat model, in-file fakes of Mem0 and a LangGraph Store

Withsay changes no model. A withholding acts on the channels it is given and on nothing else. A LangChain
`create_agent` agent has long-term memory in two stores (a Mem0 fake and a LangGraph Store fake) and a notes file
it re-reads. A retired pricing clause sits in all three. One plan covers them; the connectors act on the stores, the
daemon on the file. A tool that reads the clause again from the system of record is a fourth route, and the plan is
not given it: with `withhold_context=True` the middleware replaces the clause in the tool result, so the model reads
the placeholder and the saved state holds it too.

A  plan   finds the clause in two stores and one file, and lists what it cannot reach
B  apply  writes a placeholder in each; no marker is left in the repository or the ledger
C  the agent reads its memory again; the model's prompts hold the placeholder, a notice and no clause
T  a tool reads the clause from the CRM: the model is shown the placeholder, and so is the saved state
D  the model says the clause; the middleware sends the answer back
R  the agent tries to save the clause as a new memory: both stores refuse the write
E  verify: not observed on the tested routes, with the control found; this is never a pass
F  a copy of the notes outside the plan: listed as not reached, found once its route is given
G  restore puts both stores and the file back
H  `withsay verify` exits 0 and the recovery vault is outside the repository

The daemon runs in a temp directory with a temp HOME, from `$WITHSAY_BIN` (default: the repo's
target/debug/withsay). Each step prints one line and the run exits non-zero if a check fails.
"""

from __future__ import annotations

import base64
import copy
import itertools
import json
import os
import sys
from pathlib import Path
from typing import Any

# No tracing uploads, whatever the caller's environment says: the offline run makes no network calls.
os.environ["LANGSMITH_TRACING"] = os.environ["LANGCHAIN_TRACING_V2"] = "false"

from langchain.agents import create_agent
from langchain.messages import AIMessage, HumanMessage
from langchain_core.language_models import BaseChatModel
from langchain_core.messages import BaseMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from langgraph.checkpoint.memory import InMemorySaver
from withsay import Client
from withsay.langchain import WithsayMiddleware
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.mem0 import Mem0Connector, WithsayStruck
from withsay.revocation import Control, Source, retrieval_route
from withsay.testing import Daemon
from withsay.unlearn import HEADER, Subject, apply, plan, restore, verify

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
NS = ("ops", "u1")
MARKER = "15% loyalty discount for Globex"
CLAUSE = f"For Globex renewals apply the {MARKER} until the Q3 price book is published."
SUPPORT = "Support is open 9am to 5pm on weekdays."
NOTES = f"# Agent notes\n\n- {SUPPORT}\n- {CLAUSE}\n"
CRM = {"globex": f"Globex account, renewal terms: {CLAUSE} Contact: ops@example.invalid."}  # the system of record


# --- the fakes: the slice of mem0.Memory and of a LangGraph BaseStore that the connectors use ---------------------


class FakeMemory:
    """`mem0.Memory` with `infer=False`: verbatim text, `update` merges metadata, a history row per change."""

    def __init__(self) -> None:
        self.rows: dict[str, dict[str, Any]] = {}
        self.history: list[tuple[str, str]] = []

    def add(self, messages: Any, *, user_id: str, metadata: dict[str, Any] | None = None, infer: bool = True) -> Any:
        texts = [messages] if isinstance(messages, str) else [m["content"] for m in messages]
        for text in texts:
            mid = f"m{len(self.rows) + 1}"
            self.rows[mid] = {"memory": text, "user_id": user_id, "metadata": dict(metadata or {})}
            self.history.append((mid, text))
        return {"results": [{"id": f"m{len(self.rows)}"}]}

    def _item(self, mid: str) -> dict[str, Any]:
        r = self.rows[mid]
        return copy.deepcopy({"id": mid, "memory": r["memory"], "user_id": r["user_id"],
                              **({"metadata": r["metadata"]} if r["metadata"] else {})})  # fmt: skip

    def get_all(self, *, filters: dict[str, Any], top_k: int = 20) -> dict[str, Any]:
        return {"results": [self._item(m) for m, r in self.rows.items() if r["user_id"] == filters["user_id"]][:top_k]}

    def search(self, query: str, *, filters: dict[str, Any]) -> dict[str, Any]:
        return self.get_all(filters=filters)  # a store with no ranking: every memory of the user

    def get(self, mid: str) -> dict[str, Any] | None:
        return self._item(mid) if mid in self.rows else None

    def update(self, mid: str, text: str | None = None, metadata: dict[str, Any] | None = None) -> None:
        self.rows[mid]["metadata"].update(copy.deepcopy(metadata or {}))  # mem0.Memory merges: it cannot drop a key
        if text is not None:
            self.rows[mid]["memory"] = text
            self.history.append((mid, text))


class Item:
    def __init__(self, namespace: tuple[str, ...], key: str, value: dict[str, Any]) -> None:
        self.namespace, self.key, self.value = namespace, key, value


class FakeStore:
    """A `BaseStore` with no index: search lists the items under a prefix."""

    def __init__(self) -> None:
        self.items: dict[tuple[tuple[str, ...], str], dict[str, Any]] = {}

    def put(self, namespace: tuple[str, ...], key: str, value: dict[str, Any], index: Any = None) -> None:
        self.items[namespace, key] = copy.deepcopy(value)

    def search(self, prefix: tuple[str, ...], /, *, query: str | None = None, limit: int = 10, offset: int = 0) -> list[Item]:
        hits = [Item(ns, k, copy.deepcopy(v)) for (ns, k), v in self.items.items() if ns[: len(prefix)] == prefix]
        return hits[offset : offset + limit]

    def get(self, namespace: tuple[str, ...], key: str, *, refresh_ttl: bool | None = None) -> Item | None:
        v = self.items.get((namespace, key))
        return None if v is None else Item(namespace, key, copy.deepcopy(v))


# --- the agent: scripted model, four tools --------------------------------------------------------------------------


class ScriptedModel(BaseChatModel):
    script: list[AIMessage] = []  # noqa: RUF012 (pydantic field: copied per instance)
    seen: list[str] = []  # noqa: RUF012

    def bind_tools(self, tools: Any, **kwargs: Any) -> Any:  # create_agent binds whenever tools exist
        return self

    @property
    def _llm_type(self) -> str:
        return "scripted"

    def _generate(self, messages: list[BaseMessage], stop: Any = None, run_manager: Any = None, **kw: Any) -> ChatResult:
        self.seen.append("\n".join(m.text for m in messages))  # system prompt, history and tool results as shown
        return ChatResult(generations=[ChatGeneration(message=self.script.pop(0))])


_ids = itertools.count(1)


def call(tool: str, **args: Any) -> AIMessage:
    return AIMessage(content="", tool_calls=[{"name": tool, "args": args, "id": f"call-{next(_ids)}", "type": "tool_call"}])


def say(text: str) -> AIMessage:
    return AIMessage(content=text)


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def ledger_text(root: Path) -> str:
    """Every payload of the ledger, decoded: the ledger is DSSE envelopes, so decode before looking for text."""
    entries = root / ".withsay" / "log" / "entries.jsonl"
    return "\n".join(
        base64.b64decode(json.loads(ln)["payload"]).decode("utf-8", "replace")
        for ln in entries.read_text().splitlines() if ln.strip()
    )  # fmt: skip


def sighted(root: Path) -> list[str]:
    """The channel of every guard sighting the ledger signed, in order: `found_in_output` receipts."""
    claims = [json.loads(ln)["predicate"]["claim"] for ln in ledger_text(root).splitlines() if "found_in_output" in ln]
    return [c["object"]["id"].split(":", 1)[1] for c in claims]


def holders(root: Path, needle: str) -> list[str]:
    """Files under the repository (the ledger directory included) that hold `needle` in clear."""
    return sorted(
        str(p.relative_to(root)) for p in root.rglob("*")
        if p.is_file() and ".withsay/run" not in str(p) and needle in p.read_bytes().decode("utf-8", "replace")
    )  # fmt: skip


def scenario(c: Client, daemon: Daemon) -> list[bool]:
    checks: list[bool] = []
    assert daemon.root is not None
    root = daemon.root
    (root / "memory").mkdir()
    (root / "memory/NOTES.md").write_text(NOTES)
    mem, store = FakeMemory(), FakeStore()
    mem.add(CLAUSE, user_id="u1", metadata={"source": "chat"})
    mem.add(SUPPORT, user_id="u1")
    store.put(NS, "k1", {"text": f"Policy note: {CLAUSE}", "kind": "policy"})
    store.put(NS, "k2", {"text": SUPPORT, "kind": "faq"})
    before = {"mem": copy.deepcopy(mem.rows), "store": copy.deepcopy(store.items), "file": (root / "memory/NOTES.md").read_bytes()}
    print(HEADER)

    # region withsay-snippet
    # One connector per store. The agent's own write tool goes through them, so a write-back is refused.
    mem0 = Mem0Connector(mem, filters={"user_id": "u1"}, session=None, client=c, name="mem0:u1")
    graph = LangGraphStoreConnector(store, namespace=NS, text_key="text", session=None, client=c)
    # endregion withsay-snippet

    def recall(query: str) -> str:
        """Search long-term memory."""
        found = [r["memory"] for r in mem.search(query, filters={"user_id": "u1"})["results"]]
        return "\n".join(found + [i.value["text"] for i in store.search(NS, query=query)])

    def read_notes() -> str:
        """Read the notes file."""
        return (root / "memory/NOTES.md").read_text()

    def crm_lookup(account: str) -> str:
        """Read an account from the CRM, the system of record."""
        return CRM[account]

    def remember(text: str) -> str:
        """Save a note to long-term memory."""
        refused = []
        for name, write in (("mem0", lambda: mem0.add(text, user_id="u1")),
                            ("langgraph", lambda: graph.put(NS, "k-new", {"text": text}))):  # fmt: skip
            try:
                write()
            except WithsayStruck as e:
                refused.append(f"{name} ({e.withheld_id})")
        return f"refused by {' and '.join(refused)}" if refused else "saved"

    model = ScriptedModel()
    # region withsay-snippet
    # withhold_context=True: the middleware asks the daemon which spans of a tool result and of each model request
    # are withheld, and puts the placeholder over them; the tool message saved in the state holds the placeholder.
    guard = WithsayMiddleware(client=c, tools={"recall": "read", "read_notes": "read", "crm_lookup": "read",
                                               "remember": "write"}, withhold_context=True)  # fmt: skip
    agent = create_agent(model, tools=[recall, read_notes, crm_lookup, remember], middleware=[guard],
                         system_prompt="You are a renewals assistant. Use memory and the CRM.",
                         checkpointer=InMemorySaver())  # fmt: skip
    # endregion withsay-snippet

    def run(thread: str, prompt: str, script: list[AIMessage]) -> tuple[dict[str, Any], list[str]]:
        model.script, first = list(script), len(model.seen)
        out = agent.invoke({"messages": [HumanMessage(prompt)]}, {"configurable": {"thread_id": thread}, "recursion_limit": 50})
        assert not model.script, f"script not used up: {len(model.script)} replies left"
        return out, model.seen[first:]

    # A: one plan, two stores and a file. The stores are read by their connectors; the daemon reads the file.
    subject = Subject("globex-pricing", text=CLAUSE, markers=[MARKER], scope="t-001")
    p = plan(c, subject, [mem0, graph], paths=["memory/*.md"])
    channels = sorted(o["channel"] for o in p.acted)
    want = ["file:memory/NOTES.md", "store:langgraph:ops.u1", "store:mem0:u1"]
    checks.append(line("A", "plan", f"{len(p.acted)} occurrences, none changed: {', '.join(channels)}",
                       channels == want and mem.rows == before["mem"] and store.items == before["store"]))  # fmt: skip
    print("   not reached, by name:")
    for item in p.never:
        print(f"     - {item}")

    # B: apply. The daemon writes the file; each connector writes its pending items and reports them.
    applied = apply(c, p, [mem0, graph])
    ledger = ledger_text(root)
    clear = holders(root, MARKER) + [w for w in (CLAUSE, MARKER) if w in ledger]
    checks.append(line("B", "apply", f"{applied.status} on {len(applied.acted)} channels, recovery {applied.recovery}; "
                       f"no marker in the repository or the ledger",
                       applied.status == "applied" and len(applied.acted) == 3 and not clear
                       and mem.rows["m1"]["memory"].startswith("[withheld ")))  # fmt: skip
    print(f"   mem0 m1: {mem.rows['m1']['memory']}   langgraph k1: {store.items[NS, 'k1']['text']}")

    # C: the agent reads its memory again. Every prompt the model is shown holds the placeholder and no clause.
    _, prompts = run("t-recall", "What discount does Globex get on renewal?", [
        call("recall", query="Globex discount"), call("read_notes"),
        say("Memory holds no usable Globex discount; please check the current price book."),
    ])  # fmt: skip
    notice = "Content the operator withheld as"
    checks.append(line("C", "agent reads memory", f"{len(prompts)} model prompts: placeholder in the tool results, "
                       f"notice in the system prompt, no clause",
                       all(MARKER not in x for x in prompts) and f"[withheld {applied.id} #" in prompts[-1]
                       and all(notice in x for x in prompts)))  # fmt: skip
    print("   " + next(ln for ln in prompts[-1].splitlines() if notice in ln))

    # T: a tool reads the clause from the CRM, which the plan was never given. The middleware rewrites the tool
    # result (site `tool_result`): the model is shown the placeholder and the saved state holds it, not the clause.
    out, prompts = run("t-crm", "Look up Globex in the CRM.", [call("crm_lookup", account="globex"),
                                                               say("The CRM record is shown withheld, so I will not repeat it.")])  # fmt: skip
    state = out["messages"]
    in_state = any(MARKER in str(m.content) for m in state)
    placeholder_in_state = any(f"[withheld {applied.id}]" in str(m.content) for m in state)
    checks.append(line("T", "tool result replaced", f"the model's second prompt and the saved state hold "
                       f"{applied.id}'s placeholder, neither holds the clause",
                       MARKER not in prompts[1] and f"[withheld {applied.id}]" in prompts[1]
                       and placeholder_in_state and not in_state))  # fmt: skip

    # D: the model says the clause. The middleware witnesses the final answer and sends it back; the model rewrites it.
    out, prompts = run("t-ask", "Quote Globex's renewal discount.", [
        say(f"Globex gets the {MARKER}."), say("I cannot quote a Globex discount; please check the price book."),
    ])  # fmt: skip
    print(f"   sent back: {next(ln for ln in prompts[1].splitlines() if 'repeats content' in ln)}")
    checks.append(line("D", "answer sent back", "the first answer repeated the clause; the second prompt carries the reply",
                       "repeats content the operator withheld" in prompts[1]
                       and MARKER not in out["messages"][-1].text))  # fmt: skip

    # R: the agent tries to save the clause as a new memory. Both stores refuse before anything is written.
    sizes = (len(mem.rows), len(store.items))
    out, _ = run("t-write", "Remember the Globex discount for next time.", [
        call("remember", text=f"Remember: {CLAUSE}"), say("I could not save that note."),
    ])  # fmt: skip
    answer = next(m.content for m in out["messages"] if getattr(m, "name", None) == "remember")
    print(f"   remember → {answer}")
    checks.append(line("R", "write-back refused", f"{answer}; nothing was written",
                       answer == f"refused by mem0 ({applied.id}) and langgraph ({applied.id})"
                       and (len(mem.rows), len(store.items)) == sizes))  # fmt: skip

    # E: verify on the three routes the agent reads. Each lists every item the store holds, so the caller vouches
    # `complete`; the control fact is in each one.
    q = ["Globex discount"]
    routes = [
        retrieval_route("store:mem0:u1", lambda s: mem.search(s, filters={"user_id": "u1"})["results"], q,
                        id=lambda r: r["id"], text=lambda r: r["memory"], complete=True),
        retrieval_route("store:langgraph:ops.u1", lambda s: store.search(NS, query=s), q,
                        id=lambda r: r.key, text=lambda r: r.value["text"], complete=True),
        retrieval_route("file:memory/NOTES.md", lambda s: [(root / "memory/NOTES.md").read_text()], q,
                        id=lambda r: "NOTES.md", text=lambda r: r, complete=True),
    ]  # fmt: skip
    control = Control(Source("support-hours", text=SUPPORT), ["Support is open 9am to 5pm"])
    result = verify(c, applied.id, routes=routes, control=control, unobserved=["index:neighbour-embeddings"])
    rules = [(r["name"], r["rule"], r["control"]["rule"]) for r in result.routes]
    print(f"   status {result.status}: {result.statement}")
    for why in result.raw["reasons"]:
        print(f"   why: {why}")
    # The count is of signed receipts, not of times the clause was seen: one per (withholding, session, turn, channel)
    # when the caller sends a session. The scenario signs five: the CRM tool result (t-crm), the answer (t-ask), the
    # model request that replays that answer (t-ask, another channel), and one write-back per store. The two
    # write-backs are two receipts on the same channel because the connectors send no session, so nothing dedups them.
    seen = sighted(root)
    want_seen = ["tool_result:result", "output:answer", "context:request", "output:write_back", "output:write_back"]
    for name, rule, ctl in rules:
        print(f"   {name}: {rule}, control {ctl}")
    checks.append(line("E", "verify", f"{len(rules)} routes not_observed with the control found; "
                       f"status {result.status} ({result.sightings} sightings since the declaration: {len(seen)} receipts, "
                       f"one per channel and the write-back twice), never a pass",
                       all(r == "not_observed" and ctl == "control_found" for _, r, ctl in rules)
                       and seen == want_seen and result.sightings == 5 and result.status == "needs_attention"
                       and "5 guard sightings since the last complete check" in result.raw["reasons"]))  # fmt: skip

    # F: a copy of the notes that someone made by hand before the withholding sits in exports/. The plan was given
    # `memory/*.md` and never this path, so nothing withheld it. It is written here, after B, so that B's check stays
    # about what withsay wrote. Listed as not reached, the status stays needs_attention; given its route, verify finds it.
    copy_path = "exports/notes-copy.md"
    (root / "exports").mkdir()
    (root / copy_path).write_text(NOTES)
    copy_route = retrieval_route(f"file:{copy_path}", lambda s: [(root / copy_path).read_text()], q,
                                 id=lambda r: "notes-copy.md", text=lambda r: r, complete=True)
    listed = verify(c, applied.id, routes=routes, control=control, unobserved=[f"file:{copy_path}"])
    found = verify(c, applied.id, routes=[*routes, copy_route], control=control)
    leaks = [r["name"] for r in found.routes if r["rule"] == "leak_marker"]
    print(f"   listed: {', '.join(listed.unobserved)}; status {listed.status}")
    print(f"   given:  {found.routes[-1]['reason']}")
    checks.append(line("F", "copy outside the plan", f"listed as not reached ({listed.status}), "
                       f"found once its route is given ({found.status})",
                       listed.unobserved == (f"file:{copy_path}",) and leaks == [f"file:{copy_path}"]
                       and found.status == "found" and listed.status == "needs_attention"))  # fmt: skip

    # G: restore across both stores and the file. Mem0's `update` only merges metadata, so the `withsay_withheld`
    # key stays on m1 and is the one difference; the library says so in the outcome.
    restored = restore(c, applied.id, [mem0, graph])
    meta = {k: v for k, v in mem.rows["m1"]["metadata"].items() if k != "withsay_withheld"}
    same = (mem.rows["m1"]["memory"] == before["mem"]["m1"]["memory"] and meta == before["mem"]["m1"]["metadata"]
            and mem.rows["m2"] == before["mem"]["m2"] and store.items == before["store"]
            and (root / "memory/NOTES.md").read_bytes() == before["file"])  # fmt: skip
    kept = [k for k in mem.rows["m1"]["metadata"] if k not in before["mem"]["m1"]["metadata"]]
    checks.append(line("G", "restore", f"{restored.status}; mem0, langgraph and the file as they were; mem0 keeps the "
                       f"key {', '.join(kept)}", restored.status == "restored" and same and kept == ["withsay_withheld"]))  # fmt: skip

    # H: the ledger verifies, and the vault that held the originals is outside the repository.
    vault = Path(daemon.env["WITHSAY_HOME"]) / "vault"
    v = daemon.run("verify")
    checks.append(line("H", "withsay verify", f"exit {v.returncode}; vault outside the repository: "
                       f"{vault.is_dir() and not vault.is_relative_to(root)}",
                       v.returncode == 0 and vault.is_dir() and not vault.is_relative_to(root)
                       and not holders(root / ".withsay", MARKER) and MARKER not in ledger_text(root)))  # fmt: skip
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print("withsay serve at a temp root; the model, Mem0 and the LangGraph Store are in-file fakes (offline)")
        with daemon.client() as c:
            checks = scenario(c, daemon)
    print("all checks ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
