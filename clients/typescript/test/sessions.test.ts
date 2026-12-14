// The process budget for session state (frameworks.md §21.4): the byte limit, running recorders, scopes and the
// evicted-label filter.
import assert from 'node:assert/strict';
import { afterEach, describe, test } from 'node:test';
import { Agent, MemorySession, setTracingDisabled } from '@openai/agents';
import { assistantMessage, ScriptedModel } from '@openai/agents/testing';
import { Client, configureSessions, TraceRecorder, WitnessResult, type WitnessParams } from 'withsay';
import { closeSession, lastResult, runVerified } from 'withsay/openai-agents';
import type { Sessions as SessionMap, sessionKey as SessionKey } from '../dist/sessions.js';

const { Sessions, sessionKey, MAX_SESSIONS } = (await import(new URL('../dist/sessions.js', import.meta.url).href)) as { Sessions: typeof SessionMap; sessionKey: typeof SessionKey; MAX_SESSIONS: number };

const call = (r: TraceRecorder, id: string, size = 100) => {
  r.start(id, 't', {});
  r.end(id, { result: 'x'.repeat(size) });
};
/** A recorder holding one call, and what one such recorder measures. */
const full = (size = 100) => {
  const r = new TraceRecorder();
  call(r, 'c', size);
  return r;
};
const ONE = full().bytes;
const ids = (r: TraceRecorder) => r.snapshot().calls.map((c) => c.id);

afterEach(() => configureSessions());

describe('configureSessions', () => {
  test('bytes counts the JSON of the calls held', () => {
    const r = full();
    assert.equal(r.bytes, r.snapshot().calls.reduce((n, c) => n + Buffer.byteLength(JSON.stringify(c)) + 1, 0));
  });

  test('over the byte limit the least recently used label goes first, and starts partial again', () => {
    configureSessions({ maxBytes: 2 * ONE });
    const map = new Sessions<TraceRecorder>();
    map.set('a', full());
    map.set('b', full());
    map.get('a'); // b is now the least recently used
    map.set('c', full());
    assert.deepEqual([...map.keys()].sort(), ['a', 'c']);
    assert.deepEqual([map.dropped('b'), map.dropped('a')], [true, false]);
  });

  test('a call that grows a stored recorder counts, and a running one is not evicted', () => {
    configureSessions({ maxBytes: 3 * ONE });
    const map = new Sessions<TraceRecorder>();
    const running = full();
    map.set('running', running);
    running.beginRun(running);
    map.set('idle', full());
    const last = full();
    map.set('last', last);
    call(last, 'd');
    assert.deepEqual([...map.keys()].sort(), ['last', 'running']);
  });

  test('with only running ones left the largest drops its oldest calls and is partial', () => {
    configureSessions({ maxBytes: 3 * ONE });
    const map = new Sessions<TraceRecorder>();
    const big = full();
    const small = full();
    for (const [k, r] of [['big', big], ['small', small]] as const) {
      map.set(k, r);
      r.beginRun(k);
    }
    call(big, 'd');
    assert.equal(big.snapshot().coverage, 'full');
    call(big, 'e');
    assert.deepEqual([map.size, ids(big), big.snapshot().coverage], [2, ['d', 'e'], 'partial']);
    assert.deepEqual([ids(small), small.snapshot().coverage], [['c'], 'full']);
  });

  test('maxSessions, and a running recorder outlives an older idle one', () => {
    configureSessions({ maxSessions: 2 });
    const map = new Sessions<TraceRecorder>();
    const running = full();
    map.set('running', running);
    running.beginRun(1);
    map.set('idle', full());
    map.set('new', full());
    assert.deepEqual([...map.keys()], ['running', 'new']);
    running.endRun(1);
    map.set('newer', full());
    assert.deepEqual([...map.keys()], ['new', 'newer']);
  });

  test('deleting a running label leaves a partial one in its place; deleting that forgets it', () => {
    const map = new Sessions<TraceRecorder>();
    const r = full();
    map.set('a', r);
    r.beginRun(1);
    map.delete('a');
    assert.deepEqual([map.get('a') === r, map.get('a')!.snapshot().coverage], [false, 'partial']);
    map.delete('a');
    assert.equal(map.has('a'), false);
  });

  test('limits under 1 are refused', () => {
    for (const bad of [{ maxSessions: 0 }, { maxBytes: 0 }, { maxSessions: 1.5 }]) assert.throws(() => configureSessions(bad), /at least 1/);
  });
});

describe('scope', () => {
  test('one label in two scopes is two sessions, and no unscoped label reads as a scoped one', () => {
    assert.equal(sessionKey(undefined, 's'), 's');
    assert.equal(sessionKey('a', 's'), 'a\x1fs');
    assert.equal(new Set([sessionKey('a', 's'), sessionKey('b', 's'), sessionKey(null, 's'), sessionKey(null, 'a\x1fs')]).size, 4);
    for (const bad of ['', 'a\x1fb']) assert.throws(() => sessionKey(bad, 's'), /scope/);
  });
});

describe('scope in the OpenAI Agents adapter', () => {
  test('one session id in two scopes keeps two results; the daemon is sent the label as it is', async () => {
    setTracingDisabled(true);
    const sent: unknown[] = [];
    class Seen extends Client {
      override async witness(p: WitnessParams = {}): Promise<WitnessResult> {
        sent.push(p.session);
        return new WitnessResult({ verdicts: [], contradicted: false, instruction: null, recorded: true, claims_source: p.text! });
      }
    }
    const client = new Seen();
    for (const scope of ['a', 'b']) {
      const agent = new Agent({ name: 'x', model: new ScriptedModel([[assistantMessage(scope)]]) });
      await runVerified(agent, 'go', { client, scope, session: new MemorySession({ sessionId: 'same' }) });
    }
    assert.deepEqual([lastResult('same', 'a')?.claimsSource, lastResult('same', 'b')?.claimsSource, lastResult('same')], ['a', 'b', undefined]);
    assert.deepEqual(sent, ['same', 'same']);
    closeSession('same', 'a');
    assert.deepEqual([lastResult('same', 'a'), lastResult('same', 'b')?.claimsSource], [undefined, 'b']);
    closeSession('same', 'b');
  });
});

describe('the evicted-label filter', () => {
  test('under 1% of new labels start partial after 200,000 evictions, and the first evicted still does', (t) => {
    const map = new Sessions<number>();
    const evictions = 200_000;
    for (let n = 0; n < evictions + MAX_SESSIONS; n++) map.set(`s${n}`, n);
    let fresh = 0;
    for (let n = 0; n < 100_000; n++) if (map.dropped(`new${n}`)) fresh++;
    t.diagnostic(`false partial after ${evictions} evictions: ${(fresh / 1000).toFixed(3)}%`);
    assert.ok(fresh < 1000, `${fresh} of 100,000`);
    assert.equal(map.dropped('s0'), true);
  });

  // Repeated labels, runs cancelled and overlapping: the map stays within its limits and nothing evicted reads as new.
  test('100,000-session churn', (t) => {
    configureSessions({ maxSessions: 64, maxBytes: 64 * ONE });
    const map = new Sessions<TraceRecorder>();
    const heap = () => (process.memoryUsage().heapUsed / 2 ** 20).toFixed(1);
    const before = heap();
    let fresh = 0;
    let falsely = 0;
    const seen = new Set<string>();
    for (let n = 0; n < 100_000; n++) {
      const label = n % 10 === 9 ? `s${n - 5}` : `s${n}`; // one in ten comes back
      let r = map.get(label);
      if (!r) {
        r = new TraceRecorder();
        const dropped = map.dropped(label);
        if (!seen.has(label)) {
          fresh++;
          if (dropped) falsely++;
        } else assert.equal(dropped, true, label);
        if (dropped) r.markPartial();
        map.set(label, r);
      }
      seen.add(label);
      r.beginRun(n);
      call(r, `c${n}`);
      if (n % 7 !== 0) r.endRun(n); // the rest are cancelled: their mark stays
      assert.ok(map.size <= 64);
    }
    t.diagnostic(`heap ${before} -> ${heap()} MiB; false partial ${((100 * falsely) / fresh).toFixed(3)}% of ${fresh} new labels`);
    assert.ok(falsely / fresh < 0.01);
  });
});
