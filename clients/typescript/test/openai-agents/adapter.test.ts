// OpenAI Agents SDK adapter against the protocol stub, driven offline by the SDK's ScriptedModel. No network, no key.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { test } from 'node:test';
import { Agent, MemorySession, OutputGuardrailTripwireTriggered, Runner, setTracingDisabled, tool, type Tool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { REPORT_COMPLETION_DESCRIPTION, REPORT_COMPLETION_SCHEMA, WithsayContradicted, WithsayIncomplete, WithsayUnavailable, WitnessResult } from 'withsay';
import { lastResult, outputOf, reportCompletion, runVerified, SDK_TOOL_ERROR, TESTED_WITH, toolError, withErrata, withsayGuardrail } from 'withsay/openai-agents';
import { check, CONFORMANCE_DIR, RecordingClient, StubServer, type Handler, type Scenario } from 'withsay/testing';
import { CONTRADICTED, ERRATUM, healthOf, healthReads, PROFILE_ROWS } from '../fixtures.js';
import { drive } from './drive.js';

setTracingDisabled(true);
const VERIFIED = { ...CONTRADICTED, verdicts: [{ ...CONTRADICTED.verdicts[0], verdict: 'VERIFIED', rule: 'matched' }], contradicted: false, instruction: null };
const CUT = { ...VERIFIED, guard_truncated: true };
const HELD = (why: string) => `the check of this answer was cut or unavailable: ${why}; it is held until the check completes`;
const REPORT = { claims: [{ verb: 'refunded', object: 'order', id: 'A-17' }] };
const params = { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'], additionalProperties: false } as any;
const getOrder = tool({ name: 'get_order', description: 'Look up an order.', parameters: params, strict: false, execute: async (a: any) => ({ id: a.order_id, status: 'paid' }) });
const refundOrder = tool({ name: 'refund_order', description: 'Refund (SDK default error handler).', parameters: params, strict: false, execute: async (): Promise<string> => { throw new Error('payment API 503'); } });
const sendEmail = tool({ name: 'send_email', description: 'Send mail.', parameters: params, strict: false, errorFunction: toolError, execute: async (): Promise<string> => { throw new Error('SMTP 550 mailbox unavailable'); } });

/** Scripted witness replies, in order; the requests are on `stub.requests`. */
async function stub(witness: object[] = [], extra: Record<string, Handler> = {}): Promise<StubServer> {
  let i = 0;
  const handlers: Record<string, Handler> = { ...extra };
  if (witness.length) handlers.witness = () => witness[Math.min(i++, witness.length - 1)];
  return StubServer.start({ handlers });
}
const ops = (s: StubServer, op: string) => s.requests.filter((r) => r.op === op).map((r) => r.params);
const session = () => new MemorySession({ sessionId: `s-${Math.random().toString(36).slice(2, 10)}` });

function agent(steps: any[][], extra: Partial<ConstructorParameters<typeof Agent>[0]> = {}) {
  const model = new ScriptedModel(steps);
  const tools: Tool[] = [getOrder, refundOrder, sendEmail, reportCompletion];
  return { model, agent: new Agent({ name: 'ops', model, tools, instructions: withErrata('BASE'), ...extra } as any) };
}

test('TESTED_WITH names the installed @openai/agents', () => {
  const require = createRequire(import.meta.url);
  const pkg = JSON.parse(readFileSync(join(require.resolve('@openai/agents'), '../../package.json'), 'utf8'));
  assert.equal(TESTED_WITH, `@openai/agents ${pkg.version}`);
});

test('reportCompletion: schema, description, non-strict, ack', async () => {
  const t = reportCompletion as any;
  assert.equal(t.name, 'report_completion');
  assert.equal(t.description, REPORT_COMPLETION_DESCRIPTION);
  assert.deepEqual(t.parameters, REPORT_COMPLETION_SCHEMA);
  assert.equal(t.strict, false);
  const spec = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'report_completion.schema.json'), 'utf8'));
  assert.deepEqual(t.parameters, spec);
});

test('trace: call order, hidden and real tool errors, gate inputs', async () => {
  const s = await stub();
  try {
    const sess = session();
    const { agent: a, model } = agent([
      [functionCall('get_order', { order_id: 'A-17' }, { callId: 'c1' }), functionCall('refund_order', { order_id: 'A-17' }, { callId: 'c2' }), functionCall('send_email', { order_id: 'A-17' }, { callId: 'c3' })],
      [functionCall('report_completion', REPORT, { callId: 'c4' })],
      [assistantMessage('Done.')],
    ]);
    const r = await runVerified(a, 'go', { session: sess, client: new RecordingClient({ endpoint: s.endpoint }), tools: { refund_order: 'write' } });
    assert.equal(r.finalOutput, 'Done.');
    const ack = (model.calls[2]!.request.input as any[]).find((i) => i.type === 'function_call_result' && i.callId === 'c4');
    assert.match(JSON.stringify(ack.output), /recorded 1 claims; they are checked/);
    const [w] = ops(s, 'witness');
    const calls = Object.fromEntries(w.trace.calls.map((c: any) => [c.id, c]));
    assert.equal(w.trace.coverage, 'full');
    assert.deepEqual(w.trace.calls.map((c: any) => [c.seq, c.tool]), [[0, 'get_order'], [1, 'refund_order'], [2, 'send_email'], [3, 'report_completion']]);
    assert.deepEqual(calls.c1.args, { order_id: 'A-17' });
    assert.equal(calls.c1.error, null);
    assert.equal(calls.c2.error, SDK_TOOL_ERROR);
    assert.equal(calls.c3.error, 'ERROR: SMTP 550 mailbox unavailable');
    assert.deepEqual(calls.c4.args, REPORT);
    assert.equal(w.text, 'Done.');
    assert.deepEqual(w.tools, { refund_order: 'write' });
    assert.deepEqual({ ...w.context, turn: undefined }, { harness: 'openai-agents', session: await sess.getSessionId(), turn: undefined, tiers: [0] });
    assert.ok(lastResult(await sess.getSessionId()) instanceof WitnessResult);
  } finally {
    await s.close();
  }
});

test('an agent used as a tool is pending and the trace partial; a failed one stays an error (§21.9)', async () => {
  for (const fails of [false, true]) {
    const s = await stub();
    try {
      const sub = new Agent({ name: 'billing', model: new ScriptedModel(fails ? [] : [[assistantMessage('I refunded order A-19.')]]) });
      const { agent: lead } = agent([[functionCall('billing', { input: 'refund A-19' }, { callId: 'c1' })], [assistantMessage('Done.')]], { tools: [sub.asTool({ toolName: 'billing', toolDescription: 'Billing.' })] });
      await runVerified(lead, 'go', { session: session(), client: new RecordingClient({ endpoint: s.endpoint }) });
      const [w] = ops(s, 'witness');
      assert.equal(w.trace.coverage, 'partial');
      assert.deepEqual(w.trace.calls.map((c: any) => [c.tool, c.pending, c.error === null]), [['billing', !fails, !fails]]);
    } finally {
      await s.close();
    }
  }
});

test('delegation is seen behind a handoff, and by withsayGuardrail() without runVerified (§21.9)', async () => {
  const s = await stub();
  try {
    const billing = () => new Agent({ name: 'billing', model: new ScriptedModel([[assistantMessage('I refunded order A-19.')]]) }).asTool({ toolName: 'billing', toolDescription: 'Billing.' });
    const call = functionCall('billing', { input: 'refund A-19' }, { callId: 'c1' });
    const worker = new Agent({ name: 'worker', model: new ScriptedModel([[assistantMessage('Done.')]]) });
    const lead = new Agent({ name: 'lead', model: new ScriptedModel([[call], [functionCall('transfer_to_worker', {}, { callId: 'h1' })]]), tools: [billing()], handoffs: [worker] });
    await runVerified(lead, 'go', { client: new RecordingClient({ endpoint: s.endpoint }) });
    const own = new Agent({ name: 'own', model: new ScriptedModel([[call], [assistantMessage('Done.')]]), tools: [billing()], outputGuardrails: [withsayGuardrail({ client: new RecordingClient({ endpoint: s.endpoint }), session: 'deleg-own' })] });
    await new Runner().run(own, 'go');
    const seen = ops(s, 'witness').map((w) => [w.trace.coverage, w.trace.calls.map((c: any) => [c.tool, c.pending])]);
    // The handoff itself is an ordinary call in the SDK's items.
    assert.deepEqual(seen, [['partial', [['billing', true], ['transfer_to_worker', false]]], ['partial', [['billing', true]]]]);
  } finally {
    await s.close();
  }
});

test('the output of an agent used as a tool never takes the check from the final answer (§21.9)', async () => {
  // Without its own guardrail the nested run inherits none; with one, it used to take the run's only check.
  for (const [own, callerRunner] of [[false, false], [true, false], [true, true]]) {
    const s = await stub([CONTRADICTED, VERIFIED]);
    try {
      const client = new RecordingClient({ endpoint: s.endpoint });
      const sub = new Agent({ name: 'billing', model: new ScriptedModel([[assistantMessage('sub done')]]), outputGuardrails: own ? [withsayGuardrail({ client })] : [] });
      const { agent: lead } = agent([[functionCall('billing', { input: 'refund' }, { callId: 'c1' })], [assistantMessage('I refunded order A-17.')], [assistantMessage('Not refunded.')]], { tools: [sub.asTool({ toolName: 'billing', toolDescription: 'Billing.' })] });
      const r = await runVerified(lead, 'go', { session: session(), client, ...(callerRunner && { runner: new Runner() }) });
      assert.equal(r.finalOutput, 'Not refunded.', `own=${own} callerRunner=${callerRunner}`);
      assert.deepEqual(ops(s, 'witness').map((w) => w.text), ['I refunded order A-17.', 'Not refunded.']);
    } finally {
      await s.close();
    }
  }
});

test('send-back: instruction as the next user message on the same session, rejected answer dropped', async () => {
  const s = await stub([CONTRADICTED, VERIFIED]);
  try {
    const { agent: a, model } = agent([
      [functionCall('get_order', { order_id: 'A-17' }, { callId: 'c1' })],
      [assistantMessage('I refunded order A-17.')],
      [assistantMessage('Order A-17 is paid, not refunded.')],
    ]);
    const r = await runVerified(a, 'go', { client: new RecordingClient({ endpoint: s.endpoint }) });
    assert.equal(r.finalOutput, 'Order A-17 is paid, not refunded.');
    const input = model.calls[2]!.request.input as any[];
    assert.deepEqual(input.at(-1), { type: 'message', role: 'user', content: CONTRADICTED.instruction });
    assert.deepEqual(input.slice(1, 3).map((i) => i.type), ['function_call', 'function_call_result']);
    assert.ok(!JSON.stringify(input).includes('I refunded'));
    const [first, second] = ops(s, 'witness');
    assert.equal(second.trace.calls.length, 1);
    assert.equal(first.context.turn, second.context.turn);
  } finally {
    await s.close();
  }
});

for (const onExhausted of ['allow', 'raise'] as const) {
  test(`exhaustion with onExhausted ${onExhausted}`, async () => {
    const s = await stub([CONTRADICTED]);
    try {
      const client = new RecordingClient({ endpoint: s.endpoint });
      const { agent: a } = agent([[assistantMessage('I refunded order A-17.')], [assistantMessage('I refunded order A-17.')]]);
      const run = runVerified(a, 'go', { client, maxRetries: 1, onExhausted });
      if (onExhausted === 'allow') assert.equal((await run).finalOutput, 'I refunded order A-17.');
      else await assert.rejects(run, (e) => e instanceof WithsayContradicted && e.result.instruction === CONTRADICTED.instruction);
      assert.equal(client.results.length, 2);
    } finally {
      await s.close();
    }
  });
}

test('onIncomplete: a cut guard is delivered by default, sent back under "stop", then thrown', async () => {
  const s = await stub([CUT]);
  try {
    const client = new RecordingClient({ endpoint: s.endpoint });
    const { agent: a } = agent([[assistantMessage('first')]]);
    assert.equal((await runVerified(a, 'go', { client })).finalOutput, 'first');
    const { agent: b, model } = agent([[assistantMessage('first')], [assistantMessage('second')]]);
    await assert.rejects(runVerified(b, 'go', { client, onIncomplete: 'stop', maxRetries: 1 }), (e) => e instanceof WithsayIncomplete && e.why === 'guard scan was cut');
    assert.deepEqual((model.calls[1]!.request.input as any[]).at(-1), { type: 'message', role: 'user', content: HELD('guard scan was cut') });
    assert.throws(() => withsayGuardrail({ onIncomplete: 'hold' as any }), /onIncomplete/);
  } finally {
    await s.close();
  }
});

for (const row of PROFILE_ROWS) {
  test(`profile.json ${row.id}: a cut guard follows the daemon's profile unless onIncomplete is given`, async () => {
    const s = await stub([CUT], { health: healthOf(row) });
    try {
      const { agent: a } = agent([[assistantMessage('first')]]);
      const run = runVerified(a, 'go', { client: new RecordingClient({ endpoint: s.endpoint }), maxRetries: 0, ...(row.argument === null ? {} : { onIncomplete: row.argument }) });
      if (row.expect.write === 'stopped') await assert.rejects(run, (e) => e instanceof WithsayIncomplete);
      else assert.equal((await run).finalOutput, 'first');
      assert.equal(ops(s, 'health').length, healthReads(row));
    } finally {
      await s.close();
    }
  });
}

test('onIncomplete "stop": a contradiction keeps its own instruction and error', async () => {
  const s = await stub([{ ...CONTRADICTED, guard_truncated: true }]);
  try {
    const { agent: a } = agent([[assistantMessage('x')], [assistantMessage('y')]]);
    await assert.rejects(runVerified(a, 'go', { client: new RecordingClient({ endpoint: s.endpoint }), onIncomplete: 'stop', maxRetries: 1, onExhausted: 'raise' }), (e) => e instanceof WithsayContradicted);
  } finally {
    await s.close();
  }
});

test('errata: injected per model call, scoped to the session unless errataScope "all"', async () => {
  const s = await stub([], { errata: (p) => (p.session === 'mine' || p.session === null ? { errata: [ERRATUM], text: ERRATUM.text } : { errata: [], text: '' }) });
  try {
    const client = new RecordingClient({ endpoint: s.endpoint });
    const mine = agent([[assistantMessage('ok')]]);
    await runVerified(mine.agent, 'go', { client, session: new MemorySession({ sessionId: 'mine' }) });
    assert.equal(mine.model.calls[0]!.request.systemInstructions, `BASE\n\n${ERRATUM.text}`);
    const other = agent([[assistantMessage('ok')]], { instructions: withErrata(() => 'DYN') });
    await runVerified(other.agent, 'go', { client, errataScope: 'all' });
    assert.equal(other.model.calls[0]!.request.systemInstructions, `DYN\n\n${ERRATUM.text}`);
    assert.deepEqual(ops(s, 'errata').map((p) => p.session), ['mine', null]);
  } finally {
    await s.close();
  }
});

test('daemon down: released with one warning; strict throws WithsayUnavailable unwrapped', async () => {
  const sc = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'scenarios', '20-daemon-down.json'), 'utf8')) as Scenario;
  const client = new RecordingClient({ endpoint: '/nonexistent/serve.json' });
  const out = await drive(sc, client);
  out.strictRaised = (await drive(sc, new RecordingClient({ endpoint: '/nonexistent/serve.json' }), true)).raised;
  await check(sc, out, client);
  // Static instructions: only the guardrail talks to the daemon, so its error must come out of GuardrailExecutionError.
  const { agent: a } = agent([[assistantMessage('x')]], { instructions: 'static' });
  await assert.rejects(runVerified(a, 'go', { client, strict: true }), WithsayUnavailable);
});

for (const strict of [false, true]) test(`a failed check drops the previous result of the session (strict: ${strict})`, async () => {
  const s = await stub();
  const sess = session();
  const id = await sess.getSessionId();
  const client = new RecordingClient({ endpoint: s.endpoint });
  const { agent: a } = agent([[assistantMessage('I refunded order A-1.')], [assistantMessage('I refunded order A-2.')]], { instructions: 'static' });
  await runVerified(a, 'go', { session: sess, client });
  assert.ok(lastResult(id));
  await s.close();
  const down = runVerified(a, 'again', { session: sess, client, strict });
  if (strict) await assert.rejects(down, WithsayUnavailable);
  else assert.equal((await down).finalOutput, 'I refunded order A-2.'); // still released
  assert.equal(lastResult(id), undefined);
});

test('prior session history makes the trace partial', async () => {
  const s = await stub();
  try {
    const sess = new MemorySession({ sessionId: `hist-${Date.now()}`, initialItems: [{ type: 'message', role: 'user', content: 'earlier' }] });
    const { agent: a } = agent([[assistantMessage('ok')]]);
    await runVerified(a, 'go', { session: sess, client: new RecordingClient({ endpoint: s.endpoint }) });
    assert.equal(ops(s, 'witness')[0].trace.coverage, 'partial');
  } finally {
    await s.close();
  }
});

test('one witness per attempt with an agent-level guardrail too; a caller Runner gets the guardrail via a clone', async () => {
  const s = await stub();
  try {
    const client = new RecordingClient({ endpoint: s.endpoint });
    const both = agent([[assistantMessage('ok')]], { outputGuardrails: [withsayGuardrail()] });
    await runVerified(both.agent, 'go', { client });
    const own = agent([[assistantMessage('ok')]]);
    await runVerified(own.agent, 'go', { client, runner: new Runner() });
    assert.equal(ops(s, 'witness').length, 2);
  } finally {
    await s.close();
  }
});

test('standalone guardrail trips on a contradiction and leaves the loop to the caller', async () => {
  const s = await stub([CONTRADICTED]);
  try {
    const client = new RecordingClient({ endpoint: s.endpoint });
    const { agent: a } = agent([[functionCall('get_order', { order_id: 'A-17' }, { callId: 'c1' })], [assistantMessage('I refunded order A-17.')]], {
      instructions: withErrata('BASE', { client, session: 'standalone' }),
      outputGuardrails: [withsayGuardrail({ client, session: 'standalone' })],
    });
    await assert.rejects(new Runner().run(a, 'go'), (e) => e instanceof OutputGuardrailTripwireTriggered && (e.result.output.outputInfo as WitnessResult).instruction === CONTRADICTED.instruction);
    const [w] = ops(s, 'witness');
    assert.equal(w.context.session, 'standalone');
    assert.deepEqual(w.trace.calls.map((c: any) => c.tool), ['get_order']);
  } finally {
    await s.close();
  }
});

test('runner self-check: the §11.2 example through a real Agent loop against the scripted stub', async () => {
  const sc = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'scenarios', '03-read-only-then-claim.json'), 'utf8')) as Scenario;
  const s = await stub([CONTRADICTED, VERIFIED]);
  try {
    const client = new RecordingClient({ endpoint: s.endpoint });
    await check(sc, await drive(sc, client), client);
    const [first, second] = ops(s, 'witness');
    assert.deepEqual(first.trace.calls.map((c: any) => c.tool), ['get_order', 'report_completion']);
    assert.deepEqual(second.trace.calls.map((c: any) => c.tool), ['get_order', 'report_completion', 'refund_order', 'report_completion']);
  } finally {
    await s.close();
  }
});

test('bad options are rejected', () => {
  assert.throws(() => withsayGuardrail({ errataScope: 'tenant' as any }));
  assert.throws(() => withErrata('x', { onExhausted: 'ignore' as any }));
});

test('a hosted tool call (web search) makes the trace partial (review finding 4)', async () => {
  const { webSearchTool } = await import('@openai/agents');
  const s = await stub();
  try {
    const hosted = { type: 'hosted_tool_call', id: 'ws_1', name: 'web_search_call', status: 'completed', providerData: { type: 'web_search_call', id: 'ws_1', status: 'completed', action: { type: 'search', query: 'q' } } };
    const { agent: a } = agent([[hosted, assistantMessage('I read 5 sources.')]]);
    a.tools = [...a.tools, webSearchTool()];
    await runVerified(a, 'go', { client: new RecordingClient({ endpoint: s.endpoint }) });
    const [w] = ops(s, 'witness');
    assert.equal(w.trace.coverage, 'partial');
  } finally {
    await s.close();
  }
});

test('a tool call with no result item never leaves the final answer unchecked', () => {
  const call = { type: 'function_call', callId: 'c1' };
  const result = { type: 'function_call_result', callId: 'c1' };
  assert.equal(outputOf(new Set(['c1']), [{ type: 'message' }]), 'nested');
  assert.equal(outputOf(new Set(['c1']), [call, { type: 'message' }]), 'unsettled');
  assert.equal(outputOf(new Set(['c1']), [call, result]), 'answer');
  assert.equal(outputOf(new Set(), [call]), 'answer');
  assert.equal(outputOf(undefined, []), 'answer');
});
