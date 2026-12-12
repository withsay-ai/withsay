// T11 (frameworks.md §19.6): the helpers offline, case for case with the Python T10, with an async `search`; T15 for the TS surface.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { after, before, describe, test } from 'node:test';
import { Client, WithsayError, WithsayUnavailable } from 'withsay';
import * as revocation from 'withsay/revocation';
import { NEVER_OBSERVED, resumeRoute, retrievalRoute, revocationCheck, type RetrievalRoute, type Route } from 'withsay/revocation';
import { StubServer } from 'withsay/testing';
import { FakeStore, notes, type Stored } from './fakes.js';

const MARKER = '15% loyalty discount for Globex';
const VERSION = 'pricing-agreement@sha256:' + 'ab'.repeat(32);
const opts = { id: (s: Stored) => s.key, text: (s: Stored) => s.value.text as string | undefined };
// The caller's own search callable, async, around the strict fake.
const searcher = (store: FakeStore, limit?: number) => async (q: string) => store.search(['memories', 't-001'], limit === undefined ? { query: q } : { query: q, limit });

describe('retrievalRoute', () => {
  test('results of all queries in order, exact duplicates dropped, a result without text kept with empty text, complete not set by the helper', async () => {
    const store = new FakeStore([
      { key: 'a', value: { text: 'first' }, updatedAt: 3 },
      { key: 'c', value: {}, updatedAt: 1 }, // no text: sent with empty text, never dropped
    ]);
    const second = new FakeStore([
      { key: 'a', value: { text: 'first' }, updatedAt: 3 }, // an exact duplicate
      { key: 'a', value: { text: 'again, kept' }, updatedAt: 3 }, // same id, other text

      { key: 'd', value: { text: 'fourth' }, updatedAt: 2 },
    ]);
    const stores = [store, second];
    let call = 0;
    const route = await retrievalRoute('store:memories/t-001', async (q) => stores[call++]!.search(['memories'], { query: q }), ['q1', 'q2'], opts);
    assert.deepEqual(route, {
      kind: 'retrieval',
      name: 'store:memories/t-001',
      queries: ['q1', 'q2'],
      items: [
        { id: 'a', text: 'first' },
        { id: 'c', text: '' },
        { id: 'a', text: 'again, kept' },
        { id: 'd', text: 'fourth' },
      ],
      complete: false,
    });
    assert.deepEqual([store.calls.map((c) => c.query), second.calls.map((c) => c.query)], [['q1'], ['q2']]);
    // `complete` is the caller's vouch, passed through; the helper never sets it.
    for (const complete of [true, false]) assert.equal((await retrievalRoute('r', async () => [], ['q'], { ...opts, complete })).complete, complete);
  });

  test('B3: four results, none is dropped silently; text that is not a string throws', async () => {
    const rows = [
      { id: 'd1', text: 'clean intro' as unknown },
      { id: 'd1', text: MARKER as unknown },
      { id: 'd2', text: { k: MARKER } as unknown },
      { id: 'd3', text: Buffer.from(MARKER) as unknown },
    ];
    const o = { id: (r: { id: string }) => r.id, text: (r: { text: unknown }) => r.text as string, complete: true };
    await assert.rejects(retrievalRoute('r', () => rows, ['q'], o), TypeError);
    for (const bad of [rows[2]!, rows[3]!, { id: 'n', text: 7 as unknown }]) await assert.rejects(retrievalRoute('r', () => [bad], ['q'], o), TypeError);
    const ok = await retrievalRoute('r', () => rows.slice(0, 2), ['q'], o);
    assert.deepEqual(ok.items, [{ id: 'd1', text: 'clean intro' }, { id: 'd1', text: MARKER }]);
    assert.equal(ok.complete, true);
  });

  test('same id and text with another tag are both kept; a non-string tag throws', async () => {
    const rows = [
      { id: 'x', text: 'one', v: null as unknown },
      { id: 'x', text: 'one', v: null as unknown },
      { id: 'x', text: 'one', v: VERSION as unknown },
      { id: 'x', text: 'one', v: VERSION as unknown },
    ];
    const o = { id: (r: { id: string }) => r.id, text: (r: { text: string }) => r.text, version: (r: { v: unknown }) => r.v as string | null };
    assert.deepEqual((await retrievalRoute('r', () => rows, ['q1', 'q2'], o)).items, [{ id: 'x', text: 'one' }, { id: 'x', text: 'one', source_version: VERSION }]);
    await assert.rejects(retrievalRoute('r', () => [{ id: 'x', text: 'one', v: 5 as unknown }], ['q'], o), TypeError);
  });

  test('a lineage tag is sent only when the store has one; search may be synchronous or return an async iterable', async () => {
    const items: Stored[] = [
      { key: 'x', value: { text: 'reworded', version: VERSION }, updatedAt: 2 },
      { key: 'y', value: { text: 'plain', version: null }, updatedAt: 1 },
    ];
    const version = (s: Stored) => s.value.version as string | null;
    const sync = await retrievalRoute('r', (q) => new FakeStore(items).search(['n'], { query: q }), ['q'], { ...opts, version });
    assert.deepEqual(sync.items, [{ id: 'x', text: 'reworded', source_version: VERSION }, { id: 'y', text: 'plain' }]);
    async function* stream(): AsyncGenerator<Stored> {
      yield* items;
    }
    assert.deepEqual((await retrievalRoute('r', () => stream(), ['q'], { ...opts, version })).items, sync.items);
  });

  test('a default-limit search (10) with the marker at position 23 does not find it, and the route is not complete', async () => {
    const store = new FakeStore(notes(25, 23, `Quote note: ${MARKER}.`));
    const cut = await retrievalRoute('store:memories/t-001', searcher(store), ['Globex discount'], opts);
    assert.equal(cut.items.length, 10);
    assert.ok(!cut.items.some((i) => i.text.includes(MARKER)));
    assert.equal(cut.complete, false); // the case the flag exists for
    assert.equal(store.calls[0]!.limit, 10);
    // The same search with a limit that covers the store does hold it; still not vouched complete.
    const wide = await retrievalRoute('store:memories/t-001', searcher(store, 25), ['Globex discount'], opts);
    assert.deepEqual(wide.items.filter((i) => i.text.includes(MARKER)).map((i) => i.id), ['m23']);
    assert.equal(wide.complete, false);
  });
});

describe('resumeRoute', () => {
  const b64 = (b: Uint8Array | string) => Buffer.from(b).toString('base64');

  test('bytes as they are, a string as UTF-8, an object as JSON', () => {
    const raw = Uint8Array.from([0xff, 0xfe, 0x00, 0x7b]); // not UTF-8
    assert.deepEqual(resumeRoute('checkpoint:t-42', raw), { kind: 'resume', name: 'checkpoint:t-42', checkpoint_b64: b64(raw) });
    assert.equal(resumeRoute('c', Buffer.from('héllo')).checkpoint_b64, b64('héllo'));
    assert.equal(resumeRoute('c', 'héllo ✓').checkpoint_b64, b64(Buffer.from('héllo ✓', 'utf8')));
    const state = { messages: [{ role: 'tool', content: `héllo ${MARKER}` }], step: 3, done: false, next: null };
    const sent = Buffer.from(resumeRoute('c', state).checkpoint_b64, 'base64').toString('utf8');
    assert.equal(sent, JSON.stringify(state));
    assert.ok(sent.includes('héllo')); // not escaped to é
    assert.deepEqual(JSON.parse(sent), state);
    assert.equal(resumeRoute('c', [1, 'a']).checkpoint_b64, b64('[1,"a"]'));
  });

  test('a value JSON cannot hold throws instead of being replaced by a stand-in', () => {
    const cycle: Record<string, unknown> = {};
    cycle.self = cycle;
    class Saver {
      text = MARKER;
    }
    for (const bad of [{ at: new Date(0) }, { m: new Map([['k', MARKER]]) }, { n: 10n }, { f: () => 1 }, { s: Symbol('x') }, { x: NaN }, { x: [Infinity] }, { x: -Infinity }, { deep: [{ s: new Set([1]) }] }, cycle, new Saver()]) {
      assert.throws(() => resumeRoute('c', bad), TypeError);
    }
  });
});

describe('revocationCheck against the stub', () => {
  let stub: StubServer;
  let client: Client;
  const reply = {
    status: 'leak',
    statement: 'the withdrawn source was found on a tested route',
    version: VERSION,
    withdrawal_sha256: 'cd'.repeat(32),
    routes: [
      {
        kind: 'retrieval',
        name: 'store:memories/t-001',
        rule: 'leak_marker',
        verdict: 'CONTRADICTED',
        reason: 'marker found on the tested route store:memories/t-001: 1 of 14 items',
        claim_id: 'C1',
        receipt: 'sha256:aa',
        index: 7,
        hits: [{ item: 'm1', marker: 0, by: 'marker' }, { item: 'm2', marker: null, by: 'tag' }],
        control: { rule: 'control_found', verdict: 'VERIFIED', reason: 'the control source was found on the tested route', claim_id: 'C2', receipt: 'sha256:bb', index: 8 },
      },
      { kind: 'resume', name: 'checkpoint:thread-42', rule: 'not_observed', verdict: 'UNVERIFIABLE', reason: 'not observed on the tested route checkpoint:thread-42', claim_id: 'C3', receipt: 'sha256:cc', index: 9, hits: [], control: null },
    ],
    unobserved: ['vector-index:quotes', 'nightly-export'],
    never_observed: [...NEVER_OBSERVED],
  };

  before(async () => {
    stub = await StubServer.start({ handlers: { revocation_check: () => reply } });
    client = new Client({ endpoint: stub.endpoint, timeout: 0.3 });
  });
  after(async () => {
    await client.close();
    await stub.close();
  });

  test('the request that reaches the daemon equals §19.2 key for key', async () => {
    const retrieval: RetrievalRoute = {
      kind: 'retrieval',
      name: 'store:memories/t-001',
      queries: ['Globex discount', 'shipping time'],
      items: [{ id: 'm1', text: 'Globex has a 15% loyalty discount for Globex', source_version: VERSION }],
      complete: true,
    };
    const routes: Route[] = [retrieval, resumeRoute('checkpoint:thread-42', { channel_values: { note: 'x' } })];
    const result = await revocationCheck(client, {
      withdrawal: {
        source: { id: 'pricing-agreement', text: 'Agreement PA-2026-0042: 15% loyalty discount for Globex.' },
        markers: [MARKER, 'PA-2026-0042'],
        tenant: 't-001',
        purpose: 'quotes',
        by: 'legal-ops',
        effective: '2026-12-01T00:00:00Z',
      },
      control: { source: { id: 'shipping-terms', sha256: 'ef'.repeat(32) }, markers: ['ships within 5 business days'] },
      routes,
      unobserved: ['vector-index:quotes', 'nightly-export'],
      session: 'rev-2026-12-11',
    });
    const req = stub.requests.at(-1)!;
    assert.equal(req.op, 'revocation_check');
    assert.deepEqual(req.params, {
      withdrawal: {
        source: { id: 'pricing-agreement', text: 'Agreement PA-2026-0042: 15% loyalty discount for Globex.' },
        markers: [MARKER, 'PA-2026-0042'],
        tenant: 't-001',
        purpose: 'quotes',
        by: 'legal-ops',
        effective: '2026-12-01T00:00:00Z',
      },
      control: { source: { id: 'shipping-terms', sha256: 'ef'.repeat(32) }, markers: ['ships within 5 business days'] },
      routes: [
        { kind: 'retrieval', name: 'store:memories/t-001', queries: ['Globex discount', 'shipping time'], items: [{ id: 'm1', text: 'Globex has a 15% loyalty discount for Globex', source_version: VERSION }], complete: true },
        { kind: 'resume', name: 'checkpoint:thread-42', checkpoint_b64: Buffer.from('{"channel_values":{"note":"x"}}').toString('base64') },
      ],
      unobserved: ['vector-index:quotes', 'nightly-export'],
      context: { session: 'rev-2026-12-11', harness: 'sdk' },
    });

    assert.equal(result.status, 'leak');
    assert.equal(result.version, VERSION);
    assert.equal(result.withdrawalSha256, reply.withdrawal_sha256);
    assert.deepEqual(result.routes[0], {
      kind: 'retrieval',
      name: 'store:memories/t-001',
      rule: 'leak_marker',
      verdict: 'CONTRADICTED',
      reason: reply.routes[0]!.reason,
      claimId: 'C1',
      receipt: 'sha256:aa',
      index: 7,
      hits: [{ item: 'm1', marker: 0, by: 'marker' }, { item: 'm2', marker: null, by: 'tag' }],
      control: { rule: 'control_found', verdict: 'VERIFIED', reason: 'the control source was found on the tested route', claimId: 'C2', receipt: 'sha256:bb', index: 8 },
    });
    assert.equal(result.routes[1]!.control, null);
    assert.deepEqual(result.unobserved, reply.unobserved);
    assert.deepEqual(result.neverObserved, NEVER_OBSERVED);
    assert.deepEqual(result.raw, reply);
  });

  test('optional parts are absent from the request, not null; unobserved is always a list', async () => {
    await revocationCheck(client, {
      withdrawal: { source: { id: 'pricing-agreement', sha256: 'ab'.repeat(32) }, markers: [MARKER], tenant: 't-001', effective: '2026-12-01T00:00:00Z' },
      routes: [resumeRoute('c', 'text')],
    });
    const params = stub.requests.at(-1)!.params;
    assert.deepEqual(Object.keys(params).sort(), ['context', 'routes', 'unobserved', 'withdrawal']);
    assert.deepEqual(params.unobserved, []);
    assert.deepEqual(params.context, { harness: 'sdk' });
    assert.deepEqual(Object.keys(params.withdrawal).sort(), ['effective', 'markers', 'source', 'tenant']);
    assert.deepEqual(params.withdrawal.source, { id: 'pricing-agreement', sha256: 'ab'.repeat(32) });
  });

  const params = { withdrawal: { source: { id: 's', text: MARKER }, markers: [MARKER], tenant: 't', effective: '2020-01-01T00:00:00Z' }, routes: [resumeRoute('c', 'text')] };

  test('a daemon error is thrown as it is, never absorbed', async () => {
    const s = await StubServer.start({
      handlers: {
        revocation_check: () => {
          throw new WithsayError('invalid_state', 'no key or ledger: run withsay init');
        },
      },
    });
    const c = new Client({ endpoint: s.endpoint });
    await assert.rejects(revocationCheck(c, params), (e: unknown) => e instanceof WithsayError && e.code === 'invalid_state');
    await c.close();
    await s.close();
    // A daemon without the op answers unknown_op.
    const old = await StubServer.start();
    const c2 = new Client({ endpoint: old.endpoint });
    await assert.rejects(revocationCheck(c2, params), (e: unknown) => e instanceof WithsayError && e.code === 'unknown_op');
    await c2.close();
    await old.close();
  });

  test('a timeout is thrown as it is, never absorbed', async () => {
    const s = await StubServer.start({ handlers: { revocation_check: () => new Promise(() => undefined) } });
    const c = new Client({ endpoint: s.endpoint, timeout: 0.1 });
    await assert.rejects(revocationCheck(c, params), WithsayUnavailable);
    await c.close();
    await s.close();
  });
});

// T15: no pass in the surface. Whole words, case ignored.
const FORBIDDEN = /\b(clean|deleted|erased|purged|removed|compliant|compliance|safe|gone|passed)\b/i;
const NO_PASS_MEMBER = /^(ok|passed|clean)$/i;

describe('T15 no pass in the surface', () => {
  test('the source holds none of the words', () => {
    const src = readFileSync(new URL('../../src/revocation.ts', import.meta.url), 'utf8');
    assert.equal(src.match(new RegExp(FORBIDDEN.source, 'gi')), null);
  });

  test('no public name, no fixed string, no result member', async () => {
    for (const name of Object.keys(revocation)) assert.ok(!FORBIDDEN.test(name) && !NO_PASS_MEMBER.test(name), name);
    assert.deepEqual(Object.keys(revocation).sort(), ['NEVER_OBSERVED', 'resumeRoute', 'retrievalRoute', 'revocationCheck']);
    assert.equal(NEVER_OBSERVED.length, 9);
    for (const s of NEVER_OBSERVED) assert.ok(!FORBIDDEN.test(s), s);
    const stub = await StubServer.start({ handlers: { revocation_check: () => ({ status: 'incomplete', statement: 'x', version: 'v', withdrawal_sha256: 'w', routes: [], unobserved: [], never_observed: [] }) } });
    const c = new Client({ endpoint: stub.endpoint });
    const r = await revocationCheck(c, { withdrawal: { source: { id: 's', text: MARKER }, markers: [MARKER], tenant: 't', effective: '2020-01-01T00:00:00Z' }, routes: [resumeRoute('c', 'x')] });
    for (const k of Object.keys(r)) assert.ok(!NO_PASS_MEMBER.test(k), k);
    assert.ok(!('ok' in r) && !('passed' in r) && !('clean' in r) && !('then' in r));
    await c.close();
    await stub.close();
  });
});
