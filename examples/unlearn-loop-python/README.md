# withsay unlearn on an agent loop (Python)

A ralph-style loop re-reads `PROMPT.md`, `notes.md` and `scratchpad.md` at the start of every iteration, so a fact in
any of them reaches the model again each time. `withsay.unlearn` withholds the fact from those files between two
iterations: the next iteration reads a placeholder that holds no copy of it.

**Withsay changes no model.** It acts on the three files and on nothing else. It cannot change a model's weights, and
iteration 2's context was already sent: both are listed as not reached, and the example prints the first.

```python
plan = U.plan(client, U.Subject("globex-discount", text=FACT, markers=[MARKER]), paths=FILES, recovery=True)
applied = U.apply(client, plan)               # PROMPT.md, notes.md, scratchpad.md hold placeholders
...
hits = U.scan(client, [text], session=SESSION, site="write_back")   # the loop's write tool: a hit refuses the write
```

## Run

```sh
WITHSAY_BIN=$PWD/../../target/debug/withsay uv run --locked main.py    # after `cargo build`
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is `../../clients/python`. The
example starts its own `withsay serve` in a temporary root with a temporary `HOME` and `WITHSAY_HOME`, uses a scripted
model, and needs no network, no API key and no real model. It exits 0 when every line ends in `ok`, and 1 otherwise.

| | What is checked |
| --- | --- |
| A | `plan` finds the fact in the three files, changes none, and lists the 12 fixed things no withholding reaches |
| W | the first of them is the model's weights |
| B | `apply` writes a placeholder in each file; the receipts and the ledger hold no subject text |
| E | right after apply, the three files searched with a control fact: `not_observed`, with the fixed sentence and an empty `reasons` list (nothing was left unreached: the plan found the fact only in files it was given), never a pass |
| C | the scripted model's input of iteration 3 holds three placeholders and not the fact |
| D | an answer that repeats the fact is sent back, and the model is asked again |
| L | the model's write of the fact into `notes.md` is refused and nothing is written |
| N | iteration 2's input did hold the fact; the context already sent is listed as not reached |
| S | the guard saw the fact twice in iteration 3, at the write-back (`site="write_back"`) and in the answer; `verify` counts both and says `needs_attention` |
| F | a copy in `handoff/` that the plan was not given is listed under `unobserved` (status `incomplete`; the sightings of S were acknowledged by that check), and found once its route is given |
| G | `restore` returns the three files byte-identical |
| H | `withsay verify` exits 0, and the vault is under `WITHSAY_HOME`, outside the repository |

Limits: `verify` tests only the routes it is given, and `complete` on a route is the caller's word. The loop's write
tool calls `scan` itself; a plain file write that does not go through it is found by the next `verify`, not refused.
