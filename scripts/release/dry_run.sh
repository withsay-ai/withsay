#!/bin/sh
# Build locally what .github/workflows/release.yml builds, for this machine only, into a directory (default dist/),
# write the same manifest and SHA256SUMS, and re-hash everything with verify_manifest.py.
#
# Nothing is uploaded, signed or published. Parts whose build tools are missing are skipped and named in the
# manifest's scope.skipped list. Set CARGO_TARGET_DIR and CARGO_NET_OFFLINE=true to build into your own target
# directory without the network. Needs Python 3.11 or newer.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/dist"
if [ "${1:-}" = "--out" ]; then
  [ $# -ge 2 ] || { echo "dry_run.sh: --out needs a directory" >&2; exit 2; }
  out=$2
elif [ $# -gt 0 ]; then
  echo "usage: dry_run.sh [--out DIR]" >&2; exit 2
fi
if [ -d "$out" ] && [ -n "$(ls -A "$out")" ]; then
  echo "dry_run.sh: $out is not empty; pass --out with a new directory" >&2; exit 2
fi
mkdir -p "$out"
out=$(cd "$out" && pwd)

tag=dry-run
host=$(rustc -vV | sed -n 's/^host: //p')
revision=$(git -C "$root" rev-parse HEAD)
skips=""
add_skip() { skips="$skips
$1"; }

echo "== binary ($host)"
(cd "$root" && cargo build --release -p withsay-cli)
bin="${CARGO_TARGET_DIR:-$root/target}/release/withsay"
name="withsay-$tag-$host"
mkdir -p "$out/.stage/$name"
cp "$bin" "$root/LICENSE" "$root/NOTICE" "$out/.stage/$name/"
COPYFILE_DISABLE=1 tar -czf "$out/$name.tar.gz" -C "$out/.stage" "$name"
rm -rf "$out/.stage"
add_skip "binary targets other than $host: built only by the workflow, on runners for each target"

echo "== python wheel and sdist"
if python3 -c 'import build, hatchling' 2>/dev/null; then
  python3 -m build --no-isolation --outdir "$out" "$root/clients/python" >/dev/null
else
  add_skip "python wheel and sdist: the build and hatchling modules are not importable here"
fi

echo "== typescript package"
ts="$root/clients/typescript"
if [ -x "$ts/node_modules/.bin/tsc" ] || (cd "$ts" && npm ci --offline --ignore-scripts --no-audit --no-fund >/dev/null 2>&1); then
  (cd "$ts" && npm run build >/dev/null && npm pack --silent --pack-destination "$out" >/dev/null)
else
  add_skip "typescript tarball: node_modules is absent and npm ci could not run offline"
fi

echo "== dependency listings, manifest, checksums"
python3 "$here/sbom.py" "$out" --root "$root" --revision "$revision"
set --
while IFS= read -r line; do
  [ -n "$line" ] && set -- "$@" --skipped "$line"
done <<EOF
$skips
EOF
python3 "$here/write_manifest.py" "$out" --root "$root" --revision "$revision" --where "local dry run" "$@"

echo "== verify"
python3 "$here/verify_manifest.py" "$out"

echo "== summary"
cat "$out/SHA256SUMS"
echo "skipped:$skips"
echo "dry run only: nothing was uploaded, signed or published. Output is in $out"
