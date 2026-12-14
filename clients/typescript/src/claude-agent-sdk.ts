/**
 * withsay adapter for the Claude Agent SDK (frameworks.md §8.2).
 *
 *   query({ prompt, options: { hooks: withsayHooks(), mcpServers: { withsay: reportCompletionServer() } } })
 *
 * Checked against @anthropic-ai/claude-agent-sdk 0.3.341 (bundled CLI 2.1.341) and zod 4.6.7 (see TESTED_WITH):
 * - PreToolUse deny = `hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny",
 *   permissionDecisionReason}`: type confirmed in sdk.d.ts; behaviour lives in the CLI (DOC-ONLY).
 * - PostToolUseFailure carries the error as `error: string` (confirmed in sdk.d.ts).
 * - `tool(name, description, zodRawShape, handler)` needs a zod raw shape, so zod (a peer of the SDK) is loaded here;
 *   `createSdkMcpServer({name, version, tools})` builds an in-process MCP server without starting the CLI (confirmed by test).
 * - Stop `{decision: "block", reason}` sends the agent back (shape confirmed; behaviour DOC-ONLY).
 * - A finished `Agent`/`Task` call is recorded as pending (frameworks.md §21.9): the sub-agent's own calls reach these
 *   hooks and are checked, its return is not.
 */
import type { HookCallback, HookCallbackMatcher, HookEvent, HookInput, HookJSONOutput, McpSdkServerConfigWithInstance } from '@anthropic-ai/claude-agent-sdk';
import { checkMode, gateResult, injectedText, scrub, type WithheldMode, writeRefusal } from './withheld.js';
import { Client, failOpen, stopOnIncomplete, REPORT_COMPLETION_DESCRIPTION, REPORT_COMPLETION_NAME, REPORT_COMPLETION_SCHEMA, reportCompletionAck, TraceRecorder, VERSION, type WitnessResult } from './index.js';
import { sessionKey, Sessions } from './sessions.js';

const need = (pkg: string) => (e: unknown): never => {
  throw new Error(`withsay/claude-agent-sdk needs the optional peer dependency ${pkg}: npm install ${pkg}`, { cause: e });
};
const sdk = await import('@anthropic-ai/claude-agent-sdk').catch(need('@anthropic-ai/claude-agent-sdk'));
const { z } = await import('zod').catch(need('zod'));

export const TESTED_WITH = '@anthropic-ai/claude-agent-sdk 0.3.341 (CLI 2.1.341), zod 4.6.7';
export const CAPABILITIES = Object.freeze(['send_back', 'errata_inject', 'writeback'] as const);
export const HARNESS = 'claude-agent-sdk';

export interface Options {
  client?: Client;
  /** withsay session label; defaults to the SDK's `session_id`. */
  session?: string;
  /** Default `[0, 1]`: tier 1 runs the daemon's existing coding probes. */
  tiers?: readonly number[];
  maxRetries?: number;
  /** Only `"allow"`: a hook cannot raise into the caller. */
  onExhausted?: 'allow' | 'raise';
  strict?: boolean;
  /**
   * `stop` holds an answer whose guard was cut or unavailable (`unresolved` not empty): it is sent back like a
   * contradicted one; after `maxRetries` the Stop hook answers `continue: false` with the reason as `stopReason`,
   * because a hook cannot raise `WithsayIncomplete` into the caller (the CLI's reaction is DOC-ONLY). Default `proceed`, or `stop` when the daemon reports `profile: strict`; an explicit value wins. An answer already streamed to the user has left when the Stop hook runs.
   */
  onIncomplete?: 'proceed' | 'stop';
  errataScope?: 'session' | 'all';
  /** Tool effects sent to the daemon; tools marked `"write"` also get write-back refusal (as do `Write` and `Edit`). */
  tools?: Record<string, 'read' | 'write'>;
  /** Your partition of session labels in this process (§21.4): one label in two scopes is two sessions. */
  scope?: string | null;
  /** The session started before these hooks were attached: the trace is partial. */
  resumed?: boolean;
  /** `block` (also the default) sends an answer that repeats withheld content back; `report` and `off` do not (`off` also drops the notices). */
  withheld?: WithheldMode | null;
  /** Replace withheld spans in tool results before the model reads them. Prompts and other model input are not reached by a hook. Default false. */
  withholdContext?: boolean;
}

interface State {
  recorder: TraceRecorder;
  prompts: number;
  retries: Map<string, number>;
  injected: string | undefined;
  reinject: boolean;
}

const results = new Sessions<WitnessResult>();

/** The last witness result of a session (by SDK `session_id`). */
export function lastResult(sessionId: string, scope?: string | null): WitnessResult | undefined {
  return results.get(sessionKey(scope, sessionId));
}

const isReport = (tool: string) => tool === REPORT_COMPLETION_NAME || tool.endsWith(`__${REPORT_COMPLETION_NAME}`);

/** Text a write tool is about to write: `content` (Write), `new_string` (Edit), else every string argument. */
function writtenText(input: unknown): string {
  const ti = (input ?? {}) as Record<string, unknown>;
  for (const k of ['content', 'new_string']) if (typeof ti[k] === 'string') return ti[k];
  return Object.values(ti).filter((v) => typeof v === 'string').join('\n');
}

/** Value for `Options.hooks`. */
export function withsayHooks(opts: Options = {}): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  if (opts.onExhausted === 'raise') {
    throw new Error('withsay: onExhausted "raise" is not supported by the Claude Agent SDK adapter (a hook cannot raise into the caller)');
  }
  checkMode(opts.withheld);
  if (opts.onIncomplete !== undefined && !['proceed', 'stop'].includes(opts.onIncomplete)) throw new Error('withsay: onIncomplete must be "proceed" or "stop"');
  const client = opts.client ?? new Client();
  const tiers = opts.tiers ?? [0, 1];
  const maxRetries = opts.maxRetries ?? 2;
  const strict = opts.strict ?? false;
  const writeTools = new Set(['Write', 'Edit', ...Object.keys(opts.tools ?? {}).filter((t) => opts.tools![t] === 'write')]);
  sessionKey(opts.scope, ''); // a scope that cannot partition is refused here
  const states = new Sessions<State>((s) => s.recorder);
  const keyOf = (i: HookInput) => sessionKey(opts.scope, i.session_id);
  const session = (i: HookInput) => opts.session ?? i.session_id;
  const scope = (i: HookInput) => (opts.errataScope === 'all' ? null : session(i));

  /** The session's state; `isNew` when this is the first event seen for it. */
  const state = (i: HookInput): [State, boolean] => {
    const old = states.get(keyOf(i));
    if (old) return [old, false];
    const s: State = { recorder: new TraceRecorder(), prompts: 0, retries: new Map(), injected: undefined, reinject: false };
    if (opts.resumed || states.dropped(keyOf(i))) s.recorder.markPartial();
    states.set(keyOf(i), s);
    return [s, true];
  };

  const inject = async (i: HookInput, s: State, event: 'UserPromptSubmit' | 'SessionStart' | 'PostToolUse', force: boolean, snapshot: boolean): Promise<HookJSONOutput> => {
    const errata = await client.errata(scope(i), { snapshot });
    s.reinject = false;
    const text = injectedText(errata, opts.withheld);
    if (!text || (!force && text === s.injected)) return {};
    s.injected = text;
    return { hookSpecificOutput: { hookEventName: event, additionalContext: text } } as HookJSONOutput;
  };

  const hook = (fn: (i: HookInput, toolUseId: string | undefined) => Promise<HookJSONOutput>): HookCallback =>
    async (input, toolUseId) => {
      try {
        return await fn(input, toolUseId);
      } catch (e) {
        failOpen(e, strict);
        return {};
      }
    };

  const preToolUse = hook(async (i, toolUseId) => {
    if (i.hook_event_name !== 'PreToolUse') return {};
    const [s] = state(i);
    // No id: a fresh one; its PostToolUse cannot pair, so the trace becomes partial instead of conflating calls.
    const id = i.tool_use_id ?? toolUseId ?? crypto.randomUUID();
    s.recorder.start(id, i.tool_name, i.tool_input, { agent: i.agent_id ?? null });
    if (writeTools.has(i.tool_name) || writeTools.has(i.tool_name.replace(/^mcp__.+?__/, ''))) {
      const why = await writeRefusal(client, writtenText(i.tool_input), scope(i), strict, opts.onIncomplete, opts.withheld);
      if (why !== null) {
        s.recorder.end(id, { error: why }); // refused: the write never happened
        return { hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: why } };
      }
    }
    return {};
  });

  const postToolUse = hook(async (i, toolUseId) => {
    if (i.hook_event_name !== 'PostToolUse' && i.hook_event_name !== 'PostToolUseFailure') return {};
    const [s] = state(i);
    const id = i.tool_use_id ?? toolUseId;
    if (id === undefined) s.recorder.markPartial();
    // A subagent returning is not the work done (frameworks.md §21.9); its own calls reach these hooks.
    else if (i.hook_event_name === 'PostToolUse') s.recorder.end(id, { result: i.tool_response, pending: i.tool_name === 'Agent' || i.tool_name === 'Task' });
    else s.recorder.end(id, { error: i.error });
    const out = i.hook_event_name === 'PostToolUse' && s.reinject ? await inject(i, s, 'PostToolUse', true, false) : {};
    if (i.hook_event_name !== 'PostToolUse' || !opts.withholdContext) return out;
    // One scan of the result's text; only a changed text replaces the output the model reads.
    const raw = i.tool_response;
    const [text] = await scrub(client, [typeof raw === 'string' ? raw : JSON.stringify(raw ?? null)], session(i), 'tool_result');
    if (text === (typeof raw === 'string' ? raw : JSON.stringify(raw ?? null))) return out;
    const prior = (out as { hookSpecificOutput?: object }).hookSpecificOutput ?? {};
    return { hookSpecificOutput: { ...prior, hookEventName: 'PostToolUse', updatedToolOutput: text } } as HookJSONOutput;
  });

  const prompt = hook(async (i) => {
    if (i.hook_event_name !== 'UserPromptSubmit' && i.hook_event_name !== 'SessionStart') return {};
    const [s, isNew] = state(i);
    if (i.hook_event_name === 'UserPromptSubmit') {
      // shortcut: a turn that never reaches Stop keeps its mark: the label is evicted last (§21.4).
      s.recorder.beginRun(states);
      s.prompts++;
      return inject(i, s, 'UserPromptSubmit', s.reinject, isNew);
    }
    // Resumed: the session may have run elsewhere. Compact: partial only if we never saw the session start.
    if (i.source === 'resume' || (isNew && i.source !== 'startup')) s.recorder.markPartial();
    return inject(i, s, 'SessionStart', s.reinject || i.source === 'compact', isNew);
  });

  const preCompact = hook(async (i) => {
    state(i)[0].reinject = true;
    return {};
  });

  const gate = hook(async (i) => {
    if (i.hook_event_name !== 'Stop' && i.hook_event_name !== 'SubagentStop') return {};
    const [s] = state(i);
    const agentId = i.agent_id ?? null;
    const trace = s.recorder.snapshot();
    // Whole-session trace; only another agent's report_completion is dropped, so nobody adopts foreign claims.
    trace.calls = trace.calls.filter((c) => c.agent === agentId || !isReport(c.tool));
    const raw = await client
      .witness({
        text: i.last_assistant_message,
        trace,
        tools: opts.tools,
        harness: HARNESS,
        session: session(i),
        turn: i.prompt_id ?? null,
        agentId,
        tiers,
      })
      .catch((e: unknown) => {
        // Strict too: the SDK hands a hook's error to the CLI, so the application reads on.
        results.delete(keyOf(i));
        throw e;
      });
    const r = gateResult(raw, opts.withheld);
    results.set(keyOf(i), raw);
    const key = `${i.agent_id ?? ''}\0${i.prompt_id ?? `#${s.prompts}`}`;
    const n = s.retries.get(key) ?? 0;
    const stop = raw.unresolved.length > 0 && (await stopOnIncomplete(client, opts.onIncomplete));
    const why = stop ? raw.unresolved.join('; ') : '';
    const instruction = r.instruction ?? (why ? `the check of this answer was cut or unavailable: ${why}; it is held until the check completes` : null);
    if (instruction === null) return {};
    if (n >= maxRetries) return r.instruction === null ? { continue: false, stopReason: instruction } : {};
    s.retries.set(key, n + 1);
    return { decision: 'block', reason: instruction };
  });

  /** The turn is over unless the agent is sent back; a subagent's stop never ends it. */
  const stop: HookCallback = async (input, toolUseId, options) => {
    let out: HookJSONOutput = {};
    try {
      return (out = await gate(input, toolUseId, options));
    } finally {
      if (input.hook_event_name === 'Stop' && !('decision' in out)) state(input)[0].recorder.endRun(states);
    }
  };

  return {
    PreToolUse: [{ hooks: [preToolUse] }],
    PostToolUse: [{ hooks: [postToolUse] }],
    PostToolUseFailure: [{ hooks: [postToolUse] }],
    UserPromptSubmit: [{ hooks: [prompt] }],
    SessionStart: [{ matcher: 'startup|resume|compact', hooks: [prompt] }],
    PreCompact: [{ hooks: [preCompact] }],
    Stop: [{ hooks: [stop] }],
    SubagentStop: [{ hooks: [stop] }],
  };
}

const p = REPORT_COMPLETION_SCHEMA.properties.claims.items.properties;
const str = (s: { maxLength: number; description: string }) => z.string().max(s.maxLength).describe(s.description);
const claimsShape = {
  claims: z
    .array(
      z
        .object({
          verb: str(p.verb),
          object: str(p.object),
          id: str(p.id).optional(),
          count: z.number().int().min(p.count.minimum).describe(p.count.description).optional(),
          tool: str(p.tool).optional(),
          text: str(p.text).optional(),
        })
        .strict(),
    )
    .max(REPORT_COMPLETION_SCHEMA.properties.claims.maxItems),
};

/** In-process MCP server named "withsay" exposing `report_completion` (seen by the model as `mcp__withsay__report_completion`). */
export function reportCompletionServer(): McpSdkServerConfigWithInstance {
  const report = sdk.tool(REPORT_COMPLETION_NAME, REPORT_COMPLETION_DESCRIPTION, claimsShape, async (args) => ({
    content: [{ type: 'text' as const, text: reportCompletionAck(args.claims.length) }],
  }));
  return sdk.createSdkMcpServer({ name: 'withsay', version: VERSION, tools: [report] });
}
