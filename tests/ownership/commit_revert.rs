#![cfg(unix)]
//! A commit that removes lines another live session committed a moment ago
//! is held once, naming that session (issue #737). Through the real hook
//! executable, a real daemon and a real Git repository: what is verified is
//! the journal the hooks keep, the branch's reflog `commit --mine` writes,
//! and the coordinator's view of which sessions are live.

use crate::support;
use support::{World, git};

use serde_json::{Value, json};
use std::process::{Command as Process, Output};

const ALICE: &str = "00000000-0000-4000-8000-0000000007a1";
const BOB: &str = "00000000-0000-4000-8000-0000000007b2";
const INDEX: &str = "# Records\n\n- ADR 0054: the landing gate\n";
const ADR: &str =
    "# ADR 0055: native Windows\n\nA named-pipe transport and Win32 calls in one crate.\n";

fn id(session: &str) -> String {
    format!("claude-code.{session}")
}
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        Fixture(
            World::files("ls-revert", &[("index.md", INDEX)])
                .committed()
                .owned()
                .started(&[]),
        )
    }

    /// A whole Claude Code `Read` of `file`.
    fn read(&self, session: &str, call: &str, file: &str) {
        let input = json!({"file_path": self.work().join(file)});
        self.hook(
            "claude-code",
            self.tool_event(session, "PreToolUse", call, "Read", input),
        );
        self.claude_reads(session, call, file);
    }

    /// A whole Bash call: its pre hook, the command, its post hook.
    fn bash(&self, session: &str, call: &str, command: &str) {
        let pre = self.claude_bash(session, "PreToolUse", call, command);
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let ran = Process::new("/bin/sh")
            .args(["-c", command])
            .current_dir(self.work())
            .status()
            .unwrap();
        assert!(ran.success(), "{command}");
        self.claude_bash(session, "PostToolUse", call, command);
    }

    fn end(&self, session: &str) {
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "SessionEnd", "reason": "other",
        });
        assert_eq!(self.hook("claude-code", event).coverage, "session_ended");
    }

    /// `langspan --json commit --mine` for `session`: its exit code and report.
    fn commit_mine(&self, session: &str, message: &str) -> (Option<i32>, Value) {
        let output: Output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state_dir())
            .args(["--json", "commit", "--mine", "--session", &id(session)])
            .arg("--root")
            .arg(self.work())
            .args(["-m", message])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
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
        self.claude_writes(ALICE, "alice-1", "0055-windows.md", ADR);
        let index = format!("{INDEX}- ADR 0055: native Windows\n");
        self.claude_writes(ALICE, "alice-2", "index.md", &index);
        let (code, report) = self.commit_mine(ALICE, "docs: ADR 0055");
        assert_eq!(code, Some(0), "{report}");
        self.claude_writes(BOB, "bob-1", "index.md", INDEX);
        self.bash(BOB, "bob-2", "rm 0055-windows.md");
        let limits = "Rate limits mark a session limited.\n";
        self.claude_writes(BOB, "bob-3", "limits.md", limits);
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
    assert_eq!(f.subjects(), "docs: ADR 0055\nstart\n");
    assert!(!f.work().join("0055-windows.md").exists());
    assert!(f.work().join("limits.md").exists());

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
    f.claude_writes(ALICE, "alice-1", "0055-windows.md", ADR);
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
    f.claude_writes(ALICE, "alice-1", "0055-windows.md", ADR);
    let (code, report) = f.commit_mine(ALICE, "docs: ADR 0055");
    assert_eq!(code, Some(0), "{report}");
    f.claude_writes(BOB, "bob-1", "index.md", "# Records\n\n");

    let (code, report) = f.commit_mine(BOB, "docs: drop ADR 0054's line");
    assert_eq!(code, Some(0), "{report}");
    assert!(report.get("reverts").is_none(), "{report}");
}
