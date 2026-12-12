#!/usr/bin/env python3
"""Turns the JUnit files of the live modules into `live-results.json`, the file `docs/site/scripts/compat.py` reads.

    results.py entry --provider ID --language python|typescript --kind live|double \\
                     --provider-version V --junit FILE            prints one entry as JSON
    results.py merge --where TEXT [--date YYYY-MM-DD] --out FILE ENTRY.json ...

An entry counts what ran. `held` is a case that ran and held, `failed` one that ran and did not, `skipped` one that
was skipped; with nothing run the outcome is `not run`. `--kind double` marks a run on a stand-in (the strict fakes of
this repository): it is never a result for the provider. A merged file carries a `scope` block saying where it ran
and a `not_established` list, as every report of this repository does. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import sys
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

SCHEMA = "withsay.live-results/1"
NOT_ESTABLISHED = [
    "That the daemon was exercised: these runs use an in-process stand-in for it, not withsay serve.",
    "Any provider version other than the one named on the row.",
    "Any case outside spec/conformance/clients.",
    "The store's own search in the recheck cases of a module that does not run the native-search case.",
    "Concurrent writers, large stores and provider outages.",
]


def count(junit: Path) -> dict[str, Any]:
    held = failed = skipped = 0
    reasons: set[str] = set()
    for case in ET.parse(junit).getroot().iter("testcase"):
        if (skip := case.find("skipped")) is not None:
            skipped += 1
            reasons.add((skip.get("message") or skip.text or "").strip()[:300])
        elif case.find("failure") is not None or case.find("error") is not None:
            failed += 1
        else:
            held += 1
    outcome = "not run" if held + failed == 0 else "failed" if failed else "held"
    return {"held": held, "failed": failed, "skipped": skipped, "outcome": outcome, "skip_reasons": sorted(reasons - {""})}


def entry(args: argparse.Namespace) -> dict[str, Any]:
    return {
        "provider": args.provider,
        "language": args.language,
        "kind": args.kind,
        "provider_version": args.provider_version,
        **count(Path(args.junit)),
    }


def merge(args: argparse.Namespace) -> dict[str, Any]:
    entries = [json.loads(Path(p).read_text("utf-8")) for p in args.entries]
    return {
        "schema": SCHEMA,
        "date": args.date or datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        "scope": {"where": args.where, "daemon": "in-process stand-in"},
        "not_established": NOT_ESTABLISHED,
        "entries": entries,
    }


def main(argv: list[str]) -> int:
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = top.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("entry")
    e.add_argument("--provider", required=True)
    e.add_argument("--language", required=True, choices=["python", "typescript"])
    e.add_argument("--kind", required=True, choices=["live", "double"])
    e.add_argument("--provider-version", required=True)
    e.add_argument("--junit", required=True)
    m = sub.add_parser("merge")
    m.add_argument("--where", required=True)
    m.add_argument("--date")
    m.add_argument("--out", required=True)
    m.add_argument("entries", nargs="+")
    args = top.parse_args(argv)
    if args.cmd == "entry":
        print(json.dumps(entry(args), indent=2, sort_keys=True))
    else:
        Path(args.out).write_text(json.dumps(merge(args), indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
