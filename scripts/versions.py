#!/usr/bin/env python3
"""Reads every version label in this repository, prints a table, and checks the labels against a policy file.

Standard library only (Python 3.11 or newer, for tomllib). Every value is read from the file named beside it; none is
typed here. The script records and compares labels. It does not choose a number and it changes no file.

The readme.* and roadmap.* labels are kept in versions.labels.json. While README.md has the heading '### Version labels'
they are read from the README as well, and any difference between the two exits 1, with or without --check.

    python3 scripts/versions.py                      print the table
    python3 scripts/versions.py --policy FILE        also print what differs from FILE
    python3 scripts/versions.py --check              same, and exit 1 when anything differs (default FILE: versions.policy.json)
    python3 scripts/versions.py --bin PATH           also read `PATH -V` (runs the binary; nothing else)
    python3 scripts/versions.py --health FILE        also read a saved `health` reply from the daemon (JSON)

Exit codes: 0 the labels match the policy, 1 they differ (from the policy, or between the README and
versions.labels.json), 2 a label could not be read, 64 bad usage.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]

# Globs of the files read, relative to the root. The tests copy exactly these into a scratch tree.
SOURCE_GLOBS = [
    "Cargo.toml", "xtask/Cargo.toml", "crates/*/Cargo.toml",
    "clients/python/pyproject.toml", "clients/python/src/withsay/__init__.py", "clients/python/src/withsay/_proto.py",
    "clients/typescript/package.json", "clients/typescript/src/index.ts", "clients/typescript/src/proto.ts",
    "crates/withsay-cli/src/engine.rs", "crates/withsay-cli/src/serve.rs", "crates/withsay-core/src/lib.rs",
    "crates/withsay-lineage/src/model.rs",
    "spec/schemas/*.json", "spec/lineage/graph.schema.json", "spec/receipt-*.md", "README.md", "versions.labels.json",
]

LABELS = "versions.labels.json"

# Row name in the version-label table -> label id. The 'Roadmap rows' row gives two more.
TABLE_ROWS = {
    "Workspace crates": "readme.workspace", "Python client": "readme.python", "TypeScript client": "readme.typescript",
    "Daemon protocol": "readme.protocol", "Receipt format": "readme.receipt_format", "Lineage document": "readme.lineage",
}


class LabelError(Exception):
    """A label could not be read from the place it lives."""


def _text(root: Path, rel: str) -> str:
    try:
        return (root / rel).read_text(encoding="utf-8")
    except OSError as e:
        raise LabelError(f"cannot read {rel}: {e.strerror}") from e


def _one(root: Path, rel: str, pattern: str) -> str:
    found = re.findall(pattern, _text(root, rel), re.M)
    if len(found) != 1:
        raise LabelError(f"expected exactly one match of {pattern!r} in {rel}, found {len(found)}")
    return found[0]


def _json(root: Path, rel: str):
    try:
        return json.loads(_text(root, rel))
    except json.JSONDecodeError as e:
        raise LabelError(f"{rel} is not JSON: {e}") from e


def _toml(root: Path, rel: str):
    try:
        return tomllib.loads(_text(root, rel))
    except tomllib.TOMLDecodeError as e:
        raise LabelError(f"{rel} is not TOML: {e}") from e


def _readme_table(root: Path) -> dict[str, str]:
    """Rows of the README 'Version labels' table: label name -> the Value cell."""
    out: dict[str, str] = {}
    start = re.search(r"^### Version labels$", _text(root, "README.md"), re.M)
    if not start:
        raise LabelError("README.md has no 'Version labels' heading")
    for line in _text(root, "README.md")[start.end():].splitlines():
        if line.startswith("## "):
            break
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) >= 2 and line.startswith("|") and cells[0] not in ("Label", "---"):
            out[cells[0]] = cells[1]
    return out


def _roadmap_rows(root: Path) -> list[str]:
    """First column of the README milestone table, rows named exactly vN.M (a row such as v0.10+ is a plan, not a row)."""
    rows = []
    for line in _text(root, "README.md").splitlines():
        m = re.match(r"\|\s*(v\d+\.\d+)\s*\|", line)
        if m:
            rows.append(m.group(1))
    if not rows:
        raise LabelError("README.md has no milestone rows")
    return rows


def _readme_has_tables(root: Path) -> bool:
    return bool(re.search(r"^### Version labels$", _text(root, "README.md"), re.M))


def _labels_file(root: Path) -> tuple[dict[str, str], list[str]]:
    """versions.labels.json: (row name -> Value cell, milestone names)."""
    doc = _json(root, LABELS)
    doc = doc if isinstance(doc, dict) else {}
    table, rows = doc.get("labels"), doc.get("milestones")
    if not (isinstance(table, dict) and all(isinstance(v, str) for v in table.values())):
        raise LabelError(f"{LABELS} has no 'labels' object of strings")
    if not (isinstance(rows, list) and rows and all(isinstance(r, str) and re.fullmatch(r"v\d+\.\d+", r) for r in rows)):
        raise LabelError(f"{LABELS} has no 'milestones' list of vN.M names")
    return table, rows


def split_sources(root: Path) -> list[str]:
    """While README.md has the tables, each difference between them and versions.labels.json."""
    if not _readme_has_tables(root):
        return []
    table, rows = _labels_file(root)
    readme, readme_rows = _readme_table(root), _roadmap_rows(root)
    ids = {**TABLE_ROWS, "Roadmap rows": "readme.roadmap_first, readme.roadmap_last"}
    found = [
        f"{ids.get(name, 'no label id')}: row {name!r} is {readme.get(name)!r} in README.md and {table.get(name)!r} in {LABELS}"
        for name in sorted(readme.keys() | table.keys())
        if readme.get(name) != table.get(name)
    ]
    if readme_rows != rows:
        found.append(f"roadmap.rows: README.md has {','.join(readme_rows)!r}, {LABELS} has {','.join(rows)!r}")
    return found


def read_labels(root: Path) -> dict[str, tuple[str, str]]:
    """Returns {label id: (value, source)}. Values are strings; a list is joined by commas."""
    L: dict[str, tuple[str, str]] = {}

    def put(key: str, value, source: str) -> None:
        L[key] = (str(value), source)

    ws = _toml(root, "Cargo.toml")["workspace"]["package"]["version"]
    put("workspace.version", ws, "Cargo.toml")
    for manifest in sorted(
        [*(root / "crates").glob("*/Cargo.toml"), root / "xtask" / "Cargo.toml"], key=lambda p: p.parent.name
    ):
        rel = str(manifest.relative_to(root))
        pkg = _toml(root, rel)["package"]
        v = pkg["version"]
        inherits = isinstance(v, dict) and v.get("workspace") is True
        put(f"crate.{pkg['name']}", ws if inherits else v, rel + (" (inherits the workspace)" if inherits else ""))

    put("python.package", _toml(root, "clients/python/pyproject.toml")["project"]["version"], "clients/python/pyproject.toml")
    put("python.module", _one(root, "clients/python/src/withsay/__init__.py", r'^__version__ = "([^"]+)"'),
        "clients/python/src/withsay/__init__.py")
    put("typescript.package", _json(root, "clients/typescript/package.json")["version"], "clients/typescript/package.json")
    put("typescript.module", _one(root, "clients/typescript/src/index.ts", r"^export const VERSION = '([^']+)'"),
        "clients/typescript/src/index.ts")

    put("protocol.daemon", _one(root, "crates/withsay-cli/src/engine.rs", r'"protocol":\s*(\d+)'), "crates/withsay-cli/src/engine.rs")
    put("protocol.daemon_refusal", _one(root, "crates/withsay-cli/src/serve.rs", r'"protocol version (\d+) only"'),
        "crates/withsay-cli/src/serve.rs")
    put("protocol.python", _one(root, "clients/python/src/withsay/_proto.py", r"^PROTOCOL = (\d+)"), "clients/python/src/withsay/_proto.py")
    put("protocol.typescript", _one(root, "clients/typescript/src/proto.ts", r"^export const PROTOCOL = (\d+)"),
        "clients/typescript/src/proto.ts")

    put("receipt.predicate_type", _one(root, "crates/withsay-core/src/lib.rs", r'PREDICATE_TYPE: &str = "([^"]+)"'),
        "crates/withsay-core/src/lib.rs")
    put("receipt.statement_schema", _json(root, "spec/schemas/statement.schema.json")["properties"]["predicateType"]["const"],
        "spec/schemas/statement.schema.json")
    for schema in sorted((root / "spec/schemas").glob("*.schema.json")):
        rel = str(schema.relative_to(root))
        put(f"spec.schema_id.{schema.name.removesuffix('.schema.json')}", _json(root, rel)["$id"], rel)
    for doc in sorted((root / "spec").glob("receipt-*.md")):
        rel = str(doc.relative_to(root))
        put(f"spec.doc.{doc.stem}", _one(root, rel, r"^# (.+)$"), rel)

    put("lineage.schema_rust", _one(root, "crates/withsay-lineage/src/model.rs", r'SCHEMA: &str = "([^"]+)"'),
        "crates/withsay-lineage/src/model.rs")
    put("lineage.schema_title", _json(root, "spec/lineage/graph.schema.json")["title"], "spec/lineage/graph.schema.json")
    put("lineage.schema_enum", ",".join(_json(root, "spec/lineage/graph.schema.json")["properties"]["schema"]["enum"]),
        "spec/lineage/graph.schema.json")

    if _readme_has_tables(root):
        table, rows = _readme_table(root), _roadmap_rows(root)
        rows_source, table_name, table_source = "README.md", "README.md 'Version labels' table", "README.md (Version labels table)"
    else:
        table, rows = _labels_file(root)
        rows_source = table_name = table_source = LABELS
    put("roadmap.rows", ",".join(rows), rows_source)
    key = lambda r: tuple(int(n) for n in r[1:].split("."))  # noqa: E731
    put("roadmap.first", min(rows, key=key), rows_source)
    put("roadmap.last", max(rows, key=key), rows_source)

    for name, key_id in TABLE_ROWS.items():
        if name not in table:
            raise LabelError(f"{table_name} has no row {name!r}")
        m = re.search(r"`([^`]+)`", table[name])
        if not m:
            raise LabelError(f"{table_name} row {name!r} has no backticked value")
        put(key_id, m.group(1), table_source)
    m = re.fullmatch(r"`(v\d+\.\d+)` to `(v\d+\.\d+)`", table.get("Roadmap rows", ""))
    if not m:
        raise LabelError(f"{table_name} has no row 'Roadmap rows' of the form `vA` to `vB`")
    put("readme.roadmap_first", m.group(1), table_source)
    put("readme.roadmap_last", m.group(2), table_source)
    return L


def read_binary(path: str) -> dict[str, tuple[str, str]]:
    out = subprocess.run([path, "-V"], capture_output=True, text=True, timeout=30, check=False)
    m = re.search(r"(\d+\.\d+\.\d+\S*)\s*$", out.stdout.strip())
    if out.returncode != 0 or not m:
        raise LabelError(f"`{path} -V` gave no version (exit {out.returncode})")
    return {"binary.version": (m.group(1), f"{path} -V")}


def read_health(path: str) -> dict[str, tuple[str, str]]:
    try:
        reply = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as e:
        raise LabelError(f"cannot read a health reply from {path}: {e}") from e
    reply = reply.get("result", reply) if isinstance(reply, dict) else {}
    if "version" not in reply or "protocol" not in reply:
        raise LabelError(f"{path} has no version and protocol members")
    return {"health.version": (str(reply["version"]), path), "health.protocol": (str(reply["protocol"]), path)}


def compare(labels: dict[str, tuple[str, str]], policy: dict, live: set[str]) -> list[str]:
    """Findings, one string each. A label read from a file must equal the policy value; live labels are held to the groups."""
    found: list[str] = []
    want = policy.get("labels", {})
    for k, (v, src) in labels.items():
        if k in live:
            continue
        if k not in want:
            found.append(f"{k} = {v!r} ({src}) is not in the policy")
        elif want[k] != v:
            found.append(f"{k}: the policy records {want[k]!r}, {src} has {v!r}")
    found += [f"{k}: the policy names a label that is not read from the tree" for k in want if k not in labels]
    for group in policy.get("agree", []):
        seen = {k: labels[k][0] for k in group if k in labels}
        if len(set(seen.values())) > 1:
            found.append("labels that name one thing differ: " + ", ".join(f"{k} = {v!r}" for k, v in seen.items()))
    return found


def table(labels: dict[str, tuple[str, str]]) -> str:
    w = max(len(k) for k in labels)
    v = max(len(x[0]) for x in labels.values())
    return "\n".join(f"{k:<{w}}  {val:<{v}}  {src}" for k, (val, src) in labels.items())


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--root", default=str(REPO), help="tree to read (default: this repository)")
    ap.add_argument("--policy", metavar="FILE", help="policy file to compare against")
    ap.add_argument("--check", action="store_true", help="exit 1 when the labels differ from the policy")
    ap.add_argument("--bin", metavar="PATH", help="a withsay binary; its -V output is read")
    ap.add_argument("--health", metavar="FILE", help="a saved daemon health reply (JSON)")
    try:
        a = ap.parse_args(argv)
    except SystemExit as e:
        return 64 if e.code else 0
    root = Path(a.root).resolve()
    try:
        labels = read_labels(root)
        live = {}
        if a.bin:
            live.update(read_binary(a.bin))
        if a.health:
            live.update(read_health(a.health))
        labels.update(live)
        split = split_sources(root)
        print(table(labels))
        if not (a.policy or a.check):
            for f in split:
                print(f"differs: {f}")
            return 1 if split else 0
        policy_path = Path(a.policy) if a.policy else root / "versions.policy.json"
        try:
            policy = json.loads(policy_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as e:
            raise LabelError(f"cannot read the policy {policy_path}: {e}") from e
        findings = split + compare(labels, policy, set(live))
    except LabelError as e:
        print(f"versions: {e}", file=sys.stderr)
        return 2
    print()
    if not findings:
        print(f"versions: the labels match the policy (status: {policy.get('status', 'not stated')})")
        return 0
    for f in findings:
        print(f"differs: {f}")
    print(f"versions: {len(findings)} difference(s)")
    return 1 if split or a.check else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
