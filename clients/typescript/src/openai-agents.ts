/**
 * withsay adapter for the OpenAI Agents SDK (frameworks.md §8.4).
 *
 *   const agent = new Agent({ name: 'ops', instructions: withErrata(BASE), tools: [refund, reportCompletion] });
 *   const result = await runVerified(agent, 'Refund order A-17', { session: new MemorySession({ sessionId: 'user-42' }) });
 *
 * `runVerified` adds the withsay output guardrail (run-level on its own Runner; on a Runner you pass, to a clone of
 * the starting agent, so give handoff targets `withsayGuardrail()` yourself) and, on a contradiction, re-runs with the
 * instruction as the next user message on the same local session, at most `maxRetries` times. Outside `runVerified`
 * the guardrail trips on every contradiction and the loop is yours; pass the same `session` label to it and to
 * `withErrata` (and `resumed: true` if it has earlier history); without a label the trace is pooled and partial.
 *
 * `runProtected` is the opt-in form for actions (§20.2): the host names them as `Intent`s and shows only
 * `decision.text`; an unauthorised target is refused before the tool runs. Its limits are on the function.
 *
 * Tool errors: the SDK replaces a throwing tool's error with a fixed sentinel string. The trace still marks that call
 * as failed, but only `tool({ errorFunction: toolError })` records the real message. A custom errorFunction must keep
 * the `ERROR:` prefix, or failed calls look successful.
 *
 * Checked against @openai/agents 0.23.2 (offline, `@openai/agents/testing` ScriptedModel), see TESTED_WITH:
 * - The trace comes from the guardrail's `details.output` (this run's `function_call` / `function_call_result` items,
 *   paired by `callId`; a result's `output` is `{type: 'text', text}` with objects JSON-encoded); the recorder
 *   accumulates it across runs of the session. No runner hooks are needed.
 * - `tool({ parameters: <plain JSON schema>, strict: false })` works without zod (reportCompletion).
 * - Agent `outputGuardrails` take plain `{name, execute}` objects (the runner wraps them itself).
 * - A throw inside a guardrail arrives wrapped in `GuardrailExecutionError` (`.error`); runVerified unwraps a
 *   `WithsayError` so `strict` raises it as is. A throw inside dynamic `instructions` propagates unwrapped.
 * - `AsyncLocalStorage` (the state runVerified binds) is visible in instructions, tools and guardrails.
 * - After a tripwire the session keeps the tool calls and drops the rejected answer; `getSessionId()` is the label.
 * Unsupported (untested): streaming (`stream: true`) and structured `outputType` agents.
 */
import { AsyncLocalStorage } from 'node:async_hooks';
import { randomUUID } from 'node:crypto';
import type { Agent, AgentInputItem, CallModelInputFilter, FunctionTool, OutputGuardrail, RunContext, Runner, RunResult, Session } from '@openai/agents';
import {
  Client,
  failOpen,
  stopOnIncomplete,
  REPORT_COMPLETION_DESCRIPTION,
  REPORT_COMPLETION_NAME,
  REPORT_COMPLETION_SCHEMA,
  reportCompletionAck,
  TraceRecorder,
  WithsayContradicted,
  WithsayError,
  WithsayIncomplete,
  WitnessResult,
} from './index.js';
import { decide, MIN_EVIDENCE, type Contracts, type Decision, type DecisionReason, type Intent, type Item } from './protected.js';
import { Sessions } from './sessions.js';
import { checkMode, gateResult, injectedText, scrub, type WithheldMode } from './withheld.js';

const sdk = await import('@openai/agents').catch((e: unknown): never => {
  throw new Error('withsay/openai-agents needs the optional peer dependency @openai/agents: npm install @openai/agents', { cause: e });
});

export const TESTED_WITH = '@openai/agents 0.23.2';
export const CAPABILITIES = Object.freeze(['send_back', 'errata_inject'] as const);
export const HARNESS = 'openai-agents';
/** What the SDK's default tool error handler returns instead of the error. */
export const SDK_TOOL_ERROR = 'An error occurred while running the tool.';

export interface Options {
  client?: Client;
  /** withsay session label for use outside runVerified (default `"default"`); runVerified uses the session's id. */
  session?: string;
  tiers?: readonly number[];
  maxRetries?: number;
  onExhausted?: 'allow' | 'raise';
  strict?: boolean;
  /**
   * `stop` holds an answer whose guard was cut or unavailable (`unresolved` not empty): under `runVerified` it is
   * sent back like a contradicted one, then `WithsayIncomplete` is thrown; elsewhere the guardrail trips. Default `proceed`, or `stop` when the daemon reports `profile: strict`; an explicit value wins. A streamed answer has already left when the check returns: nothing here buffers it.
   */
  onIncomplete?: 'proceed' | 'stop';
  errataScope?: 'session' | 'all';
  tools?: Contracts;
  /** Verdicts below this evidence level are not `VERIFIED` (see `WitnessParams.minEvidence`). */
  minEvidence?: 'E1' | 'E2' | 'E3' | 'E4';
  /** Outside runVerified: the session has history from before withsay was attached (the trace is partial). */
  resumed?: boolean;
  /** `block` (also the default) sends an answer that repeats withheld content back; `report` and `off` do not (`off` also drops the notices). */
  withheld?: WithheldMode | null;
  /** Under `runVerified` with no Runner of yours: replace withheld spans in each model call's input. On your own Runner, pass `withholdInput(opts)` as its `callModelInputFilter`. Default false. */
  withholdContext?: boolean;
}

interface State {
  client: Client;
  session: string;
  tiers: readonly number[];
  tools: Contracts | undefined;
  minEvidence: Options['minEvidence'];
  /** Held for the whole run of runVerified; unset outside it, where each check looks its session up. */
  recorder?: TraceRecorder;
  /** runProtected's own: the witness result of the current attempt. */
  run?: Run;
  strict: boolean;
  withheld: WithheldMode | null | undefined;
  errataScope: 'session' | 'all';
  onExhausted: 'allow' | 'raise';
  onIncomplete: 'proceed' | 'stop' | undefined;
  turn: string | null;
  /** Last attempt of runVerified: the guardrail releases unless onExhausted is "raise". */
  final: boolean;
  /** This attempt was already witnessed (an agent-level and the run-level guardrail may both run). */
  gated: boolean;
}

const bound = new AsyncLocalStorage<State>();
/** A protected run: a recorder of its own, and no result that an earlier run left behind. */
interface Run {
  recorder: TraceRecorder;
  last: WitnessResult | null;
}

const recorders = new Sessions<TraceRecorder>(); // per session label, accumulated across runs in this process
const results = new Sessions<WitnessResult>();
const held = new WeakSet<WitnessResult>(); // results made from an incomplete check, not a contradiction

/** `inRun`: runVerified checks the session's history itself. Elsewhere, after an eviction, calls may be missing. */
const recorderFor = (session: string, inRun = false): TraceRecorder => {
  let r = recorders.get(session);
  if (!r) {
    r = new TraceRecorder();
    if (!inRun && recorders.evicted) r.markPartial();
    recorders.set(session, r);
  }
  return r;
};

/** Forgets a session's recorder and last result. */
export function closeSession(session: string): void {
  recorders.delete(session);
  results.delete(session);
}

export function clearSessions(): void {
  recorders.clear();
  results.clear();
}

/** The most recent gate result for a session label (the session's `getSessionId()` under runVerified). */
export function lastResult(session: string): WitnessResult | undefined {
  return results.get(session);
}

/** `tool({ errorFunction: toolError })`: the model and the trace see the real error. */
export const toolError = (_ctx: unknown, err: unknown): string => `ERROR: ${err instanceof Error ? err.message : String(err)}`;

function state(opts: Options): State {
  if (opts.errataScope !== undefined && !['session', 'all'].includes(opts.errataScope)) throw new Error('withsay: errataScope must be "session" or "all"');
  checkMode(opts.withheld);
  if (opts.onExhausted !== undefined && !['allow', 'raise'].includes(opts.onExhausted)) throw new Error('withsay: onExhausted must be "allow" or "raise"');
  if (opts.onIncomplete !== undefined && !['proceed', 'stop'].includes(opts.onIncomplete)) throw new Error('withsay: onIncomplete must be "proceed" or "stop"');
  if (opts.minEvidence !== undefined && !['E1', 'E2', 'E3', 'E4'].includes(opts.minEvidence)) throw new Error('withsay: minEvidence must be "E1", "E2", "E3" or "E4"');
  // Earlier calls unseen, or every unlabelled conversation pooled in one trace: never claim full coverage.
  if (opts.resumed || opts.session === undefined) recorderFor(opts.session ?? 'default').markPartial();
  return {
    client: opts.client ?? new Client(),
    session: opts.session ?? 'default',
    tiers: opts.tiers ?? [0],
    tools: opts.tools,
    minEvidence: opts.minEvidence,
    strict: opts.strict ?? false,
    withheld: opts.withheld,
    errataScope: opts.errataScope ?? 'session',
    onExhausted: opts.onExhausted ?? 'allow',
    onIncomplete: opts.onIncomplete,
    turn: null,
    final: false,
    gated: false,
  };
}

/** Appends one run's generated items to the recorder. */
function record(rec: TraceRecorder, items: readonly unknown[]): void {
  for (const raw of items) {
    const i = raw as Record<string, any>;
    if (i.type === 'function_call') {
      rec.start(i.callId, i.name, i.arguments);
    } else if (i.type === 'function_call_result') {
      const text = typeof i.output === 'string' ? i.output : i.output?.type === 'text' ? i.output.text : undefined;
      const failed = typeof text === 'string' && (text.startsWith('ERROR:') || text === SDK_TOOL_ERROR);
      rec.end(i.callId, failed ? { error: text } : { result: text ?? i.output });
    } else if (typeof i.type === 'string' && i.type.endsWith('_call')) {
      rec.markPartial(); // hosted, computer and shell calls are not traced
    }
  }
}

const PASS = { tripwireTriggered: false, outputInfo: null };

async function gate(st: State, output: unknown, items: readonly unknown[]): Promise<{ tripwireTriggered: boolean; outputInfo: unknown }> {
  if (st.gated) return PASS;
  st.gated = true; // set before the first await: sibling guardrails of this attempt then pass
  const rec = (st.recorder ??= recorderFor(st.session, bound.getStore() === st));
  record(rec, items);
  let raw: WitnessResult;
  let result: WitnessResult;
  try {
    raw = await st.client.witness({
      text: typeof output === 'string' ? output : JSON.stringify(output),
      trace: rec.snapshot(),
      tools: st.tools,
      harness: HARNESS,
      session: st.session,
      turn: st.turn,
      tiers: st.tiers,
      minEvidence: st.minEvidence,
    });
    if (st.run) st.run.last = raw;
    result = gateResult(raw, st.withheld); // `outputInfo` carries it: runVerified sends its `instruction` back
    if (result.instruction === null && raw.unresolved.length > 0 && (await stopOnIncomplete(st.client, st.onIncomplete))) {
      // A held answer: `held` is how runVerified tells it from a contradiction.
      result = new WitnessResult({ ...raw.toDict(), instruction: `the check of this answer was cut or unavailable: ${raw.unresolved.join('; ')}; it is held until the check completes` });
      held.add(result);
    }
  } catch (e) {
    failOpen(e, st.strict);
    return PASS;
  }
  results.set(st.session, raw);
  return { tripwireTriggered: result.instruction !== null && (!st.final || st.onExhausted === 'raise' || held.has(result)), outputInfo: result };
}

/**
 * Output guardrail (a plain `{name, execute}`, never `defineOutputGuardrail`) that witnesses the final answer; its
 * `outputInfo` is the WitnessResult. Under runVerified the run's options apply, otherwise these.
 */
export function withsayGuardrail(opts: Options = {}): OutputGuardrail<any, any> {
  const own = state(opts);
  return {
    name: 'withsay',
    execute: ({ agentOutput, details }) => gate(bound.getStore() ?? { ...own }, agentOutput, details?.output ?? []),
  };
}

type Instructions = (runContext: RunContext<any>, agent: Agent<any, any>) => string | Promise<string>;

/** Dynamic `instructions`: the base prompt plus the active errata, fetched before every model call. */
export function withErrata(instructions: string | Instructions, opts: Options = {}): (runContext: RunContext<any>, agent: Agent<any, any>) => Promise<string> {
  const own = state(opts);
  return async (runContext, agent) => {
    const base = typeof instructions === 'function' ? await instructions(runContext, agent) : instructions;
    const st = bound.getStore() ?? own;
    try {
      const errata = await st.client.errata(st.errataScope === 'session' ? st.session : null);
      const text = injectedText(errata, st.withheld);
      return text ? `${base}\n\n${text}` : base;
    } catch (e) {
      failOpen(e, st.strict);
      return base;
    }
  };
}

/** The text slots of one input item: a string or `text` parts of `content`, and a string or `{type: 'text', text}` `output`. */
function slots(item: any, texts: string[], sets: ((v: string) => void)[]): void {
  for (const key of ['content', 'output']) {
    const v = item[key];
    if (typeof v === 'string') {
      texts.push(v);
      sets.push((x) => (item[key] = x));
    } else if (Array.isArray(v)) {
      for (const p of v) if (p !== null && typeof p === 'object' && typeof p.text === 'string') (texts.push(p.text), sets.push((x) => (p.text = x)));
    } else if (v !== null && typeof v === 'object' && typeof v.text === 'string') {
      texts.push(v.text);
      sets.push((x) => (v.text = x));
    }
  }
}

/**
 * `callModelInputFilter` that replaces withheld spans in the input items of each model call (not in `instructions`).
 * `runVerified` installs it on its own Runner when `withholdContext` is set; with your own Runner pass it there.
 */
export function withholdInput(opts: Options = {}): CallModelInputFilter {
  const own = state(opts);
  return async ({ modelData }) => {
    const st = bound.getStore() ?? own;
    try {
      const input = structuredClone(modelData.input);
      const texts: string[] = [];
      const sets: ((v: string) => void)[] = [];
      for (const item of input) slots(item, texts, sets);
      (await scrub(st.client, texts, st.session, 'context')).forEach((v, i) => sets[i]!(v));
      return { ...modelData, input };
    } catch (e) {
      failOpen(e, st.strict);
      return modelData;
    }
  };
}

/** The `report_completion` tool. It only acknowledges: the guardrail reads its arguments from the trace. */
export const reportCompletion = sdk.tool({
  name: REPORT_COMPLETION_NAME,
  description: REPORT_COMPLETION_DESCRIPTION,
  parameters: structuredClone(REPORT_COMPLETION_SCHEMA) as any,
  strict: false, // optional properties (id, count, ...) are not allowed in strict mode
  execute: async (args: unknown) => {
    const claims = (args as { claims?: unknown } | null)?.claims;
    return reportCompletionAck(Array.isArray(claims) ? claims.length : 0);
  },
});

const RUN_GUARD = withsayGuardrail(); // reads the state runVerified binds

/** The loop of runVerified; `run` is runProtected's private recorder and result. */
async function verified(
  agent: Agent<any, any>,
  input: string | AgentInputItem[],
  opts: Omit<Options, 'session'> & { session?: Session; runner?: Runner; context?: unknown; maxTurns?: number },
  run?: Run,
): Promise<RunResult<any, any>> {
  if (opts.withholdContext && opts.runner) throw new Error('withsay: withholdContext cannot be applied to a Runner you pass; set callModelInputFilter: withholdInput(opts) on it and leave withholdContext off');
  const session = opts.session ?? new sdk.MemorySession();
  const st = state({ ...opts, session: await session.getSessionId() });
  st.turn = randomUUID();
  if (run) {
    st.run = run; // its recorder starts empty: earlier turns cannot satisfy this run, nor make its trace partial
    st.recorder = run.recorder;
  } else {
    // Hold the session's recorder, so an eviction cannot swap it mid-run. None yet: the first check makes it, so a run
    // that stops before then leaves the next one to see history it has no calls for.
    st.recorder = recorders.get(st.session);
    if (!st.recorder && (await session.getItems(1)).length > 0) (st.recorder = recorderFor(st.session, true)).markPartial(); // earlier history
  }
  const runner = opts.runner ?? new sdk.Runner({ outputGuardrails: [RUN_GUARD], ...(opts.withholdContext ? { callModelInputFilter: withholdInput({ ...opts, session: st.session }) } : {}) });
  const start = opts.runner ? agent.clone({ outputGuardrails: [...agent.outputGuardrails, RUN_GUARD] }) : agent;
  const runOpts: Record<string, unknown> = { session };
  if (opts.context !== undefined) runOpts.context = opts.context;
  if (opts.maxTurns !== undefined) runOpts.maxTurns = opts.maxTurns;
  const maxRetries = opts.maxRetries ?? 2;
  return bound.run(st, async () => {
    for (let attempt = 0; ; attempt++) {
      st.final = attempt >= maxRetries;
      st.gated = false;
      if (run) run.last = null;
      try {
        return await runner.run(start, input, runOpts);
      } catch (e) {
        if (e instanceof sdk.GuardrailExecutionError && e.error instanceof WithsayError) throw e.error;
        const info = e instanceof sdk.OutputGuardrailTripwireTriggered ? e.result.output.outputInfo : undefined;
        if (!(info instanceof WitnessResult) || info.instruction === null) {
          (st.recorder ?? recorderFor(st.session)).markPartial(); // the guardrail never saw this run's tool calls
          throw e;
        }
        if (st.final) throw held.has(info) ? new WithsayIncomplete(info.unresolved.join('; ')) : new WithsayContradicted(info);
        input = info.instruction; // the session already holds this attempt's tool calls
      }
    }
  });
}

/**
 * `runner.run` with the withsay gate and a bounded send-back loop (§7.3). `session` must be a local Session (a
 * MemorySession is created when omitted). On exhaustion the last answer is released (`onExhausted: "allow"`, the
 * erratum stays active) or WithsayContradicted is thrown (`"raise"`). The last result is `lastResult(sessionId)`.
 */
export async function runVerified(
  agent: Agent<any, any>,
  input: string | AgentInputItem[],
  opts: Omit<Options, 'session'> & { session?: Session; runner?: Runner; context?: unknown; maxTurns?: number } = {},
): Promise<RunResult<any, any>> {
  return verified(agent, input, opts);
}

export interface ProtectedOptions {
  /** The actions the host authorised: one item each in the decision. */
  intents: readonly Intent[];
  /** Tool contracts by tool name. A `write` one needs `id_arg` and `done`, and so does every intent's tool. */
  contracts: Contracts;
  /** The delivered text, from the items. Only called when every item succeeded. */
  render: (items: readonly Item[]) => string;
  fallback?: string;
  client?: Client;
  session?: Session;
  maxRetries?: number;
  runner?: Runner;
  context?: unknown;
  maxTurns?: number;
}

const REFUSED = 'ERROR: withsay: this target is not authorised for the operation'; // `ERROR:` marks the call failed

/** `agent` with every contracted write tool refusing a target no intent names, before the tool runs. */
function guarded(agent: Agent<any, any>, opts: ProtectedOptions, refused: [string, string][]): Agent<any, any> {
  const { intents, contracts } = opts;
  const writes = new Map<string, string>(); // tool name → id_arg
  for (const [name, c] of Object.entries(contracts)) {
    const effect = typeof c === 'string' ? c : c?.effect;
    if (effect !== 'read' && effect !== 'write' && effect !== 'unknown') throw new Error(`withsay: contract of ${name}: effect must be "read", "write" or "unknown"`);
    if (effect !== 'write') continue;
    if (typeof c !== 'object' || !c.id_arg || !c.done) throw new Error(`withsay: contract of ${name}: a write contract needs id_arg and done`);
    writes.set(name, c.id_arg);
  }
  if (intents.length === 0) throw new Error('withsay: runProtected needs at least one intent');
  for (const { tool } of intents) {
    const c = Object.hasOwn(contracts, tool) ? contracts[tool] : undefined;
    if (typeof c !== 'object' || !c.id_arg || !c.done) throw new Error(`withsay: intent tool ${tool} needs a contract with id_arg and done`);
  }
  if (agent.handoffs.length > 0) throw new Error('withsay: runProtected does not cover handoff agents yet');
  const local = new Set(agent.tools.filter((t) => t.type === 'function').map((t) => t.name));
  const remote = [...writes.keys()].filter((n) => !local.has(n));
  if (agent.mcpServers.length > 0 && remote.length > 0) throw new Error(`withsay: runProtected cannot guard an MCP tool: ${remote.join(', ')}`);

  const tools = agent.tools.map((t) => {
    const idArg = t.type === 'function' ? writes.get(t.name) : undefined;
    if (idArg === undefined) return t;
    const original = t as FunctionTool<any, any, any>;
    const targets = new Set(intents.filter((i) => i.tool === t.name).map((i) => i.target));
    const invoke: typeof original.invoke = async (runContext, input, details) => {
      let value: unknown;
      try {
        const args = JSON.parse(input);
        if (args !== null && typeof args === 'object' && !Array.isArray(args) && Object.hasOwn(args, idArg)) value = args[idArg];
      } catch {
        value = undefined;
      }
      if (typeof value === 'string' && targets.has(value)) return original.invoke(runContext, input, details);
      refused.push([original.name, JSON.stringify(value) ?? 'undefined']);
      return REFUSED;
    };
    return { ...original, invoke };
  });
  return agent.clone({ tools });
}

/**
 * Runs `agent` and decides what the host may show (frameworks.md §20.2): `decision.text` is `render(items)` only when
 * every intent's action is confirmed, else `fallback`. Never show the model's own text (`decision.candidate`).
 * The check is strict: an unreachable or older daemon holds, and the model is not run. Not covered: write tools
 * without a contract, hosted tools, handoffs, streaming and durable idempotency; an action done in an earlier run must
 * be done again or confirmed by the host.
 */
export async function runProtected(agent: Agent<any, any>, input: string | AgentInputItem[], opts: ProtectedOptions): Promise<Decision> {
  const refused: [string, string][] = [];
  const safe = guarded(agent, opts, refused);
  const run: Run = { recorder: new TraceRecorder(), last: null };
  const judge = (result: WitnessResult | null, extra: { candidate?: string | null; exhausted?: boolean } = {}): Decision =>
    decide(opts.intents, opts.contracts, run.recorder.snapshot(), result, { render: opts.render, fallback: opts.fallback, refused, ...extra });
  const hold = (reason: DecisionReason): Decision => Object.freeze({ ...judge(null), reasons: Object.freeze([reason]) });

  const client = opts.client ?? new Client();
  let capabilities: unknown;
  try {
    capabilities = (await client.health()).capabilities;
  } catch (e) {
    if (e instanceof WithsayError) return hold('witness_unavailable');
    throw e;
  }
  const missing = ['tool_contracts', 'min_evidence', 'evidence_levels'].filter((c) => !(Array.isArray(capabilities) && capabilities.includes(c)));
  if (missing.length > 0) {
    process.emitWarning(`the daemon lacks ${missing.join(', ')}; the run is held`, { code: 'WITHSAY_CAPABILITY_MISSING' });
    return hold('capability_missing');
  }

  try {
    const { session, maxRetries, runner, context, maxTurns } = opts;
    const out = await verified(safe, input, { client, session, maxRetries, runner, context, maxTurns, tools: opts.contracts, strict: true, onExhausted: 'raise', onIncomplete: 'stop', minEvidence: MIN_EVIDENCE }, run);
    const final = out.interruptions?.length ? undefined : out.finalOutput;
    return judge(run.last, { candidate: final === undefined || final === null ? null : typeof final === 'string' ? final : JSON.stringify(final) });
  } catch (e) {
    if (e instanceof WithsayContradicted) return judge(e.result, { exhausted: true });
    if (e instanceof WithsayIncomplete) return hold('check_incomplete');
    if (e instanceof WithsayError) return hold('witness_unavailable');
    throw e;
  }
}
