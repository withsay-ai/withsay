use crate::Harness;
use std::path::PathBuf;

/// What `withsay-hooks` translates harness input into.
#[derive(Debug, Clone, PartialEq)]
pub enum HookEvent {
    Stop {
        harness: Harness,
        session: String,
        cwd: PathBuf,
        /// Last assistant message.
        message: Option<String>,
        turn: Option<String>,
        agent_id: Option<String>,
        agent_type: Option<String>,
        transcript_path: Option<PathBuf>,
        stop_hook_active: bool,
        subagent: bool,
    },
    SessionStart {
        harness: Harness,
        session: String,
        cwd: PathBuf,
        source: String,
    },
    /// [v0.3]
    PostWrite {
        harness: Harness,
        session: String,
        cwd: PathBuf,
        path: PathBuf,
        new_text: String,
    },
    /// pre-compact, task-completed, anything unknown.
    Noop { harness: Harness, name: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookReply {
    /// Nothing to say.
    Allow,
    /// Keep the agent working.
    Block { reason: String },
    /// Add text to the model's context.
    Context { text: String },
}
