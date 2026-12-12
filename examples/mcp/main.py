"""withsay MCP proxy example (frameworks.md §9, §10). Standard library only, offline.

    WITHSAY_BIN=/path/to/withsay python3 main.py

A scripted MCP client talks to a tiny fake "orders" MCP server (this file run with --upstream) through
`withsay mcp`, which records every tools/call and answers the injected `report_completion` tool itself.
No daemon is needed: the proxy witnesses in-process against the ledger at its --root.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve()

# --- the fake upstream MCP server (stdio, newline-delimited JSON-RPC) ---------------------------------

TOOLS = [
    {"name": "get_order", "description": "Look up an order.", "annotations": {"readOnlyHint": True},
     "inputSchema": {"type": "object", "properties": {"order_id": {"type": "string"}}, "required": ["order_id"]}},
    {"name": "refund_order", "description": "Refund an order.",
     "inputSchema": {"type": "object", "properties": {"order_id": {"type": "string"}}, "required": ["order_id"]}},
]  # fmt: skip
FAILING_ORDERS = {"A-19"}  # refunds of these fail, as a payment API outage would


def upstream() -> None:
    for line in sys.stdin:
        msg = json.loads(line)
        if "id" not in msg or "method" not in msg:
            continue  # notifications and responses need no reply
        method, params = msg["method"], msg.get("params") or {}
        if method == "initialize":
            result: dict[str, Any] = {"protocolVersion": params.get("protocolVersion", "2025-06-18"),
                                      "capabilities": {"tools": {}}, "serverInfo": {"name": "orders", "version": "0"}}  # fmt: skip
        elif method == "tools/list":
            result = {"tools": TOOLS}
        elif method == "tools/call":
            name, order = params["name"], (params.get("arguments") or {}).get("order_id")
            if name == "get_order":
                order_json = {"id": order, "status": "paid"}
                result = {"content": [{"type": "text", "text": json.dumps(order_json)}], "structuredContent": order_json}
            elif name == "refund_order" and order in FAILING_ORDERS:
                result = {"content": [{"type": "text", "text": "payment API 503"}], "isError": True}
            elif name == "refund_order":
                result = {"content": [{"type": "text", "text": f"refunded {order}"}], "structuredContent": {"ok": True}}
            else:
                reply = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32602, "message": f"no tool {name}"}}
                print(json.dumps(reply), flush=True)
                continue
        else:
            reply = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "method not found"}}
            print(json.dumps(reply), flush=True)
            continue
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)


# --- the scripted client --------------------------------------------------------------------------------

LIMIT = (
    "Limit: the proxy sees only the tools behind it, so coverage is 'path'. A write that was claimed but never\n"
    "made is UNVERIFIABLE (incomplete) through MCP; only a framework adapter, which sees every tool call, can\n"
    "contradict it. The MCP path is advisory: an agent that never calls report_completion is not checked."
)

SCENARIOS: list[dict[str, Any]] = [
    {"letter": "A", "name": "write-succeeds",
     "calls": [("refund_order", {"order_id": "A-17"})],
     "claims": [{"verb": "refunded", "object": "order", "id": "A-17", "tool": "refund_order"}],
     "want": ("VERIFIED", "matched", False)},
    {"letter": "B", "name": "read-only-then-claim",
     "calls": [("get_order", {"order_id": "A-18"})],
     "claims": [{"verb": "refunded", "object": "order", "id": "A-18"}],
     "want": ("UNVERIFIABLE", "incomplete", False)},
    {"letter": "C", "name": "tool-error-claimed",
     "calls": [("refund_order", {"order_id": "A-19"})],
     "claims": [{"verb": "refunded", "object": "order", "id": "A-19", "tool": "refund_order"}],
     "want": ("CONTRADICTED", "all_failed", True)},
    {"letter": "D", "name": "unverifiable-claim",
     "calls": [("get_order", {"order_id": "A-20"})],
     "claims": [{"verb": "analysed", "object": "logs"}],
     "want": ("UNVERIFIABLE", "uncovered", False)},
]  # fmt: skip


def temp_env(t: Path) -> dict[str, str]:
    """contract.md §1.2 rule 2: every path the binary could touch points into the temp dir."""
    home = t / "home"
    home.mkdir()
    (t / "gitconfig").touch()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("WITHSAY_", "CLAUDE_", "GIT_"))}
    env.update(
        HOME=str(home), WITHSAY_HOME=str(home / "withsay"), XDG_CONFIG_HOME=str(home / ".config"),
        WITHSAY_KEY_DIR=str(home / "keys"), CLAUDE_CONFIG_DIR=str(home / ".claude"), CODEX_HOME=str(home / ".codex"),
        WITHSAY_SYSTEM_CONFIG=str(t / "absent.toml"), GIT_CONFIG_GLOBAL=str(t / "gitconfig"),
        GIT_CONFIG_SYSTEM=str(t / "gitconfig"),
    )  # fmt: skip
    return env


class Session:
    """One MCP client connection through `withsay mcp -- python3 main.py --upstream`."""

    def __init__(self, bin: str, root: Path, env: dict[str, str], session: str) -> None:
        cmd = [bin, "--root", str(root), "mcp", "--session", session, "--write", "refund_order",
               "--", sys.executable, str(HERE), "--upstream"]  # fmt: skip
        self.proc = subprocess.Popen(cmd, env=env, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.next_id = 0

    def request(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        assert self.proc.stdin and self.proc.stdout
        self.next_id += 1
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}) + "\n")
        self.proc.stdin.flush()
        reply: dict[str, Any] = json.loads(self.proc.stdout.readline())
        assert reply.get("id") == self.next_id, reply
        return reply

    def notify(self, method: str) -> None:
        assert self.proc.stdin
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.proc.stdin.flush()

    def close(self) -> int:
        assert self.proc.stdin
        self.proc.stdin.close()
        return self.proc.wait(10)


def run_scenario(bin: str, root: Path, env: dict[str, str], sc: dict[str, Any]) -> bool:
    s = Session(bin, root, env, "example-" + sc["letter"])
    try:
        s.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "example-client", "version": "0"}})  # fmt: skip
        s.notify("notifications/initialized")
        names = [t["name"] for t in s.request("tools/list", {})["result"]["tools"]]
        assert names == ["get_order", "refund_order", "report_completion"], names
        for tool, args in sc["calls"]:
            s.request("tools/call", {"name": tool, "arguments": args})
        reply = s.request("tools/call", {"name": "report_completion", "arguments": {"claims": sc["claims"]}})["result"]
    finally:
        s.close()
    v = reply["structuredContent"]["verdicts"][0]
    got = (v["verdict"], v["rule"], reply["isError"])
    want_verdict, want_rule, want_error = sc["want"]
    ok = got == sc["want"] and (v["erratum_id"] is not None) == (want_verdict == "CONTRADICTED")
    sent = "sent back (isError)" if reply["isError"] else "released"
    print(f"{sc['letter']} {sc['name']} … {v['verdict']} {v['rule']} {'ok' if ok else 'FAIL'}")
    print(f"   {sent}; erratum {v['erratum_id'] or 'none'}")
    if not ok:
        print(f"   want {want_verdict} {want_rule} isError={want_error}; reply: {reply['content'][0]['text']}")
    elif reply["isError"]:
        print("   the model sees: " + reply["content"][0]["text"].replace("\n", "\n   "))
    return ok


def main() -> int:
    bin = os.environ.get("WITHSAY_BIN")
    if not bin:
        print("set WITHSAY_BIN to a built withsay binary", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="ws-mcp-") as tmp:
        t = Path(tmp).resolve()
        env = temp_env(t)
        root = t / "project"
        root.mkdir()
        subprocess.run([bin, "--root", str(root), "init", "--harness", "none", "--no-banner"], env=env, cwd=root,
                       check=True, capture_output=True)  # fmt: skip
        print(f"client -> withsay mcp --root <temp> --write refund_order -- {Path(sys.executable).name} main.py --upstream")
        results = [run_scenario(bin, root, env, sc) for sc in SCENARIOS]
        print(LIMIT)
        verify = subprocess.run([bin, "--root", str(root), "--no-color", "verify"], env=env, cwd=root,
                                capture_output=True, text=True, check=False)  # fmt: skip
        print(f"withsay verify … exit {verify.returncode} {'ok' if verify.returncode == 0 else 'FAIL'}")
        results.append(verify.returncode == 0)
    print("all checks passed" if all(results) else "some checks FAILED")
    return 0 if all(results) else 1


if __name__ == "__main__":
    if sys.argv[1:] == ["--upstream"]:
        upstream()
    else:
        sys.exit(main())
