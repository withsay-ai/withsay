#!/bin/sh
# Rehearse going back before switching writers. Only copies of ROOT/.withsay are written to.
#
#   WITHSAY_KEY_DIR=... sh scripts/release/rollback_rehearsal.sh NEW_BINARY OLD_BINARY ROOT
#
# 1 the old binary verifies the journal; 2 the new binary records an entry in a copy and verifies it; 3 the original
# is unchanged; 4 the copy is put back from the original, and the old binary records in it and verifies it.
# It also reports whether the old binary verifies the log the new one wrote. That reads the log only: the index
# and the withholding vault are not tried.
#
# Stop the writers of ROOT first. The entries are signed with your key, in copies this script deletes: do not keep
# them, they are a second history under that key. The withholding vault is under WITHSAY_HOME.
set -eu

[ $# -eq 3 ] || { echo "usage: rollback_rehearsal.sh NEW_BINARY OLD_BINARY ROOT" >&2; exit 2; }
abs() { printf '%s/%s' "$(cd "$(dirname "$1")" && pwd)" "$(basename "$1")"; }
new=$(abs "$1"); old=$(abs "$2"); root=$(cd "$3" && pwd)
journal="$root/.withsay"
[ -f "$journal/log/entries.jsonl" ] || { echo "rollback_rehearsal.sh: $journal holds no journal" >&2; exit 2; }
[ -n "${WITHSAY_KEY_DIR:-}" ] || { echo "rollback_rehearsal.sh: set WITHSAY_KEY_DIR to the key directory of this journal" >&2; exit 2; }
WITHSAY_KEY_DIR=$(cd "$WITHSAY_KEY_DIR" 2>/dev/null && pwd || printf '%s' "$WITHSAY_KEY_DIR")

work=$(mktemp -d "${TMPDIR:-/tmp}/withsay-rollback.XXXXXX")
trap 'rm -rf "$work"' EXIT
: > "$work/gitconfig"
export WITHSAY_KEY_DIR HOME="$work/home" WITHSAY_HOME="$work/withsay-home" WITHSAY_SYSTEM_CONFIG="$work/none.toml"
export GIT_CONFIG_GLOBAL="$work/gitconfig" GIT_CONFIG_SYSTEM="$work/gitconfig"
unset WITHSAY_ROOT

# A repository around a copy of a journal
place() { mkdir -p "$2"; git init -q "$2"; rm -rf "$2/.withsay"; cp -R "$1" "$2/.withsay"; }
entries() { wc -l < "$1/.withsay/log/entries.jsonl"; }
# `check` exits 3 both when it records an unverifiable claim and when it cannot sign, so count the entries
record() {
  before=$(entries "$2")
  (cd "$2" && "$1" check "pushed to origin/main" >/dev/null) || true
  [ "$(entries "$2")" -gt "$before" ] || { echo "rollback_rehearsal.sh: $1 recorded nothing in the copy" >&2; exit 1; }
}

place "$journal" "$work/original"
cp "$journal/log/entries.jsonl" "$work/entries.before"
"$old" verify "$work/original/.withsay" >/dev/null
echo "1 the old binary verifies the journal"

place "$journal" "$work/switched"
record "$new" "$work/switched"
"$new" verify "$work/switched/.withsay" >/dev/null
echo "2 the new binary recorded in a copy and verifies it"
if "$old" verify "$work/switched/.withsay" >/dev/null 2>&1; then
  echo "  the old binary verifies the log the new one wrote (index and vault not tried)"
else
  echo "  the old binary does NOT verify the log the new one wrote: going back needs the copy taken before the switch"
fi

cmp -s "$work/entries.before" "$journal/log/entries.jsonl" || { echo "rollback_rehearsal.sh: the original changed" >&2; exit 1; }
echo "3 the original is unchanged"

place "$work/original/.withsay" "$work/switched"
record "$old" "$work/switched"
"$old" verify "$work/switched/.withsay" >/dev/null
echo "4 put back: the old binary records and verifies"
