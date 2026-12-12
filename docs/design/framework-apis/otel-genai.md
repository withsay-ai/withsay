# OpenTelemetry GenAI + OTLP/JSON: verified notes for withsay ingest and emit

Checked on 2026-12-11 against the official sources below (fetched that day; no package installed, nothing run against a collector). Each fact is marked:

- **VERIFIED**: read in the cited source at the cited tag.
- **DIFFERS-FROM-REPORT**: corrects `docs/source/expansion-report.md`.
- **(u)**: not verified; the implementing agent must check it and record the result here (`frameworks.md` §8.1).

## Versions and pins

| Thing | Version | Date | Status | Source |
| --- | --- | --- | --- | --- |
| GenAI semantic conventions | **`semantic-conventions-genai` v0.1.0** (the only tag and release) | 2026-11-21 | **Development** (every page, every `gen_ai.*` attribute) | https://github.com/open-telemetry/semantic-conventions-genai/releases/tag/v0.1.0 |
| OTLP | **1.12.0** (`opentelemetry-proto` v1.12.0) | 2026-12-04 | Stable for `trace/*` and `common/*`, binary and JSON (README maturity table at the tag) | https://github.com/open-telemetry/opentelemetry-proto/blob/main/docs/specification.md |
| OTLP file exporter (JSON lines) | spec `main` | — | **Development** | https://github.com/open-telemetry/opentelemetry-specification/blob/main/specification/protocol/file-exporter.md |

**The design is pinned to `semantic-conventions-genai` v0.1.0.** Read the pages at the tag, never at `main`:
`https://raw.githubusercontent.com/open-telemetry/semantic-conventions-genai/v0.1.0/docs/gen-ai/{execute-tool,gen-ai-agent-spans,gen-ai-events,mcp,README}.md`.

- **VERIFIED**: the conventions left the main semconv repository; `https://opentelemetry.io/docs/specs/semconv/gen-ai/**` now only says "Moved … to the OpenTelemetry GenAI semantic conventions repository".
- **VERIFIED** (`CHANGELOG.md`, v0.1.0): "First standalone release … Lists changes since semantic-conventions v1.41.0", with a Breaking changes section. The ones that touch tools: the registry span type was renamed `gen_ai.execute_tool.internal` → `gen_ai.execute_tool`; `gen_ai.tool.call.id` became conditionally required ("if and only if the model or provider supplied an identifier"); `gen_ai.conversation.id` is now allowed on `execute_tool` spans; a `gen_ai.execute_tool.exception` event was added; content capture was standardised with `OTEL_INSTRUMENTATION_GENAI_CAPTURE_CONTENT` defaulting to `NO_CONTENT`.
- **VERIFIED, and the reason for the pin**: `main` already differs from the tag in `execute-tool.md` (1137 vs 966 lines). At the tag: "**Span name** SHOULD be `execute_tool {gen_ai.tool.name}`". On `main`: "SHOULD be `{gen_ai.operation.name} {gen_ai.tool.name}`. Semantic conventions for individual frameworks MAY specify different span name format", and a new "command execution" refinement. **Never select or parse by span name.**
- **VERIFIED**: at v0.1.0 the agent-spans page (`gen-ai-agent-spans.md`) only links to `execute-tool.md` for the tool span; `execute-tool.md` is the normative page.

## Execute tool span (`docs/gen-ai/execute-tool.md` @ v0.1.0), all VERIFIED

- `gen_ai.operation.name` SHOULD be `execute_tool` (well-known value). Span kind SHOULD be `INTERNAL`. Span status "SHOULD follow the Recording Errors document".

| Attribute | Requirement | Type | Note |
| --- | --- | --- | --- |
| `gen_ai.operation.name` | Required | string | `execute_tool` |
| `gen_ai.tool.name` | Required | string | name of the tool |
| `error.type` | Conditionally required "if the operation ended in an error" | string | free-form low-cardinality (`timeout`, an exception class name, `500`, `_OTHER`) |
| `gen_ai.agent.name` | Conditionally required "when applicable" | string | agent executing the tool |
| `gen_ai.conversation.id` | Conditionally required "if available" | string | session/thread id; "a new UUID, a trace identifier, or a hash … SHOULD NOT be used as a fallback" |
| `gen_ai.tool.call.id` | Conditionally required iff the model/provider supplied one | string | |
| `gen_ai.tool.description`, `gen_ai.tool.type` | Recommended | string | type ∈ `function`, `extension`, `datastore` |
| `gen_ai.tool.call.arguments` | **Opt-In** | any (AnyValue; "expected to be an object"; a serialized string SHOULD be deserialized by the instrumentation) | "may contain sensitive information"; unbounded size |
| `gen_ai.tool.call.result` | **Opt-In** | any (same); "if any and if execution was successful" | same |

Consequences for ingest:
- Arguments and results are absent by default (Opt-In, capture defaults to `NO_CONTENT`), and a void tool also has no result attribute. **An absent result is "unknown", never "empty".**
- Event `gen_ai.execute_tool.exception` (a log event "correlated with the execute tool span using its trace and span identifiers"): `exception.message`, `exception.type`, `exception.stacktrace`.
- Refinements of the same span exist (agent as a tool, Agent Skills: load skill, read skill resource, command). They keep `gen_ai.operation.name = execute_tool` (u: confirm for each refinement at the tag before relying on it; still open after agent OI).

## MCP spans (`docs/gen-ai/mcp.md` @ v0.1.0), VERIFIED

- "MCP tool call execution spans are compatible with GenAI execute_tool spans." Both the MCP **client** span and the MCP **server** span carry `mcp.method.name` (Required; `tools/call` for a tool call), `gen_ai.tool.name` (conditionally required) and `gen_ai.operation.name` (**Recommended**: "SHOULD be set to `execute_tool` when the operation describes a tool call").
- Span name SHOULD be `{mcp.method.name} {target}`.
- Consequence: one tool call can appear as up to three spans (framework `execute_tool`, MCP client, MCP server). Ingest must de-duplicate.

## Other GenAI facts used

- **VERIFIED** (`docs/gen-ai/README.md`): `gen_ai.conversation.id` is the one attribute "shared across operations"; "Instrumentations SHOULD NOT use these attributes on signals that don't reference them explicitly". (So withsay's emitted span does not set it.)
- **VERIFIED** (`gen-ai-events.md`): event `gen_ai.evaluation.result` — "The event name MUST be `gen_ai.evaluation.result`"; attributes `gen_ai.evaluation.name` (Required, string), `gen_ai.evaluation.score.label` (string; examples `pass`, `fail`, `correct`), `gen_ai.evaluation.score.value` (double), `gen_ai.evaluation.explanation` (string), `gen_ai.response.id`, `error.type`. It is specified as an **event (log record)**, not a span event.
- **VERIFIED**: inference spans can carry tool calls inside `gen_ai.input.messages` / `gen_ai.output.messages` (Opt-In). withsay does **not** rebuild calls from them (`frameworks.md` §7.3 rule 1).
- (u) That instrumentations written against in-tree semconv ≤ v1.41 use the same four attribute names (`gen_ai.operation.name`, `gen_ai.tool.name`, `gen_ai.tool.call.id`, `error.type`). Believed true; not checked per version. Still open after agent OI; one data point: pydantic-ai 2.80.0 uses the first three (it sets no `error.type` on tool spans).
- (u) Attribute names of the other tracing dialects, used only as "foreign tool span" markers that lower coverage: OpenInference `openinference.span.kind = "TOOL"` and `tool.name`; OpenLLMetry `traceloop.span.kind = "tool"`. A wrong name here can only cost recall, never produce a verdict. Still open after agent OI (no OpenInference or OpenLLMetry package was installed); ingest holds them in the one `MAP` const of `crates/withsay-tier0/src/otel.rs`.
- **RESOLVED 2026-12-11 (agent OI), by a real capture**: `pydantic-ai-slim` 2.80.0 (its default instrumentation format version; the value was not read, and versions 2–4 are deprecated; scope `pydantic-ai` 2.80.0) emits `execute_tool {name}` spans with `gen_ai.operation.name = execute_tool`, `gen_ai.tool.name`, `gen_ai.tool.call.id`, `gen_ai.agent.name`, `gen_ai.conversation.id`, and with `include_content=True` `gen_ai.tool.call.arguments` and `gen_ai.tool.call.result`. Fixture: `spec/conformance/otel/real-pydantic-ai.json`, captured offline with a scripted `FunctionModel` and the in-memory exporter of `opentelemetry-sdk` 1.46.1 by `spec/conformance/otel/capture-pydantic-ai.py`; it converts to the expected two calls (test 36). What it shows:
  - Arguments **and results** arrive as `stringValue` holding serialised JSON. Ingest parses arguments (§14.3) but keeps the result as that string.
  - A failing tool's span has `status.code = 2` with **no** `status.message` and no `error.type`; the text comes only from the span event `exception` (`exception.message`). The error-text precedence of §14.3 needs that event step.
  - `gen_ai.conversation.id` is a generated UUID (one run observed), though the semconv says a new UUID SHOULD NOT be used as a fallback. Two runs concatenated into one document therefore need `context.session`, or ingest returns an error.
  - The capture uses the SDK's in-memory exporter and encodes with `opentelemetry-exporter-otlp-proto-common` 1.46.1 and protobuf `MessageToDict(use_integers_for_enums=True)`, which writes ids as base64. The script rewrites `traceId`, `spanId` and `parentSpanId` to hex, as OTLP/JSON requires, and redacts `exception.stacktrace` because it names local paths. Nothing else is changed.
  - Not checked: the Vercel AI SDK (named in the report) and other instrumentations.
- (u) The OTel-wide deprecation status of span events in favour of log events. Emit uses span events because the maintainer asked for them.

## OTLP/JSON (`opentelemetry-proto` `docs/specification.md`, OTLP 1.12.0), all VERIFIED

- Proto3 JSON mapping with these deviations: `traceId` and `spanId` are **case-insensitive hex strings** (not base64); **enum values MUST be integers** (`"kind": 2`), names MUST NOT be used; object keys are **lowerCamelCase** field names; receivers MUST ignore unknown fields.
- 64-bit integers are encoded as **decimal strings**, and "either numbers or strings are accepted when decoding"; this includes `startTimeUnixNano`, `endTimeUnixNano`, `timeUnixNano` (`fixed64`) and AnyValue `intValue`.
- OTLP/HTTP: POST; default trace path `/v1/traces`; body = `ExportTraceServiceRequest`; "MUST set `Content-Type: application/json`" for JSON; gzip is optional (MAY).
- `trace/v1/trace.proto` @ v1.12.0: `SPAN_KIND_INTERNAL = 1`, `SERVER = 2`, `CLIENT = 3`; `STATUS_CODE_UNSET = 0`, `OK = 1`, `ERROR = 2`; `trace_id` is 16 bytes, `span_id` 8 bytes; `parent_span_id`: "If this is a root span, then this field must be empty"; `Span.Event` = `time_unix_nano` (fixed64), `name`, `attributes`, `dropped_attributes_count`; `Span.dropped_attributes_count` exists (field 10).
- `common/v1/common.proto` @ v1.12.0, `AnyValue` is a `oneof`: `string_value`, `bool_value`, `int_value` (int64), `double_value`, `array_value` (`values[]`), `kvlist_value` (`values[]` of `{key, value}`), `bytes_value`, and `string_value_strindex` (int32; profiling signal only, so ingest treats it as no value). JSON keys are the lowerCamelCase forms (`stringValue` … `kvlistValue`). With no member set "this AnyValue is considered to be 'empty'". `bytesValue` is base64 in JSON: **checked 2026-12-11 (agent OI)** against the reference encoder (protobuf `MessageToDict` of `AnyValue(bytes_value=b"\x00\x01")` gives `{"bytesValue": "AAE="}`), not against a statement in the OTLP spec. Ingest passes the base64 string through unchanged.
- Official example (`examples/trace.json`):
  `{"resourceSpans":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"my.service"}}]},"scopeSpans":[{"scope":{"name":"my.library","version":"1.0.0"},"spans":[{"traceId":"5B8EFFF798038103D269B633813FC60C","spanId":"EEE19B7EC3C1B174","parentSpanId":"EEE19B7EC3C1B173","name":"I'm a server span","startTimeUnixNano":"1544712660000000000","endTimeUnixNano":"1544712661000000000","kind":2,"attributes":[…]}]}]}]}`

## OTLP file exporter (spec `main`, Development), VERIFIED

- JSON Lines: UTF-8, "each line is a valid JSON value", separator `\n`, preferred extension `jsonl`.
- "Only top-level objects, `TracesData`, `MetricsData`, and `LogsData` are supported." A trace line is `{"resourceSpans":[…]}`. "Files must contain exactly one type of data."
