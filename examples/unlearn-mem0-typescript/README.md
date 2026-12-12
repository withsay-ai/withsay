# withsay unlearn + Mem0 (TypeScript)

An app has a retired price in a note file and in two Mem0 scopes, and a model reads all three. `withsay/unlearn`
withholds that one subject: it writes a placeholder where the app shows the subject to a model, keeps what it replaced
in a local vault outside the repository, signs what it did, and says what it looked at and what it never reached.

**Withsay changes no model, and cannot change model weights.** It acts on the channels the caller gives it
(here a note file and two Mem0 scopes) and on the answer the app is about to send. Everything below is at that
layer, and the example prints that line.

```ts
const sales = new Mem0Connector(memory, { filters: { user_id: 'u1' }, session, client });
const scratch = new Mem0Connector(memory, { filters: { user_id: 'scratch' }, session, client, mode: 'delete' });
const subject = { id: 'initech-pilot-price', text, markers: ['Initech pilot price of 12 dollars per seat'] };

const plan = await U.plan(client, subject, { connectors: [sales, scratch], paths: ['notes/**'], recovery: true });
const applied = await U.apply(client, plan, [sales, scratch]);   // a placeholder in `u1`, the row dropped in `scratch`
const result = await U.verify(client, applied.id, { routes, control });
const restored = await U.restore(client, applied.id, { connectors: [sales, scratch] });
```

`U` is `withsay/unlearn`. The connector is `Mem0Connector` from `withsay/mem0`: `mode: 'placeholder'` (the default)
rewrites the memory in place and sets its `withsay_withheld` metadata key; `mode: 'delete'` drops the row in that store
only, and a restore re-adds the text with `infer: false` under a new id (`restored_new_id`).

## Run

```sh
npm ci        # once; installs the local client from ../../clients/typescript (its dist/ must be built)
WITHSAY_BIN=$PWD/../../target/debug/withsay npm start
```

`npm start` runs `node main.ts` and relies on Node's built-in type stripping (`engines` asks for >= 22.18). The only
dependency is `../../clients/typescript`, installed as a copy (`install-links=true` in `.npmrc`); after rebuilding the
client, run `npm ci` again. `mem0ai` is never installed or imported: `main.ts` holds `FakeMemory`, a fake with the
`add` / `getAll` / `update` / `delete` / `search` / `history` shape of `Memory` with `infer: false`, and its `history`
survives a `delete`, as Mem0's does. The model is a function that answers from what it is shown. The example starts its
own `withsay serve` in a temporary root with a temporary `HOME` (so the vault is under that `HOME`), and it needs no
network, no API key and no model. It exits 0 when every line ends in `ok`, and 1 if any check fails. The plan id (`P-…`) is
different on every run: it depends on the salt of that run's daemon.

## Expected output

```
withsay serve at a temp root; memory: in-file fake of Memory (mem0ai/oss); model: scripted
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
Withsay acts at the application layer: it cannot change model weights, and the model here is scripted.
A plan … 3 actions on file:notes/initech.md, store:mem0:scratch, store:mem0:u1; 12 things never reached; P-2d8d5856 ok
   never reached:
     trained or fine-tuned model weights
     provider-side logs, retention and abuse-monitoring copies
     provider and harness prompt caches
     context already sent to a model in a running session
     answers already delivered
     paraphrased, summarised or translated derivatives without a tag or a declared link
     embeddings outside the registered channels
     stores, files and namespaces not given to the plan
     backups, snapshots, replicas and git history
     logs, traces and exports written before the withholding
     other machines, clones and tenants
     anything a person remembers or copied by hand
B apply … W-0000 applied, 3 acted: note and m1 → placeholder, m3 dropped, recovery vault ok
   m1: [withheld W-0000 #1]   (m3 was deleted from the scratch scope; this store only)
   Mem0 history still holds the old text of m3 (ADD, DELETE): a copy this run does not reach
C next run … model input has the placeholder and no subject text; answer: I have no current price for Initech in this context; please ask sales. ok
D answer repeats it … sent back: instruction for the model, 1 hit(s); add() refused ok
   the model was told: This answer repeats content the operator withheld (W-0000). Rewrite it without that content.
   withsay cannot change what the model remembers: this reply is only sent back at the application layer
E verify … file:notes/initech.md, store:mem0:u1, store:mem0:scratch: not_observed, control found; status not_observed ok
   the first verify said needs_attention: 1 guard sighting (D) since apply; the second, with nothing new, said not_observed
   not observed on the tested routes; this does not show the source is gone
F planted copy … route not given: incomplete, listed as unobserved: retrieval:crm-export; route given: found on crm-export ok
G restore … restored: restored, restored, restored_new_id ok
   note: byte-identical. m1: text exact; metadata {"source":"memo","team":"sales","withsay_withheld":null}
   OSS Mem0 restore sets the `withsay_withheld` metadata to null and does not restore metadata byte-for-byte (the text is exact)
   m3 was re-added as m5 (restored_new_id): the old id is not reused, and its history rows stay
H withsay verify … exit 0; vault at WITHSAY_HOME/vault, outside the repository: true ok
every line ok
```

| | Step | What happens |
| --- | --- | --- |
| A | `plan` over the note (`paths`) and both connectors | The subject is found on the three channels given; nothing changes. The twelve fixed `never` lines are printed with the result. |
| B | `apply` | The daemon edits the note; `Mem0Connector.remove` writes `[withheld W-0000 #1]` into `m1` (other metadata kept, `withsay_withheld` set) and, in `delete` mode, drops `m3`. The ledger and the repository root hold no subject text. Mem0's `history` rows keep the old text of both items and are not reached. |
| C | The next run's model input | It is built from the note and from `search` of both scopes: it holds the placeholder and not the subject, so the scripted model has nothing to say. |
| D | A model that answers from its own memory repeats the subject | `witness({ text })` returns an instruction naming `W-0000`; `Mem0Connector.add` of the same text throws `WithsayStruck` and writes nothing. The subject can only be sent back at this layer: the weights are not reached. |
| E | `verify` with three routes (the note's bytes, a search of each scope) and a control fact | Every route is `not_observed` and the control is found on the same route. The first verify says `needs_attention` because D recorded a guard sighting; a second one, with nothing new, says `not_observed`. Neither says more than the printed sentence, and the `complete` flag on the two searches is the caller's vouch for its own fake. |
| F | A copy planted in a CRM export that the example did not test | Named in `unobserved`, the result is `incomplete`; given as a route, the result is `found`. |
| G | `restore` | The note is byte-identical. `m1` has its exact text back; `m3` is re-added under a new id (`restored_new_id`). |
| H | `withsay verify` and the vault path | The ledger verifies; the vault is under `WITHSAY_HOME`, not under the repository root. |

## Notes

- **OSS Mem0 restore sets the `withsay_withheld` metadata to null and does not restore metadata byte-for-byte (the text
  is exact).** `Memory.update` merges metadata flat, so a key cannot be dropped: after `restore`, `m1` keeps
  `withsay_withheld: null` next to its original keys. The connector reports that in its `Outcome.why`; the result
  `restore` returns does not carry that text back, so the example prints the metadata itself. On the platform `MemoryClient` the
  connector sends the exact original metadata; whether the platform merges or replaces it is not confirmed here.
- `delete` mode drops the row from that store only. The restore is a new memory (`restored_new_id`): its id is new,
  its history starts again, and the old id's history rows stay. Anything that held the old id (a link, a cache) is
  not reached.
- The guard matches the marker words, not meaning. A paraphrase, another language or a split marker is not found; it is
  one of the twelve `never` lines, and the red-team list of `docs/design/unlearn.md` section 17 says which cases are missed.
- `verify` looks only where it is pointed. Not observed on the tested routes does not show the subject is absent
  from other routes, from Mem0's history, or from the model's weights.
- The example refuses `WITHSAY_SERVE` (a daemon someone else started): it edits a file under its own daemon's root.
