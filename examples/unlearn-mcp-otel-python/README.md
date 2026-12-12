# withsay unlearn + MCP and OpenTelemetry

An MCP server still returns a retired offer, and an OpenTelemetry export written earlier quotes it. This example shows
what `withsay mcp --withhold` can replace, and what `withsay unlearn` only finds and reports.

**Withsay changes no model, and cannot change model weights.** `--withhold` puts a placeholder over the subject in a text
result of `tools/call` on its way to the client; it does not touch the server behind it. The client here is scripted and
the example says so in its output.

```json withsay-snippet
{
  "mcpServers": {
    "orders": {
      "command": "withsay",
      "args": ["mcp", "--root", "/abs/project", "--withhold", "--otel-file", "/abs/project/otel.jsonl", "--", "python3", "server.py"]
    }
  }
}
```

`--root` is a directory where `withsay init` has run and a withholding was applied (`withsay unlearn apply`, or
`withsay.unlearn.apply` through a daemon). The proxy asks that ledger's active withholdings about each text result,
so the flag does nothing until there is one, and stops doing anything when it is restored. Everything after `--` is the real
server's command line.

This example has two parts, both in `main.py`:

- `python3 main.py --upstream` is a tiny fake "orders" MCP server on stdio. Its `read_account` and `search_docs` tools
  return a record that holds the subject: the system of record. Withsay has no channel on it.
- `main.py` is the scripted client. It runs `withsay serve --otel-file otel.jsonl` in a temporary root with a temporary
  `HOME`, plans and applies a withholding through the Python library, and starts several `withsay mcp` sessions in front of
  the fake server, with and without `--withhold`.

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

It needs no network and no API key. It exits 0 when every line ends in `ok`, 1 if any check fails, and 2 if there is no
binary or `WITHSAY_SERVE` is set (it edits a file under its own daemon's root).

## Expected output

```
withsay serve --otel-file at a temp root; client: scripted (offline)
Withsay changes no model. A withholding acts on the channels listed below and on nothing else.
Withsay acts at the application layer: it cannot change model weights, and the client here is scripted.
A plan … acts on file:notes/globex.md; found and not acted on: ledger:receipts, log:otel.jsonl; 12 things never reached; P-ec607d58 ok
   found, not reached: ledger:receipts: 1 stored excerpts hold a marker; the ledger is never edited (export --redact drops excerpts)
   found, not reached: log:otel.jsonl: logs and traces written before the withholding are not edited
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
   otel.jsonl is an OTLP/JSON export of 1 span(s); it quotes the subject in: withsay.claim.excerpt
   the record behind the MCP server still holds the subject (True); the plan cannot reach it
B apply … W-0001 applied, 1 acted: the note; otel.jsonl sha256 unchanged: True ok
C next run … --withhold: 'Globex account: the [withheld W-0001] applies at renewal. Support tier gold.'; the same call without it: the subject is shown (True) ok
D answer repeats it … isError True; the model sees: 'This answer repeats content the operator withheld (W-0001). Rewrite it without that content.' ok
   withsay cannot change what the model remembers: the reply is only sent back at the application layer
E verify … file:notes/globex.md, mcp:orders-withheld: not_observed, control found; status needs_attention ok
   the status is needs_attention, not not_observed: otel.jsonl and the ledger hold the subject and were not reached; 3 guard sightings since apply (C's tool results, D's answer)
   not observed on the tested routes; this does not show the source is gone
F planted copy … route not given: needs_attention, listed as unobserved: retrieval:mcp:orders-direct; route given: found on mcp:orders-direct ok
G restore … restored; the note is byte-identical: True; --withhold shows the subject again: True ok
   otel.jsonl was found, never edited: its bytes from before the withholding are still its first bytes: True
H withsay verify … exit 0; vault at WITHSAY_HOME/vault, outside the repository: True ok
every line ok
```

The plan id (`P-…`) differs on every run: it depends on the salt of that run's daemon.

| | Step | What happens |
| --- | --- | --- |
| (before) | A session through `withsay mcp --otel-file otel.jsonl` reads the record and reports a sentence that quotes the subject | The export and the ledger now quote it: each verdict's `withsay.claim.excerpt` carries the sentence. |
| A | `plan` over the note | The note is the one channel withsay can edit. The export is reported as a `log` channel and the ledger's stored excerpt as a `ledger` channel: found, not reached. Twelve `never` lines are printed. |
| B | `apply` | The daemon edits the note. The new receipts hold no subject text, and the export's bytes are unchanged. |
| C | The same tool call through `--withhold`, and through a proxy without it | With the flag the client reads `[withheld W-0001]`; without it the fake server's record, with the subject, comes back. The system of record is not a channel: withhold it there. |
| D | A `report_completion` whose sentence repeats the subject | The proxy answers `isError: true` with the fixed sentence naming `W-0001`; the match is never quoted. See the limit below. |
| E | `verify` with two routes (the note's bytes, a search through the withholding proxy) and a control fact | Both routes are `not_observed` and the control is found on the same route. The status is `needs_attention`, not `not_observed`, because a channel that holds the subject (the export, the ledger) was not reached (a guard sighting since the last verify would also make it `needs_attention`). |
| F | A second route to the same record, through a proxy without `--withhold` | Named in `unobserved`, it is listed; given as a route, the result is `found`. |
| G | `restore` | The note is byte-identical, `--withhold` stops replacing, and the export is still the same bytes plus what was appended since. |
| H | `withsay verify` and the vault path | The ledger verifies; the vault is under `WITHSAY_HOME`, not under the repository root. |

## Limits

1. `--withhold` replaces text in a `tools/call` result. A resource or prompt the client fetches, a tool of a server that
   is not behind the proxy, and binary or image parts are not reached.
2. The proxy hands the sentences of a `report_completion` call to the guard only when it was started with `--source`
   (D does that with a one-line calendar). Without `--source`, the claims are checked against the tool calls as before and
   their sentences are not scanned for withheld content.
3. An `--otel-file` is a `log` channel: scanned for the marker, never edited, and a plan lists it as found, not
   reached. A posted `--otel-endpoint` is not read at all. `export --redact` drops the ledger's stored excerpts when
   the ledger is shared.
4. The guard matches the marker words, not meaning: a paraphrase, another language or a split marker is not found.
5. Not observed on the tested routes does not show the subject is absent from other routes, from provider-side copies,
   or from the model's weights.
