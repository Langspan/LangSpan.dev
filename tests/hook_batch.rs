//! One durable commit for a hook batch (issue #963).

use langspan::client::{self, Batch};
use langspan::protocol::Request;
use langspan_core::{Command, Outcome};
use std::path::Path;
use std::time::{Duration, Instant};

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
    batch.end(matches!(0, 0), deadline).unwrap();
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
    batch.end(matches!(0, 0), deadline).unwrap();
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
    batch.end(matches!(0, 0), deadline).unwrap();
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
