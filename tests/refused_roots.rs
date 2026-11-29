#![cfg(unix)]
//! Issue #714 as it happened: a shared checkout's hooks named a workspace ID
//! still bound to the checkout it replaced, every registration was refused,
//! and the dashboard counted no active session while agents worked. A real
//! coordinator and the real hook executable, because the refusal is noted by
//! the daemon's owner and the dashboard view crosses the socket.

mod support;
use support::{coordinator, git, hook_call};

use langspan::protocol::{PROTOCOL_VERSION, Request};
use langspan_core::{Command, Dashboard, Outcome};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const SESSION: &str = "33333333-0000-4000-8000-00000000000d";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checkout(root: &Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("a.txt"), "hello\n").unwrap();
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    git(root, &["add", "."]);
    git(root, &["commit", "--quiet", "-m", "fixture"]);
}

/// A working agent reads a file. (A shell command's start sends nothing
/// before the command runs; its end and every read and edit do.)
fn read_file(state_dir: &Path, root: &Path, call: &str) -> String {
    let event = json!({
        "session_id": SESSION, "transcript_path": "/dev/null", "cwd": root,
        "hook_event_name": "PostToolUse", "permission_mode": "default",
        "tool_name": "Read", "tool_use_id": call,
        "tool_input": {"file_path": root.join("a.txt")},
        "tool_response": {"type": "text"},
    });
    let output = hook_call(state_dir, "claude-code", "shared", root, &[], &event);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    stderr
}

fn dashboard(state_dir: &Path, request: Request) -> (Dashboard, String) {
    let response = langspan::client::call(state_dir, &request).unwrap();
    let wire = String::from_utf8(
        langspan::protocol::encode_with(
            langspan::protocol::Capabilities::negotiate(
                request.version,
                request.capabilities.as_deref(),
            ),
            request.capabilities.as_deref(),
            &response,
        )
        .unwrap(),
    )
    .unwrap();
    match response.outcome {
        Outcome::Dashboard { dashboard } => (dashboard, wire),
        other => panic!("{other:?}"),
    }
}

#[test]
fn hooks_turned_away_are_shown_and_count_once_the_workspace_is_moved() {
    let base = Dir(fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "ls-refused-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
    let (state_dir, old, new) = (base.0.join("state"), base.0.join("old"), base.0.join("new"));
    checkout(&old);
    checkout(&new);
    let _daemon = coordinator(&state_dir);
    let register = Request::new(
        "add",
        Command::WorkspaceRegister {
            workspace_id: "shared".into(),
            root: old.to_string_lossy().into(),
        },
    );
    let added = langspan::client::call(&state_dir, &register).unwrap();
    assert!(
        matches!(added.outcome, Outcome::Workspace { .. }),
        "{added:?}"
    );
    // The checkout is replaced; the new one's hooks keep the ID.
    fs::remove_dir_all(&old).unwrap();

    let stderr = read_file(&state_dir, &new, "toolu_1");
    assert!(stderr.contains("workspace_conflict"), "{stderr}");
    let read = || Request::new("read", Command::Dashboard);
    let (view, _) = dashboard(&state_dir, read());
    assert_eq!(view.active_agents, 0, "the session was never registered");
    let rows: Vec<_> = view
        .refused_roots
        .iter()
        .map(|row| {
            (
                row.workspace_id.as_str(),
                Path::new(&row.root),
                Path::new(&row.registered_root),
                row.refusals,
            )
        })
        .collect();
    assert_eq!(rows, [("shared", new.as_path(), old.as_path(), 1)]);

    // A client that does not name `refused_roots` is answered without it.
    let (_, wire) = dashboard(&state_dir, read().with_version(PROTOCOL_VERSION));
    assert!(!wire.contains("refused_roots"), "{wire}");

    // The person rebinds the ID, as the dashboard says: the same working
    // session registers on its next hook run and counts as active.
    let moved = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["--state-dir"])
        .arg(&state_dir)
        .args(["workspace", "move", "shared"])
        .arg(&new)
        .args(["--request-id", "move-shared"])
        .output()
        .unwrap();
    assert!(moved.status.success(), "{moved:?}");
    let stderr = read_file(&state_dir, &new, "toolu_2");
    assert!(!stderr.contains("workspace_conflict"), "{stderr}");
    let (view, _) = dashboard(&state_dir, read());
    assert_eq!(view.active_agents, 1, "{:?}", view.agents);
    assert!(view.refused_roots.is_empty(), "{:?}", view.refused_roots);
}
