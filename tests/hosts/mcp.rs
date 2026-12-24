#![cfg(unix)]

use crate::support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use langspan::protocol::{MAX_FRAME_BYTES, Request, Response};
use langspan_core::{Command as Operation, FileKind, FileState, LeaseStatus, Outcome};
use rmcp::model::{CallToolRequestParams, CallToolResult, ProtocolVersion};
use rmcp::service::RunningService;
use rmcp::transport::TokioChildProcess;
use rmcp::{ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::{Instant, sleep, timeout};

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(150);

const DEADLINE: Duration = Duration::from_secs(10);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let path = support::scratch_dir("langspan-mcp");
        Self(path)
    }

    fn state_dir(&self) -> PathBuf {
        self.0.join("state")
    }

    fn workspace(&self) -> PathBuf {
        let workspace = self.0.join("workspace");
        fs::create_dir_all(workspace.join("src")).expect("create real workspace");
        fs::write(workspace.join("src/shared.rs"), "// shared test file\n")
            .expect("create real file for admission");
        workspace
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("MCP test directory cleanup failed: {error}");
        }
    }
}

struct Daemon(Child);

impl Daemon {
    async fn start(state_dir: &Path) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("daemon")
            .arg("--state-dir")
            .arg(support::socket_fits(state_dir))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start real LangSpan daemon");
        let mut daemon = Self(child);
        let deadline = Instant::now() + START_HANG;
        while !state_dir.join("daemon.sock").exists() {
            assert!(
                daemon.0.try_wait().expect("check daemon process").is_none(),
                "daemon exited before binding its socket"
            );
            assert!(Instant::now() < deadline, "daemon startup timed out");
            sleep(Duration::from_millis(10)).await;
        }
        daemon
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None))
            && let Err(error) = self.0.kill()
        {
            eprintln!("MCP test daemon termination failed: {error}");
        }
        if let Err(error) = self.0.wait() {
            eprintln!("MCP test daemon reap failed: {error}");
        }
    }
}

fn mcp_command(state_dir: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    command.arg("mcp").arg("--state-dir").arg(state_dir);
    command
}

fn child_transport(state_dir: &Path) -> TokioChildProcess {
    TokioChildProcess::new(mcp_command(state_dir)).expect("spawn real MCP stdio adapter")
}

async fn connect(state_dir: &Path) -> RunningService<RoleClient, ()> {
    timeout(DEADLINE, ().serve(child_transport(state_dir)))
        .await
        .expect("MCP initialization timed out")
        .expect("MCP initialization failed")
}

async fn call_tool(
    client: &RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> CallToolResult {
    let request = CallToolRequestParams::new(name)
        .with_arguments(arguments.as_object().expect("object arguments").clone());
    timeout(DEADLINE, client.call_tool(request))
        .await
        .expect("MCP tool request timed out")
        .expect("MCP tool protocol request failed")
}

fn response(result: CallToolResult) -> Response {
    assert_eq!(result.is_error, Some(false), "unexpected tool failure");
    serde_json::from_value(
        result
            .structured_content
            .expect("structured daemon response"),
    )
    .expect("tool result uses the shared response envelope")
}

async fn disconnect(client: RunningService<RoleClient, ()>) {
    timeout(DEADLINE, client.cancel())
        .await
        .expect("MCP shutdown timed out")
        .expect("MCP shutdown failed");
}

async fn call_ipc(state_dir: &Path, request_id: &str, command: Operation) -> Response {
    let state_dir = state_dir.to_path_buf();
    let request = Request::new(request_id, command);
    tokio::task::spawn_blocking(move || langspan::ipc::client::call(&state_dir, &request))
        .await
        .expect("independent IPC task")
        .expect("independent IPC request")
}

#[tokio::test]
async fn stdio_lists_typed_tools_and_reports_an_unavailable_daemon() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let client = connect(&state_dir).await;
    let tools = timeout(DEADLINE, client.list_all_tools())
        .await
        .expect("tools/list timed out")
        .expect("tools/list failed");
    let names: BTreeSet<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    if let Err(problem) = langspan::mcp::compare_tool_names(names.iter().copied()) {
        panic!("{problem}");
    }
    for (what, named) in [
        ("skill", langspan::cli::skill::tools()),
        ("task skills", langspan::cli::task_skills::tools()),
        ("guidance block", langspan::install::guidance::tools()),
    ] {
        assert!(!named.is_empty(), "{what}");
        for tool in named {
            assert!(
                names.contains(tool),
                "the {what} names {tool}, which is not listed"
            );
        }
    }
    for (name, words) in [
        (
            "langspan_commit_mine",
            &[
                "`running`",
                "wait until it ends and call again, or name it in `paths` to take it anyway",
                "langspan_adopt",
            ][..],
        ),
        ("langspan_my_changes", &["subagent that may still run"][..]),
    ] {
        let tool = tools.iter().find(|tool| tool.name == name).expect(name);
        let text = tool.description.as_deref().unwrap_or_default();
        for word in words {
            assert!(text.contains(word), "{name} does not say {word}");
        }
    }
    for tool in &tools {
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&json!(false)),
            "tool inputs reject unknown fields: {}",
            tool.name
        );
        if !matches!(
            tool.name.as_ref(),
            "langspan_status" | "langspan_show_message"
        ) {
            assert!(
                tool.input_schema["required"]
                    .as_array()
                    .expect("required argument list")
                    .contains(&json!("request_id")),
                "mutations require a caller-owned retry identity: {}",
                tool.name
            );
        }
    }

    let unavailable = call_tool(&client, "langspan_status", json!({})).await;
    assert_eq!(unavailable.is_error, Some(true));
    let error = unavailable
        .structured_content
        .expect("structured adapter error");
    assert_eq!(error["code"], "daemon_request_failed");
    assert!(
        !state_dir.exists(),
        "MCP must not create its own coordination store"
    );

    let invalid = CallToolRequestParams::new("langspan_admit").with_arguments(
        json!({"request_id":"bad-args", "session_id":"a", "paths":["src/shared.rs"],
               "ttl_ms":5000, "unexpected":true})
        .as_object()
        .expect("object")
        .clone(),
    );
    let rejected = timeout(DEADLINE, client.call_tool(invalid))
        .await
        .expect("invalid-argument response timed out")
        .expect("SDK returns typed argument errors as tool results");
    assert_eq!(rejected.is_error, Some(true));
    let rejected = serde_json::to_value(rejected).expect("serialize typed argument error");
    let diagnostic = rejected["content"][0]["text"]
        .as_str()
        .expect("typed argument diagnostic");
    assert!(
        diagnostic.contains("unknown field") && diagnostic.contains("unexpected"),
        "reject the extra field before daemon forwarding: {diagnostic}"
    );
    disconnect(client).await;
}

#[tokio::test]
async fn stdio_supports_current_discovery_lifecycle() {
    let directory = TestDirectory::new();
    let client = timeout(
        DEADLINE,
        ().serve_with_lifecycle(
            child_transport(&directory.state_dir()),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        ),
    )
    .await
    .expect("MCP discovery timed out")
    .expect("MCP discovery failed");
    let tools = timeout(DEADLINE, client.list_all_tools())
        .await
        .expect("discovery-lifecycle tools/list timed out")
        .expect("discovery-lifecycle tools/list failed");
    if let Err(problem) =
        langspan::mcp::compare_tool_names(tools.iter().map(|tool| tool.name.as_ref()))
    {
        panic!("tools/list over stdio: {problem}");
    }
    let result = call_tool(&client, "langspan_status", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        result.structured_content.expect("adapter error")["code"],
        "daemon_request_failed"
    );
    disconnect(client).await;
}

#[tokio::test]
async fn stdio_operations_share_daemon_state_and_preserve_retry_and_conflict_results() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    let _daemon = Daemon::start(&state_dir).await;
    let client = connect(&state_dir).await;

    let registered = response(
        call_tool(
            &client,
            "langspan_workspace_register",
            json!({
                "request_id":"workspace-register", "workspace_id":"workspace", "root":workspace,
            }),
        )
        .await,
    );
    assert!(matches!(registered.outcome, Outcome::Workspace { .. }));
    for session in ["agent-a", "agent-b"] {
        let registered = response(
            call_tool(
                &client,
                "langspan_session_register",
                json!({
                    "request_id":format!("register-{session}"), "session_id":session,
                    "workspace_id":"workspace",
                }),
            )
            .await,
        );
        assert!(matches!(registered.outcome, Outcome::Session { .. }));
    }
    let intent = response(
        call_tool(
            &client,
            "langspan_intent_set",
            json!({
                "request_id":"intent-a", "session_id":"agent-a", "paths":["src/shared.rs"],
                "summary":"Edit the shared file",
            }),
        )
        .await,
    );
    assert!(matches!(intent.outcome, Outcome::Intent { .. }));

    let admission_arguments = json!({
        "request_id":"admit-a", "session_id":"agent-a", "paths":["src/shared.rs"],
        "ttl_ms":60000,
    });
    let admitted =
        response(call_tool(&client, "langspan_admit", admission_arguments.clone()).await);
    assert_eq!(admitted.lease_valid, Some(true));
    assert!(
        matches!(admitted.outcome, Outcome::Admitted { ref lease } if lease.lease_id == "admit-a")
    );
    let replayed = response(call_tool(&client, "langspan_admit", admission_arguments).await);
    assert!(replayed.replayed);
    assert_eq!(replayed.outcome, admitted.outcome);

    let conflict = response(
        call_tool(
            &client,
            "langspan_admit",
            json!({
                "request_id":"admit-b-conflict", "session_id":"agent-b", "paths":["src/shared.rs"],
                "ttl_ms":60000,
            }),
        )
        .await,
    );
    assert!(matches!(conflict.outcome, Outcome::Conflict { ref holders }
        if holders.len() == 1 && holders[0].session_id == "agent-a"));

    let independent_dir = state_dir.clone();
    let observed = tokio::task::spawn_blocking(move || {
        langspan::ipc::client::call(
            &independent_dir,
            &Request::new("independent-status", Operation::Status),
        )
    })
    .await
    .expect("independent client task")
    .expect("independent IPC status");
    assert!(matches!(observed.outcome, Outcome::Status { ref state, .. }
        if state.leases()["admit-a"].status == LeaseStatus::Active
        && state.intents().contains_key("agent-a")));

    let denied = call_tool(
        &client,
        "langspan_complete",
        json!({
            "request_id":"wrong-holder", "session_id":"agent-b", "lease_id":"admit-a",
        }),
    )
    .await;
    assert_eq!(
        denied.is_error,
        Some(true),
        "domain errors remain tool errors"
    );
    let denied: Response =
        serde_json::from_value(denied.structured_content.expect("domain error envelope"))
            .expect("shared domain response");
    assert!(matches!(denied.outcome, Outcome::Error { .. }));

    let completed = response(
        call_tool(
            &client,
            "langspan_complete",
            json!({
                "request_id":"complete-a", "session_id":"agent-a", "lease_id":"admit-a",
            }),
        )
        .await,
    );
    assert!(matches!(completed.outcome, Outcome::Completed { .. }));
    let admitted_b = response(
        call_tool(
            &client,
            "langspan_admit",
            json!({
                "request_id":"admit-b-fresh", "session_id":"agent-b", "paths":["src/shared.rs"],
                "ttl_ms":60000,
            }),
        )
        .await,
    );
    assert!(matches!(admitted_b.outcome, Outcome::Admitted { .. }));

    let ended = response(
        call_tool(
            &client,
            "langspan_intent_end",
            json!({
                "request_id":"end-intent-a", "session_id":"agent-a",
            }),
        )
        .await,
    );
    assert!(matches!(ended.outcome, Outcome::IntentEnded { .. }));
    let status = response(call_tool(&client, "langspan_status", json!({})).await);
    assert!(
        matches!(status.outcome, Outcome::Status { ref state, ref summary }
        if !state.intents().contains_key("agent-a")
        && !state.leases().contains_key("admit-a")
        && state.leases()["admit-b-fresh"].status == LeaseStatus::Active
        && summary.as_ref().is_some_and(|summary| summary.closed_admissions["agent-a"] == 1))
    );
    let page = response(call_tool(&client, "langspan_status", json!({"all": true})).await);
    let Outcome::StatusRecords { records, next } = page.outcome else {
        panic!("expected a status page, got {:?}", page.outcome)
    };
    assert_eq!(next, None, "a small state fits one page");
    let mut whole = langspan_core::State::default();
    for record in records {
        record.apply(&mut whole).unwrap();
    }
    assert_eq!(whole.leases()["admit-a"].status, LeaseStatus::Completed);
    assert_eq!(whole.leases()["admit-b-fresh"].status, LeaseStatus::Active);
    let page = Operation::Events {
        after: 0,
        limit: 100,
    };
    let events = call_ipc(&state_dir, "events", page).await;
    let Outcome::Events { events } = events.outcome else {
        panic!("the daemon must return its event log");
    };
    assert!(!events.is_empty());
    assert!(events.windows(2).all(|pair| pair[0].seq < pair[1].seq));
    disconnect(client).await;
}

#[tokio::test]
async fn stdio_rejects_oversized_frames_and_recovers_for_the_next_request() {
    let directory = TestDirectory::new();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("mcp")
        .arg("--state-dir")
        .arg(directory.state_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .expect("start stdio framing test subprocess");
    let mut input = child.stdin.take().expect("child stdin");
    let mut output = BufReader::new(child.stdout.take().expect("child stdout")).lines();

    let mut oversized = json!({
        "jsonrpc":"2.0", "id":1, "method":"initialize",
        "params":{"protocolVersion":"2025-11-25", "capabilities":{},
            "clientInfo":{"name":"langspan-framing-test", "version":"0.1.0"}},
    });
    oversized["params"]["_meta"] = json!({"padding":"x".repeat(MAX_FRAME_BYTES)});
    timeout(
        DEADLINE,
        input.write_all(format!("{oversized}\n").as_bytes()),
    )
    .await
    .expect("oversized frame write timed out")
    .expect("oversized frame write");

    // The SDK drops an oversized line without a reply. Its startup lifecycle
    // is sequential: accepting the oversized initialize would answer id 1,
    // while discarding it must make this next initialize the first response.
    // This avoids relying on a timing-based absence-of-response assertion.
    let initialize = json!({
        "jsonrpc":"2.0", "id":2, "method":"initialize",
        "params":{"protocolVersion":"2025-11-25", "capabilities":{},
            "clientInfo":{"name":"langspan-framing-test", "version":"0.1.0"}},
    });
    timeout(
        DEADLINE,
        input.write_all(format!("{initialize}\n").as_bytes()),
    )
    .await
    .expect("initialize write timed out")
    .expect("initialize write");
    let initialized: Value = serde_json::from_str(
        &timeout(DEADLINE, output.next_line())
            .await
            .expect("initialize read timed out")
            .expect("initialize read")
            .expect("initialize response"),
    )
    .expect("initialize JSON");
    assert_eq!(
        initialized["id"], 2,
        "the oversized opener must be discarded"
    );
    assert_eq!(initialized["result"]["protocolVersion"], "2025-11-25");
    let initialized_notification =
        b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
    timeout(DEADLINE, input.write_all(initialized_notification))
        .await
        .expect("initialized notification timed out")
        .expect("initialized notification");

    timeout(
        DEADLINE,
        input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n"),
    )
    .await
    .expect("recovery ping write timed out")
    .expect("recovery ping write");
    let recovered: Value = serde_json::from_str(
        &timeout(DEADLINE, output.next_line())
            .await
            .expect("recovery ping read timed out")
            .expect("recovery ping read")
            .expect("recovery ping response"),
    )
    .expect("recovery ping JSON");
    assert_eq!(recovered["id"], 3);
    assert!(recovered.get("result").is_some());
    drop(input);
    assert!(
        timeout(DEADLINE, child.wait())
            .await
            .expect("MCP exit after EOF timed out")
            .expect("MCP exit after EOF")
            .success()
    );
}

#[tokio::test]
async fn stdio_show_message_returns_the_whole_text_after_acknowledgement() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    let _daemon = Daemon::start(&state_dir).await;
    let registered = call_ipc(
        &state_dir,
        "workspace",
        Operation::WorkspaceRegister {
            workspace_id: "workspace".into(),
            root: workspace.to_string_lossy().into_owned(),
        },
    )
    .await;
    assert!(matches!(registered.outcome, Outcome::Workspace { .. }));
    let session = call_ipc(
        &state_dir,
        "session",
        Operation::SessionRegister {
            session_id: "agent-b".into(),
            workspace_id: "workspace".into(),
            parent: None,
            headless: false,
        },
    )
    .await;
    assert!(matches!(session.outcome, Outcome::Session { .. }));
    let text = "\"é".repeat(133);
    let paths: Vec<String> = (0..8).map(|n| format!("src/{n}.rs")).collect();
    let sent = call_ipc(
        &state_dir,
        "m-9",
        Operation::SendMessage {
            workspace_id: "workspace".into(),
            from: None,
            to: Some("agent-b".into()),
            text: text.clone(),
            paths: paths.clone(),
            to_paths: Vec::new(),
            to_symbol: None,
            sender_source: None,
            now: false,
        },
    )
    .await;
    assert!(matches!(sent.outcome, Outcome::MessageSent { .. }));
    let acknowledged = call_ipc(
        &state_dir,
        "ack",
        Operation::AckMessage {
            session_id: "agent-b".into(),
            message_id: "m-9".into(),
            pushed: false,
        },
    )
    .await;
    assert!(matches!(
        acknowledged.outcome,
        Outcome::MessageAcknowledged {
            acknowledged: true,
            ..
        }
    ));

    let client = connect(&state_dir).await;
    let shown = response(
        call_tool(
            &client,
            "langspan_show_message",
            json!({"workspace_id": "workspace", "message_id": "m-9"}),
        )
        .await,
    );
    let Outcome::MessageShown { message } = shown.outcome else {
        panic!("{shown:?}");
    };
    assert_eq!(
        (message.text, message.paths, message.from, message.retracted),
        (text, paths, None, false)
    );
    let unknown = call_tool(
        &client,
        "langspan_show_message",
        json!({"workspace_id": "workspace", "message_id": "m-404"}),
    )
    .await;
    assert_eq!(unknown.is_error, Some(true));
    assert_eq!(
        unknown.structured_content.unwrap()["outcome"]["code"],
        "unknown_message"
    );
    let elsewhere = directory.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let registered = call_ipc(
        &state_dir,
        "elsewhere",
        Operation::WorkspaceRegister {
            workspace_id: "elsewhere".into(),
            root: elsewhere.to_string_lossy().into_owned(),
        },
    )
    .await;
    assert!(matches!(registered.outcome, Outcome::Workspace { .. }));
    let other = call_tool(
        &client,
        "langspan_show_message",
        json!({"workspace_id": "elsewhere", "message_id": "m-9"}),
    )
    .await;
    assert_eq!(other.is_error, Some(true));
    assert_eq!(
        other.structured_content.unwrap()["outcome"]["code"],
        "unknown_message"
    );
    disconnect(client).await;
}

/// Roadmap E12: a sender asks who received a message. Delivery through
/// `langspan_brief` is recorded `via: "mcp_brief"`.
#[tokio::test]
async fn the_brief_tool_delivers_a_message_and_records_how() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    let _daemon = Daemon::start(&state_dir).await;
    let registered = call_ipc(
        &state_dir,
        "workspace",
        Operation::WorkspaceRegister {
            workspace_id: "workspace".into(),
            root: workspace.to_string_lossy().into_owned(),
        },
    )
    .await;
    assert!(matches!(registered.outcome, Outcome::Workspace { .. }));
    for session in ["agent-a", "agent-b"] {
        let registered = call_ipc(
            &state_dir,
            session,
            Operation::SessionRegister {
                session_id: session.into(),
                workspace_id: "workspace".into(),
                parent: None,
                headless: false,
            },
        )
        .await;
        assert!(matches!(registered.outcome, Outcome::Session { .. }));
    }
    let client = connect(&state_dir).await;
    let sent = response(
        call_tool(
            &client,
            "langspan_send_message",
            json!({"request_id": "m-1", "workspace_id": "workspace", "session_id": "agent-a",
                   "to": "agent-b", "text": "stop editing src/db.rs", "paths": ["src/db.rs"]}),
        )
        .await,
    );
    assert!(
        matches!(sent.outcome, Outcome::MessageSent { .. }),
        "{sent:?}"
    );
    let ask = |from: &str| {
        let command = Operation::MessageStatus {
            workspace_id: "workspace".into(),
            from: Some(from.into()),
            message_id: None,
        };
        let state_dir = state_dir.clone();
        async move { call_ipc(&state_dir, "ask", command).await.outcome }
    };
    let Outcome::MessageStatus { status } = ask("agent-a").await else {
        panic!("not a status");
    };
    assert_eq!(status.message_id, "m-1");
    assert_eq!(status.state, langspan_core::MessageState::Pending);
    assert_eq!(status.recipients.len(), 1);
    assert_eq!(status.recipients[0].session_id, "agent-b");
    assert_eq!(
        status.recipients[0].status,
        langspan_core::RecipientState::Pending
    );

    let briefed = response(
        call_tool(
            &client,
            "langspan_brief",
            json!({"request_id": "b-1", "session_id": "agent-b", "max_peers": 4}),
        )
        .await,
    );
    assert!(matches!(briefed.outcome, Outcome::Briefing { .. }));
    let Outcome::MessageStatus { status } = ask("agent-a").await else {
        panic!("not a status");
    };
    assert_eq!(status.state, langspan_core::MessageState::Done);
    let recipient = &status.recipients[0];
    assert_eq!(
        (recipient.status, recipient.via),
        (
            langspan_core::RecipientState::Delivered,
            Some(langspan_core::Delivery::McpBrief)
        )
    );
    assert!(recipient.age_ms.is_some());

    assert!(matches!(ask("agent-b").await, Outcome::Error { .. }));
    disconnect(client).await;
}

const ONE: &str = "2c8b08da5ce60398e1f19af0e5dccc744df274b826abe585eaba68c525434806";
const TWO: &str = "27dd8ed44a83ff94d557f9fd0412ed5a8cbca69ea04922d88c01184a07300a5a";
const THREE: &str = "f6936912184481f5edd4c304ce27c5a1a827804fc7f329f43d273b8621870776";

fn stale_current(response: &Response) -> Vec<(String, FileState)> {
    match &response.outcome {
        Outcome::StaleBase { stale, .. } => stale
            .iter()
            .map(|file| (file.path.clone(), file.current.clone()))
            .collect(),
        other => panic!("expected stale_base, got {other:?}"),
    }
}

fn present(digest: &str) -> FileState {
    FileState::Present {
        digest: digest.into(),
        kind: FileKind::Regular,
    }
}

#[tokio::test]
async fn admit_expected_reports_a_changed_file_once_and_written_versions_pass() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    fs::write(workspace.join("src/a.rs"), "one\n").expect("write file");
    let _daemon = Daemon::start(&state_dir).await;
    let client = connect(&state_dir).await;
    response(
        call_tool(
            &client,
            "langspan_workspace_register",
            json!({"request_id":"w", "workspace_id":"ws", "root":workspace}),
        )
        .await,
    );
    response(
        call_tool(
            &client,
            "langspan_session_register",
            json!({"request_id":"s", "session_id":"hookless", "workspace_id":"ws"}),
        )
        .await,
    );
    let admit = |id: &'static str, expected: Value| {
        json!({"request_id":id, "session_id":"hookless", "paths":["src/a.rs"],
               "ttl_ms":60000, "expected":expected})
    };

    let fresh = response(
        call_tool(
            &client,
            "langspan_admit",
            admit("a1", json!([{"path":"src/a.rs","sha256":ONE}])),
        )
        .await,
    );
    assert!(
        matches!(fresh.outcome, Outcome::Admitted { .. }),
        "{:?}",
        fresh.outcome
    );
    response(
        call_tool(
            &client,
            "langspan_complete",
            json!({"request_id":"c1", "session_id":"hookless", "lease_id":"a1"}),
        )
        .await,
    );

    fs::write(workspace.join("src/a.rs"), "two\n").expect("change file");
    let old = json!([{"path":"src/a.rs","sha256":ONE}]);
    let stale = response(call_tool(&client, "langspan_admit", admit("a2", old.clone())).await);
    assert_eq!(
        stale_current(&stale),
        [("src/a.rs".to_string(), present(TWO))]
    );
    let retry = response(call_tool(&client, "langspan_admit", admit("a3", old)).await);
    assert!(
        matches!(retry.outcome, Outcome::Admitted { .. }),
        "{:?}",
        retry.outcome
    );

    fs::write(workspace.join("src/a.rs"), "three\n").expect("write file");
    let done = response(
        call_tool(
            &client,
            "langspan_complete",
            json!({"request_id":"c3", "session_id":"hookless", "lease_id":"a3",
                   "written":[{"path":"src/a.rs","sha256":THREE}]}),
        )
        .await,
    );
    assert!(
        matches!(done.outcome, Outcome::Completed { .. }),
        "{:?}",
        done.outcome
    );
    let known = response(
        call_tool(
            &client,
            "langspan_admit",
            admit("a4", json!([{"path":"src/a.rs","sha256":THREE}])),
        )
        .await,
    );
    assert!(
        matches!(known.outcome, Outcome::Admitted { .. }),
        "{:?}",
        known.outcome
    );

    fs::remove_file(workspace.join("src/a.rs")).expect("remove file");
    response(
        call_tool(
            &client,
            "langspan_complete",
            json!({"request_id":"c4", "session_id":"hookless", "lease_id":"a4"}),
        )
        .await,
    );
    let gone = response(
        call_tool(
            &client,
            "langspan_admit",
            admit("a5", json!([{"path":"src/a.rs","sha256":ONE}])),
        )
        .await,
    );
    assert_eq!(
        stale_current(&gone),
        [("src/a.rs".to_string(), FileState::Missing)]
    );
    let bad = call_tool(
        &client,
        "langspan_admit",
        admit("a6", json!([{"path":"src/a.rs","sha256":"xyz"}])),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    disconnect(client).await;
}

fn spawn_raw_mcp(state_dir: &Path) -> tokio::process::Child {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("mcp")
        .arg("--state-dir")
        .arg(state_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .expect("start raw MCP stdio subprocess")
}

async fn send_rpc_line(
    input: &mut tokio::process::ChildStdin,
    output: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    request: Value,
) -> String {
    timeout(DEADLINE, input.write_all(format!("{request}\n").as_bytes()))
        .await
        .expect("RPC write timed out")
        .expect("RPC write");
    timeout(DEADLINE, output.next_line())
        .await
        .expect("RPC read timed out")
        .expect("RPC read")
        .expect("RPC response line")
}

fn raw_initialize_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "langspan-stability-test", "version": "0.1.0" },
        },
    })
}

fn strip_rpc_id(line: &str, id: u64) -> String {
    let parsed: Value = serde_json::from_str(line).expect("valid JSON-RPC response");
    assert_eq!(parsed["id"], id, "unexpected JSON-RPC response id: {line}");
    assert!(
        parsed.get("result").is_some(),
        "expected JSON-RPC result: {line}"
    );
    line.replacen(&format!("\"id\":{id}"), "\"id\":0", 1)
}

fn contains_iso_date(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(9) {
        let s = &bytes[i..i + 10];
        if s[0..4].iter().all(u8::is_ascii_digit)
            && s[4] == b'-'
            && s[5..7].iter().all(u8::is_ascii_digit)
            && s[7] == b'-'
            && s[8..10].iter().all(u8::is_ascii_digit)
        {
            return text.get(i..i + 10);
        }
    }
    None
}

fn utc_today() -> (String, String) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("wall clock after unix epoch")
        .as_secs();
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (format!("{y:04}-{m:02}-{d:02}"), format!("{}", secs / 1000))
}

#[tokio::test]
async fn stdio_initialize_and_tools_list_are_byte_stable_across_calls() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    let _daemon = Daemon::start(&state_dir).await;

    let mut first = spawn_raw_mcp(&state_dir);
    let mut in1 = first.stdin.take().expect("stdin");
    let mut out1 = BufReader::new(first.stdout.take().expect("stdout")).lines();
    let init1 = send_rpc_line(&mut in1, &mut out1, raw_initialize_request(1)).await;
    timeout(
        DEADLINE,
        in1.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n"),
    )
    .await
    .expect("initialized notification timed out")
    .expect("initialized notification");
    let tools1 = send_rpc_line(
        &mut in1,
        &mut out1,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    )
    .await;

    call_ipc(
        &state_dir,
        "stable-ws",
        Operation::WorkspaceRegister {
            workspace_id: "ws-stable".into(),
            root: workspace.to_string_lossy().into_owned(),
        },
    )
    .await;
    call_ipc(
        &state_dir,
        "stable-sess",
        Operation::SessionRegister {
            session_id: "sess-stable".into(),
            workspace_id: "ws-stable".into(),
            parent: None,
            headless: false,
        },
    )
    .await;
    call_ipc(
        &state_dir,
        "stable-admit",
        Operation::Admit {
            session_id: "sess-stable".into(),
            paths: vec!["src/shared.rs".into()],
            ttl_ms: 60_000,
        },
    )
    .await;

    let tools2 = send_rpc_line(
        &mut in1,
        &mut out1,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}),
    )
    .await;
    assert!(
        strip_rpc_id(&tools1, 2) == strip_rpc_id(&tools2, 3),
        "MCP tools/list bytes must stay identical within a session; move state-dependent changes into injected messages instead"
    );

    drop(in1);
    assert!(
        timeout(DEADLINE, first.wait())
            .await
            .expect("first MCP exit timed out")
            .expect("first MCP exit")
            .success()
    );

    let mut second = spawn_raw_mcp(&state_dir);
    let mut in2 = second.stdin.take().expect("stdin");
    let mut out2 = BufReader::new(second.stdout.take().expect("stdout")).lines();
    let init2 = send_rpc_line(&mut in2, &mut out2, raw_initialize_request(1)).await;
    assert!(
        strip_rpc_id(&init1, 1) == strip_rpc_id(&init2, 1),
        "MCP initialize and server instructions bytes must stay identical across calls; remove volatile or state-dependent fields from initialize"
    );
    timeout(
        DEADLINE,
        in2.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n"),
    )
    .await
    .expect("second initialized notification timed out")
    .expect("second initialized notification");
    let tools3 = send_rpc_line(
        &mut in2,
        &mut out2,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    )
    .await;
    assert!(
        strip_rpc_id(&tools1, 2) == strip_rpc_id(&tools3, 2),
        "MCP tools/list bytes must stay identical across sessions with different daemon state; keep tool definitions static"
    );
    drop(in2);
    assert!(
        timeout(DEADLINE, second.wait())
            .await
            .expect("second MCP exit timed out")
            .expect("second MCP exit")
            .success()
    );
}

#[tokio::test]
async fn stdio_initialize_and_tools_list_exclude_volatile_values() {
    let directory = TestDirectory::new();
    let state_dir = directory.state_dir();
    let workspace = directory.workspace();
    let _daemon = Daemon::start(&state_dir).await;

    let capture = |state_dir: PathBuf| async move {
        let mut child = spawn_raw_mcp(&state_dir);
        let mut input = child.stdin.take().expect("stdin");
        let mut output = BufReader::new(child.stdout.take().expect("stdout")).lines();
        let init_line = send_rpc_line(&mut input, &mut output, raw_initialize_request(1)).await;
        timeout(
            DEADLINE,
            input.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n"),
        )
        .await
        .expect("initialized notification timed out")
        .expect("initialized notification");
        let tools_line = send_rpc_line(
            &mut input,
            &mut output,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        )
        .await;
        drop(input);
        assert!(
            timeout(DEADLINE, child.wait())
                .await
                .expect("MCP exit timed out")
                .expect("MCP exit")
                .success()
        );
        let init: Value = serde_json::from_str(&init_line).expect("init json");
        let instructions = init["result"]["instructions"]
            .as_str()
            .expect("server instructions")
            .to_owned();
        let tools_val: Value = serde_json::from_str(&tools_line).expect("tools json");
        let tools_text = tools_val["result"]["tools"].to_string();
        (instructions, tools_text)
    };

    let (empty_instructions, empty_tools) = capture(state_dir.clone()).await;

    let ws_id = "volatile-ws-77";
    let sess_a = "volatile-session-99";
    let sess_b = "volatile-session-100";
    call_ipc(
        &state_dir,
        "vol-ws",
        Operation::WorkspaceRegister {
            workspace_id: ws_id.into(),
            root: workspace.to_string_lossy().into_owned(),
        },
    )
    .await;
    for (req_id, sess) in [("vol-s1", sess_a), ("vol-s2", sess_b)] {
        call_ipc(
            &state_dir,
            req_id,
            Operation::SessionRegister {
                session_id: sess.into(),
                workspace_id: ws_id.into(),
                parent: None,
                headless: false,
            },
        )
        .await;
    }
    call_ipc(
        &state_dir,
        "vol-admit",
        Operation::Admit {
            session_id: sess_a.into(),
            paths: vec!["src/shared.rs".into()],
            ttl_ms: 60_000,
        },
    )
    .await;

    let (busy_instructions, busy_tools) = capture(state_dir).await;
    let (today, epoch_prefix) = utc_today();

    assert!(
        contains_iso_date(&busy_instructions).is_none(),
        "MCP server instructions must not contain dates or timestamps ({:?}); move volatile values after shared prefixes",
        contains_iso_date(&busy_instructions)
    );
    for (surface, text) in [
        ("initialize.instructions", &busy_instructions),
        ("tools/list", &busy_tools),
    ] {
        for forbidden in [ws_id, sess_a, sess_b, &today, &epoch_prefix] {
            assert!(
                !text.contains(forbidden),
                "MCP {surface} must keep volatile values (dates, timestamps, session IDs, counts) out of stable prefixes; found {forbidden:?}"
            );
        }
    }
    assert!(
        empty_instructions == busy_instructions,
        "MCP initialize.instructions changed when active session/lease counts changed; remove live counts or state from instructions"
    );
    assert!(
        empty_tools == busy_tools,
        "MCP tools/list changed when active session/lease counts changed; remove live counts or state from tool definitions"
    );
}
