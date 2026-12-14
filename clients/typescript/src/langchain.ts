/**
 * withsay middleware for LangChain JS 1.x `createAgent` and Deep Agents' `createDeepAgent` (frameworks.md §8.3).
 *
 *   const agent = createAgent({ model, tools, middleware: [withsayMiddleware({ tools: { refund_order: 'write' } })] });
 *   await agent.invoke({ messages }, { configurable: { thread_id: 't1' }, recursionLimit: 100 });
 *
 * Put it first in `middleware`. Pass `recursionLimit: 100` to `createAgent` runs: the default of 25 counts every
 * hook as a step (`createDeepAgent` sets its own). Hand-built LangGraph graphs get no middleware.
 *
 * Checked against langchain 1.6.11, @langchain/core 1.5.4, @langchain/langgraph 1.7.8, deepagents 1.17.3, zod 4.6.7:
 * - `tool(fn, { name, description, schema })` accepts a plain JSON schema (overload `JsonSchema7Type`), so the
 *   `report_completion` schema is used as is; `createMiddleware({ tools })` tools are registered by `createAgent`.
 * - Private state: `_`-prefixed keys stay out of the input/output schema; `stateSchema` needs the zod peer.
 * - A tool that throws makes `handler` throw, and with any `wrapToolCall` present the ToolNode then treats it as
 *   fatal (ToolNode.js `#handleError`); this middleware records it and returns the error `ToolMessage` the ToolNode
 *   would have produced without middleware.
 * - LangChain wraps an error thrown by `wrapModelCall` or `wrapToolCall` in `MiddlewareError` with the original as
 *   `cause`, but not one from the gate (`afterModel`): `WithsayContradicted`, `WithsayIncomplete` and a `strict`
 *   witness failure are thrown as they are, a `strict` failure before a model or tool call is at `error.cause`.
 * - Deep Agents (JS bundle, `mergeMiddlewareStack`/forked specs, as in Python) gives user middleware to no sub-agent
 *   unless the spec is `mode: "fork"` or lists it; other sub-agent work shows up only as the `task` call.
 */
import type { AgentMiddleware, ToolMessage as ToolMessageT } from 'langchain';
import { checkMode, gateResult, injectedText, scrub, writeRefusal, type WithheldMode } from './withheld.js';
import { Client, failOpen, stopOnIncomplete, REPORT_COMPLETION_DESCRIPTION, REPORT_COMPLETION_NAME, REPORT_COMPLETION_SCHEMA, reportCompletionAck, TraceRecorder, WithsayContradicted, WithsayIncomplete, type WitnessResult } from './index.js';
import { sessionKey, Sessions } from './sessions.js';

const need = (pkg: string) => (e: unknown): never => {
  throw new Error(`withsay/langchain needs the optional peer dependency ${pkg}: npm install ${pkg}`, { cause: e });
};
const lc = await import('langchain').catch(need('langchain'));
const { z } = await import('zod').catch(need('zod'));

export const TESTED_WITH = 'langchain 1.6.11, @langchain/core 1.5.4, @langchain/langgraph 1.7.8, deepagents 1.17.3, zod 4.6.7';
export const CAPABILITIES = Object.freeze(['send_back', 'errata_inject', 'writeback'] as const);
export const HARNESS = 'langchain';

export interface Options {
  client?: Client;
  /** withsay session label; defaults to the run's `configurable.thread_id`, else a fresh id per run. */
  session?: string;
  tiers?: readonly number[];
  maxRetries?: number;
  onExhausted?: 'allow' | 'raise';
  strict?: boolean;
  /**
   * `stop` holds an answer whose guard was cut or unavailable (`unresolved` not empty): it is sent back like a
   * contradicted one, then `WithsayIncomplete` is raised. Default `proceed`, or `stop` when the daemon reports `profile: strict`; an explicit value wins.
   * A daemon that cannot be reached is not "incomplete": that stays `strict` / fail-open.
   */
  onIncomplete?: 'proceed' | 'stop';
  errataScope?: 'session' | 'all';
  tools?: Record<string, 'read' | 'write'>;
  /** Tools whose written text is checked against active errata (Deep Agents' file tools by default). */
  writeTools?: string[];
  /** Argument holding the written text: the first one present is used. */
  writeArgs?: string[];
  /** `block` (also the default) sends an answer that repeats withheld content back; `report` and `off` do not (`off` also drops the notices). */
  withheld?: WithheldMode | null;
  /** Replace withheld spans in the messages of each model call. Default false. */
  withholdContext?: boolean;
  /** Your partition of session labels in this process (§21.4): one label in two scopes is two sessions. */
  scope?: string | null;
}

/** `report_completion`: only acknowledges; the gate reads the call's arguments from the trace. */
export const reportCompletion = lc.tool(
  async (input: { claims?: unknown[] }) => reportCompletionAck(Array.isArray(input?.claims) ? input.claims.length : 0),
  // A copy: the JSON-schema validator annotates the schema object, and the original is frozen.
  { name: REPORT_COMPLETION_NAME, description: REPORT_COMPLETION_DESCRIPTION, schema: structuredClone(REPORT_COMPLETION_SCHEMA) as any },
);

const results = new Sessions<WitnessResult>();
let latest: WitnessResult | undefined;

/** The last gate result of a session (thread id or `session` option), or of any session. */
export function lastResult(session?: string, scope?: string | null): WitnessResult | undefined {
  return session === undefined ? latest : results.get(sessionKey(scope, session));
}

interface WState {
  messages: any[];
  _withsay_retries?: number;
  _withsay_session?: string;
  _withsay_turn?: string;
}

export function withsayMiddleware(opts: Options = {}): AgentMiddleware {
  checkMode(opts.withheld);
  if (opts.onIncomplete !== undefined && !['proceed', 'stop'].includes(opts.onIncomplete)) throw new Error('withsay: onIncomplete must be "proceed" or "stop"');
  const client = opts.client ?? new Client();
  const maxRetries = opts.maxRetries ?? 2;
  const strict = opts.strict ?? false;
  const writeTools = new Set(opts.writeTools ?? ['write_file', 'edit_file']);
  const writeArgs = opts.writeArgs ?? ['content', 'new_string'];
  sessionKey(opts.scope, ''); // a scope that cannot partition is refused here
  const key = (sid: string) => sessionKey(opts.scope, sid);
  const recorders = new Sessions<TraceRecorder>();
  const generated = new Sessions<true>(); // sessions with no thread id: dropped once their run is released
  const scope = (s: WState) => (opts.errataScope === 'all' ? null : (s._withsay_session ?? null));
  const recorder = (s: WState) => {
    const sid = s._withsay_session ?? '';
    let r = recorders.get(key(sid));
    if (!r) {
      recorders.set(key(sid), (r = new TraceRecorder()));
      r.markPartial(); // state from before this middleware was attached
    }
    return r;
  };
  /** A daemon call that fails open (§7.3.6): null means "no opinion". */
  const call = async <T>(fn: () => Promise<T>): Promise<T | null> => {
    try {
      return await fn();
    } catch (e) {
      failOpen(e, strict);
      return null;
    }
  };
  /** No check of this answer: an earlier result must not be read as its result. */
  const forget = (sid: string) => (results.delete(key(sid)), (latest = undefined));
  const runOver = (sid: string, turn: string | undefined) => recorders.get(key(sid))?.endRun(turn);
  const release = (sid: string, turn: string | undefined) => {
    runOver(sid, turn); // first: a label deleted mid-run would be remembered as cut
    if (generated.delete(sid)) recorders.delete(key(sid));
  };

  return lc.createMiddleware({
    name: 'withsay',
    stateSchema: z.object({
      _withsay_retries: z.number().optional(),
      _withsay_session: z.string().optional(),
      _withsay_turn: z.string().optional(),
    }),
    tools: [reportCompletion],

    // Once per run: session, turn, retry budget (state persists per thread with a checkpointer).
    beforeAgent: (state, runtime) => {
      let sid = opts.session ?? (runtime.configurable?.thread_id as string | undefined);
      if (sid == null) generated.set((sid = `langchain-${crypto.randomUUID()}`), true);
      let r = recorders.get(key(sid));
      if (!r) {
        r = new TraceRecorder();
        // History this recorder never saw.
        if (recorders.dropped(key(sid)) || state.messages.some((m: unknown) => lc.AIMessage.isInstance(m) || lc.ToolMessage.isInstance(m))) r.markPartial();
        recorders.set(key(sid), r);
      }
      const turn = crypto.randomUUID();
      // shortcut: a run that throws outside the gate keeps its mark: the label is evicted last (§21.4).
      r.beginRun(turn);
      return { _withsay_retries: 0, _withsay_session: sid, _withsay_turn: turn };
    },

    // Every model call, including after a jump (JS skips beforeModel then): errata for this call only.
    wrapModelCall: async (request, handler) => {
      const errata = await call(() => client.errata(scope(request.state as WState)));
      const text = errata ? injectedText(errata, opts.withheld) : '';
      if (opts.withholdContext) {
        const messages = await call(() => scrubMessages(client, request.messages, (request.state as WState)._withsay_session ?? null));
        if (messages) request = { ...request, messages };
      }
      if (!text) return handler(request);
      const base = request.systemMessage.text;
      return handler({ ...request, systemMessage: base ? request.systemMessage.concat(`\n\n${text}`) : new lc.SystemMessage(text) });
    },

    // Every tool call: recorded; a write re-asserting a struck claim is refused before it runs.
    wrapToolCall: async (request, handler) => {
      const state = request.state as WState;
      const { name, args, id } = request.toolCall;
      const callId = id ?? crypto.randomUUID();
      const rec = recorder(state);
      rec.start(callId, name, args);
      // Deep Agents' `task`: its result says the sub-agent returned, not that the claimed effect happened (§21.9).
      const delegated = name === 'task' && 'subagent_type' in (args ?? {});
      if (delegated) rec.markPartial(); // the sub-agent's calls are not in this trace
      const a = (args ?? {}) as Record<string, unknown>;
      const text = writeArgs.map((k) => a[k]).find((v): v is string => typeof v === 'string' && v !== '');
      if (writeTools.has(name) && text !== undefined) {
        const why = await writeRefusal(client, text, scope(state), strict, opts.onIncomplete, opts.withheld);
        if (why !== null) {
          rec.end(callId, { error: why });
          return new lc.ToolMessage({ content: why, tool_call_id: id ?? '', name, status: 'error' });
        }
      }
      let out: ToolMessageT | unknown;
      try {
        out = await handler(request);
      } catch (e) {
        const interrupted = (e as any)?.is_bubble_up === true || request.runtime?.signal?.aborted === true;
        // An interrupt or abort leaves the outcome unknown: pending, not failed.
        rec.end(callId, interrupted ? { pending: true } : { error: e instanceof Error ? e.message : String(e) });
        // Any wrapToolCall makes the ToolNode treat a plain tool error as fatal; keep its no-middleware default
        // (an error ToolMessage) so attaching withsay changes nothing. Interrupts, aborts, input errors and
        // other middleware's errors go on to the ToolNode as before.
        const keep = interrupted || lc.MiddlewareError.isInstance(e) || lc.ToolInvocationError.isInstance(e);
        if (keep || !(e instanceof Error)) throw e;
        return new lc.ToolMessage({ content: `${e}\n Please fix your mistakes.`, tool_call_id: id ?? '', name, status: 'error' });
      }
      // A Command (Deep Agents' task, write_file) answers through a ToolMessage inside its update: record that.
      const update = (out as { update?: unknown } | undefined)?.update;
      const pairs: unknown[] = Array.isArray(update) ? update : update && typeof update === 'object' ? Object.entries(update) : [];
      const msgs = pairs.flatMap((p) => (Array.isArray(p) && p[0] === 'messages' ? [p[1]].flat() : []));
      const msg = lc.ToolMessage.isInstance(out) ? out : msgs.find((m) => lc.ToolMessage.isInstance(m) && m.tool_call_id === callId);
      if (lc.ToolMessage.isInstance(msg)) {
        // `status` is undefined on success in JS.
        if (msg.status === 'error') rec.end(callId, { error: msg.text });
        else rec.end(callId, { result: msg.content, pending: delegated });
      } else rec.end(callId, { result: { command: pairs.map((p) => (Array.isArray(p) ? p[0] : null)) }, pending: true }); // e.g. a parent-graph Command: unknown here, never "nothing"
      return out as ToolMessageT;
    },

    // The final answer: witness it, send it back while retries remain.
    afterModel: {
      canJumpTo: ['model'],
      hook: async (state) => {
        const s = state as WState;
        const last = s.messages.at(-1);
        if (!lc.AIMessage.isInstance(last) || last.tool_calls?.length) return;
        const sid = s._withsay_session ?? '';
        const raw = await call(() =>
          client.witness({
            text: last.text || undefined,
            trace: recorder(s).snapshot(),
            tools: opts.tools,
            harness: HARNESS,
            session: sid,
            turn: s._withsay_turn ?? null,
            tiers: opts.tiers ?? [0],
          }),
        ).catch((e) => {
          forget(sid); // strict
          throw e;
        });
        const r = raw && gateResult(raw, opts.withheld);
        if (raw) results.set(key(sid), (latest = raw));
        else forget(sid);
        const stop = !!raw && raw.unresolved.length > 0 && (await stopOnIncomplete(client, opts.onIncomplete));
        const why = stop && raw ? raw.unresolved.join('; ') : '';
        const instruction = r?.instruction ?? (why ? `the check of this answer was cut or unavailable: ${why}; it is held until the check completes` : null);
        const turn = s._withsay_turn;
        if (instruction == null) return release(sid, turn);
        const n = s._withsay_retries ?? 0;
        if (n < maxRetries) return { messages: [new lc.HumanMessage(instruction)], _withsay_retries: n + 1, jumpTo: 'model' as const };
        if (r?.instruction != null && opts.onExhausted === 'raise') {
          runOver(sid, turn);
          throw new WithsayContradicted(r);
        }
        if (why) {
          release(sid, turn);
          throw new WithsayIncomplete(why);
        }
        release(sid, turn); // the contradiction stays an active erratum
      },
    },
  }) as unknown as AgentMiddleware;
}

/** `messages` with withheld spans replaced in their text (a string `content`, or the `text` parts of a list). Only a message whose text changed is copied. */
async function scrubMessages(client: Client, messages: any[], session: string | null): Promise<any[]> {
  const texts: string[] = [];
  const slots: ((v: string) => void)[] = [];
  const copies: any[] = messages.map((m) => m);
  messages.forEach((m, at) => {
    const copy = () => {
      if (copies[at] === m) {
        copies[at] = Object.assign(Object.create(Object.getPrototypeOf(m)), m);
        if (Array.isArray(m.content)) copies[at].content = m.content.map((p: any) => (p !== null && typeof p === 'object' ? { ...p } : p));
      }
      return copies[at];
    };
    const sync = (c: any) => (c.lc_kwargs = { ...m.lc_kwargs, content: c.content });
    if (typeof m.content === 'string') {
      texts.push(m.content);
      slots.push((v) => v !== m.content && sync(Object.assign(copy(), { content: v })));
    } else if (Array.isArray(m.content)) {
      m.content.forEach((p: any, k: number) => {
        if (p !== null && typeof p === 'object' && p.type === 'text' && typeof p.text === 'string') {
          texts.push(p.text);
          slots.push((v) => v !== p.text && ((copy().content[k].text = v), sync(copies[at])));
        }
      });
    }
  });
  (await scrub(client, texts, session, 'context')).forEach((v, i) => slots[i]!(v));
  return copies;
}
