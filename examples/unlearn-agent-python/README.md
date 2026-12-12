# withsay withholding on a tool-calling agent with memory (Python)

A LangChain `create_agent` agent keeps a retired pricing clause in a Mem0 store, a LangGraph Store and a notes file.
One `withsay.unlearn` plan covers all three: the connectors act on the stores, the daemon on the file.

Withsay changes no model. A withholding acts on the channels it is given and on nothing else.

```python
p = plan(client, Subject("globex-pricing", text=clause, markers=["15% loyalty discount for Globex"]),
         [mem0_connector, langgraph_connector], paths=["memory/*.md"])
applied = apply(client, p, [mem0_connector, langgraph_connector])

# a tool that reads the clause again from the CRM is not in the plan: the middleware rewrites its result
agent = create_agent(model, tools=tools, middleware=[WithsayMiddleware(client=client, withhold_context=True)])
```

| Line | What it shows |
| --- | --- |
| A | one plan finds the clause in two stores and a file, and lists what it cannot reach |
| B | apply writes a placeholder in each; no marker is left in the repository or the ledger |
| C | the agent reads its memory again; every prompt holds the placeholder and a notice, never the clause |
| T | a CRM tool returns the clause; the middleware rewrites the ToolMessage (site `tool_result`), so the model's next prompt and the saved state hold the placeholder and neither holds the clause. Before the fix the saved state kept the clause; this line now asserts it does not |
| D | the model says the clause; the middleware sends the answer back |
| R | the agent tries to save the clause as a new memory; both stores refuse the write |
| E | verify: not observed on the three routes tested, control found; never a pass |
| F | a hand-made copy of the notes in `exports/`, a path the plan was not given, holds the clause. It is written after B so B's repository check stays about what withsay wrote. Listed under `unobserved` it is reported as not reached and the status stays `needs_attention`; given its route, `verify` finds the marker and says `found`. The old F used the agent's checkpoint, which now holds the placeholder, so it no longer held a copy to find |
| G | restore puts both stores and the file back (Mem0 keeps one metadata key it cannot drop) |
| H | `withsay verify` exits 0 and the vault is outside the repository |

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the chat model is a script, and Mem0 and the LangGraph Store are in-file fakes. The script exits non-zero if a
check fails.
