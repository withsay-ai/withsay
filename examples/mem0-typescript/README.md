# withsay + Mem0 (TypeScript)

An agent's memory keeps a false claim alive long after the run that made it. `Mem0Connector` from `withsay/mem0`
finds the Mem0 memories that repeat an active erratum and strikes them in place. It refuses to write the claim back,
and it restores a memory once the erratum is withdrawn:

```ts
const memoryGuard = new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: SESSION, client });
const report = await memoryGuard.strike();          // dry run: what would be struck
await memoryGuard.strike({ apply: true });          // memory.update(id, { text, metadata }) with the marker; never delete
await memoryGuard.add(messages, { userId: 'u1' });  // memory.add, or WithsayStruck if a message repeats an erratum
await memoryGuard.undo();                           // restore memories whose erratum has since been withdrawn
```

`memory` is a `Memory` from `mem0ai/oss` or a `MemoryClient` from `mem0ai` (3.3.1; the connector is tested against fakes read from that source, not the real package). The connector tells them apart
by `batchUpdate`, which only `MemoryClient` has; pass `platform` to override. `filters` goes to `getAll` unchanged
and uses Mem0's **snake-case** identity keys (`{ user_id: 'u1' }`), although `add` takes camel-case `userId`.

A memory matches when the daemon's `reasserts` finds an active erratum in its text. UNVERIFIABLE claims have no
erratum, so they are never struck.

## Run

```sh
npm ci        # once; installs the local client from ../../clients/typescript (its dist/ must be built)
WITHSAY_BIN=$PWD/../../target/debug/withsay npm start
```

`npm start` runs `node main.ts` and relies on Node's built-in type stripping (tested on Node 25.5; `engines` asks
for ≥ 22.18). The only dependency is `../../clients/typescript`, installed as a copy (`install-links=true` in
`.npmrc`); after rebuilding the client, run `npm ci` again. `mem0ai` is never installed or imported: its instances
write `~/.mem0` and send telemetry unless `MEM0_TELEMETRY=false`. Instead, `main.ts` contains `FakeMemory`, a fake with
the same `add` / `getAll` / `update` / `history` shape as `Memory` with `infer: false`. The connector is duck-typed,
so it drives the fake exactly as it would drive `Memory`. The example starts its own `withsay serve` in a temporary
root with a temporary `HOME`, or uses `WITHSAY_SERVE`. It needs no network, no API key and no model.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails. The receipt digest differs on every run.

```
withsay serve at a temp root; memory: in-file fake of Memory (mem0ai/oss)
A contradicted claim planted … CONTRADICTED read_only, E-0001 ok
B strike({ apply: false }) … 1 of 3 memories would be struck, none changed ok
C strike({ apply: true }) … m1 → STRUCK E-0001, 2 history rows ok
   STRUCK E-0001: Note: Order A-17 was refunded on Monday.
   ERRATUM E-0001: no write call in this run: 1 read call, 0 writes; receipt sha256:4e680914e7bd…
   metadata: withsay_digest sha256:<12 hex digits>…, withsay_corrections ["E-0001"]
D unverifiable never struck … UNVERIFIABLE uncovered, memory unchanged ok
E add() write-back … WithsayStruck E-0001, nothing added ok
F verified re-run … VERIFIED matched, E-0001 withdrawn ok
G undo() … m1 restored byte-identical, flag false, the digest and corrections stay as the trail ok
all checks ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `witness`: the agent read order A-17, never refunded it, and claimed "Order A-17 was refunded". The same session also claims "I analysed the logs". | CONTRADICTED read_only, erratum E-0001. The second claim is UNVERIFIABLE and gets no erratum. |
| B | `strike({ apply: false })` over three memories: one restates the claim, one is unrelated, one restates the unverifiable claim | One match is reported and nothing is changed |
| C | `strike({ apply: true })` | That memory's text becomes the `STRUCK` / `ERRATUM` form, its metadata gains `withsay_struck: true` and keeps `source`, and `history()` gains an `UPDATE` row. The other memories are untouched. |
| D | The same strike, for the memory restating the UNVERIFIABLE claim | Never struck |
| E | `add()` of the claim again | `WithsayStruck` carrying E-0001; `memory.add` is never called |
| F | The agent refunds A-17 and claims it again | VERIFIED matched, and E-0001 is withdrawn |
| G | `undo()` | The memory's text is byte-identical to the original, and `withsay_struck` is false. `withsay_erratum` and `withsay_receipt` stay as the trail. |

## Notes

- `session` is required: the withsay session whose errata apply. `session: null` means every active erratum of the
  ledger root. Mem0 scopes and withsay sessions are not mapped to each other; you supply both.
- `undo()` without an erratum id restores every struck memory whose erratum is not active on the daemon it talks
  to. Against a daemon for a different ledger root, that is all of them, so pass the erratum id when unsure.
- `MemoryClient` (the platform) works too: the connector pages through `getAll` 100 at a time and sends the full
  merged metadata on `update`, so it is right whether the platform merges or replaces metadata.
- `add` checks a string, the string `content` of each message of an array, or a single `{ role, content }` object,
  skipping `system` messages; `messages` and `options` reach `memory.add` unchanged.

Limits:

1. The match is `reasserts` (exact or near-exact). With `infer: true` Mem0's LLM rewrites facts before storing them,
   so a paraphrase is caught neither by `add` nor by `strike`.
2. Mem0's own consolidation may rewrite a struck memory. Re-run `strike`; it is idempotent.
3. Struck memories stay retrievable on purpose: the model sees the marker next to the erratum.
4. `memory.update(...)` called directly is not guarded; only `Mem0Connector.add` is.
5. A strike is not a ledger receipt. The trail is Mem0's own `history()` plus the `withsay_*` metadata keys;
   `policy.strike` is not consulted, and `apply: true` is the caller's consent.
6. Errata whose excerpt is stored hashed (a hashing privacy setting) are never matched by `reasserts`.
7. A memory restating two errata is struck under one; withdrawing it lets `undo` restore text that still restates
   the other, until the next `strike`.
