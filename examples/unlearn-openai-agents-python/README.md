# withsay unlearn + OpenAI Agents SDK (Python)

A withholding of one pricing memo from an agent's note file, `CLAUDE.md` and memory store, with `run_verified()` and
`with_errata()` attached. Withsay changes no model: a withholding acts on the channels it is given and on nothing
else, and every result prints what was acted on, what was looked at and what was never reached.

```python
agent = Agent(name="account", instructions=with_errata(BASE), tools=[read_file, search_memory, crm_lookup])
result = await run_verified(agent, prompt, session=session, client=client)  # output guardrail + send-back loop
```

The notice rides in the `with_errata` instructions of every model call. The output guardrail trips on an answer
that repeats the memo and `run_verified` sends it back. This adapter cannot stop or alter a tool, so it rewrites no
tool result: this example leaves `withhold_context` off, and a CRM lookup the plan was not given hands the memo to
the model. The guardrail is where that is caught.

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

You need [uv](https://docs.astral.sh/uv/). The example starts its own `withsay serve` in a temporary root with its
own `WITHSAY_HOME`. It is offline: the model is the SDK's `ScriptedModel`; the SDK, the guardrail, the files, the
daemon, the vault and the ledger are real. It exits 1 if a check fails.

## Lines

| | What it shows |
| --- | --- |
| A | The plan finds the memo in three channels, lists the exported run log as a `log:` channel, found and not edited, and changes nothing |
| B | Apply writes placeholders; no receipt holds the memo |
| C | A fresh session is shown placeholders only |
| N | The instructions of the next model call carry the notice |
| D | A CRM tool result reaches the model with the memo; the answer repeats it; the guardrail trips and the answer goes back |
| L | The live session's history still holds the memo; no tool result is rewritten |
| E | Verify: not observed on the tested route, control found; the status is needs_attention |
| F | A copy on an untested store is listed, then found once its route is given |
| G | Restore returns the files and the store byte-identical |
| H | `withsay verify` exits 0; the vault is under `WITHSAY_HOME`, outside the repository |
