#!/bin/sh
# withsay unlearn from the shell (docs/design/unlearn.md section 4): plan, apply, verify, restore, and what happens
# when no copy is kept or the process stops half way.
# temp root -> init -> plan -> apply -> verify (exit 3) -> a planted copy (exit 2) -> restore + cmp -> --no-recovery
# -> a truncated journal + apply --resume. No client library, no network, no model, no stores (the CLI has none).
# Withsay acts on files and prompts at the application layer. It cannot change a model's weights.
# Usage: WITHSAY_BIN=/path/to/withsay sh run.sh
set -eu

: "${WITHSAY_BIN:?set WITHSAY_BIN to a built withsay binary}"
BIN=$WITHSAY_BIN

# Everything lives in a temp dir: a user's real $HOME, keys, ~/.claude and git config are never touched. The ledger
# root is $T/root (the "repository"); the vault lives under WITHSAY_HOME, in $T/home, outside it.
T=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$T"' EXIT INT TERM
for v in $(env | sed -n 's/^\(WITHSAY_[A-Z_]*\)=.*/\1/p'); do [ "$v" = WITHSAY_BIN ] || unset "$v"; done
mkdir -p "$T/home" "$T/root/notes" "$T/root/archive" "$T/orig"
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
# has <text> <pattern>: "yes" or "no", for use inside check.
has() { case $1 in *"$2"*) echo yes ;; *) echo no ;; esac; }

# run <args...>: one withsay call. $out holds stdout and stderr, $code the exit code. Nothing is printed.
run() {
  set +e
  out=$("$BIN" --no-color --no-banner "$@" 2>&1)
  code=$?
  set -e
}
# show: print $out without the indented lists (they are printed in full once, at A, and held in `never` every time).
show() { printf '%s\n' "$out" | grep -v '^  [a-z]' || true; }
# field <prefix>: the word after a line start in $out (a draft or withholding id).
field() { printf '%s\n' "$out" | sed -n "s/^$1 \\(.*\\)/\\1/p" | head -1 | cut -d' ' -f1; }

"$BIN" --no-color --no-banner init --harness none >/dev/null
echo "withsay acts on files at the application layer. It cannot change model weights: nothing here reaches a model."

# The subject, two files that state it, a control fact, and a copy planted where the plan was not pointed.
SUBJECT="The 15% loyalty discount for Globex applies to every renewal this year."
MARKER="15% loyalty discount for Globex"
SHIPPING="Orders ship within 5 business days of payment."
printf '# Account notes\n%s\nSee the shipping terms below.\n' "$SUBJECT" >notes/pricing.md
printf '# Renewal summary\nGlobex renews in March. %s\n' "$SUBJECT" >notes/summary.md
printf 'Archive copy: %s\n' "$SUBJECT" >archive/old.md
cp notes/pricing.md "$T/orig/pricing.md"
cp notes/summary.md "$T/orig/summary.md"

echo "== withsay unlearn plan --text … --marker … --paths 'notes/**'   (changes nothing)"
# region withsay-snippet
run unlearn plan --label globex-pricing --text "$SUBJECT" --marker "$MARKER" --paths 'notes/**'
# endregion withsay-snippet
echo "$out"
DRAFT=$(printf '%s\n' "$out" | sed -n 's/^draft \(P-[0-9a-f]*\).*/\1/p')
check A plan "exit=$code" "exit=0"
check A occurrences "files=$(printf '%s\n' "$out" | grep -c '^[0-9]* file:notes/')" "files=2"
check A not-reached "weights=$(printf '%s\n' "$out" | grep -c 'trained or fine-tuned model weights')" "weights=1"
check A unchanged "$(cmp -s notes/pricing.md "$T/orig/pricing.md" && cmp -s notes/summary.md "$T/orig/summary.md" && echo same)" same

echo "== withsay unlearn apply $DRAFT --yes"
run unlearn apply "$DRAFT" --yes
show
W=$(printf '%s\n' "$out" | sed -n 's/.*nothing was verified; run: withsay unlearn verify \(W-[0-9]*\).*/\1/p')
check B apply "exit=$code" "exit=0"
check B placeholders "files=$(grep -l '^.*\[withheld '"$W"' #' notes/*.md | wc -l | tr -d ' ')" "files=2"
"$BIN" export --out "$T/export.jsonl" >/dev/null 2>&1
found=0
grep -qF subject.withholding "$T/export.jsonl" || found=99 # the decoded file must hold the receipts, or the grep proves nothing
for f in "$T/root/.withsay/log/entries.jsonl" "$T/export.jsonl"; do
  for s in "$MARKER" "Globex"; do if grep -qF -- "$s" "$f"; then found=$((found + 1)); fi; done
done
check B receipt-text "matches=$found" "matches=0"

echo "== what the next reader of the repository finds"
echo "grep -rlF '$MARKER' ."
grep -rlF -- "$MARKER" . || true
check C next-read "files=$(grep -rlF -- "$MARKER" . | tr '\n' ' ' | sed 's/ $//')" "files=./archive/old.md"
echo "(the file in archive/ was not given to the plan: it still states the subject)"

echo "== withsay unlearn verify $W   (no request: the one route the CLI can test)"
run unlearn verify "$W"
show
check E verify-exit "exit=$code" "exit=3"
check E status "$(has "$out" 'status: incomplete')" yes

# The caller's own test, as a request file: the notes searched for the subject, a control fact found on the same
# route, and the routes the caller did not test. `complete` is the caller's word, never withsay's.
CONTROL='{"source":{"id":"shipping-terms","text":"'"$SHIPPING"'"},"markers":["ship within 5 business days"]}'
# route <file>: one retrieval route: the text of <file> and the control fact, as a search returned them.
route() {
  echo '{"kind":"retrieval","name":"file:'"$1"'","queries":["Globex discount"],"complete":true,"items":[{"id":"'"$1"'","text":"'"$(tr '\n' ' ' <"$1")"'"},{"id":"ship","text":"'"$SHIPPING"'"}]}'
}
ROUTES=$(route notes/pricing.md),$(route notes/summary.md)
echo '{"control":'"$CONTROL"',"routes":['"$ROUTES"'],"unobserved":[]}' >"$T/clear.json"
echo "== withsay unlearn verify $W --request clear.json   (both notes searched, a control fact found)"
run unlearn verify "$W" --request "$T/clear.json"
show
check E verify-exit "exit=$code" "exit=3"
check E statement "$(has "$out" 'not observed on the tested routes; this does not show the source is gone')" yes
check E control "$(has "$out" 'control_found')" yes

# F: the archive copy sits where the plan was not pointed. A request can only list it.
echo '{"control":'"$CONTROL"',"routes":['"$ROUTES"'],"unobserved":["file:archive/old.md"]}' >"$T/listed.json"
echo "== withsay unlearn verify $W --request listed.json   (archive/ named as not tested)"
run unlearn verify "$W" --request "$T/listed.json"
show
check F untested-listed "$(has "$out" 'routes not observed: file:archive/old.md')" yes
check F listed-exit "exit=$code" "exit=3"

# ... and once the route is given, the copy is found.
echo '{"control":'"$CONTROL"',"routes":['"$ROUTES"','"$(route archive/old.md)"'],"unobserved":[]}' >"$T/found.json"
echo "== withsay unlearn verify $W --request found.json   (the archive route is now given)"
run unlearn verify "$W" --request "$T/found.json"
show
check F planted-copy "exit=$code" "exit=2"
check F found-line "$(has "$out" 'found on the tested route')" yes

echo "== withsay unlearn restore $W"
run unlearn restore "$W"
show
check G restore "exit=$code" "exit=0"
check G byte-identical "$(cmp -s notes/pricing.md "$T/orig/pricing.md" && cmp -s notes/summary.md "$T/orig/summary.md" && echo same)" same
check G stated "$(has "$out" 'restored byte-identical in file:notes/pricing.md')" yes

echo "== withsay verify, and where the vault is"
set +e
"$BIN" --no-color --no-banner verify
code=$?
set -e
check H ledger-verify "exit=$code" "exit=0"
VAULT=$WITHSAY_HOME/vault
case $VAULT in "$T/root"/*) where=inside ;; *) where=outside ;; esac
check H vault "$where the repository, $([ -d "$VAULT" ] && echo present || echo absent)" "outside the repository, present"

echo "== withsay unlearn plan --no-recovery, apply, then restore"
EXTRA="The partner rebate of 4.25% applies to all Q1 orders."
printf 'Rebates.\n%s\n' "$EXTRA" >notes/extra.md
run unlearn plan --no-recovery --label partner-rebate --text "$EXTRA" --marker "partner rebate of 4.25%" --paths notes/extra.md
DRAFT2=$(printf '%s\n' "$out" | sed -n 's/^draft \(P-[0-9a-f]*\).*/\1/p')
run unlearn apply "$DRAFT2" --yes
W2=$(printf '%s\n' "$out" | sed -n 's/.*nothing was verified; run: withsay unlearn verify \(W-[0-9]*\).*/\1/p')
check I no-recovery "$(has "$out" 'recovery: none')" yes
run unlearn restore "$W2"
echo "$out"
check I restore-exit "exit=$code" "exit=64"
check I sentence "$out" "withsay: no copy was kept; restoration is not possible. Other copies may exist: see not reached"
check I still-withheld "$(grep -c '4.25%' notes/extra.md || true)" 0

echo "== a crash after the journal's intent line, then withsay unlearn apply --resume"
CRASH="The holiday surcharge of 7.5% applies to all December orders."
printf 'Surcharges.\n%s\n' "$CRASH" >notes/crash.md
cp notes/crash.md "$T/orig/crash.md"
run unlearn plan --label holiday-surcharge --text "$CRASH" --marker "holiday surcharge of 7.5%" --paths notes/crash.md
DRAFT3=$(printf '%s\n' "$out" | sed -n 's/^draft \(P-[0-9a-f]*\).*/\1/p')
V=$(ls -d "$WITHSAY_HOME"/vault/*)
# Workaround: `apply --resume` reads the draft file first, but apply moves it into the vault, so a real resume after
# this crash point finds no draft. Keep a copy and put it back below.
cp "$V/drafts/$DRAFT3.rec" "$T/draft.rec"
run unlearn apply "$DRAFT3" --yes
W3=$(printf '%s\n' "$out" | sed -n 's/.*nothing was verified; run: withsay unlearn verify \(W-[0-9]*\).*/\1/p')
J=$V/$W3/journal.jsonl
echo "journal lines before the crash: $(wc -l <"$J" | tr -d ' ')"
head -n 1 "$J" >"$T/journal.cut" && cp "$T/journal.cut" "$J" # the intent line is durable, the done line is not
cp "$T/orig/crash.md" notes/crash.md                         # and the file was not written yet
cp "$T/draft.rec" "$V/drafts/$DRAFT3.rec"
check J crashed "journal=$(wc -l <"$J" | tr -d ' ') line, file=$(grep -c 'holiday surcharge' notes/crash.md) copy" \
  "journal=1 line, file=1 copy"
run unlearn apply "$DRAFT3" --resume
show
check J resume "exit=$code" "exit=0"
check J resumed "journal=$(wc -l <"$J" | tr -d ' ') lines, file=$(grep -c 'holiday surcharge' notes/crash.md) copy" \
  "journal=2 lines, file=0 copy"
run unlearn restore "$W3"
check J restore "$(cmp -s notes/crash.md "$T/orig/crash.md" && echo same)" same

echo "== withsay verify, once more"
set +e
"$BIN" --no-color --no-banner verify
code=$?
set -e
check K ledger-verify "exit=$code" "exit=0"

echo
if [ "$FAILED" = 0 ]; then echo "all checks ok"; else echo "some checks FAILED"; fi
exit "$FAILED"
