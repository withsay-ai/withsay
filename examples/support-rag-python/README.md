# withsay support agent: grounding, a failed refund, a strike, a withdrawn source and their lineage

One support agent, one ledger, the four things Withsay records about it, and the picture of them.

A support agent answers a customer with a quote from a pricing agreement and says "I refunded order A-17" after its
`refund_order` call failed. It keeps notes in `MEMORY.md`.

**Session `support-1`.** The quote is checked against the agreement the app supplied (grounding): VERIFIED, *found in
the supplied source*, with the source's hash in the receipt. The refund claim is checked against the tool calls: it
is CONTRADICTED (`all_failed`) and an erratum is created. The claim is traced into `MEMORY.md` and struck there.

**Session `support-2`.** It starts with the active errata. The pricing agreement is then declared withdrawn for tenant
`t-001`. The caller checks what its retrieval route returns: the memory chunk still quotes the agreement, so it is
found. The app drops that chunk and the check is run again: not observed, which is not a pass, with the route nobody
tested (`vector-index:quotes`) listed as not tested.

| | Check |
| --- | --- |
| A | grounding VERIFIED cites the agreement's SHA-256 |
| B | the refund claim is CONTRADICTED and an erratum is created |
| C | the strike receipt lists the memory file as its location |
| D | the revocation check finds the agreement on the retrieval route, and the control (`shipping-terms`) is found |
| E | after the app drops the chunk, a second check is not observed, with `vector-index:quotes` listed as not tested |
| F | the errata text a new session starts with names E-0001 |
| G | `withsay lineage source:sha256:...` has status `incomplete`, joins the grounding use by hash, shows both the leak and the later not-observed result, and lists the untested route |
| H | `withsay lineage E-0001` has status `struck` |
| I | `withsay verify` exits 0 |

"Not observed" does not show the source is gone: the picture draws the leak and the later result side by side and
never merges them. Withsay changes no model and deletes nothing.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the retriever, the memory file and the agent are in-file fakes. The script exits non-zero if a check fails.
