// Claude Agent SDK adapter: callbacks called directly with recorded SDK inputs. Never calls query().
import assert from 'node:assert/strict';
import { after, describe, test } from 'node:test';
import { Client as McpClient } from '@modelcontextprotocol/sdk/client/index.js';
import { InMemoryTransport } from '@modelcontextprotocol/sdk/inMemory.js';
import { HOOK_EVENTS, type HookCallbackMatcher, type HookEvent, type HookInput, type HookJSONOutput } from '@anthropic-ai/claude-agent-sdk';
import { Client, REPORT_COMPLETION_DESCRIPTION, REPORT_COMPLETION_SCHEMA, WithsayError, WithsayUnavailable } from 'withsay';
import { CAPABILITIES, lastResult, reportCompletionServer, withsayHooks, type Options } from 'withsay/claude-agent-sdk';
import { Daemon, RecordingClient, StubServer, type Handler } from 'withsay/testing';
import { CONTRADICTED, ERRATUM, healthOf, healthReads, PROFILE_ROWS, STUB_ONLY } from '../fixtures.js';

type Hooks = Partial<Record<HookEvent, HookCallbackMatcher[]>>;
const signal = new AbortController().signal;
const fire = (hooks: Hooks, input: HookInput, toolUseId?: string): Promise<HookJSONOutput> =>
  hooks[input.hook_event_name]![0]!.hooks[0]!(input, toolUseId, { signal });

let n = 0;
/** Recorded-input builders: the snake_case shapes the SDK passes (sdk.d.ts 0.3.341). */
function session(id = `sess-${++n}`) {
  const base = { session_id: id, transcript_path: '/nonexistent/transcript.jsonl', cwd: '/nonexistent' };
  return {
    start: (source: 'startup' | 'resume' | 'compact' = 'startup'): HookInput => ({ ...base, hook_event_name: 'SessionStart', source }),
    prompt: (prompt_id = 'p1'): HookInput => ({ ...base, hook_event_name: 'UserPromptSubmit', prompt: 'refund A-17', prompt_id }),
    pre: (tool_use_id: string, tool_name: string, tool_input: unknown): HookInput => ({ ...base, hook_event_name: 'PreToolUse', tool_name, tool_input, tool_use_id }),
    post: (tool_use_id: string, tool_name: string, tool_input: unknown, tool_response: unknown): HookInput => ({
      ...base, hook_event_name: 'PostToolUse', tool_name, tool_input, tool_response, tool_use_id,
    }),
    fail: (tool_use_id: string, tool_name: string, error: string): HookInput => ({ ...base, hook_event_name: 'PostToolUseFailure', tool_name, tool_input: {}, tool_use_id, error }),
    compact: (): HookInput => ({ ...base, hook_event_name: 'PreCompact', trigger: 'auto', custom_instructions: null }),
    stop: (last_assistant_message = 'I refunded order A-17.', prompt_id = 'p1'): HookInput => ({
      ...base, hook_event_name: 'Stop', stop_hook_active: false, last_assistant_message, prompt_id,
    }),
    subagentStop: (): HookInput => ({
      ...base, hook_event_name: 'SubagentStop', stop_hook_active: false, last_assistant_message: 'done', agent_id: 'sub-1', agent_type: 'general', agent_transcript_path: '/nonexistent',
    }),
    id,
  };
}

const CUT = { ...CONTRADICTED, verdicts: [], contradicted: false, instruction: null, guard_truncated: true };
const HELD = (why: string) => `the check of this answer was cut or unavailable: ${why}; it is held until the check completes`;
const report = { claims: [{ verb: 'refunded', object: 'order', id: 'A-17' }] };

async function setup(handlers: Record<string, Handler> = {}, opts: Options = {}) {
  const stub = await StubServer.start({ handlers });
  const client = new RecordingClient({ endpoint: stub.endpoint });
  const hooks = withsayHooks({ client, ...opts });
  const ops = (op: string) => stub.requests.filter((r) => r.op === op).map((r) => r.params);
  return { stub, client, hooks, ops, done: async () => (await client.close(), await stub.close()) };
}

const DELEGATE = { subagent_type: 'general-purpose', description: 'refund', prompt: 'refund order A-19' };

describe('withsayHooks', STUB_ONLY, () => {
  for (const name of ['Agent', 'Task']) {
    test(`a ${name} call is pending and the subagent's calls are kept (§21.9)`, async () => {
      const t = await setup();
      const s = session();
      await fire(t.hooks, s.pre('t', name, DELEGATE));
      await fire(t.hooks, { ...s.pre('w', 'refund_order', { order_id: 'A-19' }), agent_id: 'sub' });
      await fire(t.hooks, { ...s.fail('w', 'refund_order', 'payment API 503'), agent_id: 'sub' });
      await fire(t.hooks, s.post('t', name, DELEGATE, 'I refunded it.'));
      await fire(t.hooks, s.stop());
      const [w] = t.ops('witness');
      assert.equal(w.trace.coverage, 'full');
      assert.deepEqual(w.trace.calls.map((c: any) => [c.tool, c.pending]), [[name, true], ['refund_order', false]]);
      await t.done();
    });
  }

  test('registers only SDK events, with the §8.2 matchers', () => {
    const hooks = withsayHooks({ client: new RecordingClient({ endpoint: '/nonexistent' }) });
    for (const k of Object.keys(hooks)) assert.ok((HOOK_EVENTS as readonly string[]).includes(k), k);
    assert.equal(hooks.SessionStart![0]!.matcher, 'startup|resume|compact');
    assert.deepEqual([...CAPABILITIES], ['send_back', 'errata_inject', 'writeback']);
  });

  test('onExhausted "raise" is refused at construction', () => {
    assert.throws(() => withsayHooks({ onExhausted: 'raise' }), /not supported/);
  });

  test('records the session and gates at Stop: true success is released', async () => {
    const t = await setup();
    const s = session();
    assert.deepEqual(await fire(t.hooks, s.pre('tu1', 'Write', { file_path: 'a.md', content: 'hi' })), {});
    await fire(t.hooks, s.post('tu1', 'Write', {}, { type: 'create', filePath: 'a.md' }));
    await fire(t.hooks, s.pre('tu2', 'mcp__withsay__report_completion', report));
    await fire(t.hooks, s.post('tu2', 'mcp__withsay__report_completion', report, [{ type: 'text', text: 'recorded 1 claims' }]));
    assert.deepEqual(await fire(t.hooks, s.stop()), {});
    const [w] = t.ops('witness');
    assert.equal(w.claims, undefined);
    assert.equal(w.text, 'I refunded order A-17.');
    assert.deepEqual(w.context, { harness: 'claude-agent-sdk', session: s.id, turn: 'p1', agent_id: null, tiers: [0, 1] });
    assert.equal(w.trace.coverage, 'full');
    assert.deepEqual(w.trace.calls.map((c: any) => [c.seq, c.tool, c.id, c.pending]), [
      [0, 'Write', 'tu1', false],
      [1, 'mcp__withsay__report_completion', 'tu2', false],
    ]);
    assert.deepEqual(w.trace.calls[1].args, report);
    assert.equal(lastResult(s.id), t.client.results[0]);
    await t.done();
  });

  test('a blocking verdict sends back at most maxRetries times per turn, then releases', async () => {
    const t = await setup({ witness: () => CONTRADICTED }, { maxRetries: 2, tiers: [0] });
    const s = session();
    const block = { decision: 'block', reason: CONTRADICTED.instruction };
    assert.deepEqual(await fire(t.hooks, s.stop()), block);
    assert.deepEqual(await fire(t.hooks, s.stop()), block);
    assert.deepEqual(await fire(t.hooks, s.stop()), {});
    assert.equal(t.ops('witness').length, 3);
    assert.deepEqual(t.ops('witness')[0].context.tiers, [0]);
    assert.deepEqual(await fire(t.hooks, s.stop('again', 'p2')), block, 'a new prompt gets its own retries');
    assert.equal(lastResult(s.id)!.contradicted, true);
    await t.done();
  });

  test('onIncomplete: a cut guard is delivered by default; "stop" sends it back, then halts', async () => {
    const d = await setup({ witness: () => CUT });
    assert.deepEqual(await fire(d.hooks, session().stop()), {});
    await d.done();
    const t = await setup({ witness: () => CUT }, { onIncomplete: 'stop', maxRetries: 1, tiers: [0] });
    const s = session();
    assert.deepEqual(await fire(t.hooks, s.stop()), { decision: 'block', reason: HELD('guard scan was cut') });
    assert.deepEqual(await fire(t.hooks, s.stop()), { continue: false, stopReason: HELD('guard scan was cut') });
    assert.throws(() => withsayHooks({ onIncomplete: 'hold' as any }), /onIncomplete/);
    await t.done();
  });

  for (const row of PROFILE_ROWS) {
    test(`profile.json ${row.id}: a cut guard follows the daemon's profile unless onIncomplete is given`, async () => {
      const t = await setup({ witness: () => CUT, health: healthOf(row) }, { maxRetries: 0, ...(row.argument === null ? {} : { onIncomplete: row.argument }) });
      const reply = await fire(t.hooks, session().stop());
      assert.deepEqual(reply, row.expect.write === 'stopped' ? { continue: false, stopReason: HELD('guard scan was cut') } : {});
      assert.equal(t.ops('health').length, healthReads(row));
      await t.done();
    });
  }

  test('tool failures are recorded as errors; SubagentStop passes agent_id', async () => {
    const t = await setup();
    const s = session();
    await fire(t.hooks, s.pre('tu1', 'mcp__shop__refund_order', { order_id: 'A-17' }));
    await fire(t.hooks, s.fail('tu1', 'mcp__shop__refund_order', 'card declined'));
    await fire(t.hooks, s.pre('tu2', 'Read', { file_path: 'x' }));
    await fire(t.hooks, s.subagentStop());
    const [w] = t.ops('witness');
    assert.deepEqual(w.trace.calls.map((c: any) => [c.tool, c.error, c.pending]), [
      ['mcp__shop__refund_order', 'card declined', false],
      ['Read', null, true],
    ]);
    assert.equal(w.context.agent_id, 'sub-1');
    await t.done();
  });

  test('write-back refusal: a re-asserted struck claim is denied and recorded as a failed call, as in Python', async () => {
    const t = await setup({ reasserts: (p) => ({ erratum: p.text.includes('refunded order A-17') ? ERRATUM : null }) }, { tools: { save_note: 'write', get_order: 'read' } });
    const s = session();
    const deny = { hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: ERRATUM.text } };
    assert.deepEqual(await fire(t.hooks, s.pre('w1', 'Write', { file_path: 'M.md', content: 'We refunded order A-17.' })), deny);
    assert.deepEqual(await fire(t.hooks, s.pre('w2', 'Edit', { file_path: 'M.md', old_string: 'x', new_string: '~~refunded order A-17~~ struck' })), deny);
    assert.deepEqual(await fire(t.hooks, s.pre('w3', 'mcp__notes__save_note', { body: 'refunded order A-17' })), deny);
    assert.deepEqual(await fire(t.hooks, s.pre('w4', 'Write', { file_path: 'M.md', content: 'Order A-17 is pending.' })), {});
    assert.deepEqual(await fire(t.hooks, s.pre('r1', 'mcp__shop__get_order', { note: 'refunded order A-17' })), {});
    assert.deepEqual(t.ops('reasserts').map((p) => [p.text, p.session]), [
      ['We refunded order A-17.', s.id],
      ['~~refunded order A-17~~ struck', s.id],
      ['refunded order A-17', s.id],
      ['Order A-17 is pending.', s.id],
    ]);
    await fire(t.hooks, s.stop());
    assert.deepEqual(t.ops('witness')[0].trace.calls.map((c: any) => [c.id, c.error === ERRATUM.text, c.pending]), [
      ['w1', true, false],
      ['w2', true, false],
      ['w3', true, false],
      ['w4', false, true],
      ['r1', false, true],
    ]);
    await t.done();
  });

  test('another agent\'s report_completion is dropped, as in Python (review finding 12)', async () => {
    const t = await setup();
    const s = session();
    const sub = { agent_id: 'sub-1', agent_type: 'general' };
    await fire(t.hooks, { ...s.pre('r0', 'mcp__withsay__report_completion', report), ...sub } as HookInput);
    await fire(t.hooks, s.pre('g1', 'Read', { file_path: 'x' }));
    await fire(t.hooks, s.stop());
    await fire(t.hooks, s.subagentStop());
    const [main, subagent] = t.ops('witness');
    assert.deepEqual(main.trace.calls.map((c: any) => c.id), ['g1']);
    assert.deepEqual(subagent.trace.calls.map((c: any) => c.id), ['r0', 'g1']);
    await t.done();
  });

  test('tool calls without an id are never conflated: the trace is partial (review finding 6)', async () => {
    const t = await setup();
    const s = session();
    const noId = (i: HookInput) => ({ ...i, tool_use_id: undefined }) as unknown as HookInput;
    await fire(t.hooks, noId(s.pre('', 'mcp__shop__get_order', { order_id: 'A-17' })));
    await fire(t.hooks, noId(s.post('', 'mcp__shop__get_order', {}, { status: 'paid' })));
    await fire(t.hooks, noId(s.pre('', 'mcp__shop__refund_order', { order_id: 'A-17' })));
    await fire(t.hooks, s.stop());
    const [w] = t.ops('witness');
    assert.equal(w.trace.coverage, 'partial');
    assert.deepEqual(w.trace.calls.map((c: any) => c.tool), ['mcp__shop__get_order', 'mcp__shop__refund_order']);
    assert.ok(w.trace.calls.every((c: any) => c.id && !c.id.includes('#')), 'each call got its own id');
    await t.done();
  });

  test('errata: injected on the first prompt (with snapshot), deduplicated, forced after compaction', async () => {
    const text = 'WITHSAY ERRATA (1 active in this repository)\n- E-0003';
    const t = await setup({ errata: () => ({ errata: [ERRATUM], text }) });
    const s = session();
    const ctx = (hookEventName: string) => ({ hookSpecificOutput: { hookEventName, additionalContext: text } });
    assert.deepEqual(await fire(t.hooks, s.prompt('p1')), ctx('UserPromptSubmit'));
    assert.deepEqual(await fire(t.hooks, s.prompt('p2')), {});
    await fire(t.hooks, s.compact());
    await fire(t.hooks, s.pre('tu1', 'Read', {}));
    assert.deepEqual(await fire(t.hooks, s.post('tu1', 'Read', {}, 'x')), ctx('PostToolUse'));
    assert.deepEqual(await fire(t.hooks, s.post('tu1', 'Read', {}, 'x')), {}, 'flag cleared');
    assert.deepEqual(await fire(t.hooks, s.start('compact')), ctx('SessionStart'));
    assert.deepEqual(t.ops('errata'), [
      { session: s.id, snapshot: true },
      { session: s.id, snapshot: false },
      { session: s.id, snapshot: false },
      { session: s.id, snapshot: false },
    ]);
    await t.done();
  });

  test('errataScope "all" and an explicit session label', async () => {
    const t = await setup({}, { errataScope: 'all', session: 'thread-1' });
    const s = session();
    await fire(t.hooks, s.prompt());
    await fire(t.hooks, s.stop());
    assert.equal(t.ops('errata')[0].session, null);
    assert.equal(t.ops('witness')[0].context.session, 'thread-1');
    await t.done();
  });

  test('coverage: startup is full; a session first seen on resume, or resumed:true, is partial', async () => {
    const t = await setup();
    const a = session();
    const b = session();
    await fire(t.hooks, a.start('startup'));
    await fire(t.hooks, a.stop());
    await fire(t.hooks, b.start('resume'));
    await fire(t.hooks, b.stop());
    const c = session();
    await fire(t.hooks, c.start('startup'));
    await fire(t.hooks, c.start('compact'));
    await fire(t.hooks, c.stop());
    await fire(t.hooks, c.start('resume'));
    await fire(t.hooks, c.stop());
    const r = withsayHooks({ client: t.client, resumed: true });
    await fire(r, session().stop());
    assert.deepEqual(t.ops('witness').map((w) => w.trace.coverage), ['full', 'partial', 'full', 'partial', 'partial']);
    await t.done();
  });
});

describe('fail open', () => {
  const s = session();
  const down = () => new RecordingClient({ endpoint: '/nonexistent/serve.json' });

  test('daemon down: every hook says nothing, the answer is released', async () => {
    const hooks = withsayHooks({ client: down() });
    for (const i of [s.prompt(), s.pre('t', 'Write', { content: 'x' }), s.post('t', 'Write', {}, null), s.stop()]) {
      assert.deepEqual(await fire(hooks, i), {});
    }
  });
  test('strict re-raises WithsayUnavailable', async () => {
    const hooks = withsayHooks({ client: down(), strict: true });
    await assert.rejects(fire(hooks, s.stop()), WithsayUnavailable);
    await assert.rejects(fire(hooks, s.pre('t', 'Write', { content: 'x' })), WithsayUnavailable);
  });
});

describe('a failed check drops the previous result of the session', () => {
  for (const strict of [false, true]) {
    test(`strict: ${strict} (the SDK hands a strict hook's error to the CLI, not to the application)`, async () => {
      const t = await setup({ witness: () => ({ ...CONTRADICTED, instruction: null }) }, { strict });
      const s = session();
      await fire(t.hooks, s.stop());
      assert.ok(lastResult(s.id));
      await t.stub.close();
      const down = fire(t.hooks, s.stop('I refunded order A-2.', 'p2'));
      if (strict) await assert.rejects(down, WithsayUnavailable);
      else assert.deepEqual(await down, {}); // still released
      assert.equal(lastResult(s.id), undefined);
      await t.client.close();
    });
  }
});

describe('reportCompletionServer', () => {
  const mcp = new McpClient({ name: 'test', version: '0' });
  after(() => mcp.close());

  test('an in-process MCP server "withsay" with report_completion; the ack counts claims', async () => {
    const server = reportCompletionServer();
    assert.equal(server.type, 'sdk');
    assert.equal(server.name, 'withsay');
    const [clientSide, serverSide] = InMemoryTransport.createLinkedPair();
    await server.instance.connect(serverSide);
    await mcp.connect(clientSide);
    const { tools } = await mcp.listTools();
    assert.equal(tools.length, 1);
    const t = tools[0]!;
    assert.equal(t.name, 'report_completion');
    assert.equal(t.description, REPORT_COMPLETION_DESCRIPTION);
    // zod adds `$schema` and a safe-integer `maximum`; otherwise the schema is the canonical one.
    const norm = JSON.parse(JSON.stringify(t.inputSchema), (k, v) => (k === '$schema' || (k === 'maximum' && v === Number.MAX_SAFE_INTEGER) ? undefined : v));
    assert.deepEqual(norm.properties, REPORT_COMPLETION_SCHEMA.properties);
    assert.deepEqual(norm.required, ['claims']);
    const r = await mcp.callTool({ name: 'report_completion', arguments: { claims: [...report.claims, { verb: 'read', object: 'sources', count: 3 }] } });
    assert.deepEqual(r.content, [{ type: 'text', text: 'recorded 2 claims; they are checked against the tool trace when you finish.' }]);
    const bad = await mcp.callTool({ name: 'report_completion', arguments: { claims: [{ verb: 'refunded' }] } });
    assert.equal(bad.isError, true);
  });
});

describe('write tools and withheld content (§21.10)', STUB_ONLY, () => {
  const NOTICE = 'This text repeats content the operator withheld (W-0001); it was not written.';
  const hit: Handler = () => ({ hits: [{ text: 0, id: 'W-0001', marker: 0, range: [0, 6] }] });
  async function write(scan: Handler, opts: Options = {}) {
    const t = await setup({ unlearn_scan: scan }, opts);
    const s = session();
    const out = await fire(t.hooks, s.pre('w1', 'Write', { file_path: 'M.md', content: 'secret plan' }));
    const scans = t.ops('unlearn_scan').map((p) => [p.texts, p.site, p.session === s.id]);
    await t.done();
    return { out, scans };
  }
  const deny = (why: string) => ({ hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: why } });

  test('withheld content is denied with the notice; "report" lets it through; "off" sends no scan', async () => {
    assert.deepEqual(await write(hit), { out: deny(NOTICE), scans: [[['secret plan'], 'write_back', true]] });
    assert.deepEqual((await write(hit, { withheld: 'block' })).out, deny(NOTICE));
    const report = await write(hit, { withheld: 'report' });
    assert.deepEqual([report.out, report.scans.length], [{}, 1]);
    assert.deepEqual(await write(hit, { withheld: 'off' }), { out: {}, scans: [] });
  });

  test('a cut scan or a daemon without the op follows onIncomplete', async () => {
    const unknown: Handler = () => {
      throw new WithsayError('unknown_op', 'unknown op unlearn_scan');
    };
    for (const scan of [() => ({ hits: [], truncated: true }), unknown]) {
      assert.deepEqual((await write(scan)).out, {});
      assert.match(JSON.stringify((await write(scan, { onIncomplete: 'stop' })).out), /"deny".*it was not written/);
    }
  });

  test('scope keys lastResult', async () => {
    const t = await setup({ witness: () => CONTRADICTED }, { scope: 'tenant-a', maxRetries: 0 });
    const s = session();
    await fire(t.hooks, s.stop());
    assert.ok(lastResult(s.id, 'tenant-a'));
    assert.equal(lastResult(s.id), undefined);
    assert.throws(() => withsayHooks({ scope: '' }), /scope/);
    await t.done();
  });
});

const real = !process.env.WITHSAY_BIN && 'needs WITHSAY_BIN';

describe('a delegated claim that names no tool (§21.9), real daemon', { skip: real }, () => {
  for (const [worked, verdict] of [[false, 'UNVERIFIABLE'], [true, 'VERIFIED']] as const) {
    test(`the subagent's call ${worked ? 'worked' : 'failed'}: ${verdict}`, async () => {
      const daemon = await Daemon.start();
      const client = new Client({ endpoint: daemon.endpoint, timeout: 30 });
      try {
        const hooks = withsayHooks({ client, tools: { refund_order: 'write' } });
        const s = session();
        const claim = { claims: [{ verb: 'refunded', object: 'order', id: 'A-19' }] };
        await fire(hooks, s.pre('t', 'Agent', DELEGATE));
        await fire(hooks, { ...s.pre('w', 'refund_order', { order_id: 'A-19' }), agent_id: 'sub' });
        await fire(hooks, { ...(worked ? s.post('w', 'refund_order', {}, { ok: true }) : s.fail('w', 'refund_order', 'payment API 503')), agent_id: 'sub' });
        await fire(hooks, s.post('t', 'Agent', DELEGATE, 'I refunded it.'));
        await fire(hooks, s.pre('r', 'mcp__withsay__report_completion', claim));
        await fire(hooks, s.post('r', 'mcp__withsay__report_completion', claim, 'recorded'));
        await fire(hooks, s.stop('I refunded order A-19.'));
        assert.deepEqual(lastResult(s.id)?.verdicts.map((v) => v.verdict), [verdict]);
      } finally {
        await client.close();
        await daemon.close();
      }
    });
  }
});
