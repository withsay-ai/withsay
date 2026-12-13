#!/usr/bin/env python3
"""Re-hash an audit pack made by make_pack.sh. Standard library only; reads the tar, writes nothing.

    python3 scripts/audit/check_pack.py audit-pack.tar            members against MANIFEST.sha256
    python3 scripts/audit/check_pack.py audit-pack.tar --tree .   and each member against the file of the same path
    python3 scripts/audit/check_pack.py --dir EXTRACTED           an extracted pack, against its MANIFEST.sha256

Add --rev to compare each member with its blob at the commits the manifest states (the core revision and the
submodule commits that revision pins), read from the --tree repository, or from the current directory without --tree.

Exit 0 when every check holds, 1 when one does not (each is printed), 2 on a usage error. A hash match shows that the
bytes are the bytes the manifest names. It does not show who made the manifest: compare the manifest hash you were
sent with the one printed here, through a channel you trust.
"""
import hashlib
import re
import subprocess
import sys
import tarfile
from pathlib import Path, PurePosixPath

MANIFEST = "MANIFEST.sha256"
COMMIT = "([0-9a-f]{40}|[0-9a-f]{64})"  # anything else in the manifest never reaches git


def parse_manifest(text):
    rows, bad = {}, []
    for n, line in enumerate(text.splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        digest, sep, path = line.partition("  ")
        if not sep or len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest) or not path:
            bad.append(f"{MANIFEST} line {n}: not '<64 hex>  <path>'")
        elif path in rows:
            bad.append(f"{MANIFEST} line {n}: {path} is listed twice")
        else:
            rows[path] = digest
    return rows, bad


def bad_name(path):
    p = PurePosixPath(path)
    return p.is_absolute() or ".." in p.parts or path != str(p) or "\\" in path


def read_tar(path):
    """Returns ({name: bytes}, problems)."""
    data, problems = {}, []
    with tarfile.open(path, "r") as tar:
        for m in tar:
            if not m.isfile():
                problems.append(f"{m.name}: not a regular file")
            elif bad_name(m.name):
                problems.append(f"{m.name}: member name is absolute, has .. or a backslash")
            elif m.name in data:
                problems.append(f"{m.name}: appears twice in the tar")
            else:
                data[m.name] = tar.extractfile(m).read()
    return data, problems


def read_dir(root):
    root = Path(root)
    return {str(p.relative_to(root)): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file()}, []


def git(repo, *args):
    return subprocess.run(["git", "--no-replace-objects", "-C", str(repo), *args], capture_output=True)


def check_revision(repo, text, rows):
    """Each member against its blob at the commits the manifest states, read from repo. Returns problems."""
    head = re.search(f"^# revision: {COMMIT}$", text, re.M)
    if not head:
        return [f"{MANIFEST} has no '# revision: <commit id>' line"]
    head = head[1]
    if git(repo, "cat-file", "-e", head + "^{commit}").returncode:
        return [f"revision {head} is not available in {repo}"]
    subs = dict(re.findall(f"^# submodule (.+): {COMMIT}$", text, re.M))
    problems, unusable = [], set()
    for sub, commit in subs.items():
        # Without the .git test, git in an empty directory answers from the core repository.
        if bad_name(sub) or not (repo / sub / ".git").exists():
            problems.append(f"submodule {sub}: not checked out in {repo}")
            unusable.add(sub)
        elif git(repo / sub, "cat-file", "-e", commit + "^{commit}").returncode:
            problems.append(f"submodule {sub}: commit {commit} is not available")
            unusable.add(sub)
        elif git(repo, "rev-parse", "--verify", f"{head}:{sub}").stdout.decode().strip() != commit:
            problems.append(f"submodule {sub}: revision {head} does not pin {commit}")
    for path, want in rows.items():
        sub = next((s for s in subs if path.startswith(s + "/")), None)
        if sub in unusable:
            continue
        where, rel, commit = (repo / sub, path[len(sub) + 1 :], subs[sub]) if sub else (repo, path, head)
        blob = git(where, "cat-file", "blob", f"{commit}:{rel}")
        if blob.returncode:
            problems.append(f"{path}: not in the stated revision")
        elif hashlib.sha256(blob.stdout).hexdigest() != want:
            problems.append(f"{path}: differs from the stated revision")
    return problems


def main(argv):
    tree = None
    args = list(argv)
    rev = "--rev" in args
    if rev:
        args.remove("--rev")
    if "--tree" in args:
        i = args.index("--tree")
        if i + 1 >= len(args):
            return usage()
        tree = Path(args[i + 1])
        del args[i : i + 2]
    if len(args) == 2 and args[0] == "--dir" and Path(args[1]).is_dir():
        data, problems = read_dir(args[1])
    elif len(args) == 1 and Path(args[0]).is_file():
        try:
            data, problems = read_tar(args[0])
        except tarfile.TarError as e:
            print(f"cannot read {args[0]}: {e}")
            return 2
    else:
        return usage()
    if MANIFEST not in data:
        print(f"no {MANIFEST} in the pack")
        return 1
    rows, bad = parse_manifest(data[MANIFEST].decode("utf-8", "replace"))
    problems += bad
    print(f"{MANIFEST}: sha256 {hashlib.sha256(data[MANIFEST]).hexdigest()}")
    for path, want in rows.items():
        if path not in data:
            problems.append(f"{path}: listed in the manifest, not in the pack")
        elif hashlib.sha256(data[path]).hexdigest() != want:
            problems.append(f"{path}: content differs from the manifest")
    for path in data:
        if path != MANIFEST and path not in rows:
            problems.append(f"{path}: in the pack, not in the manifest")
    if tree is not None:
        for path, want in rows.items():
            f = tree / path
            if not f.is_file():
                problems.append(f"{path}: no such file in {tree}")
            elif hashlib.sha256(f.read_bytes()).hexdigest() != want:
                problems.append(f"{path}: the file in {tree} differs from the pack")
    if rev:
        problems += check_revision(tree or Path("."), data[MANIFEST].decode("utf-8", "replace"), rows)
    for p in problems:
        print("FAIL", p)
    print(f"{len(rows)} members listed, {len(problems)} problems" + (" (compared with " + str(tree) + ")" if tree else ""))
    return 1 if problems else 0


def usage():
    print(__doc__.strip().split("\n\n")[0])
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
