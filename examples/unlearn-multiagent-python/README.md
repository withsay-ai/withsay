# withsay unlearn + Deep Agents (multi-agent)

A coordinator hands lookups to a sub-agent. Both read the same note and the same team memory. After one subject is
withheld, a sub-agent whose model still answers with it is sent back by its own gate, so the coordinator is handed the
corrected return; both agents get the daemon's notice; and the hand-off that already went out before the withholding is
listed as not reached. The gate releases a model that keeps repeating the subject after `max_retries` (2 by default;
`on_exhausted` is `allow`), so it is a retry, not a block.

**Withsay changes no model, and cannot change model weights.** It acts on the channels it is given (a note file, a shared
store) and on the text an agent is about to hand on. Both models here are scripted, and the example says so in its output.

```python
researcher = {"name": "researcher", "description": "...", "model": helper_model, "tools": [read_note, recall],
              "middleware": [WithsayMiddleware(client=client, session="researcher", tools=effects)]}
agent = create_deep_agent(model=lead_model, tools=[recall], subagents=[researcher],
                          middleware=[WithsayMiddleware(client=client, session="coordinator", tools=effects)])

plan = U.plan(client, subject, [team_memory], paths=["notes/**"], recovery=True)
applied = U.apply(client, plan, [team_memory])
```

Deep Agents does not give a sub-agent its parent's middleware, so the sub-agent lists its own `WithsayMiddleware`: that is
what puts the notice in its prompts and the gate on its final answer. A sub-agent built without it is not gated
(`docs/design/unlearn.md` section 11, "Deep Agents").

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

It needs no network and no API key: the two chat models are scripted and keep every prompt they were shown, which is
how the lines below read what each agent was given. The example starts its own `withsay serve` in a temporary root with a
temporary `HOME` (so the vault is under that `HOME`) and exits 0 when every line ends in `ok`, 1 if any check fails, and
2 if there is no binary or `WITHSAY_SERVE` is set (it edits a file under its own daemon's root). Versions are pinned in
`uv.lock` (`deepagents` 0.7.49, `langchain` 1.6.0, `langgraph` 1.3.2).

## Expected output

```
withsay serve at a temp root; models: scripted (offline)
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
Withsay acts at the application layer: it cannot change model weights, and both models here are scripted.
A plan … 2 actions on file:notes/globex.md, store:team-memory; 12 things never reached; P-d90bb562 ok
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
B apply … W-0000 applied, 2 acted: the note and [withheld W-0000 #1] in team memory, recovery vault, mode bound ok
   unlearn list: W-0000 applied (1 caller-reported) globex-renewal-credit 2026-01-01T00:00:00Z 2 0 none
   the hand-off of run 1 reached the researcher before this withholding (True); it is not changed.
   The fixed lines that cover it: context already sent to a model in a running session; answers already delivered
C next run … notice in every model call of both agents: True; placeholder in the researcher's tool results: True; subject in either agent's input: False ok
D sub-agent return … sent back to the researcher (1 model call saw the instruction); the return the coordinator got: 'No current credit is on file; the old offer was withheld.' ok
   withsay cannot change what the model remembers: the reply is only sent back at the application layer
   a model that keeps repeating it is released after max_retries (2 by default; on_exhausted is allow)
E verify … file:notes/globex.md, store:team-memory: not_observed, control found; status not_observed ok
   the first verify said needs_attention: 1 guard sighting (D) since apply;
   reason: 1 guard sighting since the last complete check
   the second, with nothing new, said not_observed
   not observed on the tested routes; this does not show the source is gone
F planted copy … route not given: incomplete, listed as unobserved: retrieval:team-wiki; route given: found on team-wiki ok
G restore … restored: restored, restored; notices now 0 ok
   the note is byte-identical; the team-memory row is the original text (its store reported the restore)
H withsay verify … exit 0; vault at WITHSAY_HOME/vault, outside the repository: True ok
every line ok
```

The plan id (`P-…`) differs on every run: it depends on the salt of that run's daemon.

| | Step | What happens |
| --- | --- | --- |
| (run 1) | Before any withholding the coordinator hands the subject to the researcher, which answers with it | This is the hand-off that is already delivered. No line is printed for it; B refers to it. |
| A | `plan` over the note (`paths`) and the shared store's connector | The subject is found on both channels; nothing changes; twelve `never` lines are printed. |
| B | `apply` | The daemon edits the note and the connector writes `[withheld W-0000 #1]`; the ledger and the repository root hold no subject text. `withsay unlearn list` reads `applied (1 caller-reported)`: the store wrote its own row and the daemon read nothing back for it. The run-1 hand-off is in the researcher's earlier context and in answers already given: it is not changed, and the fixed lines `context already sent to a model in a running session` and `answers already delivered` cover it. Nothing run-specific is listed. |
| C | Run 2: a new question through both agents | Every model call of both agents carries the notice (`Content the operator withheld as W-0000 (…) may be in this conversation's earlier context. …`), the researcher's tool results hold the placeholder, and neither agent's input holds the subject. |
| D | The researcher's scripted model answers with the subject anyway | Its own gate returns the instruction (naming `W-0000`, never quoting the match) to the researcher, whose next model call sees it. The `task` result the coordinator gets is the corrected one, and the coordinator's own prompts never hold the subject. |
| E | `verify` over the note's bytes and the store's search, with a control fact on each | Both routes are `not_observed` and the control is found on the same route. The first verify says `needs_attention` with the reason `1 guard sighting since the last complete check` (D recorded it); the second, with nothing new, says `not_observed` and lists no reason. The `complete` flag on the store's route is the caller's vouch for its own fake. |
| F | A copy planted on a wiki route this run did not test | Named in `unobserved` the result is `incomplete` (reason: `the check did not show every route empty: routes named as not tested: 1`); given as a route, `found`. |
| G | `restore` | The note is byte-identical, the memory row is its original text, and the notice stops. |
| H | `withsay verify` and the vault path | The ledger verifies; the vault is under `WITHSAY_HOME`, not under the repository root. |

## Notes

- Each agent has its own `session` (`coordinator`, `researcher`). The notice is the same for both, because it is a
  property of the withholding, not of a session; the gate's receipt (`found_in_output`) names the session that repeated it.
- The researcher's own message history still holds the subject after D: it is what the model said, and withsay does not
  edit an agent's state. Only what is handed on was corrected.
- A sub-agent with no `WithsayMiddleware`, or one run on another machine, is not gated and does not see the notice; both are
  outside this example.
- The guard matches the marker words, not meaning: a paraphrase, another language or a split marker is not found.
- Not observed on the tested routes does not show the subject is absent from other routes, from provider-side
  copies, or from the model's weights.
