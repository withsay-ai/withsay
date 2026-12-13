// Leftover of the framework review (frameworks.md §21.3): `decide` compares ids byte for byte, the daemon does not.
// The call of the authorised id returned "open"; a later call of a look-alike id returned "cancelled".
import assert from 'node:assert/strict';
import { after, before, describe, test } from 'node:test';
import { Client, decide, Intent, TraceRecorder, type Contracts, type Decision } from 'withsay';
import { Daemon } from 'withsay/testing';
import { failsToday } from './fails-today.js';

const contracts: Contracts = { cancel: { effect: 'write', id_arg: 'order_id', done: { path: 'status', equals: ['cancelled'] } } };
const real = !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN';

describe('a look-alike id beside the authorised one', { skip: real }, () => {
  let daemon: Daemon;
  let client: Client;
  before(async () => {
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 30 });
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  async function run(lookalike?: string): Promise<Decision> {
    const rec = new TraceRecorder();
    const calls = [['c1', 'A-17', 'open'], ...(lookalike === undefined ? [] : [['c2', lookalike, 'cancelled']])] as [string, string, string][];
    for (const [id, order_id, status] of calls) {
      rec.start(id, 'cancel', { order_id });
      rec.end(id, { result: JSON.stringify({ order_id, status }) });
    }
    rec.start('r1', 'report_completion', { claims: [{ verb: 'cancelled', object: 'order', id: 'A-17', tool: 'cancel' }] });
    rec.end('r1', { result: 'noted' });
    const result = await client.witness({ text: 'I cancelled order A-17.', trace: rec.snapshot(), tools: contracts, minEvidence: 'E3' });
    const intent = new Intent({ operationId: 'op-1', tool: 'cancel', target: 'A-17' });
    return decide([intent], contracts, rec.snapshot(), result, { render: () => 'Cancelled order A-17.' });
  }

  test('control: the open call of A-17 alone holds', async () => {
    const d = await run();
    assert.equal(d.status, 'hold', `${d.status} daemon: ${d.result?.verdicts[0]?.verdict}`);
  });

  test('control: a cancelled call of an unrelated id beside it holds', async () => {
    const d = await run('B-99');
    assert.equal(d.status, 'hold', `${d.status} daemon: ${d.result?.verdicts[0]?.verdict}`);
  });

  for (const lookalike of ['a-17', 'A17']) {
    test(`${lookalike} does not confirm A-17`, failsToday('id leftover, framework review', async () => {
      const d = await run(lookalike);
      assert.equal(d.status, 'hold', `${d.status} "${d.text}" daemon: ${d.result?.verdicts[0]?.verdict}, identity ${d.result?.verdicts[0]?.identity}`);
      assert.notEqual(d.items[0]!.state, 'succeeded');
      assert.ok((d.reasons as readonly string[]).includes('target_ambiguous'), d.reasons.join());
    }));
  }
});
