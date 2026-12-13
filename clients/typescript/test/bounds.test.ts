// Bounded session state (frameworks.md §20.4): the recorder, and the adapters' per-session registries.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Agent, MemorySession, setTracingDisabled, tool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { HumanMessage, AIMessage } from 'langchain';
import { Client, TraceRecorder, WitnessResult, type Trace, type WitnessParams } from 'withsay';
import { withsayHooks } from 'withsay/claude-agent-sdk';
import { lastResult as langchainResult, withsayMiddleware } from 'withsay/langchain';
import { clearSessions, closeSession, lastResult, runVerified, withsayGuardrail } from 'withsay/openai-agents';

setTracingDisabled(true);

test('10,000 calls: at most 5,000 are kept and the trace is partial', () => {
  const r = new TraceRecorder();
  for (let i = 0; i < 10_000; i++) {
    r.start(`c${i}`, 't', { i });
    r.end(`c${i}`, { result: 'ok' });
  }
  const t = r.snapshot();
  assert.equal(r.size, 5000);
  assert.equal(t.coverage, 'partial');
  assert.equal(t.calls[0]!.id, 'c5000');
  assert.equal(t.calls.at(-1)!.id, 'c9999');
});

test('the byte bound drops the oldest ended call and keeps pending ones', () => {
  const r = new TraceRecorder(100, 1500);
  r.start('waiting', 't', {});
  for (let i = 0; i < 20; i++) {
    r.start(`c${i}`, 't', {});
    r.end(`c${i}`, { result: 'x'.repeat(300) });
  }
  const ids = r.snapshot().calls.map((c) => c.id);
  assert.equal(ids[0], 'waiting');
  assert.ok(ids.includes('c19') && !ids.includes('c0') && ids.length < 6, ids.join());
  assert.equal(r.snapshot().coverage, 'partial');
});

test('when every call is pending the oldest goes, and its late end is harmless', () => {
  const r = new TraceRecorder(2);
  for (const id of ['a', 'b', 'c']) r.start(id, 't', {});
  r.end('a', { result: 1 });
  assert.deepEqual(r.snapshot().calls.map((c) => c.id), ['b', 'c']);
  assert.equal(r.snapshot().coverage, 'partial');
});

test('a huge string is cut as it arrives and still reported as truncated', () => {
  const r = new TraceRecorder();
  r.start('a', 't', { v: 'x'.repeat(10_000) });
  r.end('a', { result: 'y'.repeat(10_000) });
  const [c] = r.snapshot().calls;
  assert.equal((c!.result as string).length, 4096);
  assert.equal(c!.truncated, true);
  assert.equal(r.snapshot().coverage, 'full');
});

/** A client that answers `witness` from memory and keeps the last trace sent. */
class Fake extends Client {
  sent: Trace | undefined;
  override async witness(p: WitnessParams = {}): Promise<WitnessResult> {
    this.sent = p.trace as Trace;
    return new WitnessResult({ verdicts: [], contradicted: false, instruction: null, recorded: false, claims_source: 'none' });
  }
  override async errata(): Promise<any> {
    return { text: '', errata: [], notices: [] };
  }
}

test('openai-agents: 100,000 session labels keep 1,024; a reused evicted label is partial', async () => {
  const client = new Fake();
  clearSessions();
  const run = (session: string) => withsayGuardrail({ client, session, onIncomplete: 'proceed' }).execute({ agentOutput: 'ok', details: { output: [] } } as never);
  await run('first');
  assert.equal(client.sent!.coverage, 'full');
  for (let i = 0; i < 100_000; i++) await run(`s${i}`);
  let kept = 0;
  for (let i = 0; i < 100_000; i++) if (lastResult(`s${i}`)) kept++;
  assert.equal(kept, 1024);
  assert.equal(lastResult('first'), undefined);
  await run('first');
  assert.equal(client.sent!.coverage, 'partial');
  // Only a label that may have been evicted: a session nobody has seen is still whole, so its claims can be contradicted.
  await run('brand-new');
  assert.equal(client.sent!.coverage, 'full');
  // The same holds under runVerified, whatever the session's own history says.
  for (const [sessionId, coverage] of [['s1', 'partial'], ['another-new', 'full']] as const) {
    const agent = new Agent({ name: 'a', model: new ScriptedModel([[assistantMessage('ok')]]) });
    await runVerified(agent, 'go', { client, onIncomplete: 'proceed', session: new MemorySession({ sessionId }) });
    assert.equal(client.sent!.coverage, coverage, sessionId);
  }
  closeSession('first');
  assert.equal(lastResult('first'), undefined);
  assert.ok(lastResult('s99999'));
  clearSessions();
  assert.equal(lastResult('s99999'), undefined);
});

test('claude-agent-sdk: a session whose recorder was dropped comes back partial', async () => {
  const client = new Fake();
  const hooks = withsayHooks({ client, onIncomplete: 'proceed' });
  const fire = (event: keyof typeof hooks, session_id: string, rest: object = {}) =>
    hooks[event]![0]!.hooks[0]!({ session_id, hook_event_name: event, ...rest } as never, undefined, { signal: new AbortController().signal });
  const read = (sid: string) => fire('PreToolUse', sid, { tool_name: 'Read', tool_input: {}, tool_use_id: 't1' });
  await read('first');
  await fire('Stop', 'first');
  assert.equal(client.sent!.coverage, 'full');
  for (let i = 0; i < 1024; i++) await read(`s${i}`);
  await fire('Stop', 'first');
  assert.equal(client.sent!.coverage, 'partial');
  await read('brand-new');
  await fire('Stop', 'brand-new');
  assert.equal(client.sent!.coverage, 'full');
});

test('langchain: an evicted thread comes back partial, a new one full', async () => {
  const client = new Fake();
  const mw = withsayMiddleware({ client, onIncomplete: 'proceed' }) as any;
  const fresh = { messages: [new HumanMessage('go')] };
  const start = (thread_id: string) => mw.beforeAgent(fresh, { configurable: { thread_id } });
  const check = async (sid: string) => mw.afterModel.hook({ messages: [new AIMessage('done')], _withsay_session: sid }, {});
  start('first');
  await check('first');
  assert.equal(client.sent!.coverage, 'full');
  for (let i = 0; i < 1024; i++) start(`s${i}`);
  start('first');
  await check('first');
  assert.equal(client.sent!.coverage, 'partial');
  assert.ok(langchainResult('first'));
  start('brand-new');
  await check('brand-new');
  assert.equal(client.sent!.coverage, 'full');
});

test('openai-agents: a first run that stops before the check leaves the next one partial', async () => {
  const client = new Fake();
  const send = tool({ name: 'send', description: 'send', parameters: { type: 'object', properties: {}, required: [], additionalProperties: true }, strict: false, needsApproval: true, execute: async () => 'ok' });
  const model = new ScriptedModel([[functionCall('send', {}, { callId: 'a' })], [assistantMessage('done')]]);
  const agent = new Agent({ name: 'a', model, tools: [send] });
  const session = new MemorySession({ sessionId: 'interrupted' });
  const opts = { client, session, onIncomplete: 'proceed' as const };
  assert.equal((await runVerified(agent, 'go', opts)).interruptions.length, 1);
  assert.equal(client.sent, undefined);
  await runVerified(agent, 'again', opts);
  assert.equal(client.sent!.coverage, 'partial');
});
