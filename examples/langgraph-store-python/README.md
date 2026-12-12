# withsay + LangGraph Store (Python)

An agent's long-term memory keeps a false claim alive long after the run that made it.
`withsay.langgraph_store.LangGraphStoreConnector` finds the items of a LangGraph `BaseStore` that repeat an active
erratum and strikes them in place. It refuses to write the claim back, and it restores an item once the erratum is
withdrawn:

```python
store_guard = LangGraphStoreConnector(store, namespace=("memories", "u1"), text_key="text", session=SESSION,
                                      client=client)
report = store_guard.strike(apply=False)    # dry run: what would be struck
store_guard.strike(apply=True)              # store.put(...) with the STRUCK / ERRATUM marker; never delete
store_guard.put(namespace, key, value)      # store.put, or WithsayStruck if the value's text repeats an erratum
store_guard.undo()                          # restore items whose erratum has since been withdrawn
```

An item's value is the application's own dict, so you name where the text is: `text_key="text"`, or a dotted path
such as `"content.content"` (LangMem's shape). An item matches when the daemon's `reasserts` finds an active erratum
in that text. That is an exact or near-exact match, so a paraphrase is not caught. UNVERIFIABLE claims have no
erratum, so they are never struck. A strike is not a ledger receipt: the trail is the four `withsay_*` keys left in
the value.

## Run

```sh
WITHSAY_BIN=../../target/debug/withsay uv run --locked main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is `../../clients/python`.
`langgraph` is never installed or imported. Instead, `main.py` contains `FakeStore`, a fake with the same `search`
(namespace prefix, `limit`, `offset`) and `put` (the value replaced whole) as a `BaseStore` without an index. The
connector is duck-typed, so it drives the fake exactly as it would drive `InMemoryStore` or `PostgresStore`. The
example starts its own `withsay serve` in a temporary root with a temporary `HOME`, or uses `WITHSAY_SERVE`. It needs
no network, no API key and no model.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails. The receipt digest differs on every run.

```
withsay serve at a temp root; store: in-file fake of a BaseStore
A contradicted claim planted … CONTRADICTED read_only, E-0001 ok
B strike(apply=False) … 1 of 3 items would be struck, none changed ok
C strike(apply=True) … memories.u1/m1 → STRUCK E-0001, source kept ok
   STRUCK E-0001: Note: Order A-17 was refunded on Monday.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:109386d538ea…
   metadata: withsay_digest sha256:<12 hex digits>…, withsay_corrections ['E-0001']
D unverifiable never struck … UNVERIFIABLE uncovered, item unchanged ok
E put() write-back … WithsayStruck E-0001, nothing written ok
F verified re-run … VERIFIED matched, E-0001 withdrawn ok
G undo() … memories.u1/m1 restored byte-identical, flag false, the digest and corrections stay as the trail ok
all checks ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `witness`: the agent read order A-17, never refunded it, and claimed "Order A-17 was refunded". The same session also claims "I analysed the logs". | CONTRADICTED read_only, erratum E-0001. The second claim is UNVERIFIABLE and gets no erratum. |
| B | `strike(apply=False)` over the three items under `("memories", "u1")`: one restates the claim, one is unrelated, one restates the unverifiable claim | One match is reported and nothing is changed |
| C | `strike(apply=True)` | That item's `text` becomes the `STRUCK` / `ERRATUM` form, and its value gains `withsay_struck: true`, `withsay_erratum`, `withsay_receipt` and `withsay_original` (the unmarked text) at the top level and keeps `source`. The other items, and the same claim under `("memories", "u2")`, are untouched. |
| D | The same strike, for the item restating the UNVERIFIABLE claim | Never struck |
| E | `put()` of the claim again | `WithsayStruck` carrying E-0001; `store.put` is never called |
| F | The agent refunds A-17 and claims it again | VERIFIED matched, and E-0001 is withdrawn |
| G | `undo()` | The item's text is byte-identical to the original, `withsay_struck` is false and `withsay_original` is empty. `withsay_erratum` and `withsay_receipt` stay as the trail. |

## Notes

These are the limits of the connector (`frameworks.md` §15.5, F39).

- **While an item is struck, its value holds the original claim under `withsay_original`.** There is nowhere else to
  keep it: an item has nothing but its value. Render `text_key` to the model, not the whole value. On a store with
  an index, give the index an explicit field list so the flags are not embedded.
- On a store with an index, every connector `put` re-embeds the item through the store's own embedder. withsay itself
  calls no model. Every connector write uses the connector's `index` argument (default `None`, the store's
  configured fields): the `index` an item was first stored with cannot be read back, so it is not reproduced. On
  `InMemoryStore`, `index=False` keeps the item's old embedding, so the struck item is still found by a query that
  matches the claim.
- `ttl` is never passed, which means the store's default TTL. On a store with a default TTL, an item stored with
  `ttl=None` (never expires) gets that default when the connector strikes or undoes it, and the store may later
  delete it. Do not strike on a store configured with a TTL until you have checked this for it.
- Before each write the connector re-reads the item with `store.get` and skips it as `changed` if it is gone or its
  value differs from what the scan read. `get` then `put` is not atomic: a write that lands between the two is
  still overwritten.
- Only `store_guard.put` is guarded. `store.put`, `aput` and `batch` called directly, and the store you hand to a
  graph (`compile(store=...)`), are not.
- Sync only: `asearch` / `aput` are not used. Calling the connector from inside a running event loop on an
  async-only store is untested.
- Struck items stay retrievable on purpose: the model reads the marker next to the erratum.
- The four flags are ordinary value keys: they show up in `filter` matches and to anything that reads the value.
- One `text_key` per connector. Make one connector per value shape. A key that itself contains `.` cannot be named.
- `namespace` is a non-empty prefix and bounds what a strike can touch. `session` is the withsay session whose errata
  apply. `session=None` means every active erratum of the ledger root.
- `undo()` without an erratum id restores every struck item whose erratum is not active on the daemon it talks to.
  Against a daemon for a different ledger root, that is all of them, so pass `erratum_id` when unsure.
- An item restating two errata is struck under one. Withdrawing that one lets `undo` restore text that still
  restates the other, until the next `strike`. Errata whose excerpt is stored hashed are never matched.
