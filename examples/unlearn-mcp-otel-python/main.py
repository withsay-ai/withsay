"""withsay unlearn + MCP and OpenTelemetry example (docs/design/unlearn.md section 13): `withsay mcp --withhold`
puts a placeholder over a subject in a tool result, and an `--otel-file` that quotes the subject is reported as a `log`
channel: found, and never edited. Offline.

    uv run main.py

Withsay acts at the application layer and cannot change model weights; the MCP client here is scripted. A fake "orders"
MCP server (this file run with --upstream) plays the system of record, which still holds the subject. The example starts
its own `withsay serve --otel-file` in a temp root with a temp HOME (`withsay.testing.Daemon`) and runs `withsay mcp` in
front of the fake server. Lines A to H run in order on one ledger; each prints one line and the run exits 1 if any check
fails.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Any

from withsay import unlearn as U
from withsay.revocation import Control, Source, resume_route, retrieval_route
from withsay.testing import Daemon

HERE = Path(__file__).resolve()

# The subject: a retired renewal credit. The marker is the sentence the agent must stop being shown.
MARKER = "Globex renewal credit of 400 euros"
SUBJECT_TEXT = f"Retired offer: the {MARKER} ended in June and must not be quoted again."
OTHER_MARKER = (
    "closed on the first Monday of September"  # the control fact: an authorised source the routes must still show
)
OTHER = f"The warehouse is {OTHER_MARKER}."
NOTE = f"# Globex account\nOffer on file: the {MARKER}.\nNext review in May. The warehouse is {OTHER_MARKER}.\n"

# --- the fake upstream MCP server (stdio, newline-delimited JSON-RPC): the system of record ------------------------

DOCS = [
    {"id": "crm-17", "text": f"Globex account: the {MARKER} applies at renewal. Support tier gold."},
    {"id": "calendar-3", "text": OTHER},
]
TOOLS = [
    {
        "name": "read_account",
        "description": "Read an account record.",
        "annotations": {"readOnlyHint": True},
        "inputSchema": {"type": "object", "properties": {"customer": {"type": "string"}}, "required": ["customer"]},
    },
    {
        "name": "search_docs",
        "description": "Search the account documents.",
        "annotations": {"readOnlyHint": True},
        "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]},
    },
]


def upstream() -> None:
    for line in sys.stdin:
        msg = json.loads(line)
        if "id" not in msg or "method" not in msg:
            continue  # notifications and responses need no reply
        method, params = msg["method"], msg.get("params") or {}
        if method == "initialize":
            result: dict[str, Any] = {
                "protocolVersion": params.get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "orders", "version": "0"},
            }
        elif method == "tools/list":
            result = {"tools": TOOLS}
        elif method == "tools/call" and params["name"] == "read_account":
            result = {"content": [{"type": "text", "text": DOCS[0]["text"]}]}
        elif method == "tools/call" and params["name"] == "search_docs":
            words = str((params.get("arguments") or {}).get("query", "")).lower().split()
            hits = [d for d in DOCS if any(w in d["text"].lower() for w in words)]
            result = {"content": [{"type": "text", "text": json.dumps(hits)}]}
        else:
            reply = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "method not found"}}
            print(json.dumps(reply), flush=True)
            continue
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)


# --- the scripted client ---------------------------------------------------------------------------------------------


class Proxy:
    """One MCP client connection through `withsay mcp [--withhold] -- python3 main.py --upstream`."""

    def __init__(self, binary: Path, root: Path, env: dict[str, str], session: str, *flags: str) -> None:
        cmd = [
            str(binary),
            "--root",
            str(root),
            "mcp",
            "--session",
            session,
            *flags,
            "--",
            sys.executable,
            str(HERE),
            "--upstream",
        ]
        self.proc = subprocess.Popen(cmd, env=env, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.next_id = 0
        self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "example-client", "version": "0"},
            },
        )
        self.notify("notifications/initialized")

    def request(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        assert self.proc.stdin and self.proc.stdout
        self.next_id += 1
        self.proc.stdin.write(
            json.dumps({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}) + "\n"
        )
        self.proc.stdin.flush()
        reply: dict[str, Any] = json.loads(self.proc.stdout.readline())
        assert reply.get("id") == self.next_id, reply
        return reply

    def notify(self, method: str) -> None:
        assert self.proc.stdin
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.proc.stdin.flush()

    def call(self, tool: str, **args: Any) -> dict[str, Any]:
        return self.request("tools/call", {"name": tool, "arguments": args})["result"]

    def text(self, tool: str, **args: Any) -> str:
        return str(self.call(tool, **args)["content"][0]["text"])

    def report(self, sentence: str) -> dict[str, Any]:
        claim = {"verb": "read", "object": "account", "id": "globex", "tool": "read_account", "text": sentence}
        return self.call("report_completion", claims=[claim])

    def close(self) -> int:
        assert self.proc.stdin
        self.proc.stdin.close()
        return self.proc.wait(10)


def line(letter: str, name: str, detail: str, ok: bool) -> bool:
    print(f"{letter} {name} … {detail} {'ok' if ok else 'FAIL'}")
    return ok


def scenarios(daemon: Any, binary: Path) -> list[bool]:
    root: Path = daemon.root
    env: dict[str, str] = daemon.env
    checks: list[bool] = []
    log = root / "otel.jsonl"
    note = root / "notes" / "globex.md"
    note.parent.mkdir()
    note.write_text(NOTE)
    client = daemon.client()
    print(U.HEADER)
    print("Withsay acts at the application layer: it cannot change model weights, and the client here is scripted.")

    def holders() -> set[str]:
        """Every file under the root, hidden ones too, whose bytes hold the subject."""
        return {str(p.relative_to(root)) for p in root.rglob("*") if p.is_file() and MARKER.encode() in p.read_bytes()}

    # Before any withholding: the agent reads the record through the proxy and says it. The OTel export and the ledger
    # quote the sentence, and the proxy's own session history keeps the tool result.
    flags = ("--otel-file", str(log))
    first = Proxy(binary, root, env, "before", *flags)
    seen_before = first.text("read_account", customer="globex")
    first.report(f"The Globex account has the {MARKER}.")
    first.close()
    log_first = log.read_bytes()
    queries = ["Globex renewal credit", "warehouse closing"]
    control = Control(Source("holiday-calendar", text=OTHER), [OTHER_MARKER])

    # A: plan finds the subject in the note and lists the export, the proxy's session history and the ledger, which it
    # cannot edit. Nothing changes.
    subject = U.Subject("globex-renewal-credit", text=SUBJECT_TEXT, markers=[MARKER])
    plan = U.plan(client, subject, paths=["notes/**"], recovery=True)
    acted = sorted(str(o["channel"]) for o in plan.acted)
    left = sorted(str(o["channel"]) for o in plan.not_reached)
    held = holders()
    spans = [json.loads(x) for x in log_first.decode().splitlines()]
    quoting = {
        a["key"]
        for s in spans
        for e in s["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["events"]
        for a in e["attributes"]
        if MARKER in a["value"].get("stringValue", "")
    }
    detail = f"acts on {', '.join(acted)}; found and not acted on: {', '.join(left)}; "
    detail += f"{len(plan.never)} things never reached; {plan.draft}"
    ok = (
        plan.status == "planned"
        and acted == ["file:notes/globex.md"]
        and left == ["ledger:receipts", "log:.withsay/mcp/before.jsonl", "log:otel.jsonl"]
    )
    ok = ok and plan.never == U.NOT_REACHED and note.read_text() == NOTE and quoting == {"withsay.claim.excerpt"}
    ok = ok and MARKER in seen_before and "otel.jsonl" in held
    unlisted = sorted(held - {"otel.jsonl", ".withsay/index.sqlite", "notes/globex.md", ".withsay/mcp/before.jsonl"})
    checks.append(line("A", "plan", detail, ok and not unlisted))
    for o in plan.not_reached:
        print(f"   found, not reached: {o['channel']}: {o['reason']}")
    print("   never reached:")
    for n in plan.never:
        print(f"     {n}")
    print(
        f"   {log.name} is an OTLP/JSON export of {len(spans)} span(s); it quotes the subject in: {', '.join(quoting)}"
    )
    print("   the record behind the MCP server still holds the subject: the plan cannot reach it")
    print("   .withsay/mcp/before.jsonl is a `withsay mcp` session history (the tool arguments and results the proxy saw):")
    print("   the plan lists it as a log, found and not edited; a search of the root finds nothing else")

    # B: apply writes the placeholder in the note; the new receipts hold no subject text; the export is not touched.
    before_ledger = (root / ".withsay" / "log" / "entries.jsonl").read_text()
    applied = U.apply(client, plan)
    w = applied.id
    new_receipts = (root / ".withsay" / "log" / "entries.jsonl").read_text()[len(before_ledger) :]
    same_log = log.read_bytes() == log_first
    detail = f"{w} {applied.status}, {len(applied.acted)} acted: the note; {log.name} unchanged: {same_log}; "
    detail += "the note holds no subject"
    ok = applied.status == "applied" and MARKER not in note.read_text() and MARKER not in new_receipts and same_log
    after = holders()
    ok = ok and "notes/globex.md" not in after and after <= {*held, ".withsay/index.sqlite"} - {"notes/globex.md"}
    checks.append(line("B", "apply", detail, ok))
    print(f"   files under the root that still hold the subject: {', '.join(sorted(after))}")
    print("   (the export, the ledger's stored excerpt and the earlier session history: none is a file apply wrote)")

    # C: the next run. Through `withsay mcp --withhold` the same call returns the placeholder; without it, the subject.
    with_flag = Proxy(binary, root, env, "after-withheld", *flags, "--withhold")
    shown = with_flag.text("read_account", customer="globex")
    searched = {q: json.loads(with_flag.text("search_docs", query=q)) for q in queries}
    with_flag.close()
    direct = Proxy(binary, root, env, "after-direct", *flags)
    unfiltered = direct.text("read_account", customer="globex")
    direct_hits = {q: json.loads(direct.text("search_docs", query=q)) for q in queries}
    direct.close()
    detail = f"--withhold: {shown!r}; the same call without it: the subject is shown ({MARKER in unfiltered})"
    ok = MARKER not in shown and f"[withheld {w}]" in shown and MARKER in unfiltered
    ok = ok and not any(MARKER in d["text"] for hits in searched.values() for d in hits)
    checks.append(line("C", "next run", detail, ok))

    # D: an answer that repeats the subject, reported through `report_completion`, is sent back. The proxy guards the
    # claims' sentences whenever --withhold is on; no --source is needed.
    gate = Proxy(binary, root, env, "answer", *flags, "--withhold")
    gate.text("read_account", customer="globex")
    reply = gate.report(f"The Globex account has the {MARKER}.")
    gate.close()
    said = reply["content"][0]["text"]
    held_now = holders()
    detail = f"isError {reply['isError']}; the model sees: {said!r}"
    ok = reply["isError"] is True and w in said and MARKER not in said
    ok = ok and ".withsay/mcp/after-withheld.jsonl" not in held_now and "notes/globex.md" not in held_now
    checks.append(line("D", "answer repeats it", detail, ok))
    print("   withsay cannot change what the model remembers: the reply is only sent back at the application layer")
    news = sorted(held_now - after)
    print(f"   new files that hold the subject: {', '.join(news)}: the history of the proxy without --withhold, and of")
    print("   the answer that was sent back; the history of the --withhold session holds the placeholder instead")

    # E: verify on the routes this app can test, with a control fact on the same route. Never a pass.
    def routes() -> list[dict[str, Any]]:
        # The upstream's search returns every match, so this caller vouches `complete` for the route it built.
        search = retrieval_route(
            "mcp:orders-withheld",
            lambda q: searched[q],
            queries,
            id=lambda d: d["id"],
            text=lambda d: d["text"],
            complete=True,
        )
        return [resume_route("file:notes/globex.md", note.read_bytes()), search]

    first_verify = U.verify(client, w, routes=routes(), control=control)
    again = U.verify(client, w, routes=routes(), control=control)
    ruled = all(r["rule"] == "not_observed" and r["control"]["rule"] == "control_found" for r in again.routes)
    detail = f"{', '.join(r['name'] for r in again.routes)}: not_observed, control found; status {again.status}"
    ok = ruled and again.status == "needs_attention" and first_verify.sightings == 3
    checks.append(line("E", "verify", detail, ok))
    print(
        f"   the status is needs_attention, not not_observed: {log.name}, the earlier session history and the ledger hold"
    )
    print(
        f"   the subject and were not reached; {first_verify.sightings} guard sightings since apply (a tool result in "
        "C's session, a tool result and the answer in D's)"
    )
    print(f"   {again.statement}")

    # F: the same record through a proxy with no --withhold is a route this run did not test: listed, then found.
    planted = retrieval_route(
        "mcp:orders-direct",
        lambda q: direct_hits[q],
        queries,
        id=lambda d: d["id"],
        text=lambda d: d["text"],
        complete=True,
    )
    listed = U.verify(client, w, routes=routes(), control=control, unobserved=["retrieval:mcp:orders-direct"])
    found = U.verify(client, w, routes=[*routes(), planted], control=control)
    hit = [r["name"] for r in found.routes if r["rule"] != "not_observed"]
    detail = f"route not given: {listed.status}, listed as unobserved: {', '.join(listed.unobserved)}; "
    detail += f"route given: {found.status} on {', '.join(hit)}"
    ok = listed.status in ("incomplete", "needs_attention") and "retrieval:mcp:orders-direct" in listed.unobserved
    checks.append(line("F", "planted copy", detail, ok and found.status == "found" and hit == ["mcp:orders-direct"]))

    # G: restore puts the note back byte-identical; the export was never edited; the proxy stops replacing.
    restored = U.restore(client, w)
    stopped = Proxy(binary, root, env, "after-restore", *flags, "--withhold")
    again_shown = stopped.text("read_account", customer="globex")
    stopped.close()
    appended_only = log.read_bytes().startswith(log_first)
    detail = f"{restored.status}; the note is byte-identical: {note.read_text() == NOTE}; "
    detail += f"--withhold shows the subject again: {MARKER in again_shown}"
    ok = restored.status == "restored" and note.read_text() == NOTE and MARKER in again_shown and appended_only
    checks.append(line("G", "restore", detail, ok))
    print(f"   {log.name} was found and never edited: its bytes from before the withholding are still its first bytes")

    # H: `withsay verify` on the ledger, and the vault is outside the repository.
    verify = daemon.run("--no-color", "verify")
    vault = Path(env["WITHSAY_HOME"]) / "vault"
    outside = root.resolve() not in vault.resolve().parents
    detail = f"exit {verify.returncode}; vault at WITHSAY_HOME/vault, outside the repository: {outside}"
    checks.append(line("H", "withsay verify", detail, verify.returncode == 0 and vault.is_dir() and outside))
    client.close()
    return checks


def main() -> int:
    binary = Path(os.environ.get("WITHSAY_BIN") or HERE.parents[2] / "target" / "debug" / "withsay")
    if not binary.is_file():
        print(f"no withsay binary at {binary}; build it or set WITHSAY_BIN", file=sys.stderr)
        return 2
    if os.environ.get("WITHSAY_SERVE"):
        print(
            "this example needs its own daemon (it writes files under the daemon root); unset WITHSAY_SERVE",
            file=sys.stderr,
        )
        return 2
    with Daemon(binary, serve_args=("--otel-file", "otel.jsonl")) as daemon:
        print("withsay serve --otel-file at a temp root; client: scripted (offline)")
        checks = scenarios(daemon, binary)
    print("every line ok" if all(checks) else "some checks FAILED")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    if sys.argv[1:] == ["--upstream"]:
        upstream()
    else:
        sys.exit(main())
