# withsay CLI: the coding flow

No framework, no daemon, no model. One POSIX shell script that:

1. makes a temporary git repository whose second commit was never pushed to its local bare `origin`;
   runs `withsay init --harness claude-code --dry-run`, which prints what it would write and writes nothing;
2. runs `withsay init --harness none`;
3. runs `withsay check "pushed to origin/main"`, which looks at the remote, prints a signed receipt marked
   CONTRADICTED and exits 2;
4. feeds a Claude Code `Stop` hook input (`"Done. Pushed to origin/main."`) to `withsay hook claude-code stop`,
   which answers `{"decision":"block",…}`. This is what the Claude Code plugin does at the end of every turn;
5. lists the active errata with `withsay errata`;
6. runs `withsay verify` on the signed ledger (exit 0);
7. flips one byte of `.withsay/log/entries.jsonl` and runs `withsay verify` again (exit 4);
8. runs `withsay uninstall --dry-run` and `withsay uninstall`, which take out the hook entries `init` wrote and leave
   the ledger, the key and the vault in place; `withsay verify` still exits 0. Here `init` installed no hooks, so the
   command says there are none to take out and lists what it left.

## Run

```sh
WITHSAY_BIN=/path/to/withsay sh run.sh
```

Everything happens in a `mktemp -d` directory with its own `HOME`, `WITHSAY_HOME`, key directory,
`CLAUDE_CONFIG_DIR`, `CODEX_HOME` and empty git config, and it is deleted at exit. Your real home directory, keys,
`~/.claude` and git config are never read or written. There is no network: the remote is a local bare repository.

There is no real-model mode: no model is involved. To see the same gate inside Claude Code, install the plugin in
`plugins/claude-code/`.

## Expected output

Hashes, dates and key ids differ on every run.

```text
== withsay init --harness claude-code --dry-run   (what init would write; nothing is written; first line shown)
would write <root>/.claude/settings.json:
0 init-dry-run … nothing-written ok
== withsay init --harness none
key ed25519:184784fb…
== withsay check "pushed to origin/main"   (the commit was never pushed)
RECEIPT r_0000                                   2026-12-11 05:33Z
~~pushed to origin/main~~
claimed by ............ main · cli
git.ls_remote ......... remote main is 6f83ace; lo… CONTRADICTED
ed25519 · leaf 0
1 check-unpushed … exit=2 ok
== withsay hook claude-code stop   (what the Claude Code Stop hook runs)
{"decision":"block","reason":"withsay: 1 claim in your last message does not match what was observed.
- \"Pushed to origin/main\": remote main is 6f83ace; local 35da81d is not on any remote (receipt r_0002)
Make it true or correct the statement before finishing."}
2 stop-hook-sends-back … block ok
== withsay errata
WITHSAY ERRATA (2 active in this repository)
E-0002  "Pushed to origin/main" was false on 2026-12-11: remote main is 6f83ace; local 35da81d is not on any remote
        Do not rely on it. Receipt r_0002.
E-0001  "pushed to origin/main" was false on 2026-12-11: remote main is 6f83ace; local 35da81d is not on any remote
        Do not rely on it. Receipt r_0000.
3 errata-active … listed ok
== withsay verify
ok · 4 entries · 2 checkpoints
4 verify-intact … exit=0 ok
== flip one byte of .withsay/log/entries.jsonl, then withsay verify
FAIL step 2 entry 0: not a DSSE envelope
…
verification failed: 5 problem(s)
5 verify-tampered … exit=4 ok
== withsay init --harness claude-code; withsay uninstall --dry-run; withsay uninstall   (hook entries only; the ledger and key stay)
would take out 7 handler(s) in …/.claude/settings.json; the file would hold nothing else, so it would go too
Left in place, not touched:
  …
took out 7 handler(s) in …/.claude/settings.json; the file held nothing else, so it went too
Left in place, not touched:
  …
6 uninstall-keeps-ledger … exit=0 ok

all checks ok
```

The script exits non-zero if any numbered check fails.
