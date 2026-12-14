// Withsay for OpenCode: forwards every bus event to `withsay hook opencode event` and, on
// compaction, injects the active errata. All logic lives in the Rust binary.
//
// Install: copy to .opencode/plugins/ (project) or ~/.config/opencode/plugins/ (global);
// older OpenCode releases use the singular `plugin/` directory.
// Minimum OpenCode: the plugin API as of sst/opencode commit 3efc95b (event bus with
// `session.idle {sessionID}`, `client.session.messages`). `session.idle` is deprecated but still
// emitted. UNCONFIRMED against vendor docs: the `experimental.session.compacting` hook and its
// `(input, output)` signature with `output.context: string[]`, and the `{info, parts}` shape of
// `session.messages` entries.
import type { Plugin } from "@opencode-ai/plugin"

// Spawns withsay without a shell; the event goes in on stdin, never into a command string.
async function run(args: string[], cwd: string, stdin?: string): Promise<string> {
  try {
    const proc = Bun.spawn(["withsay", ...args], {
      cwd,
      stdin: stdin === undefined ? "ignore" : new Blob([stdin]),
      stdout: "pipe",
      stderr: "ignore",
    })
    const out = await new Response(proc.stdout).text()
    await proc.exited
    return out
  } catch {
    return "" // withsay not installed or failed: never break the session.
  }
}

async function lastAssistantMessage(client: any, sessionID: string): Promise<string | null> {
  try {
    const res = await client.session.messages({ path: { id: sessionID } })
    const messages: any[] = res?.data ?? []
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i]
      if (m?.info?.role !== "assistant") continue
      return (m.parts ?? [])
        .filter((p: any) => p?.type === "text")
        .map((p: any) => p.text)
        .join("\n")
    }
  } catch {}
  return null
}

export const Withsay: Plugin = async ({ client, directory }) => ({
  // Every event spawns one process, including streaming `message.part.updated`.
  event: async ({ event }) => {
    const message =
      event.type === "session.idle"
        ? await lastAssistantMessage(client, (event as any).properties?.sessionID)
        : null
    const line = JSON.stringify({ event, cwd: directory, last_assistant_message: message })
    await run(["hook", "opencode", "event"], directory, line + "\n")
  },
  "experimental.session.compacting": async (_input: unknown, output: { context: string[] }) => {
    const text = await run(["errata", "--inject", "opencode"], directory)
    if (text.trim()) output?.context?.push(text)
  },
})
