# An approved plan: the apply is bound to its digest (Python)

A reviewer reads a plan and approves its `plan_sha256`. Before anyone applies it, the same draft is extended with a
second store. A bound apply carries the approved digest and an `operation_id`, and the daemon acts only if the draft
still has that digest, before any store call.

```python
reviewed = plan(client, subject, [sales])
approved = reviewed.plan_sha256                      # what the reviewer signs off on
# ... the draft is extended with a second store ...
apply(client, reviewed, [sales, support])            # WithsayError invalid_state: the plan changed since it was approved
new = plan(client, subject, [sales, support])
apply(client, new, [sales, support], operation_id="approve-globex-1")   # mode "bound"
apply(client, new, [sales, support], operation_id="approve-globex-1")   # replayed True, no store call
apply(client, draft_id, [quotes])                    # mode "local": no digest was checked
```

```
   refused: invalid_state: the plan changed since it was approved: expected c7e2cac73e9f…, the draft is now 31a85254a790…
A bound apply after the draft grew … refused before any store call; neither store changed ok
B new digest, reviewed and applied … mode bound, plan_sha256 4d7b8f21e632… applied on 2 stores; the old digest c7e2cac73e9f… is not the one applied ok
C retry with the same operation_id … replayed true; store writes before 2, after 2 ok
D apply with only a draft id … mode local: no digest was checked; it acted on 1 store ok
```

## What each line shows

- **A.** A plan reply carries `plan_sha256` and `binds_digest: true`. The client sends a bound apply only to a daemon
  whose plan reply said so, because an older daemon ignores the field and applies. Here the digest the reviewer saw is
  not the digest of the draft any more, and the daemon refuses.
- **B.** The plan as it stands has its own digest. That one is reviewed, and the result says `bound` and names the
  digest that was applied.
- **C.** The caller did not see the reply and sends the same request again with the same `operation_id`. The daemon
  says `replayed`, and no connector is called.
- **D.** An apply with only a draft id has no digest to compare. The result says `local`: the daemon acted on whatever
  the draft held when it was applied. `policy.unlearn.require_plan_digest = true` in the daemon's config refuses such an
  apply.

## What it does not do

The daemon binds a digest. It does not know who approved it, and no approver, policy version or expiry is signed: it
runs as the same user as the caller and cannot establish who approved anything. The client has no helper for extending
a draft, so the example sends that `unlearn_plan` request as it is on the wire. The store is an in-memory fake of
`mem0.Memory`; nothing here ran against a real Mem0 store.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay
uv run --locked main.py
```

Offline: no network, no key, no model. The daemon runs in a temp root with a temp `HOME`. The run exits 1 if a line
fails.
