#!/bin/sh
# Builds the audit pack: a tar of the specs, vectors, the second verifier, the source files in scope, the mutation
# tests and the audit documents, with MANIFEST.sha256 (the SHA-256 and path of every member) as its first member.
#
#   scripts/audit/make_pack.sh [--dev] [OUT.tar]   default OUT is audit-pack.tar in the current directory
#
# Every member must hold the bytes of the pinned revision: HEAD for a core file, and for a submodule file the commit
# that HEAD pins. Anything else is listed and no pack is written. --dev writes it anyway, labelled non-release.
#
# Run from anywhere inside the repository. No network. The tar is deterministic for a given tree: members are sorted,
# owner and time fields are fixed. Re-hash it with `python3 scripts/audit/check_pack.py OUT.tar [--tree REPO] [--rev]`.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
dev=
out=audit-pack.tar
for a in "$@"; do
  case $a in
    --dev) dev=1 ;;
    -*) echo "usage: make_pack.sh [--dev] [OUT.tar]" >&2; exit 2 ;;
    *) out=$a ;;
  esac
done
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
# test_audit_pack.py points these at a throwaway repository; the manifest lists what went in either way.
files=${WITHSAY_AUDIT_FILES:-$files}
dirs=${WITHSAY_AUDIT_DIRS:-$dirs}

fail() { echo "make_pack: $*" >&2; exit 1; }

list=$(mktemp) found=$(mktemp) pins=$(mktemp) differs=$(mktemp) manifest=$(mktemp)
trap 'rm -f "$list" "$found" "$pins" "$differs" "$manifest"' EXIT

head=$(git rev-parse HEAD)
status=$(git submodule status)
mods=$(printf '%s\n' "$status" | awk 'NF {print $2}')

# For a member path: the submodule holding it (empty for the core), its repository and its path in there.
locate() {
  sub='' repo=. rel=$1
  for m in $mods; do
    case $1 in "$m"/*) sub=$m repo=$m rel=${1#"$m"/} ;; esac
  done
}
# The commit that pins the located member.
pin_of_sub() { if [ -n "$sub" ]; then git rev-parse "HEAD:$sub"; else echo "$head"; fi; }

# Every submodule that holds a member must be checked out, and at the commit HEAD pins.
seen=' '
for f in $files $dirs; do
  locate "$f"
  [ -n "$sub" ] || continue
  case $seen in *" $sub "*) continue ;; esac
  seen="$seen$sub "
  # Without this, git in an empty directory answers from the core repository.
  [ -e "$sub/.git" ] || fail "submodule $sub is not checked out"
  pin=$(pin_of_sub)
  git -C "$sub" cat-file -e "$pin^{commit}" || fail "submodule $sub: pinned commit $pin is not available"
  echo "# submodule $sub: $pin" >> "$pins"
  at=$(git -C "$sub" rev-parse HEAD)
  if [ "$at" != "$pin" ]; then
    echo "make_pack: submodule $sub is at $at, the core pins $pin" >&2
    echo "$sub" >> "$differs"
  fi
done

printf '%s\n' $files > "$found"
for d in $dirs; do
  [ -d "$d" ] || fail "missing $d"
  find "$d" -type f >> "$found"
  # Also what the pinned tree has, so a deleted file is reported instead of silently left out.
  locate "$d"
  pin=$(pin_of_sub)
  tracked=$(git -C "$repo" -c core.quotePath=false ls-tree -r --name-only "$pin" -- "$rel")
  for t in $tracked; do echo "${sub:+$sub/}$t"; done >> "$found"
done
LC_ALL=C sort -u "$found" > "$list"

while read -r f; do
  [ -f "$f" ] || fail "missing $f"
  locate "$f"
  pin=$(pin_of_sub)
  want=$(git -C "$repo" ls-tree "$pin" -- "$rel")   # "<mode> blob <id><TAB><path>", empty when not in the tree
  want=${want#* * }
  want=${want%%[[:space:]]*}
  have=$(git -C "$repo" hash-object --no-filters "$rel")   # the bytes that go in the tar, never normalised
  [ "$have" = "$want" ] || echo "$f" >> "$differs"
done < "$list"

count=$(wc -l < "$differs" | tr -d ' ')
if [ "$count" != 0 ] && [ -z "$dev" ]; then
  echo "make_pack: not the pinned revision (--dev packs it anyway, labelled non-release):" >&2
  sed 's/^/  /' "$differs" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then sum() { sha256sum "$1" | cut -d' ' -f1; }
else sum() { shasum -a 256 "$1" | cut -d' ' -f1; }; fi

rust_lines=$(grep -E '\.rs$' "$list" | grep -v '/tests/' | xargs cat | wc -l | tr -d ' ')
{
  echo "# withsay audit pack manifest"
  echo "# revision: $head"
  cat "$pins"
  if [ -n "$dev" ]; then echo "# pack: non-release"; sed 's/^/# differs: /' "$differs"; fi
  echo "# members changed from that revision when the pack was made: $count"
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
