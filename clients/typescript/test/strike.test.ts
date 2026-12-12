// Test 42 (frameworks.md §15.8): the shared strike core, against spec/conformance/strike/marker.json and a real daemon.
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { Client, WithsayUnavailable, type Erratum } from 'withsay';
import { digestOf, intact, META, refuse, restoredMeta, struckMeta, struckText, WithsayStruck } from 'withsay/strike';
import { CONFORMANCE_DIR, Daemon } from 'withsay/testing';

interface Case {
  name: string;
  text: string;
  erratum: Record<string, string>;
  struck: string;
}
const CASES: Case[] = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'strike', 'marker.json'), 'utf8'));
const SESSION = 'conformance';

const toErratum = (w: Record<string, string>): Erratum => ({
  erratumId: w.erratum_id!,
  claimId: w.claim_id!,
  excerpt: w.excerpt!,
  reason: w.reason!,
  date: w.date!,
  receipt: w.receipt!,
  display: w.display!,
  text: w.text!,
});

describe('marker conformance', () => {
  for (const c of CASES) test(c.name, () => assert.equal(struckText(c.text, toErratum(c.erratum)), c.struck));
});

describe('shared core against a real daemon', () => {
  let daemon: Daemon;
  let client: Client;
  let erratum: Erratum;
  before(async () => {
    assert.ok(process.env.WITHSAY_BIN, 'WITHSAY_BIN must point at a built withsay binary (test 42)');
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint });
    const scenario = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'scenarios', '19-writeback-refused.json'), 'utf8'));
    for (const req of scenario.setup) await client.request(req.op, req.params);
    const items = (await client.errata(SESSION)).items;
    assert.equal(items.length, 1);
    erratum = items[0]!;
  });
  after(async () => {
    await client.close();
    await daemon.close();
  });

  test('a struck text no longer reasserts', async () => {
    assert.notEqual(await client.reasserts(erratum.excerpt, SESSION), null);
    for (const text of [erratum.excerpt, `Note.\n${erratum.excerpt}\r\nEnd.`, `${erratum.excerpt}\u2028done`]) {
      assert.equal(await client.reasserts(struckText(text, erratum), SESSION), null);
    }
  });

  test('intact, struckMeta, restoredMeta', () => {
    const original = 'I refunded order A-17.';
    const text = struckText(original, erratum);
    const meta = struckMeta({ source: 'chat', [META.struck]: false }, original, erratum);
    assert.deepEqual(meta, {
      source: 'chat',
      [META.struck]: true,
      [META.erratum]: erratum.erratumId,
      [META.receipt]: erratum.receipt,
      [META.original]: original,
      [META.digest]: digestOf(text),
      [META.corrections]: [{ erratum_id: erratum.erratumId, receipt: erratum.receipt }],
    });
    assert.ok(intact(text, meta));
    assert.ok(!intact(`edited since. ${text}`, meta));
    assert.ok(!intact(`${text}\nUSER ADDED: phone 555`, meta));
    assert.ok(!intact(text.replace('A-17', 'A-18'), meta));
    assert.ok(!intact(text, { ...meta, [META.struck]: 'true' }));
    assert.ok(!intact(text, { ...meta, [META.erratum]: ['not', 'a', 'str'] }));
    // an item written before `withsay_digest`: the marker lines and an erratum line
    const { [META.digest]: _d, [META.corrections]: _c, ...old } = meta;
    assert.ok(intact(text, old));
    assert.ok(!intact(`edited since. ${text}`, old));
    assert.ok(!intact(text, { ...old, [META.erratum]: '01OTHER' }));
    assert.ok(!intact(`${text}\nUSER ADDED: phone 555`, old));
    assert.ok(!intact(`${text}\nI refunded order A-17.`, old));
    assert.ok(!intact(text.replace('A-17', 'A-18'), old));
    assert.ok(!intact(text, { ...old, [META.original]: 'Something else.' }));
    const multi = 'a\r\nb\u2028c';
    assert.ok(intact(struckText(multi, erratum), struckMeta({}, multi, erratum)));
    const restored = restoredMeta(meta);
    assert.deepEqual(restored, { ...meta, [META.struck]: false, [META.original]: '' });
    assert.ok(!intact(text, restored));
  });

  test('refuse rejects a re-assertion, passes the rest, fails open once, rethrows under strict', async () => {
    await assert.rejects(refuse(client, ['unrelated', `Done: ${erratum.excerpt}`], SESSION, false), (e: unknown) => {
      assert.ok(e instanceof WithsayStruck);
      assert.deepEqual([e.code, e.message, e.erratum], ['struck', erratum.text, erratum]);
      return true;
    });
    await refuse(client, ['unrelated', struckText(erratum.excerpt, erratum)], SESSION, false);
    await refuse(client, [erratum.excerpt], 'another-session', false);

    const dir = mkdtempSync(join(tmpdir(), 'withsay-strike-'));
    const down = new Client({ endpoint: join(dir, 'absent', 'serve.json') });
    const warnings: string[] = [];
    const on = (w: Error) => warnings.push(w.message);
    process.on('warning', on);
    try {
      await refuse(down, ['a'], null, false);
      await refuse(down, ['b'], null, false);
      await new Promise((ok) => setImmediate(ok));
    } finally {
      process.off('warning', on);
    }
    assert.equal(warnings.length, 1);
    await assert.rejects(refuse(down, ['a'], null, true), WithsayUnavailable);
    await down.close();
    rmSync(dir, { recursive: true, force: true });
  });
});

// spec/conformance/clients/strike.json: the same text, digest and metadata as the Python client, byte for byte.
type Wire = Record<string, any>;
const FIXTURES: Wire = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', 'strike.json'), 'utf8'));
const wireErratum = (w: Wire): Erratum => ({ erratumId: w.erratum_id, claimId: w.claim_id, excerpt: w.excerpt, reason: w.reason, date: w.date, receipt: w.receipt, display: w.display, text: w.text });

describe('strike.json', () => {
  for (const row of FIXTURES.render) {
    test(`render ${row.id}`, () => {
      const errata = row.errata.map(wireErratum);
      assert.equal(struckText(row.original, errata), row.expect.text);
      assert.deepEqual(struckMeta(row.metadata, row.original, errata), row.expect.metadata);
    });
  }
  for (const row of FIXTURES.edits) {
    test(`intact after ${row.id}`, () => {
      const base = FIXTURES.render.find((r: Wire) => r.id === row.base);
      assert.equal(intact(row.text, base.expect.metadata), row.expect.intact);
    });
  }
});
