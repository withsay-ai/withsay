#!/usr/bin/env python3
"""Write a plain dependency listing next to each artifact, read from the repository's lockfiles.

Each `<artifact>.sbom.json` lists name, version, source and checksum for every package the lockfile records. The
listing is the lockfile, not the contents of the artifact: it includes development and optional packages the
lockfile holds. No tool is used beyond the Python standard library (3.11 or newer, for tomllib).
"""
import argparse
import json
import tomllib
from pathlib import Path

from releaselib import artifact_files, classify

# artifact kind -> lockfile, relative to the repository root
LOCKS = {
    "binary": "Cargo.lock",
    "python-wheel": "clients/python/uv.lock",
    "python-sdist": "clients/python/uv.lock",
    "npm-tarball": "clients/typescript/package-lock.json",
}


def packages(lock):
    if lock.name.endswith(".json"):
        data = json.loads(lock.read_text())
        for path, p in sorted(data.get("packages", {}).items()):
            if path and "version" in p:
                yield path.rsplit("node_modules/", 1)[-1], p["version"], p.get("resolved"), p.get("integrity")
        return
    with open(lock, "rb") as f:
        data = tomllib.load(f)
    for p in data.get("package", []):
        src = p.get("source")
        if isinstance(src, dict):
            src = ", ".join(f"{k}={v}" for k, v in sorted(src.items()))
        yield p["name"], p.get("version"), src, p.get("checksum")


def listing(lock, subject, revision):
    return {
        "format": "withsay-dependency-listing/1",
        "subject": subject,
        "lockfile": lock.name,
        "git_revision": revision,
        "scope": "every package the lockfile records, including development and optional ones; not a reading of the artifact's contents",
        "not_established": ["Which listed packages the artifact contains.", "Anything the lockfile does not record."],
        "packages": [{"name": n, "version": v, "source": s, "checksum": c} for n, v, s, c in packages(lock)],
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("dir", help="directory holding the artifacts; listings are written beside them")
    ap.add_argument("--root", default=".", help="repository root, where the lockfiles are")
    ap.add_argument("--revision", required=True)
    a = ap.parse_args(argv)
    n = 0
    for p in artifact_files(a.dir):
        lock = LOCKS.get(classify(p.name)[0])
        if lock:
            out = p.with_name(p.name + ".sbom.json")
            out.write_text(json.dumps(listing(Path(a.root) / lock, p.name, a.revision), indent=2) + "\n")
            n += 1
    print(f"wrote {n} dependency listings")


if __name__ == "__main__":
    main()
