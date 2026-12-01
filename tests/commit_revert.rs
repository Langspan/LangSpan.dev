#![cfg(unix)]
//! A commit that removes lines another live session committed a moment ago
//! is held once, naming that session (issue #737). Through the real hook
//! executable, a real daemon and a real Git repository: what is verified is
//! the journal the hooks keep, the branch's reflog `commit --mine` writes,
//! and the coordinator's view of which sessions are live.

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command as Process, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const ALICE: &str = "00000000-0000-4000-8000-0000000007a1";
const BOB: &str = "00000000-0000-4000-8000-0000000007b2";
const INDEX: &str = "# Records\n\n- ADR 0054: the landing gate\n";
const ADR: &str =
    "# ADR 0055: native Windows\n\nA named-pipe transport and Win32 calls in one crate.\n";

fn id(session: &str) -> String {
    format!("claude-code.{session}")
}

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-revert-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("index.md"), INDEX).unwrap();
        git(&work, &["init", "-q"]);
        // `commit --mine` runs without the machine's config, so the
        // repository's own identity stands for the owner's; a runner whose
        // account has no full name has none otherwise.
        git(&work, &["config", "user.name", "Owner"]);
        git(&work, &["config", "user.email", "owner@example.invalid"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "start"]);
        let daemon = support::coordinator(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
        }
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    /// The coverage the hook reports for `event`, through tests/support.
    fn coverage(&self, event: Value) -> String {
        let output = support::hook_call(
            &self.state(),
            "claude-code",
            "work",
            &self.work(),
            &["--budget-ms", "4000"],
            &event,
        );
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        diagnostic["coverage"].as_str().unwrap().to_owned()
    }

    /// A whole Claude Code `Write`: its pre hook, the write, its post hook.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn write(&self, session: &str, call: &str, file: &str, content: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        let event = |phase: &str| {
            json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Write", "tool_use_id": call, "tool_input": input,
                "tool_response": {"filePath": path},
            })
        };
        if path.is_file() {
            assert_eq!(
                self.coverage(json!({
                    "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
                    "tool_name": "Read", "tool_use_id": format!("{call}-read"),
                    "tool_input": {"file_path": path},
                })),
                "read_recorded"
            );
        }
        assert_eq!(self.coverage(event("PreToolUse")), "admitted");
        fs::write(&path, content).unwrap();
        assert_eq!(self.coverage(event("PostToolUse")), "observed");
    }

    /// A whole Claude Code `Read` of `file`.
    fn read(&self, session: &str, call: &str, file: &str) {
        let path = self.work().join(file);
        let event = |phase: &str| {
            json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Read", "tool_use_id": call, "tool_input": {"file_path": path},
                "tool_response": {"type": "text", "file": {"filePath": path}},
            })
        };
        self.coverage(event("PreToolUse"));
        self.coverage(event("PostToolUse"));
    }

    /// A whole Bash call: its pre hook, the command, its post hook.
    fn bash(&self, session: &str, call: &str, command: &str) {
        let event = |phase: &str| {
            json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command, "description": "test command"},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
            })
        };
        let pre = self.coverage(event("PreToolUse"));
        assert!(!pre.starts_with("denied"), "{pre}");
        let ran = Process::new("/bin/sh")
            .args(["-c", command])
            .current_dir(self.work())
            .status()
            .unwrap();
        assert!(ran.success(), "{command}");
        self.coverage(event("PostToolUse"));
    }

    fn end(&self, session: &str) {
        let ended = self.coverage(json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "SessionEnd", "reason": "other",
        }));
        assert_eq!(ended, "session_ended");
    }

    /// `langspan --json commit --mine` for `session`: its exit code and report.
    fn commit_mine(&self, session: &str, message: &str) -> (Option<i32>, Value) {
        let output: Output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(["--json", "commit", "--mine", "--session", &id(session)])
            .arg("--root")
            .arg(self.work())
            .args(["-m", message])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let report = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
            panic!("{output:?}");
        });
        (output.status.code(), report)
    }

    fn subjects(&self) -> String {
        git(&self.work(), &["log", "--format=%s"])
    }

    /// Alice adds ADR 0055 and its index line and commits them with
    /// `commit --mine`; then Bob, with an older copy, writes the index back
    /// without her line, deletes her ADR, and adds a file of his own.
    fn alice_commits_and_bob_reverts(&self) {
        self.write(ALICE, "alice-1", "0055-windows.md", ADR);
        let index = format!("{INDEX}- ADR 0055: native Windows\n");
        self.write(ALICE, "alice-2", "index.md", &index);
        let (code, report) = self.commit_mine(ALICE, "docs: ADR 0055");
        assert_eq!(code, Some(0), "{report}");
        self.write(BOB, "bob-1", "index.md", INDEX);
        self.bash(BOB, "bob-2", "rm 0055-windows.md");
        let limits = "Rate limits mark a session limited.\n";
        self.write(BOB, "bob-3", "limits.md", limits);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_commit_removing_a_live_sessions_committed_lines_is_held_once_naming_it() {
    let f = Fixture::new();
    f.alice_commits_and_bob_reverts();

    let (code, report) = f.commit_mine(BOB, "feat: rate limits");
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["result"], "refused", "{report}");
    assert!(report["commit"].is_null(), "{report}");
    let reverts = report["reverts"].as_array().unwrap();
    let mut paths: Vec<&str> = reverts
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    paths.sort_unstable();
    assert_eq!(paths, ["0055-windows.md", "index.md"], "{report}");
    assert!(
        reverts.iter().all(|r| r["session_id"] == id(ALICE)),
        "{report}"
    );
    // Nothing was committed, and Bob's files are as he left them.
    assert_eq!(f.subjects(), "docs: ADR 0055\nstart\n");
    assert!(!f.work().join("0055-windows.md").exists());
    assert!(f.work().join("limits.md").exists());

    // Made again, the commit goes through: the hold is once.
    let (code, report) = f.commit_mine(BOB, "feat: rate limits");
    assert_eq!(code, Some(0), "{report}");
    assert!(report.get("reverts").is_none(), "{report}");
    assert_eq!(f.subjects(), "feat: rate limits\ndocs: ADR 0055\nstart\n");
}

#[test]
fn once_the_session_that_committed_them_has_ended_removing_its_lines_is_not_held() {
    let f = Fixture::new();
    f.alice_commits_and_bob_reverts();
    f.end(ALICE);

    let (code, report) = f.commit_mine(BOB, "feat: rate limits");
    assert_eq!(code, Some(0), "{report}");
    assert!(report.get("reverts").is_none(), "{report}");
    assert!(report.get("reverts_unchecked").is_none(), "{report}");
}

/// A commit made outside `commit --mine` (a terminal's `git commit`, a
/// script's `commit-tree`) leaves the journal's entries: they name Alice.
#[test]
fn lines_a_live_session_wrote_and_git_committed_are_held_too() {
    let f = Fixture::new();
    f.write(ALICE, "alice-1", "0055-windows.md", ADR);
    git(&f.work(), &["add", "0055-windows.md"]);
    git(&f.work(), &["commit", "-q", "-m", "docs: ADR 0055"]);
    f.read(BOB, "bob-1", "0055-windows.md");
    f.bash(BOB, "bob-2", "rm 0055-windows.md");

    let (code, report) = f.commit_mine(BOB, "chore: tidy");
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(report["reverts"][0]["path"], "0055-windows.md", "{report}");
    assert_eq!(report["reverts"][0]["session_id"], id(ALICE), "{report}");
}

#[test]
fn removing_lines_no_peer_added_is_not_held() {
    let f = Fixture::new();
    f.write(ALICE, "alice-1", "0055-windows.md", ADR);
    let (code, report) = f.commit_mine(ALICE, "docs: ADR 0055");
    assert_eq!(code, Some(0), "{report}");
    // Bob removes a line that was there before Alice's commit.
    f.write(BOB, "bob-1", "index.md", "# Records\n\n");

    let (code, report) = f.commit_mine(BOB, "docs: drop ADR 0054's line");
    assert_eq!(code, Some(0), "{report}");
    assert!(report.get("reverts").is_none(), "{report}");
}
