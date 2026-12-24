#![cfg(unix)]
//! Cursor reads Claude Code's settings and runs the hooks it finds there.

use crate::support;

use serde_json::{Value, json};

/// Cursor also runs the hooks in Claude Code's settings, with its own
/// payload. The adapter must not take those for a Claude Code session's, or
/// a person with both open would have writes refused under a session that
/// does not exist. The events are as cursor-agent 2026.12.01 sent them, and
/// another session holds the file, so a decision would be a refusal.
#[test]
fn the_claude_code_adapter_ignores_an_event_cursor_sends_it() {
    const BOB: &str = "00000000-0000-4000-8000-00000000000b";
    const ID: &str = "00000000-0000-4000-8000-0000000000c1";
    let base = support::scratch_dir("ls-cursor");
    let (state, work) = (base.join("state"), base.join("work"));
    std::fs::create_dir(&work).unwrap();
    let daemon = support::coordinator(&state);
    support::git(&work, &["init", "--quiet", "-b", "main"]);
    let file = work.join("a.txt");
    let run = |event: &Value| {
        let output = support::hook_call(&state, "claude-code", "work", &work, &[], event);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        (line, output.stdout)
    };
    let (held, _) = run(&json!({
        "session_id": BOB, "cwd": work, "hook_event_name": "PreToolUse",
        "tool_name": "Write", "tool_use_id": "bob-1",
        "tool_input": {"file_path": file, "content": "bob\n"},
    }));
    assert_eq!(held["coverage"], "admitted", "{held}");
    for (name, tool) in [
        (
            "preToolUse",
            json!({"tool_name": "Write", "tool_use_id": "tool_0001",
                   "tool_input": {"content": "replacement\n", "file_path": file}}),
        ),
        ("sessionStart", json!({"is_background_agent": false})),
        (
            "postToolUse",
            json!({"tool_name": "Read", "tool_use_id": "tool_0002", "duration": 23.735,
                   "tool_input": {"file_path": file}, "tool_output": "{}"}),
        ),
    ] {
        let mut event = json!({
            "conversation_id": ID, "session_id": ID, "cursor_version": "2026.12.01-2cce722",
            "generation_id": "00000000-0000-4000-8000-0000000000e1", "hook_event_name": name,
            "model": "default", "transcript_path": null, "user_email": null,
            "workspace_roots": [work],
        });
        for (key, value) in tool.as_object().unwrap() {
            event[key] = value.clone();
        }
        let (line, stdout) = run(&event);
        assert!(stdout.is_empty(), "{name}: {stdout:?}");
        assert_eq!(line["coverage"], "unsupported", "{name}: {line}");
        assert!(
            line["detail"].as_str().unwrap().contains("Cursor"),
            "{line}"
        );
    }
    drop(daemon);
    let _ = std::fs::remove_dir_all(base);
}
