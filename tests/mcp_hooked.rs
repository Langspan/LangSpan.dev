#![cfg(unix)]
//! `langspan mcp --tools hooked` (roadmap I11, ADR 0018) against a real
//! daemon, with hook events recorded from Claude Code 2.1.331
//! (`fixtures/claude-code-2.1.331`) and Codex 0.171.0
//! (`fixtures/codex-0.171.0`) run through the real hook executable.
//!
//! The quiet period is shortened with `LANGSPAN_TEST_HOOK_QUIET_MS`, which
//! also shortens how often the server asks the daemon.

mod support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use langspan::mcp::{HIDDEN_WHEN_HOOKED, TOOL_NAMES};
use rmcp::model::CallToolRequestParams;
use rmcp::service::{NotificationContext, RunningService};
use rmcp::transport::TokioChildProcess;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(150);

const DEADLINE: Duration = Duration::from_secs(30);
const CLAUDE_SESSION: &str = "claude-code.00000000-0000-4000-8000-000000000001";

/// Counts `notifications/tools/list_changed`.
#[derive(Clone)]
struct Watcher(Arc<watch::Sender<usize>>);

impl ClientHandler for Watcher {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.0.send_modify(|count| *count += 1);
    }
}

struct Client {
    service: RunningService<RoleClient, Watcher>,
    changes: watch::Receiver<usize>,
}

impl Client {
    async fn names(&self) -> Vec<String> {
        let tools = timeout(DEADLINE, self.service.list_all_tools())
            .await
            .expect("tools/list timed out")
            .expect("tools/list failed");
        let mut names: Vec<String> = tools.into_iter().map(|tool| tool.name.into()).collect();
        names.sort();
        names
    }

    /// Wait until `count` list-changed notifications have arrived.
    async fn changed(&mut self, count: usize) {
        timeout(DEADLINE, self.changes.wait_for(|seen| *seen >= count))
            .await
            .unwrap_or_else(|_| panic!("no list-changed notification number {count}"))
            .expect("client handler alive");
    }

    fn seen(&self) -> usize {
        *self.changes.borrow()
    }

    fn instructions(&self) -> String {
        self.service
            .peer_info()
            .and_then(|info| info.instructions.clone())
            .unwrap_or_default()
    }

    async fn call(&self, name: &'static str, arguments: Value) -> rmcp::model::CallToolResult {
        let request = CallToolRequestParams::new(name)
            .with_arguments(arguments.as_object().expect("object arguments").clone());
        timeout(DEADLINE, self.service.call_tool(request))
            .await
            .expect("tool call timed out")
            .expect("tool call failed")
    }
}

/// As `tests/support`'s `holds_for`, but yielding to the runtime between
/// looks, so the client keeps receiving notifications while it waits.
async fn holds_for(what: &str, period: Duration, holds: impl Fn() -> bool) {
    let started = Instant::now();
    loop {
        assert!(
            holds(),
            "{what}: no longer true {:?} into the {period:?} it must hold for",
            started.elapsed()
        );
        if started.elapsed() >= period {
            return;
        }
        sleep(Duration::from_millis(20)).await;
    }
}

fn every_tool() -> Vec<String> {
    TOOL_NAMES.iter().map(|name| (*name).to_owned()).collect()
}

fn shorter_list() -> Vec<String> {
    TOOL_NAMES
        .iter()
        .filter(|name| !HIDDEN_WHEN_HOOKED.contains(name))
        .map(|name| (*name).to_owned())
        .collect()
}

struct Fixture {
    base: PathBuf,
    daemon: Option<Child>,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-mcp-hooked");
        fs::create_dir_all(base.join("work")).unwrap();
        fs::write(base.join("work/a.txt"), "hello\n").unwrap();
        fs::write(base.join("work/README.md"), "# demo\n").unwrap();
        Self { base, daemon: None }
    }

    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }

    fn root(&self) -> PathBuf {
        self.base.join("work")
    }

    async fn start_daemon(&mut self) {
        let child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(self.state_dir()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start real daemon");
        self.daemon = Some(child);
        let deadline = Instant::now() + START_HANG;
        while !self.state_dir().join("daemon.sock").exists() {
            assert!(Instant::now() < deadline, "daemon startup timed out");
            sleep(Duration::from_millis(10)).await;
        }
    }

    fn stop_daemon(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// A recorded hook event, moved into this fixture's checkout, run
    /// through the real hook executable as the host runs it.
    fn hook(&self, vendor: &str, fixture: &str) {
        self.run_hook(vendor, &self.fixture_text(fixture));
    }

    fn fixture_text(&self, fixture: &str) -> String {
        let path = format!("{}/fixtures/{fixture}.json", env!("CARGO_MANIFEST_DIR"));
        fs::read_to_string(path)
            .unwrap()
            .replace("/work/demo", self.root().to_str().unwrap())
    }

    fn run_hook(&self, vendor: &str, event: &str) {
        let mut child = support::hook_command(&self.state_dir(), vendor, "work", &self.root(), &[])
            .current_dir(self.root())
            .env_remove("LANGSPAN_CAPTURE_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn claude_edit(&self) {
        self.hook("claude-code", "claude-code-2.1.331/pre-edit");
        self.hook("claude-code", "claude-code-2.1.331/post-edit");
    }

    fn codex_patch(&self) {
        self.hook("codex", "codex-0.171.0/pre-apply-patch");
        self.hook("codex", "codex-0.171.0/post-apply-patch");
    }

    /// `langspan mcp` started by a host in this checkout, with `args` after
    /// `--state-dir`, and the quiet period shortened to `quiet_ms`.
    async fn connect(&self, args: &[&str], quiet_ms: Option<u64>) -> Client {
        self.connect_in(&self.root(), args, quiet_ms).await
    }

    async fn connect_in(&self, cwd: &Path, args: &[&str], quiet_ms: Option<u64>) -> Client {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("mcp")
            .arg("--state-dir")
            .arg(self.state_dir())
            .args(args)
            .current_dir(cwd)
            .stderr(Stdio::null());
        match quiet_ms {
            Some(ms) => command.env("LANGSPAN_TEST_HOOK_QUIET_MS", ms.to_string()),
            None => command.env_remove("LANGSPAN_TEST_HOOK_QUIET_MS"),
        };
        let (sender, changes) = watch::channel(0);
        let transport = TokioChildProcess::new(command).expect("spawn real MCP adapter");
        let service = timeout(DEADLINE, Watcher(Arc::new(sender)).serve(transport))
            .await
            .expect("MCP initialization timed out")
            .expect("MCP initialization failed");
        Client { service, changes }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop_daemon();
        let _ = fs::remove_dir_all(&self.base);
    }
}

const HOOKED_CLAUDE: &[&str] = &["--tools", "hooked", "--host", "claude-code"];
const HOOKED_CODEX: &[&str] = &["--tools", "hooked", "--host", "codex"];

#[tokio::test]
async fn wcp_profile_lists_coordination_tools_and_routes_the_pre_wcp_names() {
    let fixture = Fixture::new();
    let client = fixture.connect(&["--tools", "wcp"], None).await;
    assert!(client.instructions().contains("Coordinate through WCP"));
    assert_eq!(
        client.names().await,
        [
            "langspan_activity",
            "langspan_admit",
            "langspan_complete",
            "langspan_handoff",
            "langspan_session_register",
            "langspan_workspace_register",
        ]
    );
    for suffix in include_str!("fixtures/pre-wcp-tool-names.txt").split_whitespace() {
        let name = format!("langspan_{suffix}");
        let request = CallToolRequestParams::new(name.clone()).with_arguments(
            json!({"unknown_probe_field": true})
                .as_object()
                .unwrap()
                .clone(),
        );
        let answer = timeout(DEADLINE, client.service.call_tool(request))
            .await
            .unwrap()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let content = serde_json::to_value(answer).unwrap();
        let diagnostic = content["content"][0]["text"].as_str().unwrap();
        assert!(
            diagnostic.contains("unknown field") && diagnostic.contains("unknown_probe_field"),
            "{name}: {diagnostic}"
        );
    }
}

#[tokio::test]
async fn wcp_profile_returns_sessions_for_the_requested_workspace() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let client = fixture.connect(&["--tools", "wcp"], None).await;
    let second = fixture.base.join("second");
    fs::create_dir(&second).unwrap();
    for (workspace, root) in [("first", fixture.root()), ("second", second)] {
        let registered = client
            .call(
                "langspan_workspace_register",
                json!({"workspace_id": workspace, "root": root, "request_id": workspace}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
        let session = format!("codex.{workspace}");
        let registered = client
            .call(
                "langspan_session_register",
                json!({"session_id": session, "workspace_id": workspace, "request_id": session}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
    }
    let result = client
        .call(
            "langspan_activity",
            json!({"workspace_id":"first","after_seq":0,"limit":1}),
        )
        .await;
    assert_eq!(result.is_error, Some(false), "{result:?}");
    assert!(langspan::mcp::fits_one_frame(&result));
    let view = result.structured_content.unwrap();
    let sessions = view["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["session_id"], "codex.first");
    let events = view["recent_events"].as_array().unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(
        events
            .iter()
            .all(|event| event["session_id"] != "codex.second"),
        "{events:?}"
    );
    let broader = client
        .call(
            "langspan_activity",
            json!({"workspace_id":"first","after_seq":0,"limit":10}),
        )
        .await;
    assert_eq!(broader.is_error, Some(false), "{broader:?}");
    let broader_events = broader.structured_content.unwrap()["recent_events"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        broader_events
            .iter()
            .any(|event| event["session_id"] == "codex.first"),
        "{broader_events:?}"
    );
    assert!(
        broader_events
            .iter()
            .all(|event| event["session_id"] != "codex.second"),
        "{broader_events:?}"
    );
}

#[tokio::test]
async fn activity_cursor_advances_past_more_than_400_foreign_events() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let client = fixture.connect(&["--tools", "wcp"], None).await;
    let second = fixture.base.join("second");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("b.txt"), "foreign\n").unwrap();
    for (workspace, root) in [("first", fixture.root()), ("second", second)] {
        let registered = client
            .call(
                "langspan_workspace_register",
                json!({"workspace_id": workspace, "root": root, "request_id": workspace}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
        let session = format!("codex.{workspace}");
        let registered = client
            .call(
                "langspan_session_register",
                json!({"session_id": session, "workspace_id": workspace, "request_id": session}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
    }
    let initial = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": 0, "limit": 10}),
        )
        .await;
    assert_eq!(initial.is_error, Some(false), "{initial:?}");
    let start_seq = initial.structured_content.unwrap()["next_seq"]
        .as_u64()
        .unwrap();
    assert!(start_seq > 0);

    for i in 0..210 {
        let admitted = client
            .call(
                "langspan_admit",
                json!({
                    "request_id": format!("foreign-admit-{i}"),
                    "session_id": "codex.second",
                    "paths": ["b.txt"],
                    "ttl_ms": 5_000,
                }),
            )
            .await;
        assert_eq!(admitted.is_error, Some(false), "{admitted:?}");
        let lease_id = admitted.structured_content.unwrap()["outcome"]["lease"]["lease_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let completed = client
            .call(
                "langspan_complete",
                json!({
                    "request_id": format!("foreign-complete-{i}"),
                    "session_id": "codex.second",
                    "lease_id": lease_id,
                }),
            )
            .await;
        assert_eq!(completed.is_error, Some(false), "{completed:?}");
    }

    for (id, text) in [
        ("first-handoff-1", "first step"),
        ("first-handoff-2", "second step"),
    ] {
        let handoff = client
            .call(
                "langspan_handoff",
                json!({
                    "request_id": id,
                    "session_id": "codex.first",
                    "text": text,
                    "paths": ["a.txt"],
                }),
            )
            .await;
        assert_eq!(handoff.is_error, Some(false), "{handoff:?}");
    }

    let tail_admitted = client
        .call(
            "langspan_admit",
            json!({
                "request_id": "tail-admit",
                "session_id": "codex.second",
                "paths": ["b.txt"],
                "ttl_ms": 5_000,
            }),
        )
        .await;
    assert_eq!(tail_admitted.is_error, Some(false), "{tail_admitted:?}");
    let tail_lease = tail_admitted.structured_content.unwrap()["outcome"]["lease"]["lease_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tail_completed = client
        .call(
            "langspan_complete",
            json!({
                "request_id": "tail-complete",
                "session_id": "codex.second",
                "lease_id": tail_lease,
            }),
        )
        .await;
    assert_eq!(tail_completed.is_error, Some(false), "{tail_completed:?}");

    let poll1 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": start_seq, "limit": 1}),
        )
        .await;
    assert_eq!(poll1.is_error, Some(false), "{poll1:?}");
    let view1 = poll1.structured_content.unwrap();
    assert_eq!(
        view1["recent_events"].as_array().unwrap().len(),
        0,
        "{view1}"
    );
    let mid_seq = view1["next_seq"].as_u64().unwrap();
    assert!(
        mid_seq > start_seq,
        "cursor stalled at {start_seq}: {view1}"
    );

    let poll2 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": mid_seq, "limit": 1}),
        )
        .await;
    assert_eq!(poll2.is_error, Some(false), "{poll2:?}");
    let view2 = poll2.structured_content.unwrap();
    let events2 = view2["recent_events"].as_array().unwrap();
    assert_eq!(events2.len(), 1, "{view2}");
    let first_seq = events2[0]["seq"].as_u64().unwrap();
    let after_first = view2["next_seq"].as_u64().unwrap();
    assert_eq!(after_first, first_seq, "{view2}");

    let poll3 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": after_first, "limit": 10}),
        )
        .await;
    assert_eq!(poll3.is_error, Some(false), "{poll3:?}");
    let view3 = poll3.structured_content.unwrap();
    let events3 = view3["recent_events"].as_array().unwrap();
    assert_eq!(events3.len(), 1, "{view3}");
    let second_seq = events3[0]["seq"].as_u64().unwrap();
    assert!(second_seq > first_seq, "{view3}");
    let end_seq = view3["next_seq"].as_u64().unwrap();
    assert!(
        end_seq > second_seq,
        "cursor did not advance past trailing foreign events: {view3}"
    );

    let poll4 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": end_seq, "limit": 10}),
        )
        .await;
    assert_eq!(poll4.is_error, Some(false), "{poll4:?}");
    let view4 = poll4.structured_content.unwrap();
    assert!(
        view4["recent_events"].as_array().unwrap().is_empty(),
        "{view4}"
    );
    assert_eq!(view4["next_seq"].as_u64().unwrap(), end_seq, "{view4}");
}

#[tokio::test]
async fn activity_keeps_nested_workspace_events_and_cursor_does_not_skip_them() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let client = fixture.connect(&["--tools", "wcp"], None).await;
    let second = fixture.base.join("second");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("b.txt"), "foreign\n").unwrap();
    for (workspace, root) in [("first", fixture.root()), ("second", second)] {
        let registered = client
            .call(
                "langspan_workspace_register",
                json!({"workspace_id": workspace, "root": root, "request_id": workspace}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
        let session = format!("codex.{workspace}");
        let registered = client
            .call(
                "langspan_session_register",
                json!({"session_id": session, "workspace_id": workspace, "request_id": session}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
    }
    let initial = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": 0, "limit": 10}),
        )
        .await;
    assert_eq!(initial.is_error, Some(false), "{initial:?}");
    let start_seq = initial.structured_content.unwrap()["next_seq"]
        .as_u64()
        .unwrap();

    let recorded = langspan::ipc::client::call(
        &fixture.state_dir(),
        &langspan::protocol::Request::new(
            "record-check-first",
            langspan_core::Command::RecordCheck {
                workspace_id: "first".into(),
                name: "unit".into(),
                command: "cargo test".into(),
                tree_oid: "a".repeat(40),
                head_oid: None,
                inputs: Vec::new(),
                result: langspan_core::CheckResult::Passed {},
                duration_ms: 10,
                report: None,
                tests: None,
                rerun: None,
                writes_before: None,
                command_id: None,
                symbol_findings: None,
            },
        ),
    )
    .expect("record check");
    assert!(
        matches!(
            recorded.outcome,
            langspan_core::Outcome::CheckRecorded { .. }
        ),
        "{:?}",
        recorded.outcome
    );

    let foreign = client
        .call(
            "langspan_handoff",
            json!({
                "request_id": "foreign-after-check",
                "session_id": "codex.second",
                "text": "after check",
                "paths": ["b.txt"],
            }),
        )
        .await;
    assert_eq!(foreign.is_error, Some(false), "{foreign:?}");

    let poll_first = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": start_seq, "limit": 1}),
        )
        .await;
    assert_eq!(poll_first.is_error, Some(false), "{poll_first:?}");
    let view_first = poll_first.structured_content.unwrap();
    let events_first = view_first["recent_events"].as_array().unwrap();
    assert_eq!(events_first.len(), 1, "{view_first}");
    assert_eq!(events_first[0]["kind"], "check_recorded", "{view_first}");
    let check_seq = events_first[0]["seq"].as_u64().unwrap();
    assert_eq!(
        view_first["next_seq"].as_u64().unwrap(),
        check_seq,
        "{view_first}"
    );

    let poll_second = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "second", "after_seq": start_seq, "limit": 10}),
        )
        .await;
    assert_eq!(poll_second.is_error, Some(false), "{poll_second:?}");
    let view_second = poll_second.structured_content.unwrap();
    let events_second = view_second["recent_events"].as_array().unwrap();
    assert!(
        events_second
            .iter()
            .all(|event| event["kind"] != "check_recorded"),
        "{view_second}"
    );
    assert!(
        view_second["next_seq"].as_u64().unwrap() > check_seq,
        "{view_second}"
    );
}

#[tokio::test]
async fn latest_activity_stays_on_last_scanned_seq_when_page_hits_byte_budget() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    support::owner_grants(&fixture.state_dir(), true);
    let client = fixture.connect(&["--tools", "wcp"], None).await;
    let second = fixture.base.join("second");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("b.txt"), "foreign\n").unwrap();
    for (workspace, root) in [("first", fixture.root()), ("second", second)] {
        let registered = client
            .call(
                "langspan_workspace_register",
                json!({"workspace_id": workspace, "root": root, "request_id": workspace}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
        let session = format!("codex.{workspace}");
        let registered = client
            .call(
                "langspan_session_register",
                json!({"session_id": session, "workspace_id": workspace, "request_id": session}),
            )
            .await;
        assert_eq!(registered.is_error, Some(false), "{registered:?}");
    }

    for i in 0..20 {
        let argv: Vec<String> = (0..20)
            .map(|j| format!("{i:02}-{j:02}-{}", "x".repeat(994)))
            .collect();
        let enabled = langspan::ipc::client::call(
            &fixture.state_dir(),
            &langspan::protocol::Request::new(
                format!("big-check-{i}"),
                langspan_core::Command::AutoCheckEnable {
                    workspace_id: "second".into(),
                    name: format!("check-{i}"),
                    argv,
                    timeout_s: 60,
                    on_interface_change: None,
                },
            ),
        )
        .expect("auto check enable");
        assert!(
            matches!(enabled.outcome, langspan_core::Outcome::AutoCheck { .. }),
            "{:?}",
            enabled.outcome
        );
    }

    let handoff = client
        .call(
            "langspan_handoff",
            json!({
                "request_id": "tail-first-handoff",
                "session_id": "codex.first",
                "text": "after budgeted pages",
                "paths": ["a.txt"],
            }),
        )
        .await;
    assert_eq!(handoff.is_error, Some(false), "{handoff:?}");

    let mut expected_scanned = 0u64;
    let mut first_page_len = 0usize;
    for page_idx in 0..8 {
        let raw_page = langspan::ipc::client::call(
            &fixture.state_dir(),
            &langspan::protocol::Request::new(
                format!("inspect-page-{page_idx}"),
                langspan_core::Command::Events {
                    after: expected_scanned,
                    limit: 50,
                },
            ),
        )
        .expect("read event page");
        let events = match raw_page.outcome {
            langspan_core::Outcome::Events { events } => events,
            other => panic!("unexpected events outcome: {other:?}"),
        };
        if page_idx == 0 {
            first_page_len = events.len();
        }
        expected_scanned = events.last().expect("non-empty page").seq;
    }
    assert!(
        first_page_len < 50,
        "expected byte budget to shorten page below 50, got {first_page_len}"
    );

    let poll1 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": 0, "limit": 10}),
        )
        .await;
    assert_eq!(poll1.is_error, Some(false), "{poll1:?}");
    let view1 = poll1.structured_content.unwrap();
    let events1 = view1["recent_events"].as_array().unwrap();
    assert!(
        events1.iter().all(|event| event["kind"] != "message_sent"),
        "expected handoff to sit beyond the first 8 budgeted pages: {view1}"
    );
    let scanned_seq = view1["next_seq"].as_u64().unwrap();
    assert_eq!(scanned_seq, expected_scanned, "{view1}");

    let poll2 = client
        .call(
            "langspan_activity",
            json!({"workspace_id": "first", "after_seq": scanned_seq, "limit": 10}),
        )
        .await;
    assert_eq!(poll2.is_error, Some(false), "{poll2:?}");
    let view2 = poll2.structured_content.unwrap();
    let events2 = view2["recent_events"].as_array().unwrap();
    let handoff_event = events2
        .iter()
        .find(|event| event["kind"] == "message_sent")
        .unwrap_or_else(|| {
            panic!("second poll missed workspace event after {scanned_seq}: {view2}")
        });
    let handoff_seq = handoff_event["seq"].as_u64().unwrap();
    assert!(handoff_seq > scanned_seq, "{view2}");
    assert!(
        view2["next_seq"].as_u64().unwrap() >= handoff_seq,
        "{view2}"
    );
}

#[tokio::test]
async fn every_tool_is_listed_with_tools_all_in_every_state() {
    let mut fixture = Fixture::new();
    let default = fixture.connect(&[], Some(1_000)).await;
    assert_eq!(default.names().await, every_tool());
    fixture.start_daemon().await;
    fixture.claude_edit();
    let all = fixture.connect(&["--tools", "all"], Some(1_000)).await;
    holds_for(
        "no list-changed notification with --tools all",
        Duration::from_millis(500),
        || all.seen() == 0,
    )
    .await;
    assert_eq!(all.names().await, every_tool());
    assert_eq!(default.names().await, every_tool());
    assert_eq!(all.seen(), 0);
    assert!(!all.instructions().contains("langspan_session_register"));
}

/// The measurement recorded in `benchmarks/mcp-tools/README.md`: bytes of
/// the tool list as served (each tool as compact JSON, the form a host
/// receives) and of the server instructions, for every tool and for the
/// list `--tools hooked` serves while hooks report. Print it with
/// `cargo test --test mcp_hooked measure -- --nocapture`.
#[tokio::test]
async fn measure_the_served_tool_list() {
    let fixture = Fixture::new();
    let all = fixture.connect(&[], None).await;
    let hooked = fixture.connect(HOOKED_CLAUDE, None).await;
    let tools = timeout(DEADLINE, all.service.list_all_tools())
        .await
        .unwrap()
        .unwrap();
    let bytes = |tool: &rmcp::model::Tool| serde_json::to_vec(tool).unwrap().len();
    let kept: Vec<_> = tools
        .iter()
        .filter(|tool| !HIDDEN_WHEN_HOOKED.contains(&tool.name.as_ref()))
        .collect();
    let total: usize = tools.iter().map(bytes).sum();
    let kept_total: usize = kept.iter().map(|tool| bytes(tool)).sum();
    let hidden: serde_json::Map<String, Value> = tools
        .iter()
        .filter(|tool| HIDDEN_WHEN_HOOKED.contains(&tool.name.as_ref()))
        .map(|tool| (tool.name.to_string(), json!(bytes(tool))))
        .collect();
    let per_tool: serde_json::Map<String, Value> = tools
        .iter()
        .map(|tool| (tool.name.to_string(), json!(bytes(tool))))
        .collect();
    let report = json!({
        "langspan": env!("CARGO_PKG_VERSION"),
        "tools": tools.len(),
        "tools_bytes": total,
        "hooked_tools": kept.len(),
        "hooked_tools_bytes": kept_total,
        "hidden_bytes": hidden,
        "instructions_bytes": all.instructions().len(),
        "hooked_instructions_bytes": hooked.instructions().len(),
        "per_tool_bytes": per_tool,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    assert_eq!(kept.len() + HIDDEN_WHEN_HOOKED.len(), tools.len());
    assert!(kept_total < total);
}

#[tokio::test]
async fn with_the_daemon_down_a_hooked_server_lists_every_tool() {
    let fixture = Fixture::new();
    let client = fixture.connect(HOOKED_CLAUDE, Some(30_000)).await;
    holds_for(
        "no list-changed notification with the daemon down",
        Duration::from_millis(500),
        || client.seen() == 0,
    )
    .await;
    assert_eq!(client.names().await, every_tool());
    assert_eq!(client.seen(), 0);
    let status = client.call("langspan_status", json!({})).await;
    assert_eq!(status.is_error, Some(true));
}

/// No hook event: every tool. After a recorded Claude Code edit through the
/// hooks: the shorter list, a list-changed notification, instructions naming
/// the hidden tools, and `langspan_admit` still answering. With the daemon
/// gone: every tool again.
#[tokio::test]
async fn a_claude_code_hook_event_shortens_the_list_and_hidden_tools_still_answer() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let mut client = fixture.connect(HOOKED_CLAUDE, Some(30_000)).await;
    let instructions = client.instructions();
    for hidden in HIDDEN_WHEN_HOOKED {
        assert!(instructions.contains(hidden), "{instructions}");
    }
    holds_for(
        "no list-changed notification before a hook event",
        Duration::from_millis(500),
        || client.seen() == 0,
    )
    .await;
    assert_eq!(client.names().await, every_tool(), "no hook event yet");
    assert_eq!(client.seen(), 0);

    fixture.claude_edit();
    client.changed(1).await;
    assert_eq!(client.names().await, shorter_list());

    let admitted = client
        .call(
            "langspan_admit",
            json!({"request_id": "mcp-admit-1", "session_id": CLAUDE_SESSION,
                   "paths": ["a.txt"], "ttl_ms": 5_000}),
        )
        .await;
    assert_eq!(admitted.is_error, Some(false), "{admitted:?}");
    let outcome = &admitted.structured_content.unwrap()["outcome"];
    assert_eq!(outcome["type"], "admitted", "{outcome}");

    fixture.stop_daemon();
    client.changed(2).await;
    assert_eq!(client.names().await, every_tool(), "daemon unavailable");
}

/// A Codex hook event shortens a Codex server's list and not a Claude Code
/// server's in the same checkout; a server started outside the checkout is
/// not affected either.
#[tokio::test]
async fn a_codex_hook_event_shortens_only_the_codex_list_for_its_workspace() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let mut codex = fixture.connect(HOOKED_CODEX, Some(30_000)).await;
    let claude = fixture.connect(HOOKED_CLAUDE, Some(30_000)).await;
    let elsewhere_dir = fixture.base.join("elsewhere");
    fs::create_dir(&elsewhere_dir).unwrap();
    let elsewhere = fixture
        .connect_in(&elsewhere_dir, HOOKED_CODEX, Some(30_000))
        .await;

    fixture.codex_patch();
    codex.changed(1).await;
    assert_eq!(codex.names().await, shorter_list());
    holds_for(
        "no list-changed notification to the other servers",
        Duration::from_millis(1_500),
        || claude.seen() == 0 && elsewhere.seen() == 0,
    )
    .await;
    assert_eq!(claude.seen(), 0);
    assert_eq!(claude.names().await, every_tool());
    assert_eq!(elsewhere.seen(), 0);
    assert_eq!(elsewhere.names().await, every_tool());
}

/// After the quiet period with no further hook event, the list returns to
/// every tool and a second list-changed notification is sent.
#[tokio::test]
async fn the_list_returns_to_every_tool_when_hooks_go_quiet() {
    let mut fixture = Fixture::new();
    fixture.start_daemon().await;
    let mut client = fixture.connect(HOOKED_CLAUDE, Some(4_000)).await;
    fixture.claude_edit();
    client.changed(1).await;
    client.changed(2).await;
    assert_eq!(client.names().await, every_tool());
    fixture.claude_edit_again();
    client.changed(3).await;
}

impl Fixture {
    /// The same recorded edit by the same session again, as a new tool call.
    fn claude_edit_again(&self) {
        for name in ["pre-edit", "post-edit"] {
            let text = self
                .fixture_text(&format!("claude-code-2.1.331/{name}"))
                .replace("toolu_018A5huJynCN32GAjA9oC2mA", "toolu_again");
            self.run_hook("claude-code", &text);
        }
    }
}
