#!/bin/sh
# Builds the audit pack: a tar of the specs, vectors, the second verifier, the source files in scope, the mutation
# tests and the audit documents, with MANIFEST.sha256 (the SHA-256 and path of every member) as its first member.
#
#   scripts/audit/make_pack.sh [OUT.tar]        default OUT is audit-pack.tar in the current directory
#
# Run from anywhere inside the repository. No network. The tar is deterministic for a given tree: members are sorted,
# owner and time fields are fixed. Re-hash it with `python3 scripts/audit/check_pack.py OUT.tar [--tree REPO]`.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-audit-pack.tar}
case $out in /*) ;; *) out="$(pwd)/$out" ;; esac
cd "$root"

# Members: files named here, and every file under the directories named here.
files="
Cargo.lock
crates/withsay-core/Cargo.toml
crates/withsay-core/src/receipt.rs
crates/withsay-ledger/Cargo.toml
crates/withsay-ledger/src/anchor.rs
crates/withsay-ledger/src/checkpoint.rs
crates/withsay-ledger/src/dsse.rs
crates/withsay-ledger/src/keys.rs
crates/withsay-ledger/src/ledger.rs
crates/withsay-ledger/src/lib.rs
crates/withsay-ledger/src/merkle.rs
crates/withsay-ledger/src/verify.rs
crates/withsay-ledger/tests/ledger.rs
crates/withsay-ledger/tests/proptest_merkle.rs
crates/withsay-ledger/tests/mutation_ledger.rs
crates/withsay-cli/Cargo.toml
crates/withsay-cli/src/anchor.rs
crates/withsay-cli/src/bundle.rs
crates/withsay-cli/tests/anchor.rs
crates/withsay-cli/tests/bundle_check.rs
crates/withsay-cli/tests/mutation_bundle.rs
docs/design/contract.md
docs/design/lineage.md
spec/receipt-v0.1.md
spec/receipt-v1.0-rc1.md
scripts/audit/make_pack.sh
scripts/audit/check_pack.py
"
dirs="
docs/audit
crates/withsay-ledger/tests/mutation_support
spec/schemas
spec/vectors
spec/verifier
spec/lineage/bundles
"

list=$(mktemp)
trap 'rm -f "$list"' EXIT
{
  printf '%s\n' $files
  for d in $dirs; do find "$d" -type f; done
} | LC_ALL=C sort -u > "$list"

while read -r f; do
  [ -f "$f" ] || { echo "make_pack: missing $f" >&2; exit 1; }
done < "$list"

if command -v sha256sum >/dev/null 2>&1; then sum() { sha256sum "$1" | cut -d' ' -f1; }
else sum() { shasum -a 256 "$1" | cut -d' ' -f1; }; fi

manifest=$(mktemp)
trap 'rm -f "$list" "$manifest"' EXIT
rev=$(git rev-parse HEAD 2>/dev/null || echo unknown)
dirty=$(git status --porcelain -- $(cat "$list") 2>/dev/null | wc -l | tr -d ' ')
rust_lines=$(grep -E '\.rs$' "$list" | grep -v '/tests/' | xargs cat | wc -l | tr -d ' ')
{
  echo "# withsay audit pack manifest"
  echo "# revision: $rev"
  echo "# members changed from that revision when the pack was made: $dirty"
  echo "# rust source lines in scope (not tests): $rust_lines"
  echo "# format: <sha256>  <path>"
  while read -r f; do echo "$(sum "$f")  $f"; done < "$list"
} > "$manifest"

python3 - "$out" "$manifest" "$list" <<'PY'
import sys, tarfile

out, manifest, listing = sys.argv[1:4]
members = [l.rstrip("\n") for l in open(listing)]


def add(tar, name, path):
    info = tar.gettarinfo(path, arcname=name)
    info.mtime, info.uid, info.gid, info.uname, info.gname = 0, 0, 0, "", ""
    info.mode = 0o644
    with open(path, "rb") as fh:
        tar.addfile(info, fh)


with tarfile.open(out, "w", format=tarfile.USTAR_FORMAT) as tar:
    add(tar, "MANIFEST.sha256", manifest)
    for m in members:
        add(tar, m, m)
print(f"{out}: {len(members)} members and MANIFEST.sha256")
PY
