# withsay revocation-check from the shell

The revocation pilot with no client library: `withsay revocation-check --request FILE` reads a request, looks for a
source the caller declared withdrawn in what the tested routes returned, signs one receipt per route and exits.
There is no exit 0: **2** means the source was found on a tested route, **3** means everything else that ran
(nothing found, or a route could not be checked), because not finding a source shows nothing about routes you did not
test.

```sh
withsay revocation-check --request leak.json     # exit 2, and a CONTRADICTED leak_marker line
withsay revocation-check --request clear.json    # exit 3: not observed on the tested routes; this does not show the source is gone
withsay revocation-check --request bad.json      # exit 64, nothing appended to the ledger
```

A request is one JSON file: the `withdrawal` (source, markers, tenant, effective time), an optional `control`, the
`routes` with the items each returned (or a base64 checkpoint for a resume route) and the `unobserved` routes you did
not test. `run.sh` writes three of them by heredoc, then:

| | Check |
| --- | --- |
| A | a request whose route returns the withdrawn text: exit 2 and a `CONTRADICTED` `leak_marker` line |
| B | the same route without it, with a control: exit 3 and the fixed statement |
| C | a marker under 12 characters: exit 64, and the entry count is unchanged |
| D | `withsay watch --no-follow` prints the four receipts |
| E | `withsay verify` exits 0 |
| F | no marker text is in `log/entries.jsonl`, nor in `withsay export`, which decodes every statement |

The receipts hold labels and hashes, never the source text, the queries or the item ids.

## Run

```sh
WITHSAY_BIN=$PWD/../../target/debug/withsay sh run.sh    # after `cargo build`
```

Everything happens in a `mktemp -d` directory with its own `HOME`, `WITHSAY_HOME`, key directory and empty git
config, and it is deleted at exit. There is no network. The script exits non-zero if a check fails.
