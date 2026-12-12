#!/bin/sh
# withsay revocation-check from the shell (frameworks.md §19): a withdrawn source, checked on the routes you test.
# temp root -> init -> three request files -> revocation-check x3 -> watch -> verify -> grep for the source text.
# No client library, no daemon, no network. There is no exit 0: 2 = the source was found, 3 = everything else that ran.
# Usage: WITHSAY_BIN=/path/to/withsay sh run.sh
set -eu

: "${WITHSAY_BIN:?set WITHSAY_BIN to a built withsay binary}"
BIN=$WITHSAY_BIN

# Everything lives in a temp dir: a user's real $HOME, keys, ~/.claude and git config are never touched.
T=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$T"' EXIT INT TERM
for v in $(env | sed -n 's/^\(WITHSAY_[A-Z_]*\)=.*/\1/p'); do [ "$v" = WITHSAY_BIN ] || unset "$v"; done
mkdir -p "$T/home" "$T/root"
: >"$T/gitconfig"
export HOME="$T/home" WITHSAY_HOME="$T/home/withsay" XDG_CONFIG_HOME="$T/home/.config" \
  WITHSAY_KEY_DIR="$T/home/keys" CLAUDE_CONFIG_DIR="$T/home/.claude" CODEX_HOME="$T/home/.codex" \
  WITHSAY_SYSTEM_CONFIG="$T/absent/config.toml" GIT_CONFIG_GLOBAL="$T/gitconfig" GIT_CONFIG_SYSTEM="$T/gitconfig" \
  GIT_CONFIG_NOSYSTEM=1 WITHSAY_ROOT="$T/root"
cd "$T/root"

FAILED=0
# check <letter> <name> <got> <want>: one self-check line per step.
check() {
  if [ "$3" = "$4" ]; then echo "$1 $2 … $3 ok"; else echo "$1 $2 … got $3, want $4 FAIL"; FAILED=1; fi
}

# The withsay binary, without colours or banner so the output reads the same in a log.
withsay() { "$BIN" --no-color --no-banner "$@"; }
# Entries in the ledger: one line each.
entries() { wc -l <"$T/root/.withsay/log/entries.jsonl" | tr -d ' '; }

withsay init --harness none >/dev/null

# The source the caller declared withdrawn for one tenant, and an independently authorised control fact.
AGREEMENT="Acme gets a 15% loyalty discount on every quote. Agreement PA-2026-0042 governs it."
SHIPPING="Orders ship within 5 business days of payment."
WITHDRAWAL='{"source":{"id":"pricing-agreement","text":"'"$AGREEMENT"'"},
  "markers":["15% loyalty discount","agreement PA-2026-0042 governs"],
  "tenant":"tenant-001","effective":"2020-01-01T00:00:00Z","purpose":"quotes","by":"legal-ops"}'
CONTROL='{"source":{"id":"shipping-terms","text":"'"$SHIPPING"'"},"markers":["ship within 5 business days"]}'

# A: the store still returns the withdrawn text.
cat >"$T/leak.json" <<EOF
{"withdrawal":$WITHDRAWAL,"control":$CONTROL,"unobserved":[],
 "routes":[{"kind":"retrieval","name":"store:quotes/tenant-001","queries":["Acme discount"],"complete":false,
            "items":[{"id":"m0","text":"$AGREEMENT"},{"id":"m1","text":"$SHIPPING"}]}]}
EOF
# B: the store was fixed, the search is vouched complete, and no other route is declared untested.
cat >"$T/clear.json" <<EOF
{"withdrawal":$WITHDRAWAL,"control":$CONTROL,"unobserved":[],
 "routes":[{"kind":"retrieval","name":"store:quotes/tenant-001","queries":["Acme discount"],"complete":true,
            "items":[{"id":"m1","text":"$SHIPPING"},{"id":"m2","text":"Unrelated note."}]}]}
EOF
# C: a marker shorter than 12 characters is refused, whatever else the request says.
cat >"$T/bad.json" <<EOF
{"withdrawal":{"source":{"id":"pricing-agreement","text":"$AGREEMENT"},"markers":["15% off"],
               "tenant":"tenant-001","effective":"2020-01-01T00:00:00Z"},
 "routes":[{"kind":"retrieval","name":"store:quotes/tenant-001","queries":["Acme discount"],"complete":true,
            "items":[{"id":"m1","text":"$SHIPPING"}]}]}
EOF

echo "== withsay revocation-check --request leak.json   (the store still returns the withdrawn text)"
# region withsay-snippet
set +e # the exit code is the point: 2 = found on a tested route, 3 = everything else; there is no 0
out=$(withsay revocation-check --request "$T/leak.json")
code=$?
set -e
# endregion withsay-snippet
echo "$out"
check A leak "exit=$code" "exit=2"
case $(echo "$out" | grep CONTRADICTED || true) in *leak_marker*) got=found ;; *) got=missing ;; esac
check A leak-line "$got" found

echo "== withsay revocation-check --request clear.json   (the store was fixed)"
set +e
out=$(withsay revocation-check --request "$T/clear.json")
code=$?
set -e
echo "$out"
check B not-observed "exit=$code" "exit=3"
case $out in *"not observed on the tested routes; this does not show the source is gone"*) got=stated ;; *) got=missing ;; esac
check B statement "$got" stated

echo "== withsay revocation-check --request bad.json   (a marker under 12 characters)"
before=$(entries)
set +e
withsay revocation-check --request "$T/bad.json"
code=$?
set -e
check C refused "exit=$code" "exit=64"
check C nothing-appended "entries=$(entries)" "entries=$before"

echo "== withsay watch --no-follow"
withsay watch --no-follow >"$T/watch.txt"
cat "$T/watch.txt"
check D receipts-printed "lines=$(wc -l <"$T/watch.txt" | tr -d ' ')" "lines=4"

echo "== withsay verify"
set +e
withsay verify
code=$?
set -e
check E verify "exit=$code" "exit=0"

echo "== grep for the source text in the ledger"
# The log holds DSSE envelopes (base64), so a grep of the raw file proves little: also grep `withsay export`, which
# decodes every statement.
withsay export --out "$T/export.jsonl" 2>/dev/null
found=0
grep -qF source.revocation "$T/export.jsonl" || found=99 # the decoded file must hold the receipts, or the grep proves nothing
for f in "$T/root/.withsay/log/entries.jsonl" "$T/export.jsonl"; do
  for s in "15% loyalty discount" "PA-2026-0042" "Acme gets"; do
    if grep -qF -- "$s" "$f"; then found=$((found + 1)); fi
  done
done
check F no-source-text "matches=$found" "matches=0"

echo
if [ "$FAILED" = 0 ]; then echo "all checks ok"; else echo "some checks FAILED"; fi
exit "$FAILED"
