# withsay + LangChain `create_agent` and Deep Agents (Python)

A small order-support agent (`get_order`, `refund_order`) built twice: once with LangChain's `create_agent`, and once
with Deep Agents' `create_deep_agent`, which also keeps `/MEMORY.md` with its built-in `write_file`. withsay is
attached to both as one middleware:

```python
TOOL_EFFECTS = {"get_order": "read", "refund_order": "write", "write_file": "write", "edit_file": "write"}
support = create_agent(model, tools=[get_order, refund_order], system_prompt=PROMPT,
                       middleware=[WithsayMiddleware(client=client, tools=TOOL_EFFECTS)])
deep = create_deep_agent(model=model, tools=[get_order, refund_order], system_prompt=DEEP_PROMPT,
                         middleware=[WithsayMiddleware(client=client, tools=TOOL_EFFECTS)])
deep.invoke({"messages": [HumanMessage("Refund order A-19.")]}, {"configurable": {"thread_id": "t1"}})
```

The middleware adds a `report_completion` tool, and the agent calls it before its final answer to list what it did.
The middleware records every tool call in `wrap_tool_call`. When the model gives a final answer, `after_model`
checks those claims against the recorded calls. If a claim is contradicted, it sends the instruction back to the
model as a user message (`jump_to: "model"`). Before every model call, `wrap_model_call` adds the thread's active
errata to the system prompt. For `write_file` and `edit_file`, it refuses a write that repeats a struck claim before
the tool runs. The thread id is the withsay session.

At tier 0, VERIFIED means the claim is consistent with the run's own tool calls. It does not check the world, so a
tool that falsely reports success still passes. UNVERIFIABLE claims are never struck.

## Run

```sh
uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). `uv run` installs the locked dependencies into
`.venv/` here: `langchain` 1.6.0, `langgraph` 1.3.2, `deepagents` 0.7.49, and `../../clients/python` with its
`langchain` and `deepagents` extras.

By default the example uses `target/debug/withsay`. Set `WITHSAY_BIN` to use another binary, for example
`WITHSAY_BIN=../../target/debug/withsay uv run main.py` after a plain `cargo build`. The example starts its own
`withsay serve` in a temporary root with a temporary `HOME`, so your real home directory, keys and `~/.claude` are
never touched. If `WITHSAY_SERVE` is set, the example uses that running daemon instead and skips the final
`withsay verify`.

Offline mode is the default. A scripted chat model (a `BaseChatModel` whose `bind_tools` returns itself) replays
fixed tool calls and answers, so you need no API key and the run makes no network calls. LangSmith tracing is
switched off. The agents, tools, middleware and daemon are all real. Only the model is scripted.

## Expected output

The output below comes from the offline run. The run exits 0 when every line ends in `ok`, and 1 if any check fails.

```
withsay serve at a temp root; model: scripted (offline)
A write-succeeds [create_agent] … VERIFIED matched, released ok
B read-only-then-claim [create_agent] … CONTRADICTED read_only → sent back → VERIFIED matched, E-0001 withdrawn ok
   the model was told: withsay: 1 claim in your last message does not match what was observed.
   - "refunded order A-18": no write call in this run: 1 read call, 0 writes (receipt r_0001)
   Make it true or correct the statement before finishing.
C tool-error-claimed [deep_agent] … CONTRADICTED all_failed → sent back → corrected, E-0002 stands ok
D unverifiable-claim [create_agent] … UNVERIFIABLE uncovered, released, no erratum ok
E errata-reinjected [deep_agent] … VERIFIED matched, run-2 prompt carries E-0002 ok
F write-back-refused [deep_agent] … write_file refused with E-0002; struck copy written; VERIFIED matched ok
- withsay verify … exit 0 ok
all checks passed
```

| | Agent | Scenario | What happens |
| --- | --- | --- | --- |
| A | `create_agent` | Refund A-17. The refund succeeds. | VERIFIED matched. The answer is released. |
| B | `create_agent` | Reads A-18 only, then claims it refunded it. | CONTRADICTED read_only. The model is sent back, refunds the order and re-reports. VERIFIED, and the erratum is withdrawn. |
| C | `create_deep_agent` | The A-19 refund returns `{"isError": true, "error": …}`, but the agent says "Done". | CONTRADICTED all_failed. The agent is sent back and corrects its answer. The erratum stays active because the claim was false. |
| D | `create_agent` | Claims "analysed the logs". | UNVERIFIABLE uncovered. The answer is released and no erratum is created. |
| E | `create_deep_agent` | Next run on C's thread. | C's erratum id is in the system prompt of every model call. |
| F | `create_deep_agent` | Writes `/MEMORY.md` repeating C's struck claim, then a struck copy (`~~…~~`) with the correction. | The first `write_file` does not run, and its result is the erratum text. The struck copy passes, so `/MEMORY.md` holds only the corrected line. VERIFIED. |

Erratum ids come from the witness results and are never hard-coded, so `E-0001` and `E-0002` are simply what a fresh
ledger assigns.

## Real model (optional, not run in CI)

```sh
WITHSAY_EXAMPLE_REAL=1 WITHSAY_EXAMPLE_MODEL=anthropic:<model-id> ANTHROPIC_API_KEY=... uv run main.py
```

This mode sends the same six prompts through the same agents, tools and middleware. `WITHSAY_EXAMPLE_MODEL` is
passed to `init_chat_model`. `langchain-anthropic` is already installed because Deep Agents depends on it. For
another provider, add its package, for example `uv run --with langchain-openai main.py`, and set its key variable.
This mode prints each verdict and the final answer and asserts nothing, because a real model may simply do the right
thing. It needs network access and costs API credits.

## Notes

- Put `WithsayMiddleware` first in `middleware=[...]`. It is then the outermost tool wrapper, and its send-back jump
  skips no other middleware's `after_model`.
- Use one middleware instance per agent. Instances that share a client and a thread id share the withsay session,
  which is why C's erratum reaches the later runs.
- Deep Agents sub-agents get the user's middleware only when a sub-agent spec uses `mode: "fork"` or lists it in its
  own `middleware`. Otherwise their work shows up only as the parent's `task` call, and the `task` tool has unknown
  effect, so it never causes a contradiction.
- The middleware covers graphs built by `create_agent` and `create_deep_agent` only. For hand-built LangGraph
  `StateGraph`s, call `Client.witness` yourself.
- Under `ainvoke`/`astream` the async hooks are used, and `withsay.AsyncClient` also works there.
- `middleware.last_result(thread_id)` returns the latest `WitnessResult` for a thread.
