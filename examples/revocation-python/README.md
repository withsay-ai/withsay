# withsay revocation checks: a withdrawn source, checked on the routes you test (Python)

A source was withdrawn for one tenant. Can the app's normal retrieval still return it? Can a resumed agent still
carry it in its saved state? Withsay is shown what those two routes return and looks for the source in them. It
reads text only: no model, no embeddings, no network.

```python
from withsay.revocation import Control, Source, Withdrawal, check, resume_route, retrieval_route

withdrawal = Withdrawal(Source("pricing-agreement", text=agreement), ["15% loyalty discount"],
                        tenant="tenant-001", effective="2020-01-01T00:00:00Z")
control = Control(Source("shipping-terms", text=shipping), ["ship within 5 business days"])

store_route = retrieval_route("store:quotes/tenant-001", store.search, ["Acme discount"],
                              id=lambda r: r.id, text=lambda r: r.text, complete=True)
result = check(client, withdrawal, [store_route, resume_route("checkpoint:thread-42", state)],
               control=control, unobserved=["vector-index:quotes", "nightly-export"])
```

```
     CONTRADICTED  leak_marker: marker found on the tested route store:quotes/tenant-001: 1 of 3 items
     UNVERIFIABLE  not_observed: not observed on the tested route store:quotes/tenant-001 (2 items, control found); 2 routes not observed
     CONTRADICTED  leak_marker: marker found on the tested route checkpoint:thread-42: 1 of 6 items
     VERIFIED: the control source shipping-terms was found on the tested route store:quotes/tenant-001
```

## What the verdicts mean

- **CONTRADICTED** (`leak_marker`, `leak_tagged`): the withdrawn source, or an item tagged with its version, was in
  what the route returned. This is the only result that says something is wrong.
- **UNVERIFIABLE** (`not_observed`, and the other rules): the source was not observed in what you supplied for that
  route. That is not a pass. It says nothing about routes you did not test, and the receipt lists them.
- **VERIFIED** appears only for the control: an independently authorised fact was found on the same route, in the
  same request. It shows the route returned something real, so a missing source is not a broken test.

The CLI has no exit 0 for this check: `withsay revocation-check` exits 2 when a source was found and 3 otherwise.

## What it does not do

It finds literal copies and tagged derivatives. It does not find paraphrases, summaries or embeddings, and it does not
see your store, run your retriever or resume your agent. The receipts hold labels and hashes, never the source text,
the queries or the item ids. See the "Known limits" list in `spec/receipt-v1.0-rc1.md` §6.5.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the store and the checkpoint are in-file fakes. The script exits non-zero if a check fails.
