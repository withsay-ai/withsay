#!/usr/bin/env python3
"""The release gate: a decision must be about exactly these files and must allow the claim.

    check_candidate.py --dist DIR --write-candidate candidate.json   what `python3 -m support decide --candidate` reads
    check_candidate.py --dist DIR --decision release-decision.json   the gate

DIR holds the built files with release-manifest.json and SHA256SUMS. The candidate is the commit of --root, the docs,
examples and bench commits it pins, the digest of every file and the manifest's build time. The required checks are
those of the support profile in the pinned bench tools. The gate fails closed: anything missing or unreadable blocks.
It does not show who wrote the decision: it is as trustworthy as the place it was read from.

Exit codes: 0 the decision allows this candidate, 1 it does not, 2 bad usage.
"""
import argparse
import json
import subprocess
import sys
from datetime import datetime
from pathlib import Path

import verify_manifest
from releaselib import MANIFEST

PINS = {"docs": "docs", "examples": "examples", "bench": "tools"}  # candidate key -> submodule path
UNREADABLE = (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.CalledProcessError)


class Blocked(Exception):
    pass


def git(root, *args):
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True, check=True).stdout


def candidate(dist, root):
    """The identity of what was built. Raises Blocked when the files or the commit are not those the manifest names."""
    problems, _ = verify_manifest.verify(dist)
    if problems:
        raise Blocked("; ".join(problems))
    manifest = json.loads((Path(dist) / MANIFEST).read_text())
    head = git(root, "rev-parse", "HEAD").strip()
    if manifest["git_revision"] != head:
        raise Blocked(f"{MANIFEST} was made for another commit, {manifest['git_revision']}; this checkout is {head}")
    # `ls-tree` reads the pins from the commit, so the submodules need not be checked out
    pins = {line.split("\t")[1]: line.split()[2] for line in git(root, "ls-tree", "HEAD", *PINS.values()).splitlines()}
    artifacts = {a["name"]: a["sha256"] for a in manifest["artifacts"]}
    if not artifacts:
        raise Blocked(f"{MANIFEST} lists no file")
    return {"core": head, **{key: pins[path] for key, path in PINS.items()},
            "artifacts": artifacts, "built_at": manifest["build_time"]}


def objections(built, decision, profile):
    """Why the decision does not allow this candidate; empty when it does."""
    found = [f"candidate.{key}: the decision is about something else"
             for key in ("core", *PINS, "artifacts", "built_at") if decision["candidate"].get(key) != built[key]]
    if datetime.fromisoformat(decision["made_at"]) < datetime.fromisoformat(built["built_at"]):
        found.append("made_at: stale, the decision is older than the candidate")
    if decision["integrity"] != "pass":
        found.append(f"integrity is {decision['integrity']!r}")
    # the protocol 2 decision stays `blocked` by design; what must hold is that its results did not change
    if decision["compatibility"]["unchanged"] is not True:
        found.append("compatibility: the protocol results changed or are unknown")
    use = decision["supported_use"]
    if use["profile"] != profile["profile"]:
        found.append(f"supported_use.profile is {use['profile']!r}, the declared profile is {profile['profile']!r}")
    if use["decision"] != "pass":
        found.append(f"supported_use.decision is {use['decision']!r}")
    required = [check["id"] for check in profile["checks"]]
    if not required:
        found.append("the support profile declares no check")
    ran = {check["id"]: check["decision"] for check in use["checks"]}
    found += [f"check {i}: {ran.get(i, 'not run')}" for i in dict.fromkeys([*required, *ran]) if ran.get(i) != "pass"]
    return found


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dist", required=True, help="directory of built files and their manifest")
    ap.add_argument("--root", default=".", help="checkout of the commit that was built")
    ap.add_argument("--profile", help="support profile (default ROOT/tools/protocol/support-profile-1.json)")
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write-candidate", metavar="FILE")
    mode.add_argument("--decision", metavar="FILE")
    a = ap.parse_args(argv)
    try:
        built = candidate(a.dist, a.root)
        if a.write_candidate:
            Path(a.write_candidate).write_text(json.dumps(built, indent=2) + "\n")
            print(f"candidate {built['core']}: {len(built['artifacts'])} files")
            return 0
        profile = Path(a.profile or Path(a.root) / "tools/protocol/support-profile-1.json")
        decision = json.loads(Path(a.decision).read_text())
        found = objections(built, decision, json.loads(profile.read_text()))
    except Blocked as e:
        found = [str(e)]
    except UNREADABLE as e:
        found = [f"cannot be read: {type(e).__name__}: {e}"]
    for line in found:
        print(f"blocked: {line}")
    if not found:
        print(f"release gate: the decision allows core {built['core']}")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
