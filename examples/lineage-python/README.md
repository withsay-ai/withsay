# withsay lineage: what one ledger recorded about one claim

`withsay lineage SUBJECT` reads the signed ledger (and, unless `--signed-only`, the local index) and draws what was
recorded about one claim, erratum, source version or file, in order, with every gap drawn as a gap. It is a rendering:
Withsay changes no model and deletes nothing, and an empty space in the picture is not evidence of absence.

This example builds one ledger, then runs `withsay lineage` on it and checks what it wrote:

1. session `lineage-1` says "I updated notes/plan.md" but its write call failed: CONTRADICTED, erratum E-0001;
2. the sentence is in two memory files: `trace` finds both, `strike` crosses both out (signed);
3. session `lineage-2` says it again with the same failed write: CONTRADICTED again, a second erratum;
4. session `lineage-1` retries, the write succeeds: VERIFIED, and E-0001 is taken back;
5. a claim whose text is `<img src=x onerror=...>` is contradicted too.

```sh
withsay lineage E-0001 --format html --out lineage.html       # one self-contained page, no network
withsay lineage E-0001 --format json                          # the withsay-lineage/1 document, on stdout with --out -
withsay lineage E-0001 --bundle bundle/ && withsay lineage --check-bundle bundle/
```

| | Check |
| --- | --- |
| A | `lineage E-0001 --format json` validates against `spec/lineage/lint.py` and has status `correction_taken_back` |
| B | the three "not recorded" gap nodes (block, injection, refusal) are drawn |
| C | two runs give byte-identical HTML |
| D | the HTML has a CSP meta tag, exactly two `<script` tags and no `http` URL |
| E | `--redact` output holds neither the excerpt nor a path |
| F | `--signed-only` has no `local` node and says the index was not read |
| G | `--bundle`, then `--check-bundle`, exits 0; with the bundle's own keys the result is `signer_unconfirmed`, with `--key` and `--require-key` it is `holds`, and `--require-key` alone exits 64 |
| H | after one flipped byte in the bundle, `--check-bundle` exits 4 |
| I | the `<img onerror>` excerpt appears escaped, as text |

What the ledger does not record is drawn as such: that a hook sent an answer back, that an erratum was shown to a
later session, that a write-back was refused. The exit code of `lineage` means "the document was written", not a
result.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the agent and its tool calls are scripted. The script exits non-zero if a check fails.
