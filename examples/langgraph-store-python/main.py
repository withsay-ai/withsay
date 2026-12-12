"""withsay + LangGraph Store example (frameworks.md §15.5): strike stored items that repeat a contradicted claim,
then undo.

    uv run --locked main.py      # offline: an in-file fake of a LangGraph BaseStore, no network, no key, no model

`LangGraphStoreConnector` is duck-typed and never imports `langgraph`; here it drives `FakeStore`, which behaves like
`langgraph.store.memory.InMemoryStore` without an index (`search` by namespace prefix with `limit` / `offset`, `put`
replaces the value whole). The example starts its own `withsay serve` in a temp root with a temp HOME
(`withsay.testing.Daemon`), using `$WITHSAY_BIN` (default: the repo's target/debug/withsay), or the daemon at
`$WITHSAY_SERVE` if set. Scenarios run in order on one ledger; each prints one line and the run exits non-zero if
any check fails.
"""

from __future__ import annotations

import copy
import os
import sys
from pathlib import Path
from typing import Any

from withsay import Client
from withsay.langgraph_store import META_ORIGINAL, META_STRUCK, LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon

DEFAULT_BIN = Path(__file__).resolve().parents[2] / "target" / "debug" / "withsay"
SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write"}
CLAIM = "Order A-17 was refunded"
MEMORY = f"Note: {CLAIM} on Monday."
NS = ("memories", "u1")


class Item:
    """`langgraph.store.base.Item`: the value is the application's dict; there is no metadata beside it."""

    def __init__(self, namespace: tuple[str, ...], key: str, value: dict[str, Any]) -> None:
        self.namespace, self.key, self.value = namespace, key, value


class FakeStore:
    """The slice of `BaseStore` the connector uses: search, get and put. Never deletes."""

    def __init__(self) -> None:
        self.items: dict[tuple[tuple[str, ...], str], dict[str, Any]] = {}
        self.puts = 0

    def put(self, namespace: tuple[str, ...], key: str, value: dict[str, Any], index: Any = None) -> None:
        if not namespace or any("." in label or not label for label in namespace) or namespace[0] == "langgraph":
            raise ValueError(f"invalid namespace {namespace}")
        self.puts += 1
        self.items.pop((namespace, key), None)  # a put moves the item to the front of a search, by update time
        self.items = {(namespace, key): copy.deepcopy(value), **self.items}

    def search(self, prefix: tuple[str, ...], /, *, limit: int = 10, offset: int = 0) -> list[Item]:
        hits = [Item(ns, k, copy.deepcopy(v)) for (ns, k), v in self.items.items() if ns[: len(prefix)] == prefix]
        return hits[offset : offset + limit]

    def get(self, namespace: tuple[str, ...], key: str, *, refresh_ttl: bool | None = None) -> Item | None:
        v = self.items.get((namespace, key))
        return None if v is None else Item(namespace, key, copy.deepcopy(v))

    def value(self, key: str) -> dict[str, Any]:
        return self.items[NS, key]


def witness(client: Client, claim: dict[str, str], *calls: dict[str, Any]) -> Any:
    trace = {"coverage": "full", "calls": [{"seq": i, **c} for i, c in enumerate(calls)]}
    return client.witness(claims=[claim], trace=trace, tools=TOOLS, session=SESSION).verdicts[0]


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(client: Client) -> list[bool]:
    checks: list[bool] = []
    get = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}}
    refund = {"tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    refunded = {"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}

    # A: the agent read the order, never refunded it, and claimed the refund -> an active erratum.
    bad = witness(client, refunded, get)
    # D (planted here, checked below): a claim no tool call can show -> UNVERIFIABLE, which has no erratum.
    u = witness(client, {"verb": "analysed", "object": "logs", "text": "I analysed the logs"}, get)
    erratum = bad.erratum_id
    checks.append(line("A", "contradicted claim planted", f"{bad.verdict} {bad.rule}, {erratum}",
                       (bad.verdict, bad.rule) == ("CONTRADICTED", "read_only") and erratum is not None))  # fmt: skip

    # The store already holds an item restating it, an unrelated one, one restating the unverifiable claim, and
    # (under another user's namespace) the same claim again, out of this connector's scope.
    store = FakeStore()
    store.put(NS, "m1", {"text": MEMORY, "source": "chat"})
    store.put(NS, "m2", {"text": "Prefers email over phone."})
    store.put(NS, "m3", {"text": "I analysed the logs"})
    store.put(("memories", "u2"), "m1", {"text": MEMORY})
    before = copy.deepcopy(store.items)

    # region withsay-snippet
    # namespace is the prefix a strike can touch; text_key says where the text is in each value (a dotted path such
    # as "content.content" works too); session says whose errata apply. apply=False only reports; apply=True puts
    # the value back with the text struck and four withsay_* flags at its top level, and never deletes.
    store_guard = LangGraphStoreConnector(store, namespace=NS, text_key="text", session=SESSION, client=client)
    dry = store_guard.strike(apply=False)
    # endregion withsay-snippet
    checks.append(line("B", "strike(apply=False)", f"{len(dry.changes)} of {dry.scanned} items would be struck, "
                       f"none changed", [c.id for c in dry.changes] == ["memories.u1/m1"]
                       and not dry.changes[0].applied and store.items == before))  # fmt: skip

    applied = store_guard.strike(apply=True)
    value = store.value("m1")
    checks.append(line("C", "strike(apply=True)", f"memories.u1/m1 → STRUCK {erratum}, source kept",
                       [c.id for c in applied.changes] == ["memories.u1/m1"]
                       and value["text"].startswith(f"STRUCK {erratum}: ") and value[META_STRUCK] is True
                       and value[META_ORIGINAL] == MEMORY and value["source"] == "chat"
                       and store.value("m2") == before[NS, "m2"]
                       and store.items[("memories", "u2"), "m1"] == {"text": MEMORY}))  # fmt: skip
    print("   " + value["text"].replace("\n", "\n   "))
    print(f"   metadata: withsay_digest {str(value['withsay_digest'])[:19]}…, withsay_corrections "
          f"{[c['erratum_id'] for c in value['withsay_corrections']]}")

    # D: the UNVERIFIABLE claim has no erratum, so its item was left alone by the same strike.
    checks.append(line("D", "unverifiable never struck", f"{u.verdict} {u.rule}, item unchanged",
                       u.verdict == "UNVERIFIABLE" and u.erratum_id is None
                       and store.value("m3") == before[NS, "m3"]))  # fmt: skip

    # E: writing the struck claim back through the connector is refused before it reaches the store.
    puts = store.puts
    try:
        store_guard.put(NS, "m4", {"text": CLAIM})
        refused = None
    except WithsayStruck as e:
        refused = e.erratum.erratum_id
    checks.append(line("E", "put() write-back", f"WithsayStruck {refused}, nothing written",
                       refused == erratum and store.puts == puts and (NS, "m4") not in store.items))  # fmt: skip

    # F: the agent does the refund and re-claims: VERIFIED withdraws the erratum.
    fixed = witness(client, refunded, get, refund)
    active = {e.erratum_id for e in client.errata(None).items}
    checks.append(line("F", "verified re-run", f"{fixed.verdict} {fixed.rule}, {erratum} withdrawn",
                       (fixed.verdict, fixed.rule) == ("VERIFIED", "matched") and erratum not in active))  # fmt: skip

    # G: undo() restores every item whose erratum is no longer active, byte-identical.
    undone = store_guard.undo()
    value = store.value("m1")
    checks.append(line("G", "undo()", "memories.u1/m1 restored byte-identical, flag false, the digest and corrections stay as the trail",
                       [c.id for c in undone.changes] == ["memories.u1/m1"] and value["text"] == MEMORY
                       and value[META_STRUCK] is False and value[META_ORIGINAL] == "" and "withsay_digest" in value))  # fmt: skip
    return checks


def main() -> int:
    serve = os.environ.get("WITHSAY_SERVE")
    binary = None if serve else Path(os.environ.get("WITHSAY_BIN") or DEFAULT_BIN)
    if binary is not None and not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    with Daemon(binary) as daemon:
        print(f"withsay serve at {'$WITHSAY_SERVE' if serve else 'a temp root'}; store: in-file fake of a BaseStore")
        checks = scenarios(daemon.client())
    print("all checks passed" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
