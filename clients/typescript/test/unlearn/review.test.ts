// TS1: unlearn.md §21.1 to §21.3 and frameworks.md §21.1 in TypeScript. Stub daemon and fakes; the real-daemon
// cases at the end skip on a binary without the capability.
import assert from 'node:assert/strict';
import { after, before, describe, test } from 'node:test';
import { Client, WithsayError, WithsayIncomplete } from 'withsay';
import { Mem0Connector, WithsayStruck, WITHHELD_KEY } from 'withsay/mem0';
import { Daemon, StubServer, type Handler, type StubOptions } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import { FakeConnector, ops } from './fakes.js';
import { FakeMemory } from '../mem0/fakes.js';

const ALL = ['unlearn_reconcile', 'restore_coverage', 'hold_scope', 'channel_support'];
const PH = '[withheld W-0042 #1]';
const FACT = 'Per the memo we apply the 15% loyalty discount for Globex to this renewal.';

async function withStub(capabilities: string[], handlers: Record<string, Handler>, body: (c: Client, s: StubServer) => Promise<void>, opts: StubOptions = {}): Promise<void> {
  const stub = await StubServer.start({ ...opts, script: { capabilities, ...opts.script }, handlers });
  const client = new Client({ endpoint: stub.endpoint });
  try {
    await body(client, stub);
  } finally {
    await client.close();
    await stub.close();
  }
}

const pending = (n: number, locator: string, extra: Record<string, unknown> = {}) => ({ n, channel: 'store:s', locator, act: 'placeholder', placeholder: `[withheld W-0042 #${n}]`, ...extra });
const applyReply = (extra: Record<string, unknown> = {}) => ({ id: 'W-0042', status: 'partly_applied', actions: [{ n: 1, state: 'intent' }], pending: [pending(1, 'a')], recovery: 'vault', ...extra });

class Throws extends FakeConnector {
  override async remove(): Promise<U.Outcome> {
    this.calls.push('remove');
    throw new Error('TimeoutError: the store did not reply');
  }
  override async restore(): Promise<U.Outcome> {
    this.calls.push('restore');
    throw new Error('TimeoutError: the store did not reply');
  }
}

describe('§21.1 unknown outcomes', () => {
  const report: Handler = (p) => ({ id: p.id, status: 'partly_applied', actions: p.results.map((r: any) => ({ n: r.n, state: r.state })), ...(p.results.some((r: any) => r.state === 'unknown') && { unresolved: [1] }) });
  const original = { text: 'x', metadata: {}, vector: null };

  test('a connector exception is unknown with the capability, failed / not_restored without', async () => {
    for (const [caps, applied, restored, unresolved] of [[ALL, 'unknown', 'unknown', [1]], [[], 'failed', 'not_restored', []]] as const) {
      await withStub([...caps], { unlearn_apply: () => applyReply(), unlearn_restore: () => applyReply({ pending: [pending(1, 'a', { original })] }), unlearn_report: report }, async (client, stub) => {
        const c = new Throws('s', { a: 'x' });
        const a = await U.apply(client, 'P-1', [c]);
        const r = await U.restore(client, 'W-0042', { connectors: [c] });
        assert.deepEqual(ops(stub, 'unlearn_report').map((p) => p.results[0].state), [applied, restored]);
        assert.deepEqual(a.unresolved, unresolved);
        assert.equal(a.acted.length, 0);
        assert.equal(r.acted.length, 0);
      });
    }
  });

  test('a connector that answers failed to a restore is reported not_restored; unknown without the capability is today\'s state', async () => {
    class Says extends FakeConnector {
      override async restore(): Promise<U.Outcome> {
        return { state: 'failed', why: 'rejected' };
      }
      override async remove(): Promise<U.Outcome> {
        return { state: 'unknown', why: 'lost' };
      }
    }
    await withStub([], { unlearn_apply: () => applyReply(), unlearn_restore: () => applyReply({ pending: [pending(1, 'a', { original })] }), unlearn_report: report }, async (client, stub) => {
      await U.apply(client, 'P-1', [new Says('s', { a: 'x' })]);
      await U.restore(client, 'W-0042', { connectors: [new Says('s', { a: 'x' })] });
      assert.deepEqual(ops(stub, 'unlearn_report').map((p) => p.results[0].state), ['failed', 'not_restored']);
    });
  });

  // §21.1: the first call may have written before it stopped, so a replay or a resume never writes blind.
  test('a replay or a resume reports the pending actions unknown and dispatches only what the daemon sends back', async () => {
    for (const how of [{ operationId: 'op' }, { resume: true }]) {
      for (const caps of [ALL, []]) {
        const handlers: Record<string, Handler> = {
          unlearn_apply: () => applyReply({ replayed: 'operationId' in how, actions: [{ n: 1, state: 'intent' }, { n: 2, state: 'intent' }], pending: [pending(1, 'a'), pending(2, 'b')] }),
          unlearn_report: (p) => ({ id: p.id, status: 'partly_applied', actions: p.results.map((r: any) => ({ n: r.n, state: r.state })), ...(p.results[0].state === 'unknown' && { unresolved: [1, 2] }) }),
          unlearn_show: () => ({ id: 'W-0042', unresolved: [1, 2], actions: [{ n: 1, channel: 'store:s', locator: 'a', act: 'placeholder', state: 'unknown' }, { n: 2, channel: 'store:s', locator: 'b', act: 'placeholder', state: 'unknown' }] }),
          unlearn_reconcile: () => ({ id: 'W-0042', status: 'partly_applied', actions: [{ n: 1, state: 'intent', decision: 'pending' }, { n: 2, state: 'skipped', decision: 'settled', why: 'changed' }], pending: [pending(1, 'a')], unresolved: [] }),
        };
        await withStub(caps, handlers, async (client, stub) => {
          const c = new FakeConnector('s', { a: 'x', b: 'y' });
          (c as U.Connector).read = async (p) => ({ present: true, text: c.rows.get(p.locator)!.text });
          const a = await U.apply(client, 'P-1', [c], how);
          const removes = c.calls.filter((x) => x === 'remove').length;
          if (!caps.length) {
            assert.deepEqual([removes, ops(stub, 'unlearn_report'), a.lookedAt.map((x) => x.state)], [0, [], ['pending', 'pending']]);
            return;
          }
          assert.deepEqual(ops(stub, 'unlearn_report').map((p) => p.results.map((r: any) => [r.n, r.state])), [[[1, 'unknown'], [2, 'unknown']], [[1, 'applied']]]);
          assert.equal(removes, 1);
          assert.deepEqual([a.acted.map((x) => x.n), a.lookedAt.map((x) => x.n), a.unresolved], [[1], [2], []]);
          assert.deepEqual(a.conflicts, { remove: 1 });
        });
      }
    }
  });

  test('a resume of a Plan sends no operation id of its own', async () => {
    await withStub(ALL, {}, async (client, stub) => {
      const plan = await U.plan(client, { id: 's', text: FACT, markers: [] }, { connectors: [] });
      await U.apply(client, plan, [], { resume: true });
      assert.ok(!('operation_id' in ops(stub, 'unlearn_apply')[0]!));
    }, { script: { bindsDigest: true } });
  });

  test('conflicts and replan count the changed items', async () => {
    await withStub(ALL, { unlearn_apply: () => applyReply({ actions: [{ n: 0, state: 'skipped', why: 'conflict: changed since it was read' }, { n: 1, state: 'intent' }] }), unlearn_report: report }, async (client) => {
      const c = new FakeConnector('s', { a: 'x' });
      c.remove = async () => ({ state: 'skipped', why: 'changed since locate' });
      const a = await U.apply(client, 'P-1', [c]);
      assert.deepEqual(a.conflicts, { remove: 2 });
      assert.equal(a.replan, '2 item(s) changed since they were read; plan again');
    });
    await withStub(ALL, { unlearn_apply: () => applyReply({ actions: [], pending: [] }) }, async (client) => {
      const a = await U.apply(client, 'P-1', []);
      assert.deepEqual([a.conflicts, a.replan], [{}, null]);
    });
  });

  test('reconcile reads each unresolved caller action and names no outcome', async () => {
    const show = {
      id: 'W-0042',
      unresolved: [0, 1, 2, 3],
      actions: [
        { n: 0, channel: 'file:n.md', locator: 'n.md', act: 'placeholder', actor: 'daemon', state: 'unknown' },
        { n: 1, channel: 'store:s', locator: 'a', act: 'placeholder', actor: 'caller', state: 'unknown' },
        { n: 2, channel: 'store:s', locator: 'gone', act: 'placeholder', actor: 'caller', state: 'unknown' },
        { n: 3, channel: 'store:other', locator: 'z', act: 'placeholder', actor: 'caller', state: 'unknown' },
      ],
    };
    const reply = {
      id: 'W-0042',
      status: 'partly_applied',
      actions: [{ n: 1, state: 'applied', decision: 'settled' }, { n: 2, state: 'intent', decision: 'pending' }, { n: 3, state: 'unknown', decision: 'unknown' }, { n: 4, state: 'applied', decision: 'pending' }],
      pending: [{ n: 4, channel: 'store:s', locator: 'b', act: 'placeholder', original: { text: 'secret' } }],
      unresolved: [3],
    };
    const unlearn_report: Handler = () => ({ id: 'W-0042', status: 'partly_applied', actions: [{ n: 4, state: 'restored' }], unresolved: [3] });
    await withStub(ALL, { unlearn_show: () => show, unlearn_reconcile: () => reply, unlearn_report }, async (client, stub) => {
      const c = new FakeConnector('s', { a: PH });
      (c as U.Connector).read = async (p) => (p.locator === 'a' ? { present: true, text: PH } : null);
      const r = await U.reconcile(client, 'W-0042', [c], { declare: { 3: 'not_applied' }, declaredBy: { operator: 'kim', note: 'checked' } });
      assert.deepEqual(ops(stub, 'unlearn_reconcile')[0], {
        id: 'W-0042',
        results: [{ n: 1, available: true, present: true, readback: PH }, { n: 2, available: false, present: false, readback: null }],
        declared_by: { operator: 'kim', note: 'checked' },
        declare: { '3': 'not_applied' },
      });
      assert.equal(r.replayed, false);
      assert.deepEqual(r.acted.map((a) => a.n), [1, 4]);
      assert.deepEqual(r.lookedAt.map((a) => a.n), [2, 3]);
      assert.deepEqual(r.unresolved, [3]);
      assert.ok(!JSON.stringify(r).includes('secret'), 'no withheld text is kept');
      assert.deepEqual(c.calls.filter((x) => x === 'remove' || x === 'restore'), ['restore'], 'only what the daemon sends back is written');
      assert.ok(c.calls.indexOf('locate') < c.calls.indexOf('restore'), 'located before it is read');
    });
  });

  test('a daemon without unlearn_reconcile cannot reconcile; a dry run\'s would_stay_withheld is not acted', async () => {
    await withStub([], {}, async (client, stub) => {
      await assert.rejects(U.reconcile(client, 'W-0042'), { code: 'unsupported' });
      assert.equal(ops(stub, 'unlearn_reconcile').length, 0);
    });
    const dry = { id: 'W-0042', status: 'applied', actions: [{ n: 1, state: 'would_stay_withheld' }] };
    await withStub(ALL, { unlearn_restore: () => dry }, async (client) => {
      const r = await U.restore(client, 'W-0042', { dryRun: true });
      assert.deepEqual([r.acted.length, r.lookedAt.map((a) => a.n)], [0, [1]]);
    });
  });
});

// §21.4: applying under fewer members than the caller gave would bind less than was asked.
describe('§21.4 approval binding', () => {
  const base = { approver: 'kim', policy_version: '1', expires_at: '2099-01-01T00:00:00Z' };
  const bound = { ...base, plan_sha256: 'ab'.repeat(32), scope: 'tenant-a', action_class: 'reversible', reviewer: 'lee' } as const;

  test('the members are sent only to a daemon that can bind them', async () => {
    const reply = () => applyReply({ actions: [], pending: [] });
    await withStub(['approval_binding'], { unlearn_apply: reply }, async (client, stub) => {
      await U.apply(client, 'P-1', [], { approval: bound });
      assert.deepEqual(ops(stub, 'unlearn_apply')[0]!.approval, bound);
    });
    await withStub([], { unlearn_apply: reply }, async (client, stub) => {
      await assert.rejects(U.apply(client, 'P-1', [], { approval: bound }), { code: 'unsupported' });
      await assert.rejects(U.apply(client, 'P-1', [], { approval: { ...base, reviewer: 'lee' } }), { code: 'unsupported' });
      assert.equal(ops(stub, 'unlearn_apply').length, 0);
      await U.apply(client, 'P-1', [], { approval: base });
      assert.equal(ops(stub, 'unlearn_apply').length, 1);
    });
  });
});

describe('§21.2 overlapping holds', () => {
  test('a covered action is listed, not offered; now_eligible and the report\'s reasons come through', async () => {
    const restore = { id: 'W-0042', status: 'partly_restored', actions: [{ n: 1, state: 'still_withheld', by: ['W-0043'] }, { n: 2, state: 'applied' }], pending: [pending(2, 'a', { original: { text: 'x' } })], now_eligible: [{ id: 'W-0001', n: [1] }] };
    const report = { id: 'W-0042', status: 'partly_restored', actions: [{ n: 2, state: 'restored', covered_by: ['W-0044'] }], reasons: ['W-0044 covers 1 restored item; plan W-0044 again'] };
    await withStub(ALL, { unlearn_restore: () => restore, unlearn_report: () => report }, async (client) => {
      const r = await U.restore(client, 'W-0042', { connectors: [new FakeConnector('s', { a: 'x' })] });
      assert.deepEqual(r.stillWithheld.map((a) => [a.n, a.by]), [[1, ['W-0043']]]);
      assert.deepEqual(r.acted.map((a) => a.n), [2]);
      assert.deepEqual(r.lookedAt.map((a) => a.n), [1]);
      assert.deepEqual(r.nowEligible, [{ id: 'W-0001', n: [1] }]);
      assert.deepEqual(r.needsAttention, report.reasons);
    });
  });
});

describe('§21.3 hold scope and §21.1 channel support on the wire', () => {
  const subject: U.Subject = { id: 's', text: 't', markers: ['a marker of twelve'], guardScope: 'tenant-a' };

  test('guard_scope and support are sent only with their capability', async () => {
    for (const caps of [ALL, []]) {
      await withStub(caps, {}, async (client, stub) => {
        const c = new FakeConnector('s', { a: 'x' });
        (c as U.Connector).support = { writers: 'refused' };
        await U.plan(client, subject, { connectors: [c] });
        const p = ops(stub, 'unlearn_plan')[0]!;
        assert.equal(p.subject.guard_scope, caps.length ? 'tenant-a' : undefined);
        assert.deepEqual(p.channels[0].support, caps.length ? { writers: 'refused' } : undefined);
      });
    }
  });

  test('a scoped writer: the scope is sent with the capability; without it stop refuses and proceed scans unscoped', async () => {
    const guarded = (client: Client, onIncomplete: 'stop' | 'proceed') => new Mem0Connector(new FakeMemory(), { filters: { user_id: 'u1' }, session: null, client, onIncomplete, guardScope: 'tenant-a' });
    await withStub(ALL, {}, async (client, stub) => {
      await guarded(client, 'stop').add('nothing withheld', { userId: 'u1' });
      assert.equal(ops(stub, 'unlearn_scan')[0]!.scope, 'tenant-a');
    });
    await withStub([], {}, async (client, stub) => {
      await assert.rejects(guarded(client, 'stop').add('nothing withheld', { userId: 'u1' }), (e: unknown) => e instanceof WithsayIncomplete && e.why === 'the daemon cannot scope holds');
      await guarded(client, 'proceed').add('nothing withheld', { userId: 'u1' });
      assert.deepEqual(ops(stub, 'unlearn_scan').map((p) => 'scope' in p), [false, false]);
    });
    await withStub([], {}, async (client) => {
      await assert.rejects(guarded(client, 'proceed').add('a struck claim', { userId: 'u1' }), WithsayStruck);
    }, { script: { errata: [{ erratum_id: 'E-0001', claim_id: 'C-1', excerpt: 'x', reason: 'y', date: 'd', receipt: 'sha256:0', display: 'x', text: 'x' }] } });
  });
});

describe('§21.1 the hold generation', () => {
  test('a scan reply without one refuses the write under stop, and warns once under proceed', async () => {
    await withStub([], { unlearn_scan: () => ({ hits: [] }) }, async (client) => {
      const memory = new FakeMemory();
      const connector = (onIncomplete: 'stop' | 'proceed') => new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: null, client, onIncomplete });
      await assert.rejects(connector('stop').add('a note', { userId: 'u1' }), (e: Error) => e instanceof WithsayIncomplete && /generation/.test(e.message));
      assert.equal(memory.rows.size, 0, 'refused before the write');
      const warnings: string[] = [];
      const on = (w: Error) => warnings.push(w.message);
      process.on('warning', on);
      await connector('proceed').add('one', { userId: 'u1' });
      await connector('proceed').add('two', { userId: 'u1' });
      await new Promise((r) => setImmediate(r));
      process.off('warning', on);
      assert.equal(memory.rows.size, 2);
      assert.equal(warnings.filter((w) => /generation/.test(w)).length, 1);
    });
  });

  test('a guard scope outside the daemon\'s bounds is refused at construction', () => {
    for (const guardScope of ['', 'x'.repeat(129), 'é'.repeat(65)]) {
      assert.throws(() => new Mem0Connector(new FakeMemory(), { filters: { user_id: 'u1' }, session: null, guardScope }), /guardScope/);
    }
    new Mem0Connector(new FakeMemory(), { filters: { user_id: 'u1' }, session: null, guardScope: 'x'.repeat(128) });
  });
});

describe('Mem0: §21.1 states, single_writer, the same item held twice', () => {
  const seed = async (text: string, metadata: Record<string, unknown> = {}, extra: { singleWriter?: boolean; client?: Client } = {}) => {
    const memory = new FakeMemory();
    await memory.add(text, { userId: 'u1', infer: false, metadata });
    const c = new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: null, ...extra });
    const [item] = (await c.locate()).items;
    return { memory, c, id: item!.id };
  };
  const act = (id: string, over: Partial<U.Pending> = {}): U.Pending => ({ n: 1, channel: 'store:mem0:u1', locator: id, act: 'placeholder', placeholder: PH, ...over });

  test('an exception before the mutating call is failed / not_restored; at or after it, it reaches the caller as unknown', async () => {
    const boom = async () => {
      throw new Error('lost');
    };
    const before = await seed(FACT);
    before.memory.getAll = boom;
    assert.deepEqual(await before.c.remove(act(before.id)), { state: 'failed', why: 'lost' });
    assert.deepEqual(await before.c.restore(act(before.id), { text: FACT }), { state: 'not_restored', why: 'lost' });
    const at = await seed(FACT);
    at.memory.update = boom;
    await assert.rejects(at.c.remove(act(at.id)), /lost/);
    const back = await seed(PH, { [WITHHELD_KEY]: 'W-0042#1' });
    back.memory.update = boom;
    await assert.rejects(back.c.restore(act(back.id), { text: FACT }), /lost/);
  });

  test('a delete whose reply says nothing is left in the store is unknown', async () => {
    const { memory, c, id } = await seed(FACT);
    Object.assign(memory, { delete: async () => ({}) });
    assert.equal((await c.remove(act(id, { act: 'delete' }))).state, 'unknown');
  });

  test('an item outside the located scope is not final when a delete or a cut scan could hide this write', async () => {
    await withStub(['unlearn_reconcile'], {}, async (client) => {
      const whole = await seed(FACT, {}, { client });
      assert.equal((await whole.c.remove(act('nope'))).state, 'skipped');
      assert.equal((await whole.c.remove(act('nope', { act: 'delete' }))).state, 'unknown');
      const cut = new Mem0Connector(whole.memory, { filters: { user_id: 'u1' }, session: null, client, limit: 1 });
      await cut.locate();
      assert.equal((await cut.remove(act('nope'))).state, 'unknown');
    });
    await withStub([], {}, async (client) => {
      const { c } = await seed(FACT, {}, { client });
      assert.equal((await c.remove(act('nope', { act: 'delete' }))).state, 'skipped');
    });
  });

  test('single_writer false refuses remove and restore and says so in support', async () => {
    const why = 'this store offers no atomic precondition; use a controlled writer';
    const { c, id } = await seed(FACT, {}, { singleWriter: false });
    assert.deepEqual(c.support, { writers: 'refused' });
    assert.deepEqual(await c.remove(act(id)), { state: 'skipped', why });
    assert.deepEqual(await c.restore(act(id), { text: FACT }), { state: 'not_restored', why });
    assert.deepEqual((await seed(FACT)).c.support, { writers: 'single-writer-assumed' });
  });

  test("another hold's placeholder is left alone with restore_coverage, overwritten without", async () => {
    for (const caps of [['restore_coverage'], []]) {
      await withStub(caps, {}, async (client) => {
        const { memory, c, id } = await seed('[withheld W-0007 #3]', { [WITHHELD_KEY]: 'W-0007#3' }, { client });
        const out = await c.remove(act(id));
        if (caps.length) assert.deepEqual(out, { state: 'skipped', why: 'already withheld by W-0007' });
        else assert.equal(out.state, 'applied');
        assert.equal([...memory.rows.values()][0]!.memory, caps.length ? '[withheld W-0007 #3]' : PH);
      });
    }
  });

  test('read says what is there now', async () => {
    const { c, id } = await seed(FACT);
    assert.deepEqual(await c.read(act(id)), { present: true, text: FACT });
    assert.deepEqual(await c.read(act('nope')), { present: false });
    const cut = await seed(FACT);
    const small = new Mem0Connector(cut.memory, { filters: { user_id: 'u1' }, session: null, limit: 1 });
    assert.equal(await small.read(act('nope')), null, 'a cut scope does not show absence');
  });
});

describe('Mem0: a restore that already landed is not written again (§21.1)', () => {
  const act = (locator: string, a: 'placeholder' | 'delete'): U.Pending => ({ n: 1, channel: 'store:mem0:u1', locator, act: a, placeholder: PH });

  test('a placeholder restore that finds the original writes nothing', async () => {
    await withStub(ALL, {}, async (client) => {
      const memory = new FakeMemory();
      await memory.add(FACT, { userId: 'u1', infer: false });
      const id = [...memory.rows.keys()][0]!;
      memory.update = async () => assert.fail('no write');
      const c = new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: null, client });
      assert.deepEqual(await c.restore(act(id, 'placeholder'), { text: FACT, metadata: {} }), { state: 'restored', readback: FACT });
    });
  });

  test('a re-add whose reply is lost is found by its mark, not added twice; an id that exists again is left', async () => {
    await withStub(ALL, {}, async (client) => {
      const memory = new FakeMemory();
      const connector = () => new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: null, client, mode: 'delete' });
      const add = memory.add.bind(memory);
      memory.add = async (...args: Parameters<typeof add>) => {
        await add(...args);
        throw new Error('TimeoutError: the store did not reply');
      };
      await assert.rejects(connector().restore(act('gone', 'delete'), { text: FACT, metadata: { source: 'chat' } }), /TimeoutError/);
      memory.add = add;
      const again = await connector().restore(act('gone', 'delete'), { text: FACT, metadata: { source: 'chat' } });
      assert.equal(again.state, 'restored_new_id');
      assert.equal(memory.rows.size, 1);
      assert.equal([...memory.rows.values()][0]!.metadata?.withsay_restored, 'W-0042#1');
      assert.deepEqual(await connector().restore(act(again.newId!, 'delete'), { text: FACT, metadata: {} }), { state: 'not_restored', why: 'the id exists again' });
    });
  });
});

describe('the framework review ops against a real daemon', () => {
  let daemon: Daemon;
  let client: Client;
  before(async () => {
    assert.ok(process.env.WITHSAY_BIN, 'WITHSAY_BIN must point at a built withsay binary');
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 10 });
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  const subject = (id: string): U.Subject => ({ id, text: `${FACT} (${id})`, markers: ['15% loyalty discount for Globex'] });

  test('§21.1: a lost reply is unknown, reconcile settles it from the read-back, and the original comes back', async (t) => {
    if (!(await client.capabilities()).has('unlearn_reconcile')) return t.skip('the daemon lacks unlearn_reconcile');
    const c = new FakeConnector('mem0:r1', { m1: FACT });
    const remove = c.remove.bind(c);
    c.remove = async (p) => {
      await remove(p);
      throw new Error('TimeoutError: the store did not reply');
    };
    (c as U.Connector).read = async (p) => ({ present: true, text: c.rows.get(p.locator)!.text });
    const p = await U.plan(client, subject('lost-reply'), { connectors: [c], recovery: true });
    const applied = await U.apply(client, p, [c], { operationId: 'op-lost' });
    assert.deepEqual([applied.status, applied.unresolved.length], ['partly_applied', 1]);
    const replay = await U.apply(client, p, [c], { operationId: 'op-lost' });
    assert.deepEqual([replay.replayed, c.calls.filter((x) => x === 'remove').length], [true, 1], 'an unknown action is not dispatched again');
    const settled = await U.reconcile(client, applied.id, [c]);
    assert.deepEqual([settled.status, settled.unresolved], ['applied', []]);
    const restored = await U.restore(client, applied.id, { connectors: [c] });
    assert.equal(restored.status, 'restored');
    assert.equal(c.rows.get('m1')!.text, FACT);
  });

  test('§21.1: a write that did not happen goes back to pending and reconcile sends it', async (t) => {
    if (!(await client.capabilities()).has('unlearn_reconcile')) return t.skip('the daemon lacks unlearn_reconcile');
    const c = new FakeConnector('mem0:r2', { m1: FACT });
    const remove = c.remove.bind(c);
    let lost = true;
    c.remove = async (p) => {
      if (lost) throw new Error('TimeoutError: never sent');
      return remove(p);
    };
    (c as U.Connector).read = async (p) => ({ present: true, text: c.rows.get(p.locator)!.text });
    const p = await U.plan(client, subject('not-sent'), { connectors: [c], recovery: true });
    const applied = await U.apply(client, p, [c], { operationId: 'op-not-sent' });
    assert.equal(applied.unresolved.length, 1);
    lost = false;
    const settled = await U.reconcile(client, applied.id, [c]);
    assert.deepEqual([settled.status, settled.unresolved, settled.acted.map((a) => a.state)], ['applied', [], ['applied']]);
    assert.match(c.rows.get('m1')!.text, /^\[withheld W-/);
    await U.restore(client, applied.id, { connectors: [c] });
  });

  // F01 "before acknowledgment": the store is written, the client stops before `unlearn_report`, then retries.
  for (const [mode, how] of [['placeholder', 'same id'], ['delete', 'same id'], ['placeholder', 'resume'], ['delete', 'resume']] as const) {
    test(`§21.1: a ${mode} written and never reported is not final on retry (${how}), and the original comes back`, async (t) => {
      if (!(await client.capabilities()).has('unlearn_reconcile')) return t.skip('the daemon lacks unlearn_reconcile');
      const user = `ack-${mode}-${how.replace(' ', '-')}`;
      const memory = new FakeMemory();
      Object.assign(memory, { delete: async (id: string) => void memory.rows.delete(id) });
      await memory.add(FACT, { userId: user, infer: false });
      const connector = () => new Mem0Connector(memory, { filters: { user_id: user }, session: null, client, mode });
      const texts = () => [...memory.rows.values()].map((r) => r.memory);
      const p = await U.plan(client, subject(user), { connectors: [connector()], recovery: true });

      const stops = new Client({ endpoint: daemon.endpoint, timeout: 10 });
      const request = stops.request.bind(stops);
      stops.request = async (op, params) => {
        if (op === 'unlearn_report') throw new Error('the process stops here');
        return request(op, params);
      };
      await assert.rejects(U.apply(stops, p, [connector()], { operationId: user }), /stops here/);
      await stops.close();
      const stored = texts();
      assert.ok(mode === 'delete' ? stored.length === 0 : /^\[withheld W-/.test(stored[0]!), 'premise: the store was written');

      const retry = connector(); // a new process: nothing remembered
      let again = await U.apply(client, p, [retry], how === 'resume' ? { resume: true } : { operationId: user });
      if (how === 'same id') assert.equal(again.replayed, true);
      assert.ok(!again.lookedAt.some((a) => a.state === 'failed' || a.state === 'skipped'), JSON.stringify(again.lookedAt));
      if (again.unresolved.length) again = { ...again, ...(await U.reconcile(client, again.id, [retry])) };
      assert.deepEqual([again.status, again.unresolved], ['applied', []]);
      assert.deepEqual(texts(), stored);
      const restored = await U.restore(client, again.id, { connectors: [retry] });
      assert.equal(restored.status, 'restored');
      assert.deepEqual(texts(), [FACT]);
    });
  }

  test('§21.1: a retry keeps an edit made while the client was down', async (t) => {
    if (!(await client.capabilities()).has('unlearn_reconcile')) return t.skip('the daemon lacks unlearn_reconcile');
    const memory = new FakeMemory();
    await memory.add(FACT, { userId: 'edit', infer: false });
    const connector = () => new Mem0Connector(memory, { filters: { user_id: 'edit' }, session: null, client });
    const p = await U.plan(client, subject('edit'), { connectors: [connector()], recovery: true });
    const stops = new Client({ endpoint: daemon.endpoint, timeout: 10 });
    const c = connector();
    c.remove = async () => {
      throw new WithsayError('io', 'the process stops here');
    };
    await assert.rejects(U.apply(stops, p, [c], { operationId: 'edit' }), /stops here/);
    await stops.close();
    const row = [...memory.rows.values()][0]!;
    row.memory = 'Rewritten since the plan.';
    const again = await U.apply(client, p, [connector()], { operationId: 'edit' });
    assert.equal(row.memory, 'Rewritten since the plan.');
    assert.deepEqual(again.lookedAt.map((a) => a.state), ['skipped']);
    await U.restore(client, again.id, { releaseOnly: true }); // the other cases use the same markers
  });

  for (const how of ['reconcile', 'restore again'] as const) {
    test(`§21.1: a delete restored with its reply lost is not added twice (${how})`, async (t) => {
      if (!(await client.capabilities()).has('unlearn_reconcile')) return t.skip('the daemon lacks unlearn_reconcile');
      const user = `twice-${how.replace(' ', '-')}`;
      const memory = new FakeMemory();
      Object.assign(memory, { delete: async (id: string) => void memory.rows.delete(id) });
      for (let i = 0; i < 2; i++) await memory.add(FACT, { userId: user, infer: false }); // two identical: both come back
      const connector = () => new Mem0Connector(memory, { filters: { user_id: user }, session: null, client, mode: 'delete' });
      const p = await U.plan(client, subject(user), { connectors: [connector()], recovery: true });
      const applied = await U.apply(client, p, [connector()]);
      assert.deepEqual([applied.status, memory.rows.size], ['applied', 0]);
      let done: U.Restored | U.Reconciled;
      if (how === 'reconcile') {
        const add = memory.add.bind(memory); // the adds land and their replies are lost
        memory.add = async (...args: Parameters<typeof add>) => {
          await add(...args);
          throw new Error('TimeoutError: the store did not reply');
        };
        assert.equal((await U.restore(client, applied.id, { connectors: [connector()] })).unresolved.length, 2);
        memory.add = add;
        done = await U.reconcile(client, applied.id, [connector()]);
      } else {
        const stops = new Client({ endpoint: daemon.endpoint, timeout: 10 }); // the client stops before the report
        const request = stops.request.bind(stops);
        stops.request = async (op, params) => {
          if (op === 'unlearn_report') throw new Error('the process stops here');
          return request(op, params);
        };
        await assert.rejects(U.restore(stops, applied.id, { connectors: [connector()] }), /stops here/);
        await stops.close();
        done = await U.restore(client, applied.id, { connectors: [connector()] });
      }
      assert.deepEqual([done.status, done.unresolved], ['restored', []]);
      assert.deepEqual([...memory.rows.values()].map((r) => r.memory), [FACT, FACT]);
    });
  }

  for (const order of ['first hold first', 'second hold first'] as const) {
    test(`§21.2: two holds on one item, releasing the ${order}, end with the original`, async (t) => {
      if (!(await client.capabilities()).has('restore_coverage')) return t.skip('the daemon lacks restore_coverage');
      const user = order.replaceAll(' ', '-');
      const memory = new FakeMemory();
      const fact = `${FACT} (${user})`;
      const marker = [`loyalty discount for Globex ${user}`];
      await memory.add(`${fact} ${marker[0]}`, { userId: user, infer: false });
      const original = [...memory.rows.values()][0]!.memory;
      const c = new Mem0Connector(memory, { filters: { user_id: user }, session: null, client });
      const text = () => [...memory.rows.values()][0]!.memory;
      // Both planned before either is applied: a plan made after the first hold finds only its placeholder.
      const planned = [];
      for (const id of [`${user}-one`, `${user}-two`]) planned.push(await U.plan(client, { id, text: original, markers: marker }, { connectors: [c], recovery: true }));
      const one = await U.apply(client, planned[0]!, [c]);
      const placeholder = text();
      const second = await U.apply(client, planned[1]!, [c]);
      assert.equal(text(), placeholder);
      // The daemon skips it: the item no longer reads as it did at the plan. Its markers still guard the text.
      assert.deepEqual([second.status, second.lookedAt.map((a) => a.state)], ['partly_applied', ['skipped']]);
      if (order === 'first hold first') {
        const first = await U.restore(client, one.id, { connectors: [c] });
        assert.equal(first.stillWithheld.length, 1);
        assert.equal(text(), placeholder);
      }
      await U.restore(client, second.id, { releaseOnly: true });
      const again = await U.restore(client, one.id, { connectors: [c] });
      assert.equal(again.status, 'restored');
      assert.equal(text(), original);
    });
  }

  test('§21.3: a scoped hold does not match another scope', async (t) => {
    if (!(await client.capabilities()).has('hold_scope')) return t.skip('the daemon lacks hold_scope');
    const c = new FakeConnector('mem0:r3', { m1: 'The 9% rebate for Initech holds this quarter.' });
    const s: U.Subject = { id: 'scoped', text: 'The 9% rebate for Initech holds this quarter.', markers: ['9% rebate for Initech'], guardScope: 'tenant-a' };
    const applied = await U.apply(client, await U.plan(client, s, { connectors: [c], recovery: true }), [c]);
    const hits = async (scope?: string) => (await client.scan(['the 9% rebate for Initech'], { record: false, ...(scope && { scope }) })).length;
    assert.deepEqual([await hits('tenant-a'), await hits('tenant-b'), await hits()], [1, 0, 1]);
    await U.restore(client, applied.id, { connectors: [c] });
  });
});
