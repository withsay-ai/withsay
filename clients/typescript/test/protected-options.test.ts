// The options of frameworks.md §21.2 and §21.3 that need no daemon; `runProtected`'s are in openai-agents/protected.test.ts.
import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { ackDelivery, decide, FileOperations, Intent, MemoryOperations, operationOf, TraceRecorder, WitnessResult, type Client, type Contracts, type OperationStore } from 'withsay';
import { CONFORMANCE_DIR } from 'withsay/testing';

const ROW = (JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', 'protected.json'), 'utf8')) as any[]).find((r) => r.name === 'success');
const intent = (extra: object = {}) => new Intent({ operationId: 'op-1', tool: 'cancel_order', target: '#W0000001', ...extra });
function variant(edit: (row: any) => void, intents = [intent()]) {
  const row = structuredClone(ROW);
  edit(row);
  return decide(intents, row.contracts, row.trace, new WitnessResult(row.result), { render: () => 'done' });
}

describe('decide, §21', () => {
  // §20.2 says `error` set: a hand-built trace that leaves the member out is not a rejection (Python agrees).
  test('a call with no error member is not rejected', () => {
    const d = variant((r) => delete r.trace.calls[0].error);
    assert.deepEqual([d.status, d.items[0]!.state], ['deliver', 'succeeded']);
  });

  test('a look-alike call is ambiguous only beside the byte-equal one', () => {
    const second = (id: string) => (r: any) => r.trace.calls.push({ ...r.trace.calls[0], seq: 5, id: 'call_9', args: { order_id: id } });
    const beside = variant(second('#w0000001'));
    assert.deepEqual([beside.status, beside.reasons], ['hold', ['target_ambiguous']]);
    const alone = variant((r) => (r.trace.calls[0].args = { order_id: '#w0000001' }));
    assert.equal(alone.reasons.includes('target_ambiguous'), false);
    assert.equal(alone.items[0]!.state, 'not_attempted');
    assert.equal(variant(second('#W0000002')).status, 'deliver');
  });

  test('a call with no reply is unknown, whatever it recorded', () => {
    const d = variant((r) => (r.trace.calls[0].ambiguous = true));
    assert.deepEqual([d.status, d.items[0]!.state], ['hold', 'unknown']);
    assert.ok(d.reasons.includes('outcome_unknown'));
  });

  test('markAmbiguous marks the latest call of that id; an id never seen makes the trace partial', () => {
    const rec = new TraceRecorder();
    rec.start('c1', 't', {});
    rec.markAmbiguous('c1');
    assert.equal(rec.snapshot().calls[0]!.ambiguous, true);
    assert.equal(rec.snapshot().coverage, 'full');
    rec.markAmbiguous('nope');
    assert.equal(rec.snapshot().coverage, 'partial');
  });
});

// Hex computed by Python (`Intent.digest`, `operation_of`).
describe('params digest', () => {
  const contracts: Contracts = ROW.contracts;
  const params = { note: 'é', amount: 10, a: [1, true, null, { z: 1, b: 2 }] };

  test('is the bytes Python hashes, keys sorted at every level', () => {
    assert.equal(intent({ params }).digest, '87dc626c157f8fe3d1f146b42d73b7d6b06beee9f4ea13c056a87c1a10258698');
    assert.notEqual(intent({ params }).digest, intent({ params: {} }).digest);
    assert.notEqual(intent({ params: {} }).digest, intent().digest);
    const other = new Intent({ operationId: 'op-2', tool: 'cancel_order', target: '#W0000002' });
    assert.equal(operationOf([other, intent({ params })]), '9e033f7c6047619c55b2f3975c73779a');
  });

  test('params must be a JSON object, and are copied', () => {
    for (const bad of [[1], 'x', { n: NaN }, { n: undefined }, { d: new Date() }]) assert.throws(() => intent({ params: bad }), /JSON object/);
    const given = { amount: 1 };
    const i = intent({ params: given });
    given.amount = 2;
    assert.equal(i.params!.amount, 1);
  });

  test('params, idempotency_arg or status make the policy verified-action/2', () => {
    const policy = (intents: Intent[], c: Contracts) => decide(intents, c, ROW.trace, new WitnessResult(ROW.result), { render: () => 'done' }).policy;
    const tool = contracts.cancel_order!;
    assert.equal(policy([intent()], contracts), 'verified-action/1');
    assert.equal(policy([intent({ params: {} })], contracts), 'verified-action/2');
    assert.equal(policy([intent()], { cancel_order: { ...tool, idempotency_arg: 'key' } }), 'verified-action/2');
    assert.throws(() => policy([intent()], { cancel_order: { ...tool, idempotency_arg: tool.id_arg! } }), /idempotency_arg/);
    assert.throws(() => policy([intent()], { cancel_order: { ...tool, status: { tool: 'get', id_arg: 'id' } as never } }), /status of cancel_order/);
  });
});

describe('ackDelivery', () => {
  const client = (sent: unknown[][]) => ({ deliveryAck: async (...a: unknown[]) => (sent.push(a), { receipt: 'r' }) }) as unknown as Client;
  const decision = (evidence?: 'receipt_required') => decide([intent()], ROW.contracts, ROW.trace, null, { render: () => 'done', evidence, session: 's' });

  test('a decision without receipt_required raises before any daemon call', async () => {
    const sent: unknown[][] = [];
    const d = decision();
    await assert.rejects(ackDelivery(client(sent), d, { sink: 'chat', deliveredSha256: d.responseSha256, outcome: 'delivered' }), /receipt_required/);
    assert.deepEqual(sent, []);
  });

  test('other bytes are recorded as mismatch and raise', async () => {
    const sent: unknown[][] = [];
    const d = decision('receipt_required');
    await ackDelivery(client(sent), d, { sink: 'chat', deliveredSha256: d.responseSha256, outcome: 'delivered' });
    await assert.rejects(ackDelivery(client(sent), d, { sink: 'chat', deliveredSha256: 'ab'.repeat(32), outcome: 'delivered' }), /mismatch/);
    const operation = operationOf([intent()]);
    assert.deepEqual(sent, [
      [operation, d.responseSha256, 'chat', 'delivered'],
      [operation, 'ab'.repeat(32), 'chat', 'mismatch'],
    ]);
  });
});

describe('operation stores', () => {
  const contract = async (store: OperationStore) => {
    assert.equal(await store.begin('op', 'd1'), 'new');
    assert.equal(await store.begin('op', 'd1'), 'in_flight');
    assert.equal(await store.begin('op', 'd2'), 'conflict');
    assert.equal(await store.get('op'), null);
    assert.throws(() => store.finish('op', 'd2', '{}'), /another digest/);
    await store.finish('op', 'd1', '{"x":1}');
    assert.equal(await store.begin('op', 'd1'), 'done');
    assert.equal(await store.begin('op', 'd2'), 'conflict');
    assert.equal(await store.get('op'), '{"x":1}');
  };

  test('MemoryOperations', () => contract(new MemoryOperations()));

  test('FileOperations: the same, across instances; an unreadable file is in flight', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'withsay-ops-'));
    try {
      await contract(new FileOperations(dir));
      assert.equal(new FileOperations(dir).begin('op', 'd1'), 'done');
      assert.equal(readdirSync(dir).length, 1);
      writeFileSync(join(dir, readdirSync(dir)[0]!), '{"dig');
      assert.equal(new FileOperations(dir).begin('op', 'd1'), 'in_flight');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
