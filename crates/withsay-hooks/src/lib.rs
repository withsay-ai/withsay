//! withsay-hooks: translates harness hook JSON to `HookEvent` and `HookReply` back to stdout bytes.
//! Translation only: no config, no probes, no ledger, no filesystem access.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::PathBuf;
use withsay_core::{Harness, HookEvent, HookReply};

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error("bad hook input: {0}")]
    BadInput(String),
}

/// Fields every Claude Code (and Codex) hook input carries.
#[derive(Debug, Deserialize)]
pub struct Common {
    pub session_id: String,
    #[serde(default)]
    pub transcript_path: Option<String>,
    pub cwd: String,
    pub hook_event_name: String,
    #[serde(default)]
    pub prompt_id: Option<String>,
    /// Codex's turn id (Codex-specific; Claude Code sends `prompt_id`).
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub agent_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StopInput {
    #[serde(flatten)]
    pub common: Common,
    #[serde(default)]
    pub stop_hook_active: bool,
    #[serde(default)]
    pub last_assistant_message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SubagentStopInput {
    #[serde(flatten)]
    pub common: Common,
    #[serde(default)]
    pub stop_hook_active: bool,
    #[serde(default)]
    pub last_assistant_message: Option<String>,
    #[serde(default)]
    pub agent_transcript_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SessionStartInput {
    #[serde(flatten)]
    pub common: Common,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// Defined for completeness; `pre-compact` is a no-op (D12) and its input is never read.
#[derive(Debug, Deserialize)]
pub struct PreCompactInput {
    #[serde(flatten)]
    pub common: Common,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub custom_instructions: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PostToolUseInput {
    #[serde(flatten)]
    pub common: Common,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: serde_json::Value,
    #[serde(default)]
    pub tool_response: serde_json::Value,
    #[serde(default)]
    pub tool_use_id: Option<String>,
}

/// The line `plugins/opencode/withsay.ts` writes to `withsay hook opencode event`.
#[derive(Debug, Deserialize)]
pub struct OpenCodeInput {
    pub event: OpenCodeEvent,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub last_assistant_message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OpenCodeEvent {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub properties: serde_json::Value,
}

/// `event_arg` is the CLI's <event> ("stop", "subagent-stop", "session-start", "post-write", …).
/// Unknown `event_arg` → `Ok(HookEvent::Noop)` without reading stdin. Malformed JSON → `Err`.
pub fn parse(harness: Harness, event_arg: &str, stdin: &[u8]) -> Result<HookEvent, HookError> {
    use Harness::{ClaudeCode, Codex, OpenCode};
    let noop = || HookEvent::Noop {
        harness,
        name: event_arg.to_string(),
    };
    Ok(match (harness, event_arg) {
        // Codex Stop/SubagentStop/SessionStart inputs carry the same fields as Claude Code's
        // (developers.openai.com/codex/hooks, checked 2026-12-10).
        (ClaudeCode | Codex, "stop") => {
            let i: StopInput = json(stdin)?;
            stop(
                harness,
                i.common,
                i.last_assistant_message,
                None,
                i.stop_hook_active,
                false,
            )
        }
        (ClaudeCode | Codex, "subagent-stop") => {
            let i: SubagentStopInput = json(stdin)?;
            let t = i.agent_transcript_path;
            stop(
                harness,
                i.common,
                i.last_assistant_message,
                t,
                i.stop_hook_active,
                true,
            )
        }
        (ClaudeCode | Codex, "session-start") => {
            let i: SessionStartInput = json(stdin)?;
            HookEvent::SessionStart {
                harness,
                session: i.common.session_id,
                cwd: i.common.cwd.into(),
                source: i.source,
            }
        }
        (ClaudeCode, "post-write") => {
            let i: PostToolUseInput = json(stdin)?;
            let text_key = match i.tool_name.as_str() {
                "Write" => "content",
                "Edit" => "new_string",
                _ => return Ok(noop()),
            };
            let field = |k: &str| {
                i.tool_input[k].as_str().map(str::to_string).ok_or_else(|| {
                    HookError::BadInput(format!("{} tool_input.{k} missing", i.tool_name))
                })
            };
            HookEvent::PostWrite {
                harness,
                path: field("file_path")?.into(),
                new_text: field(text_key)?,
                session: i.common.session_id,
                cwd: i.common.cwd.into(),
            }
        }
        (OpenCode, "event") => {
            let i: OpenCodeInput = json(stdin)?;
            if i.event.kind != "session.idle" {
                return Ok(noop());
            }
            let session = i.event.properties["sessionID"].as_str();
            let (Some(session), Some(cwd)) = (session, i.cwd) else {
                return Err(HookError::BadInput(
                    "session.idle needs properties.sessionID and cwd".into(),
                ));
            };
            HookEvent::Stop {
                harness,
                session: session.to_string(),
                cwd: cwd.into(),
                message: i.last_assistant_message,
                turn: None,
                agent_id: None,
                agent_type: None,
                transcript_path: None,
                stop_hook_active: false,
                subagent: false,
            }
        }
        _ => noop(),
    })
}

fn json<T: DeserializeOwned>(stdin: &[u8]) -> Result<T, HookError> {
    serde_json::from_slice(stdin).map_err(|e| HookError::BadInput(e.to_string()))
}

fn stop(
    harness: Harness,
    c: Common,
    message: Option<String>,
    agent_transcript: Option<String>,
    stop_hook_active: bool,
    subagent: bool,
) -> HookEvent {
    HookEvent::Stop {
        harness,
        session: c.session_id,
        cwd: c.cwd.into(),
        message,
        turn: c.prompt_id.or(c.turn_id),
        agent_id: c.agent_id,
        agent_type: c.agent_type,
        transcript_path: agent_transcript.or(c.transcript_path).map(PathBuf::from),
        stop_hook_active,
        subagent,
    }
}

// Structs, not `json!`: serde_json sorts `json!` keys, the contract fixes field order.
#[derive(Serialize)]
struct Decision<'a> {
    decision: &'static str,
    reason: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpecificOutput<'a> {
    hook_specific_output: Specific<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Specific<'a> {
    hook_event_name: &'static str,
    additional_context: &'a str,
}

/// The exact bytes for stdout (no trailing newline). May be empty.
pub fn render(event: &HookEvent, reply: &HookReply) -> String {
    let harness = match event {
        HookEvent::Stop { harness, .. }
        | HookEvent::SessionStart { harness, .. }
        | HookEvent::PostWrite { harness, .. }
        | HookEvent::Noop { harness, .. } => *harness,
    };
    match (event, reply) {
        // OpenCode cannot be blocked; the erratum waits for the next compaction injection.
        _ if harness == Harness::OpenCode => "{}".into(),
        // Claude Code turns PreCompact stdout into compaction instructions. Codex's PreCompact
        // stdout handling is unconfirmed; withsay installs no Codex pre-compact hook.
        (HookEvent::Noop { name, .. }, _) if name == "pre-compact" => String::new(),
        (HookEvent::Stop { .. } | HookEvent::PostWrite { .. }, HookReply::Block { reason }) => {
            to(Decision {
                decision: "block",
                reason,
            })
        }
        (HookEvent::SessionStart { .. }, HookReply::Context { text }) => to(SpecificOutput {
            hook_specific_output: Specific {
                hook_event_name: "SessionStart",
                additional_context: text,
            },
        }),
        _ => "{}".into(),
    }
}

fn to(v: impl Serialize) -> String {
    serde_json::to_string(&v).expect("string-only structs always serialize")
}
