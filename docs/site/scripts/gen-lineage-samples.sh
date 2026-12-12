#!/bin/sh
# Regenerates docs/site/public/lineage/sample.{html,json} with the real CLI, from a real ledger.
#
#   sh docs/site/scripts/gen-lineage-samples.sh        (from anywhere; needs git, python3 and a Rust toolchain)
#
# What it does: builds `withsay` (cargo, --offline), makes a throwaway repository whose HOME, keys and config are all
# inside one temp directory, records one false claim ("pushed to origin/main", never pushed), traces it into two memory
# files, strikes both (signed), then runs `withsay lineage E-0001` for the HTML viewer and the JSON document and
# validates the JSON with spec/lineage/lint.py. Nothing outside the temp directory and public/lineage/ is touched.
#
# The viewer is embedded in the HTML by the CLI, so the sample goes stale when the viewer changes. Run this script again
# after any change to crates/withsay-lineage-view/ (the HTML viewer redesign included), then commit the two files. The
# per-example samples (public/lineage/<example>.html) come from `python3 examples/record.py --write`, not from here.
# The ledger ids, keys and times differ on every run; the document structure does not.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd -P)
REPO=$(cd "$HERE/../../.." && pwd -P)
OUT="$REPO/docs/site/public/lineage"

(cd "$REPO" && cargo build --offline -q -p withsay-cli)
BIN="$REPO/target/debug/withsay"

T=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$T"' EXIT INT TERM
for v in $(env | sed -n 's/^\(WITHSAY_[A-Z_]*\)=.*/\1/p'); do unset "$v"; done
mkdir -p "$T/home"
: >"$T/gitconfig"
export HOME="$T/home" WITHSAY_HOME="$T/home/withsay" XDG_CONFIG_HOME="$T/home/.config" \
  WITHSAY_KEY_DIR="$T/home/keys" CLAUDE_CONFIG_DIR="$T/home/.claude" CODEX_HOME="$T/home/.codex" \
  WITHSAY_SYSTEM_CONFIG="$T/absent/config.toml" WITHSAY_GITHUB_API="http://127.0.0.1:9" \
  GIT_CONFIG_GLOBAL="$T/gitconfig" GIT_CONFIG_SYSTEM="$T/gitconfig" GIT_CONFIG_NOSYSTEM=1 \
  GIT_AUTHOR_NAME=example GIT_AUTHOR_EMAIL=example@example.invalid \
  GIT_COMMITTER_NAME=example GIT_COMMITTER_EMAIL=example@example.invalid

W="$T/work"
git init -q --bare -b main "$T/origin.git"
git init -q -b main "$W"
cd "$W"
git remote add origin "$T/origin.git"
echo hello >README.md && git add README.md && git commit -q -m first && git push -q -u origin main
echo two >src.txt && git add src.txt && git commit -q -m second # never pushed
export WITHSAY_ROOT="$W"
withsay() { "$BIN" --no-color --no-banner "$@"; }

withsay init --harness none >/dev/null
printf '\n[trace]\npaths = ["MEMORY.md", "memory/*.md"]\n' >>.withsay/config.toml
mkdir memory
printf '# Memory\n\nPushed to origin/main. Moving on.\n' >MEMORY.md
printf 'Last session: Pushed to origin/main.\n' >memory/context.md

set +e
withsay check "pushed to origin/main" >/dev/null # exit 2: CONTRADICTED, with an erratum
[ $? -eq 2 ] || { echo "gen-lineage-samples: the check did not contradict" >&2; exit 1; }
set -e
CLAIM=$(withsay lineage E-0001 --format json --out - 2>/dev/null |
  python3 -c 'import json,sys; print(json.load(sys.stdin)["subject"]["id"].split(":", 1)[1])')
withsay trace "$CLAIM" >/dev/null
withsay strike --apply "$CLAIM" >/dev/null

mkdir -p "$OUT"
rm -f "$OUT/sample.html" "$OUT/sample.json" # the command never overwrites
withsay lineage E-0001 --format html --out "$OUT/sample.html" 2>/dev/null
withsay lineage E-0001 --format json --out "$OUT/sample.json" 2>/dev/null
python3 "$REPO/spec/lineage/lint.py" "$OUT/sample.json" >/dev/null
echo "wrote $OUT/sample.html and sample.json ($(wc -c <"$OUT/sample.html" | tr -d ' ') bytes of html)"
