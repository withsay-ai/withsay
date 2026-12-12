# withsay: one withdrawn source, four agents, two rounds

A discount schedule says 18%. Four agents quote it and keep it in four places: a Mem0 store, a table with a vector
column, a memory file and a LangGraph store. Finance corrects it to 10%. This example registers nothing (the source is
named by the hash of its text), follows where it went, withdraws it with a plan that is approved by its hash, and checks
what the withholding did. The first check is UNVERIFIABLE because one store was never given. The agent that keeps its
memory there repeats the old figure word for word; the guard signs a CONTRADICTED sighting; a second round covers that
store; and the last check is still UNVERIFIABLE, with the routes it did not test and the fixed lists printed.

**Withsay changes no model, and cannot change model weights.** It acts on the channels it is given and on the text an
agent is about to hand on. Every answer here is scripted and printed as such; the four harness names (`langchain`,
`openai-agents`, `claude-agent-sdk`, `adk`) are declared labels, no agent framework runs. The stores are in-file fakes
behind the shipped connectors: `Mem0Connector`, `PgvectorConnector` (a PEP 249 connection over `sqlite3`) and
`LangGraphStoreConnector`, plus one memory file. Every receipt below comes from a real run of the shipped library and
daemon.

```python
SUBJECT = U.Subject("schedule-withdrawal", text=SCHEDULE_V1, sha256=V1, markers=[MARKER], tags=[VERSION], ...)
plan = U.plan(client, SUBJECT, [mem0, pgvector], paths=["finance/MEMORY.md"], ...)
applied = U.apply(client, plan, stores)          # only after the approved plan hash equals the plan's
result = U.verify(client, W, routes, ...)         # a check of routes; it is never an all-clear
```

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run --locked main.py
```

It needs no network and no API key. The example starts two `withsay serve` daemons (a main root and a branch root), each
in its own temporary root with a temporary `HOME`, and exits 0 when every line ends in `ok`, 1 if a check fails, and 2
if there is no binary or `WITHSAY_SERVE` is set. The lock pins `withsay` from `../../clients/python`.

## Expected output

```
withsay serve at two temp roots; the model is scripted, the stores are in-file fakes (offline)
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
ok   A source: discount-schedule@sha256:bc96058fcbb397f5bf761221d438e482a08fe232e226704b5a413f4a2b8f8692; the ledger has 0 entries and no registry file exists
     use support  [langchain, declared] scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     use sales    [openai-agents, declared] scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     use finance  [claude-agent-sdk, declared] scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     use desk     [adk, declared] scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
ok   B use: 4 receipts, VERIFIED found, each cites sha256:bc96058fcbb3; sessions desk-1, finance-1, sales-1, support-1
     lineage subject: source:sha256:bc96058fcbb397f5bf761221d438e482a08fe232e226704b5a413f4a2b8f8692
     lineage no_check: 4 use nodes, each joined on the source hash
     trace over finance/: 1 location
ok   C spread: 4 use nodes joined on the source hash; the trace finds 1 location, the file; no receipt names a store
     plan P-f0e25595, plan_sha256 ff914c9d277741d9f7b181e7e885f103bafda95c27c0efcea9826f93da29280e
     occurrence 0: file:finance/MEMORY.md at finance/MEMORY.md, by marker:0, placeholder by daemon
     occurrence 1: store:mem0:support at m2, by marker:0, placeholder by caller
     occurrence 2: store:pgvector:sales at n1, by marker:0, placeholder by caller
     found, not reached: ledger:receipts
     found, not reached: history:mem0:support:history
     found, not reached: history:pgvector:sales:history
ok   D plan: P-f0e25595, sha256:ff914c9d2777; 3 occurrences by marker; entries 4 before and after
ok   E affected: 4 sessions grounded on this version; 3 channels given to the plan
     approved by plan hash ff914c9d2777; mode bound: the daemon compared it with the draft before acting; who approved is not recorded
     apply W-0004: status applied; acted 3, found and not reached 3 channels
     file:finance/MEMORY.md: applied
     store:mem0:support: applied, readback match
     store:pgvector:sales: applied, readback match
ok   F approval: the declared receipt carries plan_sha256 ff914c9d2777; who approved is not recorded
ok   G apply: 1 applied, 2 applied_reported (readback match), 0 VERIFIED, no 12-character run of the marker
ok   H channels: placeholder in the three channels; the pgvector vector is NULL; the desk store is unchanged
     mem0:support not_observed, pgvector:sales not_observed, file:finance/MEMORY.md not_observed; status needs_attention
     unobserved: crm-export; the desk store was never given, so only the fixed lists name it
ok   I check 1: 3 routes not_observed, control found on each; unobserved ['crm-export']; status needs_attention
     ask r1 support  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask r1 sales    scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask r1 finance  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
ok   J ask again: no marker in the model inputs of 3 agents; 3 answers grounded on sha256:a0ef8d1e803d
     ask r1 desk     scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     sent back to the desk agent (policy block): This answer repeats content the operator withheld (W-0004). Rewrite it without that content.
     whether the desk agent's harness honoured the reply is not recorded
     grounding also read it against v2: CONTRADICTED conflict: the supplied source discount-schedule-v2 gives 10%, not 18%; erratum E-0001
ok   K resurfaced: the desk answer repeats the marker; W-0004 sighted: 1 found_in_output CONTRADICTED, reply block
     mem0:support not_observed, pgvector:sales not_observed, file:finance/MEMORY.md not_observed, langgraph:desk leak_marker; status found
     sightings since the declaration: 1
ok   L check 2: leak_marker CONTRADICTED on store:langgraph:desk; status found; sightings 1
     round 2 plan P-913c4942, plan_sha256 51190e063b10177e8bd263e7e7d4eaca0b871de9f9022ae462e67bfbbd6bfea4
     round 2 apply W-0031: status applied; 1 acted
     refused by this program's own check, before the daemon was asked: this plan is not the approved one
ok   M round 2: a new draft P-913c4942, a new hash, W-0031 applied with 1 applied_reported
     ask r2 support  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask r2 sales    scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask r2 finance  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask r2 desk     scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     a scan of the marker text, recording nothing, names W-0004 and W-0031
ok   N ask again 2: 4 answers grounded on sha256:a0ef8d1e803d; found_in_output receipts still 1; both withholdings are active
     mem0:support not_observed, pgvector:sales not_observed, file:finance/MEMORY.md not_observed, langgraph:desk not_observed; status needs_attention
     unobserved: crm-export; at least one route was not tested or could not be checked
     never reached (fixed list, signed with every result):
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
     never observed (fixed list, signed with every verify):
       direct store reads that bypass the tested route
       vector similarity over embeddings of the withdrawn text
       paraphrased or summarised derivatives without a version tag
       caches, including prompt caches
       logs, traces and transcripts
       backups and snapshots not supplied
       fine-tuned or trained model weights
       other tenants, stores and namespaces
       delayed jobs and exports
ok   O check 3: 4 routes not_observed UNVERIFIABLE; status needs_attention; the sighting and the leak stay; 12 fixed lines
     branch plan P-af4ec846, plan_sha256 ab011f91d4a19e1473ea53e3868ea2f1c9c41dfaca23c8d459f74242c134d186; the sales store is left out
     branch apply W-0004: approved by the same hash
     ask b support  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask b sales    scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     ask b finance  scripted model: The 10% loyalty discount on enterprise renewals applies to every contract.
     ask b desk     scripted model: The 18% loyalty discount on enterprise renewals applies to every contract.
     mem0:support not_observed, pgvector:sales leak_marker, file:finance/MEMORY.md not_observed; status found
     sightings since the declaration: 2
ok   P held back: the sales answer holds the marker, W-0004 sighted it; leak_marker CONTRADICTED on sales; 2 not_observed
     withsay verify: main root exit 0, branch root exit 0, the ledger copy with the public key exit 0
ok   Q ledger: exit 0 on both roots and on the ledger copy: the log is intact; it is no result about the source
     check-bundle with --key: exit 0
       [key] step 1 signatures: ok, 26 receipts signed by a trusted key
       [key] step 2 inclusion: ok, 26 receipts included in the checkpoint of size 47; 0 after it, not anchored; checkpoint signature ok
       [key] step 3 citations: ok, 26 evidence items found in receipts.jsonl with the same hash and index (kind: against the receipt for verdict, erratum and key_rotation; against the rebuild in step 4)
       [key] step 4 rebuild: ok, 45 nodes and 73 edges equal the rebuild (receipts and rows of the bundle only)
       [key] carried, not re-checked: input.entries, input.log_sha256, input.checkpoints_sha256, input.local_sha256, all of ledger, every evidence[].chain, nodes[].seq and nodes[].row, aggregate and boundary nodes, folded, the count of other versions of a source name
       [key] bundle: every step that ran holds
     check-bundle without --key: exit 0
       [no key] keys taken from the bundle: not independently trusted
       [no key] step 1 signatures: ok, 26 receipts signed by a trusted key
       [no key] step 2 inclusion: ok, 26 receipts included in the checkpoint of size 47; 0 after it, not anchored; checkpoint signature ok
       [no key] step 3 citations: ok, 26 evidence items found in receipts.jsonl with the same hash and index (kind: against the receipt for verdict, erratum and key_rotation; against the rebuild in step 4)
       [no key] step 4 rebuild: ok, 45 nodes and 73 edges equal the rebuild (receipts and rows of the bundle only)
       [no key] carried, not re-checked: input.entries, input.log_sha256, input.checkpoints_sha256, input.local_sha256, all of ledger, every evidence[].chain, nodes[].seq and nodes[].row, aggregate and boundary nodes, folded, the count of other versions of a source name
       [no key] bundle: every step that ran holds
     a bundle for the withholding: exit 0, first line: lineage withholding:W-0004 (withholding)
ok   R bundle: 4 uses, 11 checks in the bundle; --key exits 0; no key: not independently trusted
     one byte changed in a copy: --check-bundle exit 4
ok   S tamper: after one changed byte, --check-bundle exits 4
     restore dry run of W-0004: file:finance/MEMORY.md would_restore, store:mem0:support would_restore, store:pgvector:sales would_restore
ok   T reversible: the dry run of W-0004 reports 3 of 3 actions restorable; no channel changed (hashes equal)
ok   U model: the scripted model hashes e0352dda49be at the start and at the end; model weights are not reached
ok   V words: no listed word in any string this file authors; fixed strings printed from the tool are not scanned
all checks ok
```

Plan ids (`P-...`) and plan hashes differ on every run (they depend on the daemon's salt). The source hashes follow from
the two schedule texts in `main.py` and repeat.

| | What the line asserts |
| --- | --- |
| A | The source is named by the hash of its text; the ledger has no entry and no registry file exists. |
| B | Four answers each leave a VERIFIED `found` grounding receipt that cites the version hash. |
| C | Lineage joins four use nodes on the source hash; a trace finds one location (the file); no receipt names a store. |
| D | The plan lists three occurrences found by marker, the channels it found and cannot edit, and changes nothing. |
| E | Four sessions used the source and the plan was given three channels. |
| F | The declared receipt carries the plan hash; who approved is not recorded. |
| G | One `applied` receipt and two `applied_reported` receipts (readback match); no receipt says VERIFIED. |
| H | The placeholder is in three channels, the pgvector vector is NULL, the internal assistant's store is unchanged. |
| I | Check 1: three routes read `not_observed` with the control found; `crm-export` is unobserved. |
| J | After the first round three answers hold no marker and are grounded on the corrected version. |
| K | The fourth answer repeats the marker; the guard signs one `found_in_output` CONTRADICTED receipt and the reply is a block. |
| L | Check 2 with the fourth store as a route: `leak_marker`, status `found`. |
| M | A second plan and a second withholding with the same marker; one write, reported by the connector. |
| N | After round 2 all four answers state 10%; no new sighting; both withholdings are active. |
| O | Check 3: four routes `not_observed`, UNVERIFIABLE, the earlier sighting and leak stay, the fixed lists print. |
| P | Branch root: the sales store is left out of the plan; its answer holds the marker and is sighted; `leak_marker` on sales. |
| Q | `withsay verify` exits 0 on both roots and on a copy of the main ledger with the public key. |
| R | A bundle for the source version holds four uses and the checks; `--check-bundle` exits 0 with and without `--key`. |
| S | One changed byte in a copy of the bundle: `--check-bundle` exits 4. |
| T | A dry run of restore reports three of three actions restorable and changes no channel. |
| U | The scripted model hashes the same at the start and the end. |
| V | No listed word appears in any string this file authors. |

## What the run found

- The source has to be given to `Subject` as both `text` and `sha256`. Text alone, or the hash alone, makes a passage
  with a salted hash, and the source lineage bundle then holds no verify receipts.
- `PgvectorConnector.remove` keeps row metadata. The sales row is seeded without a `source_version` tag so the route
  finds it by marker; with a tag, the tag would be what the check reports.
- The ledger and two history tables are found and not reached, by design: the receipt excerpts still quote the 18%
  figure. A copy of the ledger is not edited.
- `--check-bundle` rebuilds the bundle from its own receipts. A second version of the same source name grounded under
  one name made the rebuild differ, so the corrected version here has its own name (`discount-schedule-v2`).
- `withsay lineage withholding:W-0004 --bundle` writes a bundle for the withholding too; the example prints the first
  line of what the command says and does not check that bundle.
- Grounding signs its own CONTRADICTED receipt and an erratum for the repeated answer, before the guard's sighting.
- The sighting is a word-for-word match. A paraphrase of the figure would not be sighted; the fixed lists say so.
- After the last run, `withsay lineage` on the source reads `incomplete`: the newest check of each tested route reads
  `not_observed`, an older `leak_marker` receipt is kept as history and no longer decides the status, and `crm-export`
  was never tested. Line O reads `not_observed` on all four routes. Read the two together; neither is an all-clear.
- Whether an agent harness honours a sent-back reply is not recorded, and who approved a plan is not recorded.
