//! Real-coordinator, real-SQLite acceptance tests for the two-boundary hook
//! batch commit contract (issue #963, ADR 0001).
//!
//! Commits are counted via `LANGSPAN_COMMIT_TRACE` (one line per durable SQLite
//! `transaction.commit()`, with background commits named `background:*`).

#![cfg(unix)]

mod support;

use langspan::{
    client,
    protocol::{Request, Response, encode},
};
use langspan_core::{Command, ErrorCode, Outcome, ToolIdentity};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(_label: &str) -> PathBuf {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("hb-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

struct Trace {
    path: PathBuf,
    seen: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Commits {
    batch: usize,
    confirm_output: usize,
    write: usize,
    background: Vec<String>,
    other: Vec<String>,
}

impl Commits {
    fn hook_pre_output(&self) -> usize {
        self.batch + self.write
    }

    fn hook_total(&self) -> usize {
        self.batch + self.confirm_output + self.write
    }
}

impl Trace {
    fn new(path: PathBuf) -> Self {
        Self { path, seen: 0 }
    }

    fn drain(&mut self) -> Commits {
        let text = fs::read_to_string(&self.path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let mut counts = Commits::default();
        for line in lines.iter().skip(self.seen) {
            match *line {
                "batch" => counts.batch += 1,
                "confirm_output" => counts.confirm_output += 1,
                "write" => counts.write += 1,
                other if other.starts_with("background:") => {
                    counts.background.push(other.to_owned());
                }
                other => counts.other.push(other.to_owned()),
            }
        }
        self.seen = lines.len();
        counts
    }
}

struct World {
    base: PathBuf,
    state: PathBuf,
    work: PathBuf,
    trace: Trace,
    daemon: Option<Child>,
    extra_env: Vec<(String, String)>,
}

impl World {
    fn new(label: &str) -> Self {
        Self::with_env(label, Vec::new())
    }

    fn with_env(label: &str, extra_env: Vec<(String, String)>) -> Self {
        let base = scratch_dir(label);
        let state = base.join("s");
        let work = base.join("w");
        fs::create_dir_all(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(&work).unwrap();
        support::git(&work, &["init", "--quiet"]);
        support::git(&work, &["config", "user.email", "test@example.com"]);
        support::git(&work, &["config", "user.name", "Test"]);
        fs::write(work.join("a.txt"), "hello\n").unwrap();
        support::git(&work, &["add", "."]);
        support::git(&work, &["commit", "--quiet", "-m", "init"]);
        let trace = Trace::new(base.join("commits.log"));
        let mut world = Self {
            base,
            state,
            work,
            trace,
            daemon: None,
            extra_env,
        };
        world.start();
        world
    }

    fn start(&mut self) {
        let log = self.base.join("daemon.stderr");
        let stderr_file = fs::File::create(&log).unwrap();
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .args(["daemon", "--state-dir"])
            .arg(&self.state)
            .env("LANGSPAN_COMMIT_TRACE", &self.trace.path)
            // Keep background observer calm unless explicitly triggered.
            .env("LANGSPAN_TEST_SCAN_EVERY_MS", "60000")
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr_file));
        for (key, value) in &self.extra_env {
            command.env(key, value);
        }
        let child = command.spawn().unwrap();
        self.daemon = Some(child);
        let probe = Request::new(String::from("ready"), Command::Status);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(child) = self.daemon.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                let err = fs::read_to_string(&log).unwrap_or_default();
                panic!("coordinator exited before ready: {status}: {err}");
            }
            if client::call(&self.state, &probe).is_ok() {
                let _ = self.trace.drain();
                return;
            }
            assert!(
                Instant::now() < deadline,
                "coordinator did not become ready"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // If a short-lived git child inherited the state lock fd during SIGKILL,
        // wait briefly until the lock is released before restarting.
        let lock_path = self.state.join("daemon.lock");
        if let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
        {
            let deadline = Instant::now() + Duration::from_secs(5);
            while file.try_lock().is_err() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = file.unlock();
        }
    }

    fn restart(&mut self) {
        self.stop();
        self.start();
    }

    fn call(&self, id: &str, command: Command) -> Response {
        client::call(&self.state, &Request::new(id.to_owned(), command)).unwrap()
    }

    fn run_claude_hook(&self, payload: &Value) -> (String, String, i32) {
        self.claude_hook_with(
            &["--workspace", "work", "--root", self.work.to_str().unwrap()],
            payload,
        )
    }

    fn claude_hook_with(&self, scope: &[&str], payload: &Value) -> (String, String, i32) {
        let mut command = self.hook_command("claude-code");
        Self::hook_output(command.args(scope), payload)
    }

    fn hook_command(&self, vendor: &str) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", vendor, "--budget-ms", "4000", "--state-dir"])
            .arg(&self.state);
        command
    }

    fn hook_output(command: &mut Process, payload: &Value) -> (String, String, i32) {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.code().unwrap_or(-1),
        )
    }

    fn open_raw_batch(&self) -> RawBatch {
        let stream = UnixStream::connect(self.state.join("daemon.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        RawBatch {
            reader: BufReader::new(stream),
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

struct RawBatch {
    reader: BufReader<UnixStream>,
}

impl RawBatch {
    fn send_json(&mut self, value: &Value) -> Value {
        let frame = encode(value).unwrap();
        let stream = self.reader.get_mut();
        stream.write_all(&frame).unwrap();
        stream.flush().unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("invalid JSON {line:?}: {e}"))
    }

    fn call(&mut self, id: &str, command: Command) -> Response {
        let req = Request::new(id.to_owned(), command);
        let value = self.send_json(&json!({
            "op": "batch",
            "phase": "call",
            "request": req,
        }));
        serde_json::from_value(value).unwrap()
    }

    fn pause(&mut self) -> Value {
        self.send_json(&json!({"op": "batch", "phase": "pause"}))
    }

    fn finish(&mut self) -> Value {
        self.send_json(&json!({"op": "batch", "phase": "finish"}))
    }
}

fn admit_cmd(session_id: &str, op_id: &str, path: &str) -> Command {
    Command::AdmitTool {
        session_id: session_id.to_owned(),
        paths: vec![path.to_owned()],
        ttl_ms: 30_000,
        operation: ToolIdentity {
            operation_id: op_id.to_owned(),
            source: "claude-code".into(),
            tool: "Write".into(),
            input_digest: "ab".repeat(32),
        },
        base: Vec::new(),
        regions: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        keys: Vec::new(),
        called: Vec::new(),
    }
}

#[test]
fn real_hook_lifecycle_commits_at_most_once_pre_output_without_message_delivery() {
    let mut w = World::new("lifecycle");
    let file = w.work.join("a.txt");

    // 1. SessionStart (multiple commands: workspace register, session register, presence, liveness, turn, brief)
    let (_, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "SessionStart",
        "source": "startup"
    }));
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert!(c.hook_pre_output() <= 1, "SessionStart commits: {c:?}");
    assert_eq!(c.batch, 1, "expected 1 staged batch commit: {c:?}");
    assert_eq!(c.confirm_output, 0, "no message delivered: {c:?}");
    assert_eq!(c.write, 0, "no unbatched writes: {c:?}");

    // 2. PostToolUse Read
    let (_, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "PostToolUse",
        "tool_name": "Read",
        "tool_use_id": "r1",
        "tool_input": {"file_path": file}
    }));
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "Read commits: {c:?}");
    assert_eq!(c.confirm_output, 0, "{c:?}");
    assert_eq!(c.write, 0, "{c:?}");

    // 3. PreToolUse Write
    let (_, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "w1",
        "tool_input": {"file_path": file, "content": "updated\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "PreToolUse commits: {c:?}");
    assert_eq!(c.confirm_output, 0, "{c:?}");
    assert_eq!(c.write, 0, "{c:?}");

    // 4. PostToolUse Write
    fs::write(&file, "updated\n").unwrap();
    let (_, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_use_id": "w1",
        "tool_input": {"file_path": file, "content": "updated\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "PostToolUse commits: {c:?}");
    assert_eq!(c.confirm_output, 0, "{c:?}");
    assert_eq!(c.write, 0, "{c:?}");

    // 5. UserPromptSubmit (no pending messages)
    let (_, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "continue"
    }));
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "UserPromptSubmit commits: {c:?}");
    assert_eq!(c.confirm_output, 0, "{c:?}");
    assert_eq!(c.write, 0, "{c:?}");
}

#[test]
fn real_hook_delivering_a_message_pays_one_pre_output_and_one_post_output_commit() {
    let mut w = World::new("message-two-boundary");
    // Register Alice and Bob.
    let (_, _, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "SessionStart",
        "source": "startup"
    }));
    assert_eq!(code, 0);
    let (_, _, code) = w.run_claude_hook(&json!({
        "session_id": "bob",
        "cwd": w.work,
        "hook_event_name": "SessionStart",
        "source": "startup"
    }));
    assert_eq!(code, 0);

    // Bob sends Alice a direct message.
    let sent = w.call(
        "msg-1",
        Command::SendMessage {
            workspace_id: "work".into(),
            from: Some("claude-code.bob".into()),
            to: Some("claude-code.alice".into()),
            text: "please rebase before touching a.txt".into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    assert!(
        matches!(sent.outcome, Outcome::MessageSent { .. }),
        "{sent:?}"
    );
    let _ = w.trace.drain();

    // Alice's UserPromptSubmit delivers the message: <= 1 pre-output batch + <= 1 post-output confirm.
    let (stdout, stderr, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "next step"
    }));
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains("please rebase before touching a.txt"),
        "message missing from stdout: {stdout}"
    );
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "pre-output batch commit: {c:?}");
    assert_eq!(
        c.confirm_output, 1,
        "post-output confirmation commit: {c:?}"
    );
    assert_eq!(c.write, 0, "{c:?}");

    // Next prompt does NOT redeliver the message and pays 0 post-output commits.
    let (stdout2, stderr2, code2) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "another step"
    }));
    assert_eq!(code2, 0, "{stderr2}");
    assert!(
        !stdout2.contains("please rebase before touching a.txt"),
        "message redelivered: {stdout2}"
    );
    let c2 = w.trace.drain();
    assert_eq!(c2.batch, 1, "{c2:?}");
    assert_eq!(c2.confirm_output, 0, "no second post-output commit: {c2:?}");
}

#[test]
fn interrupted_stdout_before_confirmation_preserves_message_for_redelivery() {
    let mut w = World::new("broken-stdout");
    let (_, _, code) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "SessionStart",
        "source": "startup"
    }));
    assert_eq!(code, 0);
    let (_, _, code) = w.run_claude_hook(&json!({
        "session_id": "bob",
        "cwd": w.work,
        "hook_event_name": "SessionStart",
        "source": "startup"
    }));
    assert_eq!(code, 0);
    let sent = w.call(
        "msg-epipe",
        Command::SendMessage {
            workspace_id: "work".into(),
            from: Some("claude-code.bob".into()),
            to: Some("claude-code.alice".into()),
            text: "survives broken pipe".into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    assert!(
        matches!(sent.outcome, Outcome::MessageSent { .. }),
        "{sent:?}"
    );
    let _ = w.trace.drain();

    // Run real hook with its stdout connected to a pipe whose read end is closed
    // immediately so write_output fails with EPIPE before post-output confirmation.
    let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hook", "claude-code", "--state-dir"])
        .arg(&w.state)
        .args(["--workspace", "work", "--root"])
        .arg(&w.work)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Drop the read end of stdout before feeding stdin so stdout write hits EPIPE.
    drop(child.stdout.take());
    let payload = json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "check"
    });
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(1),
        "expected output_failed: {stderr}"
    );
    assert!(stderr.contains("output_failed"), "{stderr}");
    let c = w.trace.drain();
    assert_eq!(c.batch, 1, "pre-output offer persisted: {c:?}");
    assert_eq!(
        c.confirm_output, 0,
        "broken stdout must skip post-output confirmation: {c:?}"
    );

    // Next hook with healthy stdout receives and confirms the preserved message.
    let (stdout, stderr2, code2) = w.run_claude_hook(&json!({
        "session_id": "alice",
        "cwd": w.work,
        "hook_event_name": "UserPromptSubmit",
        "prompt": "retry"
    }));
    assert_eq!(code2, 0, "{stderr2}");
    assert!(
        stdout.contains("survives broken pipe"),
        "message was lost instead of redelivered: {stdout}"
    );
    let c2 = w.trace.drain();
    assert_eq!(c2.batch, 1, "{c2:?}");
    assert_eq!(c2.confirm_output, 1, "{c2:?}");
}

#[test]
fn pure_read_only_and_pure_replay_batches_commit_zero_times() {
    let mut w = World::new("zero-commits");
    let root = w.work.display().to_string();

    // Seed two receipts in one committed batch.
    let mut seed = w.open_raw_batch();
    let ws = seed.call(
        "seed-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: root.clone(),
        },
    );
    assert!(matches!(ws.outcome, Outcome::Workspace { .. }), "{ws:?}");
    let sess = seed.call(
        "seed-sess",
        Command::SessionRegister {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    assert!(matches!(sess.outcome, Outcome::Session { .. }), "{sess:?}");
    let ack = seed.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], true, "{ack}");
    let c = w.trace.drain();
    assert_eq!(c.hook_total(), 1, "{c:?}");

    // Pure read-only batch -> 0 durable commits.
    let mut reads = w.open_raw_batch();
    let st = reads.call("read-1", Command::Status);
    assert!(matches!(st.outcome, Outcome::Status { .. }), "{st:?}");
    let holders = reads.call(
        "read-2",
        Command::Holders {
            session_id: "claude-code.alice".into(),
            paths: vec!["a.txt".into()],
            base: Vec::new(),
            regions: Vec::new(),
        },
    );
    assert!(
        matches!(holders.outcome, Outcome::Holders { .. }),
        "{holders:?}"
    );
    let ack = reads.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
    let c = w.trace.drain();
    assert_eq!(c.hook_total(), 0, "read-only batch must not commit: {c:?}");

    // Pure replay batch (only known receipts) -> 0 durable commits.
    let mut replay = w.open_raw_batch();
    let ws_r = replay.call(
        "seed-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root,
        },
    );
    assert!(ws_r.replayed, "{ws_r:?}");
    let sess_r = replay.call(
        "seed-sess",
        Command::SessionRegister {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    assert!(sess_r.replayed, "{sess_r:?}");
    let ack = replay.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
    let c = w.trace.drain();
    assert_eq!(
        c.hook_total(),
        0,
        "replay-only batch must not commit: {c:?}"
    );
}

#[test]
fn retry_of_any_request_id_from_finished_batch_survives_restart_and_rejects_conflict() {
    let mut w = World::new("restart-replay");
    let root = w.work.display().to_string();

    let mut batch = w.open_raw_batch();
    let ws = batch.call(
        "r-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: root.clone(),
        },
    );
    assert!(matches!(ws.outcome, Outcome::Workspace { .. }), "{ws:?}");
    let sess = batch.call(
        "r-sess",
        Command::SessionRegister {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    assert!(matches!(sess.outcome, Outcome::Session { .. }), "{sess:?}");
    let admitted = batch.call("r-admit", admit_cmd("claude-code.alice", "op-1", "a.txt"));
    let Outcome::Admitted { lease } = &admitted.outcome else {
        panic!("expected admission: {admitted:?}");
    };
    let ack = batch.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], true, "{ack}");
    assert_eq!(w.trace.drain().hook_total(), 1);

    // Real coordinator restart.
    w.restart();

    let ws_retry = w.call(
        "r-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: root.clone(),
        },
    );
    assert!(ws_retry.replayed, "{ws_retry:?}");
    assert!(matches!(ws_retry.outcome, Outcome::Workspace { .. }));

    let sess_retry = w.call(
        "r-sess",
        Command::SessionRegister {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    assert!(sess_retry.replayed, "{sess_retry:?}");
    assert!(matches!(sess_retry.outcome, Outcome::Session { .. }));

    let admit_retry = w.call("r-admit", admit_cmd("claude-code.alice", "op-1", "a.txt"));
    assert!(admit_retry.replayed, "{admit_retry:?}");
    let Outcome::Admitted {
        lease: replayed_lease,
    } = admit_retry.outcome
    else {
        panic!("expected replayed admission: {admit_retry:?}");
    };
    assert_eq!(replayed_lease.lease_id, lease.lease_id);
    assert_eq!(admit_retry.lease_valid, Some(false));

    // Reusing one of the batch's request IDs for a different command is rejected.
    let conflict = w.call(
        "r-admit",
        admit_cmd("claude-code.alice", "op-1", "other.txt"),
    );
    assert!(
        matches!(&conflict.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
        "{conflict:?}"
    );
    let c = w.trace.drain();
    assert_eq!(c.hook_total(), 0, "expected 0 hook commits: {c:?}");
}

#[test]
fn drop_before_finish_leaves_zero_commits_and_zero_partial_state() {
    let mut w = World::new("drop-abort");
    let root = w.work.display().to_string();

    {
        let mut batch = w.open_raw_batch();
        let ws = batch.call(
            "drop-ws",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root,
            },
        );
        assert!(matches!(ws.outcome, Outcome::Workspace { .. }), "{ws:?}");
        let sess = batch.call(
            "drop-sess",
            Command::SessionRegister {
                session_id: "claude-code.alice".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
        assert!(matches!(sess.outcome, Outcome::Session { .. }), "{sess:?}");
        let admitted = batch.call(
            "drop-admit",
            admit_cmd("claude-code.alice", "op-drop", "a.txt"),
        );
        assert!(
            matches!(admitted.outcome, Outcome::Admitted { .. }),
            "{admitted:?}"
        );
        // Drop without calling finish!
    }

    // Wait until a status read succeeds (proving abort completed) and check published state.
    let status = w.call("after-drop", Command::Status);
    let Outcome::Status { state, .. } = status.outcome else {
        panic!("{status:?}");
    };
    assert!(state.workspaces().is_empty(), "{:?}", state.workspaces());
    assert!(state.sessions().is_empty(), "{:?}", state.sessions());
    assert!(state.leases().is_empty(), "{:?}", state.leases());
    assert_eq!(
        w.trace.drain().hook_total(),
        0,
        "dropped batch must not commit"
    );
}

#[test]
fn concurrent_connection_waits_and_never_sees_uncommitted_staged_state() {
    let mut w = World::new("isolation");
    let root = w.work.display().to_string();

    let mut held = w.open_raw_batch();
    let ws = held.call(
        "iso-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root,
        },
    );
    assert!(matches!(ws.outcome, Outcome::Workspace { .. }), "{ws:?}");

    // Another client sends Status while `held` is open; it must wait until `held` ends
    // and never observe uncommitted staged state.
    let state_dir = w.state.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let resp = client::call(&state_dir, &Request::new("iso-read", Command::Status)).unwrap();
        let _ = done_tx.send(resp);
    });

    // Give the second connection a moment to park behind the held batch.
    assert!(
        done_rx.recv_timeout(Duration::from_millis(80)).is_err(),
        "other connection must wait while batch is active"
    );

    // Drop `held` without finishing -> uncommitted state discarded -> parked reader proceeds.
    drop(held);
    let resp = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("parked reader must proceed once batch aborts");
    reader.join().unwrap();
    let Outcome::Status { state, .. } = resp.outcome else {
        panic!("{resp:?}");
    };
    assert!(
        state.workspaces().is_empty(),
        "uncommitted workspace leaked: {:?}",
        state.workspaces()
    );
    let c = w.trace.drain();
    assert_eq!(c.hook_total(), 0, "expected 0 hook commits: {c:?}");
}

#[test]
fn paused_batch_lets_holder_release_and_revalidates_admission() {
    let mut w = World::new("pause-resume");
    let root = w.work.display().to_string();

    let _ = w.call(
        "ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root,
        },
    );
    for session_id in ["claude-code.alice", "claude-code.bob"] {
        let _ = w.call(
            session_id,
            Command::SessionRegister {
                session_id: session_id.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
    }
    let alice_admit = w.call(
        "alice-admit",
        admit_cmd("claude-code.alice", "a-op", "a.txt"),
    );
    let Outcome::Admitted { lease } = alice_admit.outcome else {
        panic!("{alice_admit:?}");
    };
    let _ = w.trace.drain();

    // Bob opens a batch, hits conflict, pauses so Alice can release.
    let mut bob = w.open_raw_batch();
    let conflict = bob.call("bob-try-1", admit_cmd("claude-code.bob", "b-op", "a.txt"));
    assert!(
        matches!(conflict.outcome, Outcome::Conflict { .. }),
        "{conflict:?}"
    );
    let paused = bob.pause();
    assert_eq!(paused["ok"], true, "{paused}");

    // While Bob is paused, Alice commits Complete.
    let done = w.call(
        "alice-complete",
        Command::Complete {
            session_id: "claude-code.alice".into(),
            lease_id: lease.lease_id,
        },
    );
    assert!(
        matches!(done.outcome, Outcome::Completed { .. }),
        "{done:?}"
    );

    // Bob polls Holders while paused -> empty.
    let holders = bob.call(
        "bob-holders",
        Command::Holders {
            session_id: "claude-code.bob".into(),
            paths: vec!["a.txt".into()],
            base: Vec::new(),
            regions: Vec::new(),
        },
    );
    let Outcome::Holders { holders } = holders.outcome else {
        panic!("{holders:?}");
    };
    assert!(holders.is_empty(), "{holders:?}");

    // Bob re-admits -> resumes batch on updated published state -> Admitted, commits in 1 batch.
    let admitted = bob.call("bob-try-2", admit_cmd("claude-code.bob", "b-op-2", "a.txt"));
    assert!(
        matches!(admitted.outcome, Outcome::Admitted { .. }),
        "{admitted:?}"
    );
    let ack = bob.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], true, "{ack}");
    let c = w.trace.drain();
    // Alice's direct Complete = 1 `write`, Bob's whole resumed batch = 1 `batch`.
    assert_eq!(c.write, 1, "{c:?}");
    assert_eq!(c.batch, 1, "{c:?}");
}

#[test]
fn absent_expired_and_reused_batches_fail_explicitly_with_diagnostics() {
    let mut w = World::with_env(
        "expired",
        vec![("LANGSPAN_BATCH_HOLD_MS".into(), "60".into())],
    );
    let root = w.work.display().to_string();

    // 1. Finish with no staged calls -> explicit error.
    let mut empty = w.open_raw_batch();
    let ack = empty.finish();
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
    assert_eq!(
        ack["code"],
        ErrorCode::CoordinationUnavailable.as_str(),
        "{ack}"
    );

    // 2. Expired hold -> finish refused, 0 commits, 0 partial state.
    let mut exp = w.open_raw_batch();
    let ws = exp.call(
        "exp-ws",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root,
        },
    );
    assert!(matches!(ws.outcome, Outcome::Workspace { .. }), "{ws:?}");
    // Poll until a status read from another connection succeeds, proving the 60ms hold expired.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let st = w.call("exp-check", Command::Status);
        if let Outcome::Status { state, .. } = st.outcome {
            assert!(state.workspaces().is_empty(), "{:?}", state.workspaces());
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let ack = exp.finish();
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
    assert_eq!(
        ack["code"],
        ErrorCode::CoordinationUnavailable.as_str(),
        "{ack}"
    );
    let c = w.trace.drain();
    assert_eq!(c.hook_total(), 0, "expected 0 hook commits: {c:?}");
}

#[test]
fn owner_grant_refusal_is_enforced_inside_a_batch() {
    let w = World::new("owner-grant");
    let mut batch = w.open_raw_batch();
    let reply = batch.call(
        "og-remove",
        Command::WorkspaceRemove {
            workspace_id: "work".into(),
            apply: true,
        },
    );
    assert!(
        matches!(&reply.outcome, Outcome::Error { code, .. } if code == ErrorCode::OwnerGrantOff.as_str()),
        "{reply:?}"
    );
    let ack = batch.finish();
    assert_eq!(ack["ok"], true, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
}

#[test]
fn storage_limit_fault_at_batch_finish_preserves_remedy_diagnostic() {
    let base = scratch_dir("storage-fault");
    let state = base.join("s");
    let work = base.join("w");
    fs::create_dir_all(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("a.txt"), "hello\n").unwrap();

    // Seed initial state and measure largest file.
    let mut seed_daemon = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["daemon", "--state-dir"])
        .arg(&state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ready = Request::new("r0", Command::Status);
    let deadline = Instant::now() + Duration::from_secs(30);
    while client::call(&state, &ready).is_err() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = client::call(
        &state,
        &Request::new(
            "ws0",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: work.display().to_string(),
            },
        ),
    )
    .unwrap();
    let _ = client::call(
        &state,
        &Request::new(
            "s0",
            Command::SessionRegister {
                session_id: "claude-code.alice".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        ),
    )
    .unwrap();
    let _ = seed_daemon.kill();
    let _ = seed_daemon.wait();

    let largest = fs::read_dir(&state)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .max()
        .unwrap();
    let blocks = largest / 512 + 256;
    let bin = env!("CARGO_BIN_EXE_langspan");
    let mut limited = Process::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "ulimit -f {blocks} || exit 97\ntrap '' XFSZ\nexec \"$1\" daemon --state-dir \"$2\""
        ))
        .arg("sh")
        .arg(bin)
        .arg(&state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(Some(status)) = limited.try_wait() {
            if status.code() == Some(97) {
                let _ = fs::remove_dir_all(&base);
                return;
            }
            panic!("limited daemon exited: {status}");
        }
        if client::call(&state, &ready).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }

    // Fill store until ulimit -f triggers storage_error.
    let mut full = false;
    for index in 0..4000 {
        let resp = client::call(
            &state,
            &Request::new(
                format!("fill-{index:04}"),
                Command::Remember {
                    workspace_id: "work".into(),
                    author: Some("claude-code.alice".into()),
                    text: format!("padding-{index:04}-{}", "x".repeat(400)),
                    paths: Vec::new(),
                    symbol: None,
                    tags: Vec::new(),
                },
            ),
        )
        .unwrap();
        if matches!(&resp.outcome, Outcome::Error { code, .. } if code == ErrorCode::StorageError.as_str())
        {
            full = true;
            break;
        }
    }
    assert!(full, "store never hit file size limit");

    // A batch that stages a write and calls finish must surface storage_error with
    // state directory and remedy.
    let stream = UnixStream::connect(state.join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut raw = RawBatch {
        reader: BufReader::new(stream),
    };
    let reattach = raw.call(
        "batch-reattach",
        Command::SessionRegister {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    assert!(
        matches!(reattach.outcome, Outcome::Session { .. }),
        "{reattach:?}"
    );
    let staged = raw.call(
        "batch-over-limit",
        admit_cmd("claude-code.alice", "op-full", "a.txt"),
    );
    assert!(
        matches!(staged.outcome, Outcome::Admitted { .. }),
        "{staged:?}"
    );
    let ack = raw.finish();
    assert_eq!(ack["ok"], false, "{ack}");
    assert_eq!(ack["committed"], false, "{ack}");
    assert_eq!(ack["code"], ErrorCode::StorageError.as_str(), "{ack}");
    let message = ack["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&state.display().to_string()),
        "state dir missing: {message}"
    );
    assert!(
        message.contains("free disk space") && message.contains("writable"),
        "remedy missing: {message}"
    );

    let _ = limited.kill();
    let _ = limited.wait();
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn spool_entry_survives_storage_error_at_batch_finish_and_replays_after_recovery() {
    let base = scratch_dir("spool-storage");
    let state = base.join("s");
    let work = base.join("w");
    fs::create_dir_all(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(&work).unwrap();
    support::git(&work, &["init", "--quiet"]);
    support::git(&work, &["config", "user.email", "test@example.com"]);
    support::git(&work, &["config", "user.name", "Test"]);
    fs::write(work.join("a.txt"), "one\n").unwrap();
    support::git(&work, &["add", "."]);
    support::git(&work, &["commit", "--quiet", "-m", "init"]);

    let run_hook = |payload: &Value| {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--budget-ms", "4000", "--state-dir"])
            .arg(&state)
            .args(["--workspace", "work", "--root"])
            .arg(&work)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            out.status.code().unwrap_or(-1),
        )
    };

    // 1. Start daemon, admit Alice's write, stop daemon, then run PostToolUse while down -> spooled.
    let mut d1 = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["daemon", "--state-dir"])
        .arg(&state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ready = Request::new("r0", Command::Status);
    let deadline = Instant::now() + Duration::from_secs(30);
    while client::call(&state, &ready).is_err() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let b_file = work.join("b.txt");
    let (_, stderr, code) = run_hook(&json!({
        "session_id": "alice",
        "cwd": work,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "alice-1",
        "tool_input": {"file_path": b_file, "content": "saved\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    fs::write(&b_file, "saved\n").unwrap();
    let _ = d1.kill();
    let _ = d1.wait();

    let (_, stderr, code) = run_hook(&json!({
        "session_id": "alice",
        "cwd": work,
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_use_id": "alice-1",
        "tool_input": {"file_path": b_file, "content": "saved\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    let spool_dir = state.join("spool");
    let spool_count = || {
        fs::read_dir(&spool_dir)
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    assert_eq!(spool_count(), 1, "expected 1 spooled post-hook report");

    // 2. Restart daemon under ulimit -f and fill it until storage_error.
    let largest = fs::read_dir(&state)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .map(|e| e.metadata().unwrap().len())
        .max()
        .unwrap();
    let blocks = largest / 512 + 256;
    let bin = env!("CARGO_BIN_EXE_langspan");
    let mut limited = Process::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "ulimit -f {blocks} || exit 97\ntrap '' XFSZ\nexec \"$1\" daemon --state-dir \"$2\""
        ))
        .arg("sh")
        .arg(bin)
        .arg(&state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(Some(status)) = limited.try_wait() {
            if status.code() == Some(97) {
                let _ = fs::remove_dir_all(&base);
                return;
            }
            panic!("limited daemon exited: {status}");
        }
        if client::call(&state, &ready).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut full = false;
    for index in 0..4000 {
        let resp = client::call(
            &state,
            &Request::new(
                format!("fill-{index:04}"),
                Command::Remember {
                    workspace_id: "work".into(),
                    author: None,
                    text: format!("padding-{index:04}-{}", "x".repeat(400)),
                    paths: Vec::new(),
                    symbol: None,
                    tags: Vec::new(),
                },
            ),
        )
        .unwrap();
        if matches!(&resp.outcome, Outcome::Error { code, .. } if code == ErrorCode::StorageError.as_str())
        {
            full = true;
            break;
        }
    }
    assert!(full, "store never hit file size limit");

    // 3. Trigger resend via Bob's hook while the store is full: batch.finish fails with
    // storage_error, so Alice's spooled entry MUST stay on disk (not deleted!).
    let c_file = work.join("c.txt");
    let (_, stderr, code) = run_hook(&json!({
        "session_id": "bob",
        "cwd": work,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "bob-1",
        "tool_input": {"file_path": c_file, "content": "x\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("free disk space") && stderr.contains("writable"),
        "storage diagnostic missing: {stderr}"
    );
    assert_eq!(
        spool_count(),
        1,
        "spooled entry must NOT be dropped when batch finish fails with storage_error"
    );

    // 4. Restart daemon without file-size limit; Bob's next hook replays and commits Alice's report.
    let _ = limited.kill();
    let _ = limited.wait();
    let mut d3 = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["daemon", "--state-dir"])
        .arg(&state)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while client::call(&state, &ready).is_err() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let (_, stderr, code) = run_hook(&json!({
        "session_id": "bob",
        "cwd": work,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "bob-2",
        "tool_input": {"file_path": c_file, "content": "x\n"}
    }));
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("1 earlier observation(s) sent again"),
        "spooled entry did not replay after recovery: {stderr}"
    );
    assert_eq!(spool_count(), 0, "spool should drain once commit succeeds");

    let _ = d3.kill();
    let _ = d3.wait();
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn multi_folder_antigravity_session_start_commits_once_pre_output() {
    check_multi_folder_start(0);
}

#[test]
fn a_user_hook_adopts_a_workspace_beyond_the_first_page_without_an_extra_commit() {
    check_multi_folder_start(langspan_core::MAX_WORKSPACE_PAGE);
}

fn check_multi_folder_start(earlier_workspaces: usize) {
    let mut w = World::new("agy-multi");
    let repo2 = w.base.join("w2");
    fs::create_dir_all(&repo2).unwrap();
    support::git(&repo2, &["init", "--quiet"]);
    support::git(&repo2, &["config", "user.email", "test@example.com"]);
    support::git(&repo2, &["config", "user.name", "Test"]);
    fs::write(repo2.join("b.txt"), "two\n").unwrap();
    support::git(&repo2, &["add", "."]);
    support::git(&repo2, &["commit", "--quiet", "-m", "init"]);

    // Fill the first page and register one checkout under a human-chosen
    // ID on page two. The other checkout first appears in the hook.
    if earlier_workspaces > 0 {
        for i in 0..=earlier_workspaces {
            let (id, root) = if i == earlier_workspaces {
                ("zz-existing".to_owned(), w.work.clone())
            } else {
                let id = format!("seed-{i:03}");
                let dir = w.base.join(&id);
                fs::create_dir(&dir).unwrap();
                (id, dir)
            };
            let reply = w.call(
                &format!("register-{id}"),
                Command::WorkspaceRegister {
                    workspace_id: id,
                    root: root.to_str().unwrap().to_owned(),
                },
            );
            assert!(
                matches!(reply.outcome, Outcome::Workspace { .. }),
                "{reply:?}"
            );
        }
        w.trace.drain();
    }
    let payload = json!({
        "conversationId": "conv-multi-1",
        "workspacePaths": [w.work, repo2],
    });
    let (_, stderr, code) = World::hook_output(
        w.hook_command("antigravity")
            .args(["--event", "SessionStart"]),
        &payload,
    );
    assert_eq!(code, 0, "{stderr}");
    let c = w.trace.drain();
    assert_eq!(
        c.batch, 1,
        "multi-folder SessionStart must share 1 batch: {c:?}"
    );
    assert_eq!(
        c.write, 0,
        "no unbatched writes for user-level multi-folder: {c:?}"
    );
    assert_eq!(c.confirm_output, 0, "{c:?}");

    // Both workspaces must be registered.
    let status = w.call("multi-status", Command::Status);
    let Outcome::Status { state, .. } = status.outcome else {
        panic!("{status:?}");
    };
    assert_eq!(state.sessions().len(), 2, "{:?}", state.sessions());
    let existing_id = if earlier_workspaces == 0 {
        langspan::hook::user_workspace_id(&w.work.canonicalize().unwrap())
    } else {
        "zz-existing".to_owned()
    };
    for expected in [
        existing_id,
        langspan::hook::user_workspace_id(&repo2.canonicalize().unwrap()),
    ] {
        assert!(
            state
                .sessions()
                .values()
                .any(|s| s.workspace_id == expected),
            "{expected}"
        );
    }
}

#[test]
fn user_hook_looks_up_an_omitted_session_without_registering_outside_the_batch() {
    let mut w = World::new("omitted-binding");
    let old_root = w.base.join("original");
    fs::create_dir(&old_root).unwrap();
    let registration = w.call(
        "original-workspace",
        Command::WorkspaceRegister {
            workspace_id: "original".into(),
            root: old_root.to_str().unwrap().into(),
        },
    );
    assert!(
        matches!(registration.outcome, Outcome::Workspace { .. }),
        "{registration:?}"
    );
    let existing = "claude-code.alice";
    let register = |id: &str| {
        let r = w.call(
            id,
            Command::SessionRegister {
                workspace_id: "original".into(),
                session_id: id.into(),
                headless: false,
                parent: None,
            },
        );
        assert!(matches!(r.outcome, Outcome::Session { .. }), "{r:?}");
    };
    register(existing);
    // Enough recent bindings to force the real daemon to shorten Status.
    for i in 0..400 {
        register(&format!("seed-{i:03}-{}", "s".repeat(75)));
    }
    let response = w.call("status-before", Command::Status);
    let Outcome::Status {
        state,
        summary: Some(summary),
    } = response.outcome
    else {
        panic!("expected bounded status");
    };
    assert!(summary.omitted_sessions > 0 && !state.sessions().contains_key(existing));
    w.trace.drain();

    for host in ["alice", "new-session"] {
        let (_, stderr, code) = w.claude_hook_with(&[], &json!({
            "session_id": host, "cwd": w.work, "hook_event_name": "SessionStart", "source": "startup",
        }));
        assert_eq!(code, 0, "{stderr}");
        let commits = w.trace.drain();
        assert_eq!(
            (commits.batch, commits.write),
            (1, 0),
            "{commits:?}: {stderr}"
        );
    }
    let state = client::full_state(&w.state).unwrap();
    let here = langspan::hook::user_workspace_id(&w.work.canonicalize().unwrap());
    assert_eq!(state.sessions()[existing].workspace_id, "original");
    assert!(
        state
            .sessions()
            .values()
            .any(|s| s.workspace_id == here && s.parent.as_deref() == Some(existing))
    );
    assert_eq!(
        state.sessions()["claude-code.new-session"].workspace_id,
        here
    );
}

#[test]
fn one_hermes_first_turn_commits_its_start_and_prompt_together() {
    let mut w = World::new("hermes-turn");
    let mut event: Value =
        serde_json::from_str(include_str!("../fixtures/hermes-0.23.5/first-turn.json")).unwrap();
    event["cwd"] = json!(w.work);
    let profile = w.base.join("profile");
    fs::create_dir(&profile).unwrap();
    let db = rusqlite::Connection::open(profile.join("state.db")).unwrap();
    db.execute(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, git_repo_root TEXT)",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions VALUES (?1, ?2, ?2)",
        [
            event["session_id"].as_str().unwrap(),
            w.work.to_str().unwrap(),
        ],
    )
    .unwrap();
    let (_, stderr, code) =
        World::hook_output(w.hook_command("hermes").env("HERMES_HOME", profile), &event);
    assert_eq!(code, 0, "{stderr}");
    let commits = w.trace.drain();
    assert_eq!(
        (commits.batch, commits.write, commits.confirm_output),
        (1, 0, 0),
        "{commits:?}: {stderr}"
    );
    assert!(stderr.contains("no_briefing"), "{stderr}");
}
