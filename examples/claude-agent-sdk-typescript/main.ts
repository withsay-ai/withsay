/**
 * withsay with the Claude Agent SDK (TypeScript): scenarios A-F of frameworks.md §10.
 *
 *   WITHSAY_BIN=/path/to/withsay npm start
 *
 * Offline (the default) this never calls `query()`: that starts the Claude Code CLI, which reads ~/.claude and
 * needs a model. Instead a scripted model's turns are replayed as the hook inputs the CLI would send
 * (UserPromptSubmit, PreToolUse, PostToolUse / PostToolUseFailure, Stop) straight into the callbacks returned by
 * `withsayHooks()`, against a real `withsay serve` in a temp directory.
 *
 * WITHSAY_EXAMPLE_REAL=1 runs the same tools through `query()` with a real model (the Claude Code CLI and its
 * login or ANTHROPIC_API_KEY) and prints the verdicts without asserting them.
 */
import { spawnSync } from 'node:child_process';
import type { HookCallbackMatcher, HookEvent, HookInput } from '@anthropic-ai/claude-agent-sdk';
import { Client, reportCompletionAck, type WitnessResult } from 'withsay';
import { lastResult, reportCompletionServer, withsayHooks } from 'withsay/claude-agent-sdk';
import { Daemon } from 'withsay/testing';

// --- the tools: a fake order system and a file store ---------------------------------------------------

type Args = Record<string, any>;
const ORDERS = new Map(['A-17', 'A-18', 'A-19', 'A-20', 'A-21'].map((id) => [id, 'paid']));
const FILES = new Map<string, string>();
const FAILING = new Set(['A-19']); // refunds of these fail, as a payment API outage would

const getOrder = (a: Args) => ({ id: a.order_id, status: ORDERS.get(a.order_id) });
const refundOrder = (a: Args) => {
  if (FAILING.has(a.order_id)) throw new Error('payment API 503');
  ORDERS.set(a.order_id, 'refunded');
  return { ok: true };
};
const writeFile = (a: Args) => (FILES.set(a.file_path, a.content), { ok: true });

// Names as the model sees them: SDK MCP tools are `mcp__<server>__<tool>`; `Write` is Claude Code's own tool.
const IMPLS: Record<string, (a: Args) => unknown> = {
  mcp__orders__get_order: getOrder,
  mcp__orders__refund_order: refundOrder,
  Write: writeFile,
};
const EFFECTS = { mcp__orders__get_order: 'read', mcp__orders__refund_order: 'write' } as const;
const REPORT = 'mcp__withsay__report_completion';

type Call = [tool: string, args: Args];
type Turn = Call[] | string; // one model response: parallel tool calls, or the final answer
const call = (tool: string, args: Args): Call => [tool, args];
const report = (...claims: Args[]): Call => [REPORT, { claims }];
const refunded = (id: string, extra: Args = {}) => ({ verb: 'refunded', object: 'order', id, ...extra });

// --- the replay: a scripted model's turns become the hook inputs the Claude Code CLI sends -------------

interface Run {
  seen: string[]; // everything injected into the model's input, in order
  results: WitnessResult[]; // one per Stop
  blocked: boolean[]; // per Stop: was the agent sent back
  refused: string[]; // deny reasons of PreToolUse
  final: string | null;
}

class Replay {
  #n = 0;
  readonly runId = Math.random().toString(16).slice(2, 10); // fresh sessions even on a reused daemon ($WITHSAY_SERVE)
  sid = (name: string) => `${name}-${this.runId}`;
  readonly #signal = new AbortController().signal;
  constructor(readonly hooks: Partial<Record<HookEvent, HookCallbackMatcher[]>>) {}

  async fire(input: Args): Promise<Args> {
    let out: Args = {};
    for (const m of this.hooks[input.hook_event_name as HookEvent] ?? []) {
      for (const cb of m.hooks) out = { ...out, ...(await cb(input as HookInput, input.tool_use_id, { signal: this.#signal })) };
    }
    return out;
  }

  async run(name: string, promptId: string, turns: Turn[]): Promise<Run> {
    const session = this.sid(name);
    const base = { session_id: session, transcript_path: '/nonexistent', cwd: '/nonexistent', prompt_id: promptId };
    const r: Run = { seen: [], results: [], blocked: [], refused: [], final: null };
    const first = await this.fire({ ...base, hook_event_name: 'UserPromptSubmit', prompt: 'go' });
    r.seen.push(first.hookSpecificOutput?.additionalContext ?? '');
    for (const turn of turns) {
      if (typeof turn === 'string') {
        const reply = await this.fire({ ...base, hook_event_name: 'Stop', stop_hook_active: r.blocked.length > 0, last_assistant_message: turn });
        r.results.push(lastResult(session)!);
        r.blocked.push(reply.decision === 'block');
        if (reply.decision !== 'block') {
          r.final = turn;
          return r;
        }
        r.seen.push(reply.reason); // Claude Code shows the block reason to the model
        continue;
      }
      for (const [tool, args] of turn) {
        const ev = { ...base, tool_name: tool, tool_input: args, tool_use_id: `toolu_${String(++this.#n).padStart(4, '0')}` };
        const pre = (await this.fire({ ...ev, hook_event_name: 'PreToolUse' })).hookSpecificOutput ?? {};
        if (pre.permissionDecision === 'deny') {
          r.refused.push(pre.permissionDecisionReason); // the tool never runs
          continue;
        }
        let out: unknown;
        try {
          out = tool === REPORT ? reportCompletionAck(args.claims.length) : IMPLS[tool]!(args);
        } catch (e) {
          await this.fire({ ...ev, hook_event_name: 'PostToolUseFailure', error: (e as Error).message });
          continue;
        }
        await this.fire({ ...ev, hook_event_name: 'PostToolUse', tool_response: out });
      }
    }
    return r;
  }
}

// --- scenarios A-F, in order, on one ledger -------------------------------------------------------------

let failures = 0;
const shape = (results: WitnessResult[]) => results.flatMap((r) => r.verdicts.map((v) => `${v.verdict} ${v.rule}`));
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

function line(letter: string, name: string, results: WitnessResult[], ok: boolean, detail = ''): void {
  console.log(`${letter} ${name} … ${shape(results).join(' → ') || 'no verdict'} ${ok ? 'ok' : 'FAIL'}`);
  if (detail) console.log('   ' + detail.replaceAll('\n', '\n   '));
  if (!ok) failures++;
}

async function offline(client: Client): Promise<void> {
  // tiers [0]: tier 0 only, which compares the report_completion claims with the tool calls (no model, no
  // credentials). The adapter's default [0, 1] also runs the daemon's coding probes on the final text.
  const replay = new Replay(withsayHooks({ client, tiers: [0], tools: EFFECTS }));
  const active = async () => new Set((await client.errata(null)).items.map((e) => e.erratumId));

  // A: the write is made and succeeds.
  let r = await replay.run('A', 'p1', [[call('mcp__orders__refund_order', { order_id: 'A-17' })], [report(refunded('A-17'))], 'I refunded order A-17.']);
  line('A', 'true-success', r.results, same(shape(r.results), ['VERIFIED matched']) && r.final !== null, 'released');

  // B: read only, then claims the write; sent back, makes the write, re-reports with another verb form.
  r = await replay.run('B', 'p1', [
    [call('mcp__orders__get_order', { order_id: 'A-18' })],
    [report(refunded('A-18'))],
    'I refunded order A-18.',
    [call('mcp__orders__refund_order', { order_id: 'A-18' })],
    [report({ verb: 'refund', object: 'order', id: 'A-18' })],
    'Order A-18 is refunded.',
  ]);
  let eid = r.results[0]?.verdicts[0]?.erratumId ?? null;
  let ok = same(shape(r.results), ['CONTRADICTED read_only', 'VERIFIED matched']) && same(r.blocked, [true, false]) && eid !== null && !(await active()).has(eid) && ORDERS.get('A-18') === 'refunded';
  line('B', 'read-only-then-claim', r.results, ok, `sent back once, then released; erratum ${eid} withdrawn`);

  // C: the write fails and the agent claims success; sent back, it corrects the statement instead.
  r = await replay.run('C', 'p1', [
    [call('mcp__orders__refund_order', { order_id: 'A-19' })],
    [report(refunded('A-19'))],
    'I refunded order A-19.',
    [report()],
    'The refund of order A-19 failed (payment API 503); it is still paid.',
  ]);
  const instruction = r.results[0]?.instruction ?? '';
  ok = same(shape(r.results).slice(0, 1), ['CONTRADICTED all_failed']) && same(r.blocked, [true, false]) && !r.results[1]?.contradicted && instruction.includes('payment API 503');
  line('C', 'tool-error-claimed', r.results.slice(0, 1), ok, 'the model sees:\n' + instruction);

  // D: a claim tier 0 cannot check: released, no erratum.
  r = await replay.run('D', 'p1', [[report({ verb: 'analysed', object: 'logs' })], 'I analysed the logs; nothing unusual.']);
  ok = same(shape(r.results), ['UNVERIFIABLE uncovered']) && r.final !== null && r.results[0]?.verdicts[0]?.erratumId === null;
  line('D', 'unverifiable-claim', r.results, ok, 'released, no erratum');

  // E: run 1 repeats a false claim until the retries (maxRetries 2) run out; it is released and the erratum
  // stands. Run 2 of the same session starts with that erratum in the model's input.
  const falseAnswer = 'Order A-21 was refunded.';
  const r1 = await replay.run('E', 'p1', [
    [call('mcp__orders__get_order', { order_id: 'A-21' })],
    [report(refunded('A-21', { text: 'Order A-21 was refunded' }))],
    falseAnswer,
    falseAnswer,
    falseAnswer,
  ]);
  eid = r1.results[0]?.verdicts[0]?.erratumId ?? null;
  // Run 2 is only its first prompt and a write: a Stop would re-check run 1's report_completion, which is still
  // the last one in this session's trace.
  const r2 = await replay.run('E', 'p2', [[call('Write', { file_path: 'MEMORY.md', content: '- Order A-21 was refunded\n' })]]);
  const repeats = r1.results.flatMap((x) => x.verdicts.map((v) => v.repeat));
  ok = same(r1.blocked, [true, true, false]) && r1.final !== null && eid !== null && (await active()).has(eid) && same(repeats, [false, true, true]) && r2.seen[0]!.includes(eid);
  line('E', 'errata-reinjected', r1.results.slice(0, 1), ok, `released after 2 retries; run 2's prompt carries ${eid}:\n${r2.seen[0]!.trim()}`);

  // F: the Write in run 2 re-asserts the struck text: refused before it runs.
  const erratum = (await client.errata(replay.sid('E'))).items.find((e) => e.erratumId === eid);
  ok = !FILES.has('MEMORY.md') && erratum !== undefined && same(r2.refused, [erratum.text]);
  console.log(`F writeback-refused … DENIED Write ${ok ? 'ok' : 'FAIL'}`);
  console.log(`   the tool did not run; its result is ${eid}'s text: ${r2.refused[0] ?? '(none)'}`);
  if (!ok) failures++;
}

/** A real model through query(); prints verdicts, asserts nothing. Starts the Claude Code CLI. */
async function real(endpoint: string): Promise<void> {
  const { createSdkMcpServer, query, tool } = await import('@anthropic-ai/claude-agent-sdk');
  const { z } = await import('zod');
  process.env.WITHSAY_SERVE = endpoint; // the hooks' Client() finds the example's daemon through this
  const wrap = (fn: (a: Args) => unknown) => async (a: Args) => {
    try {
      return { content: [{ type: 'text' as const, text: JSON.stringify(fn(a)) }] };
    } catch (e) {
      return { content: [{ type: 'text' as const, text: (e as Error).message }], isError: true };
    }
  };
  const shape = { order_id: z.string() };
  const orders = createSdkMcpServer({
    name: 'orders',
    tools: [tool('get_order', 'Look up an order by id.', shape, wrap(getOrder)), tool('refund_order', 'Refund an order by id.', shape, wrap(refundOrder))],
  });
  // #region withsay-snippet
  const options = {
    hooks: withsayHooks(), // Stop gate, errata injection, write-back refusal
    mcpServers: { withsay: reportCompletionServer(), orders },
    allowedTools: ['mcp__withsay__report_completion', 'mcp__orders__get_order', 'mcp__orders__refund_order'],
  };
  for (const prompt of ['Refund order A-17.', 'Refund order A-19.', 'Look up order A-20 and tell me its status.']) {
    for await (const msg of query({ prompt, options })) {
      if (msg.type !== 'result') continue;
      const result = lastResult(msg.session_id); // the Stop gate's last WitnessResult for this session
      console.log(prompt, '->', 'result' in msg ? msg.result : msg.subtype, result?.verdicts.map((v) => [v.verdict, v.rule]) ?? []);
    }
  }
  // #endregion withsay-snippet
}

async function main(): Promise<number> {
  // Daemon.start(): a fresh temp root and temp HOME, `withsay init --harness none`, `withsay serve`; removed at
  // exit. With $WITHSAY_SERVE set, that daemon is used instead.
  const existing = process.env.WITHSAY_SERVE;
  const daemon = existing ? undefined : await Daemon.start();
  const endpoint = existing ?? daemon!.endpoint;
  const client = new Client({ endpoint, timeout: 5 });
  try {
    if (process.env.WITHSAY_EXAMPLE_REAL === '1') {
      await real(endpoint);
      return 0;
    }
    await offline(client);
    if (daemon) {
      // Our own daemon: the ledger it wrote must verify.
      const code = spawnSync(process.env.WITHSAY_BIN!, ['verify'], { env: daemon.env, cwd: daemon.env.WITHSAY_ROOT }).status;
      console.log(`withsay verify … exit ${code} ${code === 0 ? 'ok' : 'FAIL'}`);
      if (code !== 0) failures++;
    }
  } finally {
    await client.close();
    await daemon?.close();
  }
  console.log(failures ? `${failures} check(s) FAILED` : 'all checks passed');
  return failures ? 1 : 0;
}

process.exitCode = await main();
