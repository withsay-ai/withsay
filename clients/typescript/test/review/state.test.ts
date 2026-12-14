// State probes of the framework review (p.12, frameworks.md §21.4): the recorder's bounds and the session map.
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Agent, MemorySession, setTracingDisabled, tool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { Client, TraceRecorder, WitnessResult, type Trace, type WitnessParams } from 'withsay';
import { clearSessions, closeSession, lastResult, runVerified, withsayGuardrail } from 'withsay/openai-agents';
import type { Sessions as SessionMap } from '../../dist/sessions.js';
import { deferred } from './fails-today.js';

setTracingDisabled(true);

const { Sessions, MAX_SESSIONS } = (await import(new URL('../../dist/sessions.js', import.meta.url).href)) as { Sessions: typeof SessionMap; MAX_SESSIONS: number };

const call = (r: TraceRecorder, id: string, result: unknown = 'ok') => {
  r.start(id, 't', {});
  r.end(id, { result });
};
const ids = (r: TraceRecorder) => r.snapshot().calls.map((c) => c.id);

describe('TraceRecorder bounds', () => {
  test('exactly the call limit is full, one more is partial', () => {
    for (const [limit, r] of [[3, new TraceRecorder(3)], [5000, new TraceRecorder()]] as const) {
      for (let n = 0; n < limit; n++) call(r, `c${n}`);
      assert.deepEqual([r.snapshot().coverage, r.size], ['full', limit]);
      call(r, 'over');
      assert.deepEqual([r.snapshot().coverage, r.size], ['partial', limit]);
      assert.equal(ids(r)[0], 'c1');
    }
  });

  test('exactly the byte limit is full, one byte less is partial', () => {
    const fill = (r: TraceRecorder) => (call(r, 'a', 'é'.repeat(100)), call(r, 'b'), r);
    const bytes = fill(new TraceRecorder()).snapshot().calls.reduce((n, c) => n + Buffer.byteLength(JSON.stringify(c)) + 1, 0);
    assert.equal(fill(new TraceRecorder(10, bytes)).snapshot().coverage, 'full');
    const under = fill(new TraceRecorder(10, bytes - 1));
    assert.deepEqual([under.snapshot().coverage, ids(under)], ['partial', ['b']]);
  });

  test('a finished call goes before an older pending one', () => {
    const r = new TraceRecorder(2);
    r.start('pending', 't', {});
    call(r, 'done');
    call(r, 'new');
    assert.deepEqual([r.snapshot().coverage, ids(r)], ['partial', ['pending', 'new']]);
  });

  test('all pending: the oldest goes, and its late end does not bring it back', () => {
    const r = new TraceRecorder(2);
    for (const id of ['a', 'b', 'c']) r.start(id, 't', {});
    r.end('a', { result: 'late' });
    assert.deepEqual([r.snapshot().coverage, ids(r)], ['partial', ['b', 'c']]);
  });
});

/** A client that keeps each trace it is asked about and contradicts nothing. */
class Seen extends Client {
  readonly traces: Trace[] = [];
  override async witness(p: WitnessParams = {}): Promise<WitnessResult> {
    this.traces.push(p.trace as Trace);
    return new WitnessResult({ verdicts: [], contradicted: false, instruction: null, recorded: true, claims_source: 'report_completion' });
  }
}

/** An agent whose one call runs `during` while the run is in flight. */
function acting(callId: string, during: () => unknown = () => {}) {
  const act = tool({
    name: 'act',
    description: 'act',
    parameters: { type: 'object', properties: {}, required: [], additionalProperties: true },
    strict: false,
    execute: async () => {
      await during();
      return 'ok';
    },
  });
  const model = new ScriptedModel([[functionCall('act', {}, { callId })], [assistantMessage('Done.')]]);
  return new Agent({ name: 'a', model, tools: [act] });
}
const sessionOf = (sessionId: string) => new MemorySession({ sessionId });
const seenIds = (t: Trace) => t.calls.map((c) => c.id);

describe('session labels', () => {
  test('a label reused after eviction starts partial', async () => {
    clearSessions();
    const client = new Seen();
    const answer = (session: string) => withsayGuardrail({ session, client }).execute({ agentOutput: 'x', details: { output: [] } } as never);
    await answer('first');
    assert.equal(client.traces.at(-1)!.coverage, 'full');
    for (let n = 0; n < MAX_SESSIONS; n++) await answer(`other-${n}`);
    await answer('first');
    assert.equal(client.traces.at(-1)!.coverage, 'partial');
    clearSessions();
  });

  test('exactly the label limit evicts none, one more evicts the oldest', () => {
    const map = new Sessions<number>();
    for (let n = 0; n < MAX_SESSIONS; n++) map.set(`s${n}`, n);
    assert.deepEqual([map.size, map.has('s0'), map.dropped('s0')], [MAX_SESSIONS, true, false]);
    map.set('over', 0);
    assert.deepEqual([map.size, map.has('s0'), map.dropped('s0')], [MAX_SESSIONS, false, true]);
  });

  test('two overlapping runs on one label share one trace and lose no call', async () => {
    const client = new Seen();
    const gate = deferred();
    const slow = runVerified(acting('slow', () => gate.promise), 'go', { client, session: sessionOf('shared') });
    await runVerified(acting('fast'), 'go', { client, session: sessionOf('shared') });
    gate.resolve();
    await slow;
    assert.deepEqual(client.traces.map((t) => [t.coverage, seenIds(t)]), [['full', ['fast']], ['full', ['fast', 'slow']]]);
  });

  test('closeSession during a run: the run keeps its trace, the next turn starts partial', async (t) => {
    const client = new Seen();
    const session = sessionOf('closing');
    await runVerified(acting('c1'), 'go', { client, session });
    await runVerified(acting('c2', () => closeSession('closing')), 'go', { client, session });
    assert.deepEqual([client.traces[1]!.coverage, seenIds(client.traces[1]!)], ['full', ['c1', 'c2']]);
    t.diagnostic(`lastResult after a close mid-run: ${lastResult('closing') ? 'stored again by that run' : 'none'}`);
    await runVerified(acting('c3'), 'go', { client, session });
    assert.deepEqual([client.traces[2]!.coverage, seenIds(client.traces[2]!)], ['partial', ['c3']]);
  });

  test('200,000 labels: every evicted one is known; some fresh ones start partial', (t) => {
    const map = new Sessions<number>();
    const labels = 200_000;
    let fresh = 0;
    for (let n = 0; n < labels; n++) {
      if (map.dropped(`s${n}`)) fresh++;
      map.set(`s${n}`, n);
    }
    assert.equal(map.size, MAX_SESSIONS);
    for (let n = 0; n < labels - MAX_SESSIONS; n++) assert.ok(map.dropped(`s${n}`), `s${n}`);
    let after = 0;
    for (let n = 0; n < 10_000; n++) if (map.dropped(`new${n}`)) after++;
    t.diagnostic(`fresh labels that start partial: ${((100 * fresh) / labels).toFixed(2)}% of the 200,000, ${(after / 100).toFixed(2)}% of those after them`);
    assert.ok(after < 1500, `${after}`);
  });
});
