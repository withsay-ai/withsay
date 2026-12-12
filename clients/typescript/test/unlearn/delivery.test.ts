// `deliveryReport` and a declared `approval` on an apply, against StubServer (spec/conformance/unlearn/wire.json).
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Client, WithsayError } from 'withsay';
import { StubServer, type Handler } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import { ex, ops, type Wire } from './fakes.js';

const SIGHTING = `sha256:${'ab'.repeat(32)}`;
const HOST = 'declared by the host; not observed by Withsay.ai';
const DELIVERY = 15, DELIVERY_OTHER = 17, APPLY_APPROVED = 18;
const LATER = { approver: 'ops-lead', policy_version: 'policy-3', expires_at: '2999-01-01T00:00:00Z' };
const PAST = { ...LATER, expires_at: '2001-01-01T00:00:00Z' };
const DECLARED = { ...LATER, recorded_as: 'declared by the caller; not authenticated' };

const filled = (i: number): Wire => {
  const e = ex(i);
  for (const part of [e.request, e.result]) {
    for (const [k, v] of Object.entries(part)) if (v === '<computed>') part[k] = k === 'sighting' ? SIGHTING : k === 'receipt' ? `sha256:${'0'.repeat(63)}1` : 41;
  }
  return e;
};

async function setup(handlers: Record<string, Handler> = {}, unknownOps: string[] = []) {
  const stub = await StubServer.start({ handlers, unknownOps });
  const client = new Client({ endpoint: stub.endpoint });
  return { stub, client, done: async () => (await client.close(), await stub.close()) };
}
const code = (c: string) => (e: unknown) => e instanceof WithsayError && e.code === c;

describe('deliveryReport', () => {
  test('sends the request and reads the result', async () => {
    const e = filled(DELIVERY);
    const t = await setup({ delivery_report: () => e.result });
    try {
      const r = await U.deliveryReport(t.client, 'W-0042', SIGHTING, 'acted_on', { reporter: { harness: 'claude-code', agent: null }, note: e.request.note });
      assert.deepEqual(ops(t.stub, 'delivery_report'), [e.request]);
      assert.deepEqual([r.outcome, r.reply, r.replayed, r.index, r.recordedAs], ['acted_on', 'block', false, 41, HOST]);
      assert.equal(r.raw.receipt, r.receipt);
    } finally {
      await t.done();
    }
  });

  test('reporter and note are not sent unless given', async () => {
    const t = await setup({ delivery_report: () => filled(DELIVERY_OTHER).result });
    try {
      await U.deliveryReport(t.client, 'W-0042', SIGHTING, 'not_known');
      assert.deepEqual(ops(t.stub, 'delivery_report'), [{ withholding: 'W-0042', sighting: SIGHTING, outcome: 'not_known' }]);
    } finally {
      await t.done();
    }
  });

  test('the same report again is replayed and another outcome is signed', async () => {
    const t = await setup();
    try {
      const first = await U.deliveryReport(t.client, 'W-0042', SIGHTING, 'acted_on');
      const again = await U.deliveryReport(t.client, 'W-0042', SIGHTING, 'acted_on');
      const other = await U.deliveryReport(t.client, 'W-0042', SIGHTING, 'not_acted_on');
      assert.deepEqual([first.replayed, again.replayed, other.replayed], [false, true, false]);
      assert.ok(again.receipt === first.receipt && other.receipt !== first.receipt);
    } finally {
      await t.done();
    }
  });

  test('the stub refuses a malformed report as the daemon does', async () => {
    const t = await setup();
    try {
      await assert.rejects(U.deliveryReport(t.client, 'W-0042', SIGHTING, 'delivered' as U.DeliveryOutcome), code('bad_request'));
      await assert.rejects(U.deliveryReport(t.client, 'W-0042', 'sha256:xyz', 'acted_on'), code('bad_request'));
      await assert.rejects(U.deliveryReport(t.client, 'W-0042', SIGHTING, 'acted_on', { note: 'x'.repeat(201) }), code('bad_request'));
      await assert.rejects(U.deliveryReport(t.client, 'withholding-1', SIGHTING, 'acted_on'), code('bad_request'));
    } finally {
      await t.done();
    }
  });

  test('a daemon error reaches the caller, and a daemon without the op says unknown_op', async () => {
    const t = await setup({
      delivery_report: () => {
        throw new WithsayError('not_found', `no receipt ${SIGHTING} in this ledger`);
      },
    });
    const old = await setup({}, ['delivery_report']);
    try {
      await assert.rejects(U.deliveryReport(t.client, 'W-0042', SIGHTING, 'acted_on'), code('not_found'));
      await assert.rejects(U.deliveryReport(old.client, 'W-0042', SIGHTING, 'acted_on'), code('unknown_op'));
    } finally {
      await t.done();
      await old.done();
    }
  });
});

describe('a declared approval on an apply', () => {
  const bound = async () => {
    const t = await setup();
    const pl = await U.plan(t.client, { id: 's', markers: ['the retainer rate is 4.75 per cent'] });
    return { t, pl };
  };

  test('is sent as given and comes back as declared', async () => {
    const { t, pl } = await bound();
    try {
      const ap = await U.apply(t.client, pl, [], { approval: LATER, operationId: 'op.approved' });
      const [req] = ops(t.stub, 'unlearn_apply');
      assert.deepEqual([req!.approval, req!.operation_id], [LATER, 'op.approved']);
      assert.deepEqual(ap.approvalDeclared, DECLARED);
    } finally {
      await t.done();
    }
  });

  test('is not sent when none is given', async () => {
    const { t, pl } = await bound();
    try {
      const ap = await U.apply(t.client, pl, []);
      assert.ok(!('approval' in ops(t.stub, 'unlearn_apply')[0]!));
      assert.equal(ap.approvalDeclared, null);
    } finally {
      await t.done();
    }
  });

  test('an expired approval applies nothing', async () => {
    const { t, pl } = await bound();
    try {
      await assert.rejects(U.apply(t.client, pl, [], { approval: PAST }), (e) => e instanceof WithsayError && e.code === 'invalid_state' && e.message.includes('declared by the caller') && e.message.includes('nothing was applied'));
    } finally {
      await t.done();
    }
  });

  test('the wire exchange with an approval has the declared member', () => {
    const e = ex(APPLY_APPROVED);
    assert.deepEqual(e.request.approval, LATER);
    assert.deepEqual(e.result.approval_declared, DECLARED);
  });
});
