//! One durable commit for a hook batch (issue #963).

use langspan::client::{self, Batch};
use langspan::protocol::Request;
use langspan_core::{Command, Outcome};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

mod support;

fn scratch_path(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "ls-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    ))
}

fn private_dir(path: &Path) {
    std::fs::create_dir(path).unwrap();
    #[cfg(unix)]
    {
        let mode = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700);
        std::fs::set_permissions(path, mode).unwrap();
    }
    #[cfg(windows)]
    langspan_windows::create_private_directory(path).unwrap();
}

struct Owned(Option<std::process::Child>);

impl Owned {
    fn spawn(command: &mut std::process::Command) -> Self {
        Self(Some(command.spawn().expect("start the coordinator")))
    }
    fn child(&mut self) -> &mut std::process::Child {
        self.0
            .as_mut()
            .expect("the coordinator was already stopped")
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.stop();
    }
}

fn daemon_started(state_dir: &Path, daemon: &mut Owned) {
    let status = Request::new(String::from("read"), langspan_core::Command::Status);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(Some(exit)) = daemon.child().try_wait() {
            panic!(
                "the coordinator at {} exited before it answered: {exit}",
                state_dir.display()
            );
        }
        if client::call(state_dir, &status).is_ok() {
            return;
        }
        if Instant::now() > deadline {
            panic!("the coordinator at {} did not answer", state_dir.display());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn start(state_dir: &Path, trace: &Path) -> Owned {
    let mut daemon = Owned::spawn(
        std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_COMMIT_TRACE", trace)
            .args(["daemon", "--state-dir"])
            .arg(state_dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    daemon_started(state_dir, &mut daemon);
    daemon
}

fn batch_commits(trace: &Path) -> usize {
    std::fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .filter(|line| *line == "batch")
        .count()
}

fn registered(state_dir: &Path, workspace_id: &str) -> bool {
    let response = client::call(
        state_dir,
        &Request::new(String::from("read-status"), Command::Status),
    )
    .expect("status");
    match response.outcome {
        Outcome::Status { state, .. } => state.workspaces().contains_key(workspace_id),
        other => panic!("status outcome {other:?}"),
    }
}

fn register(workspace_id: &str, root: &Path) -> Command {
    Command::WorkspaceRegister {
        workspace_id: workspace_id.to_owned(),
        root: root.display().to_string(),
    }
}

fn join(workspace_id: &str) -> Command {
    Command::SessionRegister {
        session_id: String::from("session-1"),
        workspace_id: workspace_id.to_owned(),
        parent: None,
        headless: matches!(0, 1),
    }
}

#[test]
fn a_hook_batch_commits_once_and_replays_after_restart() {
    let state_dir = scratch_path("hook-batch");
    private_dir(&state_dir);
    let root = scratch_path("hook-batch-root");
    std::fs::create_dir(&root).unwrap();
    let trace = state_dir.join("commits.log");
    let mut daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let workspace = batch
        .call(
            &Request::new(String::from("ws-reg"), register("batch-work", &root)),
            deadline,
        )
        .unwrap();
    let session = batch
        .call(
            &Request::new(String::from("sess-reg"), join("batch-work")),
            deadline,
        )
        .unwrap();
    let committed = batch.end(matches!(0, 0), deadline).unwrap();
    assert!(committed);
    assert!(!workspace.replayed);
    assert!(!session.replayed);
    assert_eq!(batch_commits(&trace), before + 1);
    assert!(registered(&state_dir, "batch-work"));

    daemon.stop();
    let _daemon = start(&state_dir, &trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let workspace = batch
        .call(
            &Request::new(String::from("ws-reg"), register("batch-work", &root)),
            deadline,
        )
        .unwrap();
    let session = batch
        .call(
            &Request::new(String::from("sess-reg"), join("batch-work")),
            deadline,
        )
        .unwrap();
    let committed = batch.end(matches!(0, 0), deadline).unwrap();
    assert_eq!(committed, matches!(0, 1));
    assert!(workspace.replayed);
    assert!(session.replayed);
    assert_eq!(batch_commits(&trace), before + 1);
}

#[test]
fn a_read_only_hook_batch_commits_nothing() {
    let state_dir = scratch_path("hook-batch-read");
    private_dir(&state_dir);
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let response = batch
        .call(
            &Request::new(String::from("only-read"), Command::Status),
            deadline,
        )
        .unwrap();
    assert!(matches!(response.outcome, Outcome::Status { .. }));
    let committed = batch.end(matches!(0, 0), deadline).unwrap();
    assert_eq!(committed, matches!(0, 1));
    assert_eq!(batch_commits(&trace), before);
}

#[test]
fn a_dropped_hook_batch_leaves_no_partial_registration() {
    let state_dir = scratch_path("hook-batch-drop");
    private_dir(&state_dir);
    let root = scratch_path("hook-batch-drop-root");
    std::fs::create_dir(&root).unwrap();
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let response = batch
        .call(
            &Request::new(String::from("ws-lost"), register("lost-work", &root)),
            deadline,
        )
        .unwrap();
    assert!(!response.replayed);
    batch.end(matches!(0, 1), deadline).unwrap();
    assert!(!registered(&state_dir, "lost-work"));
    assert_eq!(batch_commits(&trace), before);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let response = batch
        .call(
            &Request::new(String::from("ws-lost"), register("lost-work", &root)),
            deadline,
        )
        .unwrap();
    batch.end(matches!(0, 0), deadline).unwrap();
    assert!(!response.replayed);
    assert!(registered(&state_dir, "lost-work"));
    assert_eq!(batch_commits(&trace), before + 1);
}

fn error_code(response: &langspan::protocol::Response) -> &str {
    match &response.outcome {
        Outcome::Error { code, .. } => code,
        other => panic!("expected an error, got {other:?}"),
    }
}

fn trace_lines(trace: &Path) -> Vec<String> {
    std::fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Every commit line once the file has stopped growing, including a scan
/// that finishes after the hook process exits.
fn settled(trace: &Path) -> Vec<String> {
    let mut last = String::new();
    let mut stable = 0;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let text = std::fs::read_to_string(trace).unwrap_or_default();
        if text == last {
            stable += 1;
            if stable >= 4 {
                return text.lines().map(str::to_owned).collect();
            }
        } else {
            last = text;
            stable = 0;
        }
        if Instant::now() > deadline {
            return last.lines().map(str::to_owned).collect();
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn added<'a>(before: &'a [String], after: &'a [String]) -> &'a [String] {
    assert!(
        after.starts_with(before),
        "commit trace was rewritten:\n{before:?}\n{after:?}"
    );
    &after[before.len()..]
}

fn batches(lines: &[String]) -> usize {
    lines.iter().filter(|line| line.as_str() == "batch").count()
}

fn session_present(state_dir: &Path, session_id: &str) -> bool {
    let response = client::call(
        state_dir,
        &Request::new(String::from("read-sessions"), Command::Status),
    )
    .expect("status");
    match response.outcome {
        Outcome::Status { state, .. } => state.sessions().contains_key(session_id),
        other => panic!("status outcome {other:?}"),
    }
}

fn start_limited(state_dir: &Path, trace: &Path, hold_ms: &str) -> Owned {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_COMMIT_TRACE", trace)
        .env("LANGSPAN_BATCH_HOLD_MS", hold_ms)
        .args(["daemon", "--state-dir"])
        .arg(state_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut daemon = Owned::spawn(&mut command);
    daemon_started(state_dir, &mut daemon);
    daemon
}

fn prepare_work(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join("README"), "notes\n").unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Owner")
            .env("GIT_AUTHOR_EMAIL", "owner@example.invalid")
            .env("GIT_COMMITTER_NAME", "Owner")
            .env("GIT_COMMITTER_EMAIL", "owner@example.invalid")
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "start"]);
}

fn hook_event(
    state_dir: &Path,
    root: &Path,
    workspace: &str,
    event: &serde_json::Value,
) -> std::process::Output {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["hook", "claude-code", "--state-dir"])
        .arg(state_dir)
        .args(["--workspace", workspace, "--root"])
        .arg(root)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("hook");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn session_start(root: &Path, session: &str) -> serde_json::Value {
    serde_json::json!({
        "session_id": session,
        "transcript_path": "/dev/null",
        "cwd": root,
        "hook_event_name": "SessionStart",
        "source": "startup",
    })
}

#[test]
fn a_finish_without_a_transaction_is_refused() {
    let state_dir = scratch_path("hook-batch-none");
    private_dir(&state_dir);
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = trace_lines(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let error = batch.end(matches!(0, 0), deadline).unwrap_err();
    assert!(error.to_string().contains("did not commit"), "{error}");
    assert_eq!(batches(added(&before, &trace_lines(&trace))), 0);
}

#[test]
fn a_batched_owner_grant_and_a_bad_request_id_are_refused() {
    let state_dir = scratch_path("hook-batch-grant");
    private_dir(&state_dir);
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    let grant = batch
        .call(
            &Request::new(
                String::from("set-policy"),
                Command::SetPolicy {
                    workspace_id: String::from("batch-work"),
                    case: langspan_core::PolicyCase::Conflict,
                    policy: langspan_core::Policy::Refuse,
                    wait_ms: None,
                },
            ),
            deadline,
        )
        .unwrap();
    assert_eq!(error_code(&grant), "owner_grant_off");
    let invalid = batch
        .call(
            &Request::new(String::from("bad id"), Command::Status),
            deadline,
        )
        .unwrap();
    assert_eq!(error_code(&invalid), "invalid_request_id");
    let committed = batch.end(matches!(0, 0), deadline).unwrap();
    assert_eq!(committed, matches!(0, 1));
    assert_eq!(batch_commits(&trace), before);
}

#[test]
fn a_second_batch_commits_on_its_own() {
    let state_dir = scratch_path("hook-batch-two");
    private_dir(&state_dir);
    let root_a = scratch_path("hook-batch-two-a");
    let root_b = scratch_path("hook-batch-two-b");
    std::fs::create_dir(&root_a).unwrap();
    std::fs::create_dir(&root_b).unwrap();
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut first = Batch::open(&state_dir, deadline).unwrap();
    first
        .call(
            &Request::new(String::from("ws-a"), register("work-a", &root_a)),
            deadline,
        )
        .unwrap();
    let state = state_dir.clone();
    let (opened, opened_rx) = std::sync::mpsc::channel();
    let other = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut second = Batch::open(&state, deadline).unwrap();
        opened.send(()).expect("the test is still waiting");
        second
            .call(
                &Request::new(String::from("ws-b"), register("work-b", &root_b)),
                deadline,
            )
            .unwrap();
        second.end(matches!(0, 0), deadline).unwrap()
    });
    opened_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the other batch opened");
    support::holds_for(
        "the other batch stays parked behind the first",
        Duration::from_millis(200),
        || !other.is_finished(),
    );
    let committed = first.end(matches!(0, 0), deadline).unwrap();
    assert!(committed);
    let other_committed = other.join().unwrap();
    assert!(other_committed);
    assert!(registered(&state_dir, "work-a"));
    assert!(registered(&state_dir, "work-b"));
    assert_eq!(batch_commits(&trace), before + 2);
}

#[test]
fn a_dropped_batch_does_not_discard_another_hook() {
    let state_dir = scratch_path("hook-batch-overlap");
    private_dir(&state_dir);
    let held = scratch_path("hook-batch-overlap-held");
    let work = scratch_path("hook-batch-overlap-work");
    std::fs::create_dir(&held).unwrap();
    prepare_work(&work);
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut first = Batch::open(&state_dir, deadline).unwrap();
    first
        .call(
            &Request::new(String::from("ws-held"), register("held-work", &held)),
            deadline,
        )
        .unwrap();
    let state = state_dir.clone();
    let root = work.clone();
    let hook = std::thread::spawn(move || {
        hook_event(&state, &root, "work", &session_start(&root, "alice"))
    });
    support::holds_for(
        "the hook stays parked behind the open batch",
        Duration::from_millis(250),
        || !hook.is_finished(),
    );
    first.end(matches!(0, 1), deadline).unwrap();
    hook.join().unwrap();
    assert!(!registered(&state_dir, "held-work"));
    assert!(registered(&state_dir, "work"));
    assert!(session_present(&state_dir, "claude-code.alice"));
}

#[test]
fn an_expired_batch_does_not_finish_successfully() {
    let state_dir = scratch_path("hook-batch-expire");
    private_dir(&state_dir);
    let root = scratch_path("hook-batch-expire-root");
    std::fs::create_dir(&root).unwrap();
    let trace = state_dir.join("commits.log");
    let _daemon = start_limited(&state_dir, &trace, "300");
    let before = batch_commits(&trace);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    batch
        .call(
            &Request::new(String::from("ws-expire"), register("expire-work", &root)),
            deadline,
        )
        .unwrap();
    let state = state_dir.clone();
    let reader = std::thread::spawn(move || {
        client::call(
            &state,
            &Request::new(String::from("read-while-held"), Command::Status),
        )
        .expect("a later client still gets an answer")
    });
    support::wait_until(
        "the held batch to expire and let the later client answer",
        Duration::from_secs(5),
        || reader.is_finished(),
    );
    let error = batch.end(matches!(0, 0), deadline).unwrap_err();
    assert!(error.to_string().contains("did not commit"), "{error}");
    let status = reader.join().unwrap();
    assert!(matches!(status.outcome, Outcome::Status { .. }));
    assert!(!registered(&state_dir, "expire-work"));
    assert_eq!(batch_commits(&trace), before);
}

#[test]
fn a_real_hook_counts_every_commit_including_confirmation() {
    let state_dir = scratch_path("hook-batch-whole");
    private_dir(&state_dir);
    let work = scratch_path("hook-batch-whole-work");
    prepare_work(&work);
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    hook_event(&state_dir, &work, "work", &session_start(&work, "alice"));
    hook_event(&state_dir, &work, "work", &session_start(&work, "bob"));
    let sent = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .current_dir(&work)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(&state_dir)
        .args([
            "message",
            "work",
            "look at the notes",
            "--from",
            "claude-code.alice",
            "--to",
            "claude-code.bob",
            "--request-id",
            "note-for-bob",
        ])
        .output()
        .unwrap();
    assert!(
        sent.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let before = settled(&trace);
    let prompt = serde_json::json!({
        "session_id": "bob",
        "transcript_path": "/dev/null",
        "cwd": &work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "continue",
    });
    let output = hook_event(&state_dir, &work, "work", &prompt);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("look at the notes"),
        "the prompt hook did not deliver the message: {stdout}"
    );
    let after = settled(&trace);
    let delta = added(&before, &after);
    assert_eq!(batches(delta), 1, "the hook stages one commit: {delta:?}");
    assert!(
        delta.iter().any(|line| line == "write"),
        "the post-output confirmation is its own commit: {delta:?}"
    );
    assert!(
        delta.len() > 1,
        "counting only the batch line hides the rest of the hook: {delta:?}"
    );
}

fn stored_requests(state_dir: &Path) -> Vec<(String, Command)> {
    let connection = rusqlite::Connection::open(state_dir.join("state.sqlite3")).unwrap();
    let mut statement = connection
        .prepare("SELECT request_id, command_json FROM receipts ORDER BY rowid")
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|row| {
            let (id, command) = row.unwrap();
            (
                id,
                serde_json::from_str::<Command>(&command).expect("stored command"),
            )
        })
        .collect()
}

#[test]
fn a_real_hook_replays_stored_requests_after_restart() {
    let state_dir = scratch_path("hook-batch-restart");
    private_dir(&state_dir);
    let work = scratch_path("hook-batch-restart-work");
    prepare_work(&work);
    let trace = state_dir.join("commits.log");
    let mut daemon = start(&state_dir, &trace);
    hook_event(&state_dir, &work, "work", &session_start(&work, "alice"));
    let before = settled(&trace);
    assert!(session_present(&state_dir, "claude-code.alice"));
    assert!(batches(&before) >= 1, "{before:?}");
    daemon.stop();
    let requests = stored_requests(&state_dir);
    assert!(!requests.is_empty());
    let _daemon = start(&state_dir, &trace);
    assert!(session_present(&state_dir, "claude-code.alice"));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut batch = Batch::open(&state_dir, deadline).unwrap();
    for (id, command) in &requests {
        let response = batch
            .call(&Request::new(id.clone(), command.clone()), deadline)
            .unwrap();
        assert!(response.replayed, "{id} {response:?}");
    }
    let committed = batch.end(matches!(0, 0), deadline).unwrap();
    assert_eq!(committed, matches!(0, 1));
    let after = trace_lines(&trace);
    assert_eq!(
        batches(&after),
        batches(&before),
        "replaying the hook's request ids committed: {}",
        added(&before, &after).join(",")
    );
}

/// Dropping a batch while its phase unwinds discards the staged commands.
#[test]
fn a_partial_batch_is_discarded_when_its_phase_unwinds() {
    let state_dir = scratch_path("hook-batch-unwind");
    private_dir(&state_dir);
    let root = scratch_path("hook-batch-unwind-root");
    std::fs::create_dir(&root).unwrap();
    let trace = state_dir.join("commits.log");
    let _daemon = start(&state_dir, &trace);
    let before = batch_commits(&trace);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut batch = Batch::open(&state_dir, deadline).unwrap();
        batch
            .call(
                &Request::new(String::from("ws-unwind"), register("unwound-work", &root)),
                deadline,
            )
            .unwrap();
        panic!("the phase unwound before it finished");
    }));
    assert!(caught.is_err());
    assert!(!registered(&state_dir, "unwound-work"));
    assert_eq!(batch_commits(&trace), before);
}
