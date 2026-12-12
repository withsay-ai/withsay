//! Golden tests. Fixtures under tests/fixtures are the Claude Code hooks reference examples, verbatim.

use insta::{assert_debug_snapshot, assert_snapshot};
use withsay_core::{Harness, HookEvent, HookReply};
use withsay_hooks::{PreCompactInput, parse, render};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn cc(event_arg: &str, input: &str) -> HookEvent {
    parse(Harness::ClaudeCode, event_arg, input.as_bytes()).unwrap()
}

fn cc_fixture(name: &str) -> HookEvent {
    cc(name, &fixture(name))
}

#[test]
fn parse_stop() {
    assert_debug_snapshot!(cc_fixture("stop"));
}

#[test]
fn parse_subagent_stop_prefers_agent_transcript() {
    assert_debug_snapshot!(cc_fixture("subagent-stop"));
}

#[test]
fn parse_subagent_stop_falls_back_to_transcript_path() {
    let input = fixture("subagent-stop").replace("\"agent_transcript_path\"", "\"x\"");
    let HookEvent::Stop {
        transcript_path, ..
    } = cc("subagent-stop", &input)
    else {
        panic!()
    };
    assert_eq!(
        transcript_path.unwrap().to_str(),
        Some("~/.claude/projects/.../abc123.jsonl")
    );
}

#[test]
fn parse_stop_null_message_and_prompt_id() {
    let input = r#"{"session_id":"s","cwd":"/r","hook_event_name":"Stop","stop_hook_active":false,
        "last_assistant_message":null,"prompt_id":"p1"}"#;
    let HookEvent::Stop { message, turn, .. } = cc("stop", input) else {
        panic!()
    };
    assert_eq!((message, turn.as_deref()), (None, Some("p1")));
}

#[test]
fn parse_session_start() {
    assert_debug_snapshot!(cc_fixture("session-start"));
}

#[test]
fn parse_post_write_write() {
    assert_debug_snapshot!(cc_fixture("post-write"));
}

#[test]
fn parse_post_write_edit() {
    let input = r#"{"session_id":"s","cwd":"/r","hook_event_name":"PostToolUse","tool_name":"Edit",
        "tool_input":{"file_path":"/r/a.rs","old_string":"a","new_string":"b"},"tool_response":{}}"#;
    assert_debug_snapshot!(cc("post-write", input));
}

#[test]
fn parse_post_write_other_tool_is_noop() {
    let input = fixture("post-write").replace("\"Write\"", "\"Bash\"");
    assert!(matches!(cc("post-write", &input), HookEvent::Noop { .. }));
}

#[test]
fn parse_post_write_missing_field_is_err() {
    let input = fixture("post-write").replace("\"content\"", "\"x\"");
    assert!(parse(Harness::ClaudeCode, "post-write", input.as_bytes()).is_err());
}

#[test]
fn parse_pre_compact_and_task_completed_are_noop() {
    assert_debug_snapshot!(cc_fixture("pre-compact"));
    assert_debug_snapshot!(cc_fixture("task-completed"));
}

#[test]
fn pre_compact_input_struct_deserializes() {
    let i: PreCompactInput = serde_json::from_str(&fixture("pre-compact")).unwrap();
    assert_eq!(
        (i.trigger.as_str(), i.common.hook_event_name.as_str()),
        ("manual", "PreCompact")
    );
}

#[test]
fn unknown_event_is_noop_even_with_garbage_stdin() {
    assert_eq!(
        parse(Harness::ClaudeCode, "instructions-loaded", b"not json").unwrap(),
        HookEvent::Noop {
            harness: Harness::ClaudeCode,
            name: "instructions-loaded".into()
        }
    );
}

#[test]
fn malformed_input_is_err() {
    for arg in ["stop", "subagent-stop", "session-start", "post-write"] {
        assert!(
            parse(Harness::ClaudeCode, arg, b"{not json").is_err(),
            "{arg}"
        );
        assert!(parse(Harness::ClaudeCode, arg, b"").is_err(), "{arg}");
        // Missing the required session_id/cwd.
        assert!(
            parse(Harness::ClaudeCode, arg, br#"{"hook_event_name":"Stop"}"#).is_err(),
            "{arg}"
        );
    }
}

fn stop_event(harness: Harness) -> HookEvent {
    HookEvent::Stop {
        harness,
        session: "s".into(),
        cwd: "/r".into(),
        message: None,
        turn: None,
        agent_id: None,
        agent_type: None,
        transcript_path: None,
        stop_hook_active: false,
        subagent: false,
    }
}

fn block(reason: &str) -> HookReply {
    HookReply::Block {
        reason: reason.into(),
    }
}

#[test]
fn render_claude_code_table() {
    let stop = stop_event(Harness::ClaudeCode);
    let start = cc_fixture("session-start");
    let write = cc_fixture("post-write");
    let noop = |name: &str| HookEvent::Noop {
        harness: Harness::ClaudeCode,
        name: name.into(),
    };
    let ctx = HookReply::Context {
        text: "Erratum r_0001".into(),
    };
    let rows = [
        (render(&stop, &HookReply::Allow), "{}"),
        (
            render(&stop, &block("r")),
            r#"{"decision":"block","reason":"r"}"#,
        ),
        (
            render(&start, &ctx),
            r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"Erratum r_0001"}}"#,
        ),
        (render(&start, &HookReply::Allow), "{}"),
        (
            render(&write, &block("r")),
            r#"{"decision":"block","reason":"r"}"#,
        ),
        (render(&write, &HookReply::Allow), "{}"),
        (render(&noop("pre-compact"), &block("r")), ""),
        (render(&noop("pre-compact"), &HookReply::Allow), ""),
        (render(&noop("task-completed"), &block("r")), "{}"),
        // Any other combination renders as Allow.
        (render(&stop, &ctx), "{}"),
        (render(&start, &block("r")), "{}"),
        (render(&write, &ctx), "{}"),
    ];
    for (got, want) in &rows {
        assert_eq!(got, want);
    }
    assert_snapshot!(
        rows.iter()
            .map(|(g, _)| g.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn render_escapes_reason() {
    let reason = "Claim \"tests pass\" contradicted:\n2 failed\t\\ end";
    let out = render(&stop_event(Harness::ClaudeCode), &block(reason));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (v["decision"].as_str(), v["reason"].as_str()),
        (Some("block"), Some(reason))
    );
}

// --- Codex [v0.3]: input fields per developers.openai.com/codex/hooks (checked 2026-12-10).

#[test]
fn parse_codex_stop() {
    let input = r#"{"session_id":"thr_123","transcript_path":null,"cwd":"/workspace","hook_event_name":"Stop",
        "model":"gpt-5","permission_mode":"default","turn_id":"turn_7","stop_hook_active":false,
        "last_assistant_message":"All tests pass."}"#;
    assert_debug_snapshot!(parse(Harness::Codex, "stop", input.as_bytes()).unwrap());
}

#[test]
fn codex_session_start_and_unhandled_events() {
    let start = r#"{"session_id":"thr_123","cwd":"/workspace","hook_event_name":"SessionStart","source":"compact"}"#;
    assert!(matches!(
        parse(Harness::Codex, "session-start", start.as_bytes()).unwrap(),
        HookEvent::SessionStart { source, .. } if source == "compact"
    ));
    for arg in ["post-compact", "post-write"] {
        assert!(
            matches!(
                parse(Harness::Codex, arg, b"{}").unwrap(),
                HookEvent::Noop { .. }
            ),
            "{arg}"
        );
    }
}

#[test]
fn render_codex() {
    let stop = stop_event(Harness::Codex);
    assert_eq!(render(&stop, &HookReply::Allow), "{}");
    assert_eq!(
        render(&stop, &block("r")),
        r#"{"decision":"block","reason":"r"}"#
    );
}

// --- OpenCode [v0.3]: the shim's line, `{"event": <bus event>, "cwd", "last_assistant_message"}`.

#[test]
fn parse_opencode_idle_is_stop() {
    let input = r#"{"event":{"type":"session.idle","properties":{"sessionID":"ses_1"}},"cwd":"/r",
        "last_assistant_message":"Done; all tests pass."}"#;
    assert_debug_snapshot!(parse(Harness::OpenCode, "event", input.as_bytes()).unwrap());
}

#[test]
fn parse_opencode_other_events() {
    let other = r#"{"event":{"type":"message.part.updated","properties":{}},"cwd":"/r","last_assistant_message":null}"#;
    assert!(matches!(
        parse(Harness::OpenCode, "event", other.as_bytes()).unwrap(),
        HookEvent::Noop { .. }
    ));
    let no_session = r#"{"event":{"type":"session.idle","properties":{}},"cwd":"/r"}"#;
    assert!(parse(Harness::OpenCode, "event", no_session.as_bytes()).is_err());
    assert!(parse(Harness::OpenCode, "event", b"garbage").is_err());
}

#[test]
fn render_opencode_is_always_empty_object() {
    let stop = stop_event(Harness::OpenCode);
    assert_eq!(render(&stop, &block("r")), "{}");
    assert_eq!(render(&stop, &HookReply::Allow), "{}");
}
