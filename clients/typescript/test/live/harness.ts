// The paired cases of spec/conformance/clients/{strike,restore,recheck}.json through the Mem0 connector and one real
// store (owner-actions-build.md P-O3). A module hands `runPaired` a `Glue` over its store; the daemon is the in-process
// StubServer, so what runs here is the store, except the recheck cases: they hand the connector rows through a `search`
// the harness supplies, so they check the connector's reading of a row, not the store's search. The write guard cases
// (scan.json) are not run by these modules.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { Client } from 'withsay';
import { Mem0Connector } from 'withsay/mem0';
import { CONFORMANCE_DIR, StubServer } from 'withsay/testing';

type Wire = Record<string, any>;
const load = (name: string): any => JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', name), 'utf8'));
const strikeFx = load('strike.json');
const base = (id: string): Wire => strikeFx.render.find((r: Wire) => r.id === id);

export const isDouble = (): boolean => process.env.WITHSAY_LIVE_DOUBLE === '1';

/** The reason a module is skipped, or `undefined` when it can run. Nothing is imported here. */
export function skipReason(provider: string, env: readonly string[], pkgs: readonly string[], doubleOk: boolean): string | undefined {
  if (isDouble()) return doubleOk ? undefined : `${provider}: its glue talks to the provider's client directly, which this repository's doubles cannot carry, so WITHSAY_LIVE_DOUBLE=1 does not run it`;
  const missing = env.filter((n) => !process.env[n]);
  if (missing.length) return `${provider}: not run; set ${missing.join(', ')} (see tools/live-stores/README.md)`;
  for (const pkg of pkgs) {
    try {
      createRequire(import.meta.url).resolve(pkg);
    } catch {
      return `${provider}: not run; the package '${pkg}' is not installed here (see tools/live-stores/README.md)`;
    }
  }
  return undefined;
}

/** A provider's store as the paired cases need it. `memory` is what the connector is given. */
export interface Glue {
  memory: any;
  platform: boolean;
  /** The identity the connector is scoped to, snake-case (`{ user_id: 'withsay-live-...' }`). */
  filters: Wire;
  /** True when a metadata key can be dropped by a write (the platform replaces metadata; OSS merges it). */
  dropsKeys: boolean;
  seed(text: string, metadata: Wire): Promise<string>;
  read(id: string): Promise<{ text: string; metadata: Wire }>;
  /** The connector's own writes so far (`update` and `add`), not the glue's. */
  writes(): number;
  /** Delete what the glue made. */
  finish(): Promise<void>;
}

/** A handle on `raw` that counts the `update` and `add` calls made through it; the glue seeds through `raw` itself. */
export function counting(raw: any): { memory: any; writes: () => number } {
  let n = 0;
  const memory = new Proxy(raw, {
    get(target, prop) {
      const v = Reflect.get(target, prop);
      if (typeof v !== 'function') return v;
      return (...args: unknown[]) => {
        if (prop === 'update' || prop === 'add') n += 1;
        return v.apply(target, args);
      };
    },
  });
  return { memory, writes: () => n };
}

/** One skipped test that carries the reason, so a report counts the module as skipped and says why. */
export function skipped(provider: string, reason: string): void {
  test(`${provider}: paired cases`, { skip: reason }, () => {});
}

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Poll `probe` until it is true, for at most `seconds`; throws naming `what` otherwise. */
export async function settle(probe: () => Promise<boolean>, what: string, seconds = 30): Promise<void> {
  const end = Date.now() + seconds * 1000;
  while (!(await probe())) {
    if (Date.now() > end) throw new Error(`${what} did not appear within ${seconds} s`);
    await wait(500);
  }
}

export function runPaired(provider: string, skip: string | undefined, open: () => Promise<Glue>): void {
  if (skip !== undefined) return skipped(provider, skip);
  describe(`${provider}: paired cases`, () => {
    async function rig(errata: Wire[], fn: (g: Glue, conn: Mem0Connector, stub: StubServer) => Promise<void>): Promise<void> {
      const g = await open();
      const stub = await StubServer.start({ script: { errata, withdrawn: [] } });
      const client = new Client({ endpoint: stub.endpoint });
      try {
        const conn = new Mem0Connector(g.memory, { filters: g.filters, session: null, client, platform: g.platform });
        await fn(g, conn, stub);
      } finally {
        await client.close();
        await stub.close();
        await g.finish();
      }
    }

    for (const row of strikeFx.render) {
      test(`strike writes the fixture: ${row.id}`, async () => {
        const errata = row.errata.map((e: Wire) => ({ ...e, excerpt: String(row.original).split(' ')[0], session: null }));
        await rig(errata, async (g, conn) => {
          const id = await g.seed(row.original, row.metadata);
          const report = await conn.strike({ apply: true });
          assert.deepEqual(report.changes.map((c) => c.applied), [true]);
          const got = await g.read(id);
          assert.equal(got.text, row.expect.text);
          assert.deepEqual(got.metadata, row.expect.metadata);
        });
      });
    }

    for (const row of strikeFx.withdraw) {
      test(`withdraw ${row.id}`, async () => {
        const three = base(row.base);
        await rig(three.errata, async (g, conn, stub) => {
          const id = await g.seed(three.expect.text, three.expect.metadata);
          const active = new Set<string>(three.errata.map((e: Wire) => e.erratum_id));
          for (const step of row.steps) {
            active.delete(step.withdraw);
            stub.script.errata = three.errata.filter((e: Wire) => active.has(e.erratum_id));
            const report = await conn.undo(step.withdraw);
            assert.deepEqual(report.changes.map((c) => c.applied), [true], step.withdraw);
            const got = await g.read(id);
            assert.equal(got.text, step.expect.text, step.withdraw);
            assert.deepEqual(got.metadata, step.expect.metadata, step.withdraw);
          }
        });
      });
    }

    test('undo takes back one of two corrections and nothing else', async () => {
      const three = base('three');
      await rig(three.errata, async (g, conn, stub) => {
        const id = await g.seed(three.expect.text, three.expect.metadata);
        stub.script.errata = three.errata.filter((e: Wire) => e.erratum_id !== 'E-0002');
        assert.deepEqual((await conn.undo('E-0002')).changes.map((c) => c.applied), [true]);
        const got = await g.read(id);
        assert.ok(got.text.split('\n')[0]!.startsWith('STRUCK E-0001: '));
        assert.ok(!got.text.includes('E-0002'));
        assert.deepEqual(got.metadata.withsay_corrections.map((c: Wire) => c.erratum_id), ['E-0001', 'E-0003']);
      });
    });

    for (const row of load('restore.json')) {
      test(`restore: ${row.id}`, async () => {
        await rig([], async (g, conn) => {
          const id = await g.seed(row.now.text, row.now.metadata);
          const before = await g.read(id);
          const writes = g.writes();
          const out = await conn.restore({ n: 1, channel: conn.channel, locator: id, act: 'placeholder', placeholder: row.action.placeholder }, row.original);
          assert.equal(out.state, row.expect.state);
          if (row.expect.why_contains) assert.ok(out.why?.includes(row.expect.why_contains), String(out.why));
          if (!row.expect.written) {
            assert.deepEqual(await g.read(id), before);
            assert.equal(g.writes(), writes);
            return;
          }
          const got = await g.read(id);
          assert.equal(got.text, row.expect.text);
          const { withsay_withheld: trail, ...rest } = got.metadata;
          assert.deepEqual(rest, row.expect.metadata);
          if (g.dropsKeys) assert.equal(trail, undefined);
        });
      });
    }

    for (const row of load('recheck.json')) {
      test(`recheck carries the version tag: ${row.id}`, async () => {
        await rig([], async (g) => {
          const memory = { search: async () => ({ results: row.rows.map((x: Wire) => ({ id: x.id, memory: x.text, metadata: x.metadata })) }) };
          const conn = new Mem0Connector(memory, { filters: g.filters, session: null });
          if (row.expect.raises) return assert.rejects(conn.reprobe(row.queries), TypeError);
          assert.deepEqual((await conn.reprobe(row.queries)).items, row.expect.items);
        });
      });
    }
  });
}
