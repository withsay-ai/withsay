#!/usr/bin/env python3
"""Writes docs/site/data/compat.json from the manifests; with --check, exits 1 when that file is stale.

The `live` block lists the memory providers and what the live-provider modules recorded for each, read from
docs/site/data/live-results.json (or the file given with --live). Without that file every row reads `not run`.

Standard library only (Python 3.11 or newer, for tomllib). Every value is read from the file named beside it; none is typed here, so a version
bumped in a manifest shows up as a stale table until this script runs again. It changes no number.
"""

from __future__ import annotations

import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
OUT = ROOT / "docs/site/data/compat.json"
LIVE = ROOT / "docs/site/data/live-results.json"  # written by tools/live-stores/results.py; absent until someone runs the modules
LIVE_SCHEMA = "withsay.live-results/1"
# id, label, the connector file each row is about. A row reads "not run" unless the results file has an entry for its id.
PROVIDERS = [
    ("mem0-oss", "Mem0 OSS", "clients/python/src/withsay/mem0.py"),
    ("mem0-platform", "Mem0 platform", "clients/python/src/withsay/mem0.py"),
    ("langgraph-inmemory", "LangGraph store, in memory", "clients/python/src/withsay/langgraph_store.py"),
    ("langgraph-sqlite", "LangGraph store, SQLite", "clients/python/src/withsay/langgraph_store.py"),
    ("graphiti", "Graphiti", "clients/python/src/withsay/graphiti.py"),
    ("pgvector", "pgvector", "clients/python/src/withsay/pgvector.py"),
]


def text(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


def one(rel: str, pattern: str) -> str:
    found = re.findall(pattern, text(rel), re.M)
    if len(found) != 1:
        sys.exit(f"compat: expected exactly one match of {pattern!r} in {rel}, found {len(found)}")
    return found[0]


def labels() -> list[dict[str, str]]:
    cargo = tomllib.loads(text("Cargo.toml"))["workspace"]["package"]["version"]
    py = tomllib.loads(text("clients/python/pyproject.toml"))["project"]["version"]
    ts = json.loads(text("clients/typescript/package.json"))["version"]
    protocol = one("crates/withsay-cli/src/engine.rs", r'"protocol":\s*(\d+)')
    predicate = one("crates/withsay-core/src/lib.rs", r'PREDICATE_TYPE: &str = "([^"]+)"')
    spec = one("spec/receipt-v1.0-rc1.md", r"^# Withsay receipt format, (.+)$")
    lineage = one("crates/withsay-lineage/src/model.rs", r'SCHEMA: &str = "([^"]+)"')
    if json.loads(text("spec/lineage/graph.schema.json"))["title"] != lineage:
        sys.exit("compat: spec/lineage/graph.schema.json and the lineage crate name different schemas")
    return [
        {"id": "workspace", "label": "Workspace and binary", "value": cargo, "source": "Cargo.toml",
         "versions": "the Rust workspace: the withsay binary, the daemon it runs, and every crate in crates/."},
        {"id": "python-client", "label": "Python client", "value": py, "source": "clients/python/pyproject.toml",
         "versions": "the withsay package for Python: the client, the framework adapters and the memory connectors."},
        {"id": "typescript-client", "label": "TypeScript client", "value": ts, "source": "clients/typescript/package.json",
         "versions": "the withsay package for TypeScript: the client, its adapters and the Mem0 connector."},
        {"id": "daemon-protocol", "label": "Daemon protocol", "value": protocol, "source": "crates/withsay-cli/src/engine.rs",
         "versions": "the newline-JSON protocol that withsay serve speaks, as health reports it. Additions are optional members; the number has not changed with them."},
        {"id": "receipt-predicate", "label": "Receipt predicate", "value": predicate, "source": "crates/withsay-core/src/lib.rs",
         "versions": "the predicateType written into every signed receipt. It is an identifier; nothing is served at it."},
        {"id": "receipt-spec", "label": "Receipt specification", "value": spec, "source": "spec/receipt-v1.0-rc1.md",
         "versions": "the written format of receipts, the Merkle log and checkpoints, for a verifier written without the Rust code."},
        {"id": "lineage-schema", "label": "Lineage document", "value": lineage, "source": "crates/withsay-lineage/src/model.rs",
         "versions": "the JSON document that withsay lineage --format json writes, and the one an evidence bundle carries."},
    ]


def live_run(found: list[dict], date: str) -> str:
    """One cell of the `live run` column: what the results file says about one provider, or `not run`."""
    ran = [e for e in found if e["held"] + e["failed"] > 0]
    if not ran:
        return "not run"
    cells = []
    for e in ran:
        counts = f"{e['held']} held, {e['failed']} failed, {e['skipped']} skipped"
        if e["kind"] == "double":
            cells.append(f"stand-in only, not a provider run ({e['language']}, {date}): {e['outcome']}, {counts}")
        else:
            cells.append(f"{e['outcome']} ({e['language']}, {date}, provider version {e['provider_version']}): {counts}")
    return "; ".join(cells)


def live_rows(results: Path = LIVE) -> list[dict[str, str]]:
    data = json.loads(results.read_text(encoding="utf-8")) if results.exists() else None
    if data is not None and data.get("schema") != LIVE_SCHEMA:
        sys.exit(f"compat: {results} does not carry the schema {LIVE_SCHEMA}")
    entries = data["entries"] if data else []
    date = data["date"] if data else ""
    rows = []
    for pid, label, source in PROVIDERS:
        if not (ROOT / source).exists():
            sys.exit(f"compat: {source} does not exist")
        rows.append({"id": pid, "label": label, "source": source,
                     "live_run": live_run([e for e in entries if e["provider"] == pid], date)})
    return rows


def render(results: Path = LIVE) -> str:
    return json.dumps({"labels": labels(), "live": live_rows(results)}, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def main(argv: list[str]) -> int:
    results = LIVE
    if argv[:1] == ["--live"] and len(argv) >= 2:  # a results file to read in place of the default one
        results, argv = Path(argv[1]).resolve(), argv[2:]
    if argv not in ([], ["--check"]):
        print("usage: compat.py [--live RESULTS.json] [--check]", file=sys.stderr)
        return 64
    want = render(results)
    if argv:
        have = OUT.read_text(encoding="utf-8") if OUT.exists() else None
        if have != want:
            print("compat: docs/site/data/compat.json is stale; run python3 docs/site/scripts/compat.py", file=sys.stderr)
            return 1
        print("compat: ok")
        return 0
    OUT.write_text(want, encoding="utf-8")
    print(f"compat: wrote {OUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
