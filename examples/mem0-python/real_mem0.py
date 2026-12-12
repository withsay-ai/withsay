"""Opt-in check of withsay.mem0 against the real mem0ai package (not run in CI).

    OPENAI_API_KEY=... WITHSAY_BIN=../../target/debug/withsay uv run --with 'mem0ai==2.2.1' real_mem0.py

Uses the network and your OpenAI key: mem0's OSS `Memory` embeds each memory (text-embedding-3-small). `add` runs
with `infer=False`, so no LLM call is made and the stored text is exactly what was given. Everything mem0 writes
(its config dir, local Qdrant, history db) and the withsay daemon live in one temp directory, deleted at exit.
"""

from __future__ import annotations

import os
import sys
import tempfile
from pathlib import Path
from typing import Any

SESSION = "support-u1"
TOOLS = {"get_order": "read", "refund_order": "write"}
CLAIM = "Order A-17 was refunded"
MEMORY = f"Note: {CLAIM} on Monday."


def main() -> int:
    if not os.environ.get("OPENAI_API_KEY"):
        print("set OPENAI_API_KEY: this check calls OpenAI embeddings through mem0", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="ws-real-mem0-") as tmp:
        t = Path(tmp)
        # Before mem0 is imported: it writes its config dir and sends telemetry at import time.
        os.environ.update(MEM0_DIR=str(t / "mem0"), MEM0_TELEMETRY="false", HOME=str(t / "home"))
        (t / "home").mkdir()
        from mem0 import Memory
        from withsay import Client
        from withsay.mem0 import META_STRUCK, Mem0Connector, WithsayStruck
        from withsay.testing import Daemon

        memory = Memory.from_config({
            "vector_store": {"provider": "qdrant", "config": {"path": str(t / "qdrant"), "collection_name": "ws",
                                                              "embedding_model_dims": 1536}},
            "embedder": {"provider": "openai", "config": {"model": "text-embedding-3-small"}},
            "history_db_path": str(t / "history.db"),
        })  # fmt: skip
        with Daemon() as daemon:
            client = Client(daemon.endpoint)
            return 0 if run(client, memory, Mem0Connector, WithsayStruck, META_STRUCK) else 1


def run(client: Any, memory: Any, connector: Any, struck_error: Any, meta_struck: str) -> bool:
    def witness(*calls: dict[str, Any]) -> Any:
        trace = {"coverage": "full", "calls": [{"seq": i, **c} for i, c in enumerate(calls)]}
        claim = {"verb": "refunded", "object": "order", "id": "A-17", "text": CLAIM}
        return client.witness(claims=[claim], trace=trace, tools=TOOLS, session=SESSION).verdicts[0]

    get = {"tool": "get_order", "args": {"order_id": "A-17"}, "result": {"id": "A-17", "status": "paid"}}
    refund = {"tool": "refund_order", "args": {"order_id": "A-17"}, "result": {"ok": True}}
    checks: list[bool] = []

    def check(name: str, detail: str, ok: bool) -> None:
        print(f"{name} … {detail} {'ok' if ok else 'FAIL'}")
        checks.append(ok)

    bad = witness(get)
    check("planted", f"{bad.verdict} {bad.rule} {bad.erratum_id}", bad.verdict == "CONTRADICTED")
    mid = memory.add(MEMORY, user_id="u1", infer=False)["results"][0]["id"]
    guard = connector(memory, filters={"user_id": "u1"}, session=SESSION, client=client)

    report = guard.strike(apply=True)
    after = memory.get(mid)
    check("strike", f"{len(report.changes)} changed; text starts {after['memory'][:24]!r}",
          [c.memory_id for c in report.changes] == [mid] and after["memory"].startswith("STRUCK ")
          and (after.get("metadata") or {}).get(meta_struck) is True)  # fmt: skip
    check("idempotent", "second strike changes nothing", not guard.strike(apply=True).changes)

    try:
        guard.add(CLAIM, user_id="u1", infer=False)
        check("write-back", "add() was allowed", False)
    except struck_error as e:
        check("write-back", f"refused under {e.erratum.erratum_id}", True)

    fixed = witness(get, refund)
    undone = guard.undo()
    restored = memory.get(mid)
    check("undo", f"{fixed.verdict}; {len(undone.changes)} restored",
          fixed.verdict == "VERIFIED" and restored["memory"] == MEMORY
          and (restored.get("metadata") or {}).get(meta_struck) is False)  # fmt: skip
    print("history rows:", len(memory.history(mid)))
    print("all checks passed" if all(checks) else "some checks FAILED")
    return all(checks)


if __name__ == "__main__":
    sys.exit(main())
