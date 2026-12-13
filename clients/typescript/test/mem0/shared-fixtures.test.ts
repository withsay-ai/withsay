// spec/conformance/clients/{strike,restore,recheck,scan}.json run through the Mem0 connector against the stub server and the Mem0 fakes.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { Client, WithsayError, WithsayIncomplete } from 'withsay';
import { Mem0Connector, WithsayStruck } from 'withsay/mem0';
import { CONFORMANCE_DIR, StubServer, type Handler } from 'withsay/testing';
import { healthOf, PROFILE_ROWS } from '../fixtures.js';
import { FakeMemory, FakePlatform } from './fakes.js';

type Wire = Record<string, any>;
const load = (name: string): any => JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', name), 'utf8'));
const USER = { user_id: 'u1' };
const strikeFx = load('strike.json');
const base = (id: string): Wire => strikeFx.render.find((r: Wire) => r.id === id);

interface RigOptions {
  handlers?: Record<string, Handler>;
  withdrawn?: Wire[];
  onIncomplete?: 'proceed' | 'stop';
  strict?: boolean;
}

/** A stub whose active errata are `active`, a client on it, and a connector over `mem`. */
async function rig(mem: unknown, active: Wire[], opts: RigOptions = {}) {
  const stub = await StubServer.start({ handlers: opts.handlers, script: { errata: active, withdrawn: opts.withdrawn ?? [] } });
  const client = new Client({ endpoint: stub.endpoint });
  const conn = new Mem0Connector(mem, { filters: USER, session: null, client, onIncomplete: opts.onIncomplete, strict: opts.strict });
  return {
    stub,
    conn,
    close: async () => {
      await client.close();
      await stub.close();
    },
  };
}

describe('strike.json through the connector', () => {
  for (const row of strikeFx.withdraw) {
    test(`withdraw ${row.id}`, async () => {
      const three = base(row.base);
      const mem = new FakeMemory();
      const id = mem.seed(three.expect.text, three.expect.metadata);
      const r = await rig(mem, three.errata);
      try {
        const active = new Set<string>(three.errata.map((e: Wire) => e.erratum_id));
        for (const step of row.steps) {
          active.delete(step.withdraw);
          r.stub.script.errata = three.errata.filter((e: Wire) => active.has(e.erratum_id));
          const report = await r.conn.undo(step.withdraw);
          assert.equal(report.changes.length, 1, `${step.withdraw}: ${JSON.stringify(report)}`);
          assert.equal(report.changes[0]!.applied, true);
          assert.equal(mem.row(id).memory, step.expect.text, step.withdraw);
          assert.deepEqual(mem.row(id).metadata, step.expect.metadata, step.withdraw);
        }
      } finally {
        await r.close();
      }
    });
  }

  for (const row of strikeFx.legacy) {
    test(`legacy ${row.id}`, async () => {
      const mem = new FakeMemory();
      const id = mem.seed(row.item.text, row.item.metadata);
      const handlers = row.named === null ? { errata: () => ({ errata: [], text: '' }) } : undefined;
      const r = await rig(mem, [], { handlers, withdrawn: row.named ?? [] });
      try {
        mem.calls.length = 0;
        const report = await r.conn.undo('E-0001');
        const c = report.changes[0]!;
        assert.equal(report.changes.length, 1);
        assert.equal(c.applied, row.expect.written);
        assert.equal(c.skipped, row.expect.outcome === 'changed' ? 'changed' : null);
        assert.equal(mem.callsTo('update').length, row.expect.written ? 1 : 0);
        assert.equal(c.note, row.expect.note);
        assert.equal(mem.row(id).memory, row.expect.written ? row.item.metadata.withsay_original : row.item.text);
      } finally {
        await r.close();
      }
    });
  }

  test('strike writes one text for every correction the daemon returns, and a second strike writes nothing', async () => {
    const three = base('three');
    const mem = new FakeMemory();
    const id = mem.seed(three.original, three.metadata);
    const r = await rig(mem, three.errata);
    try {
      const report = await r.conn.strike({ apply: true });
      assert.equal(report.changes[0]!.erratumId, 'E-0001');
      assert.equal(mem.row(id).memory, three.expect.text);
      assert.deepEqual(mem.row(id).metadata, three.expect.metadata);
      assert.deepEqual((await r.conn.strike({ apply: true })).changes, []);
      assert.equal(mem.callsTo('update').length, 1);
    } finally {
      await r.close();
    }
  });

  test('a daemon that sends no errata member: the report says one correction per item', async () => {
    const one = base('one');
    const mem = new FakeMemory();
    mem.seed(one.original, one.metadata);
    const r = await rig(mem, one.errata, { handlers: { health: () => ({ version: 'old' }), reasserts: () => ({ erratum: one.errata[0] }) } });
    try {
      assert.deepEqual((await r.conn.strike()).notes, ['this daemon returns one correction per item']);
    } finally {
      await r.close();
    }
  });
});

describe('restore.json', () => {
  for (const [kind, make] of [['oss', () => new FakeMemory()], ['platform', () => new FakePlatform()]] as const) {
    for (const row of load('restore.json')) {
      test(`${kind}: ${row.id}`, async () => {
        const mem = make();
        const id = mem.seed(row.written_at_hold.text, row.written_at_hold.metadata);
        mem.row(id).memory = row.now.text;
        mem.row(id).metadata = structuredClone(row.now.metadata);
        const r = await rig(mem, []);
        try {
          mem.calls.length = 0;
          const o = await r.conn.restore({ n: 1, channel: r.conn.channel, locator: id, act: 'placeholder', placeholder: row.action.placeholder }, row.original);
          assert.equal(o.state, row.expect.state);
          assert.equal(mem.callsTo('update').length, row.expect.written ? 1 : 0);
          if (row.expect.why_contains) assert.ok(o.why?.includes(row.expect.why_contains), String(o.why));
          if (!row.expect.written) return;
          assert.equal(mem.row(id).memory, row.expect.text);
          const { withsay_withheld: trail, ...rest } = mem.row(id).metadata;
          assert.deepEqual(rest, row.expect.metadata);
          assert.equal(trail, kind === 'oss' ? null : undefined, 'OSS cannot drop the key and says so; the platform replaces the metadata');
        } finally {
          await r.close();
        }
      });
    }
  }
});

describe('recheck.json', () => {
  for (const row of load('recheck.json')) {
    test(row.id, async () => {
      const memory = { search: async () => ({ results: row.rows.map((x: Wire) => ({ id: x.id, memory: x.text, metadata: x.metadata })) }) };
      const conn = new Mem0Connector(memory, { filters: USER, session: null });
      if (row.expect.raises) return assert.rejects(conn.reprobe(row.queries), TypeError);
      assert.deepEqual((await conn.reprobe(row.queries)).items, row.expect.items);
    });
  }
});

describe('scan.json write column', () => {
  for (const row of load('scan.json')) {
    for (const mode of ['proceed', 'stop'] as const) {
      test(`${row.id} under ${mode}`, async () => {
        const mem = new FakeMemory();
        const handlers = {
          unlearn_scan: () => {
            if (row.reply.error) throw new WithsayError(row.reply.error.code, row.reply.error.message);
            return { generation: 0, ...row.reply }; // every daemon with the op sends one (frameworks.md §20.1)
          },
        };
        const r = await rig(mem, [], { handlers, onIncomplete: mode });
        try {
          const add = r.conn.add('some text', { userId: 'u1' });
          if (row.write[mode] === 'allowed') await add;
          else await assert.rejects(add, row.reply.hits?.length ? WithsayStruck : WithsayIncomplete);
          assert.equal(mem.callsTo('add').length, row.write[mode] === 'allowed' ? 1 : 0);
        } finally {
          await r.close();
        }
      });
    }
  }

  test('strict keeps its meaning under stop: the daemon error is re-raised as it is', async () => {
    const boom: Handler = () => {
      throw new WithsayError('internal', 'boom');
    };
    const r = await rig(new FakeMemory(), [], { handlers: { unlearn_scan: boom }, onIncomplete: 'stop', strict: true });
    try {
      await assert.rejects(r.conn.add('some text', { userId: 'u1' }), (e) => e instanceof WithsayError && !(e instanceof WithsayIncomplete) && e.code === 'internal');
    } finally {
      await r.close();
    }
  });
});

describe('profile.json through the connector', () => {
  for (const row of PROFILE_ROWS) {
    test(row.id, async () => {
      const mem = new FakeMemory();
      const handlers = { health: healthOf(row), unlearn_scan: () => ({ hits: [], truncated: true }) };
      const r = await rig(mem, [], { handlers, onIncomplete: row.argument ?? undefined });
      try {
        for (const n of [1, 2]) {
          const add = r.conn.add('some text', { userId: 'u1' });
          if (row.expect.write === 'allowed') await add;
          else await assert.rejects(add, WithsayIncomplete);
          assert.equal(mem.callsTo('add').length, row.expect.write === 'allowed' ? n : 0);
        }
        // An error reply is not kept, so it is asked again; any other reply is kept for the connection.
        const asked = r.stub.requests.filter((q) => q.op === 'health').length;
        assert.equal(asked, row.argument === null ? (row.health.error ? 2 : 1) : 0);
      } finally {
        await r.close();
      }
    });
  }
});
