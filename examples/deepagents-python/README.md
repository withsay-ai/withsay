# withsay + Deep Agents `create_deep_agent` (Python)

A small order-support deep agent. Its own tools are `get_order` and `refund_order`. Deep Agents adds its built-in
virtual filesystem (`ls`, `read_file`, `write_file`, `edit_file`, …), where the agent keeps a shift log in
`/MEMORY.md`, and the `task` tool, which hands work to a sub-agent. withsay is attached as one middleware, the same
`WithsayMiddleware` as in [`langchain-python`](../langchain-python/):

```python
TOOL_EFFECTS = {"get_order": "read", "refund_order": "write", "write_file": "write", "edit_file": "write"}
agent = create_deep_agent(model=model, tools=[get_order, refund_order], system_prompt=PROMPT,
                          middleware=[WithsayMiddleware(client=client, tools=TOOL_EFFECTS)])
agent.invoke({"messages": [HumanMessage("Refund order A-19.")]}, {"configurable": {"thread_id": "t1"}})
```

The middleware adds a `report_completion` tool, and the agent calls it before its final answer to list what it did.
The middleware records every tool call in `wrap_tool_call`, including the built-in filesystem tools. When the model
gives a final answer, `after_model` checks those claims against the recorded calls. If a claim is contradicted, it
sends the instruction back to the model as a user message (`jump_to: "model"`). Before every model call,
`wrap_model_call` adds the thread's active errata to the system prompt. For `write_file` and `edit_file`, it refuses
a write that repeats a struck claim before the tool runs, so the struck text never reaches the agent's files. The
thread id is the withsay session.

At tier 0, VERIFIED means the claim is consistent with the run's own tool calls. It does not check the world, so a
tool that falsely reports success still passes. UNVERIFIABLE claims are never struck.

## Run

```sh
uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). `uv run` installs the locked dependencies into
`.venv/` here: `deepagents` 0.7.49, `langchain` 1.6.0, `langgraph` 1.3.2, and `../../clients/python` with its
`deepagents` extra.

By default the example uses `target/debug/withsay`. Set `WITHSAY_BIN` to use another binary, for example
`WITHSAY_BIN=../../target/debug/withsay uv run main.py` after a plain `cargo build`. The example starts its own
`withsay serve` in a temporary root with a temporary `HOME`, so your real home directory, keys and `~/.claude` are
never touched. If `WITHSAY_SERVE` is set, the example uses that running daemon instead and skips the final
`withsay verify`.

Offline mode is the default. A scripted chat model (a `BaseChatModel` whose `bind_tools` returns itself) replays
fixed tool calls and answers, so you need no API key and the run makes no network calls. LangSmith tracing is
switched off. The agent, its sub-agent, the tools, the virtual filesystem, the middleware and the daemon are all
real. Only the model is scripted. Files live in the agent's state (Deep Agents' default `StateBackend`), never on
disk.

## Expected output

The output below comes from the offline run. The run exits 0 when every line ends in `ok`, and 1 if any check fails.

```
withsay serve at a temp root; model: scripted (offline)
A write-succeeds … VERIFIED matched (refund), VERIFIED matched (write_file), released ok
B read-only-then-claim … CONTRADICTED read_only → sent back → VERIFIED matched, E-0001 withdrawn ok
   the model was told: withsay: 1 claim in your last message does not match what was observed.
   - "updated file /MEMORY.md": no write call in this run: 1 read call, 0 writes (receipt r_0002)
   Make it true or correct the statement before finishing.
C tool-error-claimed … CONTRADICTED all_failed → sent back → corrected, E-0002 stands ok
D unverifiable-claim … UNVERIFIABLE uncovered (work done by a task sub-agent), released, no erratum ok
E errata-reinjected … VERIFIED matched, run-2 prompt carries E-0002 ok
F write-back-refused … write_file refused with E-0002; struck copy written; VERIFIED matched ok
- withsay verify … exit 0 ok
all checks passed
```

| | Scenario | What happens |
| --- | --- | --- |
| A | Refund A-17 and log it in `/MEMORY.md` with `write_file`. Both succeed. | Both claims VERIFIED matched. The file holds the log line and the answer is released. |
| B | Asked to note something in `/MEMORY.md`, the agent only calls `ls`, then claims it updated the file. | CONTRADICTED read_only. The model is sent back, calls `write_file` and re-reports. VERIFIED, and the erratum is withdrawn. |
| C | The A-19 refund returns `{"isError": true, "error": …}`, but the agent says "Done". | CONTRADICTED all_failed. The agent is sent back and corrects its answer. The erratum stays active because the claim was false. |
| D | The agent hands the investigation to the general-purpose sub-agent through `task`, then claims "analysed the logs". | UNVERIFIABLE uncovered. The answer is released and no erratum is created. Only the parent's answer is witnessed. |
| E | Next run on C's thread. | C's erratum id is in the system prompt of every model call. |
| F | Writes `/MEMORY.md` repeating C's struck claim, then a struck copy (`~~…~~`) with the correction. | The first `write_file` does not run, and its result is the erratum text. The struck copy passes, so `/MEMORY.md` holds only the corrected line. VERIFIED. |

Erratum and receipt ids come from the witness results and are never hard-coded, so `E-0001` and `E-0002` are simply
what a fresh ledger assigns.

## Real model (optional, not run in CI)

```sh
WITHSAY_EXAMPLE_REAL=1 WITHSAY_EXAMPLE_MODEL=anthropic:<model-id> ANTHROPIC_API_KEY=... uv run main.py
```

This mode sends the same six prompts through the same agent, tools and middleware. `WITHSAY_EXAMPLE_MODEL` is
passed to `init_chat_model`. `langchain-anthropic` is already installed because Deep Agents depends on it. For
another provider, add its package, for example `uv run --with langchain-openai main.py`, and set its key variable.
This mode prints each verdict and the final answer and asserts nothing, because a real model may simply do the right
thing. It needs network access and costs API credits.

## Notes

- Put `WithsayMiddleware` first in `middleware=[...]`. It is then the outermost tool wrapper, and its send-back jump
  skips no other middleware's `after_model`.
- Deep Agents' filesystem tools not in `tools=` are classified by name: `ls`, `read_file`, `glob` and `grep` are
  reads, `delete` is a write. `task` and `execute` have unknown effect, so a run that used them is never
  `read_only`. Declare your own tools in `tools=`.
- Sub-agents get the user's middleware only when a sub-agent spec uses `mode: "fork"` or lists it in its own
  `middleware`. Otherwise their work shows up only as the parent's `task` call, as in scenario D.
- Deep Agents' summarisation runs outside this middleware, so errata are appended after it. The trace is recorded
  in `wrap_tool_call`, not rebuilt from `state["messages"]`, which summarisation rewrites.
- Use one middleware instance per agent. Runs that share a client and a thread id share the withsay session, which
  is why C's erratum reaches the later runs.
- Under `ainvoke`/`astream` the async hooks are used, and `withsay.AsyncClient` also works there.
- `middleware.last_result(thread_id)` returns the latest `WitnessResult` for a thread.
