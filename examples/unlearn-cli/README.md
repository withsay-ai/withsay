# withsay unlearn from the shell

`withsay unlearn` with no client library: plan, apply, verify and restore on two Markdown files, and what it does when
no copy is kept or the process stops half way.

**Withsay changes no model.** It acts on the files it is pointed at, at the application layer. It cannot change a
model's weights, and every result prints the list of what it did not reach.

```sh
withsay unlearn plan --text "$SUBJECT" --marker "$MARKER" --paths 'notes/**'   # changes nothing; prints a draft id
withsay unlearn apply P-… --yes                  # placeholders in the files; the originals go to the vault
withsay unlearn verify W-… --request req.json    # exit 2: found on a tested route. exit 3: everything else
withsay unlearn restore W-…                      # byte-identical, read back
```

`verify` never exits 0: not finding the subject on the routes you tested shows nothing about the routes you did not
test.

## Run

```sh
WITHSAY_BIN=$PWD/../../target/debug/withsay sh run.sh    # after `cargo build`
```

Everything happens in a `mktemp -d` directory with its own `HOME`, `WITHSAY_HOME`, key directory and empty git config,
and it is deleted at exit. There is no network. The script exits non-zero if a check fails.

| | Check |
| --- | --- |
| A | `plan` finds the subject in both files, changes none, lists the 12 fixed things not reached |
| B | `apply` exits 0 and writes a placeholder in each file; the log and its export hold no subject text; `list` and `show` print the `--label` |
| C | a search of the repository for the marker finds only `archive/old.md`, which the plan was not given |
| E | `verify` with no request exits 3 (`incomplete`, with a `reason:` line that counts `routes with no control fact: 2`, and `routes not observed` lists those two routes); with a request over both notes and a control fact it exits 3 with the fixed `not observed on the tested routes; this does not show the source is gone` |
| F | a request that names `file:archive/old.md` as not tested lists it (exit 3); once its route is given the copy is found (exit 2) |
| G | `restore` exits 0, says `restored byte-identical`, and `cmp` finds no difference |
| H | `withsay verify` exits 0, and the vault is under `WITHSAY_HOME`, outside the repository |
| I | with `--no-recovery`, `restore` exits 64 and prints `no copy was kept; restoration is not possible. Other copies may exist: see not reached` |
| J | a journal cut after its `intent` line, with the file not yet written: `apply --resume` finishes the edit (the journal then has 2 lines: the intent it already held, and `done`), and restore returns the original bytes |
| K | `withsay verify` exits 0 again after every step |

There is no line D: the CLI has no output guard. Step J simulates the crash by cutting the journal after its intent line
and putting the original file back; `apply --resume` then finds the draft where `apply` left it (in the vault) and finishes the edit.
Resume does not announce a batch the journal already announced: when the `intent` line is there for the same bytes, it is kept and not written again, so the journal ends with that `intent` and one `done`: 2 lines. An earlier daemon wrote the `intent` a second time and left 3.
