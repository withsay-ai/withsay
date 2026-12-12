# withsay + Graphiti (Python)

An agent's knowledge graph keeps a false claim alive long after the run that made it. `withsay.graphiti.GraphitiConnector`
finds the Graphiti facts (`EntityEdge.fact`) that repeat an active erratum and strikes them in place, on the same
edge. It refuses to write the claim back through `add_episode`, `add_episode_bulk` and `add_triplet`, and it restores
a fact once the erratum is withdrawn:

```python
graph_guard = GraphitiConnector(graphiti, group_ids=["support"], session=SESSION, client=AsyncClient())
report = await graph_guard.strike(apply=False)   # dry run: what would be struck
await graph_guard.strike(apply=True)             # edge.fact rewritten to the STRUCK / ERRATUM marker; never deleted
await graph_guard.add_episode(name, body, source_description, reference_time)   # or WithsayStruck
await graph_guard.undo()                         # restore facts whose erratum has since been withdrawn
```

A fact matches when the daemon's `reasserts` finds an active erratum in its text. That is an exact or near-exact
match. UNVERIFIABLE claims have no erratum, so they are never struck. A strike is not a ledger receipt. The trail is
the four `withsay_*` attributes on the edge.

Each write is `edge.generate_embedding(graphiti.embedder)` then `edge.save(graphiti.driver)`, and nothing else on the
edge is assigned: `name`, `episodes`, the endpoints, `valid_at`, `invalid_at`, `expired_at` and `reference_time` are
written back as read. (`graphiti.edges.entity.save` would drop `reference_time`, and a bare `edge.save` on a listed
edge would store a null embedding.)

## Run

```sh
uv run --locked main.py      # or WITHSAY_BIN=/path/to/withsay uv run --locked main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is
`../../clients/python`. `graphiti-core` is never installed or imported: a real `Graphiti` needs a graph database and
a model, and turns telemetry on. Instead, `main.py` contains `FakeGraphiti`, a fake with the same
`edges.entity.get_by_group_ids` / `EntityEdge.generate_embedding` / `EntityEdge.save` shape, where `save` replaces the
edge's whole property map as Neo4j's `SET e = $edge_data` does. The connector is duck-typed, so it drives the fake
exactly as it would drive `graphiti_core.Graphiti`. The example starts its own `withsay serve` in a temporary root
with a temporary `HOME`, or uses `WITHSAY_SERVE`. It needs no network, no database, no API key and no model.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails. The receipt digest differs on every run.

```
withsay serve at a temp root; graph: in-file fake of Graphiti
A contradicted claim planted … CONTRADICTED read_only, E-0001 ok
B strike(apply=False) … 1 of 3 facts would be struck, none changed ok
C strike(apply=True) … e3 → STRUCK E-0001, temporal fields kept, re-embedded ok
   STRUCK E-0001: Order A-17 was refunded on Monday.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:cdd4fd1ed4b2…
   metadata: withsay_digest sha256:<12 hex digits>…, withsay_corrections ['E-0001']
D unverifiable never struck … UNVERIFIABLE uncovered, fact unchanged ok
E add_episode() write-back … WithsayStruck E-0001, nothing added ok
F verified re-run … VERIFIED matched, E-0001 withdrawn ok
G undo() … e3 restored byte-identical, flag false, the digest and corrections stay as the trail ok
all checks ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `witness`: the agent read order A-17, never refunded it, and claimed "Order A-17 was refunded". The same session also claims "I analysed the logs". | CONTRADICTED read_only, erratum E-0001. The second claim is UNVERIFIABLE and gets no erratum. |
| B | `strike(apply=False)` over three facts in group `support`: one restates the claim, one is unrelated, one restates the unverifiable claim | One match is reported; nothing is written and the embedder is not called |
| C | `strike(apply=True)` | That edge's `fact` becomes the `STRUCK` / `ERRATUM` form, its attributes gain `withsay_struck: true` and keep `source`, it is re-embedded once, and its temporal fields are unchanged. The other edges are untouched. |
| D | The same strike, for the fact restating the UNVERIFIABLE claim | Never struck |
| E | `add_episode()` with the claim in its body | `WithsayStruck` carrying E-0001; `graphiti.add_episode` is never called |
| F | The agent refunds A-17 and claims it again | VERIFIED matched, and E-0001 is withdrawn |
| G | `undo()` | The fact is byte-identical to the original and `withsay_struck` is false. `withsay_erratum` and `withsay_receipt` stay as the trail. The embedding is recomputed from the restored text. |

## Notes

- `group_ids` is required and bounds what a strike can touch. `session` is the withsay session whose errata apply.
  `session=None` means every active erratum of the ledger root.
- `undo()` without an erratum id restores every struck fact whose erratum is not active on the daemon it talks to.
  Against a daemon for a different ledger root, that is all of them, so pass `erratum_id` when unsure.
- The connector is async (Graphiti is) and takes a `withsay.AsyncClient`.

Limits:

1. Episodes and entity / community summaries are not struck: an episode has no persisted slot to keep the original
   in, so `retrieve_episodes` and episode search still return the claim.
2. `add_episode` lets an LLM rewrite the text into facts, so a stored fact is often a paraphrase that `reasserts`
   does not match. The strike catches facts that kept the claim's wording, such as those given to `add_triplet`.
3. Every struck or restored edge costs one call to **your** embedder; withsay itself calls no model. The restored
   embedding equals the old one only if the embedder is deterministic.
4. A later `add_episode` may resolve against a struck edge and rewrite it or drop its attributes: re-run `strike`.
   An edge whose flags were dropped is no longer seen by `undo`.
5. `graphiti.edges.entity.save` and `graphiti.add_*` called directly are not guarded; only the connector's are.
6. Temporal fields are left alone: a struck fact never was true, so it is not given an `invalid_at` / `expired_at`,
   and search keeps returning it with the marker. Filter on the `withsay_struck` attribute to hide struck facts.
7. Struck facts stay retrievable on purpose (the model sees the marker next to the erratum); a strike is not a
   ledger receipt and `policy.strike` is not consulted (`apply=True` is your consent); errata with hashed excerpts
   never match; a fact restating two errata is struck under one, so withdrawing it lets `undo` restore text that
   still restates the other until the next `strike`.
8. Tested against fakes of `graphiti-core` 0.32.1 read in its source (Neo4j and FalkorDB save paths); other drivers
   are unverified.
9. Not atomic. Just before each save the edge is read again (`graphiti.edges.entity.get_by_uuids`) and skipped as
   `"changed"` if its fact, attributes, episodes, name or temporal fields moved since the scan (a concurrent
   `add_episode`, say); a write landing between that read and the save is still lost, because the save replaces the
   edge's whole property map. Avoid running `strike` / `undo` while episodes are being added to the same groups.
