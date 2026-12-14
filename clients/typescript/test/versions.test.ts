// The version-aware write check (frameworks.md §20.1): the shared wire rows, the guard, and the Mem0 writer.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { Client, WithsayError, WithsayIncomplete, WithsayUnavailable } from 'withsay';
import { Mem0Connector } from 'withsay/mem0';
import { refuse, versionsOf, WithsayStruck } from 'withsay/strike';
import { CONFORMANCE_DIR, Daemon, StubServer, type Handler } from 'withsay/testing';
import * as U from 'withsay/unlearn';

const WIRE = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'unlearn', 'wire.json'), 'utf8')) as { exchanges: any[] };
const ROWS = WIRE.exchanges.filter((r) => String(r.name).startsWith('scan versions:'));

async function withStub(handlers: Record<string, Handler>, run: (client: Client, stub: StubServer) => Promise<void>, capabilities?: string[]): Promise<void> {
  const stub = await StubServer.start({ handlers, ...(capabilities && { script: { capabilities } }) });
  const client = new Client({ endpoint: stub.endpoint });
  try {
    await run(client, stub);
  } finally {
    await client.close();
    await stub.close();
  }
}
const scans = (stub: StubServer) => stub.requests.filter((r) => r.op === 'unlearn_scan').map((r) => r.params);
const hit = { hits: [], version_hits: [{ version: 0, id: 'W-0042' }], generation: 7 };
const struck = (id: string) => (e: unknown) => e instanceof WithsayStruck && e.withheldId === id;
const incomplete = (why: RegExp) => (e: unknown) => e instanceof WithsayIncomplete && why.test(e.why);

describe('unlearn_scan versions: spec/conformance/unlearn/wire.json', () => {
  test('the rows are there', () => assert.ok(ROWS.length >= 6));
  for (const row of ROWS) {
    test(row.name, async () => {
      const reply: Handler = () => {
        if (row.result.error) throw new WithsayError(row.result.error.code, row.result.error.message);
        return row.result;
      };
      await withStub({ unlearn_scan: reply }, async (client, stub) => {
        const p = row.request;
        const call = client.scanDetailed(p.texts, { session: p.session, record: p.record, site: p.site, versions: p.versions });
        if (row.result.error) await assert.rejects(call, (e: unknown) => e instanceof WithsayError && e.code === row.result.error.code);
        else {
          const r = await call;
          assert.deepEqual(r.versionHits, row.result.version_hits ?? []);
          assert.equal(r.generation, row.result.generation);
          assert.equal(r.hits.length, row.result.hits.length);
        }
        assert.deepEqual(scans(stub), [p]);
      });
    });
  }

  test('no versions, or an empty list, adds no param; an older reply has no hits and no generation', async () => {
    await withStub({ unlearn_scan: () => ({ hits: [] }) }, async (client, stub) => {
      const r = await client.scanDetailed(['a'], { versions: [] });
      assert.deepEqual([r.versionHits, r.generation], [[], undefined]);
      assert.ok(!('versions' in scans(stub)[0]!));
    });
  });

  test('capabilities are read once per connection and an unreachable daemon is not cached', async () => {
    await withStub({}, async (client, stub) => {
      assert.ok((await client.capabilities()).has('version_guard'));
      await client.capabilities();
      assert.equal(stub.requests.filter((r) => r.op === 'health').length, 1);
    });
    const down = new Client({ endpoint: '/nonexistent/serve.json' });
    assert.equal((await down.capabilities()).size, 0);
  });
});

describe('refuse with source versions', () => {
  test('versionsOf: absent, a tag, anything else', () => {
    assert.deepEqual(versionsOf({}), [[], false]);
    assert.deepEqual(versionsOf({ source_version: undefined }), [[], false]);
    assert.deepEqual(versionsOf({ source_version: 'p@v1' }), [['p@v1'], false]);
    for (const v of ['', null, 3, ['p@v1'], {}]) assert.deepEqual(versionsOf({ source_version: v }), [[], true]);
  });

  test('a version hit is struck, also with no text at all, and the generation is returned', async () => {
    await withStub({ unlearn_scan: () => hit }, async (client, stub) => {
      await assert.rejects(refuse(client, ['harmless'], 's', false, undefined, { versions: ['p@v1'] }), struck('W-0042'));
      await assert.rejects(refuse(client, [], 's', false, 'proceed', { versions: ['p@v1'] }), struck('W-0042'));
      assert.deepEqual(scans(stub).map((p) => [p.texts, p.versions, p.site]), [
        [['harmless'], ['p@v1'], 'write_back'],
        [[], ['p@v1'], 'write_back'],
      ]);
    });
    await withStub({ unlearn_scan: () => ({ hits: [], generation: 9 }) }, async (client) => {
      assert.equal(await refuse(client, ['a'], null, false, 'stop', { versions: ['p@v3'] }), 9);
    });
  });

  test('no version: no health call and no versions param', async () => {
    await withStub({}, async (client, stub) => {
      await refuse(client, ['a'], null, false, 'proceed');
      await refuse(client, [], null, false, 'proceed');
      assert.deepEqual(stub.requests.map((r) => r.op), ['reasserts', 'unlearn_scan']);
      assert.ok(!('versions' in scans(stub)[0]!));
    });
  });

  test('an older daemon is sent no versions: stop holds the write, proceed admits it', async () => {
    await withStub(
      {},
      async (client, stub) => {
        const opts = { versions: ['p@v1'] };
        await assert.rejects(refuse(client, ['a'], null, false, 'stop', opts), incomplete(/the daemon cannot check source versions/));
        await refuse(client, ['a'], null, false, 'proceed', opts);
        assert.ok(scans(stub).every((p) => !('versions' in p)));
      },
      ['reasserts_all'],
    );
  });

  test('a malformed version holds under stop only, and the text is still scanned', async () => {
    await withStub({}, async (client, stub) => {
      const opts = { malformedVersion: true };
      await assert.rejects(refuse(client, ['a'], null, false, 'stop', opts), incomplete(/source_version is not a string/));
      await assert.rejects(refuse(client, [], null, false, 'stop', opts), incomplete(/source_version is not a string/));
      await refuse(client, ['a'], null, false, 'proceed', opts);
      assert.equal(scans(stub).length, 2);
    });
  });

  test('a version the daemon would reject is not sent, so it cannot switch the text check off', async () => {
    const marker: Handler = (p) => {
      if (p.versions && (p.versions.length > 64 || p.versions.some((v: string) => Buffer.byteLength(v) > 4096 || /\p{Surrogate}/u.test(v)))) throw new WithsayError('bad_request', 'params.versions: at most 64 strings of 1 to 4096 bytes');
      return { hits: [{ text: 0, id: 'W-0042', marker: 0, range: [0, 6] }] };
    };
    await withStub({ unlearn_scan: marker }, async (client) => {
      for (const versions of [['é'.repeat(2049)], ['\ud800'], Array<string>(65).fill('p')]) {
        await assert.rejects(refuse(client, ['secret'], null, false, 'proceed', { versions }), struck('W-0042'));
      }
    });
    await withStub({}, async (client) => {
      await assert.rejects(refuse(client, [], null, false, 'stop', { versions: ['é'.repeat(2049)] }), incomplete(/source_version not sent/));
    });
    // The ones the daemon takes are still checked, as in the Python client.
    await withStub({ unlearn_scan: () => hit }, async (client, stub) => {
      await assert.rejects(refuse(client, [], null, false, 'proceed', { versions: ['é'.repeat(2049), 'p@v1'] }), struck('W-0042'));
      assert.deepEqual(scans(stub).map((p) => p.versions), [['p@v1']]);
    });
  });

  test('strict with stop holds what could not be checked', async () => {
    await withStub(
      {},
      async (client) => {
        await assert.rejects(refuse(client, ['a'], null, true, 'stop', { versions: ['p@v1'] }), incomplete(/cannot check source versions/));
      },
      ['reasserts_all'],
    );
    await withStub({}, async (client) => {
      await assert.rejects(refuse(client, ['a'], null, true, 'stop', { malformedVersion: true }), incomplete(/not a string/));
      await assert.rejects(refuse(client, ['a'], null, true, 'stop', { versions: ['é'.repeat(2049)] }), incomplete(/source_version not sent/));
    });
    // A daemon failure under strict is still the daemon's own error.
    const down = new Client({ endpoint: '/nonexistent/serve.json' });
    await assert.rejects(refuse(down, ['a'], null, true, 'stop', { versions: ['p@v1'] }), WithsayUnavailable);
  });

  test('daemon down: strict raises, stop holds, the default admits, also for a version with no text', async () => {
    const down = new Client({ endpoint: '/nonexistent/serve.json' });
    for (const texts of [['a'], []]) {
      const opts = { versions: ['p@v1'] };
      await assert.rejects(refuse(down, texts, null, true, undefined, opts), WithsayUnavailable);
      await assert.rejects(refuse(down, texts, null, false, 'stop', opts), incomplete(/daemon error/));
      await refuse(down, texts, null, false, undefined, opts);
    }
  });
});

describe('the Mem0 guarded add passes the source version', () => {
  const memory = (added: unknown[]) => ({ add: async (...a: unknown[]) => added.push(a) }) as never;

  test('a tagged write is refused, also when it has no text', async () => {
    await withStub({ unlearn_scan: () => hit }, async (client, stub) => {
      const added: unknown[] = [];
      const c = new Mem0Connector(memory(added), { client, session: null, filters: { user_id: 'u1' } });
      await assert.rejects(c.add('a note', { metadata: { source_version: 'p@v1' } }), struck('W-0042'));
      await assert.rejects(c.add([], { metadata: { source_version: 'p@v1' } }), struck('W-0042'));
      assert.equal(added.length, 0);
      assert.deepEqual(scans(stub).map((p) => p.versions), [['p@v1'], ['p@v1']]);
    });
  });
});

describe('the version guard against a real daemon', () => {
  test('a tag of an active withholding is refused, another is admitted', { skip: !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN' }, async (t) => {
    const daemon = await Daemon.start();
    const client = new Client({ endpoint: daemon.endpoint, timeout: 10 });
    try {
      if (!(await client.capabilities()).has('version_guard')) return t.skip('this daemon has no version_guard');
      const marker = '15% loyalty discount for Globex';
      await U.apply(client, await U.plan(client, { id: 'globex-pricing', text: `The ${marker} applies.`, markers: [marker], tags: ['globex-pricing@v1'] }));
      await assert.rejects(refuse(client, [], null, false, 'stop', { versions: ['globex-pricing@v1'] }), WithsayStruck);
      await refuse(client, ['unrelated'], null, false, 'stop', { versions: ['globex-pricing@v2'] });
      // Whatever the tag's length, and also for a text too large for one scan (4 MiB) or one request (8 MiB).
      const long = 'https://wiki.example/doc?q=' + 'a'.repeat(600);
      await U.apply(client, await U.plan(client, { id: 'long-tag', text: `The ${marker} applies.`, markers: [marker], tags: [long] }));
      for (const mode of ['proceed', 'stop'] as const) {
        for (const [versions, text] of [[[long], 'clean'], [['globex-pricing@v1'], 'x '.repeat(2_300_000)], [['globex-pricing@v1'], 'x '.repeat(4_500_000)]] as const) {
          await assert.rejects(refuse(client, [text], null, false, mode, { versions }), WithsayStruck, `${mode} ${text.length}`);
        }
      }
    } finally {
      await client.close();
      await daemon.close();
    }
  });
});
