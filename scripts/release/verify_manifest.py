#!/usr/bin/env python3
"""Re-hash every file a release manifest lists and report mismatches. Exit 1 on any problem.

Checks release-manifest.json (size and sha256 of each artifact), SHA256SUMS (each line, and that every artifact
and the manifest appear in it), and files in the directory that neither lists.
"""
import json
import sys
from pathlib import Path

from releaselib import MANIFEST, NOT_ARTIFACTS, SUMS, sha256_file


def verify(directory):
    d = Path(directory)
    problems, checked = [], 0
    try:
        manifest = json.loads((d / MANIFEST).read_text())
    except (OSError, ValueError) as e:
        return [f"UNREADABLE {MANIFEST}: {e}"], 0
    listed = set()
    for a in manifest.get("artifacts", []):
        name = a["name"]
        listed.add(name)
        p = d / name
        if not p.is_file():
            problems.append(f"MISSING {name}")
            continue
        checked += 1
        if p.stat().st_size != a["size"]:
            problems.append(f"SIZE {name}: manifest {a['size']}, file {p.stat().st_size}")
        got = sha256_file(p)
        if got != a["sha256"]:
            problems.append(f"MISMATCH {name}: manifest {a['sha256']}, file {got}")
    try:
        lines = [ln.split("  ", 1) for ln in (d / SUMS).read_text().splitlines() if ln.strip()]
    except OSError as e:
        problems.append(f"UNREADABLE {SUMS}: {e}")
        lines = []
    in_sums = set()
    for digest, name in lines:
        in_sums.add(name)
        p = d / name
        if not p.is_file():
            problems.append(f"MISSING {name} (named in {SUMS})")
        elif sha256_file(p) != digest:
            problems.append(f"MISMATCH {name} (against {SUMS})")
    for name in sorted((listed | {MANIFEST}) - in_sums):
        problems.append(f"NOT IN {SUMS}: {name}")
    for p in sorted(d.iterdir()):
        if p.is_file() and p.name not in listed and p.name not in NOT_ARTIFACTS:
            problems.append(f"UNLISTED {p.name}")
    return problems, checked


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: verify_manifest.py DIR")
    problems, checked = verify(sys.argv[1])
    for p in problems:
        print(p)
    print(f"{checked} files re-hashed, {len(problems)} problems")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
