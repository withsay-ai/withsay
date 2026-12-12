#!/bin/sh
# Install a named withsay release: fetch SHA256SUMS and the archive for this machine, check the archive against
# SHA256SUMS, and only then put the binary under PREFIX/bin. A mismatch, or an archive that SHA256SUMS does not
# list, stops the install with nothing written.
#
# The checksums come from the same place as the archive. They show the archive was not damaged or swapped for
# another file in that place; they do not show who built it. A detached signature on SHA256SUMS exists only if
# the release's owner signed it.
set -eu

usage() {
  cat <<'EOF'
usage: install.sh --version TAG [--prefix DIR] [--print-only] [--base-url URL] [--target TRIPLE]

  --version TAG    the release to install, for example v1.2.3. Required; there is no default.
  --prefix DIR     install into DIR/bin (default: $HOME/.local)
  --print-only     print what would be fetched and where it would go, and do nothing else
  --base-url URL   where SHA256SUMS and the archives are (default: the repository's release download path)
  --target TRIPLE  the archive's target (default: chosen from uname)
EOF
}

die() { echo "install.sh: $*" >&2; exit 1; }

version=""; prefix="${HOME:-}/.local"; print_only=0; base=""; target=""
while [ $# -gt 0 ]; do
  case "$1" in
    --version) [ $# -ge 2 ] || die "--version needs a value"; version=$2; shift 2 ;;
    --prefix) [ $# -ge 2 ] || die "--prefix needs a value"; prefix=$2; shift 2 ;;
    --base-url) [ $# -ge 2 ] || die "--base-url needs a value"; base=$2; shift 2 ;;
    --target) [ $# -ge 2 ] || die "--target needs a value"; target=$2; shift 2 ;;
    --print-only) print_only=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; die "unknown argument: $1" ;;
  esac
done

[ -n "$version" ] || { usage >&2; die "a version is required (--version TAG); this script does not pick one"; }
case "$version" in
  *[!A-Za-z0-9._-]*) die "version contains characters a tag does not use: $version" ;;
  v*) ;;
  *) version="v$version" ;;
esac
[ -n "$prefix" ] || die "no prefix: set --prefix, or HOME"
[ -n "$base" ] || base="https://github.com/rushabh31/withsay.ai/releases/download/$version"

if [ -n "$target" ]; then
  candidates=$target
else
  case "$(uname -s)/$(uname -m)" in
    Darwin/arm64|Darwin/aarch64) candidates="aarch64-apple-darwin" ;;
    Darwin/x86_64) candidates="x86_64-apple-darwin" ;;
    Linux/x86_64|Linux/amd64) candidates="x86_64-unknown-linux-musl x86_64-unknown-linux-gnu" ;;
    Linux/aarch64|Linux/arm64) candidates="aarch64-unknown-linux-musl aarch64-unknown-linux-gnu" ;;
    *) die "no archive is built for $(uname -s) $(uname -m)" ;;
  esac
fi

if [ "$print_only" = 1 ]; then
  echo "version:   $version"
  echo "checksums: $base/SHA256SUMS"
  for t in $candidates; do echo "archive:   $base/withsay-$version-$t.tar.gz (first one SHA256SUMS lists is used)"; done
  echo "install:   $prefix/bin/withsay"
  echo "print-only: nothing was fetched or written"
  exit 0
fi

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
else
  die "curl or wget is needed"
fi
if command -v sha256sum >/dev/null 2>&1; then
  hash_of() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
  hash_of() { shasum -a 256 "$1" | awk '{print $1}'; }
else
  die "sha256sum or shasum is needed"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || die "could not fetch $base/SHA256SUMS"
name=""; want=""
for t in $candidates; do
  n="withsay-$version-$t.tar.gz"
  w=$(awk -v n="$n" '$2 == n { print $1; exit }' "$tmp/SHA256SUMS")
  if [ -n "$w" ]; then name=$n; want=$w; dir="withsay-$version-$t"; break; fi
done
[ -n "$name" ] || die "SHA256SUMS lists no archive for this system ($candidates); nothing installed"

fetch "$base/$name" "$tmp/$name" || die "could not fetch $base/$name"
got=$(hash_of "$tmp/$name")
[ "$got" = "$want" ] || die "checksum mismatch for $name: SHA256SUMS says $want, the file is $got; nothing installed"

tar -xzf "$tmp/$name" -C "$tmp" || die "could not unpack $name"
[ -f "$tmp/$dir/withsay" ] || die "$name has no $dir/withsay; nothing installed"
mkdir -p "$prefix/bin"
cp "$tmp/$dir/withsay" "$prefix/bin/withsay"
chmod 755 "$prefix/bin/withsay"
echo "checked $name against SHA256SUMS ($want)"
echo "installed $prefix/bin/withsay"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "note: $prefix/bin is not on PATH; hooks call withsay by name" ;; esac
