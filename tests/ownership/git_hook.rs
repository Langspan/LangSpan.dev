#![cfg(unix)]
//! The Git `pre-commit` hook that guards commits made outside agent shells
//! (roadmap B8), through the real executable, a real daemon, a real Git
//! repository and journal entries made by constructed Claude Code events.
//! Processes, Git and the daemon are what is verified here.

use crate::support;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command as Process, Output},
};
use support::{World, git};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";

fn git_command(root: &Path) -> Process {
    let mut command = Process::new("git");
    command
        .arg("-C")
        .arg(root)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS);
    command
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        Fixture(
            World::files(
                "ls-githook",
                &[("db.txt", "alpha\n"), ("own.txt", "beta\n")],
            )
            .committed()
            .owned()
            .started(&[]),
        )
    }

    fn langspan(&self, arguments: &[&str]) -> Output {
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state_dir())
            .args(arguments)
            .arg("--root")
            .arg(self.work())
            .output()
            .unwrap()
    }

    /// An agent's Bash call running `command`, as its pre and post hooks see it.
    fn bash(&self, session: &str, call: &str, command: &str) -> Output {
        self.claude_bash(session, "PreToolUse", call, command);
        let output = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.work())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
            .output()
            .unwrap();
        self.claude_bash(session, "PostToolUse", call, command);
        output
    }

    fn install(&self) {
        let output = self.langspan(&["git-hook", "install", "--apply"]);
        assert!(output.status.success(), "{}", stderr(&output));
    }

    fn head(&self) -> String {
        git(
            &self.work(),
            &["show", "--name-only", "--format=%s", "HEAD"],
        )
    }
}

/// The owner's terminal: `git add -A && git commit`.
fn terminal_commit(f: &Fixture) -> Output {
    git(&f.work(), &["add", "-A"]);
    git_command(&f.work())
        .args(["commit", "-q", "-m", "wip"])
        .output()
        .unwrap()
}

#[test]
fn install_without_apply_writes_nothing_and_an_unknown_hook_is_refused_by_name() {
    let f = Fixture::new();
    let hook = f.work().join(".git/hooks/pre-commit");
    let dry = f.langspan(&["git-hook", "install"]);
    assert!(dry.status.success(), "{}", stderr(&dry));
    let text = String::from_utf8_lossy(&dry.stdout);
    assert!(text.contains("Would install") && text.contains("git-hook run pre-commit"));
    assert!(!hook.exists());

    fs::write(&hook, "#!/bin/sh\necho owner's own hook\n").unwrap();
    let refused = f.langspan(&["git-hook", "install", "--apply"]);
    assert!(!refused.status.success());
    let said = stderr(&refused);
    assert!(
        said.contains("pre-commit") && said.contains("did not write"),
        "{said}"
    );
    assert!(said.contains("git-hook run pre-commit"), "{said}");
    assert_eq!(
        fs::read_to_string(&hook).unwrap(),
        "#!/bin/sh\necho owner's own hook\n"
    );
    let removed = f.langspan(&["git-hook", "remove", "--apply"]);
    assert!(!removed.status.success());
    assert!(hook.exists());
}

#[test]
fn install_follows_core_hooks_path_and_remove_deletes_only_its_own_hook() {
    let f = Fixture::new();
    let shared = f.base.join("shared-hooks");
    fs::create_dir(&shared).unwrap();
    git(
        &f.work(),
        &["config", "core.hooksPath", shared.to_str().unwrap()],
    );
    f.install();
    let hook = shared.join("pre-commit");
    assert!(hook.exists());
    assert!(!f.work().join(".git/hooks/pre-commit").exists());
    assert_eq!(
        fs::metadata(&hook).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let dry = f.langspan(&["git-hook", "remove"]);
    assert!(String::from_utf8_lossy(&dry.stdout).contains("Would remove"));
    assert!(hook.exists());
    assert!(
        f.langspan(&["git-hook", "remove", "--apply"])
            .status
            .success()
    );
    assert!(!hook.exists());
}

#[test]
fn a_terminal_commit_with_a_live_sessions_lines_fails_once_naming_them() {
    let f = Fixture::new();
    f.install();
    f.claude_edits(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
    let held = terminal_commit(&f);
    assert_eq!(held.status.code(), Some(1), "{}", stderr(&held));
    let said = stderr(&held);
    assert!(
        said.contains("db.txt") && said.contains(&format!("claude-code.{ALICE}")),
        "{said}"
    );
    assert!(said.contains("git restore --staged"), "{said}");
    assert!(said.len() <= 1200, "{}", said.len());
    assert!(f.head().starts_with("start"), "{}", f.head());

    let again = git_command(&f.work())
        .args(["commit", "-q", "-m", "wip"])
        .output()
        .unwrap();
    assert!(again.status.success(), "{}", stderr(&again));
    assert!(f.head().contains("db.txt"));
}

#[test]
fn a_commit_that_takes_no_session_lines_passes_silently() {
    let f = Fixture::new();
    f.install();
    fs::write(f.work().join("own.txt"), "the owner's edit\n").unwrap();
    let output = terminal_commit(&f);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
}

#[test]
fn commit_mine_passes_through_the_installed_hook() {
    let f = Fixture::new();
    f.install();
    f.claude_edits(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
    fs::write(f.work().join("own.txt"), "the owner's edit\n").unwrap();
    let command = format!(
        "'{}' --state-dir '{}' commit --mine -m 'Alice: alpha'",
        env!("CARGO_BIN_EXE_langspan"),
        f.state_dir().display()
    );
    let ran = f.bash(ALICE, "alice-2", &command);
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        stderr(&ran)
    );
    let head = f.head();
    assert!(
        head.contains("Alice: alpha") && head.contains("db.txt"),
        "{head}"
    );
    assert!(!head.contains("own.txt"), "{head}");
}

#[test]
fn with_the_daemon_stopped_the_commit_goes_through_and_says_the_check_did_not_run() {
    let mut f = Fixture::new();
    f.install();
    f.claude_edits(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
    f.stop();
    fs::remove_file(f.state_dir().join("daemon.sock")).unwrap();
    let output = terminal_commit(&f);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("the commit check did not run"),
        "{}",
        stderr(&output)
    );
    assert!(f.head().contains("db.txt"));
}
