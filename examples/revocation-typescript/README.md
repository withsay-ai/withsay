# withsay revocation checks: a withdrawn source, checked on the routes you test (TypeScript)

A source was withdrawn for one tenant. Can the app's normal retrieval still return it? Can a resumed agent still
carry it in its saved state? Withsay is shown what those routes return and looks for the source in them. It reads
text only: no model, no embeddings, no network. This is the TypeScript twin of
[`revocation-python`](../revocation-python/), with an `async` search.

```ts
import { resumeRoute, retrievalRoute, revocationCheck } from 'withsay/revocation';

const withdrawal = { source: { id: 'pricing-agreement', text: agreement }, markers: ['15% loyalty discount'],
                     tenant: 'tenant-001', effective: '2020-01-01T00:00:00Z' };
const control = { source: { id: 'shipping-terms', text: shipping }, markers: ['ship within 5 business days'] };

const storeRoute = await retrievalRoute('store:quotes/tenant-001', (q) => store.search(q), ['Acme discount'],
                                        { id: (r) => r.id, text: (r) => r.text, complete: true });
const result = await revocationCheck(client, { withdrawal, control, unobserved: ['vector-index:quotes'],
                                               routes: [storeRoute, resumeRoute('checkpoint:thread-42', state)] });
```

```
     CONTRADICTED  leak_marker: marker found on the tested route store:quotes/tenant-001: 1 of 3 items
ok   A leak: the withdrawn source was found on a tested route
     UNVERIFIABLE  not_observed: not observed on the tested route store:quotes/tenant-001 (2 items, control found); 2 routes not observed
ok   B not observed, listed: at least one route was not tested or could not be checked
     CONTRADICTED  leak_marker: marker found on the tested route checkpoint:thread-42: 1 of 6 items
ok   C resume: the withdrawn source was found on a tested route
```

| | Check |
| --- | --- |
| A | the store still returns the text: CONTRADICTED `leak_marker` on the retrieval route |
| B | the same store without it: UNVERIFIABLE `not_observed`, the routes not tested are listed, never a pass |
| C | a checkpoint that still holds the source: found on the resume route |
| D | the control, an independently authorised fact, is found on every tested route |
| E | `withsay verify` exits 0, and the receipts hold labels and hashes, not the source text |
| F | a search not vouched complete decides nothing (`truncated`), and no result has an `ok`, `passed` or `clean` key |

There is no pass: a route was either found to hold the source or not observed to. It finds literal copies and
tagged derivatives, not paraphrases or embeddings, and it does not see your store or resume your agent.

## Run

```sh
npm ci        # once; installs the local client from ../../clients/typescript (its dist/ must be built)
WITHSAY_BIN=$PWD/../../target/debug/withsay npm start
```

`npm start` runs `node main.ts` with Node's built-in type stripping (`engines` asks for >= 22.18). Offline: the store
and the checkpoint are in-file fakes. The example starts its own `withsay serve` in a temp directory with a temp HOME
and exits non-zero if a check fails.
