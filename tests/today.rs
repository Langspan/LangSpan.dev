#![cfg(unix)]
//! `langspan today` (roadmap H4) through the real CLI, hooks, daemon and
//! MCP adapter, in a real Git repository. "Yesterday" is everything before
//! a `--since` taken mid-test: the window's start is the simulated midnight.
//! The default window (local midnight) is covered by the core's tests with
//! an injected clock and by the adapter's unit tests.

use serde_json::{Value, json};
use std::{process::Command as Process, time::Duration};

use langspan::protocol::Request;
use langspan_core::{Command, Outcome, ToolResult};
use rmcp::model::CallToolRequestParams;
use rmcp::transport::TokioChildProcess;
use rmcp::{ServiceExt, model::ContentBlock};

#[allow(dead_code)] // Only the wall-clock wait and the process helpers are used here.
mod support;
use support::{HookRun, World};

impl World {
    fn new() -> Self {
        World::files("ls-today", &[("src/lib.rs", "pub fn lib() {}\n")]).committed()
    }
    fn today_json(&self, args: &[&str]) -> Value {
        self.json(&[&["today"], args].concat())["today"].take()
    }
    fn session_start(&self, session: &str) {
        let event = json!({"session_id": session, "cwd": self.work(),
                           "hook_event_name": "SessionStart", "source": "startup"});
        self.hook("claude-code", event);
    }
    fn write_call(&self, session: &str, call: &str, file: &str, stage: &str) -> HookRun {
        let input = json!({"file_path": self.work().join(file), "content": "x"});
        self.hook(
            "claude-code",
            self.tool_event(session, stage, call, "Write", input),
        )
    }
    fn edits(&self, session: &str, call: &str, file: &str) {
        self.claude_writes(session, call, file, &format!("// {session} {call}\n"));
    }
}

/// Now as RFC 3339 UTC, to the second, from the system's own `date`.
fn now_rfc3339() -> String {
    let output = Process::new("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn a_day_is_summarised_from_events_and_reading_it_acknowledges_nothing() {
    let mut w = World::new();
    w.start(&[]);
    let (alice, bob) = ("claude-code.alice", "claude-code.bob");
    w.session_start("alice");
    w.session_start("bob");
    w.edits("alice", "y1", "src/old.rs");
    assert!(
        w.write_call("bob", "y-hold", "src/held.rs", "PreToolUse")
            .decision()
            .is_none()
    );
    assert!(
        w.write_call("alice", "y-try", "src/held.rs", "PreToolUse")
            .decision()
            .as_deref()
            == Some("deny")
    );
    w.write_call("bob", "y-hold", "src/held.rs", "PostToolUse");
    // Midnight, in a second of its own: `--since` counts whole seconds.
    support::next_wall_second();
    let midnight = now_rfc3339();
    support::next_wall_second();
    w.claude_prompts("alice", "carry on with the parser");
    w.edits("alice", "t1", "src/a.rs");
    w.edits("alice", "t2", "src/b.rs");
    w.claude_prompts("alice", "carry on with the parser");
    w.edits("alice", "t3", "src/c.rs");
    w.edits("alice", "t4", "src/a.rs");
    w.claude_reads("bob", "t-hold-read", "src/lib.rs");
    assert!(
        w.write_call("bob", "t-hold", "src/lib.rs", "PreToolUse")
            .decision()
            .is_none()
    );
    assert!(
        w.write_call("alice", "t-try", "src/lib.rs", "PreToolUse")
            .decision()
            .as_deref()
            == Some("deny")
    );
    w.write_call("alice", "t-try", "src/lib.rs", "PreToolUse");
    let (code, out, _) = w.cli(&[
        "message",
        "work",
        "parse() now returns a Result",
        "--from",
        alice,
        "--to",
        bob,
        "--request-id",
        "m1",
    ]);
    assert_eq!(code, 0, "{out}");

    let today = w.today_json(&["work", "--since", &midnight]);
    let sessions = today["sessions"].as_array().unwrap();
    let alice_row = sessions
        .iter()
        .find(|row| row["session_id"] == alice)
        .unwrap_or_else(|| panic!("{today:#}"));
    assert_eq!(alice_row["files_edited"], 3, "{today:#}");
    assert_eq!(alice_row["prompts"], 2, "{today:#}");
    assert_eq!(alice_row["host"], "claude-code");
    assert_eq!(
        alice_row["files"],
        json!(["src/a.rs", "src/b.rs", "src/c.rs"])
    );
    assert_eq!(today["refusals"], json!({"conflict": 1}), "{today:#}");
    let held = today["open"]["admissions"].as_array().unwrap();
    assert!(
        held.iter()
            .any(|row| row["session_id"] == bob && row["paths"] == json!(["src/lib.rs"])),
        "{today:#}"
    );
    let messages = today["open"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{today:#}");
    assert_eq!(messages[0]["waiting_for"], json!([bob]));
    assert_eq!(today["truncated"], false);
    assert!(
        today["window"]["from_ms"].as_u64().unwrap() <= today["window"]["to_ms"].as_u64().unwrap()
    );

    let (code, text, _) = w.cli(&["today", "work", "--since", &midnight]);
    assert_eq!(code, 0, "{text}");
    assert!(text.lines().count() <= 40, "{text}");
    assert!(text.contains("claude-code.alice"), "{text}");
    assert!(text.contains("3 file(s) edited, 2 prompt(s)"), "{text}");
    assert!(text.contains("Refusals: 1 conflict"), "{text}");
    assert!(
        text.contains("Open: claude-code.bob holds \"src/lib.rs\""),
        "{text}"
    );
    assert!(
        text.contains("Open: message m1 to claude-code.bob not acknowledged"),
        "{text}"
    );

    let reply = w.claude_prompts("bob", "carry on with the parser");
    assert!(
        reply.told().contains("parse() now returns a Result"),
        "{reply:?}"
    );
    let after = w.today_json(&["work", "--since", &midnight]);
    assert!(
        after["open"]["messages"].as_array().unwrap().is_empty(),
        "{after:#}"
    );

    let everything = w.today_json(&["work", "--since", "1970-01-01T00:00:00Z"]);
    let alice_row = everything["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["session_id"] == alice)
        .unwrap()
        .clone();
    assert_eq!(alice_row["files_edited"], 4, "{everything:#}");
    assert_eq!(everything["refusals"], json!({"conflict": 2}));
    assert_eq!(
        w.today_json(&["--since", &midnight])["workspace_id"],
        Value::Null
    );
    let (code, text, _) = w.cli(&["today", "work"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.starts_with("Today in work (since 00:00)"), "{text}");

    let (code, _, err) = w.cli(&["today", "work", "--since", "yesterday"]);
    assert_eq!(code, 1);
    assert!(err.contains("RFC 3339"), "{err}");
    let (code, out, _) = w.cli(&["today", "nowhere", "--since", &midnight]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("unknown_workspace") || out.contains("no workspace"),
        "{out}"
    );

    w.stop();
    let (code, _, err) = w.cli(&["today", "work", "--since", &midnight]);
    assert_eq!(code, 1, "the coordinator is down");
    assert!(err.contains("coordination unavailable"), "{err}");
    w.start(&[]);
    w.edits("alice", "t5", "src/d.rs");
    let restarted = w.today_json(&["work", "--since", &midnight]);
    let alice_row = restarted["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["session_id"] == alice)
        .unwrap()
        .clone();
    assert_eq!(alice_row["files_edited"], 4, "{restarted:#}");
    assert_eq!(
        restarted["undated"],
        Value::Null,
        "every generation is anchored"
    );
}

#[test]
fn today_requests_match_the_committed_golden_vectors() {
    let vectors: &[&[u8]] = &[
        include_bytes!("../fixtures/today-request-v3.json"),
        include_bytes!("../fixtures/today-every-workspace-request-v3.json"),
    ];
    for wire in vectors {
        let request: Request = serde_json::from_slice(wire).unwrap();
        assert_eq!(request.version, langspan::protocol::OLDEST_PROTOCOL_VERSION);
        assert_eq!(langspan::protocol::encode(&request).unwrap(), *wire);
    }
    let request: Request = serde_json::from_slice(vectors[0]).unwrap();
    assert!(matches!(
        &request.command,
        Command::Today { workspace_id: Some(id), from_ms: 1_795_564_800_000 } if id == "demo"
    ));
    let request: Request = serde_json::from_slice(vectors[1]).unwrap();
    assert!(matches!(
        request.command,
        Command::Today {
            workspace_id: None,
            from_ms: 0
        }
    ));
    let unknown =
        String::from_utf8_lossy(vectors[1]).replace(r#""from_ms":0"#, r#""from_ms":0,"x":1"#);
    assert!(serde_json::from_str::<Request>(&unknown).is_err());
}

fn call(state: &std::path::Path, id: &str, command: Command) -> Outcome {
    let request = Request::new(id, command);
    langspan::ipc::client::call(state, &request)
        .unwrap()
        .outcome
}

#[tokio::test]
async fn the_mcp_answer_stays_within_a_briefing_with_twenty_sessions() {
    let mut w = World::new();
    w.start(&[]);
    let state = w.state_dir();
    let root = w.work().to_string_lossy().into_owned();
    let since = now_rfc3339();
    tokio::task::spawn_blocking(support::next_wall_second)
        .await
        .unwrap();
    let setup = {
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            call(
                &state,
                "w",
                Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root,
                },
            );
            for index in 0..20 {
                let session = format!("codex.session-with-a-long-name-{index:02}");
                call(
                    &state,
                    &format!("s{index}"),
                    Command::SessionRegister {
                        session_id: session.clone(),
                        workspace_id: "work".into(),
                        parent: None,
                        headless: false,
                    },
                );
                for file in 0..12 {
                    let outcome = call(
                        &state,
                        &format!("o{index}-{file}"),
                        Command::Observe {
                            session_id: session.clone(),
                            operation_id: format!("op{index}-{file}"),
                            source: "test".into(),
                            tool: "Edit".into(),
                            paths: vec![format!(
                                "src/a/rather/deep/module/path/number_{file:02}.rs"
                            )],
                            result: ToolResult::Succeeded,
                            lease_id: None,
                        },
                    );
                    assert!(matches!(outcome, Outcome::Observed { .. }), "{outcome:?}");
                }
            }
        })
    };
    setup.await.unwrap();
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    command.arg("mcp").arg("--state-dir").arg(&state);
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let request = CallToolRequestParams::new("langspan_today").with_arguments(
        json!({"workspace_id": "work", "since": since})
            .as_object()
            .unwrap()
            .clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(10), client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let text: String = result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .collect();
    assert!(text.len() <= 2400, "{} bytes:\n{text}", text.len());
    assert!(text.starts_with("LangSpan daily summary."), "{text}");
    assert!(
        text.contains("coordination data"),
        "labelled as data: {text}"
    );
    assert!(text.contains("12 file(s) edited"), "{text}");
    assert!(
        text.contains("more line(s) not shown"),
        "what was cut is said: {text}"
    );
    let request = CallToolRequestParams::new("langspan_today").with_arguments(
        json!({"workspace_id": "work", "since": "2999-01-01T00:00:00Z"})
            .as_object()
            .unwrap()
            .clone(),
    );
    let future = client.call_tool(request).await.unwrap();
    assert_eq!(
        future.is_error,
        Some(true),
        "a window starting after now: {future:?}"
    );
    client.cancel().await.unwrap();
    w.stop();
}
