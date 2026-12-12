# MCP 2026-07-28: verified protocol notes for the withsay stdio proxy

Checked on 2026-12-10. These notes are for `crates/withsay-mcp`, a std-only Rust proxy. It sits
between one MCP client and one upstream MCP server over stdio, witnesses write tool calls and
records receipts.

- **VERIFIED**: stated in the official spec, schema or changelog. The URL is given, and a local copy
  is in `target/mcp-spec/`.
- **OBSERVED (pkg@ver)**: seen on the wire in our own probe. This is one implementation's behaviour,
  not a normative rule. Transcripts are in `target/js-mcp/tr/`.
- **UNVERIFIED**: inferred, or not checked against a primary source.

## Sources and versions

| Source | Pin |
|---|---|
| Spec 2026-07-28 (stable, released 2026-07-28T16:47Z) | GitHub tag `2026-07-28` = commit `5f5440bb26a62e2cf3440b92da5a667efa03b267`, <https://github.com/modelcontextprotocol/modelcontextprotocol/releases/tag/2026-07-28> |
| Schema source of truth | `schema/2026-07-28/schema.ts` at that commit (local: `target/mcp-spec/schema-2026-07-28.ts`, with `LATEST_PROTOCOL_VERSION = "2026-07-28"`) |
| Changelog | <https://modelcontextprotocol.io/specification/2026-07-28/changelog> |
| Blog | <https://blog.modelcontextprotocol.io/posts/2026-07-28/> |
| Tasks extension | `modelcontextprotocol/ext-tasks` tag `v0.2.3` = `cc9aaac1047a9440b07486e38f37060bbebeef4c`. Files: `specification/2026-07-28/tasks.md` and `packages/ext-tasks/schema/v2/schema.ts`. v2 is the 2026-07-28 shape and v1 is the 2025-11-25 shape. |
| Probe packages (npm, installed in `target/js-mcp`, `--ignore-scripts`, `HOME` inside `target/`) | `@modelcontextprotocol/server-everything@2.4.1` (deps `@modelcontextprotocol/server@2.5.0` + `server-legacy@2.5.0`), `@modelcontextprotocol/client@2.5.0`, `@modelcontextprotocol/core@2.5.0`. Also installed but not probed: `@modelcontextprotocol/sdk@1.32.2`, the v1 line, whose `LATEST_PROTOCOL_VERSION` is `2025-11-25` plus a `DRAFT-2026-v1` constant. |

The probe tools are `target/js-mcp/probe.mjs`, which writes raw lines and logs every stdout line, and
`target/js-mcp/tee-server.sh` with `sdk-client*.mjs`, which records a real SDK client byte for byte.

| Transcript | What it covers |
|---|---|
| `tr/a.jsonl` | discover and tools/list |
| `tr/b.jsonl` | the modern era: missing `_meta`, errors, MRTR, progress, cancel, tasks, batch, then `initialize` |
| `tr/c.jsonl` | an MRTR retry |
| `tr/d.jsonl` | the legacy era: server-to-client `elicitation/create`, `ping`, discover after initialize, batch |
| `tr/sdk-legacy-*.log` and `tr/sdk-auto-*.log` | the SDK client in default and `auto` mode |
| `tr/spawns.log` | the two spawns in `auto` mode |

## Headline answers

1. **`initialize` is removed in 2026-07-28.** VERIFIED (changelog major change 2,
   [SEP-2575](https://github.com/modelcontextprotocol/modelcontextprotocol/pull/2575)): "remove the
   `initialize`/`notifications/initialized` handshake. Every request now carries its protocol version
   and client capabilities in `_meta`". The protocol is stateless, so a stdio process is not a session
   (`basic/index` § Statelessness). **However, `initialize` still crosses the wire.** Legacy clients
   send it (2025-06-18 and 2025-11-25), and so do dual-era clients falling back. A dual-era server MAY
   answer it (`basic/versioning` § Backward Compatibility). The proxy must pass it through unchanged.
2. **No batching.** VERIFIED. Batching was removed in 2025-06-18 (2025-06-18 changelog, major change 1,
   PR #416). In 2026-07-28, `JSONRPCMessage = JSONRPCRequest | JSONRPCNotification | JSONRPCResponse`,
   with no array form (`schema.ts`). OBSERVED (server@2.5.0): an array line gets **no response at all**.
   The server logs a ZodError to stderr and stays silent, in both eras.
3. **The default SDK client is still legacy.** OBSERVED (client@2.5.0): `new Client(...)` opens with
   `initialize` and `protocolVersion: "2025-11-25"`. Modern behaviour needs
   `versionNegotiation: { mode: "auto" }` or `versionNegotiation: { mode: { pin: "2026-07-28" } }` (`client-*.d.mts`: "The default is
   `'legacy'`"). Expect both eras in the field for a long time.

## stdio framing

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio>:

- "Each message is a single JSON-RPC request, notification, or response."
- "Messages are delimited by newlines, and **MUST NOT** contain embedded newlines."
- The server may log UTF-8 to `stderr`. The client "**SHOULD NOT** assume `stderr` output indicates
  error conditions".
- "The server **MUST NOT** write anything to its `stdout` that is not a valid MCP message", and the
  client must not write anything else to the server's `stdin`.
- In 2026-07-28 **the client MUST NOT write JSON-RPC responses and the server MUST NOT write JSON-RPC
  requests to stdout**. Server-to-client interaction is carried in `InputRequiredResult` (MRTR). The
  server writes only three things: responses, notifications for an in-flight request (`progress`,
  `message`), and notifications on a `subscriptions/listen` stream, tagged with
  `_meta["io.modelcontextprotocol/subscriptionId"]`.
- Legacy (2025-11-25 `basic/transports` § stdio) has the same framing, but **requests and responses
  flow in both directions**. OBSERVED (server@2.5.0, legacy era): the server sent
  `{"method":"elicitation/create","jsonrpc":"2.0","id":0,...}` on stdout. Its id `0` was the
  **same id** the client had used for `initialize`. Ids collide across directions.
- Shutdown: the client closes the server's stdin, waits, then escalates to SIGTERM and SIGKILL. Servers
  SHOULD exit on stdin EOF. If the server dies, the client SHOULD restart it, and in-flight requests
  are lost because the protocol is stateless.
- Request ids are a string or an integer and never `null`. An id must be unique among the sender's
  *outstanding* requests only, so ids can be reused after a response (`basic/index` § Requests).
  OBSERVED: real traffic mixes types, for example `"server-discover-probe-1"` then `0`, `1`.
- OBSERVED: key order is arbitrary. Server responses start with `{"result":...` and put `jsonrpc` and
  `id` last.

## Statelessness, per-request `_meta`, version negotiation

VERIFIED, `basic/index` § `_meta` and <https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning>:

| `params._meta` key | Required | Notes |
|---|---|---|
| `io.modelcontextprotocol/protocolVersion` | **yes**, every request | e.g. `"2026-07-28"` |
| `io.modelcontextprotocol/clientCapabilities` | **yes**, every request | `ClientCapabilities`; `{}` is valid |
| `io.modelcontextprotocol/clientInfo` | SHOULD | `{name, version}`, display only, not for security |
| `io.modelcontextprotocol/logLevel` | no | replaces `logging/setLevel`. Without it the server MUST NOT emit `notifications/message` |
| `progressToken` | no | opts into progress |
| `traceparent` / `tracestate` / `baggage` | no | W3C trace context |
| result `_meta["io.modelcontextprotocol/serverInfo"]` | SHOULD, on every result | server identity |

- A missing required field is answered with `-32602` (Invalid params). VERIFIED. OBSERVED
  (server@2.5.0): `{"jsonrpc":"2.0","id":2,"error":{"code":-32602,"message":"Request is missing the
  required _meta envelope for protocol revision 2026-07-28 (...)"}}`.
- If the server needs a capability the client did not declare, it returns `-32021`
  `MissingRequiredClientCapability` with `data.requiredCapabilities`. VERIFIED and OBSERVED.
- An unsupported version gets `-32022` `UnsupportedProtocolVersion`, listing `data.supported`. The
  client retries with a mutual version. VERIFIED:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "error": {
    "code": -32022,
    "message": "Unsupported protocol version",
    "data": {
      "supported": ["2026-07-28", "2025-11-25"],
      "requested": "1900-01-01"
    }
  }
}
```

- `server/discover` is **MUST implement** for servers and optional for clients. VERIFIED. Request
  (schema example, verbatim):

```json
{
  "jsonrpc": "2.0",
  "id": "discover-1",
  "method": "server/discover",
  "params": {
    "_meta": {
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientInfo": { "name": "ExampleClient", "version": "1.0.0" },
      "io.modelcontextprotocol/clientCapabilities": {}
    }
  }
}
```

```json
{
  "jsonrpc": "2.0",
  "id": "discover-1",
  "result": {
    "resultType": "complete",
    "supportedVersions": ["2026-07-28"],
    "capabilities": { "tools": {}, "resources": {} },
    "_meta": { "io.modelcontextprotocol/serverInfo": { "name": "ExampleServer", "version": "1.0.0" } },
    "ttlMs": 3600000,
    "cacheScope": "public"
  }
}
```

- Every result carries `resultType`: `"complete"`, `"input_required"`, or an extension value such as
  `"task"`. Clients MUST treat an **absent** `resultType` as `"complete"`, because legacy servers omit
  it. A value the client does not recognise "**MUST** be considered invalid" (a client rule; a proxy
  forwards it anyway). VERIFIED (`basic/index` § ResultType).
- Removed in 2026-07-28: `ping`, `logging/setLevel`, `notifications/roots/list_changed`,
  `resources/subscribe` and `resources/unsubscribe` (replaced by `subscriptions/listen`),
  `notifications/elicitation/complete`, and server-to-client requests. Error codes `-32002`
  (resource not found, now `-32602`) and `-32042` must not be emitted. VERIFIED (changelog; the
  `-32002`/`-32042` rule is from `basic/index` § Error Codes).
  OBSERVED: a modern-era `ping` gets `-32601`.
- Error code partition: `-32020..-32099` is reserved for the spec. `-32020` is HeaderMismatch,
  `-32021` MissingRequiredClientCapability, `-32022` UnsupportedProtocolVersion. VERIFIED.

## Backward compatibility with 2025-06-18 and 2025-11-25

VERIFIED, `basic/versioning` § Backward Compatibility and `transports/stdio` § Backward Compatibility:

- "Legacy" means an `initialize` handshake (2025-11-25 and earlier). "Modern" means per-request
  `_meta`. A dual-era server picks per opening message: an `initialize` request selects legacy
  semantics "scoped to the stdio process", while modern `_meta` requests are served statelessly. A
  dual-era server MAY serve both eras on the same process.
- A dual-era client on stdio **probes with `server/discover`** before anything else:
  - a `DiscoverResult` or a recognised modern error means the server is modern;
  - **any other error, or no response within a timeout**, means legacy, so it falls back to
    `initialize`.

  The fallback "**MUST NOT** be keyed to one specific error code".
- Legacy client to modern-only server fails, with no fall-forward. The server SHOULD name its
  supported versions in the error to `initialize`.
- OBSERVED (server@2.5.0, which is dual-era):
  - It **commits a stdio process to the first era it sees.** After modern requests, `initialize`
    returned `{"code":-32022,"message":"Unsupported protocol version: 2025-11-25","data":{"supported":["2026-07-28"],"requested":"2025-11-25"}}`.
  - After `initialize`, `server/discover` returned `-32601`.
  - Legacy `tools/list` exposed 18 tools and modern exposed 23, because some tools exist in only one
    era.
- OBSERVED (client@2.5.0, `mode: "auto"`): the SDK **spawns the server command twice**. The first,
  short-lived process receives only the `server/discover` probe (id `"server-discover-probe-1"`). The
  real process then starts. Our `tee-server.sh` logged two spawns. The SDK docs confirm this: "the probe
  runs on a short-lived sibling process spawned from the same parameters". A proxy used as the server
  command therefore starts, and starts its upstream, twice per connect.

Legacy wire shapes the proxy will still see. These are OBSERVED from client@2.5.0 in default mode,
with the same fields as the 2025-11-25 lifecycle page. The client's key order is reordered here; the
SDK actually writes `method` first and `jsonrpc`/`id` last.

```json
{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"probe-client","version":"0.0.0"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":{"message":"sdk"}}}
{"result":{"content":[{"type":"text","text":"Echo: sdk"}]},"jsonrpc":"2.0","id":2}
```

Legacy `tools/call` results have no `resultType` and no `_meta` envelope.

## Messages the proxy must pass through unchanged

All of the following, in both directions. The proxy only observes them.

| Direction | Modern (2026-07-28) | Legacy (2025-06-18 / 2025-11-25) |
|---|---|---|
| client to server, requests | `server/discover`, `tools/list`, `tools/call`, `resources/*`, `prompts/*`, `completion/complete`, `subscriptions/listen`, `tasks/get`, `tasks/update`, `tasks/cancel`, unknown methods | `initialize`, `ping`, `logging/setLevel`, `resources/subscribe`/`unsubscribe`, `tools/*`, `resources/*`, `prompts/*`, `completion/complete`. 2025-11-25 only: `tasks/get`, `tasks/result`, `tasks/list`, `tasks/cancel` |
| client to server, notifications | `notifications/cancelled` (stdio only) | `notifications/initialized`, `notifications/cancelled`, `notifications/progress`, `notifications/roots/list_changed` |
| client to server, responses | none (MUST NOT) | responses to server requests |
| server to client, responses | results and errors, including **errors with no `id`** (malformed input) | same |
| server to client, notifications | `notifications/progress`, `notifications/message`, `notifications/subscriptions/acknowledged`, `notifications/*/list_changed`, `notifications/resources/updated`, `notifications/tasks`, and `notifications/cancelled`, which the server sends **only** to tear down a `subscriptions/listen` | `notifications/progress`, `notifications/message`, `notifications/cancelled`, `notifications/*/list_changed`, `notifications/resources/updated`, `notifications/elicitation/complete`, and `notifications/tasks/status` (2025-11-25) |
| server to client, requests | none (MUST NOT) | `elicitation/create`, `sampling/createMessage`, `roots/list`, `ping` |

Sources for the legacy column:
- The 2026-07-28 changelog lists what it *removed*: `ping`, `logging/setLevel`,
  `notifications/roots/list_changed`, `resources/subscribe` and `resources/unsubscribe`,
  server-initiated `roots/list`, `sampling/createMessage` and `elicitation/create`,
  `tasks/result`, `tasks/list`, and `notifications/elicitation/complete`.
- `target/mcp-spec/legacy_2025-11-25_tasks.md`.
- Our legacy-era probe. VERIFIED: legacy cancellation is bidirectional. The 2025-11-25
  `basic/utilities/cancellation` page says "Either side can send a cancellation notification".
- The exact legacy method list is not exhaustive. Unknown methods pass through anyway.

## Cancellation

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/cancellation>:
- On stdio, the client **MUST** send `notifications/cancelled` with the request id. On Streamable
  HTTP, closing the response stream is the cancellation.
- The server SHOULD stop and SHOULD NOT respond. The server MAY ignore the notification (unknown id,
  already done), and the client SHOULD ignore a late response.
- The race is explicit: a response may already be in flight.

```json
{
  "jsonrpc": "2.0",
  "method": "notifications/cancelled",
  "params": { "requestId": "123", "reason": "User requested cancellation" }
}
```

OBSERVED (server@2.5.0): after we cancelled id 8 mid-run, progress stopped and **no response was ever
sent** for id 8.

## Progress

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/progress>.
`progressToken` (a string or integer, unique among active requests) goes in the request's
`params._meta`. The server MAY send notifications. `progress` MUST increase, and `total` and
`message` are optional. Progress is request-scoped: it rides the same channel on stdio, never the
`subscriptions/listen` stream.

OBSERVED (server@2.5.0). The spec page's own example omits the required `_meta` envelope; this one
has it:

```json
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"trigger-long-running-operation","arguments":{"duration":3,"steps":6},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"probe","version":"0"},"io.modelcontextprotocol/clientCapabilities":{},"progressToken":"p8"}}}
{"jsonrpc":"2.0","method":"notifications/progress","params":{"progress":1,"total":6,"progressToken":"p8"}}
```

## tools/list and tools/call

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/server/tools> and `schema.ts`.
**Note:** the examples on the tools, MRTR and progress pages omit the required `_meta`. Fixtures built
from them verbatim get `-32602` from a real modern server.

`tools/list` result (verbatim from the spec, icons trimmed):

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "resultType": "complete",
    "tools": [
      {
        "name": "get_weather",
        "title": "Weather Information Provider",
        "description": "Get current weather information for a location",
        "inputSchema": {
          "type": "object",
          "properties": { "location": { "type": "string", "description": "City name or zip code" } },
          "required": ["location"]
        }
      }
    ],
    "nextCursor": "next-page-cursor",
    "ttlMs": 300000,
    "cacheScope": "public"
  }
}
```

- The list is paginated (`cursor` / `nextCursor`). It is cacheable: `ttlMs` and `cacheScope` are
  required in 2026-07-28. It "MUST NOT vary per-connection" but MAY vary by authorization. The order
  SHOULD be deterministic. VERIFIED.
- `Tool` fields in 2026-07-28 are `name`, `title?`, `description?`, `icons?`, `inputSchema`
  (`type: "object"`), `outputSchema?`, `annotations?` and `_meta?`. There is **no `execution` /
  `taskSupport`**; that existed only in 2025-11-25. VERIFIED (`schema.ts`).

`tools/call` request (the schema example, so it includes `_meta`):

```json
{
  "jsonrpc": "2.0",
  "id": "call-tool-example",
  "method": "tools/call",
  "params": {
    "_meta": {
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientInfo": { "name": "ExampleClient", "version": "1.0.0" },
      "io.modelcontextprotocol/clientCapabilities": {}
    },
    "name": "get_weather",
    "arguments": { "location": "New York" }
  }
}
```

`CallToolRequestParams` = `{ _meta, name, arguments?, inputResponses?, requestState? }`.
`CallToolResultResponse.result` is `InputRequiredResult | CallToolResult`, plus `CreateTaskResult`
when the Tasks extension is used. VERIFIED.

`CallToolResult` = `{ resultType, content: ContentBlock[], structuredContent?: any JSON value,
isError?: boolean (default false), _meta? }`. VERIFIED.
- `ContentBlock` is one of `text`, `image` (base64 `data` + `mimeType`), `audio`, `resource_link`
  (`uri`, `name`, …), or `resource` (embedded `{uri, mimeType, text|blob}`). Each block may carry
  `annotations` (`audience`, `priority`, `lastModified`).
- `structuredContent` may be **any** JSON value in 2026-07-28; it was object-only before (SEP-2106).
  A tool that returns it SHOULD also return the serialized JSON as a text block.
- There are **two error channels**:
  - a tool execution failure is a *result* with `isError: true`;
  - an unknown tool, a malformed request or a server fault is a JSON-RPC `error`.

```json
{"jsonrpc":"2.0","id":4,"result":{"resultType":"complete","content":[{"type":"text","text":"Invalid departure date: must be in the future. Current date is 08/08/2025."}],"isError":true}}
{"jsonrpc":"2.0","id":3,"error":{"code":-32602,"message":"Unknown tool: invalid_tool_name"}}
```

OBSERVED (server@2.5.0, `_meta.serverInfo` trimmed):

```json
{"result":{"content":[{"type":"text","text":"{\"temperature\":33,\"conditions\":\"Cloudy\",\"humidity\":82}"}],"structuredContent":{"temperature":33,"conditions":"Cloudy","humidity":82},"resultType":"complete","_meta":{"io.modelcontextprotocol/serverInfo":{"name":"mcp-servers/everything","version":"2.4.1"}}},"jsonrpc":"2.0","id":3}
{"jsonrpc":"2.0","id":4,"error":{"code":-32602,"message":"Tool no-such-tool not found"}}
```

## Tool annotations (write classification)

VERIFIED, `schema.ts` `ToolAnnotations`. "All properties in `ToolAnnotations` are **hints**". Clients
"should never make tool use decisions based on `ToolAnnotations` received from untrusted servers".

| Hint | Default | Meaning |
|---|---|---|
| `readOnlyHint` | **false** | true means the tool does not modify its environment |
| `destructiveHint` | **true** | only meaningful when `readOnlyHint == false`. False means additive only |
| `idempotentHint` | false | only meaningful when `readOnlyHint == false` |
| `openWorldHint` | **true** | true means it interacts with external entities |
| `title` | none | display only |

The proxy uses this rule: **a tool is a write unless `annotations.readOnlyHint === true`**. That
covers a missing `annotations`, a missing hint, and a tool the proxy never saw in `tools/list`. The
rule follows the spec defaults. `destructiveHint`, `idempotentHint` and `openWorldHint` only
sub-classify writes, for example for receipt severity. Because hints are untrusted, user config should
be able to override per tool name. OBSERVED (server-everything@2.4.1): annotations are present on
every tool.
- `readOnlyHint: true`: `echo`, all `get-*`, `trigger-list-changed`, `trigger-log-messages`,
  `trigger-long-running-operation` and `trigger-resource-update`.
- `readOnlyHint: false`: `gzip-file-as-resource`, `trigger-elicitation-request`,
  `trigger-multi-step-elicitation`, `trigger-url-elicitation`, `trigger-sampling-request*`,
  `trigger-elicitation-request-async`, `simulate-research-query` and `trigger-event`.

All of them have `destructiveHint: false`. The tool names show that the hints are self-declared.

## Multi Round-Trip Requests (MRTR)

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/mrtr>:
- This replaces server-to-client requests. It is allowed only on `tools/call`, `prompts/get` and
  `resources/read`.
- The server answers with `resultType: "input_required"`. The answer carries `inputRequests`, a map
  from key to `elicitation/create`, `sampling/createMessage` or `roots/list`, and/or `requestState`,
  an opaque string. At least one of the two is present.
- The client **retries the original request with a NEW JSON-RPC id**, adding `inputResponses` (same
  keys) and echoing `requestState` exactly. It must omit `requestState` if none was given.
- The server MUST NOT request input for a capability the client did not declare.
- The server MAY return `input_required` again, and must not assume the client will retry. Each
  round trip is an independent request.

Spec retry example (`server/tools`, `_meta` omitted on that page):

```json
{
  "jsonrpc": "2.0",
  "id": 3,
  "method": "tools/call",
  "params": {
    "name": "get_weather",
    "arguments": { "location": "New York" },
    "inputResponses": { "github_login": { "action": "accept", "content": { "name": "octocat" } } },
    "requestState": "eyJsb2NhdGlvbiI6Ik5ldyBZb3JrIn0..."
  }
}
```

OBSERVED (server@2.5.0):
- Without `elicitation` in `clientCapabilities`, the server returned `-32021` with
  `data.requiredCapabilities: {"elicitation":{"form":{}}}`.
- With `"elicitation":{"form":{}}`, id 1 returned `{"resultType":"input_required","inputRequests":{"form":{"method":"elicitation/create","params":{...}}}}`,
  with no `requestState`.
- Id 2 retried with `"inputResponses":{"form":{"action":"accept","content":{"name":"Probe"}}}` and got
  `resultType: "complete"`.
- Sending `requestState: null` when none was issued got `-32602 "Invalid or expired requestState"`.

**What the proxy does:** an `input_required` result is **not** an outcome. The witnessed write is
still pending, and the outcome arrives on a *different* request id. The proxy must never touch
`requestState` or `inputResponses`.

Linking the retry to the pending receipt is a **design choice; the spec defines no link**. Try these
keys in order:
1. the exact `requestState` string echoed in the retry's params;
2. otherwise, the retry's `inputResponses` key set equal to the pending `inputRequests` key set, plus
   the same `method` and `params.name`;
3. otherwise, the same `method`, `params.name` and canonical `arguments`.

Two identical calls running in parallel can still be ambiguous. Record that as
`mrtr-link-ambiguous` and do not guess. An `input_required` that is never retried is a legitimate
end state, `abandoned-input-required`.

## Tasks extension (`io.modelcontextprotocol/tasks`)

VERIFIED, ext-tasks `v0.2.3` `specification/2026-07-28/tasks.md` and `schema/v2/schema.ts`, and the
changelog (major change 6, SEP-2663):
- Tasks are opt-in. The client puts `"extensions":{"io.modelcontextprotocol/tasks":{}}` in
  `clientCapabilities`, and the server advertises the same in `server/discover`.
- They currently apply **only to `tools/call`**. The server decides per request.
- The server returns `CreateTaskResult`, which is flat `Result & Task` with `resultType: "task"`:
  `taskId`, `status` (`working|input_required|completed|failed|cancelled`), `statusMessage?`,
  `createdAt`, `lastUpdatedAt`, `ttlMs` (a number or null) and `pollIntervalMs?`.
- `tasks/get {taskId}` returns `resultType: "complete"` and the task state. When `completed`, its
  `result` holds the original `CallToolResult`. When `failed`, its `error` holds a JSON-RPC error.
- When `input_required`, the task carries `inputRequests`, answered with
  `tasks/update {taskId, inputResponses}`.
- `tasks/cancel {taskId}` is cooperative. `notifications/tasks` carries the full task state through
  `subscriptions/listen`.
- `tasks/result` and `tasks/list` from 2025-11-25 are removed.

The **legacy 2025-11-25 tasks** shape (VERIFIED, `target/mcp-spec/legacy_2025-11-25_tasks.md`) is
different, and the proxy must handle it too:
- The client opts in per request with `params.task: {"ttl":60000}`.
- The result is nested and has **no `resultType`**:
  `{"result":{"task":{"taskId":"…","status":"working",…,"ttl":60000,"pollInterval":5000}}}`.
- The outcome comes from the `tasks/result {taskId}` response, which is the plain `CallToolResult`
  with `_meta["io.modelcontextprotocol/related-task"].taskId`.
- Status changes arrive in `notifications/tasks/status`.
- Tools declare `execution.taskSupport` in `tools/list`.

```json
{"jsonrpc":"2.0","id":1,"result":{"resultType":"task","taskId":"786512e2-9e0d-44bd-8f29-789f320fe840","status":"working","statusMessage":"The operation is now in progress.","createdAt":"2025-11-25T10:30:00Z","lastUpdatedAt":"2025-11-25T10:40:00Z","ttlMs":60000,"pollIntervalMs":5000}}
```

OBSERVED (server@2.5.0, `simulate-research-query`):
- `tools/call` returned `{"content":[],"resultType":"task","taskId":"e2f7…","status":"working",...}`.
  Note the extra empty `content`.
- `tasks/get` returned `{"taskId":"e2f7…","status":"completed",…,"result":{"content":[{"type":"text","text":"# Research Report: otters…"}]},"resultType":"complete"}`.
  The inner `result` has **no** `resultType`.

**What the proxy does:** a `task` result means "accepted, outcome later". The proxy keeps
`taskId -> pending receipt` and closes the receipt when it sees a terminal `tasks/get` response or
`notifications/tasks` for that `taskId`. A `completed` task's `result.isError` still applies. A client
may poll from another process, or never poll, so a receipt can legitimately end as `task-pending`.

## Streamable HTTP (for later)

VERIFIED, <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http>:
- Every message is a POST of a single request or notification.
- `Accept: application/json, text/event-stream` is required. The response is `application/json` or
  an SSE stream. A notification gets `202`.
- Required headers:
  - `MCP-Protocol-Version`, which must equal `_meta` protocolVersion;
  - `Mcp-Method` on every request;
  - `Mcp-Name`, set from `params.name` or `params.uri`, on `tools/call`, `resources/read` and
    `prompts/get`, and from `params.taskId` on `tasks/*` (ext-tasks).
- `Mcp-Param-{Name}` comes from `x-mcp-header` schema properties. Non-ASCII values use the
  `=?base64?…?=` form.
- A header/body mismatch is answered with `400` + `-32020`. Unsupported version: `400` + `-32022`.
  Unknown method: `404` + `-32601`.
- No `Mcp-Session-Id`, no GET stream, no `Last-Event-ID` resumability.
- Closing the SSE stream is the cancellation.

The blog's HTTP example omits the required `protocolVersion` and `clientCapabilities` `_meta` keys.
The spec wins.

## What a transparent stdio proxy must do

Derived from the VERIFIED rules above. The OBSERVED facts are the edge cases we hit.

1. **Forward bytes, not re-serialized JSON.** Read one `\n`-terminated line, parse a *copy* to
   observe it, and write the **original bytes** plus `\n` to the other side. Flush after every line.
   Never reorder lines within a direction. Parsing failures, including array (batch) lines and invalid
   JSON, are still forwarded untouched and are not receipted. Do not "fix" them: the upstream decides,
   for example by staying silent.
2. **Never originate or answer protocol messages.** Do not answer `server/discover`, `initialize` or
   `ping` yourself, and do not delay them. A dual-era client's stdio legacy detection *depends on*
   the upstream's real error or its silence and timeout. The proxy also must not inject `_meta`.
3. **Pass stderr through.** Upstream stderr goes to proxy stderr. The proxy's own logs go to stderr or
   a file, **never stdout**.
4. **Lifecycle.** When the client closes stdin, close the upstream's stdin, wait, then kill. When the
   upstream exits, flush and exit with the same status. Expect to be **spawned twice per connect**:
   the SDK's `auto` mode makes a short-lived probe process that sees only `server/discover` before
   EOF. Each instance spawns its own upstream and writes its own receipts.
5. **Classify by shape, not era.**
   - A request has `method` and `id`. A notification has `method` and no `id`. A response has
     `result` or `error` and no `method`.
   - All three can appear in either direction.
   - The era is informational only: record `_meta` protocolVersion if it is present, else
     `initialize`'s `params.protocolVersion`.
   - A request without the `_meta` key is **not** necessarily legacy. It may be a malformed modern
     request: OBSERVED, it got `-32602`.
   - No rule below depends on the era.
6. **Track pending requests by (direction, id).** Ids are strings or numbers, so compare them as raw
   JSON values (`1` is not `"1"`). Ids repeat across directions: OBSERVED, server request id `0` while
   client request `0` had been used. Ids are reused after completion. Legacy servers send requests and
   legacy clients send responses, so both directions need a pending map.
7. **Witness writes on `tools/call`.** Classify the tool as a write unless the latest `tools/list`
   seen says `annotations.readOnlyHint === true`. The proxy may never see `tools/list`, because the
   client may cache it (`ttlMs`) or paginate past what we saw, so unknown tools count as writes. A user
   override list beats the untrusted hints.
8. **Map responses to outcomes.**
   - `error` with `-32601`, `-32602`, `-32021` or `-32022` is `rejected-not-run`. This is spec intent
     (validation, capability and version failures precede execution), not a guarantee. **Any other
     error code** is `error-outcome-unknown`, because a server fault mid-write also returns a JSON-RPC
     error.
   - `result` containing a `task` object, the **legacy 2025-11-25 task** case with no `resultType`,
     is pending on `result.task.taskId`. Close it from the `tasks/result` response (match on
     `_meta["io.modelcontextprotocol/related-task"].taskId` or on the `tasks/result` request's
     `params.taskId`), or from a terminal `tasks/get` / `notifications/tasks/status`. Check this case
     **before** the absent-`resultType` rule.
   - `result` with `resultType` absent or `"complete"` is done. `isError: true` means the tool ran and
     failed; otherwise it succeeded.
   - `"input_required"` means still pending. Link the retry, which has a new id, as described in the
     MRTR section.
   - `"task"` (modern) means pending on `result.taskId`. Close it from a terminal `tasks/get` or
     `notifications/tasks`.
   - Any other `resultType` is forwarded unchanged and recorded as `unknown-result-type`.
9. **Cancellation means outcome unknown.** On a client `notifications/cancelled` for a pending write,
   mark it `cancelled-outcome-unknown`. If a late response still arrives, forward it and update the
   receipt. The client is the one that ignores it. A server `notifications/cancelled` only ends a
   `subscriptions/listen`; it is never a tool outcome.
10. **Pass-through only.** Progress, `notifications/message`, subscription notifications, `_meta`,
    `requestState`, `inputResponses`, unknown methods and unknown fields are forwarded verbatim, and
    the proxy keeps no state about them beyond the receipt correlation above.
11. **Errors without an id.** An error response with no `id` (malformed input) cannot be correlated.
    Forward it and log it.
12. **Upstream death.** Any still-pending witnessed write becomes `lost-outcome-unknown`. The
    protocol says in-flight requests are simply lost.

## Pinned ranges

- Spec: `2026-07-28` (`5f5440bb`). Legacy peers: `2025-06-18` and `2025-11-25`.
- Tasks: ext-tasks `v0.2.3`, schema v2.
- Probe: `server-everything@2.4.1`, `@modelcontextprotocol/{server,client,core}@2.5.0`.

Not checked:
- `notifications/tasks` and `subscriptions/listen` on the wire;
- a non-SDK server;
- the filesystem reference server.
