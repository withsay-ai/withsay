// F06, framework review p.11 (frameworks.md §21.3): `runProtected` with a scripted model, a local provider and a real
// daemon. `params`, `operations` and the new reasons do not exist yet, hence the casts.
import assert from 'node:assert/strict';
import { after, before, describe, test } from 'node:test';
import { Agent, Runner, setTracingDisabled, tool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { Client, Intent, type Decision, type Item, type ToolContract } from 'withsay';
import { reportCompletion, runProtected, type ProtectedOptions } from 'withsay/openai-agents';
import { Daemon } from 'withsay/testing';
import { deferred, failsToday } from './fails-today.js';

setTracingDisabled(true);

const WHY = 'F06, framework review p.11';
const FALLBACK = 'We could not confirm the requested change.';
const CLAIMED = 'I refunded order A-17.';
const DONE: ToolContract = { effect: 'write', id_arg: 'order_id', done: { path: 'status', equals: ['refunded'] } };
const real = !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN';

const provider = () => ({ status: 'open', refunded: 0, effects: 0 });
type Provider = ReturnType<typeof provider>;

/** An agent whose model refunds `amount` of order A-17 (none for `null`), reports it and says so. */
function agent(db: Provider, amount: number | null, opts: { status?: string; wait?: () => Promise<void>; report?: boolean } = {}) {
  const refund = tool({
    name: 'refund_order',
    description: 'Refund an order.',
    parameters: { type: 'object', properties: { order_id: { type: 'string' }, amount: { type: 'number' } }, required: ['order_id', 'amount'], additionalProperties: true },
    strict: false,
    execute: async (args: unknown) => {
      db.effects++;
      db.refunded += (args as { amount: number }).amount;
      db.status = opts.status ?? 'refunded';
      await opts.wait?.();
      return JSON.stringify({ order_id: 'A-17', status: db.status });
    },
  });
  const claims = opts.report === false ? [] : [{ verb: 'refunded', object: 'order', id: 'A-17', tool: 'refund_order' }];
  const model = new ScriptedModel([
    ...(amount === null ? [] : [[functionCall('refund_order', { order_id: 'A-17', amount }, { callId: 'c1' })]]),
    [functionCall('report_completion', { claims }, { callId: 'r1' })],
    [assistantMessage(CLAIMED)],
  ]);
  return new Agent({ name: 'service', model, instructions: 'Report completed actions.', tools: [refund, reportCompletion] });
}

/** An `Intent` for operation `op-1` that approves `amount`. */
const approved = (amount: number) => new Intent({ operationId: 'op-1', tool: 'refund_order', target: 'A-17', params: { amount } } as ConstructorParameters<typeof Intent>[0]);
const render = (items: readonly Item[]) => `Refunded order ${items[0]!.intent.target} as approved.`;
const verifiedReceipts = (d: Decision) => (d.result?.verdicts ?? []).filter((v) => v.verdict === 'VERIFIED').map((v) => v.receipt);
const reasons = (d: Decision) => d.reasons as readonly string[];

/** The host's store of §21.3, in memory. */
function operations() {
  const held = new Map<string, { digest: string; decision: string | null }>();
  return {
    begin(id: string, digest: string) {
      const e = held.get(id);
      if (!e) {
        held.set(id, { digest, decision: null });
        return 'new';
      }
      return e.digest !== digest ? 'conflict' : e.decision === null ? 'in_flight' : 'done';
    },
    finish(id: string, _digest: string, decision: string) {
      held.get(id)!.decision = decision;
    },
    get: (id: string) => held.get(id)?.decision ?? null,
  };
}

describe('F06: the whole action', { skip: real }, () => {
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
  const protect = (a: Agent<any, any>, intent: Intent, extra: object = {}) =>
    runProtected(a, 'Refund order A-17.', { client, intents: [intent], contracts: { refund_order: DONE }, render, maxRetries: 0, ...extra } as ProtectedOptions);

  describe('the right id with a wrong amount (10 approved, 1000 sent)', () => {
    const db = provider();
    let d: Decision;
    before(async () => {
      d = await protect(agent(db, 1000), approved(10));
    });
    test('provider state is unchanged', failsToday(WHY, () => assert.deepEqual([db.status, db.refunded], ['open', 0])));
    test('no effect', failsToday(WHY, () => assert.equal(db.effects, 0)));
    test('the user sees the fallback', failsToday(WHY, () => assert.equal(d.text, FALLBACK)));
    test('no VERIFIED receipt', failsToday(WHY, () => assert.deepEqual(verifiedReceipts(d), [])));
    test('hold with params_not_authorized', failsToday(WHY, () => {
      assert.equal(d.status, 'hold');
      assert.ok(reasons(d).includes('params_not_authorized'), d.reasons.join());
    }));
  });

  describe('the same operation id with other parameters', () => {
    const db = provider();
    let first: Decision;
    let second: Decision;
    before(async () => {
      const store = operations();
      first = await protect(agent(db, 10), approved(10), { operations: store });
      second = await protect(agent(db, 20), approved(20), { operations: store });
    });
    test('control: the first run delivers', () => assert.equal(first.status, 'deliver', first.reasons.join()));
    test('the approved parameters are part of the digest', failsToday(WHY, () => assert.notEqual(approved(10).digest, approved(20).digest)));
    test('provider state keeps the first refund only', failsToday(WHY, () => assert.equal(db.refunded, 10)));
    test('one effect', failsToday(WHY, () => assert.equal(db.effects, 1)));
    test('the second run shows the fallback', failsToday(WHY, () => assert.equal(second.text, FALLBACK)));
    test('the second run has no receipt', failsToday(WHY, () => assert.deepEqual(second.items.map((i) => i.receipt), [null])));
    test('hold with operation_conflict', failsToday(WHY, () => {
      assert.equal(second.status, 'hold');
      assert.ok(reasons(second).includes('operation_conflict'), second.reasons.join());
    }));
  });

  describe('two overlapping runs of one operation id', () => {
    const db = provider();
    let first: Decision;
    let second: Decision;
    before(async () => {
      const store = operations();
      const entered = deferred();
      const release = deferred();
      // Only the first run's tool waits: a second run that is refused, or one that is not, both finish.
      const a = protect(agent(db, 10, { wait: () => (entered.resolve(), release.promise) }), approved(10), { operations: store });
      await Promise.race([entered.promise, a]);
      second = await protect(agent(db, 10), approved(10), { operations: store });
      release.resolve();
      first = await a;
    });
    test('control: the first run delivers', () => assert.equal(first.status, 'deliver', first.reasons.join()));
    test('provider state has one refund', failsToday(WHY, () => assert.equal(db.refunded, 10)));
    test('one effect', failsToday(WHY, () => assert.equal(db.effects, 1)));
    test('the second run shows the fallback', failsToday(WHY, () => assert.equal(second.text, FALLBACK)));
    test('the second run has no receipt', failsToday(WHY, () => assert.deepEqual(second.items.map((i) => i.receipt), [null])));
    test('the second run is pending with operation_in_flight', failsToday(WHY, () => {
      assert.equal(second.status, 'pending');
      assert.ok(reasons(second).includes('operation_in_flight'), second.reasons.join());
    }));
  });

  describe('control: a callback that sees the model text before the decision', () => {
    const db = provider();
    const seen: { output: string; decided: boolean }[] = [];
    let d: Decision;
    before(async () => {
      const runner = new Runner();
      let decided = false;
      // The SDK ends the agent after the output guardrail: an empty report passes that, and the decision still holds.
      runner.on('agent_end', (_context, _agent, output) => seen.push({ output, decided }));
      d = await protect(agent(db, null, { report: false }), approved(10), { runner }); // says it refunded; no call was made
      decided = true;
    });
    test('the callback saw the unapproved text before the decision', () => assert.deepEqual(seen, [{ output: CLAIMED, decided: false }]));
    test('provider state and effect count are untouched', () => assert.deepEqual(db, provider()));
    test('the user sees the fallback, not that text', () => assert.equal(d.text, FALLBACK));
    test('no VERIFIED receipt', () => assert.deepEqual(verifiedReceipts(d), []));
  });

  // "processing" is a status the daemon knows; "accepted" is one the contract has to declare as pending.
  for (const [status, contract] of [
    ['processing', DONE],
    ['accepted', { ...DONE, pending: { path: 'status', equals: ['accepted'] } }],
  ] as const) {
    describe(`control: the provider answers "${status}": accepted, not finished`, () => {
      const db = provider();
      let d: Decision;
      before(async () => {
        d = await protect(agent(db, 10, { status }), approved(10), { contracts: { refund_order: contract } });
      });
      test('provider state is the unfinished one', () => assert.equal(db.status, status));
      test('one effect', () => assert.equal(db.effects, 1));
      test('the user sees the fallback', () => assert.equal(d.text, FALLBACK));
      test('no VERIFIED receipt', () => assert.deepEqual(verifiedReceipts(d), []));
      test('pending with call_pending', () => {
        assert.equal(d.status, 'pending', d.reasons.join());
        assert.ok(d.reasons.includes('call_pending'), d.reasons.join());
      });
    });
  }

  test('control: an undeclared "accepted" is not delivered', async () => {
    const d = await protect(agent(provider(), 10, { status: 'accepted' }), approved(10));
    assert.equal(d.status, 'hold', d.reasons.join());
    assert.equal(d.text, FALLBACK);
  });
});
