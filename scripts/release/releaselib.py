"""Shared helpers for the release scripts: file classification, hashing and the labels read from manifests."""
import hashlib
import json
import re
import tomllib
from pathlib import Path

MANIFEST = "release-manifest.json"
SUMS = "SHA256SUMS"
# Files that describe the artifacts rather than being artifacts.
NOT_ARTIFACTS = {MANIFEST, SUMS, SUMS + ".asc"}
# `withsay-<tag>-<target>.tar.gz`; the tag may itself contain hyphens, so match the target at the end.
_BINARY = re.compile(r"^withsay-.+-((?:aarch64|x86_64)-[a-z0-9]+-[a-z0-9]+(?:-[a-z0-9]+)?)\.tar\.gz$")


def classify(name):
    """Return (kind, target) for an artifact file name. target is None unless kind is binary."""
    if name.endswith(".sbom.json"):
        return "sbom", None
    if name.endswith(".whl"):
        return "python-wheel", None
    if name.endswith(".tgz"):
        return "npm-tarball", None
    if name.endswith(".tar.gz"):
        m = _BINARY.match(name)
        return ("binary", m.group(1)) if m else ("python-sdist", None)
    return "other", None


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def artifact_files(directory):
    return sorted(p for p in Path(directory).iterdir() if p.is_file() and p.name not in NOT_ARTIFACTS)


def labels(root):
    """The version labels as the manifests state them. This reads; it never chooses a label."""
    root = Path(root)
    out = {}
    with open(root / "Cargo.toml", "rb") as f:
        out["workspace_crates"] = tomllib.load(f)["workspace"]["package"]["version"]
    with open(root / "clients/python/pyproject.toml", "rb") as f:
        out["python_client"] = tomllib.load(f)["project"]["version"]
    out["typescript_client"] = json.loads((root / "clients/typescript/package.json").read_text())["version"]
    return out
