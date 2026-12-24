#![cfg(unix)]
//! A checkout whose workspace ID is bound to a root that is gone. A real
//! coordinator and the real hook executable.

use crate::support;
use support::{coordinator, git, hook_call};

use langspan::protocol::Request;
use langspan_core::Command;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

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

/// Waits until the coordinator has recorded the workspace's repository.
fn scanned(state_dir: &Path, workspace_id: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !langspan::ipc::client::status_from(state_dir, &["workspace_git"])
        .is_ok_and(|(state, _)| state.workspace_git().contains_key(workspace_id))
    {
        assert!(
            std::time::Instant::now() < deadline,
            "no repository recorded for {workspace_id}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Issue #726: the shared checkout that was refused all day was a new linked
/// worktree of the repository whose deleted worktree the ID was bound to.
/// Its first hook takes the ID over, as `workspace move` would, with no
/// refusal: a real deleted directory, Git's common directory and the real
/// hook and coordinator are what decide it.
#[test]
fn a_new_worktree_of_the_same_repository_takes_over_a_gone_root() {
    let base = Dir(support::scratch_dir("ls-taken"));
    let (state_dir, main, old, new) = (
        base.0.join("state"),
        base.0.join("main"),
        base.0.join("old"),
        base.0.join("new"),
    );
    checkout(&main);
    let worktree = |root: &Path, branch: &str| {
        let root = root.to_str().unwrap();
        git(&main, &["worktree", "add", "--quiet", "-b", branch, root]);
    };
    worktree(&old, "old");
    let _daemon = coordinator(&state_dir);
    read_file(&state_dir, &old, "toolu_1");
    scanned(&state_dir, "shared");
    fs::remove_dir_all(&old).unwrap();
    worktree(&new, "new");

    let stderr = read_file(&state_dir, &new, "toolu_2");
    assert!(!stderr.contains("workspace_conflict"), "{stderr}");
    let (state, _) = langspan::ipc::client::status_from(&state_dir, &["workspaces"]).unwrap();
    assert_eq!(
        Path::new(&state.workspaces()["shared"].root),
        new.as_path(),
        "the ID is bound to the new worktree"
    );
    let events = Request::new(
        "events",
        Command::Events {
            after: 0,
            limit: 1000,
        },
    );
    let log =
        serde_json::to_string(&langspan::ipc::client::call(&state_dir, &events).unwrap()).unwrap();
    assert!(log.contains("\"workspace_moved\""), "{log}");
}
