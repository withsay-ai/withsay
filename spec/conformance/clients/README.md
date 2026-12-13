# Shared client fixtures

Fixtures that the Python and the TypeScript client must decode and decide the same way. They were written before
either client changed, from `docs/design/review-response.md` section 3 (wire and API additions) and the work packages
WP4 to WP10 of that plan. Where a client and a fixture disagree, report it; do not edit the fixture to fit.

Every row is synthetic. Every new member is optional: a reply without it is a valid reply from an older daemon.

| File | What it holds | Read by |
| --- | --- | --- |
| `scan.json` | Raw `unlearn_scan` replies, how `scan_detailed` decodes them, and whether a write goes ahead | WP4, WP5 (decode); WP6 to WP8 (`write`) |
| `witness.json` | `witness` results with and without the guard and evidence members | WP4, WP5, WP9, WP10 |
| `strike.json` | The text and metadata a strike writes, `intact` after edits, withdrawals in every order, older items | WP6, WP7, WP8 |
| `restore.json` | Restore of a withheld memory when a person edited it during the hold | WP6, WP7, WP8 |
| `recheck.json` | Store rows and the route items `reprobe` sends | WP6, WP7, WP8 |
| `delivery.json` | `delivery_report` results and errors, and how a client decodes them | the delivery-report package |
| `profile.json` | `health` replies and an `on_incomplete` argument, and the default each client derives from `health.profile` | the defaults-profile package |
| `protected.json` | Inputs of `decide` (policy `verified-action/1`) and the status, reasons and item states it must give | the protected-delivery packages, Python and TypeScript |
| `lint.py` | Standard library only. Checks shape, the word list, and recomputes every derived value | CI, WP0 |

Run `python3 spec/conformance/clients/lint.py`; it exits 0 when the fixtures agree with this file.

Names are the wire's snake_case in the fixtures. The TypeScript client maps them to camelCase
(`guard_error` to `guardError`, `reason_code` to `reasonCode`) and nothing else. An `expect` that does not list a
member means that member decodes as absent: `None`, `undefined`, or an empty tuple or array.

## `scan.json`

An array of `{id, reply, expect, write}`.

- `reply` is the daemon's `unlearn_scan` result object, or `{"error": {"code", "message"}}` for a failed reply.
  `hits` items are `{text, id, marker, range}`. The daemon sends `truncated` only as `true` and `warnings` only when
  it holds at least one line; `reply` (the guard's answer) comes with a hit.
- `expect` is what `scan_detailed` returns: `hits`, `truncated`, `warnings`, and `complete`, which is
  `not truncated and not warnings`. `ScanResult.reply` holds the result object as received and is not compared
  separately. For an error row `expect` is `{"error": code}`: `scan_detailed` raises a `WithsayError` with that code.
  An older daemon answers `unknown_op`; it is not read as "no hits".
- `write` is whether a guarded write goes ahead when the connector checks the text first, under the option `on_incomplete`: `proceed` is
  `on_incomplete="proceed"` (the default), `stop` is `on_incomplete="stop"`. `strict` is off in both columns; it keeps
  its meaning, which is to re-raise daemon errors. `allowed` means the store's write is called. `stopped` means it
  is not: a hit raises `WithsayStruck`, an incomplete check under `stop` raises `WithsayIncomplete`.
  Under `proceed` every row without a hit is `allowed`, as today. Under `stop` only a complete scan without a hit
  is `allowed`: a truncated scan, any warning, a daemon error and `unknown_op` all stop the write. A hit stops the
  write under both.

`scan` itself is unchanged and returns hits only.

## `witness.json`

An array of `{id, why, result, roundtrip, expect}`.

- `result` is a `witness` result as the daemon sends it. A verdict carries the thirteen existing keys (null where
  null) and, optionally, `evidence`, `identity`, `reason_code`.
- `roundtrip` is always `true`: decoding with `from_dict` / the TypeScript decoder and encoding again with `to_dict`
  must give `result` back, key for key. An absent member stays absent; it is never written as null, empty or false.
- `expect` lists `guard_error`, `guard_truncated`, `guard_warnings`, `uncovered_text` when present; `unresolved`;
  and `verdicts`, one object per verdict holding the new members it carries.
- `unresolved` is the tuple of short reasons the guard did not run in full, empty when it did. In order:
  `guard error: <guard_error>` when `guard_error` is present; `guard scan was cut` when `guard_truncated` is
  `true`; then `guard warning: <line>` for each of `guard_warnings`. `uncovered_text` is advisory and unsigned
  and never adds a reason. Adapters under `on_incomplete="stop"` hold an answer whose `unresolved` is not empty.

New members decoded here, with their wire form:

| Member | Where | Form |
| --- | --- | --- |
| `guard_error` | `witness` result | a string; the guard could not run |
| `guard_truncated` | `witness` result | `true` when the guard scan stopped at a bound |
| `guard_warnings` | `witness` result | a list of lines; the guard cannot match something |
| `uncovered_text` | `witness` result | `[{type, excerpt, why}]` with `why` `"not_in_report"`; present only when not empty |
| `evidence` | verdict | `"E0"` to `"E4"`: asserted, invoked, accepted, confirmed by the system of record, reconciled against a second record |
| `identity` | verdict | `"exact"` or `"bounded"`, present only on a match |
| `reason_code` | verdict | `target_mismatch`, `effect_mismatch`, `pending_in_body`, `duplicate_items`, `evidence_below_minimum`; absent otherwise |

Decoded from other replies, not fixtured here (the stub servers of WP4 and WP5 script them; the shapes are in
`docs/design/review-response.md` section 3):

| Member | Where | Form |
| --- | --- | --- |
| `errata` | `reasserts` result | every active erratum the text re-asserts, ordered by `erratum_id`; `erratum` equals the first. Without `errata` the client falls back to the single `erratum` |
| `ids` and `named` | `errata` request and result | the request names at most 64 ids; `named` holds those errata whether active or withdrawn. Without `named` the daemon cannot name a withdrawn correction |
| `capabilities` | `health` result | a list of strings: `evidence_levels`, `tool_contracts`, `min_evidence`, `reasserts_all`, `errata_named`, `uncovered_text`, `delivery_report` |
| `min_evidence` | `witness` request context | `"E1"` to `"E4"` |
| `binds_digest` | `unlearn_plan` result | `true` when the daemon binds an apply to a digest; a client sends a bound apply only to a daemon that said so |
| `expected_plan_sha256`, `operation_id` | `unlearn_apply` request | 64 hex; 1 to 64 of `[A-Za-z0-9._-]` |
| `plan_sha256`, `mode`, `replayed` | `unlearn_apply` result | the digest applied; `"bound"` or `"local"`; `true` when the same `operation_id` had already completed |
| `truncated`, `warnings` | `unlearn_scan` result | see `scan.json` |
| `approval` | `unlearn_apply` request | optional `{approver, policy_version, expires_at}`: the caller's declaration. The daemon does not authenticate it and refuses an `expires_at` in the past with `invalid_state` |
| `profile` | `health` result | `"standard"` or `"strict"`; absent from a daemon that predates it. A client reads it once per connection |
| `approval_declared` | `unlearn_apply` result, `unlearn_show` | the `approval` as recorded, with `recorded_as` `declared by the caller; not authenticated`; absent when none was sent |

## `strike.json`

An object with four arrays. Errata are given in full; only `erratum_id`, `reason` and `receipt` matter here.

Rendered form. Every line of the original (split as `splitlines` does) becomes `STRUCK <first id>: <line>`, where the
first id is the lowest `erratum_id`. Then one line per correction, in id order:
`ERRATUM <id>: <reason on one line>; receipt sha256:<first 12 hex of the receipt>` followed by the single character
U+2026. Lines are joined with `\n`; there is no trailing newline. With one correction this is the form of
`spec/conformance/strike/marker.json`.

Metadata written, on top of the item's own keys, which are kept: `withsay_struck` `true`; `withsay_erratum` and
`withsay_receipt` of the first correction (an older client reads these); `withsay_original`; `withsay_digest`
(`sha256:` and the lower-case hex SHA-256 of the UTF-8 bytes of the entire rendered text); `withsay_corrections`
(`[{erratum_id, receipt}]` in id order, `receipt` as given, with its `sha256:` prefix).

- `render`: `{id, original, metadata, errata, expect: {text, metadata}}`. `errata` may be given in any order.
- `edits`: `{id, base, text, expect: {intact}}`. `text` is the item's text after a person edited it; the metadata is
  `base`'s `expect.metadata`. `intact` is true when `withsay_struck` is `true` and the SHA-256 of `text` equals
  `withsay_digest`. An edited reason, an appended line, an edited marker line and a dropped correction line all fail.
- `withdraw`: `{id, base, order, steps}`. Corrections of `base` are withdrawn one at a time in `order`. Each step is
  `{withdraw, expect: {state, text, metadata}}`. `state` is `re-rendered` when corrections remain: the item is
  rendered again from `withsay_original` with the remaining ones (so the `STRUCK` lines carry the lowest remaining id),
  and `withsay_erratum`, `withsay_receipt`, `withsay_digest`, `withsay_corrections` follow. It is `restored` when none
  remain: the text is the original, `withsay_struck` is `false`, `withsay_original` is `""`, and the other `withsay_`
  keys stay as the trail. All six orders of three corrections are present.
- `legacy`: `{id, why, item, named, expect}`. An item written before `withsay_digest` existed. `named` is what the
  daemon returns for the item's correction (`errata_named`), or `null` when it cannot. With `named`, the client renders
  the item again from `withsay_original` and that correction and compares: equal, `outcome` is `undone` and the
  original is written; different, `outcome` is `changed` and nothing is written. With `named` null the earlier check
  applies and the report line is the `note`. That earlier check does not see an edited reason, so the third row records
  a limit of an older daemon; it is not a behaviour to extend.

## `restore.json`

An array of `{id, why, action, original, written_at_hold, now, expect}`.

`action.placeholder` is `[withheld W-0042 #1]` and the tag in metadata is `W-0042#1`. `written_at_hold` is what the
connector wrote at the hold: the placeholder, and the original metadata plus `withsay_withheld`. `now` is the item when
restore runs.

`expect.state` is `restored` or `not_restored`. Restore writes only when the text still equals the placeholder and
`withsay_withheld` is the tag of that placeholder. It then writes `original.text` and the item's current metadata
without `withsay_withheld`. `kept_keys` are the keys of that metadata whose value differs from `original.metadata`, or
that it did not hold: edits made during the hold, kept, sorted. The outcome's `why` contains `why_contains` when it is
given. `not_restored` writes nothing (`written` false). A store that cannot drop a metadata key may add its own note
beside the one in `why_contains`.

## `recheck.json`

An array of `{id, why, queries, rows, expect}`. A row is `{id, text, metadata}`; `metadata` is the dict the connector
reads the tag from (Mem0 metadata; the value dict for LangGraph). The route item for a row is
`{id, text}` plus `source_version` when the row's `metadata.source_version` is a string. A row without the key
carries no tag. A row whose `source_version` is present and not a string makes `reprobe` raise `TypeError`
(`expect.raises`), as `retrieval_route` does for a version extractor that returns one. Items keep the order of
`rows`.

## `delivery.json`

An array of `{id, reply, expect}`. `reply` is the daemon's `delivery_report` result, or `{"error": {"code", "message"}}`.

A result holds `receipt` (`sha256:` and 64 lower-case hex), `index`, `reply` (the guard's reply to the sighting, one of
`block`, `report`, `refused`, `replaced`, `delivered_after_block`), `outcome` (`acted_on`, `not_acted_on`, `not_known`),
`replayed` and `recorded_as`. `recorded_as` is `declared by the host; not observed by Withsay.ai`: the statement is the
host's word, and a client shows it under that label. `replayed` is `true` when the same sighting and outcome had been
reported before and nothing was signed again. `expect` is the same members as a client decodes them
(`DeliveryReport.recorded_as` in Python, `recordedAs` in TypeScript). For an error row `expect` is `{"error": code}`:
`not_found` for a hash that is no receipt of the ledger, `invalid_state` for a receipt that is not a sighting of that
withholding, `bad_request` for a malformed field, and `unknown_op` from a daemon that predates the op, which is not read
as a report.

## `profile.json`

An array of `{id, why, health, argument, expect}`. `health` is the daemon's `health` result, or
`{"error": {"code", "message"}}`. `argument` is what the caller gave as `on_incomplete`: `"proceed"`, `"stop"`, or
`null` when it gave nothing.

The daemon's `profile` setting is `standard` (what it did before the setting existed) or `strict`, which turns on
`require_plan_digest` in the daemon and, through `health.profile`, changes the default of `on_incomplete` in the
clients. A client reads `health.profile` once per connection, and only when the caller gave no `on_incomplete`.

The rule, which `lint.py` recomputes for every row: an explicit `argument` is the effective `on_incomplete`. Without
one, the effective value is `stop` when `health.profile` is exactly `"strict"`, and `proceed` otherwise: a `health`
result without the member, a value the client does not know, an error reply and an unreachable daemon are all read as
`standard`. `expect.on_incomplete` is that value. `expect.write` is whether a guarded write goes ahead when the
connector checks the text first and the daemon cut the scan (`{"hits": [], "truncated": true}`): `stopped` under `stop`
(`WithsayIncomplete`), `allowed` under `proceed`. `strict` the client option keeps its meaning and is off in every row.

No default is changed by these rows. The `standard` rows pin what the clients did before.

## `protected.json`

An array of `{name, intents, contracts, trace, result, exhausted, refused, expect}`; the rules are section 20.2 of
`docs/design/frameworks.md`, which `lint.py` recomputes for every row. `intents` are `{operation_id, tool, target}`
(no `scope`). `contracts` and `trace` are what `witness` is sent. `result` is the daemon's `witness` result with
`context.min_evidence` `E3`, or `null` when there is none; ids, receipts and `trace_sha256` are placeholders, and a few
rows edit the result (a cut guard scan, withheld content, a missing verdict). `refused` lists `[tool, value]` pairs the
adapter refused before dispatch. `expect` is `{status, reasons, items}`: `reasons` sorted and unique, `items` one
`{target, state}` per intent, in the order of `intents`. Run each row through `decide` with `render` equal to
`"done: " + ",".join(item.intent.target for item in items)`: `text` is that for `deliver` and the default `fallback`
for every other status. A row whose `expect` is `{error}` is refused before anything is decided: `decide` raises, and
its message holds that text.

### Rows of section 21

Sections 21.2 and 21.3 of the same document add four optional row keys, each a `decide` argument of the same name:
`evidence` (`receipt_required`), `receipts` (the `receipts` member of a `receipt_get` reply, keyed by receipt hash),
`started_at` and `session`. A row without them is run as before. `decision.policy` is not part of `expect`.

Under `receipt_required` the reasons below are about the run. Item states do not move, so `partial` is not added for
them, the status is `hold`, and every reason that applies is listed.

| Reason | When |
| --- | --- |
| `recording_failed` | `result.recorded` is false |
| `missing_receipt` | a matched verdict (the verdict of a claim that names an intent) has no receipt, or `receipts` has no entry for it |
| `receipt_mismatch` | `decide` got no `session`, or an entry's `session` or `operation` is another one |
| `stale_evidence` | an entry's `trace_sha256` is not `result.trace_sha256`, or its `recorded_at` is before `started_at` |

`operation` is the first 32 hex of sha256 over the intent digests, sorted and joined with no separator. `claim_sha256`
in an entry is information: `decide` does not compare it, because a verdict names its receipt by hash. Times are RFC 3339 in UTC with whole seconds.

A trace call with `ambiguous: true` is a write whose reply was lost: the item is `unknown` with `outcome_unknown`, and
`call_rejected` is not added. A verdict with rule `reconciled_by_status` at `E4` settles a call that is pending or
ambiguous. A contract's `status` key is read by the daemon, not by `decide`.

A trace that holds the byte-equal call and a call of the same tool whose id differs only in case, or equals it in ASCII
letters and digits, adds `target_ambiguous`: the item is not `succeeded`. A look-alike alone stays `no_matching_call`.
