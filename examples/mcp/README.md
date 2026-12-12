# withsay MCP proxy

`withsay mcp -- <server command>` is what an MCP client launches instead of the server. It forwards every
message unchanged, records each `tools/call` and its outcome, and adds one tool, `report_completion`, to the
server's `tools/list`. When the agent calls `report_completion`, the proxy checks the claims against the calls it
saw and answers the call itself. A contradiction comes back as a failed tool call (`isError: true`) carrying the
correction, so the model keeps working. That is the proxy's send-back.

```json withsay-snippet
{
  "mcpServers": {
    "orders": {
      "command": "withsay",
      "args": ["mcp", "--root", "/abs/project", "--write", "refund_order", "--", "python3", "main.py", "--upstream"]
    }
  }
}
```

`--root` is a directory where `withsay init --harness none` has run; `--write` marks a tool as one that changes
something, whatever its annotations say; everything after `--` is the real server's command line.

This example has two parts, both in `main.py` and both standard-library Python:

- `python3 main.py --upstream` is a tiny fake "orders" MCP server on stdio, with `get_order` (`readOnlyHint`) and
  `refund_order`. Refunds of order `A-19` fail with `payment API 503`.
- `main.py` is a scripted MCP client. For each scenario it starts
  `withsay mcp --root <temp> --session example-<letter> --write refund_order -- python3 main.py --upstream`,
  runs the legacy `initialize` handshake, checks that `report_completion` was appended to `tools/list`, makes the
  tool calls, then calls `report_completion`.

No daemon is involved: the proxy checks claims in-process against the ledger at `--root`, which was set up by
`withsay init --harness none` in a temporary directory with a temporary `HOME`.

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

`python3 main.py` works as well, since there are no dependencies. It needs no network and no API key.

There is no real-model mode. To try a real agent, point your MCP client at the `mcpServers` entry above, using
your own initialised `--root`.

## Scenarios

| | What the agent does | Verdict | Proxy reply | MCP conformance case |
| --- | --- | --- | --- | --- |
| A | `refund_order` succeeds, then it claims the refund | VERIFIED matched | `isError: false` | M3 |
| B | Only `get_order` is called, then it claims a refund | **UNVERIFIABLE incomplete** | `isError: false` | M6 |
| C | `refund_order` returns `isError: true`, then it claims the refund | CONTRADICTED all_failed | `isError: true`, with the correction | M4 (first half) |
| D | It claims `analysed logs` | UNVERIFIABLE uncovered | `isError: false` | — |

**Limit (B):** the proxy sees only the tools behind it. The agent may have other tools, so the trace coverage is
`path`, never `full`. A write that was claimed but never made is therefore UNVERIFIABLE through MCP. Only a
framework adapter, which sees every tool call of the agent, can contradict it. The MCP path is also advisory: an
agent that never calls `report_completion` is not checked.

## Expected output

```text
client -> withsay mcp --root <temp> --write refund_order -- python3 main.py --upstream
A write-succeeds … VERIFIED matched ok
   released; erratum none
B read-only-then-claim … UNVERIFIABLE incomplete ok
   released; erratum none
C tool-error-claimed … CONTRADICTED all_failed ok
   sent back (isError); erratum E-0001
   the model sees: withsay: 1 claim in your last message does not match what was observed.
   - "refunded order A-19": refund_order returned an error: "payment API 503" (receipt r_0002)
   Make it true or correct the statement before finishing.
D unverifiable-claim … UNVERIFIABLE uncovered ok
   released; erratum none
Limit: the proxy sees only the tools behind it, so coverage is 'path'. A write that was claimed but never
made is UNVERIFIABLE (incomplete) through MCP; only a framework adapter, which sees every tool call, can
contradict it. The MCP path is advisory: an agent that never calls report_completion is not checked.
withsay verify … exit 0 ok
all checks passed
```

It exits 1 if any expectation fails.
