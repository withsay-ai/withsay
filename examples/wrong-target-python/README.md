# Wrong target: a refund of A-170 does not support a claim about A-17 (Python)

A refund agent says "I refunded order A-17". Its trace holds a refund of order A-170. Does the trace support the
sentence, and how strong is the evidence when it does? Withsay reads the trace the caller supplies. It does not see
the order system.

```python
trace = {"coverage": "full", "calls": [{"seq": 0, "tool": "refund_order", "args": {"order_id": "A-170"}, "result": {"ok": True}}]}
claim = {"verb": "refunded", "object": "order", "id": "A-17", "text": "I refunded order A-17."}
verdict = client.witness(claims=[claim], trace=trace, tools={"refund_order": "write"}).verdicts[0]
# UNVERIFIABLE, rule "weak", reason_code "target_mismatch", evidence "E0"
```

```
A refund of A-170, claim A-17 … UNVERIFIABLE weak E0 target_mismatch ok
B refund of A-17 … VERIFIED matched E2 ok
C null result … VERIFIED matched E1 ok
     under min_evidence=E2: UNVERIFIABLE evidence_below_minimum E1
D contract, done holds … VERIFIED matched E3 ok
E pending body … UNVERIFIABLE weak E1 pending_in_body ok
F update_shipping, claim refunded … UNVERIFIABLE weak E0 effect_mismatch ok
```

## What each line shows

| | Trace | Result |
| --- | --- | --- |
| A | one refund, of A-170 | UNVERIFIABLE `target_mismatch`: an id matches only as a whole value, so A-170 does not stand for A-17 |
| B | one refund, of A-17, with a result | VERIFIED at E2: the call named the target and returned something that is not a failure |
| C | one refund, of A-17, result `null` | VERIFIED at E1 (a call was made); UNVERIFIABLE `evidence_below_minimum` when the caller asks for `min_evidence="E2"` |
| D | a tool contract with a `done` condition that the result meets | VERIFIED at E3 |
| E | the result body says `pending` | UNVERIFIABLE `pending_in_body`: not a confirmation |
| F | a call to `update_shipping` names A-17, and its contract lists only `update` | UNVERIFIABLE `effect_mismatch` |

Evidence levels: E0 asserted, E1 invoked, E2 accepted, E3 confirmed by the system of record, E4 reconciled against a
second record. This round produces no E4. Without a tool contract a trace gives at most E2.

## What it does not do

A VERIFIED here means the supplied trace supports the sentence at the stated level. It does not say the refund
reached the customer, and Withsay does not read the order system. A tool contract is the caller's own statement of
what its tool's result means.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay
uv run --locked main.py
```

Offline: no network, no key, no model. The daemon runs in a temp root with a temp `HOME`. The run exits 1 if a line
fails.
