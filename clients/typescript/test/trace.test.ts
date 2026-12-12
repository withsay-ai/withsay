import assert from 'node:assert/strict';
import { test } from 'node:test';
import { TraceRecorder } from 'withsay';

test('calls are ordered by start; unended calls are pending; errors kept', () => {
  const r = new TraceRecorder();
  r.start('b', 'get_order', '{"order_id":"A-17"}');
  r.start('a', 'refund_order', { order_id: 'A-17' }, { agent: 'sub', effect: 'write' });
  r.start('c', 'send_email', {});
  r.end('a', { error: 'card declined' });
  r.end('b', { result: { id: 'A-17' } });
  const t = r.snapshot();
  assert.equal(t.coverage, 'full');
  assert.deepEqual(
    t.calls.map((c) => [c.seq, c.id, c.tool, c.pending, c.error]),
    [
      [0, 'b', 'get_order', false, null],
      [1, 'a', 'refund_order', false, 'card declined'],
      [2, 'c', 'send_email', true, null],
    ],
  );
  assert.deepEqual(t.calls[0]!.args, { order_id: 'A-17' });
  assert.deepEqual(t.calls[0]!.result, { id: 'A-17' });
  assert.equal(t.calls[1]!.agent, 'sub');
  assert.equal(t.calls[1]!.effect, 'write');
  assert.equal(t.calls[2]!.result, null);
});

test('strings over 4096 chars are cut and flagged; the recorder keeps the original', () => {
  const r = new TraceRecorder();
  r.start('a', 'read_file', { path: 'x' });
  r.end('a', { result: { body: 'y'.repeat(5000), n: [1, 'z'.repeat(10)] } });
  r.start('b', 'write_file', { content: 'ok' });
  const t = r.snapshot();
  assert.equal((t.calls[0]!.result as any).body.length, 4096);
  assert.deepEqual((t.calls[0]!.result as any).n, [1, 'zzzzzzzzzz']);
  assert.deepEqual([t.calls[0]!.truncated, t.calls[1]!.truncated], [true, false]);
  assert.equal((r.snapshot().calls[0]!.result as any).body.length, 4096);
  assert.ok(JSON.stringify(r.snapshot()).length < 6000);
});

test('markPartial; over 5000 calls keeps the newest and is partial', () => {
  const r = new TraceRecorder();
  for (let i = 0; i < 5002; i++) r.start(String(i), 't', {});
  const t = r.snapshot();
  assert.equal(t.calls.length, 5000);
  assert.equal(t.calls[0]!.seq, 2);
  assert.equal(t.coverage, 'partial');
  const p = new TraceRecorder();
  p.markPartial();
  assert.equal(p.snapshot().coverage, 'partial');
});

test('an end without a start invents nothing and marks the trace partial (review finding 12)', () => {
  const r = new TraceRecorder();
  r.end('x', { result: 'done' });
  assert.deepEqual(r.snapshot(), { coverage: 'partial', calls: [] });
});

test('a repeated call id keeps both calls and marks the trace partial (review finding 6)', () => {
  const r = new TraceRecorder();
  r.start('call_0', 'get_order', { order_id: 'A-17' });
  r.end('call_0', { result: { status: 'paid' } });
  r.start('call_0', 'refund_order', { order_id: 'A-17' });
  r.end('call_0', { result: { refunded: true } });
  const t = r.snapshot();
  assert.equal(t.coverage, 'partial');
  assert.deepEqual(t.calls.map((c) => [c.id, c.tool, c.result]), [
    ['call_0', 'get_order', { status: 'paid' }],
    ['call_0#2', 'refund_order', { refunded: true }],
  ]);
  const i = new TraceRecorder(); // interleaved: outcomes go to the oldest call still pending
  i.start('', 'a', {});
  i.start('', 'b', {});
  i.end('', { result: 1 });
  i.end('', { result: 2 });
  assert.deepEqual(i.snapshot().calls.map((c) => [c.tool, c.result]), [['a', 1], ['b', 2]]);
});

test('a BigInt or a lone surrogate in a call never breaks the snapshot (review finding 11)', () => {
  const r = new TraceRecorder();
  r.start('a', 't', { n: 10n, s: 'x\ud83d', 'k\ud83d': 1 }, { agent: 'sub\udc00' });
  r.end('a', { result: ['\udc00y', 'ok \ud83d\ude00'], error: 'e\ud83d' });
  const t = r.snapshot();
  assert.deepEqual(t.calls[0]!.args, { n: '10', s: 'x\ufffd', 'k\ufffd': 1 });
  assert.equal(t.calls[0]!.agent, 'sub\ufffd');
  assert.deepEqual(t.calls[0]!.result, ['\ufffdy', 'ok \ud83d\ude00']);
  assert.equal(t.calls[0]!.error, 'e\ufffd');
  assert.doesNotMatch(JSON.stringify(t), /\\ud8/);
});

test('the trace stays under the byte budget by dropping the oldest calls', () => {
  const r = new TraceRecorder();
  for (let i = 0; i < 2000; i++) {
    r.start(String(i), 't', {});
    r.end(String(i), { result: 'x'.repeat(4000) });
  }
  const t = r.snapshot();
  assert.equal(t.coverage, 'partial');
  assert.ok(t.calls.length < 2000 && t.calls.length > 1000);
  assert.equal(t.calls.at(-1)!.seq, 1999);
  assert.ok(Buffer.byteLength(JSON.stringify(t)) < 8 * 1024 * 1024);
});
