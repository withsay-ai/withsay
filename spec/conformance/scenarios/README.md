# Conformance scenarios

One file per scenario, `NN-name.json`, replayed by the adapter suites (Python, TypeScript) and, at the daemon level,
by `crates/withsay-cli/tests/serve.rs` (`conformance_scenarios_through_the_daemon`). Scenarios 01 to 20 are fixed;
they are replayed by every runner and are never edited.

## Shape

| Key | Meaning |
|---|---|
| `id` | The file name without `.json`. |
| `requires` | Capabilities a runner must have to replay the scenario. A runner skips a scenario whose `requires` is not a subset of what it declares. |
| `daemon` | `"up"` or `"down"`. A daemon-level runner skips `"down"`. |
| `tools` | The request's `tools`: see below. |
| `options`, `setup` | As in 01 to 20. |
| `turns` | Scripted turns: `{"calls": [...]}` (a tool call with `args` and `returns` or `raises`) or `{"final": "text"}`. Each `final` is one `witness` request over the calls so far. |
| `expect` | `witness` (one entry per `final`), `final`, `raised`, `errata_active`, `model_sees`, `tool_results`. |

## Scenarios 21 and later

They require `evidence_levels`. No adapter declares it, so the adapter runners skip them and only the daemon-level
runner replays them. They exercise the daemon's `witness` request and result as described in
`docs/design/review-response.md` section 3 (W1, W2).

**`tools`** is an effect word as before (`"read"`, `"write"`, `"unknown"`) or a tool contract:

```json
{"effect": "write", "operations": ["refund"], "id_arg": "order_id",
 "done": {"path": "status", "equals": ["succeeded"]},
 "pending": {"path": "status", "equals": ["pending", "processing"]}}
```

Only `effect` is required. `operations` are verb stems as the daemon reduces a claim's verb (`refunded` to `refund`);
the claim must name one of them. `id_arg` is the one argument read for the claim's id. `path` is a dot path into the
parsed result.

**A `final` may carry `context`**, merged into the request's `context`. Used for `min_evidence` (`"E1"` to `"E4"`).

**Optional expectations** beside `verdicts` in an `expect.witness` entry. Each is a list with one value per verdict;
`null` means the member is absent from the verdict:

| Key | Compared with |
|---|---|
| `evidence` | the verdict's `evidence` |
| `identity` | the verdict's `identity` |
| `reason_code` | the verdict's `reason_code` |
| `reason` | the verdict's `reason`, exactly |
| `uncovered_text` | the result's `uncovered_text`, as `{type, why}` pairs (the excerpt is only checked to be non-empty). A runner that finds `uncovered_text` in the result when this key is absent fails the scenario. |

## What the new members say

**Identity.** A call names the claim's id when one string or number leaf of its arguments or result, taken alone,
equals the id (`exact`), or contains it with a non-alphanumeric character or the leaf's edge on both sides, or equals
it in alphanumerics only, so `A17` stands for `A-17` (`bounded`). Comparison ignores case and keeps delimiters. With
a contract's `id_arg`, only that argument is read and it must equal the id. `A-17` is not found in `A-170`, `17` is
not found in `1700` or `017`, and `A` and `17` in two fields are not `A-17`.

**Reason codes.** All of them sit on a `weak` verdict (UNVERIFIABLE) except `duplicate_items`, which sits on
`count_short`:

| Code | Meaning |
|---|---|
| `target_mismatch` | No call names the id as above, but a call would have under the older concatenated test, or a contract's `id_arg` holds another value. |
| `effect_mismatch` | A call names the target, but its tool's contract lists `operations` and the claim's verb is not one of them. |
| `pending_in_body` | The matching call's result has a top-level `status` or `state` of `pending`, `processing`, `queued` or `in_progress`, or meets the contract's `pending` condition. |
| `duplicate_items` | The claim says distinct, unique or different items; repeats were counted once and the raw total would have met the count. |
| `evidence_below_minimum` | The verdict would have been VERIFIED, below the request's `min_evidence`. |

**Evidence.** E0 asserted, E1 invoked, E2 accepted, E3 confirmed by the system of record, E4 reconciled against a
second record. The level states the strength of what supports the claim; it is E0 when nothing does.

- Tier 0: E1 for a matching call whose result is null, empty or hollow all the way down (`{"items": []}`, `[null]`), E2 for a matching call with a result that is not
  failure-shaped, E3 when the tool's contract has a `done` condition that holds on the result. Without a contract
  a trace gives at most E2. A read that meets a count is E2, or E1 when every counted item is hollow. A matching call whose body says pending is E1.
- Tier 1: a VERIFIED from a probe that reads a remote system of record (`git.ls_remote`, `github.pull`,
  `github.checks`) is E3. A VERIFIED from a local probe (`git.head`, `git.status`, `files.hash`, `tests.rerun`,
  custom) is E2. Any other tier-1 verdict is E0.
  A tier-1 VERIFIED held below `min_evidence` is signed UNVERIFIABLE, with no tier-0 `rule` (`rule` is null).
- Tier-1 checks that follow from the audit: a pull request closed without a merge does not confirm "opened a PR"
  (UNVERIFIABLE, never CONTRADICTED), and a merged one does; skipped tests do not stand for "all tests". A push
  claim that names `origin/main` is still confirmed by another remote that holds the commit (a rule the probe tests
  pin); its reason names that remote.
- Nothing produces E4 yet.
- Source grounding (`fact.value`) verdicts carry no `evidence` member and `min_evidence` does not apply to them:
  they compare a statement with supplied text, not an action with a system.

`min_evidence` turns a VERIFIED below the level into UNVERIFIABLE before the verdict is signed, so it never
withdraws an erratum.

**Text outside the report.** With structured claims and tier 1 off, the text is still read for claims. A text claim
with no structured claim of a compatible type (same action named by the verb: push, commit, merge, publish, deploy,
a write verb for a file, and so on) is listed in `uncovered_text` as `{"type", "excerpt", "why": "not_in_report"}`.
It is not witnessed and adds no verdict. The member is advisory and unsigned, and absent when the list is empty.
With tier 1 on, text claims are witnessed as before and nothing is listed.

## Capabilities

`health` lists `capabilities`: `evidence_levels`, `tool_contracts`, `min_evidence`, `reasserts_all`,
`errata_named`, `uncovered_text`. A runner that declares `evidence_levels` must pass scenarios 21 and later.

## Scenarios 34 and later

They require `evidence_levels` and `status_contract` (`docs/design/frameworks.md` section 21.3): a tool call may carry
`pending: true` or `ambiguous: true` (its reply was lost), as the adapter would mark it in the trace, and a contract
may carry `status`. Only the daemon-level runner replays them.

