# Proposal: the host delivery report (W7)

Status: built in this branch, as written below, for the owner to accept or change. Two choices stay the owner's: (a) whether the gap `reply_not_honoured_not_recorded` is kept beside every report instead of dropped for `acted_on` and `not_acted_on` (built: dropped), and (b) whether `reporter` stays a declaration the daemon cannot check (built: a declaration, as W5 declines an approver). Withsay.ai never changes model weights; this concerns one question on the lineage page.

**The question.** When the guard finds withheld text in an answer it signs a sighting and returns a reply (`block`, `report`, `refused`, `replaced`). The ledger does not say what the host did with it, and the page says so with the gap `reply_not_honoured_not_recorded`. Only the host knows. A report lets the host say it, as a signed statement that stays the host's word.

**Today** (`crates/withsay-cli/src/unlearn.rs`, `DELIVERED_KEY`; receipt spec 6.6). A sighting is a `subject.withheld` receipt, rule `found_in_output`, verdict `CONTRADICTED`, signed once per withholding, session, turn and channel. When a Stop hook sends the text again after a block, one more sighting is signed with `reply` `delivered_after_block`, deduplicated under the turn plus `#delivered_after_block` (spec 6.6 lists four `reply` values and omits this fifth). That marker is Withsay.ai observing the text a second time. It is not a host report and says nothing of what the host did with the first reply.

## Request and result

Op `delivery_report` (daemon and MCP, additive; `health.capabilities` gains `delivery_report`).

```json
{"op": "delivery_report", "withholding": "W-0001", "sighting": "sha256:<64 hex>",
 "outcome": "acted_on" | "not_acted_on" | "not_known",
 "reporter": {"harness": "claude-code", "agent": null}, "note": "<= 200 chars, optional"}
```

`sighting` is the receipt hash of the sighting. The daemon requires that receipt to be a `found_in_output` of that withholding. Result: `{"receipt": "sha256:...", "index": 41, "reply": "block", "outcome": "acted_on", "replayed": false, "recorded_as": "declared by the host; not observed by Withsay.ai"}`. Errors: `bad_request` (outcome or note), `not_found` (no such receipt), `invalid_state` (not a sighting of that withholding). The same sighting and outcome again returns `replayed: true` and signs nothing; a different outcome is signed again and the page draws the newest. The daemon runs as the caller's user and cannot tell who the host is, so `reporter` is a declaration, as W5 declines an approver.

## The signed statement

It reuses `claim.type` `subject.withheld`, `probe.kind` `subject.withholding`, `kind` `verdict`, verdict `UNVERIFIABLE`, and the sighting's channel and session. New content only:

- `claim.text_sha256`: sha256 of `subject.withheld\n<W-id>\n<kind>\n<name>\n<session>\n<turn>\ndelivery_report\n<sighting hash>`, so it cannot collide with the sighting's key.
- `probe.inputs.delivery`: `{"sighting": "sha256:...", "outcome": "...", "reporter": {...}, "note": null}`.
- `probe.observed`: `rule` `delivery_reported`, `reply` copied from the sighting, `declared_note` "declared by the host; Withsay.ai did not observe it", and the fixed `never` list.
- `reason`, fixed template: `the host reported it acted on | did not act on | does not know about the reply <reply> to the sighting at #<n>; not observed by Withsay.ai`.

**Closed lists that grow:** `withsay_unlearn::Rule` (`DeliveryReported`, verdict `UNVERIFIABLE`, reason template); receipt spec 6.6 (one rule row, one reason); `RULES` in `spec/conformance/unlearn/lint.py`; lineage `Basis` (`inputs.delivery.sighting`), hence `graph.schema.json` and `BASIS_FOR["acted"]` in `lint.py` and `lint_cases.py`. **Do not grow:** `ClaimType` (the receipt schema already lists `subject.withheld`; its `observed` and `inputs` are open objects, so no receipt schema changes), `Verdict`, `Standing`, `NodeKind` (`act`), `EdgeKind` (`acted`), `Harness`, the predicate type.

## An older reader

Chain, signature and checkpoint checks are unaffected. The ledger index ignores an unknown rule (`index.rs`, `_ => {}`). An older lineage binary files the receipt under the withholding as an `act` node `delivery_reported at #n`; the suffix `_reported` already gives it standing `declared` and the tag "reported by the caller". It has no link to the sighting. Its status is unchanged, because `wh_status` reads only the known rules (`other` receipts do not count as an apply, a sighting or a release). Tested in the building package (`crates/withsay-cli/tests/unlearn_delivery.rs`, run with `WITHSAY_OLD_BIN` set to a build of the base commit): the older binary's `verify` exits 0 on a ledger that holds a report, its `unlearn show` counts one sighting, and its lineage page keeps the status and the statement, files the report as an `act` node labelled `delivery_reported at #n`, standing `declared`, tagged "reported by the caller", with no edge from the sighting, and still draws the gap. The text above held; nothing in it needed correcting. One difference from the proposal is on the new reader: when a report names an earlier report's sighting again, the page cites every report of that sighting as evidence, not only the newest, so that a bundle keeps the reports the node names under "earlier reports".

## How the page draws it

A report is an `act` node in stage `output`, standing `declared`, tagged "reported by the caller", labelled in the host's voice ("host reported: acted on, at #n"). An `acted` edge runs from the sighting to it, basis `inputs.delivery.sighting`, class `declared`. Its fields carry outcome, reporter, note, receipt and the line **declared by the host; not observed by Withsay.ai**. The page never says in its own voice that a reply was acted on, and the report does not change the withholding status: a sighting stays a sighting.

With no report the page is unchanged, gap text included: "Whether the harness honoured the reply is not recorded in the ledger." With `acted_on` or `not_acted_on` that gap is not drawn for that sighting, because the ledger then holds the host's statement. The owner may prefer to keep the gap beside every report. With `not_known` the gap stays. A report naming a hash absent from the ledger draws nothing. Redacted pages drop reporter, note and receipt text.

## Corpus rows (built)

1. `spec/lineage/withheld/delivery-report.json`: a report for each outcome (node, edge, gap or no gap); two reports for one sighting; a report naming a missing hash; no report (existing rows unchanged); a report beside `delivered_after_block`; a rule this reader does not know, drawn as an act from the withholding (the older binary itself is run by the test named above, as the corpus runner has only the current reader).
2. `spec/conformance/unlearn/wire.json`: request, result, `replayed`, each error.
3. `wording.json`: "acted on" appears only inside a declared host label.
