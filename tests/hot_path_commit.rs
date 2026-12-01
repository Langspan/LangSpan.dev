//! Real-coordinator tests for single-transaction hook connections (issue #963).
//!
//! Every test runs a real `langspan daemon` against a real SQLite database file
//! and verifies commit counts deterministically from SQLite's WAL commit frames
//! and `PRAGMA data_version`, never wall-clock timing.
#![cfg(unix)]

use langspan::protocol::{Request, Response, encode};
use langspan_core::{Command, Outcome, ToolIdentity};
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Counts committed transactions currently recorded in SQLite's WAL file.
///
/// Per the SQLite WAL format, the 32-byte header holds the big-endian page size
/// at bytes 8..12 and `(salt1, salt2)` at bytes 16..24; each following frame is
/// `24 + page_size` bytes and has a non-zero big-endian `db_size` at bytes 4..8
/// if and only if that frame terminates a committed transaction.
fn wal_commit_frames(db_path: &Path) -> u64 {
    let mut wal = db_path.as_os_str().to_os_string();
    wal.push("-wal");
    let Ok(bytes) = fs::read(PathBuf::from(wal)) else {
        return 0;
    };
    if bytes.len() < 32 {
        return 0;
    }
    let page_size = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if page_size < 512 {
        return 0;
    }
    let salt1 = &bytes[16..20];
    let salt2 = &bytes[20..24];
    let frame_size = 24 + page_size;
    let mut offset = 32;
    let mut commits = 0u64;
    while offset + frame_size <= bytes.len() {
        let header = &bytes[offset..offset + 24];
        if &header[8..12] != salt1 || &header[12..16] != salt2 {
            break;
        }
        let db_size = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        if db_size != 0 {
            commits += 1;
        }
        offset += frame_size;
    }
    commits
}

struct World {
    base: PathBuf,
    daemon: Option<support::Owned>,
}

impl World {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-hot-path-commit-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(base.join("work")).unwrap();
        support::private_dir(&base.join("state"));
        Self { base, daemon: None }
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn database(&self) -> PathBuf {
        self.state().join("state.sqlite3")
    }

    fn start(&mut self) {
        let home = self.base.join("home");
        fs::create_dir_all(&home).unwrap();
        let before_hosts = host_receipt_count(&self.database());
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &home);
        cmd.args(["daemon", "--state-dir"])
            .arg(self.state())
            .env("LANGSPAN_AUTOSTART", "off")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        self.daemon = Some(support::Owned::spawn(&mut cmd));
        support::daemon_ready(&self.state());
        // Wait for the one-time startup host check so it does not write while
        // a test counts SQLite WAL commits.
        support::wait_until("startup host check", Duration::from_secs(5), || {
            host_receipt_count(&self.database()) > before_hosts
        });
    }

    fn kill(&mut self) {
        if let Some(mut daemon) = self.daemon.take() {
            daemon.stop();
        }
    }

    fn call(&self, id: &str, command: Command) -> Response {
        langspan::client::call(&self.state(), &Request::new(id, command)).unwrap()
    }

    fn open_raw_batch(&self) -> RawBatch {
        let mut stream = UnixStream::connect(self.state().join("daemon.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(b"{\"type\":\"begin_batch\"}\n").unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let ready: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(ready["type"], "batch_ready", "unexpected reply: {ready}");
        RawBatch { reader }
    }

    fn run_hook(&self, event: serde_json::Value) -> Output {
        let home = self.base.join("home");
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &home);
        cmd.env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--workspace", "work", "--root"])
            .arg(self.work())
            .arg("--state-dir")
            .arg(self.state())
            .args(["--budget-ms", "3000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = support::Owned::spawn(&mut cmd);
        child
            .child()
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        support::wait_until("hook to finish", Duration::from_secs(10), || {
            child.child().try_wait().unwrap().is_some()
        });
        child.wait_with_output()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_dir_all(&self.base);
    }
}

struct RawBatch {
    reader: BufReader<UnixStream>,
}

impl RawBatch {
    fn send(&mut self, request: &Request) -> Response {
        let bytes = encode(request).unwrap();
        self.reader.get_mut().write_all(&bytes).unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn commit(mut self) -> u64 {
        self.reader
            .get_mut()
            .write_all(b"{\"type\":\"commit_batch\"}\n")
            .unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            value["type"], "batch_committed",
            "expected batch_committed, got {value}"
        );
        value["commits"].as_u64().unwrap()
    }
}

fn receipt_count(db_path: &Path) -> i64 {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.query_row("SELECT count(*) FROM receipts", [], |row| row.get(0))
        .unwrap()
}

fn host_receipt_count(db_path: &Path) -> i64 {
    let Ok(conn) = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return 0;
    };
    conn.query_row(
        "SELECT count(*) FROM receipts WHERE request_id LIKE 'hosts-%'",
        [],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

fn has_receipt(db_path: &Path, request_id: &str) -> bool {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM receipts WHERE request_id = ?1",
            [request_id],
            |row| row.get(0),
        )
        .unwrap();
    count > 0
}

fn data_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "data_version", |row| row.get(0))
        .unwrap()
}

/// Real hook process (`langspan hook claude-code`) sends multiple requests
/// (WorkspaceRegister, SessionRegister, AdmitTool / ObserveTool, RecordContext,
/// ObserveSessionLiveness) and causes at most one SQLite commit on disk.
#[test]
fn a_real_hook_run_causes_at_most_one_sqlite_commit() {
    let mut world = World::new();
    let file = world.work().join("a.txt");
    fs::write(&file, "hello\n").unwrap();
    world.start();

    // Warm up workspace registration and wait for the initial scan to settle so
    // background scan writes do not overlap the measured hook runs.
    let warmup = world.run_hook(serde_json::json!({
        "session_id": "00000000-0000-4000-8000-000000000963",
        "cwd": world.work(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "tool-warmup",
        "tool_input": {"file_path": file, "content": "v1\n"},
    }));
    assert!(warmup.status.success(), "{warmup:?}");
    // Wait briefly for any first-registration scan to settle before counting.
    let mut last_commits = wal_commit_frames(&world.database());
    let settle_deadline = Instant::now() + Duration::from_secs(3);
    let mut stable = 0;
    while Instant::now() < settle_deadline && stable < 3 {
        std::thread::sleep(Duration::from_millis(50));
        let now_commits = wal_commit_frames(&world.database());
        if now_commits == last_commits {
            stable += 1;
        } else {
            last_commits = now_commits;
            stable = 0;
        }
    }

    // Measure a real PreToolUse hook run (3-5 mutating requests).
    let receipts_before = receipt_count(&world.database());
    let commits_before = wal_commit_frames(&world.database());
    let pre = world.run_hook(serde_json::json!({
        "session_id": "00000000-0000-4000-8000-000000000963",
        "cwd": world.work(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "tool-pre-1",
        "tool_input": {"file_path": file, "content": "v2\n"},
    }));
    assert!(pre.status.success(), "{pre:?}");
    let commits_after = wal_commit_frames(&world.database());
    let receipts_after = receipt_count(&world.database());

    assert!(
        receipts_after - receipts_before >= 3,
        "expected a hook run to persist at least 3 receipts, got {}",
        receipts_after - receipts_before
    );
    assert!(
        commits_after - commits_before <= 1,
        "expected at most 1 SQLite commit for a hook run, got {} ({} receipts added)",
        commits_after - commits_before,
        receipts_after - receipts_before
    );

    // Measure a real PostToolUse hook run as well.
    let receipts_before = receipt_count(&world.database());
    let commits_before = wal_commit_frames(&world.database());
    let post = world.run_hook(serde_json::json!({
        "session_id": "00000000-0000-4000-8000-000000000963",
        "cwd": world.work(),
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_use_id": "tool-pre-1",
        "tool_input": {"file_path": file, "content": "v2\n"},
    }));
    assert!(post.status.success(), "{post:?}");
    let commits_after = wal_commit_frames(&world.database());
    let receipts_after = receipt_count(&world.database());

    assert!(
        receipts_after - receipts_before >= 3,
        "expected PostToolUse to persist at least 3 receipts, got {}",
        receipts_after - receipts_before
    );
    assert!(
        commits_after - commits_before <= 1,
        "expected at most 1 SQLite commit for PostToolUse, got {} ({} receipts added)",
        commits_after - commits_before,
        receipts_after - receipts_before
    );
}

/// A batched connection whose requests change no state causes zero SQLite commits.
#[test]
fn a_read_only_batch_causes_zero_sqlite_commits() {
    let mut world = World::new();
    world.start();

    let reader =
        Connection::open_with_flags(world.database(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let version_before = data_version(&reader);
    let commits_before = wal_commit_frames(&world.database());

    let mut batch = world.open_raw_batch();
    let r1 = batch.send(&Request::new("read-status", Command::Status));
    assert!(matches!(r1.outcome, Outcome::Status { .. }), "{r1:?}");
    let r2 = batch.send(&Request::new("read-dashboard", Command::Dashboard));
    assert!(matches!(r2.outcome, Outcome::Dashboard { .. }), "{r2:?}");
    let r3 = batch.send(&Request::new("read-version", Command::Version));
    assert!(matches!(r3.outcome, Outcome::Version { .. }), "{r3:?}");
    let reported_commits = batch.commit();

    assert_eq!(reported_commits, 0);
    assert_eq!(wal_commit_frames(&world.database()), commits_before);
    assert_eq!(data_version(&reader), version_before);
}

/// Retrying any request ID from a committed batched connection after a
/// coordinator restart returns the exact stored reply, and reusing an ID with
/// a different command fails with `request_id_conflict`.
#[test]
fn retry_of_any_batched_request_id_after_restart_returns_stored_reply() {
    let mut world = World::new();
    let file = world.work().join("b.txt");
    fs::write(&file, "content\n").unwrap();
    world.start();

    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: world.work().to_str().unwrap().into(),
    };
    let sess_cmd = Command::SessionRegister {
        session_id: "claude.alpha".into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };
    let admit_cmd = Command::AdmitTool {
        session_id: "claude.alpha".into(),
        paths: vec!["b.txt".into()],
        ttl_ms: 30_000,
        operation: ToolIdentity {
            operation_id: "op-963-1".into(),
            source: "claude-code".into(),
            tool: "Write".into(),
            input_digest: "d".repeat(64),
        },
        base: Vec::new(),
        regions: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        keys: Vec::new(),
        called: Vec::new(),
    };
    let note_cmd = Command::Remember {
        workspace_id: "work".into(),
        author: Some("claude.alpha".into()),
        text: "batch receipt survives restart".into(),
        paths: vec!["b.txt".into()],
        symbol: None,
        tags: Vec::new(),
    };

    let mut batch = world.open_raw_batch();
    let commits_before = wal_commit_frames(&world.database());
    let r_ws = batch.send(&Request::new("req-ws-1", ws_cmd.clone()));
    let r_sess = batch.send(&Request::new("req-sess-1", sess_cmd.clone()));
    let r_admit = batch.send(&Request::new("req-admit-1", admit_cmd.clone()));
    let r_note = batch.send(&Request::new("req-note-1", note_cmd.clone()));
    assert!(
        matches!(r_ws.outcome, Outcome::Workspace { .. }),
        "{r_ws:?}"
    );
    assert!(
        matches!(r_sess.outcome, Outcome::Session { .. }),
        "{r_sess:?}"
    );
    assert!(
        matches!(r_admit.outcome, Outcome::Admitted { .. }),
        "{r_admit:?}"
    );
    assert!(
        matches!(r_note.outcome, Outcome::Remembered { .. }),
        "{r_note:?}"
    );
    // Nothing committed to WAL before commit_batch.
    assert_eq!(wal_commit_frames(&world.database()), commits_before);
    let reported_commits = batch.commit();
    assert_eq!(reported_commits, 1);
    assert_eq!(wal_commit_frames(&world.database()), commits_before + 1);

    // Hard restart (SIGKILL) and restart on the same state directory.
    world.kill();
    world.start();

    for (id, cmd, original) in [
        ("req-ws-1", ws_cmd, r_ws.outcome),
        ("req-sess-1", sess_cmd, r_sess.outcome),
        ("req-admit-1", admit_cmd, r_admit.outcome),
        ("req-note-1", note_cmd, r_note.outcome),
    ] {
        let replayed = world.call(id, cmd);
        assert!(replayed.replayed, "{id} should replay after restart");
        assert_eq!(replayed.outcome, original, "{id} outcome mismatch");
    }

    // Reusing one of those IDs with different command content is refused.
    let conflict = world.call(
        "req-note-1",
        Command::Remember {
            workspace_id: "work".into(),
            author: None,
            text: "different text".into(),
            paths: Vec::new(),
            symbol: None,
            tags: Vec::new(),
        },
    );
    assert!(
        matches!(&conflict.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
        "{conflict:?}"
    );
}

/// A coordinator crash (SIGKILL) between requests on a batched connection
/// leaves no half-applied hook (no events and no receipts).
#[test]
fn coordinator_crash_between_requests_leaves_no_half_applied_hook() {
    let mut world = World::new();
    world.start();

    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: world.work().to_str().unwrap().into(),
    };
    let sess_cmd = Command::SessionRegister {
        session_id: "claude.crash".into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };

    let mut batch = world.open_raw_batch();
    let r_ws = batch.send(&Request::new("crash-ws", ws_cmd.clone()));
    let r_sess = batch.send(&Request::new("crash-sess", sess_cmd.clone()));
    assert!(
        matches!(r_ws.outcome, Outcome::Workspace { .. }),
        "{r_ws:?}"
    );
    assert!(
        matches!(r_sess.outcome, Outcome::Session { .. }),
        "{r_sess:?}"
    );

    // Kill the coordinator before commit_batch!
    world.kill();
    drop(batch);

    // Restart and verify nothing from the uncommitted batch survived.
    world.start();
    let status = world.call("check-status", Command::Status);
    let Outcome::Status { state, .. } = status.outcome else {
        panic!("expected status: {status:?}");
    };
    assert!(
        !state.workspaces.contains_key("work"),
        "half-applied workspace survived crash"
    );
    assert!(
        !state.sessions.contains_key("claude.crash"),
        "half-applied session survived crash"
    );
    assert!(!has_receipt(&world.database(), "crash-ws"));
    assert!(!has_receipt(&world.database(), "crash-sess"));

    // Retrying the same request IDs now executes fresh (not replayed).
    let fresh_ws = world.call("crash-ws", ws_cmd);
    assert!(!fresh_ws.replayed, "rolled-back request should not replay");
    assert!(matches!(fresh_ws.outcome, Outcome::Workspace { .. }));
    let fresh_sess = world.call("crash-sess", sess_cmd);
    assert!(!fresh_sess.replayed);
    assert!(matches!(fresh_sess.outcome, Outcome::Session { .. }));
}

/// A client crashing or dropping its socket between requests rolls back the
/// open transaction in the live coordinator, leaving no half-applied state.
#[test]
fn client_abrupt_drop_between_requests_rolls_back_cleanly() {
    let mut world = World::new();
    world.start();

    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: world.work().to_str().unwrap().into(),
    };
    let sess_cmd = Command::SessionRegister {
        session_id: "claude.dropped".into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };

    {
        let mut batch = world.open_raw_batch();
        let r_ws = batch.send(&Request::new("drop-ws", ws_cmd.clone()));
        let r_sess = batch.send(&Request::new("drop-sess", sess_cmd.clone()));
        assert!(matches!(r_ws.outcome, Outcome::Workspace { .. }));
        assert!(matches!(r_sess.outcome, Outcome::Session { .. }));
        // Drop `batch` without sending commit_batch.
    }

    let status = world.call("after-drop-status", Command::Status);
    let Outcome::Status { state, .. } = status.outcome else {
        panic!("expected status: {status:?}");
    };
    assert!(
        !state.workspaces.contains_key("work"),
        "workspace leaked into live state after client drop"
    );
    assert!(
        !state.sessions.contains_key("claude.dropped"),
        "session leaked into live state after client drop"
    );
    assert!(!has_receipt(&world.database(), "drop-ws"));
    assert!(!has_receipt(&world.database(), "drop-sess"));
}

/// Other connections never observe uncommitted state from an open batch:
/// external SQLite readers see only committed WAL snapshots, and concurrent
/// client connections wait until commit or rollback and then observe consistent
/// committed state.
#[test]
fn other_connections_see_only_committed_state() {
    let mut world = World::new();
    world.start();

    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: world.work().to_str().unwrap().into(),
    };

    // Case 1: uncommitted batch is invisible to a separate SQLite reader and
    // to a concurrent client connection that finishes after rollback.
    let mut batch = world.open_raw_batch();
    let r_ws = batch.send(&Request::new("vis-ws-1", ws_cmd.clone()));
    assert!(matches!(r_ws.outcome, Outcome::Workspace { .. }));

    // External read-only SQLite connection does not see the uncommitted receipt.
    assert!(!has_receipt(&world.database(), "vis-ws-1"));

    let state_dir = world.state();
    let reader_thread = std::thread::spawn(move || {
        langspan::client::call(
            &state_dir,
            &Request::new("concurrent-status", Command::Status),
        )
        .unwrap()
    });
    // Give the concurrent client a moment to queue behind the open batch, then
    // drop the batch (rolling it back).
    std::thread::sleep(Duration::from_millis(50));
    drop(batch);

    let concurrent = reader_thread.join().unwrap();
    let Outcome::Status { state, .. } = concurrent.outcome else {
        panic!("expected status: {concurrent:?}");
    };
    assert!(
        !state.workspaces.contains_key("work"),
        "concurrent connection saw rolled-back batch state"
    );

    // Case 2: once a batch commits, concurrent connections see the committed state.
    let mut batch2 = world.open_raw_batch();
    let r_ws2 = batch2.send(&Request::new("vis-ws-2", ws_cmd));
    assert!(matches!(r_ws2.outcome, Outcome::Workspace { .. }));
    assert!(!has_receipt(&world.database(), "vis-ws-2"));

    let state_dir = world.state();
    let reader_thread2 = std::thread::spawn(move || {
        langspan::client::call(
            &state_dir,
            &Request::new("concurrent-status-2", Command::Status),
        )
        .unwrap()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(batch2.commit(), 1);

    let concurrent2 = reader_thread2.join().unwrap();
    let Outcome::Status { state, .. } = concurrent2.outcome else {
        panic!("expected status: {concurrent2:?}");
    };
    assert!(
        state.workspaces.contains_key("work"),
        "concurrent connection missed committed batch state"
    );
}

/// An older coordinator that rejects `begin_batch` with `invalid_request` causes
/// a real hook process to fall back seamlessly to one request per connection.
#[test]
fn hook_falls_back_when_coordinator_does_not_support_batches() {
    let base = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-batch-fallback-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let state = base.join("state");
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();

    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_done = done.clone();
    listener.set_nonblocking(true).unwrap();

    let server = std::thread::spawn(move || {
        let mut saw_begin_batch = 0usize;
        let mut ordinary_requests = 0usize;
        let stop_at = Instant::now() + Duration::from_secs(10);
        while !server_done.load(Ordering::Relaxed) && Instant::now() < stop_at {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            if value.get("type").and_then(serde_json::Value::as_str) == Some("begin_batch") {
                saw_begin_batch += 1;
                let reply = serde_json::json!({
                    "version": langspan::protocol::PROTOCOL_VERSION,
                    "request_id": "",
                    "replayed": false,
                    "generation": 0,
                    "lease_valid": null,
                    "outcome": {
                        "type": "error",
                        "code": "invalid_request",
                        "message": "older coordinator does not know begin_batch"
                    }
                });
                let _ = writeln!(stream, "{reply}");
                continue;
            }
            ordinary_requests += 1;
            let id = value["request_id"].as_str().unwrap_or("").to_owned();
            let op = value["command"]["op"].as_str().unwrap_or("");
            let outcome = match op {
                "workspace_register" => Outcome::Workspace {
                    workspace: langspan_core::Workspace {
                        workspace_id: "work".into(),
                        root: value["command"]["root"].as_str().unwrap_or("").into(),
                        verified_overlaps: Vec::new(),
                    },
                },
                "session_register" => Outcome::Session {
                    session: langspan_core::Session {
                        session_id: value["command"]["session_id"].as_str().unwrap_or("").into(),
                        workspace_id: "work".into(),
                        generation: 1,
                        parent: None,
                        headless: false,
                    },
                },
                _ => Outcome::Error {
                    code: "session_not_found".into(),
                    message: "mock stop".into(),
                },
            };
            let reply = Response {
                version: langspan::protocol::PROTOCOL_VERSION,
                request_id: id,
                replayed: false,
                generation: 1,
                lease_valid: None,
                outcome,
            };
            let _ = stream.write_all(&encode(&reply).unwrap());
        }
        (saw_begin_batch, ordinary_requests)
    });

    let event = serde_json::json!({
        "session_id": "00000000-0000-4000-8000-000000000964",
        "cwd": work,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_use_id": "tool-fallback-1",
        "tool_input": {"file_path": work.join("x.txt"), "content": "x"},
    });
    let home = base.join("home");
    fs::create_dir_all(&home).unwrap();
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, &home);
    cmd.env("LANGSPAN_AUTOSTART", "off")
        .args(["hook", "claude-code", "--workspace", "work", "--root"])
        .arg(&work)
        .arg("--state-dir")
        .arg(&state)
        .args(["--budget-ms", "3000"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Owned::spawn(&mut cmd);
    child
        .child()
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    support::wait_until("fallback hook to exit", Duration::from_secs(10), || {
        child.child().try_wait().unwrap().is_some()
    });
    let output = child.wait_with_output();
    done.store(true, Ordering::Relaxed);
    assert!(output.status.success(), "{output:?}");

    let (saw_begin_batch, ordinary_requests) = server.join().unwrap();
    let _ = fs::remove_dir_all(&base);
    assert_eq!(
        saw_begin_batch, 1,
        "hook should attempt begin_batch once and then remember fallback"
    );
    assert!(
        ordinary_requests >= 2,
        "hook should fall back to ordinary per-request calls, got {ordinary_requests}"
    );
}
