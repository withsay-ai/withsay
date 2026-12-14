#!/usr/bin/env python3
"""Reads every version label in this repository, prints a table, and checks the labels against a policy file.

Standard library only (Python 3.11 or newer, for tomllib). Every value is read from the file named beside it; none is
typed here. The script records and compares labels. It does not choose a number and it changes no file.

    python3 scripts/versions.py                      print the table
    python3 scripts/versions.py --policy FILE        also print what differs from FILE
    python3 scripts/versions.py --check              same, and exit 1 when anything differs (default FILE: versions.policy.json)
    python3 scripts/versions.py --bin PATH           also read `PATH -V` (runs the binary; nothing else)
    python3 scripts/versions.py --health FILE        also read a saved `health` reply from the daemon (JSON)

Exit codes: 0 the labels match the policy, 1 they differ, 2 a label could not be read, 64 bad usage.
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
    "spec/schemas/*.json", "spec/lineage/graph.schema.json", "spec/receipt-*.md", "REFERENCE.md",
]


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
    """Rows of the REFERENCE.md 'Version labels' table: label name -> the Value cell."""
    out: dict[str, str] = {}
    start = re.search(r"^### Version labels$", _text(root, "REFERENCE.md"), re.M)
    if not start:
        raise LabelError("REFERENCE.md has no 'Version labels' heading")
    for line in _text(root, "REFERENCE.md")[start.end():].splitlines():
        if line.startswith("## "):
            break
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) >= 2 and line.startswith("|") and cells[0] not in ("Label", "---"):
            out[cells[0]] = cells[1]
    return out


def _roadmap_rows(root: Path) -> list[str]:
    """First column of the REFERENCE.md milestone table, rows named exactly vN.M (a row such as v0.10+ is a plan, not a row)."""
    rows = []
    for line in _text(root, "REFERENCE.md").splitlines():
        m = re.match(r"\|\s*(v\d+\.\d+)\s*\|", line)
        if m:
            rows.append(m.group(1))
    if not rows:
        raise LabelError("REFERENCE.md has no milestone rows")
    return rows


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

    rows = _roadmap_rows(root)
    put("roadmap.rows", ",".join(rows), "REFERENCE.md")
    key = lambda r: tuple(int(n) for n in r[1:].split("."))  # noqa: E731
    put("roadmap.first", min(rows, key=key), "REFERENCE.md")
    put("roadmap.last", max(rows, key=key), "REFERENCE.md")

    table = _readme_table(root)
    for name, key_id in [
        ("Workspace crates", "readme.workspace"), ("Python client", "readme.python"), ("TypeScript client", "readme.typescript"),
        ("Daemon protocol", "readme.protocol"), ("Receipt format", "readme.receipt_format"), ("Lineage document", "readme.lineage"),
    ]:
        if name not in table:
            raise LabelError(f"REFERENCE.md 'Version labels' table has no row {name!r}")
        m = re.search(r"`([^`]+)`", table[name])
        if not m:
            raise LabelError(f"REFERENCE.md 'Version labels' row {name!r} has no backticked value")
        put(key_id, m.group(1), "REFERENCE.md (Version labels table)")
    m = re.fullmatch(r"`(v\d+\.\d+)` to `(v\d+\.\d+)`", table.get("Roadmap rows", ""))
    if not m:
        raise LabelError("REFERENCE.md 'Version labels' table has no row 'Roadmap rows' of the form `vA` to `vB`")
    put("readme.roadmap_first", m.group(1), "REFERENCE.md (Version labels table)")
    put("readme.roadmap_last", m.group(2), "REFERENCE.md (Version labels table)")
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
        print(table(labels))
        if not (a.policy or a.check):
            return 0
        policy_path = Path(a.policy) if a.policy else root / "versions.policy.json"
        try:
            policy = json.loads(policy_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as e:
            raise LabelError(f"cannot read the policy {policy_path}: {e}") from e
        findings = compare(labels, policy, set(live))
    except LabelError as e:
        print(f"versions: {e}", file=sys.stderr)
        return 2
    print()
    if not findings:
        print(f"versions: the labels match the policy (status: {policy.get('status', 'not stated')})")
        return 0
    for f in findings:
        print(f"differs: {f}")
    print(f"versions: {len(findings)} difference(s) from the policy")
    return 1 if a.check else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
