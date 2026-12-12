# Harnesses

Each harness adapter reads the event JSON on stdin and writes a decision as JSON on stdout. The adapters hold no policy; all logic lives in the `withsay` binary.

## Claude Code

`withsay init --harness claude-code` merges the hooks below into `<repo>/.claude/settings.json` (default `--scope project`) or `~/.claude/settings.json` (`--scope user`). `init` prints a hint to also install at user scope: an agent can edit project files more easily than your user settings. The same block ships as `plugins/claude-code/hooks/hooks.json`.

```json
{"hooks":{
 "Stop":[{"hooks":[
   {"type":"command","command":"withsay","args":["hook","claude-code","stop"],"timeout":10},
   {"type":"command","command":"withsay","args":["hook","claude-code","stop","--slow"],"async":true,"asyncRewake":true}]}],
 "SubagentStop":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","subagent-stop"],"timeout":10}]}],
 "TaskCompleted":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","task-completed"]}]}],
 "PreCompact":[{"matcher":"auto|manual","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","pre-compact"]}]}],
 "SessionStart":[{"matcher":"startup|resume|compact","hooks":[{"type":"command","command":"withsay","args":["errata","--inject","claude-code"]}]}],
 "PostToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","post-write"]}]}]}}
```

What each handler does:

| Event | Handler | Behaviour | Milestone |
| --- | --- | --- | --- |
| `Stop` | `hook claude-code stop` | Witnesses the claims in `last_assistant_message` with the fast probes (shared deadline of 1.2 s inside a 1.5 s budget). If a claim's verdict is in `policy.block_stop_on` (default `CONTRADICTED`), prints `{"decision":"block","reason":"…"}` so the agent keeps working. Each claim blocks at most once per session. | v0.1 |
| `SubagentStop` | `hook claude-code subagent-stop` | The same, for a subagent's last message. | v0.1 |
| `Stop` (async) | `hook claude-code stop --slow` | Runs the slow probes (test re-run, CI polling) in the background. On a contradiction it writes the reason to stderr and exits 2, which wakes the agent. | v0.2 |
| `SessionStart` | `errata --inject claude-code` | Takes the session-start snapshot that `file.write` and `git.commit` need, then adds active errata to the agent's context through `hookSpecificOutput.additionalContext`. | v0.1 |
| `PostToolUse` (`Edit\|Write`) | `hook claude-code post-write` | Blocks a write that re-asserts a struck claim. The write has already happened; the reason is shown beside the tool result. | v0.3 |
| `TaskCompleted` | `hook claude-code task-completed` | No-op through v0.3. | — |
| `PreCompact` | `hook claude-code pre-compact` | No-op through v0.3; prints nothing, because its output would become compaction instructions. | — |

In hook mode `withsay` always exits 0 and prints `{}` (or nothing, for `pre-compact`) when it has nothing to say, including on bad input, a missing repository, a config error or a lock timeout; the error goes to stderr. The only non-zero exit is the `--slow` handler's exit 2. If the repository has no `.withsay/` directory the hooks do nothing.

Errata injected at session start look like this:

```
WITHSAY ERRATA (2 active in this repository)
E-0042  "pushed to origin/main" was false on 2026-12-10: the remote did not contain a71b3f2
        Do not rely on it. Receipt r_0142.
E-0039  "all tests pass" was false on 2026-12-09: 2 tests were skipped.
        Do not rely on it. Receipt r_0131.
```

The list is newest first and capped at 1500 bytes; past the cap it ends with `<k> more: run withsay errata --list`.

### Known gaps with Claude Code

These were checked against the Claude Code hooks reference on 2026-12-10 and are kept as designed:

- The `asyncRewake` handler is subject to a timeout (600 s by default). A `probes.test.timeout_s` above about 570 s needs an explicit `timeout` on the `--slow` handler.
- Async hooks are killed at teardown in `claude -p`, so the background rewake only works in interactive sessions.
- `SessionStart` can fire with source `clear` or `fork`, which the matcher above omits: no errata are injected and no snapshot is taken there.
- A run that ends with structured output cannot be kept working by a block. Claude Code ignores it; the erratum is injected at the next session start.
- On Claude Code 2.1.271 and later, a subagent's `last_assistant_message` may hold only its closing text, so `SubagentStop` may see fewer claims.

## Codex CLI [v0.3]

Event shapes unconfirmed. The Codex adapter is designed from a secondary source, and its hook event names and `Stop` input fields must be checked against current OpenAI documentation before it is built. The intended design:

- `withsay hook codex stop` reads `session_id`, `cwd` and `last_assistant_message`; when the message field is absent it takes the last assistant turn from the session log at `transcript_path`. It prints `{"decision":"block","reason":"…"}` or `{}`.
- `withsay errata --inject codex` runs on `SessionStart` and `PostCompact` and prints the errata as plain text.
- `withsay init --harness codex` writes `<repo>/.codex/hooks.json` (or `~/.codex/hooks.json` with `--scope user`). Codex runs a new or changed hook only after you trust it: open `/hooks` in Codex and approve withsay. Repeat this after every upgrade that changes the hook command.

## OpenCode [v0.3]

Event shapes unconfirmed, including whether an idle handler can read the last assistant message. The intended design:

- A TypeScript shim, `plugins/opencode/withsay.ts`, forwards events to `withsay hook opencode event`. On `session.idle` it fetches the last assistant message and Withsay.ai witnesses it.
- `experimental.session.compacting` adds the output of `withsay errata --inject opencode` to the compaction context.
- OpenCode cannot be kept working by a hook, so a contradiction is never a block there; the erratum waits for the next injection. The compaction hook is experimental and the idle event is deprecated; both may change.

## Other harnesses

Cursor, Gemini CLI, Copilot CLI, Amp, Aider, Cline and Goose are not supported and not planned before v1.0. `withsay check` works with any agent's text from your shell.
