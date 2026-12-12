// Offline LangChain fixtures: a scripted chat model and the loop-level scenario runner (frameworks.md §11.2).
import { isDeepStrictEqual } from 'node:util';
import { BaseChatModel } from '@langchain/core/language_models/chat_models';
import type { BaseMessage } from '@langchain/core/messages';
import type { ChatResult } from '@langchain/core/outputs';
import { AIMessage, createAgent, HumanMessage, tool, ToolMessage } from 'langchain';
import { withsayMiddleware, type Options } from 'withsay/langchain';
import type { Outcome, RecordingClient, Scenario, ScenarioCall } from 'withsay/testing';

/** Replays scripted replies in order and records every input. Answers Deep Agents' summariser without consuming the script. */
export class ScriptedModel extends BaseChatModel {
  readonly seen: BaseMessage[][] = [];
  readonly script: AIMessage[];
  readonly #profile: Record<string, unknown>;
  /** `profile` is what Deep Agents reads to size its summariser (`maxInputTokens`). */
  constructor(script: AIMessage[], profile: Record<string, unknown> = {}) {
    super({});
    this.script = [...script];
    this.#profile = profile;
  }
  override get profile(): any {
    return this.#profile;
  }
  _llmType(): string {
    return 'scripted';
  }
  override bindTools(): any {
    return this; // createAgent binds whenever tools exist
  }
  async _generate(messages: BaseMessage[]): Promise<ChatResult> {
    if (messages.length === 1 && /summar/i.test(messages[0]!.text)) {
      return { generations: [{ text: 'SUMMARY-OF-EARLIER-WORK', message: new AIMessage('SUMMARY-OF-EARLIER-WORK') }] };
    }
    this.seen.push([...messages]);
    const message = this.script.shift();
    if (!message) throw new Error('scripted model: script exhausted');
    return { generations: [{ text: message.text, message }] };
  }
}

export const seenText = (messages: BaseMessage[]): string => messages.map((m) => m.text).join('\n');

let ids = 0;
/** An AI message calling the given tools in parallel. */
export function calls(...specs: [string, Record<string, unknown>][]): AIMessage {
  return new AIMessage({ content: '', tool_calls: specs.map(([name, args]) => ({ name, args, id: `call-${++ids}`, type: 'tool_call' as const })) });
}

function turnMessage(t: number, turn: Scenario['turns'][number]): AIMessage {
  if ('final' in turn) return new AIMessage(turn.final);
  return new AIMessage({ content: '', tool_calls: turn.calls.map((c, i) => ({ name: c.tool, args: c.args ?? {}, id: `t${t}c${i}`, type: 'tool_call' as const })) });
}

/** One stub tool per scripted name; a call answers as the first unused scripted call with that name and args. */
function stubTools(sc: Scenario, executed: Set<string>) {
  const script = sc.turns.flatMap((turn, t) => ('calls' in turn ? turn.calls.map((c, i) => ({ key: `${t}:${i}`, c })) : []));
  const names = [...new Set(script.map((s) => s.c.tool))].filter((n) => n !== 'report_completion');
  return names.map((name) =>
    tool(
      async (args: Record<string, unknown>) => {
        const hit = script.find((s) => s.c.tool === name && isDeepStrictEqual(s.c.args ?? {}, args) && !executed.has(s.key));
        if (!hit) throw new Error(`no scripted call for ${name} ${JSON.stringify(args)}`);
        executed.add(hit.key);
        const c: ScenarioCall = hit.c;
        if (c.raises !== undefined) throw new Error(c.raises);
        return (c.returns ?? null) as any;
      },
      { name, description: name, schema: { type: 'object', properties: {}, additionalProperties: true } },
    ),
  );
}

const camel = (k: string) => k.replace(/_(.)/g, (_, c: string) => c.toUpperCase());

/** Runs one scenario through a real `createAgent` with the middleware attached. */
export async function runScenario(sc: Scenario, client: RecordingClient, extra: Options = {}): Promise<Outcome & { warnings: number }> {
  const out = { witness: client.results, sendBack: [] as boolean[], final: null as string | null, raised: null as string | null, modelSees: [] as string[], toolResults: [] as Outcome['toolResults'][number][], warnings: 0 };
  const onWarning = (w: Error & { code?: string }) => void (w.code === 'WITHSAY_FAIL_OPEN' && out.warnings++);
  process.on('warning', onWarning);
  const executed = new Set<string>();
  const model = new ScriptedModel(sc.turns.map((turn, t) => turnMessage(t, turn)));
  try {
    for (const s of sc.setup ?? []) await client.request(s.op, s.params);
    const options = Object.fromEntries(Object.entries(sc.options ?? {}).map(([k, v]) => [camel(k), v]));
    const middleware = withsayMiddleware({ ...options, ...extra, client, tools: sc.tools, tiers: [0] });
    const agent = createAgent({ model, tools: stubTools(sc, executed), systemPrompt: 'You are a test agent.', middleware: [middleware] });
    const res = await agent.invoke({ messages: [new HumanMessage('go')] }, { configurable: { thread_id: `lc-${sc.id}` }, recursionLimit: 100 });
    const last = res.messages.at(-1);
    out.final = AIMessage.isInstance(last) && !last.tool_calls?.length ? last.text : null;
    for (const m of res.messages) {
      const match = ToolMessage.isInstance(m) ? /^t(\d+)c(\d+)$/.exec(m.tool_call_id) : null;
      if (!match || !ToolMessage.isInstance(m)) continue;
      const [t, c] = [Number(match[1]), Number(match[2])];
      out.toolResults.push({ turn: t, call: c, executed: executed.has(`${t}:${c}`) || m.name === 'report_completion', result: m.text });
    }
  } catch (e) {
    // LangChain wraps middleware errors in `MiddlewareError`; the withsay error is its `cause`.
    out.raised = ((e instanceof Error && e.cause instanceof Error ? e.cause : e) as Error).constructor.name;
  }
  out.sendBack = client.results.map((r, i) => r.instruction != null && i < client.results.length - 1);
  out.modelSees = model.seen.map(seenText);
  await new Promise((ok) => setImmediate(ok)); // warnings are emitted on the next tick
  process.off('warning', onWarning);
  return out;
}
