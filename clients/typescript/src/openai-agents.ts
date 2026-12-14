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
 * An agent used as a tool (`asTool`) is recorded as pending and the trace as partial (frameworks.md §21.9): a claim
 * about delegated work is UNVERIFIABLE.
 *
 * Tool errors: the SDK replaces a throwing tool's error with a fixed sentinel string. The trace still marks that call
 * as failed, but only `tool({ errorFunction: toolError })` records the real message. A custom errorFunction must keep
 * the `ERROR:` prefix, or failed calls look successful.
 *
 * Calls with no reply (§21.3, `runProtected` with an option of that section): the SDK's own `timeoutMs` and a timeout
 * the tool throws into `toolError` make the item `unknown`. A timeout that the SDK's default error handler or a
 * custom one turns into text cannot be told from a rejection: it stays `rejected`.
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
import { isDeepStrictEqual } from 'node:util';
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
  type WitnessParams,
} from './index.js';
import {
  checkIntents,
  daemonContracts,
  daemonName,
  decide,
  dumpDecision,
  fetchReceipts,
  loadDecision,
  MIN_EVIDENCE,
  operationOf,
  POLICY,
  POLICY_2,
  usesOptions,
  withHold,
  type Contracts,
  type Decision,
  type DecisionReason,
  type Evidence,
  type Intent,
  type Item,
  type OperationStore,
} from './protected.js';
import { sessionKey, Sessions } from './sessions.js';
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
  /** Your partition of session labels in this process (§21.4): one label in two scopes is two sessions. */
  scope?: string | null;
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
  tools?: WitnessParams['tools'];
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
  /** `session` inside the scope: the key of its recorder and last result. */
  key: string;
  tiers: readonly number[];
  tools: WitnessParams['tools'];
  minEvidence: Options['minEvidence'];
  /** Held for the whole run of runVerified; unset outside it, where each check looks its session up. */
  recorder?: TraceRecorder;
  /** runProtected's own: the witness result of the current attempt. */
  run?: Run;
  /** runVerified: the starting agent's agents used as tools. */
  delegates?: ReadonlySet<string>;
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
  /** runVerified: ids of this attempt's own tool calls that started and have not ended. */
  running?: Set<string>;
}

const bound = new AsyncLocalStorage<State>();
/** A protected run: a recorder of its own, and no result that an earlier run left behind. */
/** Set while a guarded tool runs: what `toolError` calls when the tool threw a timeout. */
const calling = new AsyncLocalStorage<() => void>();

interface Run {
  recorder: TraceRecorder;
  last: WitnessResult | null;
  /** Call ids that got no reply (§21.3). */
  lost?: ReadonlySet<string>;
  /** Extra `witness` context: `evidence` and `operation` (§21.2). */
  context?: Pick<WitnessParams, 'evidence' | 'operation'>;
  /** True: release this result, do not send it back. */
  stand?: (result: WitnessResult) => boolean;
}

const recorders = new Sessions<TraceRecorder>(); // per session label, accumulated across runs in this process
const results = new Sessions<WitnessResult>();
const held = new WeakSet<WitnessResult>(); // results made from an incomplete check, not a contradiction

/** A label whose recorder was evicted starts partial: its calls are gone (§20.4). */
const recorderFor = (key: string): TraceRecorder => {
  let r = recorders.get(key);
  if (!r) {
    r = new TraceRecorder();
    if (recorders.dropped(key)) r.markPartial();
    recorders.set(key, r);
  }
  return r;
};

/** The label's recorder, made now if new: partial when the session has history it holds no calls of. */
async function sessionRecorder(key: string, session: Session): Promise<TraceRecorder> {
  const known = recorders.get(key);
  if (known) return known;
  const history = (await session.getItems(1)).length > 0;
  const made = recorderFor(key);
  if (history) made.markPartial(); // calls from before withsay was attached
  return made;
}

/** Forgets a session's recorder and last result. */
export function closeSession(session: string, scope?: string | null): void {
  recorders.delete(sessionKey(scope, session));
  results.delete(sessionKey(scope, session));
}

export function clearSessions(): void {
  recorders.clear();
  results.clear();
}

/** The most recent gate result for a session label (the session's `getSessionId()` under runVerified). */
export function lastResult(session: string, scope?: string | null): WitnessResult | undefined {
  return results.get(sessionKey(scope, session));
}

/** `tool({ errorFunction: toolError })`: the model and the trace see the real error. */
export const toolError = (_ctx: unknown, err: unknown): string => {
  if (err instanceof Error && /timeout|timedout/i.test(`${err.name} ${(err as NodeJS.ErrnoException).code ?? ''}`)) calling.getStore()?.();
  return `ERROR: ${err instanceof Error ? err.message : String(err)}`;
};

function state(opts: Options): State {
  if (opts.errataScope !== undefined && !['session', 'all'].includes(opts.errataScope)) throw new Error('withsay: errataScope must be "session" or "all"');
  checkMode(opts.withheld);
  if (opts.onExhausted !== undefined && !['allow', 'raise'].includes(opts.onExhausted)) throw new Error('withsay: onExhausted must be "allow" or "raise"');
  if (opts.onIncomplete !== undefined && !['proceed', 'stop'].includes(opts.onIncomplete)) throw new Error('withsay: onIncomplete must be "proceed" or "stop"');
  if (opts.minEvidence !== undefined && !['E1', 'E2', 'E3', 'E4'].includes(opts.minEvidence)) throw new Error('withsay: minEvidence must be "E1", "E2", "E3" or "E4"');
  // Earlier calls unseen, or every unlabelled conversation pooled in one trace: never claim full coverage.
  const key = sessionKey(opts.scope, opts.session ?? 'default');
  if (opts.resumed || opts.session === undefined) recorderFor(key).markPartial();
  return {
    client: opts.client ?? new Client(),
    session: opts.session ?? 'default',
    key,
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

/** Adds the names of the agents used as tools (`asTool` results, the only tools with `on`) by `agent` and its handoff targets. */
function delegations(agent: any, into: Set<string>, seen = new Set<unknown>()): Set<string> {
  if (!agent || seen.has(agent)) return into;
  seen.add(agent);
  for (const t of agent.tools ?? []) if ('on' in t) into.add(t.name);
  for (const h of agent.handoffs ?? []) delegations(h.agent ?? h, into, seen);
  return into;
}

/** Appends one run's generated items to the recorder. `delegates` are agents used as tools (frameworks.md §21.9). */
function record(rec: TraceRecorder, items: readonly unknown[], delegates: ReadonlySet<string>): void {
  for (const raw of items) {
    const i = raw as Record<string, any>;
    if (i.type === 'function_call') {
      rec.start(i.callId, i.name, i.arguments);
      if (delegates.has(i.name)) rec.markPartial(); // the nested agent's own calls are not in this trace
    } else if (i.type === 'function_call_result') {
      const text = typeof i.output === 'string' ? i.output : i.output?.type === 'text' ? i.output.text : undefined;
      const failed = typeof text === 'string' && (text.startsWith('ERROR:') || text === SDK_TOOL_ERROR);
      rec.end(i.callId, failed ? { error: text } : { result: text ?? i.output, pending: delegates.has(i.name) });
    } else if (typeof i.type === 'string' && i.type.endsWith('_call')) {
      rec.markPartial(); // hosted, computer and shell calls are not traced
    }
  }
}

const PASS = { tripwireTriggered: false, outputInfo: null };

/**
 * Whose output a run-level guardrail got (§21.9). `nested`: a call of this run is still running and these items do not
 * hold it, so they are from the agent it runs (`asTool`). `unsettled`: they hold it but no result for it, so in doubt.
 * @internal
 */
export function outputOf(running: Iterable<string> | undefined, items: readonly unknown[]): 'answer' | 'nested' | 'unsettled' {
  const made = new Set<unknown>();
  const done = new Set<unknown>();
  for (const i of items as Record<string, any>[]) {
    if (i.type === 'function_call') made.add(i.callId);
    else if (i.type === 'function_call_result') done.add(i.callId);
  }
  const open = [...(running ?? [])].filter((id) => !done.has(id));
  if (!open.length) return 'answer';
  return open.some((id) => made.has(id)) ? 'unsettled' : 'nested';
}

async function gate(st: State, agent: unknown, output: unknown, items: readonly unknown[]): Promise<{ tripwireTriggered: boolean; outputInfo: unknown }> {
  const whose = outputOf(st.running, items);
  if (whose === 'nested') return PASS; // not the answer: leave the attempt's check for it
  if (st.gated) return PASS;
  // Set before the first await: sibling guardrails of this attempt then pass. In doubt, check and use nothing up.
  if (whose === 'answer') st.gated = true;
  const rec = (st.recorder ??= recorderFor(st.key));
  if (st.turn !== null) rec.beginRun(st.turn); // under runVerified, which ends it
  record(rec, items, delegations(agent, new Set(st.delegates)));
  for (const id of st.run?.lost ?? []) rec.markAmbiguous(id);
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
      ...st.run?.context,
    });
    if (st.run) st.run.last = raw;
    result = gateResult(raw, st.withheld); // `outputInfo` carries it: runVerified sends its `instruction` back
    if (result.instruction === null && raw.unresolved.length > 0 && (await stopOnIncomplete(st.client, st.onIncomplete))) {
      // A held answer: `held` is how runVerified tells it from a contradiction.
      result = new WitnessResult({ ...raw.toDict(), instruction: `the check of this answer was cut or unavailable: ${raw.unresolved.join('; ')}; it is held until the check completes` });
      held.add(result);
    }
  } catch (e) {
    results.delete(st.key); // an earlier result must not be read as this answer's; before a strict throw
    failOpen(e, st.strict);
    return PASS;
  }
  results.set(st.key, raw);
  const trip = result.instruction !== null && (!st.final || st.onExhausted === 'raise' || held.has(result)) && !st.run?.stand?.(result);
  return { tripwireTriggered: trip, outputInfo: result };
}

/**
 * Output guardrail (a plain `{name, execute}`, never `defineOutputGuardrail`) that witnesses the final answer; its
 * `outputInfo` is the WitnessResult. Under runVerified the run's options apply, otherwise these.
 */
export function withsayGuardrail(opts: Options = {}): OutputGuardrail<any, any> {
  const own = state(opts);
  return {
    name: 'withsay',
    execute: ({ agent, agentOutput, details }) => gate(bound.getStore() ?? { ...own }, agent, agentOutput, details?.output ?? []),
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

const watched = new WeakSet<Runner>();
/** Tracks the running tool calls of the run bound to each call of `runner`; a nested agent has a Runner of its own. */
function watch(runner: Runner): void {
  if (watched.has(runner)) return;
  watched.add(runner);
  runner.on('agent_tool_start', (_context, _agent, _tool, { toolCall }: any) => void bound.getStore()?.running?.add(toolCall.callId));
  runner.on('agent_tool_end', (_context, _agent, _tool, _output, { toolCall }: any) => void bound.getStore()?.running?.delete(toolCall.callId));
}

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
  st.delegates = delegations(agent, new Set()); // the starting agent's: a handoff's final agent does not list them
  if (run) {
    st.run = run; // its recorder starts empty: earlier turns cannot satisfy this run, nor make its trace partial
    st.recorder = run.recorder;
  } else {
    // Hold the session's recorder, so an eviction cannot swap it mid-run. None yet: the first check makes it, so a run
    // that stops before then leaves the next one to see history it has no calls for.
    st.recorder = recorders.get(st.key);
    if (!st.recorder && (await session.getItems(1)).length > 0) (st.recorder = recorderFor(st.key)).markPartial(); // earlier history
  }
  const runner = opts.runner ?? new sdk.Runner({ outputGuardrails: [RUN_GUARD], ...(opts.withholdContext ? { callModelInputFilter: withholdInput({ ...opts, session: st.session }) } : {}) });
  const start = opts.runner ? agent.clone({ outputGuardrails: [...agent.outputGuardrails, RUN_GUARD] }) : agent;
  watch(runner);
  const runOpts: Record<string, unknown> = { session };
  if (opts.context !== undefined) runOpts.context = opts.context;
  if (opts.maxTurns !== undefined) runOpts.maxTurns = opts.maxTurns;
  const maxRetries = opts.maxRetries ?? 2;
  const mark = st.turn!;
  st.recorder?.beginRun(mark);
  try {
    return await bound.run(st, async () => {
      for (let attempt = 0; ; attempt++) {
        st.final = attempt >= maxRetries;
        st.gated = false;
        st.running = new Set();
        if (run) run.last = null;
        try {
          return await runner.run(start, input, runOpts);
        } catch (e) {
          if (e instanceof sdk.GuardrailExecutionError && e.error instanceof WithsayError) throw e.error;
          const info = e instanceof sdk.OutputGuardrailTripwireTriggered ? e.result.output.outputInfo : undefined;
          if (!(info instanceof WitnessResult) || info.instruction === null) {
            (st.recorder ?? recorderFor(st.key)).markPartial(); // the guardrail never saw this run's tool calls
            throw e;
          }
          if (st.final) throw held.has(info) ? new WithsayIncomplete(info.unresolved.join('; ')) : new WithsayContradicted(info);
          input = info.instruction; // the session already holds this attempt's tool calls
        }
      }
    });
  } finally {
    st.recorder?.endRun(mark); // the recorder may have been made by the first check
  }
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
  /** Tool contracts by tool name. A `write` one needs `id_arg` and `done`; every intent's tool needs a `write` one. */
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
  /** Your partition of session labels in this process (§21.4). */
  scope?: string | null;
  /** `receipt_required` delivers only when every verdict was recorded and signed for this run (§21.2). */
  evidence?: Evidence;
  /** `all`: every tool but `report_completion` must be declared `read` or `write` (§21.3). */
  classify?: 'declared' | 'all';
  /** Runs an operation id once: a finished one returns its stored decision, `replayed` (§21.3). */
  operations?: OperationStore;
  /** `high` requires `classify: 'all'`, `evidence: 'receipt_required'`, `operations` and `params` on every intent. */
  assurance?: 'standard' | 'high';
}

const REFUSED = 'ERROR: withsay: this target is not authorised for the operation'; // `ERROR:` marks the call failed
const REFUSED_PARAMS = 'ERROR: withsay: these arguments are not the approved ones for the operation';

/** Whether an object of this valid JSON names a key twice: parsers differ in which one wins. */
function duplicateKeys(json: string): boolean {
  const open: Set<string>[] = [];
  for (const [token, str, colon] of json.matchAll(/("[^"\\]*(?:\\.[^"\\]*)*")(\s*:)?|[{}]/g)) {
    if (token === '{') open.push(new Set());
    else if (token === '}') open.pop();
    else if (colon !== undefined) {
      const key = JSON.parse(str!) as string;
      if (open.at(-1)!.has(key)) return true;
      open.at(-1)!.add(key);
    }
  }
  return false;
}

interface Guarding {
  refused: [string, string][];
  mismatched: string[];
  /** Records the call ids that got no reply; absent when no option of §21.3 is used. */
  lost?: Set<string>;
}

/**
 * `tool` that runs only when `idArg` is a string naming one of `targets` and, where its intent has `params`, the other
 * arguments are those. `idempotencyArg` is set to the intent's operation id.
 */
function guard(tool: FunctionTool<any, any, any>, idArg: string, idempotencyArg: string | undefined, targets: ReadonlyMap<string, Intent>, g: Guarding): FunctionTool<any, any, any> {
  const invoke: typeof tool.invoke = async (runContext, input, details) => {
    let args: Record<string, unknown> | undefined;
    let value: unknown;
    try {
      const parsed = JSON.parse(input);
      if (parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed) && Object.hasOwn(parsed, idArg) && !duplicateKeys(input)) value = (args = parsed)![idArg];
    } catch {
      value = undefined;
    }
    const intent = typeof value === 'string' ? targets.get(value) : undefined;
    if (intent === undefined) {
      g.refused.push([tool.name, typeof value === 'string' ? value : (JSON.stringify(value) ?? 'null')]);
      return REFUSED;
    }
    if (intent.params !== null) {
      const given = Object.fromEntries(Object.entries(args!).filter(([k]) => k !== idArg && k !== idempotencyArg));
      if (!isDeepStrictEqual(given, intent.params)) {
        g.mismatched.push(tool.name);
        return REFUSED_PARAMS;
      }
    }
    if (idempotencyArg !== undefined) input = JSON.stringify({ ...args, [idempotencyArg]: intent.operationId });
    const callId = details?.toolCall?.callId;
    if (g.lost === undefined || callId === undefined) return tool.invoke(runContext, input, details);
    const note = () => g.lost!.add(callId);
    // The SDK's own `timeoutMs` aborts the signal with its `ToolTimeoutError`, whatever it then returns or throws.
    const signal = details?.signal;
    const aborted = () => signal!.reason?.name === 'ToolTimeoutError' && note();
    signal?.addEventListener('abort', aborted, { once: true });
    try {
      return await calling.run(note, () => tool.invoke(runContext, input, details));
    } finally {
      // Left listening when it fired: nothing more will. Removed otherwise, so a shared signal does not collect them.
      signal?.removeEventListener('abort', aborted);
    }
  };
  return { ...tool, invoke };
}

/** A clone of `agent` whose write tools are guarded; throws when a tool could get past the guard. */
function guardedAgent(agent: Agent<any, any>, intents: readonly Intent[], contracts: Contracts, guarding: Guarding): Agent<any, any> {
  for (const [name, c] of Object.entries(contracts)) {
    if (!['read', 'write', 'unknown'].includes(c.effect)) throw new Error(`withsay: contract of ${name}: effect must be "read", "write" or "unknown"`); // a typo would leave a write unguarded
  }
  if (agent.handoffs.length > 0) throw new Error('withsay: runProtected does not cover handoff agents yet');
  if (agent.mcpServers.length > 0) throw new Error('withsay: runProtected does not cover MCP servers yet: their tools cannot be guarded');
  if (agent.tools.some((t) => 'on' in t)) throw new Error('withsay: runProtected does not cover agents used as tools yet'); // only `asTool` results have `on`
  for (const t of agent.tools) {
    const short = daemonName(t.name); // the daemon would read its call as the contracted tool's, and it is not guarded as that tool
    if (t.type === 'function' && short !== t.name && Object.hasOwn(contracts, short)) throw new Error(`withsay: tool ${t.name} is ${short} to the daemon, which has a contract: rename one of them`);
  }
  const tools = [...agent.tools];
  for (const [name, c] of Object.entries(contracts)) {
    if (c.effect !== 'write') continue;
    const found = tools.flatMap((t, n) => (t.name === name ? [n] : []));
    const tool = tools[found[0] ?? -1];
    if (found.length !== 1 || tool?.type !== 'function') throw new Error(`withsay: write contract ${name} must name exactly one function tool of the agent`);
    tools[found[0]!] = guard(tool as FunctionTool<any, any, any>, c.id_arg!, c.idempotency_arg, new Map(intents.filter((i) => i.tool === name).map((i) => [i.target, i])), guarding);
  }
  return agent.clone({ tools });
}

/** Refuses the options of §21.2 and §21.3 that cannot hold, before anything runs. */
function checkOptions(agent: Agent<any, any>, intents: readonly Intent[], contracts: Contracts, opts: ProtectedOptions): void {
  const { evidence = 'observational', classify = 'declared', assurance = 'standard', operations } = opts;
  if (evidence !== 'observational' && evidence !== 'receipt_required') throw new Error('withsay: evidence must be "observational" or "receipt_required"');
  if (classify !== 'declared' && classify !== 'all') throw new Error('withsay: classify must be "declared" or "all"');
  if (assurance !== 'standard' && assurance !== 'high') throw new Error('withsay: assurance must be "standard" or "high"');
  if (assurance === 'high') {
    const needs = [
      classify !== 'all' && 'classify: "all"',
      evidence !== 'receipt_required' && 'evidence: "receipt_required"',
      operations === undefined && 'operations',
      !intents.every((i) => i.params !== null) && 'params on every intent',
    ].filter(Boolean);
    if (needs.length > 0) throw new Error(`withsay: assurance "high" needs ${needs.join(', ')}`);
  }
  if (classify === 'all') {
    const undeclared = agent.tools.map((t) => t.name).filter((n) => n !== REPORT_COMPLETION_NAME && !['read', 'write'].includes((Object.hasOwn(contracts, n) && contracts[n]!.effect) as string));
    if (undeclared.length > 0) throw new Error(`withsay: classify "all" needs effect "read" or "write" for every tool; not: ${undeclared.join(', ')}`);
  }
  if (operations !== undefined && new Set(intents.map((i) => i.operationId)).size !== intents.length) throw new Error('withsay: with an operation store every intent needs its own operationId');
}

/** Whether the run of these operations is over: nothing in it may still happen. */
const final = (d: Decision): boolean => d.status === 'deliver' || d.status === 'corrected' || (d.status === 'hold' && !d.items.some((i) => i.state === 'pending' || i.state === 'unknown'));

async function finishOperations(operations: OperationStore, intents: readonly Intent[], decision: Decision): Promise<void> {
  if (!final(decision)) return;
  const text = dumpDecision(decision);
  for (const i of intents) {
    try {
      await operations.finish(i.operationId, i.digest, text);
    } catch (e) {
      // The decision stands; the operation stays in flight, so it does not run again.
      process.emitWarning(`could not record operation ${JSON.stringify(i.operationId)} as done: ${(e as Error).message}`, { code: 'WITHSAY_OPERATION_STORE' });
    }
  }
}

/** Undefined when every operation is new and the run may start; else the decision to return without running. */
async function beginOperations(operations: OperationStore, intents: readonly Intent[], blocked: (reason: DecisionReason) => Decision): Promise<Decision | undefined> {
  const states: [Intent, string][] = [];
  for (const i of intents) states.push([i, await operations.begin(i.operationId, i.digest)]);
  const found = new Set(states.map(([, state]) => state));
  if (found.size === 1 && found.has('new')) return undefined;
  if (found.size === 1 && found.has('done')) {
    const stored = new Set<string | null>();
    for (const i of intents) stored.add(await operations.get(i.operationId));
    const [text] = stored;
    if (stored.size === 1 && typeof text === 'string') {
      const decision = loadDecision(text);
      const digests = (list: readonly Intent[]) => list.map((i) => i.digest).sort().join();
      if (digests(decision.items.map((i) => i.intent)) === digests(intents)) return decision;
    }
  }
  if (found.has('in_flight') && !found.has('conflict')) return Object.freeze({ ...blocked('operation_in_flight'), status: 'pending' });
  // Also a mix of done and new: the run would repeat what is done.
  const held = blocked('operation_conflict');
  await finishOperations(operations, states.filter(([, state]) => state === 'new').map(([i]) => i), held);
  return held;
}

/**
 * Runs `agent` and decides what the host may show (frameworks.md §20.2): `decision.text` is `render(items)` only when
 * every intent's action is confirmed, else `fallback`. Never show the model's own text (`decision.candidate`).
 * The check is strict: an unreachable or older daemon holds, and the model is not run. Handoffs, MCP servers and agents
 * used as tools are refused, and an agent with a hosted tool is held. Not covered: write tools without a contract
 * (treated as reads) and streaming; without `operations`, durable idempotency: an action done in an earlier run must be
 * done again or confirmed by the host.
 *
 * The options of §21.2 and §21.3 are each off by default. `evidence: 'receipt_required'` holds with `recording_failed`
 * when the check was not recorded; `reconcileEvidence` then settles it without running again. An intent's `params` and
 * a contract's `idempotency_arg` bind the write's arguments; `classify: 'all'` wants every tool declared; `operations`
 * runs an operation id once; a contract's `status` lets `resolvePending` settle a pending or lost write;
 * `assurance: 'high'` requires all of the first four.
 *
 * With any of these options, an answer is not sent back to the model while a write is neither proved nor known to have
 * failed: the decision holds it instead. Without them the send-back is `runVerified`'s, and a model told that a
 * timed-out write failed may write again.
 */
export async function runProtected(agent: Agent<any, any>, input: string | AgentInputItem[], opts: ProtectedOptions): Promise<Decision> {
  // Copies: a caller that changes them mid-run changes nothing.
  const intents = [...opts.intents];
  const contracts = structuredClone(opts.contracts);
  const { render, fallback, session, maxRetries, runner, context, maxTurns, scope } = opts;
  sessionKey(scope, ''); // refused before anything runs
  checkIntents(intents, contracts);
  checkOptions(agent, intents, contracts, opts);
  if (typeof input !== 'string' && !Array.isArray(input)) throw new Error('withsay: runProtected takes a string or a list of input items'); // a RunState resumes calls with the tools it was stopped with
  const { evidence = 'observational', classify = 'declared', assurance = 'standard', operations } = opts;
  const opted = evidence !== 'observational' || classify === 'all' || operations !== undefined || assurance === 'high' || usesOptions(intents, contracts);
  const policy = opted ? POLICY_2 : POLICY;
  const guarding: Guarding = { refused: [], mismatched: [], ...(opted && { lost: new Set<string>() }) };
  const safe = guardedAgent(agent, intents, contracts, guarding);
  const run: Run = { recorder: new TraceRecorder(), last: null, lost: guarding.lost };
  if (safe.tools.some((t) => t.type !== 'function')) run.recorder.markPartial(); // hosted tools run where the trace cannot see them
  let label: string | null = null;
  let startedAt: string | null = null;
  const judge = (result: WitnessResult | null, extra: { candidate?: string | null; exhausted?: boolean; receipts?: Record<string, any> | null } = {}): Decision => {
    const d = decide(intents, contracts, run.recorder.snapshot(), result, { render, fallback, refused: guarding.refused, evidence, startedAt, session: label, ...extra });
    return withHold(Object.freeze({ ...d, policy }), guarding.mismatched.length > 0 ? ['params_not_authorized'] : [], fallback);
  };
  /** A hold made before the model ran. */
  const blocked = (reason: DecisionReason): Decision => {
    const d = judge(null);
    const items = d.items.map((i): Item => Object.freeze({ ...i, state: 'not_attempted', reasons: Object.freeze([reason]) }));
    return Object.freeze({ ...d, reasons: Object.freeze([reason]), items: Object.freeze(items), trace: null, session: null, startedAt: null });
  };

  const client = opts.client ?? new Client();
  let have: unknown;
  try {
    have = (await client.health()).capabilities;
  } catch (e) {
    if (e instanceof WithsayError) return Object.freeze({ ...blocked('witness_unavailable'), retryAfterMs: e.retryAfterMs ?? null });
    throw e;
  }
  const capabilities = Array.isArray(have) ? (have as string[]) : [];
  const needed = ['tool_contracts', 'min_evidence', 'evidence_levels', ...(evidence === 'receipt_required' ? ['receipt_required'] : [])];
  const missing = needed.filter((c) => !capabilities.includes(c));
  if (missing.length > 0) {
    process.emitWarning(`the daemon lacks ${missing.join(', ')}; the run is held`, { code: 'WITHSAY_CAPABILITY_MISSING' });
    return blocked('capability_missing');
  }
  // Taken before the run writes to the session, so that its own items do not count as unrecorded history.
  const shared = session === undefined ? undefined : await sessionRecorder(sessionKey(scope, await session.getSessionId()), session);
  const used = session ?? new sdk.MemorySession();
  label = await used.getSessionId(); // what `witness` is sent
  startedAt = `${new Date().toISOString().slice(0, 19)}Z`; // whole seconds, as the daemon writes `recorded_at`
  if (evidence === 'receipt_required') run.context = { evidence, operation: operationOf(intents) };
  // A write neither proved nor known to have failed: asking the model to fix its answer invites it to write again, so
  // the result goes to `decide` as it is (§21.3).
  if (opted) run.stand = (result) => decide(intents, contracts, run.recorder.snapshot(), result, { render: () => '', refused: guarding.refused }).items.some((i) => i.state === 'pending' || i.state === 'unknown');
  if (operations !== undefined) {
    const stored = await beginOperations(operations, intents, blocked);
    if (stored !== undefined) return stored;
  }

  const settled = async (result: WitnessResult | null, extra: { candidate?: string | null; exhausted?: boolean; unresolved?: boolean; retryAfterMs?: number } = {}): Promise<Decision> => {
    const { unresolved = false, retryAfterMs = null, ...rest } = extra;
    const receipts = evidence === 'receipt_required' ? await fetchReceipts(client, result) : null;
    const made = Object.freeze({ ...withHold(judge(result, { ...rest, receipts }), unresolved ? ['check_incomplete'] : [], fallback), retryAfterMs });
    if (operations !== undefined) await finishOperations(operations, intents, made);
    return made;
  };
  const mark = {};
  shared?.beginRun(mark);
  try {
    const out = await verified(safe, input, { client, scope, session: used, maxRetries, runner, context, maxTurns, tools: daemonContracts(contracts, capabilities), strict: true, onExhausted: 'raise', onIncomplete: 'stop', minEvidence: MIN_EVIDENCE }, run);
    if (out.interruptions?.length) shared?.markPartial(); // the guardrail never ran: this run's calls are not recorded
    const answer = out.interruptions?.length ? undefined : out.finalOutput;
    return await settled(run.last, { candidate: answer === undefined || answer === null ? null : typeof answer === 'string' ? answer : JSON.stringify(answer) });
  } catch (e) {
    if (e instanceof WithsayContradicted) return await settled(e.result, { exhausted: true });
    // The held attempt's result, only if unresolved: either way `decide` holds it.
    if (e instanceof WithsayIncomplete) return await settled(run.last?.unresolved.length ? run.last : null, { unresolved: true });
    if (e instanceof WithsayError) return await settled(null, { retryAfterMs: e.retryAfterMs });
    throw e;
  } finally {
    // A later runVerified turn must know these calls were made, however this run ended. A run that failed before its
    // check recorded none, and `verified` has marked its recorder partial: the session's then is too.
    shared?.absorb(run.recorder);
    shared?.endRun(mark);
  }
}
