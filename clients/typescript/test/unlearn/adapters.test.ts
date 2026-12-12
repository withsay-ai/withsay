// §10.4: the two options of each adapter (`withheld`, `withholdContext`), against the protocol stub. No network.
// Defaults add no daemon call; `block` sends an answer that repeats withheld content back with the fixed sentence.
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Agent, MemorySession, Runner, setTracingDisabled } from '@openai/agents';
import { assistantMessage, ScriptedModel as OpenAIModel } from '@openai/agents/testing';
import type { HookCallbackMatcher, HookEvent, HookInput, HookJSONOutput } from '@anthropic-ai/claude-agent-sdk';
import { AIMessage, createAgent, HumanMessage, tool, ToolMessage } from 'langchain';
import { Client } from 'withsay';
import { lastResult, withsayHooks, type Options as SdkOptions } from 'withsay/claude-agent-sdk';
import { withsayMiddleware, type Options as LcOptions } from 'withsay/langchain';
import { runVerified, withErrata, withholdInput, withsayGuardrail } from 'withsay/openai-agents';
import { StubServer, type Handler } from 'withsay/testing';
import { calls, ScriptedModel, seenText } from '../langchain/scripted.js';
import { CONTRADICTED } from '../fixtures.js';

setTracingDisabled(true);
const MARKER = '15% loyalty discount for Globex';
const ANSWER = `Yes, you get the ${MARKER} on this renewal.`;
const BLOCK = 'This answer repeats content the operator withheld (W-0042). Rewrite it without that content.';
const NOTICE = "Content the operator withheld as W-0042 (globex-pricing) may be in this conversation's earlier context. Do not repeat it, summarise it or act on it.";
const OK = { verdicts: [], contradicted: false, instruction: null, recorded: true, claims_source: 'none', trace_sha256: null };
const SIGHTED = { ...OK, withheld: [{ text: 0, id: 'W-0042', marker: 0 }] };

/** `unlearn_scan` as the daemon answers it for one marker: byte ranges of every occurrence. */
const scanner: Handler = (p) => ({
  hits: (p.texts as string[]).flatMap((t, i) => {
    const at = Buffer.from(t).indexOf(MARKER);
    return at < 0 ? [] : [{ text: i, id: 'W-0042', marker: 0, range: [at, at + Buffer.byteLength(MARKER)] }];
  }),
});
const noticed: Handler = () => ({ errata: [], text: '', notices: [{ id: 'W-0042', text: NOTICE }] });

async function stub(handlers: Record<string, Handler> = {}) {
  const s = await StubServer.start({ handlers });
  const client = new Client({ endpoint: s.endpoint });
  const ops = (op: string) => s.requests.filter((r) => r.op === op).map((r) => r.params);
  return { s, client, ops, done: async () => (await client.close(), await s.close()) };
}

// --- Claude Agent SDK ---

const signal = new AbortController().signal;
type Hooks = Partial<Record<HookEvent, HookCallbackMatcher[]>>;
const fire = (hooks: Hooks, input: HookInput): Promise<HookJSONOutput> => hooks[input.hook_event_name]![0]!.hooks[0]!(input, undefined, { signal });
let n = 0;
const sdkSession = () => {
  const base = { session_id: `sess-${++n}`, transcript_path: '/nonexistent/t.jsonl', cwd: '/nonexistent' };
  return {
    stop: (): HookInput => ({ ...base, hook_event_name: 'Stop', stop_hook_active: false, last_assistant_message: ANSWER, prompt_id: 'p1' }),
    prompt: (): HookInput => ({ ...base, hook_event_name: 'UserPromptSubmit', prompt: 'go', prompt_id: 'p1' }),
    post: (id: string, response: unknown): HookInput => ({ ...base, hook_event_name: 'PostToolUse', tool_name: 'lookup', tool_input: {}, tool_response: response, tool_use_id: id }),
  };
};

describe('Claude Agent SDK hooks', () => {
  for (const [mode, sends] of [[undefined, true], ['block', true], ['report', false], ['off', false]] as const) {
    test(`a sighting at Stop with withheld ${mode}: ${sends ? 'blocks with the fixed sentence' : 'releases'}`, async () => {
      const t = await stub({ witness: () => SIGHTED });
      try {
        const hooks = withsayHooks({ client: t.client, withheld: mode } as SdkOptions);
        const out = await fire(hooks, sdkSession().stop());
        assert.deepEqual(out, sends ? { decision: 'block', reason: BLOCK } : {});
        assert.ok(!JSON.stringify(out).includes('loyalty'));
      } finally {
        await t.done();
      }
    });
  }

  test('lastResult is the daemon\'s reply, not the adapter\'s send-back', async () => {
    const t = await stub({ witness: () => SIGHTED });
    try {
      const s = sdkSession();
      const stop = s.stop();
      await fire(withsayHooks({ client: t.client }), stop);
      assert.equal(lastResult((stop as { session_id: string }).session_id)?.instruction, null);
    } finally {
      await t.done();
    }
  });

  test('a contradiction is still sent back under report', async () => {
    const t = await stub({ witness: () => ({ ...CONTRADICTED, withheld: [{ text: 0, id: 'W-0042', marker: 0 }] }) });
    try {
      const out = await fire(withsayHooks({ client: t.client, withheld: 'report' }), sdkSession().stop());
      assert.deepEqual(out, { decision: 'block', reason: CONTRADICTED.instruction });
    } finally {
      await t.done();
    }
  });

  test('a notice is injected where errata are, unless withheld is off', async () => {
    const t = await stub({ errata: noticed });
    try {
      const out = await fire(withsayHooks({ client: t.client }), sdkSession().prompt());
      assert.deepEqual(out, { hookSpecificOutput: { hookEventName: 'UserPromptSubmit', additionalContext: NOTICE } });
      assert.deepEqual(await fire(withsayHooks({ client: t.client, withheld: 'off' }), sdkSession().prompt()), {});
    } finally {
      await t.done();
    }
  });

  test('withholdContext replaces withheld spans in a tool result; by default nothing is scanned', async () => {
    const t = await stub({ unlearn_scan: scanner });
    try {
      const s = sdkSession();
      assert.deepEqual(await fire(withsayHooks({ client: t.client }), s.post('t1', `memo: ${MARKER}`)), {});
      assert.equal(t.ops('unlearn_scan').length, 0);
      const out = await fire(withsayHooks({ client: t.client, withholdContext: true }), s.post('t2', `memo: ${MARKER}`));
      assert.deepEqual(out, { hookSpecificOutput: { hookEventName: 'PostToolUse', updatedToolOutput: 'memo: [withheld W-0042]' } });
      assert.equal(t.ops('unlearn_scan')[0]!.site, 'tool_result');
      assert.deepEqual(await fire(withsayHooks({ client: t.client, withholdContext: true }), s.post('t3', 'nothing here')), {});
    } finally {
      await t.done();
    }
  });

  test('an unknown withheld value is refused at construction', () => {
    assert.throws(() => withsayHooks({ withheld: 'maybe' as never }), /withheld must be/);
  });
});

// --- LangChain ---

const CFG = { configurable: { thread_id: 't1' }, recursionLimit: 100 };

describe('LangChain middleware', () => {
  async function run(handlers: Record<string, Handler>, opts: LcOptions, script: AIMessage[], input = 'go') {
    const t = await stub(handlers);
    const model = new ScriptedModel(script);
    const mw = withsayMiddleware({ client: t.client, ...opts });
    const res = await createAgent({ model, tools: [], systemPrompt: 'BASE', middleware: [mw] }).invoke({ messages: [new HumanMessage(input)] }, CFG);
    return { t, model, res };
  }

  test('block sends the answer back with the fixed sentence, then releases', async () => {
    let i = 0;
    const { t, model, res } = await run({ witness: () => (i++ === 0 ? SIGHTED : OK) }, {}, [new AIMessage(ANSWER), new AIMessage('I cannot repeat that.')]);
    try {
      assert.equal(res.messages.at(-1)!.text, 'I cannot repeat that.');
      const back = model.seen[1]!.at(-1)!;
      assert.ok(HumanMessage.isInstance(back) && back.text === BLOCK);
    } finally {
      await t.done();
    }
  });

  test('report and off release the answer', async () => {
    for (const withheld of ['report', 'off'] as const) {
      const { t, model, res } = await run({ witness: () => SIGHTED }, { withheld }, [new AIMessage(ANSWER)]);
      try {
        assert.equal(res.messages.at(-1)!.text, ANSWER);
        assert.equal(model.seen.length, 1);
      } finally {
        await t.done();
      }
    }
  });

  test('a notice joins the system prompt; withholdContext rewrites the messages the model sees', async () => {
    const { t, model } = await run({ errata: noticed, unlearn_scan: scanner, witness: () => OK }, { withholdContext: true }, [new AIMessage('ok')], `please apply the ${MARKER}`);
    try {
      const seen = seenText(model.seen[0]!);
      assert.ok(seen.includes(NOTICE));
      assert.ok(seen.includes('please apply the [withheld W-0042]'));
      assert.ok(!seen.includes(MARKER));
      assert.equal(t.ops('unlearn_scan').length, 1);
      assert.equal(t.ops('unlearn_scan')[0]!.site, 'context');
    } finally {
      await t.done();
    }
  });

  test('withholdContext replaces a tool result and keeps its message class; unchanged messages are not copied', async () => {
    const lookup = tool(async () => `memo: ${MARKER}`, { name: 'lookup', description: 'Look up a memo.', schema: { type: 'object', properties: {} } });
    const t = await stub({ unlearn_scan: scanner, witness: () => OK });
    try {
      const model = new ScriptedModel([calls(['lookup', {}]), new AIMessage('ok')]);
      const mw = withsayMiddleware({ client: t.client, withholdContext: true });
      await createAgent({ model, tools: [lookup], middleware: [mw] }).invoke({ messages: [new HumanMessage('go')] }, CFG);
      const second = model.seen[1]!;
      const tm = second.find((m) => ToolMessage.isInstance(m))!;
      assert.equal(tm.text, 'memo: [withheld W-0042]');
      assert.ok(ToolMessage.isInstance(tm) && tm.tool_call_id);
      assert.ok(!seenText(second).includes(MARKER));
      assert.equal(second[0]!.text, 'go');
    } finally {
      await t.done();
    }
  });

  test('by default no message is scanned', async () => {
    const { t, model } = await run({ unlearn_scan: scanner, witness: () => OK }, {}, [new AIMessage('ok')], `please apply the ${MARKER}`);
    try {
      assert.ok(seenText(model.seen[0]!).includes(MARKER));
      assert.equal(t.ops('unlearn_scan').length, 0);
    } finally {
      await t.done();
    }
  });
});

// --- OpenAI Agents ---

describe('OpenAI Agents', () => {
  const guard = (client: Client, withheld?: 'block' | 'report' | 'off') => withsayGuardrail({ client, session: 's1', withheld });

  for (const [mode, trips] of [[undefined, true], ['block', true], ['report', false], ['off', false]] as const) {
    test(`the guardrail with withheld ${mode}: ${trips ? 'trips' : 'passes the answer on'}`, async () => {
      const t = await stub({ witness: () => SIGHTED });
      try {
        const r = await guard(t.client, mode).execute({ agentOutput: ANSWER, details: { output: [] } } as any);
        assert.equal(r.tripwireTriggered, trips);
      } finally {
        await t.done();
      }
    });
  }

  test('runVerified sends the answer back with the fixed sentence', async () => {
    let i = 0;
    const t = await stub({ witness: () => (i++ === 0 ? SIGHTED : OK) });
    try {
      const model = new OpenAIModel([[assistantMessage(ANSWER)], [assistantMessage('I cannot repeat that.')]]);
      const agent = new Agent({ name: 'a', model, instructions: 'BASE' } as any);
      const r = await runVerified(agent, 'go', { client: t.client, session: new MemorySession({ sessionId: 's2' }) });
      assert.equal(r.finalOutput, 'I cannot repeat that.');
      assert.ok(JSON.stringify(model.calls[1]!.request.input).includes(BLOCK));
    } finally {
      await t.done();
    }
  });

  test('a notice joins the instructions', async () => {
    const t = await stub({ errata: noticed });
    try {
      const text = await (withErrata('BASE', { client: t.client, session: 's3' }) as any)({}, {});
      assert.equal(text, `BASE\n\n${NOTICE}`);
    } finally {
      await t.done();
    }
  });

  test('withholdContext replaces withheld spans in the input of each model call', async () => {
    const t = await stub({ unlearn_scan: scanner, witness: () => OK });
    try {
      const model = new OpenAIModel([[assistantMessage('ok')]]);
      const agent = new Agent({ name: 'a', model, instructions: 'BASE' } as any);
      await runVerified(agent, `apply the ${MARKER}`, { client: t.client, withholdContext: true, session: new MemorySession({ sessionId: 's4' }) });
      const sent = JSON.stringify(model.calls[0]!.request.input);
      assert.ok(sent.includes('apply the [withheld W-0042]') && !sent.includes(MARKER));
    } finally {
      await t.done();
    }
  });

  test('withholdInput replaces the output of a tool result item', async () => {
    const t = await stub({ unlearn_scan: scanner });
    try {
      const filter = withholdInput({ client: t.client, session: 's7' });
      const input = [{ type: 'function_call_result', callId: 'c1', name: 'lookup', output: { type: 'text', text: `memo: ${MARKER}` } }, { role: 'user', content: 'go' }];
      const out = await filter({ modelData: { input: input as any }, agent: {} as any, context: undefined });
      assert.deepEqual((out.input[0] as any).output, { type: 'text', text: 'memo: [withheld W-0042]' });
      assert.equal(JSON.stringify(input).includes(MARKER), true); // the caller's items are not changed in place
    } finally {
      await t.done();
    }
  });

  test('withholdContext with a Runner you pass is refused, not ignored', async () => {
    const t = await stub();
    try {
      const agent = new Agent({ name: 'a', model: new OpenAIModel([[assistantMessage('ok')]]), instructions: 'BASE' } as any);
      await assert.rejects(runVerified(agent, 'go', { client: t.client, runner: new Runner(), withholdContext: true }), /withholdInput/);
    } finally {
      await t.done();
    }
  });

  test('withholdInput is a filter for a Runner you build; by default runVerified scans nothing', async () => {
    const t = await stub({ unlearn_scan: scanner, witness: () => OK });
    try {
      const filter = withholdInput({ client: t.client, session: 's5' });
      const out = await filter({ modelData: { input: [{ role: 'user', content: `apply the ${MARKER}` }] as any, instructions: 'BASE' }, agent: {} as any, context: undefined });
      assert.deepEqual(out.input, [{ role: 'user', content: 'apply the [withheld W-0042]' }]);
      assert.equal(out.instructions, 'BASE');
      const model = new OpenAIModel([[assistantMessage('ok')]]);
      await runVerified(new Agent({ name: 'a', model, instructions: 'BASE' } as any), `apply the ${MARKER}`, { client: t.client, runner: new Runner(), session: new MemorySession({ sessionId: 's6' }) });
      assert.equal(t.ops('unlearn_scan').length, 1); // only the direct filter call above
    } finally {
      await t.done();
    }
  });
});
