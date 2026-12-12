// The client-side additions for withheld content: `Client.scan`, `WitnessResult.withheld`, `Errata.notices`.
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Client, Errata, WitnessResult } from 'withsay';
import { StubServer } from 'withsay/testing';

describe('withheld content on the wire', () => {
  test('scan sends the wire params and parses hits', async () => {
    const stub = await StubServer.start({ handlers: { unlearn_scan: () => ({ hits: [{ text: 0, id: 'W-0042', marker: 1, range: [17, 48] }] }) } });
    const client = new Client({ endpoint: stub.endpoint });
    try {
      const hits = await client.scan(['a text', 'another'], { session: 's1', record: false });
      assert.deepEqual(hits, [{ text: 0, id: 'W-0042', marker: 1, range: [17, 48] }]);
      const last = stub.requests.at(-1) as { op: string; params: unknown };
      assert.equal(last.op, 'unlearn_scan');
      assert.deepEqual(last.params, { texts: ['a text', 'another'], session: 's1', record: false });
    } finally {
      await client.close();
      await stub.close();
    }
  });

  test('scan sends a site only when given', async () => {
    const stub = await StubServer.start();
    const client = new Client({ endpoint: stub.endpoint });
    try {
      await client.scan(['a'], { site: 'write_back' });
      assert.deepEqual((stub.requests.at(-1) as { params: unknown }).params, { texts: ['a'], session: null, record: true, site: 'write_back' });
      await client.scan(['a']);
      assert.ok(!('site' in ((stub.requests.at(-1) as { params: object }).params)), 'the daemon default stands');
    } finally {
      await client.close();
      await stub.close();
    }
  });

  test('the stub finds nothing by default and scan defaults to record', async () => {
    const stub = await StubServer.start();
    const client = new Client({ endpoint: stub.endpoint });
    try {
      assert.deepEqual(await client.scan(['text']), []);
      assert.deepEqual((stub.requests.at(-1) as { params: unknown }).params, { texts: ['text'], session: null, record: true });
    } finally {
      await client.close();
      await stub.close();
    }
  });

  test('a witness result carries withheld hits without ranges; an older daemon gives none', () => {
    const wire = { verdicts: [], contradicted: false, instruction: null, recorded: true, claims_source: 'none', trace_sha256: null };
    const r = new WitnessResult({ ...wire, withheld: [{ text: 0, id: 'W-0042', marker: 0 }] });
    assert.deepEqual(r.withheld, [{ text: 0, id: 'W-0042', marker: 0, range: null }]);
    assert.deepEqual(new WitnessResult(wire).withheld, []);
  });

  test('errata carry notices and stay empty without errata', () => {
    const e = new Errata({ errata: [], text: '', notices: [{ id: 'W-0042', text: 'a fixed notice' }] });
    assert.deepEqual(e.notices, [{ id: 'W-0042', text: 'a fixed notice' }]);
    assert.equal(e.items.length, 0);
    assert.deepEqual(new Errata({ errata: [], text: '' }).notices, []);
  });
});
