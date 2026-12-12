# Mem0: one memory, two corrections, taken back one at a time (Python)

One memory states two claims that were both contradicted and corrected: "Order A-17 was refunded" and "Ticket T-9
was closed". `Mem0Connector.strike` records both corrections on the one memory. Taking one back leaves the memory
marked for the other. Taking both back, in either order, ends in the original text, byte-identical.

```python
guard = Mem0Connector(memory, filters={"user_id": "u1"}, session=SESSION, client=client)
guard.strike(apply=True)   # one rewrite: STRUCK lines, then one ERRATUM line per correction in id order
guard.undo()               # withdraws the corrections that are no longer active, one at a time
```

```
A strike(apply=True) … m1 struck under E-0001, E-0002; the digest covers the whole text ok
   STRUCK E-0001: Note: Order A-17 was refunded; Ticket T-9 was closed.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:8f42520ba018…
   ERRATUM E-0002: no write call in this run: 1 read call, 0 writes; receipt sha256:54ff6076aebc…
B first claim taken back … VERIFIED, E-0001 withdrawn; m1 stays marked for E-0002 ok
C either order, the original … with E-0004 withdrawn first, m2 stays marked for E-0003; then both items are restored byte-identical ok
D reviewer's note kept … undo() reports changed for m3 and leaves its text as written ok
E restore keeps the edit … restored; review is 'approved', the text is the original ok
```

## What each line shows

- **A.** The metadata holds `withsay_digest` (the SHA-256 of the whole rendered text) and `withsay_corrections`
  (`erratum_id` and `receipt`, in id order). `withsay_erratum` and `withsay_receipt` still hold the first one, so an
  older client reads the item.
- **B.** A VERIFIED re-run withdraws one erratum. `undo()` asks the daemon which corrections still apply to the stored
  original and renders the memory again with those.
- **C.** The second memory is taken back second claim first. When no correction applies, the original goes back.
- **D.** Someone wrote a note on a correction line. The text no longer hashes to the digest, so `undo()` leaves the
  memory as it is and reports `changed`. The note is not lost.
- **E.** A withheld memory (`withsay.unlearn`, placeholder) has its metadata edited while the placeholder is in place.
  Restore puts the original text back, keeps the edit, and names the key it kept.

## What it does not do

The store is an in-memory fake that behaves like `mem0.Memory`; nothing here ran against a real Mem0 store. A daemon
that returns one correction per text cannot say which others apply: the connector says so on each line, and the
original goes back as before. The strike and the undo happen in the store; the ledger holds the verdicts and the
erratum receipts, not these actions.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay
uv run --locked main.py
```

Offline: no network, no key, no model. The daemon runs in a temp root with a temp `HOME`. The run exits 1 if a line
fails.
