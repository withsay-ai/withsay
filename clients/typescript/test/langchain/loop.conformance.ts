// Test 28, loop level (frameworks.md §11.2): each scenario replayed through a real `createAgent` with the middleware,
// against a real `withsay serve` (one fresh Daemon per run). `npm run test:conformance`; fails without WITHSAY_BIN.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { CAPABILITIES } from 'withsay/langchain';
import { check, Daemon, loadScenarios, RecordingClient } from 'withsay/testing';
import { runScenario } from './scripted.js';

const scenarios = loadScenarios(process.env.WITHSAY_SCENARIOS || undefined, CAPABILITIES);

test('prerequisites: WITHSAY_BIN and spec/conformance/scenarios', () => {
  assert.ok(process.env.WITHSAY_BIN, 'set WITHSAY_BIN to a built withsay binary');
  assert.ok(scenarios.length > 0, 'no scenarios under spec/conformance/scenarios');
});

for (const sc of scenarios) {
  test(sc.id, async () => {
    const daemon = sc.daemon === 'down' ? undefined : await Daemon.start();
    const client = new RecordingClient({ endpoint: daemon?.endpoint ?? '/nonexistent/serve.json' });
    try {
      const out = await runScenario(sc, client);
      if ('strict_raised' in sc.expect) {
        out.strictRaised = (await runScenario(sc, new RecordingClient({ endpoint: '/nonexistent/serve.json' }), { strict: true })).raised;
      }
      await check(sc, out, client);
    } finally {
      await client.close();
      await daemon?.close();
    }
  });
}
