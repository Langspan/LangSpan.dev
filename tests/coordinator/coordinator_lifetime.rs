#![cfg(unix)]
//! A coordinator outlives nothing that started it for a test (issue #239):
//! it stops when its state directory goes away or opens to others, a test
//! that panics stops its coordinator, and in a debug build a coordinator
//! left by a test that was killed ends once it is idle.

#[path = "../support/fixture_name.rs"]
mod fixture_name;
use crate::support;

use langspan::{ipc::client, protocol::Request};
use langspan_core::Command;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use support::Owned;

/// Names the folder a supervised test works in. Unset, a supervised test
/// does nothing, so `cargo test -- --ignored` runs it harmlessly.
const SUPERVISED: &str = "LANGSPAN_TEST_SUPERVISED_ROOT";
const IDLE: &str = "LANGSPAN_TEST_IDLE_EXIT_MS";

struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        let root = support::scratch_dir("ls-life");
        Self(root)
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn answers(state_dir: &Path) -> bool {
    client::call(state_dir, &Request::new("ready", Command::Status)).is_ok()
}

/// Starts a coordinator for `root/state`, logging to `root/daemon.log`, and
/// waits until it answers.
fn start(root: &Path, idle_ms: Option<u64>) -> Owned {
    start_with(root, idle_ms, &[])
}

/// `start`, with `env` set for the coordinator.
fn start_with(root: &Path, idle_ms: Option<u64>, env: &[(&str, &str)]) -> Owned {
    let state_dir = root.join("state");
    let mut daemon = spawn_with(root, idle_ms, env);
    let deadline = Instant::now() + support::DAEMON_START_HANG;
    while !answers(&state_dir) {
        if let Some(status) = daemon.child().try_wait().unwrap() {
            panic!(
                "daemon exited before readiness: {status}: {}",
                fs::read_to_string(root.join("daemon.log")).unwrap_or_default()
            );
        }
        assert!(Instant::now() < deadline, "daemon did not become ready");
        std::thread::sleep(Duration::from_millis(10));
    }
    daemon
}

/// Spawns the coordinator `start_with` describes, without waiting for it.
fn spawn_with(root: &Path, idle_ms: Option<u64>, env: &[(&str, &str)]) -> Owned {
    let state_dir = root.join("state");
    let log = fs::File::create(root.join("daemon.log")).unwrap();
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove(IDLE)
        .args(["daemon", "--state-dir"])
        .arg(support::socket_fits(&state_dir))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .envs(env.iter().copied());
    if let Some(ms) = idle_ms {
        command.env(IDLE, ms.to_string());
    }
    Owned::spawn(&mut command)
}

/// Waits up to `limit` for `daemon` to exit by itself, and returns its log.
fn exits_within(daemon: &mut Owned, root: &Path, limit: Duration) -> String {
    let deadline = Instant::now() + limit;
    while daemon.child().try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "the coordinator was still running after {limit:?}: {}",
            fs::read_to_string(root.join("daemon.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    fs::read_to_string(root.join("daemon.log")).unwrap()
}

fn stopping_line(log: &str) -> serde_json::Value {
    log.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["event"] == "daemon_stopping")
        .unwrap_or_else(|| panic!("no daemon_stopping line in: {log}"))
}

/// Unix milliseconds of an `at` stamp, `YYYY-MM-DDTHH:MM:SS.mmmZ`.
fn stamp_ms(at: &str) -> u64 {
    let digits: Vec<u64> = at
        .split(['-', 'T', ':', '.', 'Z'])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or_else(|_| panic!("not a stamp: {at}")))
        .collect();
    let [year, month, day, hour, minute, second, ms] = digits[..] else {
        panic!("not a stamp: {at}");
    };
    assert_eq!(at.len(), 24, "not a stamp: {at}");
    let days = (1970..year)
        .map(|y| {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                366
            } else {
                365
            }
        })
        .sum::<u64>()
        + [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][..(month - 1) as usize]
            .iter()
            .sum::<u64>()
        + u64::from(month > 2 && ((year % 4 == 0 && year % 100 != 0) || year % 400 == 0))
        + day
        - 1;
    ((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + ms
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Every record in the coordinator's log starts with `at`, when it was
/// written, so a slow start or stop can be timed from the log alone.
#[test]
fn every_record_the_coordinator_logs_starts_with_when_it_was_written() {
    let root = Root::new();
    let before = wall_ms();
    let mut daemon = start(&root.0, None);
    fs::rename(root.0.join("state"), root.0.join("moved")).unwrap();
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    let after = wall_ms();
    let records: Vec<serde_json::Map<String, serde_json::Value>> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("not a record: {line}")))
        .collect();
    let events: Vec<&str> = records.iter().filter_map(|r| r["event"].as_str()).collect();
    assert!(
        events.contains(&"daemon_ready") && events.contains(&"daemon_stopping"),
        "{log}"
    );
    let phases: Vec<(&str, u64)> = records
        .iter()
        .filter(|r| r["event"] == "daemon_starting" || r["event"] == "daemon_ready")
        .map(|r| {
            (
                r.get("phase").and_then(|p| p.as_str()).unwrap_or("ready"),
                r["ms"].as_u64().unwrap(),
            )
        })
        .collect();
    let names: Vec<&str> = phases.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["store_opened", "index_opened", "ready"], "{log}");
    assert!(phases.windows(2).all(|w| w[0].1 <= w[1].1), "{log}");
    let mut previous = before;
    for record in &records {
        assert_eq!(
            record.keys().next().map(String::as_str),
            Some("at"),
            "{log}"
        );
        let at = stamp_ms(record["at"].as_str().unwrap());
        assert!(
            previous <= at && at <= after,
            "{at} not in {previous}..={after}: {log}"
        );
        previous = at;
    }
}

#[test]
fn a_coordinator_starts_although_someone_asks_whether_one_runs() {
    let root = Root::new();
    let state = root.0.join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let lock = support::held_daemon_lock(&state);
    lock.unlock().unwrap();
    lock.try_lock_shared().unwrap();
    let mut daemon = spawn_with(&root.0, None, &[]);
    let asked = Instant::now();
    support::wait_until("the one who asks", Duration::from_secs(30), || {
        let ended = daemon.child().try_wait().unwrap();
        let log = fs::read_to_string(root.0.join("daemon.log")).unwrap();
        assert!(ended.is_none(), "{ended:?}: {log}");
        asked.elapsed() > Duration::from_millis(400)
    });
    assert!(!client::running(&state).unwrap(), "two may ask at a time");
    lock.unlock().unwrap();
    support::daemon_started(&state, &mut daemon);

    let mut second = spawn_with(&root.0, None, &[]);
    let said = exits_within(&mut second, &root.0, Duration::from_secs(30));
    assert!(said.contains("another daemon may own"), "{said}");
}

#[test]
fn a_coordinator_exits_within_ten_seconds_when_its_state_directory_is_removed() {
    let root = Root::new();
    let mut daemon = start(&root.0, None);
    fs::rename(root.0.join("state"), root.0.join("moved")).unwrap();
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    let line = stopping_line(&log);
    assert_eq!(line["reason"], "state_directory_removed", "{log}");
    assert!(
        line["detail"].as_str().is_some_and(|d| !d.is_empty()),
        "{log}"
    );
}

#[test]
fn a_signal_to_stop_ends_the_coordinator_cleanly_and_is_logged() {
    use rustix::process::{Pid, Signal, kill_process};
    for (signal, name) in [
        (Signal::TERM, "SIGTERM"),
        (Signal::INT, "SIGINT"),
        (Signal::HUP, "SIGHUP"),
    ] {
        let root = Root::new();
        let mut daemon = start(&root.0, None);
        kill_process(Pid::from_child(daemon.child()), signal).unwrap();
        let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
        assert_eq!(daemon.child().wait().unwrap().code(), Some(0), "{name}");
        let line = stopping_line(&log);
        assert_eq!(line["reason"], "signal", "{log}");
        assert_eq!(line["detail"], format!("received {name}"), "{log}");
    }
}

#[test]
fn a_coordinator_exits_when_its_state_directory_is_opened_to_others() {
    let root = Root::new();
    let mut daemon = start(&root.0, None);
    fs::set_permissions(root.0.join("state"), fs::Permissions::from_mode(0o755)).unwrap();
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    assert_eq!(
        stopping_line(&log)["reason"],
        "state_directory_not_private",
        "{log}"
    );
}

/// A later test that reuses the path gets a new folder, never an answer
/// from the coordinator of the old one.
#[test]
fn a_coordinator_exits_when_its_state_directory_is_replaced() {
    let root = Root::new();
    let mut daemon = start(&root.0, None);
    fs::rename(root.0.join("state"), root.0.join("moved")).unwrap();
    support::private_dir(&root.0.join("state"));
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    assert_eq!(
        stopping_line(&log)["reason"],
        "state_directory_replaced",
        "{log}"
    );
}

/// Runs `test` from this test binary in a child process, with
/// `SUPERVISED` naming `root`, and returns the child.
fn supervise(test: &str, root: &Path, idle_ms: Option<u64>) -> Owned {
    let mut command = Process::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact"])
        .arg(fixture_name::exact(module_path!(), test))
        .arg("--test-threads=1")
        .env(SUPERVISED, root)
        .env_remove(IDLE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(ms) = idle_ms {
        command.env(IDLE, ms.to_string());
    }
    Owned::spawn(&mut command)
}

/// Waits for the supervised test to write its coordinator's process ID.
fn coordinator_pid(test: &mut Owned, root: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = fs::read_to_string(root.join("pid"))
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            return pid;
        }
        assert!(
            test.child().try_wait().unwrap().is_none(),
            "the supervised test exited before starting its coordinator"
        );
        assert!(
            Instant::now() < deadline,
            "the supervised test never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Kills `pid` when dropped, so a supervising test that fails does not
/// itself leave the coordinator it was checking.
struct KillOnDrop(i32);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(pid) = rustix::process::Pid::from_raw(self.0) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// Supervised by the test below: starts a coordinator, says which process
/// it is, then fails an assertion.
#[test]
#[ignore = "run by a_test_that_panics_leaves_no_coordinator_running"]
fn supervised_panics_with_a_coordinator_running() {
    let Some(root) = std::env::var_os(SUPERVISED) else {
        return;
    };
    let root = PathBuf::from(root);
    support::adopt_scratch_dir(&root);
    let daemon = start(&root, None);
    fs::write(root.join("pid"), daemon.id().to_string()).unwrap();
    panic!("a failure partway through a test");
}

#[test]
fn a_test_that_panics_leaves_no_coordinator_running() {
    let root = Root::new();
    let mut test = supervise(
        "supervised_panics_with_a_coordinator_running",
        &root.0,
        None,
    );
    let pid = coordinator_pid(&mut test, &root.0);
    let _cleanup = KillOnDrop(pid);
    let status = test.wait_with_output().status;
    assert!(!status.success(), "the supervised test was meant to fail");
    assert!(
        !support::running(pid),
        "coordinator {pid} outlived the test that panicked"
    );
}

/// A process that has exited but that no parent has reaped is a zombie:
/// signal 0 still finds it. A coordinator orphaned to an init that does not
/// reap (some Linux containers) stays one after it exits, so the tests here
/// wait with `support::running`, which counts a zombie as stopped.
#[test]
fn a_zombie_process_counts_as_stopped() {
    let mut child = Process::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while support::running(pid) {
        assert!(Instant::now() < deadline, "{pid} never exited");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        support::alive(pid),
        "{pid} was reaped before it was checked"
    );
    child.wait().unwrap();
}

/// Supervised by the test below: starts a coordinator with a short idle
/// limit, says which process it is, then hangs until it is killed.
#[test]
#[ignore = "run by a_killed_test_leaves_a_coordinator_that_ends_once_idle"]
fn supervised_hangs_with_a_coordinator_running() {
    let Some(root) = std::env::var_os(SUPERVISED) else {
        return;
    };
    let root = PathBuf::from(root);
    support::adopt_scratch_dir(&root);
    let idle = std::env::var(IDLE).ok().and_then(|ms| ms.parse().ok());
    let daemon = start(&root, idle);
    fs::write(root.join("pid"), daemon.id().to_string()).unwrap();
    loop {
        std::thread::park();
    }
}

/// A test killed on a timeout runs no `Drop`; its coordinator, a debug
/// build with an idle limit (five minutes unless the test sets one), ends
/// by itself.
#[cfg(debug_assertions)]
#[test]
fn a_killed_test_leaves_a_coordinator_that_ends_once_idle() {
    let root = Root::new();
    let mut test = supervise(
        "supervised_hangs_with_a_coordinator_running",
        &root.0,
        Some(1000),
    );
    let pid = coordinator_pid(&mut test, &root.0);
    let _cleanup = KillOnDrop(pid);
    test.stop();
    let deadline = Instant::now() + Duration::from_secs(10);
    while support::running(pid) {
        assert!(
            Instant::now() < deadline,
            "coordinator {pid} was still running 10 s after its test was killed: {}",
            fs::read_to_string(root.0.join("daemon.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let log = fs::read_to_string(root.0.join("daemon.log")).unwrap();
    assert_eq!(stopping_line(&log)["reason"], "idle", "{log}");
}

/// The idle limit counts from the last request: a coordinator that is
/// called more often than that keeps running.
#[cfg(debug_assertions)]
#[test]
fn a_test_coordinator_that_keeps_being_called_does_not_stop_for_idleness() {
    let root = Root::new();
    let mut daemon = start(&root.0, Some(500));
    support::holds_for(
        "the coordinator answers while it keeps being called",
        Duration::from_millis(1500),
        || answers(&root.0.join("state")),
    );
    assert!(daemon.child().try_wait().unwrap().is_none());
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    assert_eq!(stopping_line(&log)["reason"], "idle", "{log}");
}

#[cfg(debug_assertions)]
#[test]
fn a_coordinator_with_a_connection_open_does_not_stop_for_idleness() {
    let root = Root::new();
    let mut daemon = start(&root.0, Some(500));
    let socket = fs::canonicalize(root.0.join("state"))
        .unwrap()
        .join("daemon.sock");
    let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    support::holds_for(
        "the coordinator keeps running with a connection open",
        Duration::from_millis(1500),
        || daemon.child().try_wait().unwrap().is_none(),
    );
    drop(stream);
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    assert_eq!(stopping_line(&log)["reason"], "idle", "{log}");
}

#[cfg(debug_assertions)]
#[test]
fn a_coordinator_does_not_stop_for_idleness_while_work_waits_to_land() {
    let root = Root::new();
    let own = root.0.join("state/line/one");
    langspan::ipc::autostart::prepare_state_dir(&root.0.join("state")).unwrap();
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("on"), root.0.to_str().unwrap()).unwrap();
    let mut daemon = start(&root.0, Some(500));
    support::holds_for(
        "the coordinator keeps running while work waits to land",
        Duration::from_millis(2500),
        || daemon.child().try_wait().unwrap().is_none(),
    );
    fs::remove_dir_all(&own).unwrap();
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    assert_eq!(stopping_line(&log)["reason"], "idle", "{log}");
}

/// With the idle exit turned off, an idle coordinator keeps running.
#[test]
fn a_coordinator_with_the_idle_exit_turned_off_keeps_running() {
    let root = Root::new();
    let mut daemon = start(&root.0, Some(0));
    support::holds_for(
        "the coordinator keeps running with the idle exit off",
        Duration::from_millis(1500),
        || daemon.child().try_wait().unwrap().is_none(),
    );
    assert!(answers(&root.0.join("state")));
}

/// A panic in a coordinator thread stops the process with a failure status
/// and one structured line, and removes its socket, so a hook
/// starts one instead of waiting for answers (issue #329). Debug builds only: a release build has no switch that panics.
#[cfg(debug_assertions)]
#[test]
fn a_coordinator_thread_that_panics_stops_the_coordinator() {
    let root = Root::new();
    let state_dir = root.0.join("state");
    let mut daemon = start_with(
        &root.0,
        None,
        &[("LANGSPAN_TEST_PANIC_ON_REQUEST", "panic-now")],
    );
    let _ = client::call(&state_dir, &Request::new("panic-now", Command::Status));
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(30));
    let status = daemon.child().wait().unwrap();
    assert!(!status.success(), "{status}: {log}");
    assert!(!state_dir.join("daemon.sock").exists(), "{log}");
    let line = stopping_line(&log);
    assert_eq!(line["level"], "error", "{log}");
    assert_eq!(line["reason"], "panic", "{log}");
    assert_eq!(line["thread"], "langspan-owner", "{log}");
    let detail = line["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("LANGSPAN_TEST_PANIC_ON_REQUEST"), "{log}");
    assert!(!log.contains("panicked at"), "{log}");
}

/// Starts a coordinator whose worker `thread` panics as it starts, and
/// checks that the panic stops the whole process the way a panic in the
/// state owner does (issue #360). A process test on purpose: what it checks
/// is the process-wide panic hook, the exit status and the socket. The
/// socket exists before any worker starts, so its absence shows the hook
/// removed it.
#[cfg(debug_assertions)]
fn a_panic_in_the_worker_stops_the_coordinator(thread: &str) {
    let root = Root::new();
    let state_dir = root.0.join("state");
    let mut daemon = spawn_with(&root.0, None, &[("LANGSPAN_TEST_PANIC_IN_THREAD", thread)]);
    let log = exits_within(&mut daemon, &root.0, Duration::from_secs(10));
    let status = daemon.child().wait().unwrap();
    assert!(!status.success(), "{status}: {log}");
    assert!(!state_dir.join("daemon.sock").exists(), "{log}");
    let line = stopping_line(&log);
    assert_eq!(line["level"], "error", "{log}");
    assert_eq!(line["reason"], "panic", "{log}");
    assert_eq!(line["thread"], thread, "{log}");
    let detail = line["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("LANGSPAN_TEST_PANIC_IN_THREAD"), "{log}");
    assert!(!log.contains("panicked at"), "{log}");
}

#[cfg(debug_assertions)]
#[test]
fn a_panic_in_the_index_worker_stops_the_coordinator() {
    a_panic_in_the_worker_stops_the_coordinator("langspan-indexer");
}

#[cfg(debug_assertions)]
#[test]
fn a_panic_in_the_host_worker_stops_the_coordinator() {
    a_panic_in_the_worker_stops_the_coordinator("langspan-hosts");
}

/// A state directory whose socket listens but never answers, and an empty
/// home: what `doctor` sees of a stuck coordinator.
fn stuck_socket(root: &Root) -> (PathBuf, PathBuf, std::os::unix::net::UnixListener) {
    let state_dir = root.0.join("state");
    support::private_dir(&state_dir);
    let home = root.0.join("home");
    fs::create_dir(&home).unwrap();
    let socket = state_dir.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    (state_dir, home, listener)
}

/// Runs `doctor` for `state_dir` and returns its stdout, failing the test
/// if it runs past `limit`.
fn doctor_within(state_dir: &Path, home: &Path, limit: Duration) -> String {
    let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .arg("--state-dir")
        .arg(state_dir)
        .args(["doctor", "--home"])
        .arg(home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_CALL_MS", "1000")
        .env_remove("GEMINI_CLI_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("doctor ran past {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `doctor` reports a coordinator that no longer accepts and whose listen
/// backlog is full, instead of waiting on its socket: a blocking connect
/// there does not return on Linux.
#[test]
fn doctor_reports_a_coordinator_whose_listen_backlog_is_full() {
    let root = Root::new();
    let (state_dir, home, _listener) = stuck_socket(&root);
    // Queues connections until the backlog is full. On Linux the last
    // connect blocks; on macOS it is refused, and the thread keeps the
    // queued ones open.
    let socket = state_dir.join("daemon.sock");
    let queued = std::sync::Arc::new(AtomicU64::new(0));
    let counter = queued.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        while let Ok(stream) = std::os::unix::net::UnixStream::connect(&socket) {
            held.push(stream);
            counter.fetch_add(1, Ordering::Relaxed);
        }
        std::thread::park();
    });
    support::settles(
        "the count of queued connections",
        Duration::from_millis(200),
        Duration::from_secs(30),
        || queued.load(Ordering::Relaxed),
    );
    let stdout = doctor_within(&state_dir, &home, Duration::from_secs(60));
    assert!(stdout.contains("Coordinator"), "{stdout}");
}

/// `doctor` names a coordinator that accepts connections but does not
/// answer, and says how to restart it (issue #329).
#[test]
fn doctor_names_a_coordinator_that_accepts_but_does_not_answer() {
    let root = Root::new();
    let (state_dir, home, listener) = stuck_socket(&root);
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let stdout = doctor_within(&state_dir, &home, Duration::from_secs(60));
    assert!(
        stdout.contains("accepts connections but does not answer"),
        "{stdout}"
    );
    assert!(stdout.contains("langspan daemon --state-dir"), "{stdout}");
}
