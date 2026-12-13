#!/bin/sh
# Install the built binary, Python wheel and npm archive into new scratch prefixes, and check that the installed
# binary verifies the ledger in spec/vectors/ledger (written before this build) and refuses the tampered copy.
# Builds nothing and uses no network. BINARY is the executable or the release .tar.gz.
#
#   sh scripts/release/clean_install.sh BINARY WHEEL NPM_ARCHIVE
set -eu

[ $# -eq 3 ] || { echo "usage: clean_install.sh BINARY WHEEL NPM_ARCHIVE" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
abs() { printf '%s/%s' "$(cd "$(dirname "$1")" && pwd)" "$(basename "$1")"; }
binary=$(abs "$1"); wheel=$(abs "$2"); archive=$(abs "$3")

work=$(mktemp -d "${TMPDIR:-/tmp}/withsay-install.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/unpack" "$work/home" "$work/npm"
export HOME="$work/home" WITHSAY_HOME="$work/withsay-home" WITHSAY_KEY_DIR="$work/keys"
export WITHSAY_SYSTEM_CONFIG="$work/none.toml" XDG_CONFIG_HOME="$work/xdg" npm_config_cache="$work/npm-cache"

case $binary in
  *.tar.gz) tar -xzf "$binary" -C "$work/unpack"; cp "$work"/unpack/*/withsay "$work/bin/withsay" ;;
  *) cp "$binary" "$work/bin/withsay" ;;
esac
chmod +x "$work/bin/withsay"
"$work/bin/withsay" -V

cp -R "$root/spec/vectors/ledger" "$work/ledger"
key=$(cat "$work/ledger/trusted.pub")
"$work/bin/withsay" verify --key "$key" "$work/ledger/valid"
rc=0
"$work/bin/withsay" verify --key "$key" "$work/ledger/tampered-entry" >/dev/null || rc=$?
[ "$rc" = 4 ] || { echo "clean_install.sh: the tampered ledger gave exit $rc, not 4" >&2; exit 1; }

# -I keeps the current directory and PYTHON* variables out, so the import is the installed wheel
python3 -m venv "$work/venv"
"$work/venv/bin/python" -I -m pip install --quiet --no-index --no-deps "$wheel"
"$work/venv/bin/python" -I -c 'import withsay; print("python client", withsay.__version__)'

npm install --prefix "$work/npm" --offline --ignore-scripts --no-audit --no-fund --legacy-peer-deps --silent "$archive"
(cd "$work/npm" && node --input-type=module -e 'import { VERSION } from "withsay"; console.log("typescript client", VERSION)')

echo "installed: binary, wheel and npm archive; the prior ledger verifies"
