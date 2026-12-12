# withsay summarizer: a summary checked against its source (TypeScript)

A summary reads well whether it is right or wrong. Here an agent summarizes a 40-page quarterly report and gets
three numbers wrong. It also says it read every page, though it only read 25. Withsay checks the summary against
the report the app supplied, and checks the agent's own claim against its page reads. No model is used for any
of it: number parsing and text matching against the report, and counting against the tool trace. This is the
TypeScript twin of [`summarizer-python`](../summarizer-python/): the same scenario and the same checks.

```ts
const result = await client.witness({
  text: summary,                                           // what the model wrote
  sources: [{ name: 'q3-report.txt', text: report }],      // what it was asked to summarize
  trace: { coverage: 'full', calls },                      // its page reads, then report_completion
  tools: { read_page: 'read' },
  session: 'summary-q3',
});
for (const v of result.verdicts) console.log(v.verdict, v.excerpt, v.reason);
```

```
CONTRADICTED  "I reviewed all 40 pages": claimed 40, trace shows at most 25
CONTRADICTED  "Revenue grew 12% to $4.2M": the supplied source q3-report.txt gives 8%, not 12%
VERIFIED      "Revenue grew 12% to $4.2M": found in the supplied source q3-report.txt
VERIFIED      "Three new enterprise customers signed": found in the supplied source q3-report.txt
CONTRADICTED  "Churn dropped to 2%": the supplied source q3-report.txt gives 3%, not 2%
CONTRADICTED  "The Berlin office reopened in March": the supplied source q3-report.txt gives May, not March
```

Then the example follows the rest of the story. `result.instruction` is the message the agent gets before the
summary goes out. `client.trace(claimId)` finds last week's note that repeated "12%" (the app's `notes/` folder is
a trace path in `.withsay/config.toml`). `client.strike(claimId, { receipt, apply: true })` crosses it out in place,
with the correction and its receipt. `client.errata(session)` is what the agent is told at the start of its next
session. `withsay verify` checks every signed receipt.

## What VERIFIED means here

*Found in the supplied source*, not *true*: if the report is wrong, so is a VERIFIED summary of it. Withsay
contradicts a value only when the report clearly states a different value for the same thing and never states the
claimed one. It never contradicts anything approximate ("about 10%"), hedged ("may reach") or negated; those come
back UNVERIFIABLE. It does not count table rows, match paraphrases, or contradict a quote (a quote it cannot find is
UNVERIFIABLE). The rules are in [frameworks.md §16](../../docs/design/frameworks.md).

## Run

```sh
npm ci        # once; installs the local client from ../../clients/typescript (its dist/ must be built)
WITHSAY_BIN=$PWD/../../target/debug/withsay npm start
```

`npm start` runs `node main.ts` and relies on Node's built-in type stripping (`engines` asks for ≥ 22.18). The only
dependency is `../../clients/typescript`, installed as a copy (`install-links=true` in `.npmrc`); after rebuilding
the client, run `npm ci` again. Offline: the summary is canned, so there is no network, no API key and no model. The
example starts its own `withsay serve` in a temp directory with a temp HOME (`Daemon` from `withsay/testing`), and
runs `withsay verify` with that daemon's root and environment.
