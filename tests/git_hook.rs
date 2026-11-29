#![cfg(unix)]
//! The Git `pre-commit` hook that guards commits made outside agent shells
//! (roadmap B8), through the real executable, a real daemon, a real Git
//! repository and journal entries made by constructed Claude Code events.
//! Processes, Git and the daemon are what is verified here.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const ALICE: &str = "00000000-0000-4000-8000-00000000000a";

struct Fixture {
    base: PathBuf,
    child: Option<Child>,
}

fn git_command(root: &Path) -> Process {
    let mut command = Process::new("git");
    command
        .arg("-C")
        .arg(root)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    command
}

fn git(root: &Path, arguments: &[&str]) -> String {
    let output = git_command(root).args(arguments).output().unwrap();
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

impl Fixture {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-githook-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("db.txt"), "alpha\n").unwrap();
        fs::write(work.join("own.txt"), "beta\n").unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["config", "user.name", "Owner"]);
        git(&work, &["config", "user.email", "owner@example.invalid"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "start"]);
        let mut fixture = Self { base, child: None };
        fixture.start_daemon();
        fixture
    }

    fn start_daemon(&mut self) {
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(self.state())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let socket = self.state().join("daemon.sock");
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn stop_daemon(&mut self) {
        let mut child = self.child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        let _ = fs::remove_file(self.state().join("daemon.sock"));
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn langspan(&self, arguments: &[&str]) -> Output {
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(arguments)
            .arg("--root")
            .arg(self.work())
            .output()
            .unwrap()
    }

    fn hook(&self, event: Value) {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.state())
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .args(["--budget-ms", "4000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    }

    /// A whole Claude Code `Edit`: its pre hook, the edit, its post hook.
    fn edit(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
        }));
        let content = fs::read_to_string(&path).unwrap();
        fs::write(&path, content.replacen(old, new, 1)).unwrap();
        self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }));
    }

    /// An agent's Bash call running `command`, as its pre and post hooks see it.
    fn bash(&self, session: &str, call: &str, command: &str) -> Output {
        let event = |phase: &str| {
            json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command, "description": "test command"},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
            })
        };
        self.hook(event("PreToolUse"));
        let output = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.work())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        self.hook(event("PostToolUse"));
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

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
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
    // Remove leaves the owner's hook too.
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
    f.edit(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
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
    f.edit(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
    fs::write(f.work().join("own.txt"), "the owner's edit\n").unwrap();
    let command = format!(
        "'{}' --state-dir '{}' commit --mine -m 'Alice: alpha'",
        env!("CARGO_BIN_EXE_langspan"),
        f.state().display()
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
    f.edit(ALICE, "alice-1", "db.txt", "alpha", "alpha, by Alice");
    f.stop_daemon();
    let output = terminal_commit(&f);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("the commit check did not run"),
        "{}",
        stderr(&output)
    );
    assert!(f.head().contains("db.txt"));
}
