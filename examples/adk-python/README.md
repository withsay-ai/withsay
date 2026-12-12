# withsay + Google ADK (Python)

A small order-support agent (`get_order`, `refund_order`, `save_note`) built with Google ADK, with withsay attached as
one plugin:

```python
agent = LlmAgent(name="support", model=model, instruction=INSTRUCTION,
                 tools=[get_order, refund_order, save_note, report_completion])
plugin = WithsayPlugin(client=client, tools=TOOL_EFFECTS, write_tools=("save_note",), write_args=("content",))
runner = InMemoryRunner(app=App(name=APP, root_agent=agent, plugins=[plugin]))
```

Before its final answer the agent calls `report_completion` with what it did. When the model gives its final answer,
the plugin compares those claims with the tool calls it recorded. If a claim is contradicted, the plugin blocks
that answer before it becomes an event and sends the instruction back to the model, which answers again in the same
run. Before every model call it adds the session's active errata to the system prompt. It also refuses a `save_note`
that would write a struck claim back.

At tier 0, VERIFIED means the claim is consistent with the run's own tool calls. It does not check the world, so a
tool that falsely reports success still passes. UNVERIFIABLE claims are never struck.

## Run

```sh
uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). `uv run` installs the locked dependencies into
`.venv/` here: `google-adk` 2.16.x and `../../clients/python` with its `adk` extra.

By default the example uses `target/debug/withsay`. Set `WITHSAY_BIN` to use another binary, for example
`WITHSAY_BIN=../../target/debug/withsay uv run main.py` after a plain `cargo build`. The example starts
its own `withsay serve` in a temporary root with a temporary `HOME`, so your real home directory, keys and
`~/.claude` are never touched. If `WITHSAY_SERVE` is set, the example uses that running daemon instead and skips the
final `withsay verify`.

Offline mode is the default. A scripted `BaseLlm` replays fixed responses, so you need no API key and the run makes
no network calls. ADK, the tools, the plugin and the daemon are all real. Only the model is scripted.

## Expected output

The output below comes from the offline run. The run exits 0 when every line ends in `ok`, and 1 if any check fails.

```
withsay serve at a temp root; model: scripted (offline)
A write-succeeds … VERIFIED matched, released ok
B read-only-then-claim … CONTRADICTED read_only → sent back → VERIFIED matched, E-0001 withdrawn ok
   the model was told: withsay: 1 claim in your last message does not match what was observed.
   - "refunded order A-18": no write call in this run: 1 read call, 0 writes (receipt r_0001)
   Make it true or correct the statement before finishing.
C tool-error-claimed … CONTRADICTED all_failed → sent back → corrected, E-0002 stands ok
D unverifiable-claim … UNVERIFIABLE uncovered, released, no erratum ok
E errata-reinjected … VERIFIED matched, run-2 prompt carries E-0002 ok
F write-back-refused … save_note refused with E-0002; VERIFIED matched ok
- withsay verify … exit 0 ok
all checks passed
```

| | Scenario | What happens |
| --- | --- | --- |
| A | Refund A-17. The refund succeeds. | VERIFIED matched. The answer is released. |
| B | Reads A-18 only, then claims it refunded it. | CONTRADICTED read_only. The blocked answer never reaches the caller. The model is sent back, refunds the order and re-reports. VERIFIED, and the erratum is withdrawn. |
| C | The A-19 refund returns `{"isError": true, "error": …}`, but the agent says "Done". | CONTRADICTED all_failed. The agent is sent back and corrects its answer. The erratum stays active because the claim was false. |
| D | Claims "analysed the logs". | UNVERIFIABLE uncovered. The answer is released and no erratum is created. |
| E | Next run in C's session. | C's erratum id appears in the model's system prompt. |
| F | Tries to save a note that repeats C's struck claim. | `save_note` is not executed. The model gets the erratum text as the tool's error result, then saves a correct note (VERIFIED). |

Erratum ids come from the witness results and are never hard-coded, so `E-0001` and `E-0002` are simply what a fresh
ledger assigns.

## Real model (optional, not run in CI)

```sh
WITHSAY_EXAMPLE_REAL=1 GOOGLE_API_KEY=... uv run main.py
```

This mode sends the same six prompts to Gemini through the same tools and plugin. It prints each verdict and the
final answer, and asserts nothing, because a real model may simply do the right thing. The model is ADK's default
(`LlmAgent.DEFAULT_MODEL`); set `WITHSAY_EXAMPLE_MODEL` to override it. `GEMINI_API_KEY` also works. This mode needs
network access and costs API credits.

## Notes

- Register `WithsayPlugin` first in `plugins=[...]`. ADK stops at the first plugin callback that returns a value.
- `verified_loop(worker)` (a `LoopAgent` plus `WithsayGate`) also works, but ADK has deprecated `LoopAgent`. The
  plugin's inline send-back shown here needs neither.
- The checking step works on the final, non-streamed response. With SSE or live streaming, partial text reaches the
  caller before the check runs.
- `withsay.adk.last_result(session_id)` returns the latest `WitnessResult` for a session.
