# Runbook for an operator running scopes

For an operator who runs `withsay managed` on their own machine. No managed service exists; this is a runbook for code you run yourself. Withsay changes no model. Every scope of one scope root belongs to one operating-system user, and a process running as that user can read all of them.

Each section below is a recovery that `withsay managed drill` runs against a throwaway scope. A drill shows that the steps behave so on the machine that ran it. Run the drills on your own machine and against copies of your own files before you rely on a step. Nothing here was run against your backups.

Variables used below: `ROOT` is the scope root, `NAME` a scope, `S=$ROOT/$NAME`. `eval "$(withsay managed --scope-root $ROOT env --scope $NAME | grep '^export')"` points ordinary commands at the scope.

## Before anything: keep copies

- Copy `S/.withsay/log/entries.jsonl`, `checkpoints.txt` and `origin` somewhere that is not `S`, on a schedule you choose. A lost or cut log tail is recovered only from such a copy.
- Keep a copy of `S/keys/key` (key file scopes) in a place only the owner can read. A lost key file cannot be recovered by withsay.
- `S/keys/origin.pub` is the scope's first public key. A verifier of a rotated ledger needs it.

## Drills

```text
withsay managed --scope-root DIR drill --kind lost-index
withsay managed --scope-root DIR drill --kind truncated-tail
withsay managed --scope-root DIR drill --kind missing-checkpoint
withsay managed --scope-root DIR drill --kind bad-key
withsay managed --scope-root DIR rehearse-rotation
```

Add `--json` for a machine-readable report and `--keep` to keep the throwaway scope. The exit code is 0 when every step behaved as written below and 3 when one did not.

## Lost index (`lost-index`)

Sign: `index.sqlite` is missing or fails to open; a command says the index is rebuilt.

1. Do nothing to the log files. `withsay managed verify --scope NAME` reads only the log and does not depend on the index.
2. Open the ledger with any read command (`withsay watch --no-follow`). The index is rebuilt from `log/entries.jsonl`.
3. Appends continue the chain.

Recovered: every receipt row. Not recovered: occurrence and strike rows. They are local, unsigned evidence that only a new `trace` writes.

## Truncated tail (`truncated-tail`)

Sign: `verify` says the file does not end with a newline; an append is refused with "incomplete line".

1. Stop every writer of the scope.
2. Copy the damaged `entries.jsonl` somewhere else.
3. If you hold a copy that begins with the bytes that remain: put the copy in place and run `withsay managed verify --scope NAME`. Expect ok.
4. If you hold no copy: cut the file back to the last complete line and keep the cut bytes. The entries left check one by one, but a checkpoint signed over the lost entry stays in `checkpoints.txt` and `verify` reports that its size exceeds the entries held. That entry is not recovered, and the report says so.

## Missing checkpoint (`missing-checkpoint`)

Sign: `verify` holds and warns that N entries follow the last checkpoint; or, with the whole file empty, fails with "entries are not covered by any checkpoint".

1. Run `withsay managed checkpoint --scope NAME`. It signs a checkpoint over every entry that no checkpoint covers, with the scope's custody.
2. Run `withsay managed verify --scope NAME`. Expect ok and no entries after the last checkpoint.

When the checkpoint, the key, the entries and the config hash are the same, the new record is byte for byte the lost one (Ed25519 signatures here are deterministic); the drill reports whether it was. Not recovered: any earlier checkpoint that a later one covers, and the time a lost checkpoint was first signed (the file holds none).

## Bad key (`bad-key`)

Sign: a command says the signing key file is readable by group or others, is not the key pinned in `keys/key.pub`, or is missing.

1. Mode: `chmod 600 S/keys/key`.
2. Replaced: put the owner's copy of the key file back (mode 600). The scope refuses a key file that is not the key in `keys/key.pub`, so nothing is signed with the wrong key.
3. Missing with no copy: the history still verifies against `keys/key.pub`. Nothing here can extend this ledger: a rotation entry must be signed by the old key. Starting a new ledger under a new key is the operator's decision and is not done by any command here.

## Rotating a key (`rehearse-rotation`)

Rehearse in a throwaway scope first: `withsay managed --scope-root DIR rehearse-rotation`. The report lists each step.

1. `withsay managed rotate --scope NAME`: a new key is written to `keys/pending/`, the old key signs a rotation entry and a checkpoint, the old key files move to `keys/retired/`, the new key takes `keys/key` and `keys/key.pub`.
2. Verify with the first key: `withsay verify --key S/keys/origin.pub`. With the current key alone the older entries are refused. Give `lineage --check-bundle` every key that signed a cited receipt.
3. An interrupted rotation is finished by running `rotate` again. A pending key the ledger already names is moved in; one it does not name is discarded. If the stop came after the old key files moved and before the new ones did, `rotate` cannot load a key: copy `keys/pending/key` and `keys/pending/key.pub` to `keys/key` and `keys/key.pub` by hand (mode 600) and delete `keys/pending/`. The ledger already names that key.
4. `keys/retired/` holds the old key file. Decide what to do with it; withsay does not destroy it.

For an external signer, rotate on the signer's side. withsay does not rotate an external signer.

## Operators

`withsay managed incomplete --scope NAME` lists the scope's withholdings in the state `partly_applied`, with age and operator, and exits 3 while any has none. `withsay managed operator --scope NAME --op W-0001 --name NAME` names one. Finish or restore the operation with `withsay unlearn`; naming an operator does not act on it.

## Not covered here

Isolation between operating-system users, machines and processes; the strength of whatever sits behind an external signer; backups, which are yours; a second failure during a recovery.
