// Test 27 (frameworks.md §11.1): framing, reconnect, every error code, WithsayUnavailable, schema copy, import graph.
import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { Client, discover, failOpen, REPORT_COMPLETION_ACK, REPORT_COMPLETION_SCHEMA, reportCompletionAck, WithsayError, WithsayIncomplete, WithsayUnavailable } from 'withsay';
import { CONFORMANCE_DIR, StubServer } from 'withsay/testing';
import { CONTRADICTED, ERRATUM, raw, server, STUB_ONLY, type Server } from './fixtures.js';

const code = (c: string) => (e: unknown) => e instanceof WithsayError && e.code === c;

describe('protocol (stub, or the real daemon with WITHSAY_BIN)', () => {
  let srv: Server;
  let client: Client;
  before(async () => {
    srv = await server();
    client = new Client({ endpoint: srv.endpoint });
  });
  after(async () => {
    await client.close();
    await srv.close();
  });

  test('health', async () => {
    const h = await client.health();
    assert.equal(h.protocol, 1);
  });
  test('errata on a fresh root is empty', async () => {
    const e = await client.errata(null);
    assert.deepEqual([e.items.length, e.text, e.render()], [0, '', '']);
  });
  test('reasserts with no errata is null', async () => {
    assert.equal(await client.reasserts('I refunded order A-17.'), null);
  });
  test('not_found for an unknown claim', async () => {
    await assert.rejects(client.strike('01UNKNOWNCLAIM'), code('not_found'));
    await assert.rejects(client.trace('01UNKNOWNCLAIM'), code('not_found'));
  });
  test('unknown_op keeps the connection usable', async () => {
    await assert.rejects(client.request('nope', {}), code('unknown_op'));
    assert.equal((await client.health()).protocol, 1);
  });
  test('witness needs claims, text or trace', async () => {
    await assert.rejects(client.request('witness', { context: {} }), code('bad_request'));
  });
  test('witness with an empty trace', async () => {
    const r = await client.witness({ trace: { coverage: 'full', calls: [] } });
    assert.deepEqual(r.verdicts, []);
    assert.equal(r.contradicted, false);
    assert.equal(r.instruction, null);
  });
  test('raw framing: not JSON → bad_request with id null; v≠1; missing op; connection stays open', async () => {
    const { replies, closed } = await raw(
      srv.endpoint,
      ['{not json', '{"v":2,"id":"a","op":"health","params":{}}', '{"v":1,"id":"b","params":{}}', '{"v":1,"id":"c","op":"health","params":{}}'],
      4,
    );
    assert.equal(closed, false);
    assert.deepEqual(
      replies.map((r) => [r.id, r.ok, r.error?.code]),
      [
        [null, false, 'bad_request'],
        ['a', false, 'unsupported_version'],
        ['b', false, 'bad_request'],
        ['c', true, undefined],
      ],
    );
  });
});

describe('client against the stub', STUB_ONLY, () => {
  test('witness sends the §5.4 request and parses the result', async () => {
    const stub = await StubServer.start({ handlers: { witness: () => CONTRADICTED } });
    const c = new Client({ endpoint: stub.endpoint });
    const r = await c.witness({ text: 'I refunded order A-17.', trace: { calls: [] }, session: 's', agentId: 'a' });
    const req = stub.requests.at(-1)!;
    assert.deepEqual(req.params.context, { harness: 'sdk', session: 's', agent_id: 'a', tiers: [0] });
    assert.equal(req.v, 1);
    assert.equal(r.claimsSource, 'report_completion');
    assert.equal(r.traceSha256, 'ab');
    assert.equal(r.verdicts[0]!.claimId, CONTRADICTED.verdicts[0]!.claim_id);
    assert.equal(r.verdicts[0]!.erratumId, 'E-0003');
    assert.equal(r.verdicts[0]!.rule, 'read_only');
    assert.deepEqual(r.toDict(), CONTRADICTED);
    await c.close();
    await stub.close();
  });

  test('witness passes sources through (frameworks.md §16.2)', async () => {
    const stub = await StubServer.start({ handlers: { witness: () => CONTRADICTED } });
    const c = new Client({ endpoint: stub.endpoint });
    const sources = [{ name: 'q3.txt', text: 'Revenue grew 8%.' }];
    await c.witness({ text: 'Revenue grew 12%.', sources });
    await c.witness({ text: 'x' });
    assert.deepEqual(stub.requests.at(-2)!.params.sources, sources);
    assert.equal('sources' in stub.requests.at(-1)!.params, false);
    await c.close();
    await stub.close();
  });

  test('witness sends trace_sources only when true (frameworks.md §17.2)', async () => {
    const stub = await StubServer.start({ handlers: { witness: () => CONTRADICTED } });
    const c = new Client({ endpoint: stub.endpoint });
    await c.witness({ text: 'Revenue grew 8%.', trace: { calls: [] }, traceSources: true });
    await c.witness({ text: 'Revenue grew 8%.', trace: { calls: [] }, traceSources: false });
    assert.equal(stub.requests.at(-2)!.params.trace_sources, true);
    assert.equal('trace_sources' in stub.requests.at(-1)!.params, false);
    await c.close();
    await stub.close();
  });

  test('errata, reasserts, strike, unstrike, trace parse their results', async () => {
    const stub = await StubServer.start({
      handlers: {
        errata: () => ({ errata: [ERRATUM], text: 'WITHSAY ERRATA (1 active)' }),
        reasserts: () => ({ erratum: ERRATUM }),
        strike: (p) => ({ erratum_id: 'E-0003', applied: p.apply, plans: [], locations: [], receipt: null }),
        unstrike: () => ({ erratum_id: 'E-0003', restored: [], not_restored: [], receipt: 'sha256:cd' }),
        trace: () => ({ occurrences: [{ path: 'MEMORY.md' }], editable: 1 }),
      },
    });
    const c = new Client({ endpoint: stub.endpoint });
    const e = await c.errata('s1', { snapshot: true });
    assert.deepEqual(stub.requests.at(-1)!.params, { session: 's1', snapshot: true });
    assert.equal(e.items[0]!.erratumId, 'E-0003');
    assert.equal(e.items[0]!.claimId, ERRATUM.claim_id);
    assert.equal(e.render(), 'WITHSAY ERRATA (1 active)');
    assert.equal((await c.reasserts('x', 's1'))!.text, ERRATUM.text);
    assert.equal((await c.strike('01JF3M8Q', { apply: true })).applied, true);
    assert.deepEqual(stub.requests.at(-1)!.params, { claim_id: '01JF3M8Q', receipt: null, apply: true });
    assert.equal((await c.unstrike('01JF3M8Q', 'fixed')).receipt, 'sha256:cd');
    assert.deepEqual(await c.trace('01JF3M8Q'), [{ path: 'MEMORY.md' }]);
    await c.close();
    await stub.close();
  });

  test('invalid_state, and unauthorized through the client (wrong token)', async () => {
    const stub = await StubServer.start({
      transport: 'tcp',
      handlers: { strike: () => { throw new WithsayError('invalid_state', 'claim is UNVERIFIABLE'); } },
    });
    const c = new Client({ endpoint: stub.endpoint });
    await assert.rejects(c.strike('01JF3M8Q'), code('invalid_state'));
    writeFileSync(stub.endpoint, JSON.stringify({ ...stub.info, token: '0'.repeat(64) }));
    const wrong = new Client({ endpoint: stub.endpoint });
    await assert.rejects(wrong.health(), code('unauthorized'));
    await c.close();
    await wrong.close();
    await stub.close();
  });

  test('internal: a handler crash is an error reply, the connection survives', async () => {
    const stub = await StubServer.start({ handlers: { health: () => { throw new Error('boom'); } } });
    const c = new Client({ endpoint: stub.endpoint });
    await assert.rejects(c.health(), code('internal'));
    assert.deepEqual((await c.errata()).items, []);
    await c.close();
    await stub.close();
  });

  test('too_large closes the connection; the next request reconnects', async () => {
    const stub = await StubServer.start({ maxLine: 256 });
    const c = new Client({ endpoint: stub.endpoint });
    await assert.rejects(c.reasserts('x'.repeat(1000)), code('too_large'));
    assert.equal((await c.health()).protocol, 1);
    await c.close();
    await stub.close();
  });

  test('busy: the 65th connection is refused', async () => {
    const stub = await StubServer.start({ maxConnections: 0 });
    const c = new Client({ endpoint: stub.endpoint });
    await assert.rejects(c.health(), code('busy'));
    await c.close();
    await stub.close();
  });

  test('tcp: token sent; a missing token is unauthorized and closes', async () => {
    const stub = await StubServer.start({ transport: 'tcp' });
    const c = new Client({ endpoint: stub.endpoint });
    assert.equal((await c.health()).protocol, 1);
    assert.equal(stub.requests.at(-1)!.token, stub.info.token);
    const { replies, closed } = await raw(stub.endpoint, ['{"v":1,"id":"x","op":"health","params":{}}'], 1);
    assert.equal(replies[0].error.code, 'unauthorized');
    assert.equal(replies[0].id, 'x');
    assert.ok(closed || replies.length === 1);
    await c.close();
    await stub.close();
  });

  test('one connection is reused for sequential and concurrent requests', async () => {
    const stub = await StubServer.start();
    const c = new Client({ endpoint: stub.endpoint });
    await c.health();
    await Promise.all([c.health(), c.errata(), c.reasserts('a'), c.health()]);
    assert.equal(stub.sockets.size, 1);
    assert.deepEqual(new Set(stub.requests.map((r) => r.id)).size, 5);
    await c.close();
    await stub.close();
  });

  test('idle close by the daemon: the next request reconnects', async () => {
    const stub = await StubServer.start({ idleMs: 30 });
    const c = new Client({ endpoint: stub.endpoint });
    await c.health();
    await new Promise((ok) => setTimeout(ok, 100));
    assert.equal((await c.health()).protocol, 1);
    await c.close();
    await stub.close();
  });

  test('broken pipe on a reused connection: resent once on a new connection', async () => {
    let drops = 1;
    const stub = await StubServer.start({
      handlers: { errata: (_p, { socket }) => (drops-- > 0 ? (socket.destroy(), new Promise(() => {})) : { errata: [], text: '' }) },
    });
    const c = new Client({ endpoint: stub.endpoint });
    await c.health();
    assert.equal((await c.errata()).text, '');
    assert.equal(stub.requests.filter((r) => r.op === 'errata').length, 2);
    await c.close();
    await stub.close();
  });

  test('a fresh connection dropped without a reply is not resent', async () => {
    const stub = await StubServer.start({ handlers: { health: (_p, { socket }) => (socket.destroy(), new Promise(() => {})) } });
    const c = new Client({ endpoint: stub.endpoint });
    await assert.rejects(c.health(), (e) => e instanceof WithsayUnavailable);
    assert.equal(stub.requests.length, 1);
    await c.close();
    await stub.close();
  });

  test('read timeout → unavailable, never resent', async () => {
    const stub = await StubServer.start({ handlers: { witness: () => new Promise(() => {}) } });
    const c = new Client({ endpoint: stub.endpoint, timeout: 0.1 });
    await assert.rejects(c.witness({ text: 'x' }), (e) => e instanceof WithsayUnavailable && e.code === 'unavailable');
    assert.equal(stub.requests.length, 1);
    assert.equal((await c.health()).protocol, 1);
    await c.close();
    await stub.close();
  });

  test('the token and socket are re-read from serve.json on reconnect', async () => {
    const a = await StubServer.start({ transport: 'tcp' });
    const b = await StubServer.start({ transport: 'tcp' });
    const c = new Client({ endpoint: a.endpoint });
    await c.health();
    writeFileSync(a.endpoint, JSON.stringify(b.info));
    for (const s of a.sockets) s.destroy();
    await new Promise((ok) => setTimeout(ok, 20));
    assert.equal((await c.health()).protocol, 1);
    assert.equal(b.requests.length, 1);
    await c.close();
    await a.close();
    await b.close();
  });
});

describe('unavailable and discovery', () => {
  const dir = mkdtempSync(join(tmpdir(), 'ws-disc-'));
  after(() => rmSync(dir, { recursive: true, force: true }));

  test('missing serve.json → WithsayUnavailable', async () => {
    const c = new Client({ endpoint: join(dir, 'none.json') });
    await assert.rejects(c.health(), (e) => e instanceof WithsayUnavailable && e.code === 'unavailable');
  });
  test('dead socket → WithsayUnavailable', async () => {
    const f = join(dir, 'dead.json');
    writeFileSync(f, JSON.stringify({ v: 1, transport: 'unix', path: join(dir, 'nothing.sock') }));
    await assert.rejects(new Client({ endpoint: f }).health(), (e) => e instanceof WithsayUnavailable);
  });
  test('explicit → $WITHSAY_SERVE → walk up from cwd', () => {
    const run = join(dir, 'proj', '.withsay', 'run');
    mkdirSync(run, { recursive: true });
    writeFileSync(join(run, 'serve.json'), JSON.stringify({ v: 1, transport: 'unix', path: join(run, 'serve.sock') }));
    const nested = join(dir, 'proj', 'a', 'b');
    mkdirSync(nested, { recursive: true });
    const other = join(dir, 'other.json');
    writeFileSync(other, '{}');
    assert.equal(discover(other, { WITHSAY_SERVE: join(run, 'serve.json') }, nested), other);
    assert.equal(discover(undefined, { WITHSAY_SERVE: other }, nested), other);
    assert.equal(discover(undefined, {}, nested), join(run, 'serve.json'));
    assert.throws(() => discover(undefined, {}, dir), WithsayUnavailable);
  });
  test('a discovered serve.json is trusted only for a local endpoint in a file only this user can write (review finding 9)', () => {
    const proj = join(dir, 'untrusted');
    const run = join(proj, '.withsay', 'run');
    mkdirSync(run, { recursive: true });
    const f = join(run, 'serve.json');
    const write = (info: object, mode = 0o600) => (writeFileSync(f, JSON.stringify(info)), chmodSync(f, mode));
    const tcp = (addr: string) => ({ v: 1, transport: 'tcp', addr, token: 't' });
    for (const addr of ['127.0.0.1:7000', '[::1]:7000']) {
      write(tcp(addr));
      assert.equal(discover(undefined, {}, proj), f, addr);
    }
    for (const addr of ['10.0.0.5:7000', 'evil.example:7000', '0.0.0.0:7000', 'localhost.evil.example:7000']) {
      write(tcp(addr));
      assert.throws(() => discover(undefined, {}, proj), WithsayUnavailable, addr);
    }
    for (const junk of ['null', '{', '[]']) {
      writeFileSync(f, junk);
      assert.throws(() => discover(undefined, {}, proj), WithsayUnavailable, junk);
    }
    write({ v: 1, transport: 'unix', path: join(run, 's.sock') }, 0o666);
    if (process.platform !== 'win32') assert.throws(() => discover(undefined, {}, proj), WithsayUnavailable, 'world-writable');
    write(tcp('10.0.0.5:7000'));
    assert.equal(discover(f, {}, proj), f, 'an explicit endpoint is the caller\'s choice');
    assert.equal(discover(undefined, { WITHSAY_SERVE: f }, proj), f);
  });
  test('an unencodable request is a WithsayError, not a thrown TypeError (review finding 11)', async () => {
    const srv = await StubServer.start();
    const c = new Client({ endpoint: srv.endpoint });
    try {
      await assert.rejects(c.witness({ claims: [{ verb: 'read', object: 'rows', count: 1n as unknown as number }] }), code('bad_request'));
      assert.equal((await c.health()).protocol, 1, 'the connection survives');
    } finally {
      await c.close();
      await srv.close();
    }
  });
});

describe('failOpen', () => {
  test('warns once per process, strict rethrows, non-withsay errors rethrow', async () => {
    const warnings: string[] = [];
    const on = (w: Error) => warnings.push(w.message);
    process.on('warning', on);
    failOpen(new WithsayUnavailable('down'));
    failOpen(new WithsayError('internal', 'x'));
    await new Promise((ok) => setImmediate(ok));
    process.off('warning', on);
    assert.equal(warnings.length, 1);
    assert.throws(() => failOpen(new WithsayUnavailable('down'), true), WithsayUnavailable);
    assert.throws(() => failOpen(new TypeError('bug')), TypeError);
  });
});

describe('report_completion', () => {
  const canonical = join(CONFORMANCE_DIR, 'report_completion.schema.json');
  test('schema equals spec/conformance/report_completion.schema.json', { skip: existsSync(canonical) ? false : 'spec fixture not written yet' }, () => {
    assert.deepEqual(REPORT_COMPLETION_SCHEMA, JSON.parse(readFileSync(canonical, 'utf8')));
  });
  test('ack', () => {
    assert.equal(reportCompletionAck(3), 'recorded 3 claims; they are checked against the tool trace when you finish.');
    assert.ok(REPORT_COMPLETION_ACK.includes('<n>'));
    assert.ok(Object.isFrozen(REPORT_COMPLETION_SCHEMA.properties.claims.items.properties.verb));
  });
});

test('importing withsay and withsay/testing loads no framework module', () => {
  const dist = join(dirname(fileURLToPath(import.meta.url)), '..', 'dist');
  const seen = new Set<string>();
  const walk = (file: string) => {
    if (seen.has(file)) return;
    seen.add(file);
    for (const [, spec] of readFileSync(file, 'utf8').matchAll(/(?:from|import)\s*\(?\s*'([^']+)'/g)) {
      if (spec!.startsWith('.')) walk(join(dirname(file), spec!));
      else assert.ok(spec!.startsWith('node:'), `${file} imports ${spec}`);
    }
  };
  walk(join(dist, 'index.js'));
  walk(join(dist, 'testing.js'));
  assert.ok(seen.size >= 5);
});

describe('wave-1 client API (stub only: it scripts the new members)', () => {
  const withStub = async (opts: Parameters<typeof StubServer.start>[0] = {}) => {
    const stub = await StubServer.start(opts);
    return {
      stub,
      client: new Client({ endpoint: stub.endpoint }),
      async done() {
        await this.client.close();
        await this.stub.close();
      },
    };
  };
  const E1 = { ...ERRATUM, erratum_id: 'E-0001' };
  const E2 = { ...ERRATUM, erratum_id: 'E-0002' };
  type Wire = Record<string, any>;

  test('RouteControls: truncated and complete scans decode differently; scan returns hits only', async () => {
    const t = await withStub({ script: { scan: { truncated: true } } });
    try {
      assert.equal((await t.client.scanDetailed(['a'])).complete, false);
      assert.deepEqual(await t.client.scan(['a']), []);
      t.stub.script.scan = {};
      assert.equal((await t.client.scanDetailed(['a'])).complete, true);
    } finally {
      await t.done();
    }
  });

  test('reassertsAll returns every erratum in order, falls back to the single erratum, and is empty without one', async () => {
    const t = await withStub({ script: { errata: [E1, E2] } });
    try {
      assert.deepEqual((await t.client.reassertsAll('x')).map((e) => e.erratumId), ['E-0001', 'E-0002']);
      assert.equal((await t.client.reasserts('x'))?.erratumId, 'E-0001');
      t.stub.handlers.reasserts = () => ({ erratum: E2 });
      assert.deepEqual((await t.client.reassertsAll('x')).map((e) => e.erratumId), ['E-0002']);
      t.stub.handlers.reasserts = () => ({ erratum: null });
      assert.deepEqual(await t.client.reassertsAll('x'), []);
    } finally {
      await t.done();
    }
  });

  test('errataNamed sends ids, finds a withdrawn erratum, and is empty when the daemon sends no named', async () => {
    const t = await withStub({ script: { errata: [E1], withdrawn: [E2] } });
    try {
      assert.deepEqual((await t.client.errataNamed(['E-0002', 'E-0001'])).map((e) => e.erratumId), ['E-0001', 'E-0002']);
      assert.deepEqual((t.stub.requests.at(-1) as Wire).params.ids, ['E-0002', 'E-0001']);
      t.stub.handlers.errata = () => ({ errata: [], text: '' });
      assert.deepEqual(await t.client.errataNamed(['E-0001']), []);
    } finally {
      await t.done();
    }
  });

  test('witness sends min_evidence and tool contracts; an old reply has no new members', async () => {
    const t = await withStub();
    try {
      const contract = { effect: 'write', operations: ['refund'], id_arg: 'order_id', done: { path: 'status', equals: ['succeeded'] } } as const;
      const r = await t.client.witness({ text: 'x', tools: { refund_order: contract, read_order: 'read' }, minEvidence: 'E3' });
      const params = (t.stub.requests.at(-1) as Wire).params;
      assert.deepEqual([params.tools, params.context.min_evidence], [{ refund_order: contract, read_order: 'read' }, 'E3']);
      assert.deepEqual([r.unresolved, r.guardError, r.uncoveredText], [[], undefined, []]);
      await t.client.witness({ text: 'x' });
      assert.ok(!('min_evidence' in (t.stub.requests.at(-1) as Wire).params.context));
    } finally {
      await t.done();
    }
  });

  test('the stub answers capabilities, scripts guard fields, and answers unknown_op for a named op', async () => {
    const t = await withStub({ script: { witness: { guard_error: 'no salt' } } });
    try {
      assert.ok(((await t.client.health()).capabilities as string[]).includes('errata_named'));
      assert.deepEqual((await t.client.witness({ text: 'x' })).unresolved, ['guard error: no salt']);
      t.stub.unknownOps.add('unlearn_scan');
      await assert.rejects(t.client.scanDetailed(['a']), code('unknown_op'));
    } finally {
      await t.done();
    }
  });

  test('WithsayIncomplete is a WithsayError with code incomplete_check and the reason', () => {
    const e = new WithsayIncomplete('guard scan was cut');
    assert.ok(e instanceof WithsayError);
    assert.deepEqual([e.code, e.why, e.name], ['incomplete_check', 'guard scan was cut', 'WithsayIncomplete']);
  });

  test('stub unlearn_apply binds a digest, replays an operation_id, and refuses a changed plan', async () => {
    const t = await withStub();
    try {
      const plan = (await t.client.request('unlearn_plan', { subject: 'a' })) as Wire;
      assert.equal(plan.binds_digest, true);
      const apply = (p: Wire) => t.client.request('unlearn_apply', { draft: plan.draft, ...p }) as Promise<Wire>;
      const first = await apply({ expected_plan_sha256: plan.plan_sha256, operation_id: 'op-1' });
      assert.deepEqual([first.mode, first.replayed, first.plan_sha256], ['bound', false, plan.plan_sha256]);
      assert.equal((await apply({ expected_plan_sha256: plan.plan_sha256, operation_id: 'op-1' })).replayed, true);
      await assert.rejects(apply({ expected_plan_sha256: 'f'.repeat(64) }), code('invalid_state'));
      const other = (await t.client.request('unlearn_plan', { subject: 'b' })) as Wire;
      await assert.rejects(t.client.request('unlearn_apply', { draft: other.draft, expected_plan_sha256: other.plan_sha256, operation_id: 'op-1' }), code('invalid_state'));
      assert.equal((await apply({})).mode, 'local');
      t.stub.script.requirePlanDigest = true;
      await assert.rejects(apply({}), code('invalid_state'));
    } finally {
      await t.done();
    }
  });
});
