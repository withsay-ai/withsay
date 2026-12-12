# withsay unlearn on a Graphiti graph (Python)

A knowledge graph keeps a fact on an edge, and the episode it came from keeps the same words.
`GraphitiConnector` plugs a Graphiti graph into `withsay.unlearn`: the edge's `fact` is rewritten to a placeholder on
the same edge and re-embedded with your embedder, the original goes to a vault outside the repository, and `restore`
writes it back.

**Withsay changes no model.** It acts on the edge facts the connector is given. It cannot change a model's weights,
and the episode that states the fact is a different channel that the connector does not reach: the example finds it
once a route over the episodes is given to `verify`.

```python
graph = GraphitiConnector(graphiti, group_ids=["support"], session=None, client=client, name="graphiti:support")
plan = await U.aplan(client, U.Subject("globex-discount", text=FACT, markers=[MARKER]), [graph], recovery=True)
applied = await U.aapply(client, plan, [graph])      # e3.fact is a placeholder, re-embedded once
...
restored = await U.arestore(client, applied.id, [graph])
```

## Run

```sh
WITHSAY_BIN=$PWD/../../target/debug/withsay uv run --locked main.py    # after `cargo build`
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is `../../clients/python`.
`graphiti-core` is never installed or imported: `main.py` holds `FakeGraphiti`, whose edges save as Neo4j does (the
whole property map is replaced). The example starts its own `withsay serve` in a temporary root with a temporary
`HOME` and `WITHSAY_HOME` and needs no network, database, API key or model. It exits 0 when every line ends in `ok`,
and 1 otherwise.

| | What is checked |
| --- | --- |
| A | `plan` names the one edge that states the fact (`e3`), writes nothing and does not call the embedder; it also lists the graph's history items (`history:graphiti:support:history`, 2 entries) as not reached |
| W | the first of the 12 fixed things not reached is the model's weights |
| B | `apply` rewrites `e3` to a placeholder, keeps its temporal fields and attributes, re-embeds it once and leaves the other edges alone; the receipts hold no subject text |
| C | what the next run retrieves holds the placeholder |
| E | the whole scope, vouched complete by `locate`, searched with a control fact: the route says `not_observed` and the control is found, with the fixed sentence, but the status is `needs_attention`. The plan listed the graph's history as not reached and no route reads it, so no route result alone can say more. Earlier this line expected `not_observed`. The connector's own top-k search says `needs_attention` too. `reasons` is asserted: `1 channel found and not reached` and nothing else (the history channel holds two entries and is counted once; an earlier daemon counted the entries and said 2). Its `statement` is `needs attention: a channel that held the subject was not reached`, not the fixed `not_observed` sentence |
| L | `add_episode` with the fact is refused before it reaches the graph |
| S | that refusal is a sighting: `verify` counts exactly one since the declaration (earlier: at least one) and `reasons` adds `1 guard sighting since the last complete check` |
| F | the episode that states the fact is listed under `unobserved`; the status stays `needs_attention` (the history items are still listed as not reached; earlier this line expected `incomplete`), and once its route is given `verify` finds the fact |
| G | `restore` makes the stored property map, embedding included, equal to the one before |
| H | `withsay verify` exits 0, and the vault is under `WITHSAY_HOME`, outside the repository |

There is no line D: nothing here sends an answer back. Limits: the episode, entity summaries and any other copy
stay as they were until you act on them, and `plan` lists only what the daemon found in the channels it was given. The
restored embedding equals the old one here because the embedder is deterministic.
