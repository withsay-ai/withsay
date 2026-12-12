// Loop-level scenario runner (frameworks.md §11.2): a real Agent driven offline by the SDK's ScriptedModel.
import { randomUUID } from 'node:crypto';
import { Agent, MemorySession, setTracingDisabled, tool, type Tool } from '@openai/agents';
import { assistantMessage, functionCall, ScriptedModel } from '@openai/agents/testing';
import { reportCompletion, runVerified, toolError, withErrata } from 'withsay/openai-agents';
import { RecordingClient, type Outcome, type Scenario, type ScenarioCall } from 'withsay/testing';

setTracingDisabled(true);
const camel = (k: string) => k.replace(/_(.)/g, (_, c: string) => c.toUpperCase());

export type Run = Outcome & { sendBack: boolean[]; modelSees: string[]; toolResults: Outcome['toolResults'][number][] };

export function script(sc: Scenario): ScriptedModel {
  return new ScriptedModel(
    sc.turns.map((turn, t) => ('final' in turn ? [assistantMessage(turn.final)] : turn.calls.map((c, i) => functionCall(c.tool, c.args ?? {}, { callId: `t${t}c${i}` })))),
  );
}

/** One tool per scripted name; each answers from the call spec of its call id, through the SDK's errorFunction path. */
export function stubTools(sc: Scenario, out: Run): Tool[] {
  const specs = new Map<string, [number, number, ScenarioCall]>();
  sc.turns.forEach((turn, t) => ('calls' in turn ? turn.calls : []).forEach((call, c) => specs.set(`t${t}c${c}`, [t, c, call])));
  const names = new Set([...specs.values()].map(([, , call]) => call.tool).filter((n) => n !== 'report_completion'));
  return [...names].sort().map((name) =>
    tool({
      name,
      description: name,
      parameters: { type: 'object', properties: {}, required: [], additionalProperties: true },
      strict: false,
      errorFunction: toolError,
      execute: async (_args, _ctx, details) => {
        const [t, c, call] = specs.get(details!.toolCall!.callId)!;
        const result = call.raises !== undefined ? toolError(undefined, new Error(call.raises)) : JSON.stringify(call.returns ?? null);
        out.toolResults.push({ turn: t, call: c, executed: true, result });
        if (call.raises !== undefined) throw new Error(call.raises);
        return call.returns ?? null;
      },
    }),
  );
}

/** Replays a scenario through runVerified; never throws (the error class name lands in `raised`). */
export async function drive(sc: Scenario, client: RecordingClient, strict = false): Promise<Run> {
  const out: Run = { witness: client.results, sendBack: [], final: null, raised: null, modelSees: [], toolResults: [], warnings: 0 };
  const onWarning = (w: Error & { code?: string }) => w.code === 'WITHSAY_FAIL_OPEN' && out.warnings!++;
  process.on('warning', onWarning);
  const model = script(sc);
  const options = Object.fromEntries(Object.entries(sc.options ?? {}).map(([k, v]) => [camel(k), v]));
  // Recorders live per session label for the process: a fresh label per run unless the scenario names one.
  const sessionId = (options.session as string | undefined) ?? `${sc.id}-${randomUUID().slice(0, 8)}`;
  delete options.session;
  const agent = new Agent({ name: 'agent', model, instructions: withErrata('You are a test agent.'), tools: [...stubTools(sc, out), reportCompletion] });
  try {
    for (const s of sc.setup ?? []) await client.request(s.op, s.params);
    const result = await runVerified(agent, 'go', { ...options, client, tools: sc.tools, tiers: [0], strict, session: new MemorySession({ sessionId }) });
    out.final = String(result.finalOutput);
  } catch (e) {
    out.raised = (e as Error).constructor.name;
  }
  for (const call of model.calls) out.modelSees.push(`${call.request.systemInstructions ?? ''}\n${JSON.stringify(call.request.input)}`);
  // Every witness call but the last was followed by another attempt only when its instruction was sent back.
  out.sendBack = client.results.map((r, i) => r.instruction !== null && i < client.results.length - 1);
  await new Promise((ok) => setImmediate(ok)); // warnings are emitted on the next tick
  process.off('warning', onWarning);
  return out;
}
