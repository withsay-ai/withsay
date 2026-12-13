// T18 (Mem0, TypeScript): the withholding connector against the existing strict fakes of mem0ai 3.3.1, offline.
// The fakes of test/mem0 refuse `delete`; the subclasses here add `delete`, `search` and a storing platform `add`.
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Client, WithsayError } from 'withsay';
import { Mem0Connector, WITHHELD_KEY, WithsayStruck } from 'withsay/mem0';
import { StubServer, type Handler } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import type { Pending } from 'withsay/unlearn';
import { ops } from './fakes.js';
import { FakeMemory, FakePlatform } from '../mem0/fakes.js';

const USER = { user_id: 'u1' };
const FACT = 'Per the memo we apply the 15% loyalty discount for Globex to this renewal.';
const OTHER = 'The warehouse is closed on the first Monday of September.';
const PH = '[withheld W-0042 #1]';

class OssMemory extends FakeMemory {
  // @ts-expect-error the base fake refuses delete; this one is the connector's delete mode
  async delete(id: string): Promise<{ message: string }> {
    this.calls.push({ name: 'delete', args: [id] });
    if (!this.rows.delete(id)) throw new Error(`Memory with ID ${id} not found`);
    return { message: 'Memory delete accepted' };
  }
  async search(query: string, config: Record<string, any>): Promise<{ results: Record<string, any>[] }> {
    this.calls.push({ name: 'search', args: [query, structuredClone(config)] });
    const words = query.toLowerCase().split(' ');
    const hits = [...this.rows].filter(([, r]) => words.some((w) => r.memory.toLowerCase().includes(w))).map(([id, r]) => ({ id, memory: r.memory, metadata: r.metadata }));
    return { results: hits };
  }
}

class Platform extends FakePlatform {
  // @ts-expect-error the base fake refuses delete; this one is the connector's delete mode
  async delete(id: string): Promise<{ message: string }> {
    this.calls.push({ name: 'delete', args: [id] });
    if (!this.rows.delete(id)) throw new Error('The requested resource was not found');
    return { message: 'delete accepted' };
  }
  override async add(messages: unknown, options: Record<string, any> = {}): Promise<Record<string, any>[]> {
    this.calls.push({ name: 'add', args: [structuredClone(messages), structuredClone(options)] });
    return (messages as { content: string }[]).map((m) => ({ id: this.seed(m.content, options.metadata ?? {}, { user_id: options.userId }), event: 'ADD' }));
  }
  async search(query: string, options: Record<string, any>): Promise<{ results: Record<string, any>[] }> {
    this.calls.push({ name: 'search', args: [query, structuredClone(options)] });
    return { results: [...this.rows].map(([id, r]) => ({ id, memory: r.memory, metadata: r.metadata })) };
  }
}

const pend = (over: Partial<Pending> & { locator: string }): Pending => ({ n: 1, channel: 'store:mem0:u1', act: 'placeholder', placeholder: PH, ...over });

function oss(items: [string, Record<string, unknown>?][] = [[FACT, { source: 'memo' }], [OTHER]]) {
  const memory = new OssMemory();
  const ids = items.map(([t, m]) => memory.seed(t, m ?? {}));
  return { memory, ids, c: new Mem0Connector(memory, { filters: USER, session: null }) };
}
function platform(items: [string, Record<string, unknown>?][] = [[FACT, { source: 'memo' }], [OTHER]]) {
  const memory = new Platform();
  const ids = items.map(([t, m]) => memory.seed(t, m ?? {}));
  return { memory, ids, c: new Mem0Connector(memory, { filters: USER, session: null }) };
}
const text = (m: OssMemory | Platform, id: string) => m.row(id).memory;

describe('Mem0Connector as a withholding connector', () => {
  test('channel name, `can` and `mode`', () => {
    const { c } = oss();
    assert.equal(c.channel, 'store:mem0:u1');
    assert.deepEqual([...c.can], ['placeholder', 'delete']);
    assert.equal(c.mode, 'placeholder');
    assert.equal(new Mem0Connector(new OssMemory(), { filters: USER, session: null, name: 'x', mode: 'delete' }).channel, 'store:mem0:x');
  });

  for (const [name, make] of [['OSS', oss], ['platform', platform]] as const) {
    describe(name, () => {
      test('locate reads the scope, reports complete truthfully and honours limit', async () => {
        const { memory, c } = make();
        const s = await c.locate();
        assert.deepEqual(s.items.map((i) => [i.text, i.metadata]), [[FACT, { source: 'memo' }], [OTHER, {}]]);
        assert.equal(s.complete, true);
        const cut = new Mem0Connector(memory, { filters: USER, session: null, limit: 1 });
        const small = await cut.locate();
        assert.equal(small.items.length, 1);
        assert.equal(small.complete, false);
      });

      test('remove writes the placeholder and the trail key, keeps other metadata, and reads the text back', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        const o = await c.remove(pend({ locator: ids[0]! }));
        assert.deepEqual(o, { state: 'applied', readback: PH });
        assert.equal(text(memory, ids[0]!), PH);
        assert.deepEqual(memory.row(ids[0]!).metadata, { source: 'memo', [WITHHELD_KEY]: 'W-0042#1' });
        assert.equal(text(memory, ids[1]!), OTHER); // an item nobody named is untouched
        assert.equal(memory.callsTo('update').length, 1);
      });

      test('remove is compare-and-set: an item edited after locate is skipped, one never located is skipped', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        memory.row(ids[0]!).memory = 'edited by someone else';
        const o = await c.remove(pend({ locator: ids[0]! }));
        assert.equal(o.state, 'skipped');
        assert.equal(text(memory, ids[0]!), 'edited by someone else');
        assert.equal((await c.remove(pend({ locator: 'nope' }))).state, 'skipped');
        assert.equal(memory.callsTo('update').length, 0);
      });

      test('remove without a placeholder of the fixed form is failed and writes nothing', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        assert.equal((await c.remove(pend({ locator: ids[0]!, placeholder: 'x' }))).state, 'failed');
        assert.equal(memory.callsTo('update').length, 0);
      });

      test('restore puts the exact text back, only while the item is still the placeholder', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        await c.remove(pend({ locator: ids[0]! }));
        const o = await c.restore({ n: 1, channel: c.channel, locator: ids[0]!, act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
        assert.equal(o.state, 'restored');
        assert.equal(o.readback, FACT);
        assert.equal(text(memory, ids[0]!), FACT);
        // the second restore finds the original already there: restored, nothing written (§21.1)
        const updates = memory.callsTo('update').length;
        const again = await c.restore({ n: 1, channel: c.channel, locator: ids[0]!, act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
        assert.deepEqual(again, { state: 'restored', readback: FACT });
        assert.equal(memory.callsTo('update').length, updates);
      });

      test('restore refuses an item that changed after apply', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        await c.remove(pend({ locator: ids[0]! }));
        memory.row(ids[0]!).memory = 'someone wrote this after the withholding';
        const o = await c.restore({ n: 1, channel: c.channel, locator: ids[0]! , act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
        assert.equal(o.state, 'not_restored');
        assert.equal(text(memory, ids[0]!), 'someone wrote this after the withholding');
      });

      test('delete, then restore re-adds the text with infer false under a new id', async () => {
        const { memory, ids, c } = make();
        await c.locate();
        const d = await c.remove(pend({ locator: ids[0]!, act: 'delete', placeholder: null }));
        assert.deepEqual(d, { state: 'applied', readback: null });
        assert.equal(memory.rows.has(ids[0]!), false);
        const r = await c.restore({ n: 1, channel: c.channel, locator: ids[0]!, act: 'delete' }, { text: FACT, metadata: { source: 'memo' } });
        assert.equal(r.state, 'restored_new_id');
        assert.ok(r.newId && r.newId !== ids[0]);
        assert.equal(text(memory, r.newId!), FACT);
        assert.deepEqual(memory.row(r.newId!).metadata, { source: 'memo' });
        const [, opts] = memory.callsTo('add').at(-1)! as [unknown, Record<string, any>];
        assert.deepEqual([opts.userId, opts.infer], ['u1', false]);
      });

      test('reprobe is a retrieval route that never claims to be complete', async () => {
        const { c } = make();
        const route = (await c.reprobe(['Globex discount', 'warehouse'])) as Record<string, any>;
        assert.deepEqual([route.kind, route.name, route.queries, route.complete], ['retrieval', 'store:mem0:u1', ['Globex discount', 'warehouse'], false]);
        assert.ok(route.items.some((i: Record<string, string>) => i.text === FACT));
      });
    });
  }

  test('OSS cannot drop the trail key: restore sets it to null and says so; metadata of the item is otherwise exact', async () => {
    const { memory, ids, c } = oss();
    await c.locate();
    await c.remove(pend({ locator: ids[0]! }));
    const o = await c.restore({ n: 1, channel: c.channel, locator: ids[0]!, act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
    assert.equal(o.state, 'restored');
    assert.match(o.why ?? '', /withsay_withheld/);
    assert.deepEqual(memory.row(ids[0]!).metadata, { source: 'memo', [WITHHELD_KEY]: null });
  });

  test('restore also needs the trail key to name this action', async () => {
    const { memory, ids, c } = oss();
    await c.locate();
    await c.remove(pend({ locator: ids[0]! }));
    const o = await c.restore({ n: 2, channel: c.channel, locator: ids[0]!, act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
    assert.equal(o.state, 'not_restored');
    assert.equal(text(memory, ids[0]!), PH);
  });

  test('delete mode through the client: restore re-adds although the daemon\'s pending entry names no act', async () => {
    const memory = new OssMemory();
    const id = memory.seed(FACT, { source: 'memo' });
    const c = new Mem0Connector(memory, { filters: USER, session: null, mode: 'delete' });
    const t = await StubServer.start({
      handlers: {
        unlearn_plan: () => ({ draft: 'P-1', plan_sha256: 'x', occurrences: [{ n: 0, channel: 'store:mem0:u1', locator: id, act: 'delete', actor: 'caller' }], not_reached: [], sessions: [], never: [], status: 'planned' }),
        unlearn_apply: () => ({ id: 'W-0042', status: 'partly_applied', actions: [], pending: [{ n: 0, channel: 'store:mem0:u1', locator: id, act: 'delete', pre_hs: 'h' }], recovery: 'vault' }),
        unlearn_report: (p) => ({ id: 'W-0042', status: 'applied', actions: p.results.map((r: Record<string, unknown>) => ({ n: r.n, state: r.state })) }),
        unlearn_restore: () => ({ id: 'W-0042', status: 'partly_restored', actions: [], pending: [{ n: 0, channel: 'store:mem0:u1', locator: id, post_hs: 'h', original: { text: FACT, metadata: { source: 'memo' }, vector: null } }], recovery: 'vault' }),
      },
    });
    const client = new Client({ endpoint: t.endpoint });
    try {
      const pl = await U.plan(client, { id: 's', text: FACT, markers: ['loyalty discount'] }, { connectors: [c] });
      assert.equal(ops(t, 'unlearn_plan')[0]!.channels[0].mode, 'delete');
      await U.apply(client, pl, [c], { bound: false });
      assert.equal(memory.rows.size, 0);
      assert.deepEqual(ops(t, 'unlearn_report')[0]!.results, [{ n: 0, state: 'applied', readback: null, why: null }]);
      await U.restore(client, 'W-0042', { connectors: [c] });
      const [row] = ops(t, 'unlearn_report').slice(-1);
      assert.deepEqual(row!.results.map((r: Record<string, unknown>) => [r.state, r.readback]), [['restored_new_id', FACT]]);
      assert.ok(row!.results[0].new_id && row!.results[0].new_id !== id);
    } finally {
      await client.close();
      await t.close();
    }
  });

  test('platform: metadata returns to the exact original, with no trail key', async () => {
    const { memory, ids, c } = platform();
    await c.locate();
    await c.remove(pend({ locator: ids[0]! }));
    const o = await c.restore({ n: 1, channel: c.channel, locator: ids[0]!, act: 'placeholder' }, { text: FACT, metadata: { source: 'memo' } });
    assert.deepEqual(o, { state: 'restored', readback: FACT });
    assert.deepEqual(memory.row(ids[0]!).metadata, { source: 'memo' });
  });

  test('an immutable platform memory is failed with the store message', async () => {
    const { memory, ids, c } = platform();
    memory.immutable.add(ids[0]!);
    await c.locate();
    const o = await c.remove(pend({ locator: ids[0]! }));
    assert.equal(o.state, 'failed');
    assert.match(o.why ?? '', /Immutable/);
    assert.equal(text(memory, ids[0]!), FACT);
  });

  test('locate fills sourceVersion from a string `source_version` in the metadata', async () => {
    const { c } = oss([['tagged', { source_version: 'v-7' }], ['untagged', { k: 1 }], ['not a string', { source_version: 7 }]]);
    assert.deepEqual((await c.locate()).items.map((i) => i.sourceVersion), ['v-7', null, null]);
  });

  test('the connector declares what it cannot reach, for plan to print', () => {
    assert.ok(oss().c.notReached.some((n) => n.includes('history rows')));
  });

  test('Mem0 history keeps the replaced text: the connector says nothing of it and the fake shows it', async () => {
    const { memory, ids, c } = oss();
    await c.locate();
    await c.remove(pend({ locator: ids[0]! }));
    assert.ok((await memory.history(ids[0]!)).some((h) => h.previousValue === FACT));
  });
});

describe('guarded writes refuse withheld content', () => {
  async function withStub(handlers: Record<string, Handler>) {
    const stub = await StubServer.start({ handlers });
    const client = new Client({ endpoint: stub.endpoint });
    return { stub, client, done: async () => (await client.close(), await stub.close()) };
  }

  test('add is rejected with the withholding id and writes nothing', async () => {
    const t = await withStub({ unlearn_scan: () => ({ hits: [{ text: 0, id: 'W-0042', marker: 0, range: [0, 5] }] }) });
    try {
      const memory = new OssMemory();
      const c = new Mem0Connector(memory, { filters: USER, session: 's', client: t.client });
      await assert.rejects(c.add(`remember: ${FACT}`, { userId: 'u1' }), (e) => e instanceof WithsayStruck && e.withheldId === 'W-0042' && !e.message.includes('loyalty'));
      assert.equal(memory.callsTo('add').length, 0);
      const scans = t.stub.requests.filter((r) => r.op === 'unlearn_scan');
      assert.deepEqual(scans.map((r) => r.params), [{ texts: [`remember: ${FACT}`], session: 's', record: true, site: 'write_back' }]);
    } finally {
      await t.done();
    }
  });

  test('a message list is read once for both checks; a daemon with nothing withheld lets the write through', async () => {
    const t = await withStub({});
    try {
      const memory = new OssMemory();
      const c = new Mem0Connector(memory, { filters: USER, session: 's', client: t.client });
      await c.add([{ role: 'user', content: 'a note' }, { role: 'user', content: 'another note' }], { userId: 'u1' });
      assert.equal(memory.callsTo('add').length, 1);
      assert.deepEqual(t.stub.requests.filter((r) => r.op === 'unlearn_scan').map((r) => r.params.texts), [['a note', 'another note']]);
    } finally {
      await t.done();
    }
  });

  test('a daemon that does not know unlearn_scan has nothing withheld, even under strict', async () => {
    const t = await withStub({});
    delete (t.stub.handlers as Record<string, Handler>).unlearn_scan;
    try {
      const memory = new OssMemory();
      const c = new Mem0Connector(memory, { filters: USER, session: 's', client: t.client, strict: true });
      await c.add('a note', { userId: 'u1' });
      assert.equal(memory.callsTo('add').length, 1);
    } finally {
      await t.done();
    }
  });

  test('any other daemon error under strict is thrown, and the write does not happen', async () => {
    const t = await withStub({
      unlearn_scan: () => {
        throw new WithsayError('invalid_state', 'no ledger');
      },
    });
    try {
      const memory = new OssMemory();
      const c = new Mem0Connector(memory, { filters: USER, session: 's', client: t.client, strict: true });
      await assert.rejects(c.add('a note', { userId: 'u1' }), (e) => e instanceof WithsayError && e.code === 'invalid_state');
      assert.equal(memory.callsTo('add').length, 0);
    } finally {
      await t.done();
    }
  });
});
