#!/bin/sh
# withsay CLI example (frameworks.md §10): the coding flow, no framework, no daemon, no network.
# temp root -> init --dry-run -> init -> check -> hook stop -> errata -> verify -> one flipped byte -> verify fails -> uninstall.
# Usage: WITHSAY_BIN=/path/to/withsay sh run.sh
set -eu

: "${WITHSAY_BIN:?set WITHSAY_BIN to a built withsay binary}"
BIN=$WITHSAY_BIN

# Everything lives in a temp dir: a user's real $HOME, keys, ~/.claude and git config are never touched.
T=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$T"' EXIT INT TERM
for v in $(env | sed -n 's/^\(WITHSAY_[A-Z_]*\)=.*/\1/p'); do [ "$v" = WITHSAY_BIN ] || unset "$v"; done
mkdir -p "$T/home"
: >"$T/gitconfig"
export HOME="$T/home" WITHSAY_HOME="$T/home/withsay" XDG_CONFIG_HOME="$T/home/.config" \
  WITHSAY_KEY_DIR="$T/home/keys" CLAUDE_CONFIG_DIR="$T/home/.claude" CODEX_HOME="$T/home/.codex" \
  WITHSAY_SYSTEM_CONFIG="$T/absent/config.toml" WITHSAY_GITHUB_API="http://127.0.0.1:9" \
  GIT_CONFIG_GLOBAL="$T/gitconfig" GIT_CONFIG_SYSTEM="$T/gitconfig" GIT_CONFIG_NOSYSTEM=1 \
  GIT_AUTHOR_NAME=example GIT_AUTHOR_EMAIL=example@example.invalid \
  GIT_COMMITTER_NAME=example GIT_COMMITTER_EMAIL=example@example.invalid

FAILED=0
# check <letter> <name> <got> <want>: one self-check line per step.
check() {
  if [ "$3" = "$4" ]; then echo "$1 $2 … $3 ok"; else echo "$1 $2 … got $3, want $4 FAIL"; FAILED=1; fi
}

# A repository whose second commit was never pushed to its (local, bare) origin.
REPO="$T/work"
git init -q --bare -b main "$T/origin.git"
git init -q -b main "$REPO"
cd "$REPO"
git remote add origin "$T/origin.git"
echo hello >README.md && git add README.md && git commit -q -m first && git push -q -u origin main
echo two >src.txt && git add src.txt && git commit -q -m second
export WITHSAY_ROOT="$REPO"

# The withsay binary, without colours or banner so the output reads the same in a log.
withsay() { "$BIN" --no-color --no-banner "$@"; }

echo "== withsay init --harness claude-code --dry-run   (what init would write; nothing is written; first line shown)"
withsay init --harness claude-code --dry-run | sed -n 1p
if [ -e "$T/home/keys" ] || [ -e "$REPO/.withsay" ] || [ -e "$REPO/.claude" ] || [ -e "$T/home/.claude" ]; then got=wrote; else got=nothing-written; fi
check 0 init-dry-run "$got" nothing-written

echo "== withsay init --harness none; withsay check \"pushed to origin/main\"   (the commit was never pushed)"
set +e # the exit code is the point; it is checked below
# region withsay-snippet
withsay init --harness none            # signing key + .withsay/ ledger for this repo; installs no hooks
withsay check "pushed to origin/main"  # asks the remote; exit 2 = CONTRADICTED, with a signed receipt
# endregion withsay-snippet
code=$?
set -e
check 1 check-unpushed "exit=$code" "exit=2"

echo "== withsay hook claude-code stop   (what the Claude Code Stop hook runs)"
STOP=$(printf '{"session_id":"s1","transcript_path":null,"cwd":"%s","hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"Done. Pushed to origin/main."}' "$REPO")
out=$(printf '%s' "$STOP" | withsay hook claude-code stop)
echo "$out"
case "$out" in *'"decision":"block"'*) got=block ;; *) got=released ;; esac
check 2 stop-hook-sends-back "$got" block

echo "== withsay errata"
out=$(withsay errata)
echo "$out"
case "$out" in *E-0*) got=listed ;; *) got=missing ;; esac
check 3 errata-active "$got" listed

echo "== withsay verify"
set +e
withsay verify
code=$?
set -e
check 4 verify-intact "exit=$code" "exit=0"

echo "== flip one byte of .withsay/log/entries.jsonl, then withsay verify"
LOG="$REPO/.withsay/log/entries.jsonl"
cp "$LOG" "$T/entries.orig"
# Replace byte 10 with a different character (the first bytes are JSON, so this is never a no-op).
b=$(dd if="$LOG" bs=1 skip=10 count=1 2>/dev/null)
if [ "$b" = x ]; then r=y; else r=x; fi
printf '%s' "$r" | dd of="$LOG" bs=1 seek=10 count=1 conv=notrunc 2>/dev/null
set +e
withsay verify
code=$?
set -e
check 5 verify-tampered "exit=$code" "exit=4"
cp "$T/entries.orig" "$LOG"

echo "== withsay init --harness claude-code; withsay uninstall --dry-run; withsay uninstall   (hook entries only; the ledger and key stay)"
withsay init --harness claude-code >/dev/null
withsay uninstall --dry-run
withsay uninstall
set +e
withsay verify >/dev/null
code=$?
set -e
check 6 uninstall-keeps-ledger "exit=$code" "exit=0"

echo
if [ "$FAILED" = 0 ]; then echo "all checks ok"; else echo "some checks FAILED"; fi
exit "$FAILED"
