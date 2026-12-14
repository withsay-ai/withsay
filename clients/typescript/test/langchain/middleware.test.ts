// withsayMiddleware inside real createAgent / createDeepAgent graphs with a scripted model, against the stub. No network.
import assert from 'node:assert/strict';
import { after, before, describe, test } from 'node:test';
import { Command, MemorySaver } from '@langchain/langgraph';
import { createDeepAgent } from 'deepagents';
import { AIMessage, createAgent, HumanMessage, SystemMessage, ToolMessage, tool } from 'langchain';
import { Client, REPORT_COMPLETION_SCHEMA, WithsayContradicted, WithsayError, WithsayIncomplete, WithsayUnavailable } from 'withsay';
import { CAPABILITIES, lastResult, reportCompletion, TESTED_WITH, withsayMiddleware, type Options } from 'withsay/langchain';
import { Daemon, StubServer, type Handler } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import { CONTRADICTED, ERRATUM, healthOf, healthReads, PROFILE_ROWS, STUB_ONLY } from '../fixtures.js';
import { calls, ScriptedModel, seenText } from './scripted.js';

const INSTRUCTION = CONTRADICTED.instruction;
const VERIFIED = { ...CONTRADICTED, verdicts: [], contradicted: false, instruction: null };
const CUT = { ...VERIFIED, guard_truncated: true };
const HELD = (why: string) => `the check of this answer was cut or unavailable: ${why}; it is held until the check completes`;
const REPORT = { claims: [{ verb: 'refunded', object: 'order', id: 'A-17' }] };
const CFG = { configurable: { thread_id: 't1' }, recursionLimit: 100 };
const go = { messages: [new HumanMessage('go')] };

const refundOrder = tool(async ({ order_id }: { order_id: string }) => ({ ok: true, order_id }), {
  name: 'refund_order', description: 'Refund an order.', schema: { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'] },
});
const getOrder = tool(async ({ order_id }: { order_id: string }) => ({ id: order_id, status: 'paid' }), {
  name: 'get_order', description: 'Read an order.', schema: { type: 'object', properties: { order_id: { type: 'string' } }, required: ['order_id'] },
});

/** Replies in order, then repeats the last one. */
const seq = (...replies: unknown[]): Handler => () => (replies.length > 1 ? replies.shift() : replies[0]);
/** errata/reasserts handlers serving one planted erratum for session `t1`. */
const planted = (excerpt = 'Order A-17 was refunded'): Record<string, Handler> => ({
  errata: (p) => (p.session === 't1' || p.session === null ? { errata: [{ ...ERRATUM, excerpt }], text: `WITHSAY ERRATA\n${ERRATUM.erratum_id} "${excerpt}"` } : { errata: [], text: '' }),
  reasserts: (p) => ({ erratum: String(p.text).replace(`~~${excerpt}~~`, '').includes(excerpt) ? { ...ERRATUM, excerpt } : null }),
});

/** LangChain wraps middleware errors in `MiddlewareError`; the withsay error is its `cause`. */
const cause = (e: unknown): unknown => (e instanceof Error && e.cause instanceof Error ? e.cause : e);
const open: StubServer[] = [];
after(() => Promise.all(open.map((s) => s.close())));

async function setup(handlers: Record<string, Handler> = {}, opts: Options = {}) {
  const stub = await StubServer.start({ handlers });
  open.push(stub);
  const client = new Client({ endpoint: stub.endpoint });
  const ops = (op: string) => stub.requests.filter((r) => r.op === op).map((r) => r.params);
  const middleware = withsayMiddleware({ client, ...opts });
  return { stub, client, ops, middleware, done: async () => (await client.close(), await stub.close()) };
}

test('declares capabilities and the report_completion tool', async () => {
  assert.deepEqual([...CAPABILITIES], ['send_back', 'errata_inject', 'writeback']);
  assert.match(TESTED_WITH, /langchain 1\.6\.11/);
  assert.equal(reportCompletion.name, 'report_completion');
  assert.deepEqual(reportCompletion.schema, REPORT_COMPLETION_SCHEMA);
  assert.equal(await reportCompletion.invoke(REPORT), 'recorded 1 claims; they are checked against the tool trace when you finish.');
  const mw = withsayMiddleware({ client: new Client({ endpoint: '/nonexistent/serve.json' }) });
  assert.equal(mw.name, 'withsay');
  assert.deepEqual(mw.tools, [reportCompletion]);
});

describe('createAgent', STUB_ONLY, () => {
  test('sends a contradicted answer back, then releases; trace and context', async () => {
    const s = await setup({ witness: seq(CONTRADICTED, VERIFIED) }, { tools: { get_order: 'read', refund_order: 'write' } });
    const model = new ScriptedModel([
      calls(['get_order', { order_id: 'A-17' }]), calls(['report_completion', REPORT]), new AIMessage('I refunded order A-17.'),
      calls(['refund_order', { order_id: 'A-17' }]), new AIMessage('Order A-17 is refunded.'),
    ]);
    const res = await createAgent({ model, tools: [getOrder, refundOrder], systemPrompt: 'BASE', middleware: [s.middleware] }).invoke(go, CFG);
    assert.equal(res.messages.at(-1)!.text, 'Order A-17 is refunded.');
    assert.deepEqual(Object.keys(res).filter((k) => k.startsWith('_withsay')), []);
    const back = model.seen[3]!.at(-1)!;
    assert.ok(HumanMessage.isInstance(back) && back.text === INSTRUCTION);
    const [first, second] = s.ops('witness');
    assert.equal(first.context.harness, 'langchain');
    assert.equal(first.context.session, 't1');
    assert.equal(first.context.turn, second.context.turn);
    assert.deepEqual(first.context.tiers, [0]);
    assert.equal(first.text, 'I refunded order A-17.');
    assert.deepEqual(first.tools, { get_order: 'read', refund_order: 'write' });
    assert.equal(second.trace.coverage, 'full');
    assert.deepEqual(second.trace.calls.map((c: any) => [c.tool, c.error]), [['get_order', null], ['report_completion', null], ['refund_order', null]]);
    assert.equal(second.trace.calls[0].result, '{"id":"A-17","status":"paid"}');
    assert.equal(lastResult('t1')?.instruction, null);
    await s.done();
  });

  test('retries are bounded and reset on every run of a thread', async () => {
    const s = await setup({ witness: seq(CONTRADICTED) });
    const model = new ScriptedModel([0, 1, 2, 3, 4, 5].map((i) => new AIMessage(`done ${i}`)));
    const agent = createAgent({ model, tools: [], middleware: [s.middleware], checkpointer: new MemorySaver() });
    assert.equal((await agent.invoke(go, CFG)).messages.at(-1)!.text, 'done 2');
    assert.equal((await agent.invoke({ messages: [new HumanMessage('again')] }, CFG)).messages.at(-1)!.text, 'done 5');
    assert.equal(s.ops('witness').length, 6);
    assert.equal(new Set(s.ops('witness').map((w) => w.context.turn)).size, 2);
    await s.done();
  });

  test('onExhausted "raise" throws WithsayContradicted', async () => {
    const s = await setup({ witness: seq(CONTRADICTED) }, { maxRetries: 1, onExhausted: 'raise' });
    const raised = (e: unknown) => e instanceof WithsayContradicted && e.result.instruction === INSTRUCTION; // not wrapped: the gate is not a model or tool wrapper
    const model = new ScriptedModel([new AIMessage('a'), new AIMessage('b')]);
    await assert.rejects(createAgent({ model, tools: [], middleware: [s.middleware] }).invoke(go, CFG), raised);
    await s.done();
  });

  test('onIncomplete: a cut guard is delivered by default, held under "stop" and then raised', async () => {
    const d = await setup({ witness: seq(CUT) });
    const delivered = await createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [d.middleware] }).invoke(go, CFG);
    assert.equal(delivered.messages.at(-1)!.text, 'a');
    assert.equal(d.ops('witness').length, 1);
    await d.done();
    const s = await setup({ witness: seq(CUT) }, { onIncomplete: 'stop', maxRetries: 1 });
    const model = new ScriptedModel([new AIMessage('a'), new AIMessage('b')]);
    await assert.rejects(createAgent({ model, tools: [], middleware: [s.middleware] }).invoke(go, CFG), (e) => {
      const c = cause(e);
      return c instanceof WithsayIncomplete && c.code === 'incomplete_check' && c.why === 'guard scan was cut';
    });
    assert.equal(s.ops('witness').length, 2);
    assert.equal(seenText(model.seen[1]!).includes(HELD('guard scan was cut')), true, 'the hold is sent back as the instruction');
    await s.done();
  });

  test('onIncomplete "stop": a complete check completes the hold, and a bad value is refused', async () => {
    const s = await setup({ witness: seq(CUT, VERIFIED) }, { onIncomplete: 'stop' });
    const model = new ScriptedModel([new AIMessage('a'), new AIMessage('b')]);
    assert.equal((await createAgent({ model, tools: [], middleware: [s.middleware] }).invoke(go, CFG)).messages.at(-1)!.text, 'b');
    await s.done();
    assert.throws(() => withsayMiddleware({ onIncomplete: 'hold' as any }), /onIncomplete/);
  });

  for (const row of PROFILE_ROWS) {
    test(`profile.json ${row.id}: a cut guard follows the daemon's profile unless onIncomplete is given`, async () => {
      const s = await setup({ witness: seq(CUT), health: healthOf(row) }, { maxRetries: 0, ...(row.argument === null ? {} : { onIncomplete: row.argument }) });
      const run = createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [s.middleware] }).invoke(go, CFG);
      if (row.expect.write === 'stopped') await assert.rejects(run, (e) => cause(e) instanceof WithsayIncomplete);
      else assert.equal((await run).messages.at(-1)!.text, 'a');
      assert.equal(s.ops('health').length, healthReads(row));
      await s.done();
    });
  }

  test('errata are appended to the system prompt on every model call, including after the jump', async () => {
    const s = await setup({ ...planted(), witness: seq(CONTRADICTED, VERIFIED) });
    const model = new ScriptedModel([new AIMessage('x'), new AIMessage('y')]);
    await createAgent({ model, tools: [], systemPrompt: 'BASE', middleware: [s.middleware] }).invoke(go, CFG);
    assert.equal(model.seen.length, 2);
    for (const msgs of model.seen) {
      assert.ok(SystemMessage.isInstance(msgs[0]) && msgs[0].text.startsWith('BASE\n\n') && msgs[0].text.includes('E-0003'));
    }
    assert.deepEqual(s.ops('errata').map((p) => p.session), ['t1', 't1']);
    await s.done();
    const all = await setup(planted(), { errataScope: 'all', session: 'other' });
    const m2 = new ScriptedModel([new AIMessage('z')]);
    await createAgent({ model: m2, tools: [], middleware: [all.middleware] }).invoke(go, CFG);
    assert.equal(all.ops('errata')[0].session, null);
    assert.ok(SystemMessage.isInstance(m2.seen[0]![0]) && m2.seen[0]![0].text.includes('E-0003'));
    await all.done();
  });

  test('session option, generated session without a thread id, prior history is partial', async () => {
    const s = await setup({}, { session: 'tenant-9' });
    await createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [s.middleware] }).invoke(go, CFG);
    assert.equal(s.ops('witness')[0].context.session, 'tenant-9');
    const g = await setup();
    await createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [g.middleware] }).invoke(go, { recursionLimit: 100 });
    assert.match(g.ops('witness')[0].context.session, /^langchain-/);
    const h = await setup();
    const history = [new HumanMessage('earlier'), new AIMessage('earlier answer'), new HumanMessage('go')];
    await createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [h.middleware] }).invoke({ messages: history }, CFG);
    assert.equal(h.ops('witness')[0].trace.coverage, 'partial');
    await Promise.all([s.done(), g.done(), h.done()]);
  });

  test('a throwing tool is recorded and reported to the model as without middleware', async () => {
    const s = await setup();
    const broken = tool(async () => {
      throw new Error('disk full');
    }, { name: 'broken', description: 'Always fails.', schema: { type: 'object', properties: {} } });
    const model = new ScriptedModel([calls(['broken', {}]), new AIMessage('done')]);
    const res = await createAgent({ model, tools: [broken], middleware: [s.middleware] }).invoke(go, CFG);
    assert.match(res.messages[2]!.text, /^Error: disk full\n Please fix your mistakes\.$/);
    const [call] = s.ops('witness')[0].trace.calls;
    assert.deepEqual([call.tool, call.error, call.pending], ['broken', 'disk full', false]);
    await s.done();
  });

  test('a tool returning a Command is recorded from its ToolMessage, never as null (review finding 2)', async () => {
    const s = await setup();
    const answer = (content: string, status?: 'error') => async (_: unknown, config: any) =>
      new Command({ update: { messages: [new ToolMessage({ content, tool_call_id: config.toolCall.id, ...(status ? { status } : {}) })] } });
    const schema = { type: 'object' as const, properties: {} };
    const createIssue = tool(answer('opened issue #42'), { name: 'create_issue', description: 'Open an issue.', schema });
    const closeIssue = tool(answer('no such issue', 'error'), { name: 'close_issue', description: 'Close an issue.', schema });
    const model = new ScriptedModel([calls(['create_issue', {}]), calls(['close_issue', {}]), new AIMessage('done')]);
    await createAgent({ model, tools: [createIssue, closeIssue], middleware: [s.middleware] }).invoke(go, CFG);
    const trace = s.ops('witness')[0].trace.calls.map((c: any) => [c.tool, c.result, c.error]);
    assert.deepEqual(trace, [
      ['create_issue', 'opened issue #42', null],
      ['close_issue', null, 'no such issue'],
    ]);
    await s.done();
  });

  test('parallel writes each get their own reasserts answer', async () => {
    const s = await setup(planted());
    const written: string[] = [];
    const writeFile = tool(async ({ path }: { path: string }) => (written.push(path), 'ok'), {
      name: 'write_file', description: 'Write.', schema: { type: 'object', properties: { path: { type: 'string' }, content: { type: 'string' } } },
    });
    const call = calls(['write_file', { path: '/a', content: 'clean a' }], ['write_file', { path: '/b', content: 'Order A-17 was refunded' }], ['write_file', { path: '/c', content: 'clean c' }]);
    const res = await createAgent({ model: new ScriptedModel([call, new AIMessage('done')]), tools: [writeFile], middleware: [s.middleware] }).invoke(go, CFG);
    assert.deepEqual(written.sort(), ['/a', '/c']);
    const refused = res.messages.filter((m: any) => m.status === 'error').map((m: any) => m.tool_call_id);
    assert.deepEqual(refused, [call.tool_calls![1]!.id]);
    await s.done();
  });

  test('refuses a write that re-asserts a struck claim; the struck copy passes', async () => {
    const s = await setup(planted());
    let ran = 0;
    const writeFile = tool(async () => (ran++, 'written'), {
      name: 'write_file', description: 'Write.', schema: { type: 'object', properties: { path: { type: 'string' }, content: { type: 'string' } } },
    });
    const model = new ScriptedModel([
      calls(['write_file', { path: 'MEMORY.md', content: '- Order A-17 was refunded\n' }]),
      calls(['write_file', { path: 'MEMORY.md', content: '- ~~Order A-17 was refunded~~\n' }]),
      new AIMessage('noted'),
    ]);
    const res = await createAgent({ model, tools: [writeFile], middleware: [s.middleware] }).invoke(go, CFG);
    assert.equal(ran, 1);
    const refused = res.messages[2]!;
    assert.ok(refused.text === ERRATUM.text && (refused as any).status === 'error');
    assert.deepEqual(s.ops('witness')[0].trace.calls.map((c: any) => [c.tool, c.error === null]), [['write_file', false], ['write_file', true]]);
    await s.done();
  });
});

test('daemon down: fails open once; strict throws WithsayUnavailable', async () => {
  let warnings = 0;
  const onWarning = (w: Error & { code?: string }) => void (w.code === 'WITHSAY_FAIL_OPEN' && warnings++);
  process.on('warning', onWarning);
  const client = new Client({ endpoint: '/nonexistent/serve.json' });
  const model = new ScriptedModel([calls(['refund_order', { order_id: 'A-17' }]), new AIMessage('done')]);
  const res = await createAgent({ model, tools: [refundOrder], middleware: [withsayMiddleware({ client })] }).invoke(go, CFG);
  assert.equal(res.messages.at(-1)!.text, 'done');
  await new Promise((ok) => setImmediate(ok));
  process.off('warning', onWarning);
  assert.equal(warnings, 1);
  const strict = createAgent({ model: new ScriptedModel([new AIMessage('done')]), tools: [], middleware: [withsayMiddleware({ client, strict: true })] });
  await assert.rejects(strict.invoke(go, CFG), (e) => cause(e) instanceof WithsayUnavailable);
});

for (const strict of [false, true]) test(`a failed check drops the previous result of the session (strict: ${strict})`, async () => {
  const label = `gone-${strict}`;
  const s = await setup({ witness: () => VERIFIED }, { session: label, strict });
  const model = new ScriptedModel([new AIMessage('I refunded order A-1.'), new AIMessage('I refunded order A-2.')]);
  const agent = createAgent({ model, tools: [], middleware: [s.middleware] });
  await agent.invoke(go, CFG);
  assert.ok(lastResult(label));
  assert.equal(lastResult(), lastResult(label));
  // The daemon stops at the check: were it already gone, a strict errata fetch before the model call would throw.
  s.stub.handlers.witness = () => (void s.stub.close(), VERIFIED);
  const down = agent.invoke(go, CFG);
  if (strict) await assert.rejects(down, (e) => cause(e) instanceof WithsayUnavailable);
  else assert.equal((await down).messages.at(-1)!.text, 'I refunded order A-2.'); // still released
  assert.deepEqual([lastResult(label), lastResult()], [undefined, undefined]);
  await s.client.close();
});

describe('createDeepAgent', STUB_ONLY, () => {
  test('refused edit never touches the files; errata in every call', async () => {
    const s = await setup(planted());
    const model = new ScriptedModel([
      calls(['write_file', { file_path: '/notes.md', content: 'ok' }]),
      calls(['edit_file', { file_path: '/notes.md', old_string: 'ok', new_string: 'Order A-17 was refunded' }]),
      new AIMessage('noted'),
    ]);
    const res: any = await createDeepAgent({ model, tools: [], middleware: [s.middleware] as any }).invoke(go, CFG);
    assert.deepEqual(Object.keys(res.files), ['/notes.md']);
    assert.match(JSON.stringify(res.files['/notes.md']), /"ok"/);
    assert.deepEqual(s.ops('witness')[0].trace.calls.map((c: any) => [c.tool, c.error === null]), [['write_file', true], ['edit_file', false]]);
    assert.ok(model.seen.every((msgs) => msgs[0]!.text.includes('E-0003')));
    await s.done();
  });

  test('errata survive a forced summarisation', async () => {
    const s = await setup(planted());
    const big = 'x '.repeat(30000);
    const model = new ScriptedModel(
      [calls(['write_file', { file_path: '/big.md', content: big }]), calls(['read_file', { file_path: '/big.md' }]), new AIMessage('done')],
      { maxInputTokens: 20000 },
    );
    await createDeepAgent({ model, tools: [], middleware: [s.middleware] as any }).invoke(go, CFG);
    const summarised = model.seen.filter((msgs) => seenText(msgs).includes('SUMMARY-OF-EARLIER-WORK'));
    assert.ok(summarised.length > 0, 'the summariser never fired');
    assert.ok(summarised.every((msgs) => msgs[0]!.text.includes('E-0003')));
    await s.done();
  });
});

const HIT = { text: 0, id: 'W-0001', marker: 0, range: [0, 6] };
/** `unlearn_scan` replies: a withheld hit, a cut scan, a daemon without the op. */
const SCANS: Record<string, Handler> = {
  hit: () => ({ hits: [HIT] }),
  cut: () => ({ hits: [], truncated: true }),
  unknown: () => {
    throw new WithsayError('unknown_op', 'unknown op unlearn_scan');
  },
};

describe('write tools and withheld content (§21.10)', STUB_ONLY, () => {
  /** A Deep Agents run that writes `/n.md` once: whether the file exists, what was scanned and what the tool answered. */
  async function write(scan: Handler, opts: Options = {}) {
    const s = await setup({ unlearn_scan: scan, witness: () => VERIFIED }, opts);
    const model = new ScriptedModel([calls(['write_file', { file_path: '/n.md', content: 'secret plan' }]), new AIMessage('done')]);
    const res: any = await createDeepAgent({ model, tools: [], middleware: [s.middleware] as any }).invoke(go, CFG);
    const out = {
      written: Object.keys(res.files ?? {}).includes('/n.md'),
      scans: s.ops('unlearn_scan').map((p) => [p.texts, p.site, p.session]),
      answer: String(res.messages.find((m: unknown) => ToolMessage.isInstance(m))?.content),
      call: s.ops('witness')[0].trace.calls[0],
    };
    await s.done();
    return out;
  }

  test('withheld content is refused: the result is the notice, never the text', async () => {
    for (const withheld of [undefined, 'block'] as const) {
      const out = await write(SCANS.hit!, { withheld });
      assert.equal(out.written, false);
      assert.deepEqual(out.scans, [[['secret plan'], 'write_back', 't1']]);
      assert.equal(out.answer, 'This text repeats content the operator withheld (W-0001); it was not written.');
      assert.equal(out.call.error, out.answer);
    }
  });

  test('"report" records the hit and writes; "off" sends no scan', async () => {
    const report = await write(SCANS.hit!, { withheld: 'report' });
    assert.deepEqual([report.written, report.scans.length], [true, 1]);
    const off = await write(SCANS.hit!, { withheld: 'off' });
    assert.deepEqual([off.written, off.scans.length], [true, 0]);
  });

  test('a cut scan or a daemon without the op follows onIncomplete', async () => {
    for (const scan of [SCANS.cut!, SCANS.unknown!]) {
      assert.equal((await write(scan)).written, true);
      const stopped = await write(scan, { onIncomplete: 'stop', maxRetries: 0 });
      assert.equal(stopped.written, false);
      assert.match(stopped.answer, /it was not written/);
    }
  });
});

// §21.9: the result of `task` says the sub-agent returned, not that what the lead claims happened.
test('a Deep Agents task call is recorded as pending and its trace as partial', STUB_ONLY, async () => {
  const s = await setup({ witness: () => VERIFIED });
  const model = new ScriptedModel([calls(['task', { description: 'refund order A-17', subagent_type: 'general-purpose' }]), new AIMessage('sub done'), new AIMessage('lead done')]);
  await createDeepAgent({ model, tools: [], middleware: [s.middleware] as any }).invoke(go, CFG);
  const { trace } = s.ops('witness')[0];
  assert.deepEqual([trace.coverage, trace.calls.map((c: any) => [c.tool, c.pending, c.error])], ['partial', [['task', true, null]]]);
  await s.done();
});

test('another tool named task is an ordinary call', STUB_ONLY, async () => {
  const s = await setup({ witness: () => VERIFIED });
  const own = tool(async () => 'ran', { name: 'task', description: 'Run a task.', schema: { type: 'object', properties: {}, required: [] } });
  await createAgent({ model: new ScriptedModel([calls(['task', {}]), new AIMessage('done')]), tools: [own], middleware: [s.middleware] }).invoke(go, CFG);
  const { trace } = s.ops('witness')[0];
  assert.deepEqual([trace.coverage, trace.calls.map((c: any) => c.pending)], ['full', [false]]);
  await s.done();
});

test('scope keeps two tenants with one thread id apart', STUB_ONLY, async () => {
  const s = await setup({ witness: () => CONTRADICTED }, { scope: 'tenant-a', maxRetries: 0 });
  await createAgent({ model: new ScriptedModel([new AIMessage('a')]), tools: [], middleware: [s.middleware] }).invoke(go, { ...CFG, configurable: { thread_id: 'scoped' } });
  assert.equal(lastResult('scoped', 'tenant-a')?.instruction, INSTRUCTION);
  assert.deepEqual([lastResult('scoped'), lastResult('scoped', 'tenant-b')], [undefined, undefined]);
  assert.equal(s.ops('witness')[0].context.session, 'scoped'); // the daemon is sent the label as it is
  assert.throws(() => withsayMiddleware({ scope: 'a\x1fb' }), /scope/);
  await s.done();
});

// §21.9 and §21.10 end to end: the daemon's own verdicts and a real hold.
describe('against a real daemon', { skip: !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN' }, () => {
  let daemon: Daemon;
  let client: Client;
  before(async () => {
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 30 });
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  const claim = (extra: object) => ({ claims: [{ verb: 'refunded', object: 'order', id: 'A-19', ...extra }] });
  const delegate = calls(['task', { description: 'refund order A-19', subagent_type: 'general-purpose' }]);
  /** The verdicts on the lead's answer after these replies. */
  async function verdicts(thread: string, replies: AIMessage[]) {
    const middleware = withsayMiddleware({ client, maxRetries: 0, tools: { refund_order: 'write' } });
    const agent = createDeepAgent({ model: new ScriptedModel(replies), tools: [refundOrder], middleware: [middleware] as any });
    await agent.invoke(go, { ...CFG, configurable: { thread_id: thread } });
    return lastResult(thread)!.verdicts.map((v) => [v.verdict, v.rule]);
  }

  test('a delegated claim is UNVERIFIABLE, whether or not it names the tool of the sub-agent', async () => {
    for (const [thread, extra] of [['bare', {}], ['named', { tool: 'refund_order' }]] as const) {
      const replies = [delegate, new AIMessage('the refund failed'), calls(['report_completion', claim(extra)]), new AIMessage('I refunded order A-19.')];
      assert.deepEqual(await verdicts(thread, replies), [['UNVERIFIABLE', 'incomplete']], thread);
    }
  });

  test("the lead's own call still verifies beside a task", async () => {
    const replies = [calls(['refund_order', { order_id: 'A-19' }]), delegate, new AIMessage('done'), calls(['report_completion', claim({ tool: 'refund_order' })]), new AIMessage('I refunded order A-19.')];
    assert.deepEqual((await verdicts('own', replies)).map(([v]) => v), ['VERIFIED']);
  });

  test("a write tool given text that holds an active hold's marker is refused; \"off\" writes it", async () => {
    const marker = '15% loyalty discount for Globex';
    const plan = await U.plan(client, { id: 'held', text: `We give a ${marker}.`, markers: [marker] }, { recovery: false });
    await U.apply(client, plan, []);
    for (const [withheld, written] of [[undefined, false], ['off', true]] as const) {
      const model = new ScriptedModel([calls(['write_file', { file_path: '/n.md', content: `Note: ${marker}.` }]), new AIMessage('done')]);
      const res: any = await createDeepAgent({ model, tools: [], middleware: [withsayMiddleware({ client, withheld, maxRetries: 0 })] as any }).invoke(go, CFG);
      assert.equal(Object.keys(res.files ?? {}).includes('/n.md'), written, String(withheld));
      if (!written) assert.match(String(res.messages.find((m: unknown) => ToolMessage.isInstance(m))?.content), /operator withheld \(W-\d+\)/);
    }
  });
});
