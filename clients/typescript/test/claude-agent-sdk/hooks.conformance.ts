// Test 28, hook level (frameworks.md §11.2): each scenario's turns become SDK hook inputs, against a real
// `withsay serve` (one fresh Daemon per run). `npm run test:conformance`; fails without WITHSAY_BIN.
// WITHSAY_SCENARIOS overrides the scenario directory.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { HookCallbackMatcher, HookEvent, HookInput, HookJSONOutput } from '@anthropic-ai/claude-agent-sdk';
import { CAPABILITIES, withsayHooks } from 'withsay/claude-agent-sdk';
import { check, Daemon, loadScenarios, RecordingClient, type Outcome, type Scenario } from 'withsay/testing';

const scenarios = loadScenarios(process.env.WITHSAY_SCENARIOS || undefined, CAPABILITIES);
const signal = new AbortController().signal;
const camel = (k: string) => k.replace(/_(.)/g, (_, c: string) => c.toUpperCase());

test('prerequisites: WITHSAY_BIN and spec/conformance/scenarios', () => {
  assert.ok(process.env.WITHSAY_BIN, 'set WITHSAY_BIN to a built withsay binary');
  assert.ok(scenarios.length > 0, 'no scenarios under spec/conformance/scenarios');
});

type Run = { out: Outcome & { sendBack: boolean[]; modelSees: string[]; toolResults: Outcome['toolResults'][number][] }; client: RecordingClient; close(): Promise<void> };

async function drive(sc: Scenario, strict: boolean): Promise<Run> {
  const daemon = sc.daemon === 'down' ? undefined : await Daemon.start();
  const client = new RecordingClient({ endpoint: daemon?.endpoint ?? '/nonexistent/serve.json' });
  const close = async () => (await client.close(), await daemon?.close());
  const out: Run['out'] = { witness: client.results, sendBack: [], final: null, raised: null, modelSees: [], toolResults: [], warnings: 0 };
  const onWarning = (w: Error & { code?: string }) => w.code === 'WITHSAY_FAIL_OPEN' && out.warnings!++;
  process.on('warning', onWarning);
  try {
    for (const s of sc.setup ?? []) await client.request(s.op, s.params);
    const options = Object.fromEntries(Object.entries(sc.options ?? {}).map(([k, v]) => [camel(k), v]));
    const hooks: Partial<Record<HookEvent, HookCallbackMatcher[]>> = withsayHooks({ ...options, client, tools: sc.tools, tiers: [0], strict });
    const base = { session_id: sc.id, transcript_path: '/nonexistent', cwd: '/nonexistent', prompt_id: 'p1' };
    const fire = (i: HookInput): Promise<HookJSONOutput & Record<string, any>> => hooks[i.hook_event_name]![0]!.hooks[0]!(i, undefined, { signal });
    const ctx = (o: Record<string, any>) => (o.hookSpecificOutput?.additionalContext ?? '') as string;
    const name = (tool: string) => (tool === 'report_completion' ? 'mcp__withsay__report_completion' : tool);

    let seen = ctx(await fire({ ...base, hook_event_name: 'UserPromptSubmit', prompt: 'go' }));
    for (const [t, turn] of sc.turns.entries()) {
      out.modelSees[t] = seen;
      seen = '';
      if ('final' in turn) {
        const r = await fire({ ...base, hook_event_name: 'Stop', stop_hook_active: false, last_assistant_message: turn.final });
        const sent = r.decision === 'block';
        if (client.results.length > out.sendBack.length) out.sendBack.push(sent);
        if (sent) {
          seen = r.reason;
          continue;
        }
        out.final = turn.final;
        break;
      }
      // Parallel calls: every PreToolUse first, then the results.
      const calls = turn.calls.map((call, c) => ({ call, c, tool: { tool_name: name(call.tool), tool_input: call.args ?? {}, tool_use_id: `t${t}c${c}` } }));
      const denied: (string | undefined)[] = [];
      for (const { tool } of calls) {
        const r = await fire({ ...base, ...tool, hook_event_name: 'PreToolUse' });
        denied.push(r.hookSpecificOutput?.permissionDecision === 'deny' ? r.hookSpecificOutput.permissionDecisionReason : undefined);
      }
      for (const { call, c, tool } of calls) {
        let result = denied[c];
        if (result === undefined && call.raises !== undefined) {
          result = call.raises;
          seen += ctx(await fire({ ...base, ...tool, hook_event_name: 'PostToolUseFailure', error: call.raises }));
        } else if (result === undefined) {
          result = JSON.stringify(call.returns ?? null);
          seen += ctx(await fire({ ...base, ...tool, hook_event_name: 'PostToolUse', tool_response: call.returns ?? null }));
        }
        out.toolResults.push({ turn: t, call: c, executed: denied[c] === undefined, result });
        seen += result;
      }
    }
  } catch (e) {
    out.raised = (e as Error).constructor.name;
  }
  await new Promise((ok) => setImmediate(ok)); // warnings are emitted on the next tick
  process.off('warning', onWarning);
  return { out, client, close };
}

for (const sc of scenarios) {
  test(sc.id, async () => {
    const run = await drive(sc, false);
    try {
      if ('strict_raised' in sc.expect) {
        const strict = await drive(sc, true);
        await strict.close();
        run.out.strictRaised = strict.out.raised;
      }
      await check(sc, run.out, run.client);
    } finally {
      await run.close();
    }
  });
}
