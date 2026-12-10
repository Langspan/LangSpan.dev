#![cfg(unix)]

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

const SQUEEZE_SPACES_FORMATTER: &str =
    "for f in \"$@\"; do tr -s ' ' < \"$f\" > \"$f.fmt\" && mv \"$f.fmt\" \"$f\"; done\n";
const UNFORMATTED: &str = "fn  a()  {}\n";
const FORMATTED: &str = "fn a() {}\n";

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    detail: String,
    reason: Option<String>,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-cdws");
        let main = base.join("main");
        fs::create_dir(&main).unwrap();
        fs::write(main.join("a.rs"), UNFORMATTED).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["add", "a.rs"]);
        git(&main, &["commit", "-q", "-m", "start"]);
        git(&main, &["worktree", "add", "-q", "-b", "lane", "../wt"]);
        fs::write(base.join("fmt.sh"), SQUEEZE_SPACES_FORMATTER).unwrap();
        let daemon = support::coordinator(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
        }
    }

    fn main(&self) -> PathBuf {
        self.base.join("main")
    }

    fn worktree(&self) -> PathBuf {
        self.base.join("wt")
    }

    fn file(&self) -> PathBuf {
        self.worktree().join("a.rs")
    }

    fn format_in_worktree(&self) -> String {
        format!(
            "cd {} && /bin/sh {} a.rs",
            self.worktree().display(),
            self.base.join("fmt.sh").display()
        )
    }

    fn user_level_hook(&self, event: &Value) -> Run {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", "")
            .env("HOME", &self.base)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.base.join("state"))
            .args([
                "--budget-ms",
                &langspan::hook::MAX_BUDGET.as_millis().to_string(),
            ]);
        let output = support::hook_output(&mut command, event);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let reply: Option<Value> = serde_json::from_str(&stdout).ok();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            reason: reply.and_then(|reply| {
                reply["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .map(str::to_owned)
            }),
        }
    }

    fn bash(&self, session: &str, phase: &str, call: &str, cwd: &Path, command: &str) -> Run {
        self.user_level_hook(&json!({
            "session_id": session, "cwd": cwd, "hook_event_name": phase,
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": command, "description": "test command"},
            "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
        }))
    }

    fn run_between_hooks(&self, cwd: &Path, command: &str) {
        let status = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(cwd)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{command}");
    }

    fn file_tool_from_main_checkout(
        &self,
        session: &str,
        phase: &str,
        tool: &str,
        call: &str,
    ) -> Run {
        let input = match tool {
            "Read" => json!({"file_path": self.file()}),
            "Write" => json!({"file_path": self.file(), "content": "fn  b()  {}\n"}),
            _ => json!({"file_path": self.file(), "old_string": "a()", "new_string": "c()",
                        "replace_all": false}),
        };
        self.user_level_hook(&json!({
            "session_id": session, "cwd": self.main(), "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": call, "tool_input": input,
        }))
    }

    fn read(&self, session: &str, call: &str) {
        let read = self.file_tool_from_main_checkout(session, "PostToolUse", "Read", call);
        assert_eq!(read.coverage, "read_recorded", "{read:?}");
    }

    fn edit(&self, session: &str, call: &str) -> Run {
        self.file_tool_from_main_checkout(session, "PreToolUse", "Edit", call)
    }

    fn peer_writes_the_file(&self, session: &str) {
        self.start_in_main_checkout(session);
        self.read(session, "peer-read");
        let write = self.file_tool_from_main_checkout(session, "PreToolUse", "Write", "peer-write");
        assert_eq!(write.coverage, "admitted", "{write:?}");
        fs::write(self.file(), "fn  b()  {}\n").unwrap();
        let observed =
            self.file_tool_from_main_checkout(session, "PostToolUse", "Write", "peer-write");
        assert_eq!(observed.coverage, "observed", "{observed:?}");
    }

    fn peer_edits_the_file(&self, session: &str) {
        self.start_in_main_checkout(session);
        self.read(session, "peer-read");
        let edit = self.edit(session, "peer-edit");
        assert_eq!(edit.coverage, "admitted", "{edit:?}");
        fs::write(self.file(), "fn  c()  {}\n").unwrap();
        let observed =
            self.file_tool_from_main_checkout(session, "PostToolUse", "Edit", "peer-edit");
        assert_eq!(observed.coverage, "observed", "{observed:?}");
    }

    fn worktree_one_commit_ahead_of_origin_main(&self) {
        let origin = self.base.join("origin.git");
        let origin = origin.to_str().unwrap();
        git(
            &self.main(),
            &["init", "-q", "--bare", "-b", "main", origin],
        );
        git(&self.main(), &["remote", "add", "origin", origin]);
        git(&self.main(), &["push", "-q", "origin", "HEAD:main"]);
        git(&self.main(), &["remote", "set-head", "origin", "main"]);
        fs::write(self.file(), FORMATTED).unwrap();
        git(&self.worktree(), &["commit", "-qam", "format"]);
    }

    fn start_in_main_checkout(&self, session: &str) {
        let call = format!("{}-start", &session[session.len() - 1..]);
        for phase in ["PreToolUse", "PostToolUse"] {
            self.bash(session, phase, &call, &self.main(), "git status --short");
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_sessions_own_formatter_after_cd_does_not_hold_its_next_edit() {
    let f = Fixture::new();
    f.start_in_main_checkout(ALICE);
    f.read(ALICE, "alice-read");
    let command = f.format_in_worktree();
    let pre = f.bash(ALICE, "PreToolUse", "alice-fmt", &f.main(), &command);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    f.run_between_hooks(&f.main(), &command);
    assert_eq!(fs::read_to_string(f.file()).unwrap(), FORMATTED);
    let post = f.bash(ALICE, "PostToolUse", "alice-fmt", &f.main(), &command);

    let edit = f.edit(ALICE, "alice-edit");
    assert_eq!(edit.coverage, "admitted", "{edit:?}; shell post {post:?}");
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(
        post.detail
            .contains("1 changed file(s) attributed to this session"),
        "{post:?}"
    );
}

#[test]
fn a_peers_edit_during_the_formatter_run_still_holds_the_next_edit() {
    let f = Fixture::new();
    f.start_in_main_checkout(ALICE);
    f.read(ALICE, "alice-read");
    let command = f.format_in_worktree();
    let pre = f.bash(ALICE, "PreToolUse", "alice-fmt", &f.main(), &command);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    f.peer_writes_the_file(BOB);
    f.run_between_hooks(&f.main(), &command);
    let post = f.bash(ALICE, "PostToolUse", "alice-fmt", &f.main(), &command);

    let edit = f.edit(ALICE, "alice-edit");
    assert_eq!(edit.coverage, "denied_stale", "{edit:?}");
    assert!(
        edit.reason.unwrap().contains("LangSpan stale source"),
        "the hold is a stale source"
    );
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail.contains("0 changed file(s) attributed"),
        "{post:?}"
    );
}

#[test]
fn a_peers_edit_after_the_formatter_run_still_holds_the_next_edit() {
    let f = Fixture::new();
    f.start_in_main_checkout(ALICE);
    f.read(ALICE, "alice-read");
    let command = f.format_in_worktree();
    f.bash(ALICE, "PreToolUse", "alice-fmt", &f.main(), &command);
    f.run_between_hooks(&f.main(), &command);
    f.bash(ALICE, "PostToolUse", "alice-fmt", &f.main(), &command);
    f.peer_writes_the_file(BOB);

    let edit = f.edit(ALICE, "alice-edit");
    assert_eq!(edit.coverage, "denied_stale", "{edit:?}");
    let reason = edit.reason.unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
}

#[test]
fn an_overlapping_shell_run_of_another_session_keeps_the_hold() {
    let f = Fixture::new();
    f.start_in_main_checkout(ALICE);
    f.read(ALICE, "alice-read");
    let command = f.format_in_worktree();
    f.bash(ALICE, "PreToolUse", "alice-fmt", &f.main(), &command);
    let unknown_writes = "for f in nothing*; do true; done";
    let bob = f.bash(BOB, "PreToolUse", "bob-run", &f.worktree(), unknown_writes);
    assert_eq!(bob.coverage, "shell_observing", "{bob:?}");
    f.run_between_hooks(&f.main(), &command);
    let post = f.bash(ALICE, "PostToolUse", "alice-fmt", &f.main(), &command);
    f.bash(BOB, "PostToolUse", "bob-run", &f.worktree(), unknown_writes);

    let edit = f.edit(ALICE, "alice-edit");
    assert_eq!(edit.coverage, "denied_stale", "{edit:?}");
    assert_eq!(post.coverage, "contested", "{post:?}");
    assert!(
        post.detail.contains("0 changed file(s) attributed"),
        "{post:?}"
    );
}

#[test]
fn a_commit_all_after_cd_is_checked_against_the_worktrees_journal() {
    let f = Fixture::new();
    f.peer_edits_the_file(BOB);
    f.start_in_main_checkout(ALICE);
    let command = format!(
        "cd {} && git commit -qam 'Alice: all'",
        f.worktree().display()
    );
    let held = f.bash(ALICE, "PreToolUse", "alice-commit", &f.main(), &command);
    assert_eq!(held.coverage, "denied_commit", "{held:?}");
    let reason = held.reason.unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    assert!(reason.contains("a.rs"), "{reason}");
}

#[test]
fn a_push_after_cd_is_refused_and_the_same_push_from_the_worktree_is_routed() {
    let f = Fixture::new();
    f.worktree_one_commit_ahead_of_origin_main();
    f.start_in_main_checkout(ALICE);
    let push = "git push origin HEAD:main";
    let after_cd = format!("cd {} && {push}", f.worktree().display());
    let refused = f.bash(ALICE, "PreToolUse", "alice-push-1", &f.main(), &after_cd);
    assert_eq!(refused.coverage, "denied_push", "{refused:?}");
    let reason = refused.reason.unwrap();
    assert!(
        reason.starts_with("LangSpan: push refused.")
            && reason.contains("together with another command"),
        "{reason}"
    );

    let from_worktree = f.bash(ALICE, "PreToolUse", "alice-push-2", &f.worktree(), push);
    assert_eq!(from_worktree.coverage, "denied_push", "{from_worktree:?}");
    let reason = from_worktree.reason.unwrap();
    assert!(
        reason.starts_with("LangSpan: push routed to landing."),
        "{reason}"
    );
}
