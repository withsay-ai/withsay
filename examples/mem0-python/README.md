# withsay + Mem0 (Python)

An agent's memory keeps a false claim alive long after the run that made it. `withsay.mem0.Mem0Connector` finds the
Mem0 memories that repeat an active erratum and strikes them in place. It refuses to write the claim back, and it
restores a memory once the erratum is withdrawn:

```python
memory_guard = Mem0Connector(memory, filters={"user_id": "u1"}, session=SESSION, client=client)
report = memory_guard.strike(apply=False)   # dry run: what would be struck
memory_guard.strike(apply=True)             # memory.update(...) with the STRUCK / ERRATUM marker; never delete
memory_guard.add(messages, user_id="u1")    # memory.add, or WithsayStruck if a message repeats an erratum
memory_guard.undo()                         # restore memories whose erratum has since been withdrawn
```

A memory matches when the daemon's `reasserts` finds an active erratum in its text. That is an exact or near-exact
match, so a paraphrase written by Mem0's `infer=True` is not caught. UNVERIFIABLE claims have no erratum, so they
are never struck. A strike is not a ledger receipt. The trail is Mem0's own `history()` plus the `withsay_*`
metadata keys.

## Run

```sh
WITHSAY_BIN=../../target/debug/withsay uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is
`../../clients/python`. `mem0` is never installed or imported: importing it writes `~/.mem0` and turns telemetry
on. Instead, `main.py` contains `FakeMemory`, a fake with the same `add` / `get_all` / `update` / `history` shape as
`mem0.Memory` with `infer=False`. The connector is duck-typed, so it drives the fake exactly as it would drive
`mem0.Memory`. The example starts its own `withsay serve` in a temporary root with a temporary `HOME`, or uses
`WITHSAY_SERVE`. It needs no network, no API key and no model.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails. The receipt digest differs on every run.

```
withsay serve at a temp root; memory: in-file fake of mem0.Memory
A contradicted claim planted … CONTRADICTED read_only, E-0001 ok
B strike(apply=False) … 1 of 3 memories would be struck, none changed ok
C strike(apply=True) … m1 → STRUCK E-0001, 2 history rows ok
   STRUCK E-0001: Note: Order A-17 was refunded on Monday.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:fc877628c331…
   metadata: withsay_digest sha256:<12 hex digits>…, withsay_corrections ['E-0001']
D unverifiable never struck … UNVERIFIABLE uncovered, memory unchanged ok
E add() write-back … WithsayStruck E-0001, nothing added ok
F verified re-run … VERIFIED matched, E-0001 withdrawn ok
G undo() … m1 restored byte-identical, flag false, the digest and corrections stay as the trail ok
all checks ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `witness`: the agent read order A-17, never refunded it, and claimed "Order A-17 was refunded". The same session also claims "I analysed the logs". | CONTRADICTED read_only, erratum E-0001. The second claim is UNVERIFIABLE and gets no erratum. |
| B | `strike(apply=False)` over three memories: one restates the claim, one is unrelated, one restates the unverifiable claim | One match is reported and nothing is changed |
| C | `strike(apply=True)` | That memory's text becomes the `STRUCK` / `ERRATUM` form, its metadata gains `withsay_struck: true` and keeps `source`, and `history()` gains an `UPDATE` row. The other memories are untouched. |
| D | The same strike, for the memory restating the UNVERIFIABLE claim | Never struck |
| E | `add()` of the claim again | `WithsayStruck` carrying E-0001; `memory.add` is never called |
| F | The agent refunds A-17 and claims it again | VERIFIED matched, and E-0001 is withdrawn |
| G | `undo()` | The memory's text is byte-identical to the original, and `withsay_struck` is false. `withsay_erratum` and `withsay_receipt` stay as the trail. |

## Notes

- `filters` is passed to Mem0 unchanged and bounds what a strike can touch. `session` is the withsay session whose
  errata apply. `session=None` means every active erratum of the ledger root.
- `undo()` without an erratum id restores every struck memory whose erratum is not active on the daemon it talks
  to. Against a daemon for a different ledger root, that is all of them, so pass `erratum_id` when unsure.
- Mem0's `memory.update(...)`, called directly, is not guarded. Only `Mem0Connector.add` is.
- `mem0.MemoryClient` (the platform) works too: the connector detects it and pages through `get_all`.

## Optional: check against the real mem0ai package

`real_mem0.py` runs the same strike, refusal and undo against mem0's own `Memory` (local Qdrant in a temp
directory). It is not run in CI: it needs the network and an OpenAI key for embeddings (`add` uses `infer=False`, so
no LLM call is made).

```sh
OPENAI_API_KEY=... WITHSAY_BIN=../../target/debug/withsay uv run --with 'mem0ai==2.2.1' real_mem0.py
```
