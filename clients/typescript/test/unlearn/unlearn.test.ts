// T17 (client orchestration, offline, against StubServer and a fake connector) and the TypeScript half of T16.
// Every request is compared with spec/conformance/unlearn/wire.json key for key. No store package is imported.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, test } from 'node:test';
import { Client, WithsayError, type Hit } from 'withsay';
import type { Control } from 'withsay/revocation';
import { StubServer, type Handler } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import { EXTEND, FakeConnector, PLAN, REPORT_APPLY, REPORT_RESTORE, RESTORE, SCAN, SHOW, SHOW_LIST, APPLY, VERIFY, ex, ops, seq, story, type Wire } from './fakes.js';

const rot = (s: string) => s.replace(/[a-z]/g, (c) => String.fromCharCode(((c.charCodeAt(0) - 97 + 13) % 26) + 97));
const subject = (): U.Subject => {
  const s = ex(PLAN).request.subject;
  return { id: s.id, text: s.text, markers: s.markers, tags: s.tags, scope: s.scope, purpose: s.purpose, derived: s.derived };
};
const control = (): Control => {
  const c = ex(VERIFY).request.control;
  return { source: { id: c.source.id, text: c.source.text }, markers: c.markers };
};

async function setup(handlers: Record<string, Handler> = {}) {
  const stub = await StubServer.start({ handlers });
  const client = new Client({ endpoint: stub.endpoint });
  return { stub, client, done: async () => (await client.close(), await stub.close()) };
}

const storyHandlers = () => ({
  unlearn_plan: seq(ex(PLAN).result, ex(EXTEND).result),
  unlearn_apply: seq(ex(APPLY).result),
  unlearn_report: seq(ex(REPORT_APPLY).result, ex(REPORT_RESTORE).result),
  unlearn_verify: seq(ex(VERIFY).result),
  unlearn_restore: seq(ex(RESTORE).result),
  unlearn_show: (p: Wire) => (p.id ? ex(SHOW).result : ex(SHOW_LIST).result),
  unlearn_scan: seq(ex(SCAN).result),
});

const pending = (n: number, channel: string, locator: string) => ({ n, channel, locator, act: 'placeholder', pre_hs: 'h', placeholder: `[withheld W-1 #${n}]` });

describe('the story of wire.json', () => {
  test('plan, apply, verify, restore, show and scan send the fixture requests and keep the daemon status', async () => {
    const t = await setup(storyHandlers());
    try {
      const [mem0, lg] = story();
      const originals = [mem0, lg].map((c) => structuredClone([...c.rows]));
      U._limits.channels = 1; // two channels, so the second goes in with `extend`
      let pl: U.Plan, ap: U.Applied, vr: U.Result, rs: U.Restored, one: unknown, many: unknown, hits: readonly Hit[];
      try {
        pl = await U.plan(t.client, subject(), { connectors: [mem0, lg], paths: ['scratch/**'], recovery: true, session: 'ops-1' });
      } finally {
        U._limits.channels = 8;
      }
      ap = await U.apply(t.client, pl, [mem0, lg], { bound: false }); // the story plan predates binds_digest
      assert.equal(mem0.rows.get('m1')!.text, '[withheld W-0042 #1]');
      assert.equal(lg.rows.get('k7')!.text, '[withheld W-0042 #2]');
      assert.equal(mem0.rows.get('m2')!.text, originals[0]!.find(([k]) => k === 'm2')![1].text); // an item no occurrence names is not touched
      vr = await U.verify(t.client, 'W-0042', { connectors: [mem0, lg], queries: ['Globex discount', 'warehouse closing'], control: control(), unobserved: ['vector-index:quotes'] });
      rs = await U.restore(t.client, 'W-0042', { connectors: [mem0, lg] });
      one = await U.show(t.client, 'W-0042');
      many = await U.show(t.client);
      hits = await U.scan(t.client, ex(SCAN).request.texts, { session: 'ops-1' });

      assert.deepEqual(ops(t.stub, 'unlearn_plan'), [ex(PLAN).request, ex(EXTEND).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_apply'), [ex(APPLY).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_report'), [ex(REPORT_APPLY).request, ex(REPORT_RESTORE).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_verify'), [ex(VERIFY).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_restore'), [ex(RESTORE).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_show'), [ex(SHOW).request, ex(SHOW_LIST).request, ex(SHOW).request]);
      assert.deepEqual(ops(t.stub, 'unlearn_scan'), [ex(SCAN).request]);

      assert.deepEqual([pl.status, pl.draft], ['planned', 'P-3f9a2c41']);
      assert.deepEqual(pl.raw, ex(EXTEND).result);
      assert.deepEqual(pl.acted.map((o) => o.n), [0, 1, 2]);
      assert.equal(pl.lookedAt.length, 0);
      assert.ok(pl.notReached.some((r) => String(r.reason).startsWith('truncated')));
      assert.deepEqual(pl.never, U.NOT_REACHED);
      assert.deepEqual(pl.never, ex(PLAN).result.never);
      assert.deepEqual([ap.status, ap.id, ap.recovery], ['applied', 'W-0042', 'vault']);
      assert.deepEqual(ap.acted.map((a) => a.n), [0, 1, 2]);
      assert.equal(ap.lookedAt.length, 0);
      assert.equal(ap.notReached.length, 2);
      assert.deepEqual([vr.status, vr.sightings], ['needs_attention', 0]); // as the daemon gave it, not upgraded
      assert.deepEqual(vr.unobserved, ['vector-index:quotes', 'store:langgraph:memories']);
      assert.equal(vr.statement, ex(VERIFY).result.statement);
      assert.deepEqual([...vr.reasons], ex(VERIFY).result.reasons);
      assert.equal(vr.routes[0]!.rule, 'not_observed');
      assert.deepEqual([rs.status, rs.id], ['restored', 'W-0042']);
      assert.deepEqual(rs.acted.map((a) => a.n), [0, 1, 2]);
      const m = one as U.Manifest;
      assert.deepEqual([m.state, m.saltPresent, m.lastVerify], ['restored', true, 'needs_attention']);
      assert.deepEqual(m.actions.map((a) => a.n), [0, 1, 2]);
      assert.deepEqual((many as U.Manifest[]).map((x) => x.id), ['W-0042']);
      assert.deepEqual((many as U.Manifest[])[0]!.raw, m.raw);
      assert.deepEqual(hits, [{ text: 0, id: 'W-0042', marker: 0, range: [17, 48] }]);
      // byte-exact: text and metadata
      assert.deepEqual([mem0, lg].map((c) => [...c.rows]), originals);
    } finally {
      await t.done();
    }
  });
});

describe('plan', () => {
  test('request shape: a subject with a hash only, recovery false, no connectors', async () => {
    const t = await setup({ unlearn_plan: seq(ex(PLAN).result) });
    try {
      await U.plan(t.client, { id: 's', sha256: 'ab'.repeat(32), markers: ['twelve chars!'] });
      await U.plan(t.client, { id: 's', text: 't', markers: ['twelve chars!'] }, { recovery: false });
      const [a, b] = ops(t.stub, 'unlearn_plan');
      assert.equal(a!.subject.text, undefined);
      assert.equal(a!.subject.sha256, 'ab'.repeat(32));
      assert.deepEqual([a!.recovery, b!.recovery], [null, 'none']);
      assert.deepEqual(a!.context, { harness: 'sdk' });
      assert.deepEqual([a!.channels, a!.extend, a!.scope_file, a!.paths, a!.also], [[], null, 'span', [], []]);
    } finally {
      await t.done();
    }
  });

  test('pages by item and byte limits; a later page sends no paths, links or also', async () => {
    const t = await setup({ unlearn_plan: () => ex(PLAN).result });
    try {
      const items = Object.fromEntries(Array.from({ length: 4500 }, (_, n) => [`i${n}`, 'x'.repeat(10)]));
      const s = { id: 's', text: 't', markers: ['twelve chars!'], derived: ['d.md'] };
      await U.plan(t.client, s, { connectors: [new FakeConnector('big:1', items), new FakeConnector('small:1', { a: 'b' })], paths: ['p/**'], also: [1] });
      const reqs = ops(t.stub, 'unlearn_plan');
      assert.deepEqual(reqs.map((r) => r.channels[0].items.length), [2000, 2000, 500]);
      assert.deepEqual(reqs.map((r) => r.extend), [null, 'P-3f9a2c41', 'P-3f9a2c41']);
      assert.deepEqual(reqs.flatMap((r) => r.channels.map((c: Wire) => c.name)), ['big:1', 'big:1', 'big:1', 'small:1']);
      assert.ok(reqs.every((r) => r.channels.every((c: Wire) => c.complete === true)));
      assert.deepEqual([reqs[0]!.paths, reqs[0]!.also, reqs[0]!.subject.derived], [['p/**'], [1], ['d.md']]);
      assert.deepEqual([reqs[1]!.paths, reqs[1]!.also, reqs[1]!.subject.derived], [[], [], []]);

      const was = U._limits.bytes;
      U._limits.bytes = 25;
      try {
        t.stub.requests.length = 0;
        await U.plan(t.client, s, { connectors: [new FakeConnector('n:1', Object.fromEntries([...'abcde'].map((k) => [k, 'x'.repeat(10)])))] });
        assert.deepEqual(ops(t.stub, 'unlearn_plan').map((r) => r.channels[0].items.length), [2, 2, 1]);
      } finally {
        U._limits.bytes = was;
      }
    } finally {
      await t.done();
    }
  });

  test('two connectors for one channel, or a channel name without store:, is an error and sends nothing', async () => {
    const t = await setup({ unlearn_plan: seq(ex(PLAN).result) });
    try {
      await assert.rejects(U.plan(t.client, subject(), { connectors: [new FakeConnector('a:1', {}), new FakeConnector('a:1', {})] }), /two connectors/);
      const bad = new FakeConnector('a:1', {});
      (bad as { channel: string }).channel = 'mem0:u1';
      await assert.rejects(U.plan(t.client, subject(), { connectors: [bad] }), /store:/);
      assert.equal(ops(t.stub, 'unlearn_plan').length, 0);
    } finally {
      await t.done();
    }
  });
});

describe('apply', () => {
  test('a bare draft id sends every located item', async () => {
    const t = await setup({ unlearn_apply: () => ({ ...ex(APPLY).result, pending: [] }) });
    try {
      const [mem0] = story();
      const ap = await U.apply(t.client, 'P-3f9a2c41', [mem0]);
      assert.deepEqual(ops(t.stub, 'unlearn_apply')[0]!.items.map((i: Wire) => [i.channel, i.id]), [['store:mem0:u1', 'm1'], ['store:mem0:u1', 'm2']]);
      assert.equal(ops(t.stub, 'unlearn_report').length, 0); // nothing pending, nothing to report
      assert.equal(ap.status, 'partly_applied');
    } finally {
      await t.done();
    }
  });

  test('a connector that raises is reported failed (200 characters) and the others still are', async () => {
    const pend = [pending(1, 'store:a:1', 'i1'), pending(2, 'store:b:1', 'i2')];
    const t = await setup({
      unlearn_apply: () => ({ ...ex(APPLY).result, id: 'W-1', actions: [], pending: pend }),
      unlearn_report: (p) => ({ id: p.id, status: 'partly_applied', actions: p.results.map((r: Wire) => ({ n: r.n, state: r.state, receipt: 'x' })) }),
    });
    try {
      const a = new FakeConnector('a:1', { i1: 'one' }, { fail: 'boom '.repeat(100) });
      const b = new FakeConnector('b:1', { i2: 'two' });
      const ap = await U.apply(t.client, 'P-1', [a, b]);
      const [rep] = ops(t.stub, 'unlearn_report');
      assert.deepEqual(rep!.results.map((r: Wire) => [r.n, r.state, r.readback]), [[1, 'failed', null], [2, 'applied', '[withheld W-1 #2]']]);
      assert.equal(rep!.results[0].why.length, 200);
      assert.ok(rep!.results[0].why.startsWith('boom boom'));
      assert.deepEqual(ap.acted.map((x) => x.n), [2]);
      assert.deepEqual(ap.lookedAt.map((x) => x.n), [1]);
      assert.equal(ap.status, 'partly_applied');
      assert.equal(b.rows.get('i2')!.text, '[withheld W-1 #2]');
    } finally {
      await t.done();
    }
  });

  test('a pending action with no connector is listed, not reported', async () => {
    const t = await setup({ unlearn_apply: () => ex(APPLY).result, unlearn_report: () => ex(REPORT_APPLY).result });
    try {
      const [mem0] = story();
      const ap = await U.apply(t.client, 'P-3f9a2c41', [mem0]);
      assert.deepEqual(ops(t.stub, 'unlearn_report')[0]!.results.map((r: Wire) => r.n), [1]);
      assert.deepEqual(ap.lookedAt.map((x) => [x.n, x.state]), [[2, 'pending']]);
    } finally {
      await t.done();
    }
  });

  test('an item that changed after locate is reported skipped and left alone', async () => {
    const t = await setup({ unlearn_apply: () => ex(APPLY).result, unlearn_report: () => ex(REPORT_APPLY).result });
    try {
      const [mem0] = story();
      const real = mem0.locate.bind(mem0);
      mem0.locate = async () => {
        const s = await real();
        mem0.rows.get('m1')!.text = 'edited by someone else';
        return s;
      };
      await U.apply(t.client, 'P-3f9a2c41', [mem0]);
      assert.equal(ops(t.stub, 'unlearn_report')[0]!.results[0].state, 'skipped');
      assert.equal(mem0.rows.get('m1')!.text, 'edited by someone else');
    } finally {
      await t.done();
    }
  });

  test('a daemon error after the write reaches the caller; the write stands', async () => {
    const t = await setup({
      unlearn_apply: () => ex(APPLY).result,
      unlearn_report: () => {
        throw new WithsayError('bad_request', 'n is not pending');
      },
    });
    try {
      const [mem0] = story();
      await assert.rejects(U.apply(t.client, 'P-3f9a2c41', [mem0]), /not pending/);
      assert.equal(mem0.rows.get('m1')!.text, '[withheld W-0042 #1]');
    } finally {
      await t.done();
    }
  });
});

describe('no function swallows a daemon error (R17)', () => {
  for (const op of ['plan', 'apply', 'verify', 'restore', 'show', 'scan']) {
    test(op, async () => {
      const t = await setup({
        [`unlearn_${op}`]: () => {
          throw new WithsayError('invalid_state', 'no key or ledger');
        },
      });
      try {
        const [mem0] = story();
        const calls: Record<string, () => Promise<unknown>> = {
          plan: () => U.plan(t.client, subject(), { connectors: [mem0] }),
          apply: () => U.apply(t.client, 'P-1', [mem0]),
          verify: () => U.verify(t.client, 'W-1', { connectors: [mem0], queries: ['q'] }),
          restore: () => U.restore(t.client, 'W-1', { connectors: [mem0] }),
          show: () => U.show(t.client, 'W-1'),
          scan: () => U.scan(t.client, ['t']),
        };
        await assert.rejects(calls[op]!(), (e) => e instanceof WithsayError && e.code === 'invalid_state');
      } finally {
        await t.done();
      }
    });
  }

  test('a WithsayError thrown by a connector is not turned into failed', async () => {
    const t = await setup({ unlearn_apply: () => ex(APPLY).result, unlearn_report: () => ex(REPORT_APPLY).result });
    try {
      const [mem0] = story();
      mem0.remove = async () => {
        throw new WithsayError('unavailable', 'daemon went away');
      };
      await assert.rejects(U.apply(t.client, 'P-3f9a2c41', [mem0]), (e) => e instanceof WithsayError && e.code === 'unavailable');
      assert.equal(ops(t.stub, 'unlearn_report').length, 0);
    } finally {
      await t.done();
    }
  });

  test('an unknown op is an error', async () => {
    const t = await setup();
    try {
      await assert.rejects(U.show(t.client, 'W-1'), (e) => e instanceof WithsayError && e.code === 'unknown_op');
    } finally {
      await t.done();
    }
  });
});

describe('a malformed reply is the daemon\'s fault', () => {
  test('a plan reply with no draft is internal, and nothing is invented', async () => {
    const t = await setup({ unlearn_plan: () => ({ status: 'planned' }) });
    try {
      await assert.rejects(U.plan(t.client, subject()), (e) => e instanceof WithsayError && e.code === 'internal');
    } finally {
      await t.done();
    }
  });

  test('a manifest with no salt_present, and a list with no withholdings, are internal', async () => {
    const { salt_present: _s, ...bad } = ex(SHOW).result;
    const t = await setup({ unlearn_show: (p) => (p.id ? bad : {}) });
    try {
      await assert.rejects(U.show(t.client, 'W-0042'), (e) => e instanceof WithsayError && e.code === 'internal');
      await assert.rejects(U.show(t.client), (e) => e instanceof WithsayError && e.code === 'internal');
    } finally {
      await t.done();
    }
  });
});

describe('verify', () => {
  test('routes go as given, never with `complete` added, and what could not be probed is listed', async () => {
    const t = await setup({ unlearn_verify: () => ex(VERIFY).result });
    try {
      class NoComplete extends FakeConnector {
        override async reprobe(queries: readonly string[]) {
          return { kind: 'retrieval', name: this.channel, queries: [...queries], items: [] };
        }
      }
      class Broken extends FakeConnector {
        override async reprobe(): Promise<never> {
          throw new Error('search is down');
        }
      }
      const a = new NoComplete('a:1', {});
      const b = new Broken('b:1', {});
      const silent = new FakeConnector('c:1', {}, { probe: false });
      await U.verify(t.client, 'W-1', { connectors: [a, b, silent], queries: ['q'], unobserved: ['x'] });
      await U.verify(t.client, 'W-1', { connectors: [a], routes: [{ kind: 'resume', name: 'r', checkpoint_b64: '' }] });
      const [first, second] = ops(t.stub, 'unlearn_verify');
      assert.deepEqual(first!.routes, [{ kind: 'retrieval', name: 'store:a:1', queries: ['q'], items: [] }]);
      assert.deepEqual(first!.unobserved, ['x', 'store:b:1', 'store:c:1']);
      assert.deepEqual([first!.control, first!.markers], [null, null]);
      assert.deepEqual(second!.unobserved, ['store:a:1']); // no queries: not probed, so listed
      assert.deepEqual(second!.routes, [{ kind: 'resume', name: 'r', checkpoint_b64: '' }]);
    } finally {
      await t.done();
    }
  });

  test('a route the caller gives for a connector channel is not also unobserved, and the connector is not asked', async () => {
    const t = await setup({ unlearn_verify: () => ex(VERIFY).result });
    try {
      const mine = new FakeConnector('a:1', {}, { probe: false });
      const other = new FakeConnector('b:1', {}, { probe: false });
      const route = { kind: 'retrieval', name: 'store:a:1', queries: ['q'], items: [] };
      await U.verify(t.client, 'W-1', { connectors: [mine, other], routes: [route], unobserved: ['store:a:1', 'x'] });
      await U.verify(t.client, 'W-1', { connectors: [mine], routes: [route], queries: ['q'] });
      const [first, second] = ops(t.stub, 'unlearn_verify');
      assert.deepEqual([first!.routes, first!.unobserved], [[route], ['x', 'store:b:1']]); // the daemon would refuse both
      assert.deepEqual([second!.routes, second!.unobserved], [[route], []]);
      assert.ok(!mine.calls.includes('reprobe'));
    } finally {
      await t.done();
    }
  });

  test('plan sends the hints a connector carries and nothing it does not have', async () => {
    const t = await setup({ unlearn_plan: () => ex(PLAN).result });
    try {
      class Hinted extends FakeConnector {
        readonly notReached = ["the store's own history rows"];
        readonly vectorColumn = null;
      }
      class Named extends FakeConnector {
        readonly vectorColumn = 'embedding';
      }
      await U.plan(t.client, { id: 's', text: 't', markers: ['twelve chars!'] }, { connectors: [new Hinted('a:1', {}), new Named('b:1', {}), new FakeConnector('c:1', {})] });
      const [a, b, plain] = ops(t.stub, 'unlearn_plan')[0]!.channels;
      assert.deepEqual([a.not_reached, a.vector_column], [["the store's own history rows"], null]); // null: names no column
      assert.deepEqual([b.not_reached, b.vector_column], [undefined, 'embedding']);
      assert.ok(!('not_reached' in plain) && !('vector_column' in plain), 'an absent hint says nothing');
    } finally {
      await t.done();
    }
  });

  for (const status of ['found', 'not_observed', 'incomplete', 'needs_attention']) {
    test(`the status is the daemon's: ${status}`, async () => {
      const t = await setup({ unlearn_verify: () => ({ ...ex(VERIFY).result, status }) });
      try {
        assert.equal((await U.verify(t.client, 'W-0042')).status, status);
      } finally {
        await t.done();
      }
    });
  }
});

describe('restore', () => {
  test('the connector gets the exact original and the result keeps no withheld text', async () => {
    const odd = `  tab\t nbsp  crlf\r\n zwj‍ é \u{1f600} trailing \n`;
    const meta = { k: [1, { a: null }], withsay_note: 'x' };
    const res = ex(RESTORE).result;
    res.pending = [{ ...res.pending[0], original: { text: odd, metadata: meta, vector: '[1,2]' } }];
    const t = await setup({ unlearn_restore: () => res, unlearn_report: () => ({ id: 'W-0042', status: 'restored', actions: [{ n: 1, state: 'restored' }] }) });
    try {
      const c1 = new FakeConnector('mem0:u1', { m1: '[withheld W-0042 #1]' });
      c1.placed.set('m1', '[withheld W-0042 #1]');
      const rs = await U.restore(t.client, 'W-0042', { connectors: [c1] });
      assert.deepEqual(c1.rows.get('m1'), { text: odd, metadata: meta });
      assert.deepEqual(c1.restoredWith, [{ text: odd, metadata: meta, vector: '[1,2]' }]);
      assert.deepEqual(ops(t.stub, 'unlearn_report')[0]!.results, [{ n: 1, state: 'restored', readback: odd, why: null }]);
      assert.ok(!JSON.stringify(rs).includes('nbsp') && !JSON.stringify(rs.raw).includes('original'));
    } finally {
      await t.done();
    }
  });

  test('a dry run and a release touch no channel and send no report', async () => {
    const t = await setup({ unlearn_restore: () => ex(RESTORE).result });
    try {
      const [mem0, lg] = story();
      const a = await U.restore(t.client, 'W-0042', { connectors: [mem0, lg], dryRun: true });
      const b = await U.restore(t.client, 'W-0042', { connectors: [mem0, lg], releaseOnly: true, channels: ['store:mem0:u1'] });
      assert.deepEqual([mem0.calls, lg.calls, ops(t.stub, 'unlearn_report').length], [[], [], 0]);
      const [r1, r2] = ops(t.stub, 'unlearn_restore');
      assert.deepEqual([r1!.dry_run, r2!.release_only, r2!.channels], [true, true, ['store:mem0:u1']]);
      for (const r of [a, b]) {
        assert.ok(!JSON.stringify(r).includes('loyalty'));
        assert.ok(r.lookedAt.every((x) => x.state === 'pending'));
      }
    } finally {
      await t.done();
    }
  });

  test('an item that changed since apply is reported not_restored', async () => {
    const t = await setup({
      unlearn_restore: () => ex(RESTORE).result,
      unlearn_report: (p) => ({ id: 'W-0042', status: 'partly_restored', actions: p.results.map((r: Wire) => ({ n: r.n, state: r.state })) }),
    });
    try {
      const [mem0, lg] = story(); // never applied, so the item is not the placeholder
      mem0.placed.set('m1', '[withheld]');
      lg.placed.set('k7', '[withheld]');
      const rs = await U.restore(t.client, 'W-0042', { connectors: [mem0, lg] });
      assert.deepEqual(rs.lookedAt.map((x) => [x.n, x.state]), [[1, 'not_restored'], [2, 'not_restored']]);
      assert.equal(ops(t.stub, 'unlearn_report')[0]!.results[0].why, 'changed since it was withheld');
    } finally {
      await t.done();
    }
  });
});

describe('show, scan and withholdSpans', () => {
  test('show one and list; a list row is read in full', async () => {
    const t = await setup({ unlearn_show: (p) => (p.id ? ex(SHOW).result : ex(SHOW_LIST).result) });
    try {
      const m = (await U.show(t.client, 'W-0042')) as U.Manifest;
      assert.deepEqual([m.label, m.recovery, m.sightings], ['globex-pricing', 'vault', 0]);
      const all = (await U.show(t.client)) as readonly U.Manifest[];
      assert.deepEqual(all, [m]);
    } finally {
      await t.done();
    }
  });

  test('scan sends the fixture request; spans are put in by byte range', async () => {
    const t = await setup({ unlearn_scan: () => ex(SCAN).result });
    try {
      const texts: string[] = ex(SCAN).request.texts;
      const hits = await U.scan(t.client, texts, { session: 'ops-1' });
      await U.scan(t.client, ['t'], { record: false });
      assert.deepEqual(ops(t.stub, 'unlearn_scan'), [ex(SCAN).request, { texts: ['t'], session: null, record: false }]);
      assert.equal(U.withholdSpans(texts[0]!, hits, 0), 'Yes, you get the [withheld W-0042] on this renewal.');
      assert.equal(U.withholdSpans(texts[1]!, hits, 1), texts[1]);
    } finally {
      await t.done();
    }
  });

  test('ranges are UTF-8 bytes; overlaps merge into the first hit; no range is ignored; bad ranges throw', () => {
    const text = 'café \u{1f600} secret one, secret two.';
    const raw = Buffer.from(text);
    const a = raw.indexOf('secret one');
    const b = raw.indexOf('secret two');
    const h = (t: number, id: string, range: [number, number] | null): Hit => ({ text: t, id, marker: 0, range });
    const hits = [h(0, 'W-1', [b, b + 10]), h(0, 'W-1', [a, a + 10]), h(1, 'W-9', [0, 4]), h(0, 'W-3', null)];
    assert.equal(U.withholdSpans(text, hits, 0), 'café \u{1f600} [withheld W-1], [withheld W-1].');
    const over = [h(0, 'W-1', [a, a + 6]), h(0, 'W-2', [a + 3, a + 10])];
    assert.equal(U.withholdSpans(text, over, 0), 'café \u{1f600} [withheld W-1], secret two.');
    assert.throws(() => U.withholdSpans('abc', [h(0, 'W-1', [1, 9])], 0), /outside/);
    assert.throws(() => U.withholdSpans('é', [h(0, 'W-1', [1, 2])], 0), /inside a character/);
  });
});

describe('what the module promises (T16, TypeScript half)', () => {
  test('results have no success flag and no truth value', async () => {
    const t = await setup(storyHandlers());
    try {
      const [mem0, lg] = story();
      const pl = await U.plan(t.client, subject(), { connectors: [mem0, lg] });
      const flags = ['ok', ...rot('cnffrq pyrna qbar').split(' ')];
      for (const r of [pl, await U.apply(t.client, pl, [mem0, lg], { bound: false }), await U.verify(t.client, 'W-0042'), await U.restore(t.client, 'W-0042', { connectors: [mem0, lg] }), (await U.show(t.client, 'W-0042')) as U.Manifest]) {
        assert.ok(flags.every((f) => !(f in r)), flags.join());
        assert.ok(['status', 'acted', 'lookedAt', 'notReached', 'never', 'raw'].every((k) => k in r) || 'state' in r);
        assert.ok(Object.isFrozen(r));
      }
    } finally {
      await t.done();
    }
  });

  test('HEADER and NOT_REACHED are the wire fixture', () => {
    assert.deepEqual([...U.NOT_REACHED], ex(PLAN).result.never);
    assert.equal(U.NOT_REACHED.length, 12);
    assert.equal(U.HEADER, 'Withsay changes no model. A withholding acts on the channels listed below and on nothing else.');
  });

  test('no banned word in the module or its helpers (whole words; the twelve fixed strings are shared and exempt)', () => {
    const banned = rot('sbetbggra sbetbg sbetrg pbagnvarq qryrgrq pyrna fnsr pbzcyvnag pbzcyvnapr tbar renfrq chetrq erzbirq cnffrq hayrnearq').split(' ');
    const stems = banned.map((w) => (w.startsWith('forg') ? `${w}\\w*` : w)).join('|');
    for (const f of ['unlearn.ts', 'withheld.ts']) {
      let src = readFileSync(fileURLToPath(new URL(`../../src/${f}`, import.meta.url)), 'utf8');
      for (const fixed of U.NOT_REACHED) src = src.replace(fixed, '');
      assert.deepEqual(src.match(new RegExp(`\\b(?:${stems})\\b`, 'gi')) ?? [], [], f);
    }
  });

  test('the module imports no store package and no runtime dependency', () => {
    const src = readFileSync(fileURLToPath(new URL('../../src/unlearn.ts', import.meta.url)), 'utf8');
    const from = [...src.matchAll(/^import .* from '([^']+)'/gm)].map((m) => m[1]);
    assert.ok(from.every((f) => f!.startsWith('./')), from.join());
  });
});

// --- WP11: an apply bound to the plan digest (review-response.md W5) ---
describe('an apply bound to the plan digest', () => {
  const SHA = 'a'.repeat(64);
  const w5 = () =>
    [12, 13, 14].map((i) => {
      const e = ex(i);
      for (const part of [e.request, e.result]) for (const k of ['expected_plan_sha256', 'plan_sha256']) if (part[k] === '<computed>') part[k] = SHA;
      return e;
    }) as [Wire, Wire, Wire];
  const bound = async (extra: Record<string, Handler> = {}) => {
    const [planEx, applyEx] = w5();
    const t = await setup({ unlearn_plan: seq(planEx.result), unlearn_apply: seq(applyEx.result), unlearn_report: seq(ex(REPORT_APPLY).result), ...extra });
    const [mem0] = story();
    const pl = await U.plan(t.client, subject(), { connectors: [mem0!], paths: ['scratch/**'], recovery: true, session: 'ops-1' });
    return { t, mem0: mem0!, pl };
  };

  test('the digest and an operation id are sent; the echo is read; the connector acts after it', async () => {
    const { t, mem0, pl } = await bound();
    try {
      assert.equal(pl.bindsDigest, true);
      const ap = await U.apply(t.client, pl, [mem0]);
      const [req] = ops(t.stub, 'unlearn_apply');
      assert.equal(req!.expected_plan_sha256, SHA);
      assert.match(req!.operation_id, /^[A-Za-z0-9._-]{1,64}$/);
      assert.deepEqual([ap.mode, ap.planSha256, ap.replayed], ['bound', SHA, false]);
      assert.equal(mem0.rows.get('m1')!.text, '[withheld W-0043 #1]');
    } finally {
      await t.done();
    }
  });

  test("the operation id is the caller's, and a replay calls no connector", async () => {
    const [, , replayEx] = w5();
    const { t, mem0, pl } = await bound({ unlearn_apply: seq(replayEx.result) });
    try {
      const ap = await U.apply(t.client, pl, [mem0], { operationId: 'renewal-2026-12-12-a' });
      assert.equal(ops(t.stub, 'unlearn_apply')[0]!.operation_id, 'renewal-2026-12-12-a');
      assert.ok(ap.replayed && ap.mode === 'bound');
      assert.ok(!mem0.calls.includes('remove') && ops(t.stub, 'unlearn_report').length === 0, 'nothing was done again');
    } finally {
      await t.done();
    }
  });

  test('a plan that did not say binds_digest sends no apply', async () => {
    const t = await setup({ unlearn_plan: seq(ex(PLAN).result) }); // a daemon that predates W5
    try {
      const [mem0] = story();
      const pl = await U.plan(t.client, subject(), { connectors: [mem0!] });
      assert.equal(pl.bindsDigest, false);
      await assert.rejects(U.apply(t.client, pl, [mem0!]), (e) => e instanceof WithsayError && e.code === 'unsupported' && e.message.includes('does not bind an apply to a plan digest'));
      assert.equal(ops(t.stub, 'unlearn_apply').length, 0);
      assert.deepEqual(mem0!.calls, ['locate']);
    } finally {
      await t.done();
    }
  });

  test("bound: false and a bare draft id are local mode with today's request", async () => {
    const { t, mem0, pl } = await bound({ unlearn_apply: seq({ ...ex(APPLY).result, pending: [] }) });
    try {
      const byFlag = await U.apply(t.client, pl, [mem0], { bound: false });
      const byId = await U.apply(t.client, 'P-7c41e0aa', [mem0]);
      for (const req of ops(t.stub, 'unlearn_apply')) assert.deepEqual(Object.keys(req).sort(), ['draft', 'items', 'resume']);
      assert.deepEqual([byFlag.mode, byId.mode], ['local', 'local']);
    } finally {
      await t.done();
    }
  });

  test('a reply without the digest echo throws before any connector is called', async () => {
    const { t, mem0, pl } = await bound({ unlearn_apply: seq(ex(APPLY).result) }); // pending work, no plan_sha256
    try {
      await assert.rejects(U.apply(t.client, pl, [mem0]), (e) => e instanceof WithsayError && e.code === 'unsupported');
      assert.ok(!mem0.calls.includes('remove'));
      assert.equal(ops(t.stub, 'unlearn_report').length, 0);
    } finally {
      await t.done();
    }
  });

  test("a changed plan surfaces the daemon's invalid_state and a retry reuses the id", async () => {
    const t = await StubServer.start();
    const client = new Client({ endpoint: t.endpoint });
    try {
      const [mem0] = story();
      const pl = await U.plan(client, subject(), { connectors: [mem0!] });
      const first = await U.apply(client, pl, [mem0!], { operationId: 'op.1' });
      assert.deepEqual([first.mode, first.replayed], ['bound', false]);
      assert.equal((await U.apply(client, pl, [mem0!], { operationId: 'op.1' })).replayed, true);
      await assert.rejects(U.apply(client, { ...pl, planSha256: 'b'.repeat(64) }, [mem0!]), (e) => e instanceof WithsayError && e.code === 'invalid_state' && e.message.includes('the plan changed since it was approved'));
    } finally {
      await client.close();
      await t.close();
    }
  });
});
