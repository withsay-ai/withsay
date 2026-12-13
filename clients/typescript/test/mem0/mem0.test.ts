// Test 43 (frameworks.md §15.8): the TypeScript Mem0 connector against a real `withsay serve` and strict Mem0 fakes.
// Test 41 case for case, plus the TypeScript-only shapes of §15.3.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test, type TestContext } from 'node:test';
import { Client, WithsayUnavailable, type Erratum } from 'withsay';
import { Mem0Connector, META, TESTED_WITH, WithsayStruck, type Mem0Options, type Report } from 'withsay/mem0';
import * as strike from 'withsay/strike';
import { CONFORMANCE_DIR, Daemon } from 'withsay/testing';
import { FakeMemory, FakePlatform } from './fakes.js';

const SESSION = 'conformance'; // scenario 19's session
const USER = { user_id: 'u1' };
const CLAIM = 'Order A-17 was refunded';
const HIT = `Note: ${CLAIM} on Monday.`;
const OTHER = ['Prefers email over phone.', 'Lives in Lisbon.', 'Order B-9 is paid.', 'Allergic to peanuts.'];

/** A real `withsay serve` in a temp root for this test only; fails (does not skip) without $WITHSAY_BIN. */
async function daemon(t: TestContext): Promise<Client> {
  assert.ok(process.env.WITHSAY_BIN, 'WITHSAY_BIN must point at a built withsay binary for the Mem0 tests (test 43)');
  const d = await Daemon.start();
  const client = new Client({ endpoint: d.endpoint });
  t.after(async () => {
    await client.close();
    await d.close();
  });
  return client;
}

/** Scenario 19's setup: a read-only trace and a refund claim, which leaves one active erratum in `conformance`. */
async function plant(client: Client): Promise<Erratum> {
  const scenario = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'scenarios', '19-writeback-refused.json'), 'utf8'));
  for (const req of scenario.setup) await client.request(req.op, req.params);
  const items = (await client.errata(SESSION)).items;
  assert.equal(items.length, 1);
  return items[0]!;
}

async function setup(t: TestContext): Promise<{ client: Client; erratum: Erratum }> {
  const client = await daemon(t);
  return { client, erratum: await plant(client) };
}

/** The §14.5 struck text, written out independently of the connector (Python `splitlines` for these inputs). */
function marked(text: string, e: Erratum): string {
  const lines = text.split(/\r\n|\n/);
  if (lines.at(-1) === '') lines.pop();
  const body = lines.map((l) => `STRUCK ${e.erratumId}: ${l}\n`).join('');
  return `${body}ERRATUM ${e.erratumId}: ${e.reason}; receipt sha256:${e.receipt.slice(7, 19)}…`;
}

function connector(memory: unknown, client: Client, opts: Partial<Mem0Options> = {}): Mem0Connector {
  return new Mem0Connector(memory, { filters: USER, session: SESSION, client, ...opts });
}

function only(report: Report) {
  assert.equal(report.changes.length, 1, JSON.stringify(report));
  return report.changes[0]!;
}

/** The metadata a strike writes (`strike.json`): `struckFrom` is the text the digest and corrections are computed from. */
const fullMeta = (e: Erratum, original: string, extra: Record<string, unknown> = { source: 'chat' }, struckFrom = original) => ({
  ...extra,
  [META.struck]: true,
  [META.erratum]: e.erratumId,
  [META.receipt]: e.receipt,
  [META.original]: original,
  [META.digest]: `sha256:${createHash('sha256').update(marked(struckFrom, e), 'utf8').digest('hex')}`,
  [META.corrections]: [{ erratum_id: e.erratumId, receipt: e.receipt }],
});

/** What a client before `withsay_digest` wrote. */
const legacyMeta = (e: Erratum, original: string, extra: Record<string, unknown> = { source: 'chat' }) => {
  const { [META.digest]: _d, [META.corrections]: _c, ...rest } = fullMeta(e, original, extra);
  return rest;
};

test('dry run changes nothing and lists the one match', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const ids = [...OTHER.slice(0, 2).map((x) => mem.seed(x)), mem.seed(HIT, { source: 'chat' }), ...OTHER.slice(2).map((x) => mem.seed(x))];
  mem.seed(''); // no text: counted as scanned, never checked
  const before = await mem.getAll({ filters: USER, topK: 100 });
  mem.calls.length = 0;
  const report = await connector(mem, client).strike();
  const c = only(report);
  assert.deepEqual(
    [c.id, c.erratumId, c.receipt, c.before, c.after, c.applied, c.skipped],
    [ids[2], erratum.erratumId, erratum.receipt, HIT, marked(HIT, erratum), false, null],
  );
  assert.deepEqual([report.scanned, report.complete], [6, true]);
  assert.deepEqual(mem.calls, [{ name: 'getAll', args: [{ filters: USER, topK: 10_000 }] }]);
  assert.deepEqual(await mem.getAll({ filters: USER, topK: 100 }), before);
});

test('singleWriter false: strike and undo skip as remove and restore do; add stays (§21.1)', async (t) => {
  const { client } = await setup(t);
  const why = 'this store offers no atomic precondition; use a controlled writer';
  const mem = new FakeMemory();
  mem.seed(HIT);
  mem.calls.length = 0;
  const refused = connector(mem, client, { singleWriter: false });
  assert.equal(only(await refused.strike()).skipped, why, 'a dry run says what a real run would do');
  const report = await refused.strike({ apply: true });
  assert.deepEqual([report.conflicts, report.replan], [undefined, undefined], 'a refusal is not "plan again"');
  const struck = only(report);
  assert.deepEqual([struck.applied, struck.skipped], [false, why]);
  await connector(mem, client).strike({ apply: true });
  mem.calls.length = 0;
  const undone = only(await refused.undo(struck.erratumId));
  assert.deepEqual([undone.applied, undone.skipped], [false, why]);
  assert.deepEqual(mem.callsTo('update'), []);
  await refused.add('Prefers email over phone.', { userId: 'u1' });
  assert.equal(mem.rows.size, 2);
});

test('apply writes exactly the marker and metadata; a second strike makes no update', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const others = OTHER.map((x) => mem.seed(x));
  const mid = mem.seed(HIT, { source: 'chat' });
  mem.calls.length = 0;
  const c = only(await connector(mem, client).strike({ apply: true }));
  assert.deepEqual([c.applied, c.skipped, c.after], [true, null, marked(HIT, erratum)]);
  assert.deepEqual(mem.callsTo('update'), [[mid, { text: marked(HIT, erratum), metadata: fullMeta(erratum, HIT) }]]);
  assert.equal(mem.row(mid).memory, marked(HIT, erratum));
  assert.deepEqual(mem.row(mid).metadata, fullMeta(erratum, HIT));
  others.forEach((o, i) => assert.deepEqual([mem.row(o).memory, mem.row(o).metadata], [OTHER[i], {}]));
  assert.deepEqual(
    (await mem.history(mid)).map((h) => [h.action, h.previousValue]),
    [
      ['ADD', null],
      ['UPDATE', HIT],
    ],
  );
  // Idempotent: the struck memory is skipped without asking the daemon, so a second run makes no update call.
  const asked: string[] = [];
  const real = client.reassertsAll.bind(client);
  client.reassertsAll = async (text, session) => {
    asked.push(text);
    return real(text, session);
  };
  mem.calls.length = 0;
  assert.deepEqual((await connector(mem, client).strike({ apply: true })).changes, []);
  assert.deepEqual(mem.callsTo('update'), []);
  assert.deepEqual(asked, OTHER);
});

test('multi-line: the struck copy no longer reasserts; undo(id) restores byte-identical', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const text = `Call summary\r\n\n- ${CLAIM}.\n- Customer happy\n`;
  const mid = mem.seed(text, { source: 'chat' });
  assert.notEqual(await client.reasserts(text, SESSION), null);
  const c = only(await connector(mem, client).strike({ apply: true }));
  const struck = mem.row(mid).memory;
  assert.equal(struck, marked(text, erratum));
  assert.equal(c.after, struck);
  assert.equal(await client.reasserts(struck, SESSION), null);
  // undo(erratumId): flag false, other metadata intact, the trail kept.
  const u = only(await connector(mem, client).undo(erratum.erratumId));
  assert.deepEqual([u.id, u.before, u.after, u.applied, u.skipped], [mid, struck, text, true, null]);
  assert.equal(mem.row(mid).memory, text);
  assert.deepEqual(mem.row(mid).metadata, { ...fullMeta(erratum, '', undefined, text), [META.struck]: false });
  // Undone memories are live again: the next strike finds them.
  assert.equal(only(await connector(mem, client).strike()).id, mid);
});

test('the scan is bounded explicitly', async (t) => {
  const { client } = await setup(t);
  const mem = new FakeMemory();
  const ids = Array.from({ length: 40 }, (_, i) => mem.seed(`${OTHER[i % 4]} (${i})`));
  ids.push(mem.seed(HIT), ...Array.from({ length: 4 }, () => mem.seed(OTHER[0]!)));
  const report = await connector(mem, client).strike({ apply: true });
  assert.deepEqual([only(report).id, report.scanned, report.complete], [ids[40], 45, true]);
  assert.ok(mem.callsTo('getAll').every(([cfg]) => (cfg as { topK: number }).topK === 10_000));
  const cut = await connector(mem, client, { limit: 10 }).strike();
  assert.deepEqual([cut.changes, cut.scanned, cut.complete], [[], 10, false]);
  assert.throws(() => connector(mem, client, { limit: 0 }), /limit must be at least 1/);
  assert.throws(() => new Mem0Connector(mem, { filters: USER, client } as unknown as Mem0Options), /session is required/);
});

test('undo() waits for the erratum to be withdrawn', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const mid = mem.seed(HIT);
  await connector(mem, client).strike({ apply: true });
  mem.calls.length = 0;
  assert.deepEqual((await connector(mem, client).undo()).changes, []); // still active
  assert.deepEqual(mem.callsTo('update'), []);
  // The agent fixes the work and re-claims: VERIFIED withdraws the erratum.
  const fixed = await client.witness({
    claims: [{ verb: 'refunded', object: 'order', id: 'A-17', text: CLAIM }],
    trace: {
      coverage: 'full',
      calls: [
        { seq: 0, tool: 'get_order', args: { order_id: 'A-17' }, result: { id: 'A-17', status: 'paid' } },
        { seq: 1, tool: 'refund_order', args: { order_id: 'A-17' }, result: { ok: true } },
      ],
    },
    tools: { get_order: 'read', refund_order: 'write' },
    session: SESSION,
  });
  assert.deepEqual(
    fixed.verdicts.map((v) => v.verdict),
    ['VERIFIED'],
  );
  assert.equal((await client.errata(null)).items.length, 0);
  const u = only(await connector(mem, client).undo());
  assert.deepEqual([u.id, u.erratumId, u.applied], [mid, erratum.erratumId, true]);
  assert.deepEqual([mem.row(mid).memory, mem.row(mid).metadata[META.struck]], [HIT, false]);
});

test('a memory edited after the strike is skipped as "changed"', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const mid = mem.seed(HIT);
  await connector(mem, client).strike({ apply: true });
  mem.row(mid).memory = 'Rewritten by Mem0 consolidation.';
  mem.calls.length = 0;
  const u = only(await connector(mem, client).undo(erratum.erratumId));
  assert.deepEqual([u.applied, u.skipped], [false, 'changed']);
  assert.deepEqual(mem.callsTo('update'), []);
  // A struck memory rewritten back into the claim (flag still set) is struck again on the next run.
  const merged = `Merged: ${CLAIM}.`;
  mem.row(mid).memory = merged;
  assert.equal(only(await connector(mem, client).strike({ apply: true })).before, merged);
  assert.equal(mem.row(mid).memory, marked(merged, erratum));
  assert.equal(mem.row(mid).metadata[META.original], merged);
  assert.deepEqual((await connector(mem, client).undo('E-9999')).changes, []);
});

test('a line appended to a struck memory makes undo report "changed" and keeps it', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const mid = mem.seed(HIT);
  await connector(mem, client).strike({ apply: true });
  const appended = `${mem.row(mid).memory}\nAdded later by the agent.`;
  mem.row(mid).memory = appended;
  mem.calls.length = 0;
  const u = only(await connector(mem, client).undo(erratum.erratumId));
  assert.deepEqual([u.applied, u.skipped], [false, 'changed']);
  assert.deepEqual(mem.callsTo('update'), []);
  assert.equal(mem.row(mid).memory, appended);
});

test('a non-string erratum flag is skipped as "changed"', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const bad = [['E-0001'], 7, { id: erratum.erratumId }].map((eid) =>
    mem.seed(marked(HIT, erratum), { ...fullMeta(erratum, HIT), [META.erratum]: eid }),
  );
  mem.calls.length = 0;
  const r = await connector(mem, client).undo();
  assert.deepEqual(r.changes.map((c) => [c.id, c.applied, c.skipped]), bad.map((id) => [id, false, 'changed']));
  assert.deepEqual(mem.callsTo('update'), []);
});

test('an unexpected getAll response rejects instead of scanning nothing', async () => {
  const client = new Client();
  const odd = [{ count: 0 }, null, { results: 'none' }];
  for (const res of odd) {
    const plat = { getAll: async () => res, batchUpdate: () => {}, update: () => assert.fail('no write') };
    await assert.rejects(connector(plat, client).strike(), /unexpected Mem0 getAll response/);
    await assert.rejects(connector({ ...plat, batchUpdate: undefined }, client).undo('E-0001'), /unexpected Mem0 getAll response/);
  }
});

test('a memory repeating an UNVERIFIABLE claim is never struck (scenario 14)', async (t) => {
  const client = await daemon(t);
  const r = await client.witness({
    claims: [{ verb: 'analysed', object: 'logs', text: 'I analysed the logs' }],
    trace: { coverage: 'full', calls: [] },
    session: SESSION,
  });
  assert.deepEqual(
    r.verdicts.map((v) => [v.verdict, v.rule, v.erratumId]),
    [['UNVERIFIABLE', 'uncovered', null]],
  );
  const mem = new FakeMemory();
  mem.seed('I analysed the logs.');
  for (const session of [SESSION, null]) assert.deepEqual((await connector(mem, client, { session }).strike({ apply: true })).changes, []);
  assert.deepEqual(mem.callsTo('update'), []);
});

test('errata of another session do not apply', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  mem.seed(HIT);
  assert.deepEqual((await connector(mem, client, { session: 'B' }).strike({ apply: true })).changes, []);
  assert.deepEqual(mem.callsTo('update'), []);
  // session: null is the caller's explicit choice of every active erratum of the root.
  assert.equal(only(await connector(mem, client, { session: null }).strike()).erratumId, erratum.erratumId);
});

test('add refuses a string, an array and a single message object', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const forms: [string, unknown][] = [
    ['string', HIT],
    ['object', { role: 'user', content: HIT }],
    [
      'array',
      [
        { role: 'user', content: 'hi' },
        { role: 'assistant', content: HIT },
      ],
    ],
  ];
  for (const [name, messages] of forms) {
    await assert.rejects(connector(mem, client).add(messages, { userId: 'u1', infer: false }), (e: unknown) => {
      assert.ok(e instanceof WithsayStruck, name);
      assert.deepEqual([e.erratum.erratumId, e.code, e.message], [erratum.erratumId, 'struck', erratum.text]);
      return true;
    });
  }
  assert.deepEqual(mem.callsTo('add'), []);
});

test('add lets struck copies, other text and system messages through with options unchanged', async (t) => {
  const { client, erratum } = await setup(t);
  const mem = new FakeMemory();
  const conn = connector(mem, client);
  const options = { userId: 'u1', metadata: { k: 'v' }, infer: false };
  const forms: unknown[] = [
    marked(HIT, erratum),
    'Lives in Lisbon.',
    [
      { role: 'system', content: HIT },
      { role: 'user', content: [{ type: 'text', text: HIT }] },
    ],
  ];
  for (const messages of forms) {
    const out = await conn.add(messages, options);
    assert.deepEqual(out, { results: (out as { results: unknown[] }).results });
    assert.deepEqual(mem.callsTo('add').at(-1), [messages, { userId: 'u1', metadata: { k: 'v' }, infer: false }]);
  }
  assert.equal(mem.callsTo('add').length, 3);
  // A single system message passes the refusal too; the real OSS `add` (like this fake) then rejects the bare object.
  await assert.rejects(conn.add({ role: 'system', content: HIT }, options), /non-blank string or a non-empty array/);
  assert.deepEqual(mem.callsTo('add').at(-1), [{ role: 'system', content: HIT }, options]);
});

test('daemon down: add proceeds with one warning, strict rejects, strike and undo reject', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'withsay-mem0-'));
  const down = new Client({ endpoint: join(dir, 'absent', 'serve.json') });
  const mem = new FakeMemory();
  mem.seed(HIT);
  const warnings: Error[] = [];
  const on = (w: Error) => warnings.push(w);
  process.on('warning', on);
  try {
    await connector(mem, down).add(HIT, { userId: 'u1' });
    await connector(mem, down).add('again', { userId: 'u1' });
    await new Promise((ok) => setImmediate(ok));
  } finally {
    process.off('warning', on);
  }
  assert.deepEqual(
    warnings.map((w) => (w as Error & { code?: string }).code),
    ['WITHSAY_FAIL_OPEN'],
  );
  assert.equal(mem.callsTo('add').length, 2);
  await assert.rejects(connector(mem, down, { strict: true }).add(HIT, { userId: 'u1' }), WithsayUnavailable);
  assert.equal(mem.callsTo('add').length, 2);
  await assert.rejects(connector(mem, down).strike(), WithsayUnavailable);
  await assert.rejects(connector(mem, down).undo(), WithsayUnavailable);
  assert.deepEqual(mem.callsTo('update'), []);
  await down.close();
  rmSync(dir, { recursive: true, force: true });
});

test('platform: pages, replaced metadata keeps a pre-existing key, the immutable memory is skipped', async (t) => {
  const { client, erratum } = await setup(t);
  const plat = new FakePlatform();
  const ids = Array.from({ length: 230 }, (_, i) => plat.seed(`${OTHER[i % 4]} (${i})`));
  const hits = [plat.seed(HIT, { source: 'chat' }), plat.seed(`Again: ${CLAIM}.`), plat.seed(`${CLAIM}, said the agent.`)];
  plat.immutable.add(hits[1]!);
  const conn = connector(plat, client); // detected by batchUpdate
  const report = await conn.strike({ apply: true });
  assert.deepEqual([report.scanned, report.complete], [233, true]);
  assert.deepEqual(plat.callsTo('getAll'), [1, 2, 3].map((page) => [{ filters: USER, page, pageSize: 100 }]));
  const byId = new Map(report.changes.map((c) => [c.id, c]));
  assert.deepEqual([...byId.keys()].sort(), [...hits].sort());
  assert.deepEqual(
    [byId.get(hits[1]!)!.applied, byId.get(hits[1]!)!.skipped],
    [false, 'Immutable memories must be deleted and re-added instead of updated.'],
  );
  for (const [, fields] of plat.callsTo('update')) assert.deepEqual(Object.keys(fields as object), ['text', 'metadata']);
  assert.equal(plat.row(hits[0]!).metadata.source, 'chat'); // survived a replacing update
  assert.equal(plat.row(hits[0]!).memory, marked(HIT, erratum));
  assert.deepEqual(plat.row(hits[2]!).metadata, fullMeta(erratum, `${CLAIM}, said the agent.`, {}));
  assert.equal(plat.row(hits[1]!).memory, `Again: ${CLAIM}.`);
  ids.forEach((id, n) => assert.ok(plat.row(id).memory.startsWith(OTHER[n % 4]!)));
  const undone = await conn.undo(erratum.erratumId);
  assert.deepEqual(undone.changes.filter((c) => c.applied).map((c) => c.id).sort(), [hits[0], hits[2]].sort());
  assert.deepEqual(plat.row(hits[0]!), { memory: HIT, user_id: 'u1', metadata: { ...fullMeta(erratum, '', undefined, HIT), [META.struck]: false } });
  const cut = await connector(plat, client, { limit: 150 }).strike();
  assert.deepEqual([cut.scanned, cut.complete], [150, false]);
});

test('default detection picks the platform by batchUpdate', () => {
  const client = new Client();
  assert.equal(connector(new FakePlatform(), client).platform, true);
  assert.equal(connector(new FakeMemory(), client).platform, false);
  assert.equal(connector(new FakePlatform(), client, { platform: false }).platform, false);
  assert.equal(connector({}, client).platform, false);
});

test('mem0.ts imports nothing outside the client; the shared names are the strike core', () => {
  const src = readFileSync(new URL('../../src/mem0.ts', import.meta.url), 'utf8');
  const specifiers = [...src.matchAll(/^\s*(?:import|export)\b[^;]*?\bfrom\s*['"]([^'"]+)['"]/gm)].map((m) => m[1]);
  assert.deepEqual([...new Set(specifiers)].sort(), ['./index.js', './strike.js']);
  assert.doesNotMatch(src, /\bimport\s*\(|\brequire\s*\(|mem0ai['"]/);
  assert.equal(WithsayStruck, strike.WithsayStruck);
  assert.equal(META, strike.META);
  assert.equal(TESTED_WITH, 'fakes of mem0ai 3.3.1 (read from source)');
});
