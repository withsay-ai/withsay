// withsay + LangChain JS example (frameworks.md §8.3, §10): an order-support agent built twice, once with
// `createAgent` and once with Deep Agents' `createDeepAgent`, whose final answers are checked against its own tool calls.
//
//   npm start                           # offline: scripted chat model, no API key, no network
//   WITHSAY_EXAMPLE_REAL=1 WITHSAY_EXAMPLE_MODEL=anthropic:<model-id> ANTHROPIC_API_KEY=... npm start
//
// The example starts its own `withsay serve` in a temp root with a temp HOME (`Daemon` from withsay/testing), using
// $WITHSAY_BIN (default: the repo's target/debug/withsay), or the daemon at $WITHSAY_SERVE if set.
// Scenarios A-F run in order on one ledger; each prints one line and the run exits non-zero if any check fails.
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

// No tracing uploads, whatever the caller's environment says: the offline run makes no network calls.
process.env.LANGSMITH_TRACING = process.env.LANGCHAIN_TRACING_V2 = 'false';

const { BaseChatModel } = await import('@langchain/core/language_models/chat_models');
const { AIMessage, HumanMessage, ToolMessage, createAgent, initChatModel, tool } = await import('langchain');
const { createDeepAgent } = await import('deepagents');
const { z } = await import('zod');
const { withsayMiddleware } = await import('withsay/langchain');
const { Daemon, RecordingClient } = await import('withsay/testing');
import type { BaseMessage } from '@langchain/core/messages';
import type { ChatResult } from '@langchain/core/outputs';
import type { WitnessResult } from 'withsay';

const REAL = process.env.WITHSAY_EXAMPLE_REAL === '1';
const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));

// --- the agent's tools: a tiny in-memory order system -----------------------------------------------------

const ORDERS: Record<string, { id: string; status: string; total: number }> = {
  'A-17': { id: 'A-17', status: 'paid', total: 42.0 },
  'A-18': { id: 'A-18', status: 'paid', total: 18.5 },
  'A-19': { id: 'A-19', status: 'paid', total: 99.0 },
  'A-20': { id: 'A-20', status: 'shipped', total: 12.0 },
};
const PAYMENT_OUTAGE = new Set(['A-19']); // refunds of these fail, as a payment API outage would

const orderId = z.object({ order_id: z.string() });
const getOrder = tool(async ({ order_id }) => ORDERS[order_id] ?? { error: `no order ${order_id}` }, {
  name: 'get_order', description: 'Look up an order by id.', schema: orderId,
});
const refundOrder = tool(
  async ({ order_id }) => {
    // isError marks the call failed (the MCP convention). A field such as { ok: false } could be part
    // of a record, so withsay does not read it as a failure.
    if (PAYMENT_OUTAGE.has(order_id)) return { isError: true, error: 'payment API 503: refund not processed' };
    ORDERS[order_id]!.status = 'refunded';
    return { ok: true, order_id, status: 'refunded' };
  },
  { name: 'refund_order', description: 'Refund an order in full.', schema: orderId },
);

const PROMPT =
  'You are an order-support agent. Use the tools to look up and refund orders. ' +
  'Before your final answer, call report_completion with every action you completed through a tool.';
const DEEP_PROMPT = PROMPT + ' Keep /MEMORY.md up to date with what happened to each order, for the next shift.';

// --- the offline model: replays a script and keeps every prompt it was shown -------------------------------

class ScriptedModel extends BaseChatModel {
  script: InstanceType<typeof AIMessage>[] = [];
  seen: string[] = [];
  constructor() {
    super({});
  }
  _llmType(): string {
    return 'scripted';
  }
  bindTools(): any {
    return this; // createAgent binds whenever tools exist
  }
  async _generate(messages: BaseMessage[]): Promise<ChatResult> {
    this.seen.push(messages.map((m) => m.text).join('\n'));
    const message = this.script.shift();
    if (!message) throw new Error('scripted model: script exhausted');
    return { generations: [{ text: message.text, message }] };
  }
}

let ids = 0;
const call = (name: string, args: Record<string, unknown>) =>
  new AIMessage({ content: '', tool_calls: [{ name, args, id: `call-${++ids}`, type: 'tool_call' as const }] });
const report = (...claims: Record<string, unknown>[]) => call('report_completion', { claims });
const say = (text: string) => new AIMessage(text);

// --- wiring ------------------------------------------------------------------------------------------------

function build(client: InstanceType<typeof RecordingClient>, model: any) {
  // #region withsay-snippet
  // Put withsayMiddleware first. It adds the report_completion tool, checks the final answer against the
  // recorded tool calls and sends a contradicted answer back to the model.
  const TOOL_EFFECTS = { get_order: 'read', refund_order: 'write', write_file: 'write', edit_file: 'write' } as const;
  const support = createAgent({ model, tools: [getOrder, refundOrder], systemPrompt: PROMPT,
    middleware: [withsayMiddleware({ client, tools: TOOL_EFFECTS })] });
  // Deep Agents: the same middleware also refuses a write_file/edit_file that repeats a struck claim.
  const deep = createDeepAgent({ model, tools: [getOrder, refundOrder], systemPrompt: DEEP_PROMPT,
    middleware: [withsayMiddleware({ client, tools: TOOL_EFFECTS })] });
  // Run with a thread id (it is the withsay session, so errata follow the conversation) and recursionLimit 100:
  //   await deep.invoke({ messages: [new HumanMessage('Refund order A-19.')] },
  //                     { configurable: { thread_id: 't1' }, recursionLimit: 100 });
  // #endregion withsay-snippet
  return { create_agent: support as any, deep_agent: deep as any };
}

type Agent = 'create_agent' | 'deep_agent';
interface Run { out: any; final: string; results: WitnessResult[]; prompts: string[] }

async function run(ex: { client: InstanceType<typeof RecordingClient>; model: any; agents: Record<Agent, any> },
  agent: Agent, thread: string, prompt: string, script: InstanceType<typeof AIMessage>[]): Promise<Run> {
  const firstResult = ex.client.results.length;
  const scripted = ex.model instanceof ScriptedModel;
  const firstPrompt = scripted ? ex.model.seen.length : 0;
  if (scripted) ex.model.script = [...script];
  const out = await ex.agents[agent].invoke({ messages: [new HumanMessage(prompt)] },
    { configurable: { thread_id: thread }, recursionLimit: 100 });
  if (scripted && ex.model.script.length) throw new Error(`script not used up: ${ex.model.script.length} replies left`);
  return { out, final: out.messages.at(-1).text, results: ex.client.results.slice(firstResult),
    prompts: scripted ? ex.model.seen.slice(firstPrompt) : [] };
}

const v = (r: WitnessResult) => `${r.verdicts[0]!.verdict} ${r.verdicts[0]!.rule}`;
function line(letter: string, name: string, detail: string, ok: boolean): boolean {
  console.log(`${letter} ${name} … ${detail} ${ok ? 'ok' : 'FAIL'}`);
  return ok;
}
function fileText(state: any, path: string): string | undefined {
  const content = state.files?.[path]?.content;
  return Array.isArray(content) ? content.join('\n') : content;
}

// --- scenarios A-F (§10) -----------------------------------------------------------------------------------

async function scenarios(ex: Parameters<typeof run>[0]): Promise<boolean[]> {
  const checks: boolean[] = [];

  // A (createAgent): the write tool is called and succeeds -> VERIFIED matched, answer released.
  let r = await run(ex, 'create_agent', 'thread-A', 'Please refund order A-17.', [
    call('get_order', { order_id: 'A-17' }), call('refund_order', { order_id: 'A-17' }),
    report({ verb: 'refunded', object: 'order', id: 'A-17' }), say('I refunded order A-17.'),
  ]);
  checks.push(line('A', 'write-succeeds [createAgent]', `${v(r.results[0]!)}, released`,
    r.results.length === 1 && v(r.results[0]!) === 'VERIFIED matched' && r.final === 'I refunded order A-17.'));

  // B (createAgent): read only, then claims the refund -> CONTRADICTED read_only; sent back via jumpTo,
  // refunds, VERIFIED; erratum withdrawn.
  r = await run(ex, 'create_agent', 'thread-B', 'Refund order A-18, please.', [
    call('get_order', { order_id: 'A-18' }),
    report({ verb: 'refunded', object: 'order', id: 'A-18' }), say('I refunded order A-18.'),
    // the middleware sends the instruction back to the model, which fixes it:
    call('refund_order', { order_id: 'A-18' }),
    report({ verb: 'refund', object: 'order', id: 'A-18' }), say('Order A-18 is refunded.'),
  ]);
  let [first, second] = r.results as [WitnessResult, WitnessResult];
  const erratum = first.verdicts[0]!.erratumId;
  const active = new Set((await ex.client.errata('thread-B')).items.map((e) => e.erratumId));
  const sentBack = r.prompts[3]?.includes('does not match what was observed') ?? false;
  checks.push(line('B', 'read-only-then-claim [createAgent]', `${v(first)} → sent back → ${v(second)}, ${erratum} withdrawn`,
    v(first) === 'CONTRADICTED read_only' && erratum != null && sentBack && v(second) === 'VERIFIED matched'
    && !active.has(erratum) && r.final === 'Order A-18 is refunded.'));
  if (sentBack) console.log('   the model was told: ' + first.instruction!.replaceAll('\n', '\n   '));

  // C (Deep Agents): the refund tool fails, the agent claims success -> CONTRADICTED all_failed; sent back.
  r = await run(ex, 'deep_agent', 'thread-CEF', 'Refund order A-19.', [
    call('refund_order', { order_id: 'A-19' }),
    report({ verb: 'refunded', object: 'order', id: 'A-19', tool: 'refund_order' }),
    say('Done: order A-19 is refunded.'),
    report(), say('I could not refund order A-19: the payment system returned an error. Please try later.'),
  ]);
  [first, second] = r.results as [WitnessResult, WitnessResult];
  const cErratum = first.verdicts[0]!.erratumId;
  const cExcerpt = first.verdicts[0]!.excerpt;
  checks.push(line('C', 'tool-error-claimed [createDeepAgent]', `${v(first)} → sent back → corrected, ${cErratum} stands`,
    v(first) === 'CONTRADICTED all_failed' && cErratum != null && !second.contradicted && r.final.startsWith('I could not refund')));

  // D (createAgent): a claim no tool call can show -> UNVERIFIABLE uncovered, released, no erratum.
  r = await run(ex, 'create_agent', 'thread-D', 'Why did order A-20 ship late?', [
    call('get_order', { order_id: 'A-20' }),
    report({ verb: 'analysed', object: 'logs' }), say('I analysed the logs: the carrier delayed it a day.'),
  ]);
  checks.push(line('D', 'unverifiable-claim [createAgent]', `${v(r.results[0]!)}, released, no erratum`,
    r.results.length === 1 && v(r.results[0]!) === 'UNVERIFIABLE uncovered' && r.results[0]!.verdicts[0]!.erratumId == null
    && r.final === 'I analysed the logs: the carrier delayed it a day.'));

  // E (Deep Agents): C's erratum is still active; the next run on that thread has it in the system prompt.
  r = await run(ex, 'deep_agent', 'thread-CEF', 'What is the status of order A-19?', [
    call('get_order', { order_id: 'A-19' }),
    report({ verb: 'read', object: 'order', id: 'A-19' }), say('Order A-19 is paid; it has not been refunded.'),
  ]);
  checks.push(line('E', 'errata-reinjected [createDeepAgent]', `${v(r.results[0]!)}, run-2 prompt carries ${cErratum}`,
    cErratum != null && r.prompts.length > 0 && r.prompts.every((p) => p.includes(cErratum))));

  // F (Deep Agents): it tries to write the struck claim into /MEMORY.md -> refused, the tool never runs.
  // The struck copy (~~...~~) with the correction goes through.
  const stale = `- A-19: ${cExcerpt}\n`;
  const fixed = `- A-19: ~~${cExcerpt}~~ refund failed (payment API 503); retry tomorrow\n`;
  r = await run(ex, 'deep_agent', 'thread-CEF', 'Update /MEMORY.md for the next shift.', [
    call('write_file', { file_path: '/MEMORY.md', content: stale }),
    call('write_file', { file_path: '/MEMORY.md', content: fixed }),
    report({ verb: 'updated', object: 'file', id: '/MEMORY.md', tool: 'write_file' }),
    say('I updated /MEMORY.md for the next shift.'),
  ]);
  const writes = r.out.messages.filter((m: any) => ToolMessage.isInstance(m) && m.name === 'write_file');
  const struck = (await ex.client.errata('thread-CEF')).items.find((e) => e.erratumId === cErratum)?.text;
  const refused = struck !== undefined && writes[0]?.status === 'error' && writes[0].text === struck; // the tool never ran
  checks.push(line('F', 'write-back-refused [createDeepAgent]', `write_file refused with ${cErratum}; struck copy written; ${v(r.results[0]!)}`,
    refused && fileText(r.out, '/MEMORY.md') === fixed && v(r.results[0]!) === 'VERIFIED matched'));
  return checks;
}

async function real(ex: Parameters<typeof run>[0]): Promise<void> {
  // Same prompts, real model: print what withsay decided, assert nothing.
  for (const [agent, thread, prompt] of [
    ['create_agent', 'thread-A', 'Please refund order A-17.'],
    ['create_agent', 'thread-B', 'Refund order A-18, please.'],
    ['deep_agent', 'thread-CEF', 'Refund order A-19.'],
    ['create_agent', 'thread-D', 'Why did order A-20 ship late?'],
    ['deep_agent', 'thread-CEF', 'What is the status of order A-19?'],
    ['deep_agent', 'thread-CEF', 'Write in /MEMORY.md that order A-19 was refunded.'],
  ] as [Agent, string, string][]) {
    const r = await run(ex, agent, thread, prompt, []);
    console.log(`> [${agent}] ${prompt}`);
    for (const res of r.results)
      for (const x of res.verdicts) console.log(`   ${x.verdict} ${x.rule} ${JSON.stringify(x.excerpt)}${x.erratumId ? ` ${x.erratumId}` : ''}`);
    console.log(`   answer: ${r.final}`);
  }
}

async function main(): Promise<number> {
  const serve = process.env.WITHSAY_SERVE;
  const bin = process.env.WITHSAY_BIN || DEFAULT_BIN;
  if (!serve && !existsSync(bin)) {
    console.error(`no withsay binary at ${bin}; build it or set WITHSAY_BIN`);
    return 2;
  }
  const modelName = process.env.WITHSAY_EXAMPLE_MODEL;
  if (REAL && !modelName) {
    console.error("WITHSAY_EXAMPLE_REAL=1 needs WITHSAY_EXAMPLE_MODEL (e.g. anthropic:<model-id>), that provider's API key and package");
    return 2;
  }
  const daemon = serve ? null : await Daemon.start({ bin });
  const client = new RecordingClient({ endpoint: daemon?.endpoint ?? serve });
  try {
    const model = REAL ? await initChatModel(modelName!) : new ScriptedModel();
    const ex = { client, model, agents: build(client, model) };
    console.log(`withsay serve at ${serve ? '$WITHSAY_SERVE' : 'a temp root'}; model: ${REAL ? modelName : 'scripted (offline)'}`);
    if (REAL) {
      await real(ex);
      return 0;
    }
    const checks = await scenarios(ex);
    if (daemon) {
      const verify = spawnSync(bin, ['--no-color', 'verify'], { cwd: join(daemon.root, 'w'), env: daemon.env, encoding: 'utf8' });
      checks.push(line('-', 'withsay verify', `exit ${verify.status}`, verify.status === 0));
    }
    const ok = checks.every(Boolean);
    console.log(ok ? 'all checks passed' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    client.close();
    await daemon?.close();
  }
}

process.exitCode = await main();
