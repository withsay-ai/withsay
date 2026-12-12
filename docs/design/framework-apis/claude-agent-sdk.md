# Claude Agent SDK: hook API notes for a withsay adapter

Checked 2026-12-10 against installed source only. No agent session was run, no API key was used, and `~/.claude` was not touched.

## Versions checked

| Package | Version | Bundled Claude Code CLI | Runtime floor |
|---|---|---|---|
| `claude-agent-sdk` (PyPI) | 0.2.191 | 2.1.341 (`claude_agent_sdk/_cli_version.py`) | Python >=3.10 (`METADATA`) |
| `@anthropic-ai/claude-agent-sdk` (npm) | 0.3.341 | 2.1.341 (`manifest.json` `version`) | Node >=18.14.0 (`package.json` `engines`); peers `zod ^4.0.0`, `@anthropic-ai/sdk >=0.93.0`, `@modelcontextprotocol/sdk ^1.29.0` |

Checks used Python 3.14.3 with mypy 2.4.1, and Node 25.5.0 with tsc 7.0.2.

Paths below are shortened like this:
- `PY/` = `target/py-cas/lib/python3.14/site-packages/claude_agent_sdk/`
- `TS/` = `target/js-cas/node_modules/@anthropic-ai/claude-agent-sdk/`

**Pinned ranges:** `claude-agent-sdk>=0.2.191,<0.3` and `"@anthropic-ai/claude-agent-sdk": ">=0.3.341 <0.4.0"`. Both SDKs are 0.x and ship a new CLI with each release, so keep the upper bound and re-check this file when you raise it.

**Labels used in this file:**
- **VERIFIED**: read in the installed source or types.
- **DOC-ONLY**: stated in an SDK docstring. The behaviour itself lives in the bundled CLI binary and was not exercised.
- **UNTESTED**: an inference that was not run.
- **DIFFERS-FROM-REPORT**: contradicts or sharpens `docs/source/expansion-report.md`.

## 1. Hook configuration shape

| Fact | Python | TypeScript | Status |
|---|---|---|---|
| Option | `ClaudeAgentOptions.hooks: dict[HookEvent, list[HookMatcher]] \| None` (`PY/types.py:2823`) | `Options.hooks?: Partial<Record<HookEvent, HookCallbackMatcher[]>>` (`TS/sdk.d.ts:1921`) | VERIFIED |
| Matcher | `@dataclass HookMatcher(matcher: str\|None=None, hooks: list[HookCallback]=[], timeout: float\|None=None` (seconds, default 60)`, on_failure: "continue"\|"block"\|None=None)` (`PY/types.py:881`) | `interface HookCallbackMatcher { matcher?: string; hooks: HookCallback[]; timeout?: number /*s*/; onFailure?: 'continue'\|'block' }` (`TS/sdk.d.ts:1064`) | VERIFIED |
| `on_failure`/`onFailure` | Ignored on Stop, SubagentStop, TaskCompleted and TeammateIdle (`PY/types.py:893-904`, `TS/sdk.d.ts:1069-1078`) | same | VERIFIED (docstring) |
| Callback | `Callable[[HookInput, str \| None, HookContext], Awaitable[HookJSONOutput]]`; `HookContext = {signal: None}` (`PY/types.py:859-878`) | `(input: HookInput, toolUseID: string \| undefined, options: {signal: AbortSignal}) => Promise<HookJSONOutput>` (`TS/sdk.d.ts:1057`) | VERIFIED |
| Async required? | **Yes.** The dispatcher does `hook_output = await callback(input, tool_use_id, {"signal": None})` (`PY/_internal/query.py:713`). A plain `def` that returns a dict raises a `TypeError` when awaited. | **Yes, by type.** The return type is `Promise<HookJSONOutput>`, so write the callback as `async`. | VERIFIED |
| Python key rename | `continue_` and `async_` are rewritten to `continue` and `async` before they go to the CLI (`PY/_internal/query.py:143-159`) | n/a | VERIFIED |
| Hooks need streaming mode | Hooks register only in streaming mode, and both `query()` and `ClaudeSDKClient` always stream internally (`PY/_internal/query.py:345-350`, `PY/_internal/client.py:142`, `PY/client.py:210`) | — | VERIFIED |
| Event keys at runtime | Event keys go to the CLI as-is. Nothing at runtime checks them against `HookEvent` (`PY/types.py:2595-2613`, `PY/_internal/query.py:352-376`) | — | VERIFIED |

## 2. Events available

| Event | Python `HookEvent` (`PY/types.py:325`) | TS `HookEvent` / `HOOK_EVENTS` (`TS/sdk.d.ts:1052,1087`) |
|---|---|---|
| Stop, SubagentStop, PreCompact, PostToolUse, PreToolUse, PostToolUseFailure, UserPromptSubmit, Notification, SubagentStart, PermissionRequest | yes | yes |
| **SessionStart, SessionEnd, PostCompact, TaskCompleted**, StopFailure, PostToolBatch, Setup, TeammateIdle, TaskCreated, CwdChanged, FileChanged, others (35 in total) | **no** (`HookEvent` has 10 members; there is no `SessionStartHookInput`) | yes |

- **DIFFERS-FROM-REPORT (sharper).** The report (line 20) says, citing secondary sources, that "SessionStart and SessionEnd are TypeScript-only". That is VERIFIED at the type level, but more is missing from Python: PostCompact and TaskCompleted are also TS-only. withsay's plugin registers both SessionStart and TaskCompleted (`plugins/claude-code/hooks/hooks.json`). Python does still export `SessionStartHookSpecificOutput` (`PY/types.py:609`) without a matching event.
- **UNTESTED:** an untyped Python `"SessionStart"` key would probably work. The keys pass through unchecked, and the same CLI 2.1.341 serves TS callbacks for SessionStart. It needs `# type: ignore` and has not been run.
- Neither SDK has a `PreCompactHookSpecificOutput` or `PostCompactHookSpecificOutput` (0 matches in either file). **PreCompact cannot inject context.** VERIFIED.

## 3. Input fields (all snake_case, the same as Claude Code command-hook stdin)

| Field | Python | TypeScript | Status |
|---|---|---|---|
| Base: `session_id`, `transcript_path` (required str), `cwd`, `permission_mode?`, `prompt_id?`, `effort?` | `BaseHookInput` (`PY/types.py:348`) | `BaseHookInput` (`TS/sdk.d.ts:193`), which also has `agent_id?` and `agent_type?` | VERIFIED |
| `hook_event_name` | on each input type | on each input type | VERIFIED |
| Stop: `stop_hook_active: bool`, `last_assistant_message?: str`, `background_tasks?`, `session_crons?` | `StopHookInput` (`PY/types.py:471`) | `StopHookInput` (`TS/sdk.d.ts:10958`) | VERIFIED |
| SubagentStop: the Stop fields plus required `agent_id`, `agent_type`, `agent_transcript_path` | `PY/types.py:486` | `TS/sdk.d.ts:10996` | VERIFIED |
| PostToolUse: `tool_name`, `tool_input`, `tool_response`, `tool_use_id`, `duration_ms?` (TS also `mcp_server?`) | `PY/types.py:398` | `TS/sdk.d.ts:2927` | VERIFIED |
| Write/Edit `tool_input`: `file_path`, `content` / `file_path`, `old_string`, `new_string` | — | `FileWriteInput` / `FileEditInput` (`TS/sdk-tools.d.ts:869,909`) | VERIFIED |
| PreCompact: `trigger: 'manual'\|'auto'`, `custom_instructions: str\|None` | `PY/types.py:502` | `TS/sdk.d.ts:2957` | VERIFIED |
| SessionStart: `source: 'startup'\|'resume'\|'clear'\|'compact'\|'fork'`, `model?`, `agent_type?`, others | not available | `TS/sdk.d.ts:7677` | VERIFIED |
| UserPromptSubmit: `prompt` (TS also `source?`, `session_title?`) | `PY/types.py:425` | `TS/sdk.d.ts:11306` | VERIFIED |
| `tool_use_id` (2nd callback argument) | `str \| None` | `string \| undefined` | VERIFIED |

## 4. Output: blocking a Stop and injecting context

Both SDKs define `HookJSONOutput = AsyncHookJSONOutput | SyncHookJSONOutput` (`PY/types.py:801-856`, `TS/sdk.d.ts:155,11026`).

**`SyncHookJSONOutput` fields:**
- `continue` (written `continue_` in Python)
- `suppressOutput`
- `stopReason`
- `decision`: `"block"` in Python; `'approve' | 'block'` in TS
- `systemMessage`
- `reason`
- `hookSpecificOutput`
- TS only: `terminalSequence`

**What each output does:**

| Goal | Return | Status |
|---|---|---|
| Block a Stop or SubagentStop and send the agent back | `{"decision": "block", "reason": "<why>"}`. `reason` is "feedback message for Claude" (`PY/types.py:820-832`). | Shape VERIFIED. Behaviour DOC-ONLY. |
| Non-blocking feedback that keeps the agent going | `{"hookSpecificOutput": {"hookEventName": "Stop", "additionalContext": "..."}}`. The docstring says the conversation continues so the model can act on it (`PY/types.py:655-675`, `TS` `StopHookSpecificOutput`). SubagentStop works the same way. | Shape VERIFIED. Behaviour DOC-ONLY. |
| Halt the agent entirely (the opposite of what withsay wants) | `{"continue": false, "stopReason": "..."}` | DOC-ONLY |
| Inject context at session start or resume (TS) | `{"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": "..."}}` (`TS/sdk.d.ts:7701`) | VERIFIED (TS) |
| Inject context per prompt (both) | `{"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": "..."}}` (`PY/types.py:587`) | VERIFIED |
| Inject after a tool call (both) | `PostToolUse` / `PreToolUse` `additionalContext` | VERIFIED |
| Async/background reply | `{"async": true, "asyncTimeout": ms}` (`async_` in Python) | VERIFIED |
| No opinion | `{}`. Returning `None` counts as a failure; with `on_failure="block"` it blocks (`PY/types.py:893-899`). | VERIFIED |

**Errata re-injection after compaction.** The report (line 289) says "errata re-injected after PreCompact". **DIFFERS-FROM-REPORT:** PreCompact has no context output, so the injection has to happen on a later event:
- **TS:** use a `SessionStart` callback (`source: 'compact'`) that returns `additionalContext`, the same as the plugin's `startup|resume|compact` matcher.
- **Python, option A:** pass the existing command hooks through `ClaudeAgentOptions.settings` (a path or inline JSON string, used as the CLI's `--settings` flag layer; `PY/types.py:2749`). This reuses `withsay errata --inject claude-code` unchanged. UNTESTED.
- **Python, option B:** set a flag in PreCompact, then return `additionalContext` from the next `UserPromptSubmit` or `PostToolUse`.

`asyncRewake`, which the plugin's `stop --slow` hook uses, exists only on **command** hooks in `Settings.hooks` (`TS/sdk.d.ts:8278`). Callback `AsyncHookJSONOutput` has no rewake equivalent. The slow path can only be carried over through `settings`, not as a callback. VERIFIED.

The report's note about the CLI before v2.1.273 discarding other hooks' decisions on a Stop timeout **cannot be verified from SDK source**: that logic is in the CLI binary. UNVERIFIED.

## 5. Compared with `crates/withsay-hooks/src/lib.rs`

The adapter can `json.dumps` / `JSON.stringify` the SDK input and pipe it to `withsay hook claude-code <event>`. Every Rust field is either present in the SDK or `#[serde(default)]`, and serde ignores the extra SDK fields such as `effort` and `background_tasks` (no `deny_unknown_fields`). The output keys `decision`, `reason`, `hookSpecificOutput.hookEventName` and `additionalContext` match `SyncHookJSONOutput` exactly.

**Mismatches and caveats:**

1. `render()` prints `""` for `pre-compact` (`lib.rs:260`). The SDK callback must return a dict, so the adapter has to map empty stdout to `{}`.
2. `withsay errata --inject` hard-codes `hookEventName: "SessionStart"` (`crates/withsay-cli/src/cmd.rs:786-837`). In Python, where there is no SessionStart, the adapter must rewrite it to the event actually fired, such as `UserPromptSubmit`. `inject` parses any input as `session-start`, and that works because `source` defaults to `""`.
3. `Common.turn_id` is not in either SDK. It is harmless (`Option`), and `prompt_id` is used first.
4. Python `StopHookInput` has no `agent_id` or `agent_type`; TS has them on the base type. Both are `Option` in Rust, so this is harmless.
5. `last_assistant_message` is optional in both SDKs. The adapter should fall back to `transcript_path` / `agent_transcript_path`, which `stop()` already does.
6. The plugin's `TaskCompleted` and `SessionStart` events have no Python callback event (§2).
7. Python `decision` is typed `"block"` only; TS also allows `'approve'`. withsay only emits `"block"`, so this is harmless.
8. `HookReply::Block` on `PostWrite` becomes PostToolUse `decision: "block"`. The tool has already run, so this only feeds the reason back to the model (DOC-ONLY, the same as Claude Code).

## 6. Skeletons (checked; copied verbatim from `target/`)

### TypeScript: `target/js-cas/skeleton.mts`

Command: `npx tsc --noEmit --strict --module nodenext --moduleResolution nodenext --target es2022 --skipLibCheck --types node skeleton.mts`. It exits 0.

```ts
import { spawnSync } from 'node:child_process';
import type {
  HookCallback,
  HookJSONOutput,
  Options,
} from '@anthropic-ai/claude-agent-sdk';

// Pipe the SDK's hook input (same snake_case JSON as Claude Code) into the existing CLI.
function withsay(args: string[], input: unknown): HookJSONOutput {
  const r = spawnSync('withsay', args, { input: JSON.stringify(input), encoding: 'utf8', timeout: 10_000 });
  const out = (r.stdout ?? '').trim();
  return out ? (JSON.parse(out) as HookJSONOutput) : {}; // render() prints "" for pre-compact
}

const stop: HookCallback = async (input) => {
  if (input.hook_event_name !== 'Stop') return {};
  if (input.stop_hook_active) { /* loop guard: withsay-core already reads this */ }
  return withsay(['hook', 'claude-code', 'stop'], input);
};
const subagentStop: HookCallback = async (input) =>
  input.hook_event_name === 'SubagentStop' ? withsay(['hook', 'claude-code', 'subagent-stop'], input) : {};
const postWrite: HookCallback = async (input) =>
  input.hook_event_name === 'PostToolUse' ? withsay(['hook', 'claude-code', 'post-write'], input) : {};
const preCompact: HookCallback = async (input) =>
  input.hook_event_name === 'PreCompact' ? withsay(['hook', 'claude-code', 'pre-compact'], input) : {};
const sessionStart: HookCallback = async (input) =>
  input.hook_event_name === 'SessionStart' ? withsay(['errata', '--inject', 'claude-code'], input) : {};

export const options: Options = {
  hooks: {
    Stop: [{ hooks: [stop], timeout: 10 }],
    SubagentStop: [{ hooks: [subagentStop], timeout: 10 }],
    PreCompact: [{ matcher: 'auto|manual', hooks: [preCompact] }],
    SessionStart: [{ matcher: 'startup|resume|compact', hooks: [sessionStart] }],
    PostToolUse: [{ matcher: 'Edit|Write', hooks: [postWrite] }],
  },
};

// Shape check of the reply types withsay emits.
const block: HookJSONOutput = { decision: 'block', reason: 'claim not verified' };
const ctx: HookJSONOutput = { hookSpecificOutput: { hookEventName: 'SessionStart', additionalContext: 'errata' } };
void block; void ctx;
```

### Python: `target/py-cas/skeleton.py`

`target/py-cas/bin/python -I skeleton.py` exits 0. It asserts the event set straight from `HookEvent` and runs the SDK's own `_hooks_to_internal_format`. `mypy --strict skeleton.py` reports no issues.

```python
import json
import subprocess
import typing
from typing import cast

from claude_agent_sdk import ClaudeAgentOptions, HookCallback, HookContext, HookInput, HookJSONOutput, HookMatcher
from claude_agent_sdk.types import HookEvent, _hooks_to_internal_format


def _withsay(args: list[str], data: HookInput) -> HookJSONOutput:
    # SDK input is the same snake_case JSON Claude Code pipes to command hooks.
    r = subprocess.run(["withsay", *args], input=json.dumps(data), capture_output=True, text=True, timeout=10)
    out = r.stdout.strip()
    reply: dict[str, typing.Any] = json.loads(out) if out else {}  # render() prints "" for pre-compact
    if "hookSpecificOutput" in reply:  # `errata --inject` hard-codes hookEventName "SessionStart"
        reply["hookSpecificOutput"]["hookEventName"] = data["hook_event_name"]
    return cast(HookJSONOutput, reply)


def _cb(*args: str) -> HookCallback:
    async def cb(data: HookInput, tool_use_id: str | None, ctx: HookContext) -> HookJSONOutput:
        return _withsay(list(args), data)  # shortcut: blocking subprocess in the event loop; use anyio.run_process for concurrency

    return cb


options = ClaudeAgentOptions(
    hooks={
        "Stop": [HookMatcher(hooks=[_cb("hook", "claude-code", "stop")], timeout=10)],
        "SubagentStop": [HookMatcher(hooks=[_cb("hook", "claude-code", "subagent-stop")], timeout=10)],
        "PreCompact": [HookMatcher(matcher="auto|manual", hooks=[_cb("hook", "claude-code", "pre-compact")])],
        "PostToolUse": [HookMatcher(matcher="Edit|Write", hooks=[_cb("hook", "claude-code", "post-write")])],
        # No typed SessionStart in Python: re-inject errata via UserPromptSubmit additionalContext
        # (or load plugins/claude-code/hooks JSON through `settings=`).
        "UserPromptSubmit": [HookMatcher(hooks=[_cb("errata", "--inject", "claude-code")])],
    }
)

if __name__ == "__main__":
    events = {a for t in typing.get_args(HookEvent) for a in typing.get_args(t)}
    print(sorted(events))
    assert "SessionStart" not in events and "Stop" in events
    assert options.hooks is not None
    internal = _hooks_to_internal_format(options.hooks)
    assert set(internal) <= events, set(internal) - events
    print({k: [(m["matcher"], len(m["hooks"]), m.get("timeout")) for m in v] for k, v in internal.items()})
```

The Python `UserPromptSubmit` stand-in fires on every prompt, not only after compaction, so the same errata will be re-sent each turn unless withsay de-duplicates them.

Neither skeleton calls `query()` or connects. Doing so would start the bundled CLI, which reads `~/.claude`.
