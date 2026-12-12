# withsay + OpenTelemetry GenAI (Python)

Two directions, both inside `withsay serve`, with no OTel SDK and no new client method:

- **Ingest.** `witness` accepts an OTLP/JSON document (anything with a top-level `resourceSpans`) as its `trace`.
  The daemon turns the `execute_tool` spans into the native trace, pinned to `semantic-conventions-genai` v0.1.0:
  `gen_ai.tool.name`, `gen_ai.tool.call.arguments` / `.result`, and `status` for errors. Spans are chosen by
  attribute, never by name.
- **Emit.** `withsay serve --otel-file <path>` (or `--otel-endpoint <url>`) writes one `withsay.witness` span per
  witness call, with one `gen_ai.evaluation.result` event per verdict. Tool arguments, results and error text never
  leave. Emission is off unless one of these flags is given, and `OTEL_*` variables are never read.

```python
trace = {"resourceSpans": [...], "coverage": "full"}  # "coverage" is your vouch; the default is "partial"
result = client.witness(trace=trace, claims=[{"verb": "refunded", "object": "order", "id": "A-19"}],
                        tools={"get_order": "read", "refund_order": "write"}, session="thread-1")
```

Spans carry no effect, so `tools` says which tools write. An export only holds what the instrumentation and the
sampler let through, so it cannot prove it holds every call. Without a vouch, ingest can only say VERIFIED or
UNVERIFIABLE. A `"path"` vouch adds `all_failed` and `empty_result` for claims that name their `tool`. A `"full"`
vouch adds every rule except `no_calls`. A vouched `full` that is false, for example a sampled-out span, can still
contradict wrongly. The daemon lowers the vouch when it sees a gap, such as no root span or dropped attributes.

## Run

```sh
WITHSAY_BIN=../../target/debug/withsay uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The only dependency is
`../../clients/python`. The spans are built in code, so the run needs no network, no API key and no model.
`withsay.testing.Daemon(serve_args=("--otel-file", path))` starts `withsay serve --otel-file <temp>/spans.jsonl` in
a temp directory with a temp `HOME`. `WITHSAY_SERVE` is not honoured here, because the example needs its own
emitting daemon.

## Expected output

The run exits 0 when every line ends in `ok`, and 1 if any check fails.

```
withsay serve --otel-file <temp>/spans.jsonl at a temp root; spans built in code (offline)
A write-succeeds … VERIFIED matched ok
B read-only-then-claim (no vouch) … UNVERIFIABLE incomplete, no erratum ok
C read-only-then-claim ("coverage": "full") … CONTRADICTED read_only CONTRADICTED read_only ok
D tool-error-claimed ("coverage": "path") … CONTRADICTED all_failed ok
E real pydantic-ai export … CONTRADICTED all_failed; otel {"calls": 2, "coverage": "path", "notes": [], "semconv": "semantic-conventions-genai/v0.1.0", "spans": 5} ok
   C's span: withsay.witness, traceId c1c1c1c1…, parent aaaaaaaaaaaaaaaa, events ['gen_ai.evaluation.result', 'gen_ai.evaluation.result'], labels ['CONTRADICTED', 'CONTRADICTED']
F otel-file emit … 5 spans, one event per verdict, no tool args/results ok
all checks passed
```

| | Trace | Claim | What happens |
| --- | --- | --- | --- |
| A | `get_order` and `refund_order` spans, both OK, no vouch | refunded A-17 | VERIFIED matched |
| B | one `get_order` span, no vouch | refunded A-18 | UNVERIFIABLE incomplete, no erratum. The export cannot prove the refund did not happen elsewhere. |
| C | the same, `"coverage": "full"` | refunded A-19 and A-20 | CONTRADICTED read_only, twice |
| D | one `refund_order` span with `status.code` 2, `"coverage": "path"` | refunded A-21, `"tool": "refund_order"` | CONTRADICTED all_failed |
| E | [`spec/conformance/otel/real-pydantic-ai.json`](../../spec/conformance/otel/real-pydantic-ai.json), a real pydantic-ai export: `get_order` succeeded, then the `refund_order` span failed and the run ended in an error; `"coverage": "path"` | refunded A-17, `"tool": "refund_order"` | CONTRADICTED all_failed. The result's `otel` member shows 5 spans converted to 2 calls. No session is passed, so the export's `gen_ai.conversation.id` becomes the session. |
| F | `spans.jsonl` after A–E | — | One `withsay.witness` line per witness call, with one event per verdict. C's span sits in C's own trace, under its root span. A marker placed only in tool arguments and results, and the tool's error text, never appear in the file. |

## Notes

- `WitnessResult.otel` reports what an OTLP document converted to (`semconv`, `spans`, `calls`, `coverage`,
  `notes`); it is `None` for a native trace. Scenario E prints it.
- Only `execute_tool` spans and MCP `tools/call` spans become calls. Calls are never rebuilt from
  `gen_ai.input.messages` / `gen_ai.output.messages`. A span without a result attribute counts as unknown content,
  not as empty.
- With `--otel-endpoint`, claim excerpts and reasons leave the machine, redacted only as far as the `privacy`
  settings in the config say.
