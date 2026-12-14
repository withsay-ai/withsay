#!/usr/bin/env python3
"""Print the CHANGELOG.md section of a release tag. Exit 1 when the tag is not v<workspace version> or has no section.

    python3 scripts/release/notes.py v1.2.3
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

from releaselib import labels


def section(tag: str, changelog: str, version: str) -> str:
    if tag != f"v{version}":
        raise ValueError(f"the tag {tag} is not v{version}, the workspace version in Cargo.toml")
    found = re.search(rf"^## {re.escape(version)} .*?\n(.*?)(?=^## |\Z)", changelog, re.M | re.S)
    if not found or not found[1].strip():
        raise ValueError(f"CHANGELOG.md has no section for {version}")
    return found[1].strip() + "\n"


def main(argv: list[str]) -> int:
    root = Path(__file__).resolve().parents[2]
    try:
        print(section(argv[1], (root / "CHANGELOG.md").read_text(), labels(root)["workspace_crates"]), end="")
    except (ValueError, IndexError, OSError) as e:
        print(f"notes: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
