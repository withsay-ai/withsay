#!/usr/bin/env python3
"""Write release-manifest.json and SHA256SUMS for the artifact files in a directory.

The manifest lists each artifact with its size and sha256, plus the git revision, the build time, the labels the
manifests carry, what releaselib.compatibility() states, a scope block (where this ran) and what the manifest does not establish. SHA256SUMS lists the
artifacts and the manifest in the format `sha256sum -c` reads.
"""
import argparse
import json
import platform
import subprocess
from datetime import datetime, timezone
from pathlib import Path

from releaselib import MANIFEST, SUMS, artifact_files, classify, compatibility, labels, sha256_file

NOT_ESTABLISHED = [
    "Who built these files: a hash shows a file matches this list, not where the list came from.",
    "Whether any file is signed: this manifest does not record a signature.",
    "Behaviour on a system other than the one named in scope.machine.",
    "Whether any file has been uploaded anywhere: this tool uploads nothing.",
]


def build(directory, tag, revision, build_time, root, where, skipped):
    arts = []
    for p in artifact_files(directory):
        kind, target = classify(p.name)
        entry = {"name": p.name, "kind": kind, "size": p.stat().st_size, "sha256": sha256_file(p)}
        if target:
            entry["target"] = target
        arts.append(entry)
    return {
        "format": "withsay-release-manifest/1",
        "tag": tag,
        "git_revision": revision,
        "build_time": build_time,
        "labels": labels(root),
        **compatibility(root),
        "scope": {"where": where, "machine": platform.platform(), "release": tag, "skipped": skipped},
        "not_established": NOT_ESTABLISHED,
        "artifacts": arts,
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("dir")
    ap.add_argument("--tag", default=None, help="the tag the files were built for; omit for a dry run")
    ap.add_argument("--revision", default=None, help="git revision; default is HEAD of --root")
    ap.add_argument("--build-time", default=None, help="UTC time, ISO 8601; default is now")
    ap.add_argument("--root", default=".", help="repository root, for the labels and the revision")
    ap.add_argument("--where", default="local dry run")
    ap.add_argument("--skipped", action="append", default=[], help="a part that was not built, with the reason")
    a = ap.parse_args(argv)
    revision = a.revision or subprocess.run(
        ["git", "-C", a.root, "rev-parse", "HEAD"], capture_output=True, text=True, check=True
    ).stdout.strip()
    when = a.build_time or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    manifest = build(a.dir, a.tag, revision, when, a.root, a.where, a.skipped)
    out = Path(a.dir)
    (out / MANIFEST).write_text(json.dumps(manifest, indent=2) + "\n")
    names = [e["name"] for e in manifest["artifacts"]] + [MANIFEST]
    (out / SUMS).write_text("".join(f"{sha256_file(out / n)}  {n}\n" for n in names))
    print(f"wrote {MANIFEST} and {SUMS}: {len(manifest['artifacts'])} artifacts")


if __name__ == "__main__":
    main()
