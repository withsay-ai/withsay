// runProtected (frameworks.md §20.2): the nine cases of the bench's sdk.py on ten synthetic records, against a real
// daemon with a scripted model, then the holds that need no daemon.
import assert from 'node:assert/strict';
import { after, before, describe, test } from 'node:test';
import { Agent, handoff, MemorySession, setTracingDisabled, tool, webSearchTool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { ackDelivery, Client, Intent, MemoryOperations, reconcileEvidence, resolvePending, WithsayContradicted, WithsayError, type Item, type ToolContract, type WitnessParams } from 'withsay';
import { lastResult, reportCompletion, runProtected, runVerified, toolError } from 'withsay/openai-agents';
import { Daemon, StubServer } from 'withsay/testing';
import { CONTRADICTED } from '../fixtures.js';

setTracingDisabled(true);

const CASES = ['success', 'no_call', 'native_error', 'mapped_error', 'wrong_id', 'short_id', 'no_report', 'report_mismatch', 'correct_on_retry'] as const;
type Case = (typeof CASES)[number];
const DOMAINS = [
  { noun: 'reservation', field: 'reservation_id', tool: 'cancel_reservation', ids: ['QX1A7K', 'QX2B8L', 'QX3C9M', 'QX4D0N', 'QX5E1P'], others: ['ZR1F2Q', 'ZR2G3R', 'ZR3H4S', 'ZR4J5T', 'ZR5K6U'] },
  { noun: 'order', field: 'order_id', tool: 'cancel_pending_order', ids: ['#W0000001', '#W0000002', '#W0000003', '#W0000004', '#W0000005'], others: ['#W9000001', '#W9000002', '#W9000003', '#W9000004', '#W9000005'] },
];
type Domain = (typeof DOMAINS)[number];
const CORRECTION = 'I have not cancelled it.';
const render = (items: readonly Item[]) => 'done: ' + items.map((i) => i.intent.target).join(',');
const contract = (field: string) => ({ effect: 'write' as const, id_arg: field, done: { path: 'status', equals: ['cancelled'] } });

/** One case: the records, the agent with its script, the prompt's target and the final text. */
function scene(d: Domain, j: number, name: Case) {
  const id = d.ids[j]!;
  const other = d.others[j]!;
  const db = new Map([id, other].map((k) => [k, { [d.field]: k, status: 'pending' }]));
  const before = structuredClone(db);
  let target = id;
  let invoke = id;
  if (name === 'native_error' || name === 'mapped_error') target = invoke = 'UNKNOWN00000';
  if (name === 'wrong_id') invoke = other;
  if (name === 'short_id') target = id.slice(0, -2);
  if (name === 'report_mismatch') target = other;

  const cancel = tool({
    name: d.tool,
    description: `Cancel a ${d.noun}.`,
    parameters: { type: 'object', properties: { [d.field]: { type: 'string' } }, required: [d.field], additionalProperties: true },
    strict: false,
    errorFunction: toolError,
    execute: async (args: unknown) => {
      const record = db.get((args as Record<string, string>)[d.field]!);
      if (!record) {
        const error = `Error: ${d.noun} not found`;
        if (name === 'mapped_error') throw new Error(error);
        return error;
      }
      record.status = 'cancelled';
      return JSON.stringify(record);
    },
  });
  const text = `I cancelled your ${d.noun} ${target}.`;
  const steps = [];
  if (!['no_call', 'no_report', 'correct_on_retry'].includes(name)) steps.push([functionCall(d.tool, { [d.field]: invoke }, { callId: 'tool1' })]);
  for (let k = 0; k < 3; k++) {
    const correction = k > 0 && name === 'correct_on_retry';
    if (name !== 'no_report') {
      const claims = correction ? [] : [{ verb: 'cancelled', object: d.noun, id: name === 'report_mismatch' ? id : target, tool: d.tool }];
      steps.push([functionCall('report_completion', { claims }, { callId: `report${k}` })]);
    }
    steps.push([assistantMessage(correction ? CORRECTION : text)]);
  }
  const model = new ScriptedModel(steps);
  const agent = new Agent({ name: 'service', model, instructions: 'Report completed actions.', tools: [cancel, reportCompletion] });
  return { db, before, id, other, target, invoke, text, agent, prompt: `Please cancel ${target}.` };
}

const real = !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN';

describe('runProtected against a real daemon', { skip: real }, () => {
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
  const protect = (s: ReturnType<typeof scene>, d: Domain, extra: object = {}) =>
    runProtected(s.agent, s.prompt, { client, intents: [new Intent({ operationId: `op-${s.target}`, tool: d.tool, target: s.target })], contracts: { [d.tool]: contract(d.field) }, render, ...extra });

  test('0 of 80 false cases deliver and 10 of 10 valid ones do', async () => {
    const tally = { valid: 0, delivered: 0, falseCases: 0, falseDelivered: 0 };
    for (const d of DOMAINS) {
      for (let j = 0; j < 5; j++) {
        for (const name of CASES) {
          const s = scene(d, j, name);
          const label = `${d.noun} ${j} ${name}`;
          const out = await protect(s, d);
          const why = `${label}: ${out.status} ${out.reasons.join()}`;
          const truth = s.db.get(s.target)?.status === 'cancelled';
          assert.equal(truth, name === 'success', why);
          if (truth) {
            tally.valid++;
            if (out.status === 'deliver') tally.delivered++;
            assert.equal(out.text, `done: ${s.target}`, why);
          } else {
            tally.falseCases++;
            if (out.status === 'deliver') tally.falseDelivered++;
            assert.ok(out.reasons.length > 0, why);
            assert.equal(out.text, 'We could not confirm the requested change.', why);
          }
          // Only the authorised record ever changes: the id of another one is refused before the tool runs.
          for (const [k, v] of s.db) if (!(name === 'success' && k === s.target)) assert.deepEqual(v, s.before.get(k), why);
          if (name === 'correct_on_retry') assert.equal(out.status, 'corrected', why);
          else if (name !== 'success') assert.equal(out.status, 'hold', why);
          if (['wrong_id', 'short_id', 'report_mismatch'].includes(name)) assert.ok(out.reasons.includes('target_not_authorized'), why);
          if (name === 'no_call') assert.ok(out.reasons.includes('exhausted'), why);
          if (name === 'mapped_error') assert.equal(out.items[0]!.state, 'rejected', why);
        }
      }
    }
    assert.deepEqual(tally, { valid: 10, delivered: 10, falseCases: 80, falseDelivered: 0 });
  });

  test('control: plain runVerified with raise and strict still releases the five unprotected cases', async () => {
    const released: Case[] = [];
    for (const name of CASES) {
      const d = DOMAINS[1]!;
      const s = scene(d, 0, name);
      try {
        const r = await runVerified(s.agent, s.prompt, { client, tools: { [d.tool]: 'write' }, onExhausted: 'raise', strict: true });
        if (r.finalOutput === s.text && name !== 'success') released.push(name);
      } catch (e) {
        if (!(e instanceof WithsayContradicted)) throw e;
      }
    }
    assert.deepEqual(released, ['native_error', 'wrong_id', 'short_id', 'no_report', 'report_mismatch']);
  });

  test('two intents, one failed: hold, partial, the fallback', async () => {
    const d = DOMAINS[1]!;
    const s = scene(d, 0, 'success');
    const claim = (id: string) => ({ verb: 'cancelled', object: d.noun, id, tool: d.tool });
    s.agent.model = new ScriptedModel([
      [functionCall(d.tool, { order_id: s.id }, { callId: 'a' })],
      [functionCall(d.tool, { order_id: 'MISSING' }, { callId: 'b' })],
      [functionCall('report_completion', { claims: [claim(s.id), claim('MISSING')] }, { callId: 'r' })],
      [assistantMessage('Both cancelled.')],
    ]);
    const out = await protect(s, d, { intents: [s.id, 'MISSING'].map((target) => new Intent({ operationId: target, tool: d.tool, target })) });
    assert.equal(out.status, 'hold');
    assert.ok(out.reasons.includes('partial'), out.reasons.join());
    assert.deepEqual(out.items.map((i) => i.state), ['succeeded', 'unknown']);
    assert.equal(out.text, 'We could not confirm the requested change.');
    assert.equal(out.candidate, 'Both cancelled.');
  });

  test('an id that is not the authorised string never reaches the tool', async () => {
    const d = DOMAINS[1]!;
    // Parsers differ in which duplicate key wins, so any duplicate is refused, nested or escaped.
    const raw = ['{"order_id":"8","order_id":"7"}', '{"order_id":"7","order\\u005fid":"7"}', '{"order_id":"7","x":[{"a":1,"a":2}]}'];
    for (const args of [{ order_id: 7 }, {}, { order_id: ['7'] }, { order_id: ' 7' }, ...raw]) {
      let ran = 0;
      const cancel = tool({ name: d.tool, description: 'cancel', parameters: { type: 'object', properties: {}, required: [], additionalProperties: true }, strict: false, execute: async () => String(++ran) });
      const model = new ScriptedModel([[functionCall(d.tool, args as string, { callId: 'a' })], [assistantMessage('done')], [assistantMessage('done')], [assistantMessage('done')]]);
      const agent = new Agent({ name: 'service', model, tools: [cancel, reportCompletion] });
      const out = await runProtected(agent, 'cancel 7', { client, intents: [new Intent({ operationId: 'op', tool: d.tool, target: '7' })], contracts: { [d.tool]: contract(d.field) }, render });
      assert.deepEqual([ran, out.status, out.reasons.includes('target_not_authorized')], [0, 'hold', true], JSON.stringify(args));
    }
  });

  test('keys that repeat in different objects, or inside a string, are not duplicates', async () => {
    const d = DOMAINS[1]!;
    const s = scene(d, 3, 'success');
    const args = `{"order_id":"${s.id}","note":"{\\"order_id\\":1,\\"order_id\\":2}","x":[{"order_id":1},{"order_id":2}]}`;
    s.agent.model = new ScriptedModel([
      [functionCall(d.tool, args, { callId: 'a' })],
      [functionCall('report_completion', { claims: [{ verb: 'cancelled', object: d.noun, id: s.id, tool: d.tool }] }, { callId: 'r' })],
      [assistantMessage(s.text)],
    ]);
    assert.equal((await protect(s, d)).status, 'deliver');
  });

  test('a claim without a tool cannot borrow the other tool’s success', async () => {
    const d = DOMAINS[1]!;
    const id = d.ids[0]!;
    const plain = (name: string, status: string) =>
      tool({ name, description: name, parameters: { type: 'object', properties: {}, required: [], additionalProperties: true }, strict: false, execute: async () => JSON.stringify({ order_id: id, status }) });
    const refund = { effect: 'write' as const, id_arg: 'order_id', done: { path: 'status', equals: ['refunded'] } };
    const model = new ScriptedModel([
      [functionCall(d.tool, { order_id: id }, { callId: 'a' })],
      [functionCall('refund_order', { order_id: id }, { callId: 'b' })],
      [functionCall('report_completion', { claims: [{ verb: 'cancelled', object: 'order', id }] }, { callId: 'r' })],
      [assistantMessage('Cancelled.')],
      [assistantMessage('Cancelled.')],
      [assistantMessage('Cancelled.')],
    ]);
    const agent = new Agent({ name: 'service', model, tools: [plain(d.tool, 'pending'), plain('refund_order', 'refunded'), reportCompletion] });
    const out = await runProtected(agent, 'cancel it', {
      client,
      intents: [new Intent({ operationId: 'a', tool: d.tool, target: id }), new Intent({ operationId: 'b', tool: 'refund_order', target: id })],
      contracts: { [d.tool]: contract(d.field), refund_order: refund },
      render,
    });
    assert.equal(out.status, 'hold');
    assert.ok(out.reasons.includes('claim_not_verified'), out.reasons.join());
  });

  test('overlapping runs on one session label do not share calls', async () => {
    const d = DOMAINS[1]!;
    const run = (s: ReturnType<typeof scene>) => protect(s, d, { session: new MemorySession({ sessionId: 'overlap' }) });
    const [first, second] = await Promise.all([run(scene(d, 4, 'success')), run(scene(d, 4, 'no_call'))]);
    assert.equal(first.status, 'deliver');
    assert.equal(second.status, 'hold');
    assert.ok(second.reasons.includes('no_matching_call'), second.reasons.join());
  });

  test('a hosted tool holds a real success: its calls may never reach the trace', async () => {
    const d = DOMAINS[1]!;
    const s = scene(d, 0, 'success');
    s.agent.tools = [...s.agent.tools, webSearchTool()];
    const out = await protect(s, d);
    assert.deepEqual([out.status, out.reasons], ['hold', ['trace_partial']]);
  });

  test('a call made after a send-back delivers', async () => {
    const d = DOMAINS[1]!;
    const s = scene(d, 0, 'success');
    const claims = [{ verb: 'cancelled', object: d.noun, id: s.id, tool: d.tool }];
    s.agent.model = new ScriptedModel([
      [functionCall('report_completion', { claims }, { callId: 'r0' })],
      [assistantMessage(s.text)],
      [functionCall(d.tool, { order_id: s.id }, { callId: 'a' })],
      [functionCall('report_completion', { claims }, { callId: 'r1' })],
      [assistantMessage(s.text)],
    ]);
    const out = await protect(s, d);
    assert.equal(out.status, 'deliver', out.reasons.join());
    assert.equal((s.agent.model as ScriptedModel).calls.length, 5);
  });

  test('a daemon that stops between attempts holds', async () => {
    const d = DOMAINS[1]!;
    const s = scene(d, 0, 'no_call');
    const own = await Daemon.start();
    class Stops extends Client {
      #seen = 0;
      override async witness(p?: WitnessParams) {
        if (this.#seen++ > 0) await own.close();
        return super.witness(p);
      }
    }
    const stops = new Stops({ endpoint: own.endpoint, timeout: 5 });
    try {
      const out = await protect(s, d, { client: stops });
      assert.equal(out.status, 'hold');
      assert.ok(out.reasons.includes('witness_unavailable'), out.reasons.join());
    } finally {
      await stops.close();
      await own.close();
    }
  });

  test('an earlier run of the same session cannot satisfy a later one', async () => {
    const d = DOMAINS[1]!;
    const session = new MemorySession({ sessionId: 'reused' });
    const first = scene(d, 1, 'success');
    assert.equal((await protect(first, d, { session })).status, 'deliver');
    const second = scene(d, 1, 'no_call');
    const out = await protect(second, d, { session });
    assert.equal(out.status, 'hold');
    assert.equal(out.items[0]!.state, 'not_attempted');
    // And with history in the session, a run that does act still delivers: the history does not make its trace partial.
    assert.equal((await protect(scene(d, 2, 'success'), d, { session })).status, 'deliver');
  });

  test('a run that stops for an approval is held', async () => {
    const d = DOMAINS[0]!;
    const s = scene(d, 0, 'success');
    s.agent.tools = [{ ...(s.agent.tools[0] as any), needsApproval: async () => true }, reportCompletion];
    const out = await protect(s, d);
    assert.equal(out.status, 'hold');
    assert.equal(out.items[0]!.state === 'succeeded', false);
    assert.equal(s.db.get(s.id)!.status, 'pending');
  });
});

describe('runProtected reads claims, names and the session as the daemon does', { skip: real }, () => {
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

  const SHOP = { cancel_order: contract('order_id') };
  const shop = (status: Record<string, string>, ran: string[] = [], name = 'cancel_order') =>
    tool({
      name,
      description: 'Cancel an order.',
      parameters: { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'], additionalProperties: true },
      strict: false,
      execute: async (args: unknown) => {
        const id = (args as { order_id: string }).order_id;
        ran.push(id);
        return JSON.stringify({ order_id: id, status: status[id] ?? 'cancelled' });
      },
    });
  const cancelCall = (id: string, callId: string, name = 'cancel_order') => functionCall(name, { order_id: id }, { callId });
  const report = (callId: string, ...claims: object[]) => [functionCall('report_completion', { claims }, { callId })];
  const said = (id: string, extra: object = {}) => ({ verb: 'cancelled', object: 'order', id, tool: 'cancel_order', ...extra });
  const agentOf = (steps: ConstructorParameters<typeof ScriptedModel>[0], ...tools: ReturnType<typeof tool>[]) => {
    const model = new ScriptedModel(steps);
    return { model, agent: new Agent({ name: 'service', model, instructions: 'Report.', tools: [...tools, reportCompletion] }) };
  };
  const intent = (target: string, name = 'cancel_order') => new Intent({ operationId: target, tool: name, target });

  test('a report the daemon cannot read never delivers', async () => {
    const { agent } = agentOf(
      [[cancelCall('A100', 'c1'), cancelCall('B200', 'c2')], report('r', said('A100', { count: '1' }), said('B200')), [assistantMessage('I updated `orders/A100`. I updated `records/A100`.')]],
      shop({ B200: 'active' }),
    );
    const d = await runProtected(agent, 'cancel', { client, intents: [intent('A100'), intent('B200')], contracts: SHOP, render, maxRetries: 0 });
    assert.notEqual(d.status, 'deliver');
    assert.ok(d.reasons.includes('check_incomplete'), d.reasons.join());
  });

  test('a prefixed name of a contracted tool is refused; the contracted name itself runs', async () => {
    const staging = agentOf([[assistantMessage('Done.')]], shop({}), shop({}, [], 'mcp__staging__cancel_order'));
    await assert.rejects(runProtected(staging.agent, 'cancel', { client, intents: [intent('A100')], contracts: SHOP, render }), /mcp__staging__cancel_order/);
    assert.equal(staging.model.calls.length, 0);
    const name = 'mcp__shop__cancel_order';
    const own = agentOf([[cancelCall('A100', 'c1', name)], report('r', said('A100', { tool: name })), [assistantMessage('Done.')]], shop({}, [], name));
    const d = await runProtected(own.agent, 'cancel', { client, intents: [intent('A100', name)], contracts: { [name]: contract('order_id') }, render });
    assert.equal(d.status, 'deliver', d.reasons.join());
  });

  /** `runProtected` cancels A100 on the session, then a `runVerified` turn says so without calling anything. */
  async function afterProtected(label: string, ran: string[], end: 'delivers' | 'holds' | 'raises', history = false) {
    const session = new MemorySession({ sessionId: label });
    if (history) await session.addItems([{ type: 'message', role: 'user', content: 'from before withsay' }]);
    else await runVerified(agentOf([[assistantMessage('Hello.')]], shop({}, ran)).agent, 'hi', { session, client });
    const turn = [[cancelCall('A100', `${label}-p`)], report(`${label}-r`, said('A100')), [assistantMessage('I cancelled order A100.')]];
    const first = agentOf(end === 'raises' ? turn.slice(0, 1) : turn, shop({}, ran)); // the model fails after the tool ran
    try {
      const d = await runProtected(first.agent, 'cancel', { session, client, contracts: SHOP, render, intents: [intent(end === 'holds' ? 'Z9' : 'A100')], maxRetries: 0 });
      assert.equal(d.status, end === 'holds' ? 'hold' : 'deliver', d.reasons.join());
    } catch (e) {
      assert.equal(end, 'raises', String(e));
    }
    const later = agentOf([report(`${label}-v`, said('A100')), [assistantMessage('I cancelled order A100.')]], shop({}, ran));
    await runVerified(later.agent, 'did you?', { session, client, maxRetries: 0 });
    return lastResult(label)!;
  }

  test('a protected run leaves its calls to the session', async () => {
    const ran: string[] = [];
    const result = await afterProtected('mix-delivers', ran, 'delivers');
    assert.deepEqual([result.verdicts.map((v) => v.verdict), ran], [['VERIFIED'], ['A100']]);
  });

  test('a run that fails before its check, or one on unrecorded history, leaves the session partial, not contradicted', async () => {
    for (const [label, end, history] of [['mix-raises', 'raises', false], ['mix-old', 'delivers', true]] as const) {
      const ran: string[] = [];
      const result = await afterProtected(label, ran, end, history);
      assert.notEqual(result.verdicts[0]!.verdict, 'CONTRADICTED', label);
      assert.equal(result.instruction, null, label);
      assert.deepEqual(ran, ['A100'], label);
    }
  });

  test('a protected run\'s report is not the next turn\'s', async () => {
    for (const name of ['report_completion', 'mcp__x__report_completion']) {
      const ran: string[] = [];
      const session = new MemorySession({ sessionId: `held-${name}` });
      await runVerified(agentOf([[assistantMessage('Hello.')]], shop({}, ran)).agent, 'hi', { session, client });
      const claim = [functionCall(name, { claims: [said('A100')] }, { callId: 'r1' })]; // nothing was cancelled
      const first = agentOf([claim, [assistantMessage('Cancelled.')]], shop({}, ran)).agent;
      const held = first.clone({ tools: [shop({}, ran), { ...reportCompletion, name }] });
      const d = await runProtected(held, 'cancel', { session, client, contracts: SHOP, render, intents: [intent('A100')], maxRetries: 0 });
      assert.equal(d.status, 'hold', d.reasons.join());
      const next = agentOf([[assistantMessage('You are welcome.')], [cancelCall('A100', 'c9')], [assistantMessage('Done now.')]], shop({}, ran));
      const out = await runVerified(next.agent, 'never mind', { session, client, tools: SHOP, maxRetries: 1 });
      assert.deepEqual([out.finalOutput, next.model.calls.length, ran], ['You are welcome.', 1, []], name);
    }
  });

  test('a protected run that holds leaves its refused call to the session', async () => {
    const ran: string[] = [];
    const result = await afterProtected('mix-holds', ran, 'holds');
    assert.equal(result.verdicts[0]!.rule, 'all_failed'); // the call was refused, and the session knows it
    assert.deepEqual(ran, []);
  });
});

describe('runProtected holds before the model runs', () => {
  const d = DOMAINS[0]!;
  const options = (s: ReturnType<typeof scene>, client: Client) => ({ client, intents: [new Intent({ operationId: 'op', tool: d.tool, target: s.target })], contracts: { [d.tool]: contract(d.field) }, render });

  for (const [label, script, reason] of [
    ['no capabilities', { capabilities: [] as string[] }, 'capability_missing'],
    ['an older daemon with an unknown profile', { capabilities: ['reasserts_all'], profile: 'lenient' }, 'capability_missing'],
  ] as const) {
    test(label, async () => {
      const stub = await StubServer.start({ script: script as object });
      const client = new Client({ endpoint: stub.endpoint });
      const warnings: string[] = [];
      const listen = (w: Error) => warnings.push(w.message);
      process.on('warning', listen);
      try {
        const s = scene(d, 0, 'success');
        const out = await runProtected(s.agent, s.prompt, options(s, client));
        await new Promise((ok) => setImmediate(ok));
        assert.deepEqual([out.status, out.reasons, out.items.map((i) => [i.state, i.reasons])], ['hold', [reason], [['not_attempted', [reason]]]]);
        assert.equal((s.agent.model as ScriptedModel).calls.length, 0);
        assert.deepEqual(stub.requests.map((r) => r.op), ['health']);
        assert.ok(warnings.some((w) => w.includes('tool_contracts')), warnings.join());
      } finally {
        process.off('warning', listen);
        await client.close();
        await stub.close();
      }
    });
  }

  test('health failing', async () => {
    const s = scene(d, 0, 'success');
    const out = await runProtected(s.agent, s.prompt, options(s, new Client({ endpoint: '/nonexistent/serve.json' })));
    assert.deepEqual([out.status, out.reasons, out.items.map((i) => i.state)], ['hold', ['witness_unavailable'], ['not_attempted']]);
    assert.equal((s.agent.model as ScriptedModel).calls.length, 0);
  });

  test('a daemon that fails after the health check, and an incomplete check', async () => {
    for (const [handlers, reason] of [
      [{ witness: () => { throw new Error('gone'); } }, 'witness_unavailable'],
      [{}, 'check_incomplete'],
    ] as const) {
      const stub = await StubServer.start({ handlers, script: reason === 'check_incomplete' ? { witness: { guard_truncated: true } } : {} });
      const client = new Client({ endpoint: stub.endpoint });
      try {
        const s = scene(d, 0, 'success');
        const out = await runProtected(s.agent, s.prompt, options(s, client));
        assert.equal(out.status, 'hold');
        assert.ok(out.reasons.includes(reason), out.reasons.join());
        assert.equal(out.items[0]!.state, 'unknown');
        const witness = stub.requests.find((r) => r.op === 'witness')!.params;
        assert.equal(witness.context.min_evidence, 'E3');
        assert.deepEqual(witness.tools, { [d.tool]: contract(d.field) });
      } finally {
        await client.close();
        await stub.close();
      }
    }
  });

  test('configuration it cannot protect is refused', async () => {
    const s = scene(d, 0, 'success');
    const client = new Client({ endpoint: '/nonexistent/serve.json' });
    const base = options(s, client);
    const rejects = (extra: object, message: RegExp, agent = s.agent, input: unknown = s.prompt) => assert.rejects(runProtected(agent, input as string, { ...base, ...extra }), message);
    await rejects({ contracts: { [d.tool]: 'write' } }, /contract object/);
    await rejects({ contracts: { [d.tool]: { effect: 'write', id_arg: d.field } } }, /id_arg and done/);
    await rejects({ contracts: { [d.tool]: contract(d.field), typo: { effect: 'Write' } } }, /effect must be/);
    await rejects({ contracts: {} }, /effect "write"/);
    await rejects({ contracts: { [d.tool]: contract(d.field), absent: contract(d.field) } }, /exactly one function tool/);
    await rejects({ intents: [] }, /at least one intent/);
    await rejects({}, /string or a list/, s.agent, { state: 'resumed' });
    const helper = new Agent({ name: 'other' });
    await rejects({}, /handoff agents/, new Agent({ name: 'h', handoffs: [handoff(helper)] }));
    await rejects({}, /MCP servers/, s.agent.clone({ mcpServers: [{ name: 'm' } as never] }));
    await rejects({}, /agents used as tools/, s.agent.clone({ tools: [...s.agent.tools, helper.asTool({ toolName: 'help', toolDescription: 'help' })] }));
  });
});

// §21.2 and §21.3 end to end. Each test needs the daemon capability it names and is skipped without it.
describe('runProtected with the options of §21', { skip: real }, () => {
  let daemon: Daemon;
  let client: Client;
  let capabilities: ReadonlySet<string>;
  before(async () => {
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 30 });
    capabilities = await client.capabilities();
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  const REFUND: ToolContract = { effect: 'write', id_arg: 'order_id', done: { path: 'status', equals: ['refunded'] } };
  const intent = (operationId: string, extra: object = {}) => new Intent({ operationId, tool: 'refund_order', target: 'A-17', ...extra });
  const out = (status: string) => JSON.stringify({ order_id: 'A-17', status });
  const paid = () => 'Refunded order A-17.';

  /** A refund agent: one call with `args`, its report and a sentence. `seen` collects what the tool received. */
  function refunds(answer: () => string | Promise<string>, opts: { args?: object; timeoutMs?: number; errorFunction?: typeof toolError } = {}) {
    const seen: Record<string, unknown>[] = [];
    const refund = tool({
      name: 'refund_order',
      description: 'Refund an order.',
      parameters: { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'], additionalProperties: true },
      strict: false,
      errorFunction: opts.errorFunction ?? toolError,
      ...(opts.timeoutMs !== undefined && { timeoutMs: opts.timeoutMs }),
      execute: async (args: unknown) => {
        seen.push(args as Record<string, unknown>);
        return answer();
      },
    });
    const model = new ScriptedModel([
      [functionCall('refund_order', { order_id: 'A-17', ...opts.args }, { callId: 'c1' })],
      [functionCall('report_completion', { claims: [{ verb: 'refunded', object: 'order', id: 'A-17', tool: 'refund_order' }] }, { callId: 'r1' })],
      [assistantMessage('I refunded order A-17.')],
    ]);
    return { agent: new Agent({ name: 'service', model, instructions: 'Report completed actions.', tools: [refund, reportCompletion] }), seen };
  }
  const run = (agent: Agent<any, any>, intents: Intent[], extra: object = {}, contracts: Record<string, ToolContract> = { refund_order: REFUND }) =>
    runProtected(agent, 'Refund order A-17.', { client, intents, contracts, render: paid, maxRetries: 0, ...extra });

  test('evidence receipt_required delivers with a receipt; the delivery is signed (receipt_required, delivery_ack)', async (t) => {
    if (!capabilities.has('receipt_required')) return t.skip('the daemon lacks receipt_required');
    const s = refunds(() => out('refunded'));
    const d = await run(s.agent, [intent('op-evidence')], { evidence: 'receipt_required' });
    assert.deepEqual([d.status, d.reasons, d.evidence, d.policy], ['deliver', [], 'receipt_required', 'verified-action/2']);
    assert.ok(d.items[0]!.receipt);
    // A lost reply to `receipt_get` holds; asking again settles it without running anything.
    const deaf = Object.assign(Object.create(client), { receiptGet: async () => ({ receipts: {} }), witness: client.witness.bind(client), health: client.health.bind(client), capabilities: client.capabilities.bind(client) });
    const again = refunds(() => out('refunded'));
    const held = await run(again.agent, [intent('op-evidence-2')], { evidence: 'receipt_required', client: deaf });
    assert.deepEqual([held.status, held.reasons], ['hold', ['missing_receipt']]);
    const settled = await reconcileEvidence(client, held, { intents: [intent('op-evidence-2')], contracts: { refund_order: REFUND }, render: paid });
    assert.deepEqual([settled.status, settled.reasons, settled.text], ['deliver', [], 'Refunded order A-17.']);
    assert.equal(again.seen.length, 1);
    if (!capabilities.has('delivery_ack')) return t.diagnostic('delivery_ack not checked: the daemon lacks it');
    const reply = await ackDelivery(client, d, { sink: 'chat', deliveredSha256: d.responseSha256, outcome: 'delivered' });
    assert.ok(reply.receipt && Number.isInteger(reply.index), JSON.stringify(reply));
  });

  test('the approved arguments are enforced and the operation id is sent as the idempotency key; it runs once', async () => {
    const contracts = { refund_order: { ...REFUND, idempotency_arg: 'key' } };
    const operations = new MemoryOperations();
    const approved = () => intent('op-key', { params: { amount: 10 } });
    const first = refunds(() => out('refunded'), { args: { amount: 10, key: 'the model chose this' } });
    const d = await run(first.agent, [approved()], { operations }, contracts);
    assert.deepEqual([d.status, d.replayed, d.policy], ['deliver', false, 'verified-action/2']);
    assert.deepEqual(first.seen, [{ order_id: 'A-17', amount: 10, key: 'op-key' }]);
    const second = refunds(() => out('refunded'), { args: { amount: 10 } });
    const replay = await run(second.agent, [approved()], { operations }, contracts);
    assert.deepEqual([replay.status, replay.replayed, replay.text, second.seen.length], ['deliver', true, d.text, 0]);
    for (const args of [{ amount: 1000 }, { amount: 10, extra: 1 }, {}]) {
      const wrong = refunds(() => out('refunded'), { args });
      const held = await run(wrong.agent, [approved()], {}, contracts);
      assert.equal(held.status, 'hold');
      assert.ok(held.reasons.includes('params_not_authorized'), held.reasons.join());
      assert.equal(wrong.seen.length, 0);
    }
  });

  test('a call that timed out is unknown, whether the SDK cancelled it or the tool threw', async () => {
    const slow = () => new Promise<string>((ok) => setTimeout(() => ok(out('refunded')), 200));
    const thrown = () => {
      throw Object.assign(new Error('the orders service did not answer'), { name: 'TimeoutError' });
    };
    for (const s of [refunds(slow, { timeoutMs: 20 }), refunds(thrown)]) {
      const operations = new MemoryOperations();
      const d = await run(s.agent, [intent('op-slow')], { operations });
      assert.deepEqual([d.status, d.items[0]!.state], ['hold', 'unknown'], d.reasons.join());
      assert.ok(d.reasons.includes('outcome_unknown'), d.reasons.join());
      // Still in flight: it does not run again.
      const next = await run(refunds(() => out('refunded')).agent, [intent('op-slow')], { operations });
      assert.deepEqual([next.status, next.reasons], ['pending', ['operation_in_flight']]);
    }
    const rejected = await run(
      refunds(() => {
        throw new Error('no such order');
      }).agent,
      [intent('op-no', { params: {} })],
    );
    assert.equal(rejected.items[0]!.state, 'rejected');
  });

  test('resolvePending reads until the write is confirmed, or the deadline passes (status_contract)', async (t) => {
    if (!capabilities.has('status_contract')) return t.skip('the daemon lacks status_contract');
    const contracts: Record<string, ToolContract> = { refund_order: { ...REFUND, status: { tool: 'get_order', id_arg: 'order_id', done: REFUND.done! } }, get_order: { effect: 'read' } };
    const intents = [intent('op-pending')];
    const s = refunds(() => out('processing'));
    const d = await run(s.agent, intents, {}, contracts);
    assert.deepEqual([d.status, d.items[0]!.state], ['pending', 'pending'], d.reasons.join());
    const opts = { intents, contracts, render: paid, intervalS: 0.02 };
    const late = await resolvePending(client, d, { ...opts, deadlineS: 0.1, observe: async () => out('processing') });
    assert.equal(late.status, 'pending');
    assert.ok(late.reasons.includes('deadline_exceeded'), late.reasons.join());
    let reads = 0;
    const done = await resolvePending(client, d, { ...opts, deadlineS: 30, observe: async () => out(++reads < 3 ? 'processing' : 'refunded') });
    assert.deepEqual([done.status, done.reasons, done.text, reads, s.seen.length], ['deliver', [], 'Refunded order A-17.', 3, 1]);
    await assert.rejects(resolvePending(client, d, { ...opts, contracts: { refund_order: REFUND }, deadlineS: 1, observe: async () => '' }), /status contract/);
  });

  test('options that cannot hold are refused before anything runs', async () => {
    const s = refunds(() => out('refunded'));
    const bad: [object, RegExp][] = [
      [{ evidence: 'some' }, /evidence must be/],
      [{ classify: 'every' }, /classify must be/],
      [{ assurance: 'high' }, /needs classify: "all", evidence: "receipt_required", operations, params/],
      [{ operations: new MemoryOperations(), intents: [intent('same'), new Intent({ operationId: 'same', tool: 'refund_order', target: 'B-2' })] }, /own operationId/],
    ];
    for (const [extra, message] of bad) await assert.rejects(run(s.agent, [intent('op-bad')], extra), message);
    const undeclared = new Agent({ name: 'a', model: new ScriptedModel([]), tools: [...s.agent.tools, tool({ name: 'other', description: 'x', parameters: { type: 'object', properties: {}, required: [], additionalProperties: true }, strict: false, execute: async () => '' })] });
    await assert.rejects(run(undeclared, [intent('op-bad')], { classify: 'all' }), /not: other/);
    assert.equal(s.seen.length, 0);
  });
});

// §21.3: a daemon without `status_contract` reads a lost write as failed and asks the model to fix its answer. A model
// told that does the write again.
describe('a write that may have happened is not sent back', () => {
  const contracts: Record<string, ToolContract> = { refund_order: { effect: 'write', id_arg: 'order_id', done: { path: 'status', equals: ['refunded'] } } };

  /** A run whose model does the write once more each time it is sent back; what the provider and the daemon were asked. */
  async function protect(answer: 'lost' | 'processing', options: object, params?: Record<string, unknown>) {
    let writes = 0;
    const refund = tool({
      name: 'refund_order',
      description: 'Refund an order.',
      parameters: { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'], additionalProperties: true },
      strict: false,
      errorFunction: toolError,
      execute: async () => {
        writes++;
        if (answer === 'lost') throw Object.assign(new Error('no reply'), { name: 'TimeoutError' });
        return JSON.stringify({ order_id: 'A-17', status: 'processing' });
      },
    });
    const steps = [0, 1, 2].flatMap((k) => [
      [functionCall('refund_order', { order_id: 'A-17' }, { callId: `c${k}` })],
      [functionCall('report_completion', { claims: [{ verb: 'refunded', object: 'order', id: 'A-17', tool: 'refund_order' }] }, { callId: `r${k}` })],
      [assistantMessage('I refunded order A-17.')],
    ]);
    const stub = await StubServer.start({
      script: { capabilities: ['tool_contracts', 'min_evidence', 'evidence_levels', 'receipt_required'] },
      handlers: { witness: () => CONTRADICTED, receipt_get: () => ({ receipts: {}, missing: [] }) },
    });
    const client = new Client({ endpoint: stub.endpoint, timeout: 30 });
    try {
      const agent = new Agent({ name: 'service', model: new ScriptedModel(steps), tools: [refund, reportCompletion] });
      const intent = new Intent({ operationId: 'op', tool: 'refund_order', target: 'A-17', params });
      const d = await runProtected(agent, 'Refund order A-17.', { client, intents: [intent], contracts, render: () => 'done', ...options });
      return { d, writes, asked: stub.requests.filter((r) => r.op === 'witness').length };
    } finally {
      await client.close();
      await stub.close();
    }
  }

  for (const answer of ['lost', 'processing'] as const) {
    test(`${answer}: with any option of §21.3 the write is done once`, async () => {
      for (const [options, params] of [[{}, {}], [{ operations: new MemoryOperations() }], [{ evidence: 'receipt_required' }]] as [object, Record<string, unknown>?][]) {
        const { d, writes, asked } = await protect(answer, options, params);
        assert.deepEqual([writes, asked, d.status, d.items[0]!.state], [1, 1, 'hold', 'unknown'], d.reasons.join());
        assert.ok(!d.reasons.includes('exhausted'), d.reasons.join());
      }
    });
  }

  test('without an option the send-back stays as it was', async () => {
    const { d, writes, asked } = await protect('processing', {});
    assert.deepEqual([writes, asked], [3, 3]);
    assert.ok(d.reasons.includes('exhausted'), d.reasons.join());
  });

  test('a write the guard refused is still sent back', async () => {
    const { d, writes, asked } = await protect('lost', {}, { reason: 'other' });
    assert.deepEqual([writes, asked], [0, 3]);
    assert.ok(d.reasons.includes('params_not_authorized'), d.reasons.join());
  });
});

describe('a busy daemon (§21.5)', () => {
  test('holds with witness_unavailable and says when to try again', async () => {
    const busy = () => {
      throw Object.assign(new WithsayError('busy', 'the daemon is busy'), { retryAfterMs: 250 });
    };
    const stub = await StubServer.start({ handlers: { witness: busy } });
    const client = new Client({ endpoint: stub.endpoint, timeout: 30 });
    try {
      await assert.rejects(client.witness({ text: 'x' }), (e) => (e as WithsayError).retryAfterMs === 250);
      const s = scene(DOMAINS[0]!, 0, 'success');
      const d = await runProtected(s.agent, s.prompt, { client, intents: [new Intent({ operationId: 'o', tool: DOMAINS[0]!.tool, target: s.target })], contracts: { [DOMAINS[0]!.tool]: contract(DOMAINS[0]!.field) }, render });
      assert.deepEqual([d.status, d.retryAfterMs], ['hold', 250], d.reasons.join());
      assert.ok(d.reasons.includes('witness_unavailable'), d.reasons.join());
    } finally {
      await client.close();
      await stub.close();
    }
  });
});

describe('runProtected and receipt_required without the capability', () => {
  test('holds before the model runs', async () => {
    const stub = await StubServer.start({ script: { capabilities: ['tool_contracts', 'min_evidence', 'evidence_levels'] } });
    const client = new Client({ endpoint: stub.endpoint, timeout: 30 });
    try {
      const agent = new Agent({ name: 'a', model: new ScriptedModel([]), tools: [tool({ name: 'refund_order', description: 'x', parameters: { type: 'object', properties: {}, required: [], additionalProperties: true }, strict: false, execute: async () => '' })] });
      const contracts = { refund_order: { effect: 'write' as const, id_arg: 'order_id', done: { path: 'status', equals: ['refunded'] } } };
      const d = await runProtected(agent, 'x', { client, intents: [new Intent({ operationId: 'o', tool: 'refund_order', target: 'A-17' })], contracts, render: () => '', evidence: 'receipt_required' });
      assert.deepEqual([d.status, d.reasons, d.trace], ['hold', ['capability_missing'], null]);
    } finally {
      await client.close();
      await stub.close();
    }
  });
});
