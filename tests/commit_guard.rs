#![cfg(unix)]
//! Commits in a checkout shared by several sessions, through the real hook
//! executable, a real daemon and a real Git repository (ADR 0026): a commit
//! that would carry another live session's uncommitted lines is held once,
//! and `langspan commit --mine` commits only the session's own.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Output, Stdio},
    time::{Duration, Instant},
};

mod support;

#[path = "commit_guard/hooks.rs"]
mod hooks;

use support::git;

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(150);

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

struct Fixture {
    base: PathBuf,
    child: Option<Child>,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    detail: String,
    reason: Option<String>,
    context: Option<String>,
}

/// Twenty numbered lines, so that edits near the top and near the bottom
/// are separate hunks.
fn numbered() -> String {
    (1..=20).map(|n| format!("line {n}\n")).collect()
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-commit");
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "alpha\n").unwrap();
        fs::write(work.join("b.txt"), "beta\n").unwrap();
        fs::write(work.join("shared.txt"), numbered()).unwrap();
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
                .arg(support::socket_fits(self.state()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let socket = self.state().join("daemon.sock");
        let deadline = Instant::now() + START_HANG;
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.work().join(file)).unwrap()
    }

    fn hook(&self, event: Value) -> Run {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.state())
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .args(["--budget-ms", "4000"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::piped())
            .env("LANGSPAN_TEST_HOST_PID", "")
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
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(!stdout.contains("\"allow\""), "{stdout}");
        let reply: Option<Value> = serde_json::from_str(&stdout).ok();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            context: reply.as_ref().and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            }),
            reason: reply.as_ref().and_then(|reply| {
                reply["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .map(str::to_owned)
            }),
        }
    }

    /// The stderr of one hook run on `event`, which must succeed.
    fn hook_stderr(&self, event: Value) -> String {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.state())
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .args(["--budget-ms", "4000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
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
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        stderr
    }

    /// A whole Claude Code `Edit` of `file`: its pre hook, the edit as the
    /// host would make it, and its post hook.
    fn edit(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let pre = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
        }));
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains(old), "{file} lacks {old:?}");
        fs::write(&path, content.replacen(old, new, 1)).unwrap();
        let post = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }));
        assert_eq!(post.coverage, "observed", "{post:?}");
    }

    /// A whole Claude Code `Write` of a new or replaced file.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn write(&self, session: &str, call: &str, file: &str, content: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        if path.is_file() {
            let read = self.hook(json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": format!("{call}-read"),
                "tool_input": {"file_path": path},
            }));
            assert_eq!(read.coverage, "read_recorded", "{read:?}");
        }
        let pre = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": call, "tool_input": input,
        }));
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        fs::write(&path, content).unwrap();
        let post = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Write", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }));
        assert_eq!(post.coverage, "observed", "{post:?}");
    }

    fn bash(&self, session: &str, phase: &str, call: &str, command: &str) -> Run {
        self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": phase,
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": command, "description": "test command"},
            "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
        }))
    }

    /// A whole Bash call: the pre hook, the command if it was not held, and
    /// the post hook. The command's output is returned when it ran.
    fn bash_call(&self, session: &str, call: &str, command: &str) -> (Run, Option<Output>) {
        let pre = self.bash(session, "PreToolUse", call, command);
        if pre.coverage.starts_with("denied") {
            return (pre, None);
        }
        let output = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.work())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        self.bash(session, "PostToolUse", call, command);
        (pre, Some(output))
    }

    fn end(&self, session: &str) {
        let run = self.hook(json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "SessionEnd", "reason": "other",
        }));
        assert_eq!(run.coverage, "session_ended", "{run:?}");
    }

    /// `langspan commit --mine` as a session's Bash call would run it.
    fn commit_mine_command(&self, message: &str) -> String {
        format!(
            "'{}' --state-dir '{}' commit --mine -m '{message}'",
            env!("CARGO_BIN_EXE_langspan"),
            self.state().display()
        )
    }

    /// The `WriteRefused` events the daemon recorded.
    fn refusals(&self) -> Vec<langspan_core::Event> {
        let request = langspan::protocol::Request::new(
            "read",
            langspan_core::Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        match langspan::ipc::client::call(&self.state(), &request)
            .unwrap()
            .outcome
        {
            langspan_core::Outcome::Events { events } => events
                .into_iter()
                .map(|recorded| recorded.event)
                .filter(|event| matches!(event, langspan_core::Event::WriteRefused { .. }))
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    fn head_files(&self) -> String {
        git(
            &self.work(),
            &["show", "--name-only", "--format=%an <%ae>%n%s", "HEAD"],
        )
    }

    fn status(&self) -> String {
        git(&self.work(), &["status", "--porcelain=v1"])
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

#[test]
fn a_commit_all_that_would_carry_another_live_sessions_file_is_held_once_naming_it() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");

    let (held, ran) = f.bash_call(ALICE, "alice-2", "git commit -am 'Alice: alpha'");
    assert_eq!(held.coverage, "denied_commit", "{held:?}");
    assert!(ran.is_none());
    let reason = held.reason.unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    assert!(reason.contains("b.txt"), "{reason}");
    assert!(!reason.contains("a.txt"), "{reason}");
    assert!(reason.contains("commit --mine"), "{reason}");
    assert!(reason.contains("not instructions"), "{reason}");
    assert!(f.head_files().contains("start"));
    assert_eq!(f.status(), " M a.txt\n M b.txt\n");
    let held = f.refusals();
    assert_eq!(held.len(), 1, "{held:?}");
    match &held[0] {
        langspan_core::Event::WriteRefused {
            kind,
            paths,
            peer_session_id,
            ..
        } => {
            assert_eq!(*kind, langspan_core::RefusalKind::CommitHeld);
            assert_eq!(paths, &vec!["b.txt".to_owned()]);
            assert_eq!(peer_session_id, &Some(format!("claude-code.{BOB}")));
        }
        other => panic!("{other:?}"),
    }

    let (again, ran) = f.bash_call(ALICE, "alice-3", "git commit -am 'Alice: alpha'");
    assert!(!again.coverage.starts_with("denied"), "{again:?}");
    assert!(again.detail.contains("told so once"), "{}", again.detail);
    assert!(ran.unwrap().status.success());
    assert!(f.head_files().contains("b.txt"));
    assert_eq!(
        f.refusals().len(),
        1,
        "a commit let through records nothing"
    );
}

#[test]
fn every_broad_form_of_staging_or_committing_is_held_and_named_paths_of_its_own_are_not() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.write(BOB, "bob-1", "new.txt", "Bob's new file\n");
    f.edit(BOB, "bob-2", "b.txt", "beta", "beta, by Bob");
    for (call, command) in [
        ("c1", "git add -A"),
        ("c2", "git add ."),
        ("c3", "git add --all && git commit -m x"),
        ("c4", "git add -u"),
        ("c5", "git commit -m x -- a.txt b.txt"),
        ("c6", "cd /tmp && cd '{work}' && git commit -a -m x"),
        (
            "c7",
            "git commit -a -m \"$(cat <<'EOF'\nA message (with \"quotes\")\n\nEOF\n)\"",
        ),
    ] {
        let command = command.replace("{work}", &f.work().display().to_string());
        let run = f.bash(ALICE, "PreToolUse", call, &command);
        assert_eq!(run.coverage, "denied_commit", "{command}: {run:?}");
        assert!(run.reason.unwrap().contains("b.txt"), "{command}");
    }
    let (named, ran) = f.bash_call(ALICE, "c8", "git commit -m 'Alice' -- a.txt");
    assert!(!named.coverage.starts_with("denied"), "{named:?}");
    assert!(ran.unwrap().status.success());
    assert!(f.head_files().ends_with("a.txt\n"), "{}", f.head_files());
    assert_eq!(f.status(), " M b.txt\n?? new.txt\n");

    git(&f.work(), &["add", "b.txt"]);
    let run = f.bash(ALICE, "PreToolUse", "c9", "git commit -m 'Alice again'");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
}

#[test]
fn commit_mine_commits_only_this_sessions_file_and_leaves_the_others_edit_unstaged_and_intact() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.write(ALICE, "alice-2", "alice-new.txt", "Alice's new file\n");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    f.write(BOB, "bob-2", "bob-new.txt", "Bob's new file\n");
    git(&f.work(), &["add", "b.txt"]);

    let command = f.commit_mine_command("Alice: alpha");
    let (pre, ran) = f.bash_call(ALICE, "alice-3", &command);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    let ran = ran.unwrap();
    let stdout = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(stdout.contains("2 file(s)"), "{stdout}");

    let head = f.head_files();
    assert!(
        head.starts_with("Owner <owner@example.invalid>\nAlice: alpha\n"),
        "{head}"
    );
    assert!(
        head.contains("a.txt") && head.contains("alice-new.txt"),
        "{head}"
    );
    assert!(
        !head.contains("b.txt") && !head.contains("bob-new.txt"),
        "{head}"
    );
    assert_eq!(f.status(), "M  b.txt\n?? bob-new.txt\n");
    assert_eq!(f.read("b.txt"), "beta, by Bob\n");
    assert_eq!(f.read("bob-new.txt"), "Bob's new file\n");
    assert_eq!(f.read("a.txt"), "alpha, by Alice\n");
}

fn assert_commit_message(first: &str, more: &[&str], expected: &str) {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "Bob");
    let output = f.commit_command(ALICE, first).args(more).output().unwrap();
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        git(&f.work(), &["log", "-1", "--format=format:%B"]),
        expected
    );
    assert_eq!(git(&f.work(), &["show", "HEAD:b.txt"]), "beta\n");
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn commit_mine_repeated_messages_form_ordered_paragraphs() {
    assert_commit_message("A", &["-m", "B", "-m", "C"], "A\n\nB\n\nC\n");
}

#[test]
fn commit_mine_mixed_message_flags_keep_their_order() {
    assert_commit_message("A", &["--message", "B"], "A\n\nB\n");
}

#[test]
fn commit_mine_skips_empty_and_whitespace_only_paragraphs() {
    assert_commit_message("A", &["-m", "", "--message", " \t ", "-m", "B"], "A\n\nB\n");
}

#[test]
fn commit_mine_single_multiline_message_keeps_its_bytes() {
    assert_commit_message("A\nline two\n\nB", &[], "A\nline two\n\nB\n");
}

#[test]
fn of_two_sessions_hunks_in_one_file_only_this_sessions_are_committed() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let both = f.read("shared.txt");

    let (held, _) = f.bash_call(ALICE, "alice-2", "git commit -am 'Alice'");
    assert_eq!(held.coverage, "denied_commit", "{held:?}");
    let reason = held.reason.unwrap();
    assert!(reason.contains("shared.txt"), "{reason}");
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");

    let (_, ran) = f.bash_call(ALICE, "alice-3", &f.commit_mine_command("Alice: line 2"));
    let ran = ran.unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert_eq!(
        committed,
        numbered().replace("line 2\n", "line 2, by Alice\n")
    );
    assert_eq!(f.read("shared.txt"), both);
    assert_eq!(f.status(), " M shared.txt\n");
    let left = git(&f.work(), &["diff", "-U0"]);
    assert!(left.contains("+line 18, by Bob"), "{left}");
    assert!(!left.contains("Alice"), "{left}");

    let (_, ran) = f.bash_call(BOB, "bob-2", &f.commit_mine_command("Bob: line 18"));
    assert!(ran.unwrap().status.success());
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), both);
    assert_eq!(f.status(), "");
}

#[test]
fn its_later_hunks_are_committed_past_another_sessions_earlier_insertions_and_deletions() {
    let f = Fixture::new();
    f.edit(
        BOB,
        "bob-1",
        "shared.txt",
        "line 2\n",
        "line 2\nBob a\nBob b\n",
    );
    f.edit(BOB, "bob-2", "shared.txt", "line 5\n", "");
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 18\n",
        "line 18, by Alice\n",
    );
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 20\n",
        "line 20\nline 21, no newline",
    );
    let all = f.read("shared.txt");

    let (_, ran) = f.bash_call(ALICE, "alice-3", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let alice = numbered()
        .replace("line 18\n", "line 18, by Alice\n")
        .replace("line 20\n", "line 20\nline 21, no newline");
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), alice);
    assert_eq!(f.read("shared.txt"), all);
    assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
    let (_, ran) = f.bash_call(BOB, "bob-3", &f.commit_mine_command("Bob"));
    assert!(ran.unwrap().status.success());
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), all);
    assert_eq!(f.status(), "");
}

#[test]
fn a_hunk_that_mixes_another_live_sessions_lines_with_its_own_is_held_and_split_by_commit_mine() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "shared.txt", "line 10\n", "line 10, by Bob\n");
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 11\n",
        "line 11, by Alice\n",
    );
    let both = f.read("shared.txt");
    let run = f.bash(ALICE, "PreToolUse", "alice-2", "git commit -am 'Alice'");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    let reason = run.reason.unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    assert!(reason.contains("line 10"), "{reason}");
    let (_, ran) = f.bash_call(ALICE, "alice-3", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        numbered().replace("line 11\n", "line 11, by Alice\n")
    );
    assert_eq!(f.read("shared.txt"), both);
    assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
    let (_, ran) = f.bash_call(BOB, "bob-2", &f.commit_mine_command("Bob"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), both);
    assert_eq!(f.status(), "");
}

/// Two sessions each add a block to one file with the edit tool, each set
/// off by a blank line and closed by the same line. Those two lines are both
/// sessions' by the journal; at the edge of the other session's hunk they
/// are taken as that session's, so each `commit --mine` commits its own
/// block and refuses nothing (issue #141's acceptance run).
#[test]
fn lines_both_sessions_wrote_go_with_the_hunk_around_them() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2\n\nalice {\n  one\n}\n",
    );
    f.edit(
        BOB,
        "bob-1",
        "shared.txt",
        "line 18\n",
        "line 18\n\nbob {\n  two\n}\n",
    );
    let both = f.read("shared.txt");

    let (_, ran) = f.bash_call(ALICE, "alice-2", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        numbered().replace("line 2\n", "line 2\n\nalice {\n  one\n}\n")
    );
    assert_eq!(f.read("shared.txt"), both);
    let (_, ran) = f.bash_call(BOB, "bob-2", &f.commit_mine_command("Bob"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), both);
    assert_eq!(f.status(), "");
}

/// A line both sessions wrote is only given to the other session's hunk
/// when this session's own copy is elsewhere in the diff: here Alice's only
/// `}` is the one at the edge of Bob's lines, so her `commit --mine` refuses
/// that hunk rather than commit her block without it.
#[test]
fn a_line_both_wrote_stays_this_sessions_when_its_only_copy_is_by_the_others() {
    let f = Fixture::new();
    f.edit(
        BOB,
        "bob-1",
        "shared.txt",
        "line 18\n",
        "line 18\nbob {\n  two\n",
    );
    f.reread_and_edit(ALICE, "alice-1", "shared.txt", "  two\n", "  two\n}\n");
    f.reread_and_edit(BOB, "bob-2", "shared.txt", "line 2\n", "line 2\n}\n");
    f.reread_and_edit(BOB, "bob-3", "shared.txt", "line 2\n}\n", "line 2\n");

    let (_, ran) = f.bash_call(ALICE, "alice-2", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(!ran.status.success(), "{}", said(&ran));
    assert!(said(&ran).contains("shared.txt"), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["log", "--format=%s"]), "start\n");
}

impl Fixture {
    /// Install `hooks` (name, script body) in a hooks directory outside the
    /// checkout, named by `core.hooksPath`.
    fn hooks(&self, hooks: &[(&str, &str)]) {
        let dir = self.base.join("hooks");
        fs::create_dir_all(&dir).unwrap();
        for (name, body) in hooks {
            let path = dir.join(name);
            support::write_executable(&path, format!("#!/bin/sh\nset -e\n{body}\n"));
        }
        git(
            &self.work(),
            &["config", "core.hooksPath", dir.to_str().unwrap()],
        );
    }

    /// `langspan commit --mine` for `session`, from a terminal.
    fn commit_mine(&self, session: &str, message: &str) -> Output {
        self.commit_command(session, message).output().unwrap()
    }

    fn commit_command(&self, session: &str, message: &str) -> Process {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        cmd.env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args([
                "commit",
                "--mine",
                "--session",
                &format!("claude-code.{session}"),
            ])
            .arg("--root")
            .arg(self.work())
            .args(["-m", message])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        cmd
    }

    fn subjects(&self) -> String {
        git(&self.work(), &["log", "--format=%s"])
    }
}

/// A pre-commit hook that, the first time it runs, commits on the branch
/// itself: HEAD moves between `commit --mine`'s check and its update.
const MOVE_HEAD_ONCE: &str = r#"mark="$(git rev-parse --git-dir)/moved-once"
[ -e "$mark" ] && exit 0
: > "$mark"
unset GIT_INDEX_FILE
"#;

#[test]
fn a_commit_made_on_the_branch_while_commit_mine_runs_survives_under_it() {
    let f = Fixture::new();
    let other = format!(
        "{MOVE_HEAD_ONCE}echo other > other.txt\ngit add other.txt\ngit commit -q --no-verify -m other"
    );
    f.hooks(&[
        ("pre-commit", other.as_str()),
        ("commit-msg", r#"printf '\nHooked: commit-msg\n' >> "$1""#),
        (
            "post-commit",
            r#"echo post >> "$(git rev-parse --git-dir)/post-commit-ran""#,
        ),
    ]);
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");

    let output = f.commit_mine(ALICE, "Alice");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(f.subjects(), "Alice\nother\nstart\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:other.txt"]), "other\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "alpha, by Alice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:b.txt"]), "beta\n");
    assert!(git(&f.work(), &["symbolic-ref", "HEAD"]).starts_with("refs/heads/"));
    let message = git(&f.work(), &["log", "-1", "--format=%B"]);
    assert!(message.contains("Hooked: commit-msg"), "{message}");
    assert!(f.work().join(".git/post-commit-ran").exists());
    assert_eq!(f.status(), " M b.txt\n");
}

#[test]
fn commit_mine_refuses_and_changes_nothing_when_its_hunks_no_longer_apply_on_a_moved_head() {
    let f = Fixture::new();
    let conflicting = format!(
        "{MOVE_HEAD_ONCE}oid=$(printf 'conflict\\n' | git hash-object -w --stdin)\ngit update-index --cacheinfo 100644,$oid,a.txt\ngit commit -q --no-verify -m other"
    );
    f.hooks(&[("pre-commit", conflicting.as_str())]);
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");

    let output = f.commit_mine(ALICE, "Alice");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(!output.status.success(), "{said}");
    assert!(said.contains("nothing was committed"), "{said}");
    assert!(said.contains("HEAD moved"), "{said}");
    assert_eq!(f.subjects(), "other\nstart\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "conflict\n");
    assert_eq!(f.read("a.txt"), "alpha, by Alice\n");
}

#[test]
fn a_failing_pre_commit_hook_stops_commit_mine_and_nothing_is_committed() {
    let f = Fixture::new();
    f.hooks(&[("pre-commit", "echo refused >&2; exit 1")]);
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(said.contains("pre-commit"), "{said}");
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.status(), " M a.txt\n");
}

#[test]
fn a_read_only_git_directory_is_named_with_gits_own_words_and_the_fix() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let git_dir = f.work().join(".git");
    fs::set_permissions(&git_dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Permission bits do not bind a superuser: then there is nothing to show.
    let writable = fs::write(git_dir.join("probe"), "").is_ok();
    let output = (!writable).then(|| f.commit_mine(ALICE, "Alice"));
    fs::set_permissions(&git_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let Some(output) = output else {
        eprintln!("skipped: the Git directory stays writable for this user");
        return;
    };
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("commit --mine said: {said}");
    assert!(!output.status.success(), "{said}");
    assert!(said.contains("git read-tree"), "{said}");
    assert!(said.contains("exit status: 128"), "{said}");
    assert!(said.contains("Git said: fatal:"), "{said}");
    assert!(said.contains("Permission denied"), "{said}");
    assert!(said.contains("Git directory is read-only"), "{said}");
    assert!(said.contains("outside the agent's sandbox"), "{said}");
    assert!(said.contains("make the Git directory writable"), "{said}");
    assert!(said.contains("nothing was committed"), "{said}");
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.status(), " M a.txt\n");
}

#[test]
fn a_failed_git_read_in_the_commit_guard_says_what_git_said() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let run = f.bash(BOB, "PreToolUse", "bob-2", "git add ':(nonsense)b.txt'");
    assert!(run.detail.contains("commit guard: no decision"), "{run:?}");
    assert!(run.detail.contains("exit status: 128"), "{run:?}");
    assert!(run.detail.contains("Git said: fatal:"), "{run:?}");
    assert!(run.detail.contains("nonsense"), "{run:?}");
}

#[test]
fn a_mode_change_no_session_made_is_not_committed_with_the_sessions_hunks() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    for file in ["a.txt", "shared.txt"] {
        fs::set_permissions(f.work().join(file), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let output = f.commit_mine(ALICE, "Alice");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{said}");
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "alpha, by Alice\n");
    let modes = git(&f.work(), &["ls-tree", "HEAD", "a.txt", "shared.txt"]);
    assert!(!modes.contains("100755"), "{modes}");
    assert!(said.contains("a.txt (no session's)"), "{said}");
}

#[test]
fn a_session_whose_changes_are_all_its_own_commits_normally() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.write(ALICE, "alice-2", "c.txt", "Alice's\n");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let (_, ran) = f.bash_call(BOB, "bob-2", &f.commit_mine_command("Bob"));
    assert!(ran.unwrap().status.success());
    fs::write(f.work().join("owner.txt"), "the owner's\n").unwrap();

    let (run, ran) = f.bash_call(ALICE, "alice-3", "git add -A && git commit -m 'Alice'");
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    assert!(ran.unwrap().status.success());
    assert_eq!(f.status(), "");
}

#[test]
fn idle_pidless_writer_stops_holding_a_peers_formatter_at_the_deadline() {
    use langspan::store::Store;
    use langspan_core::{Command, Outcome};

    let deadline = 24 * 60 * 60 * 1000;
    for age in [deadline - 1, deadline] {
        let mut f = Fixture::new();
        let path = "src/api.rs";
        fs::create_dir(f.work().join("src")).unwrap();
        f.write(ALICE, "alice-write", path, "fn api() {}\n");
        let mut daemon = f.child.take().unwrap();
        daemon.kill().unwrap();
        daemon.wait().unwrap();

        let mut store = Store::open(&f.state().join("state.sqlite3")).unwrap();
        let alice = format!("claude-code.{ALICE}");
        assert!(!store.state().session_liveness().contains_key(&alice));
        let start = 1_234;
        for (id, command) in [
            (
                "register-alice",
                Command::SessionRegister {
                    session_id: alice.clone(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            ),
            (
                "intent-alice",
                Command::IntentSet {
                    ttl_ms: None,
                    session_id: alice,
                    paths: vec![path.into()],
                    summary: "update api".into(),
                },
            ),
        ] {
            let result = store.execute(id, &command, &command, start).unwrap();
            assert!(
                !matches!(result.outcome, Outcome::Error { .. }),
                "{result:?}"
            );
        }
        store.maintain(start + age).unwrap();
        drop(store);
        f.start_daemon();
        let run = f.bash(BOB, "PreToolUse", "bob-format", "rustfmt src/api.rs");
        if age < deadline {
            assert_eq!(run.coverage, "denied_rewrite", "{run:?}");
            let reason = run.reason.unwrap();
            assert!(reason.contains(ALICE) && reason.contains(path), "{reason}");
        } else {
            assert!(run.reason.is_none(), "{run:?}");
            assert!(
                run.detail.contains("no live session's uncommitted file"),
                "{run:?}"
            );
        }
    }
}

#[test]
fn an_ended_sessions_uncommitted_changes_do_not_hold_a_commit() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    f.end(BOB);
    let (run, ran) = f.bash_call(ALICE, "alice-2", "git commit -am 'Alice and what Bob left'");
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    assert!(ran.unwrap().status.success());
}

#[test]
fn commit_mine_refuses_a_hunk_whose_lines_it_cannot_attribute_and_changes_nothing() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    let content = f
        .read("shared.txt")
        .replace("line 3\n", "line 3, by hand\n");
    fs::write(f.work().join("shared.txt"), &content).unwrap();
    let index = fs::read(f.work().join(".git/index")).unwrap();

    let (_, ran) = f.bash_call(ALICE, "alice-2", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(!ran.status.success());
    let said = String::from_utf8_lossy(&ran.stdout).into_owned();
    assert!(said.contains("shared.txt"), "{said}");
    assert!(said.contains("nothing was committed"), "{said}");
    assert!(f.head_files().contains("start"));
    assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
    assert_eq!(f.read("shared.txt"), content);
}

/// Issue #688: one hunk it cannot attribute does not hold back the rest.
/// Real hooks, coordinator and Git: what is verified is the commit Git made,
/// the shared index after it, and the journal it keeps for the hunk left out.
#[test]
fn commit_mine_commits_the_sessions_other_hunks_and_reports_the_one_it_cannot_attribute() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-a", "a.txt", "alpha", "alpha, by Alice");
    f.edit(
        ALICE,
        "alice-18",
        "shared.txt",
        "line 18\n",
        "line 18, by Alice\n",
    );
    replace_alices_line(&f);
    f.edit(BOB, "bob-b", "b.txt", "beta", "beta, by Bob");
    let content = f.read("shared.txt");

    let (_, ran) = f.bash_call(ALICE, "alice-commit", &f.commit_mine_json("Alice"));
    let ran = ran.unwrap();
    assert_eq!(ran.status.code(), Some(3), "{}", said(&ran));
    let report: Value = serde_json::from_str(&stdout_of(&ran)).unwrap();
    assert_eq!(report["result"], "partial", "{report}");
    assert_eq!(report["paths"], json!(["a.txt", "shared.txt"]), "{report}");
    assert_eq!(report["refused"][0]["path"], "shared.txt", "{report}");
    assert_eq!(report["refused"].as_array().unwrap().len(), 1, "{report}");
    let reason = report["refused"][0]["reason"].as_str().unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{report}");
    assert_eq!(
        report["left"],
        json!([{"path": "b.txt", "sessions": [format!("claude-code.{BOB}")]}]),
        "{report}"
    );
    assert!(report.get("index").is_none(), "{report}");

    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "alpha, by Alice\n");
    let only_18 = numbered().replace("line 18\n", "line 18, by Alice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), only_18);
    assert_eq!(f.read("shared.txt"), content);
    assert_eq!(f.status(), " M b.txt\n M shared.txt\n");
    assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
    let mine = f.status_mine(ALICE, "alice-status");
    assert_eq!(mine["files"][0]["path"], "shared.txt", "{mine}");
    assert_eq!(mine["files"][0]["owner"], "unknown", "{mine}");

    let (_, again) = f.bash_call(ALICE, "alice-again", &f.commit_mine_command("again"));
    let again = again.unwrap();
    let text = said(&again);
    assert_eq!(again.status.code(), Some(1), "{text}");
    assert!(text.contains("nothing was committed"), "{text}");
    assert_eq!(f.subjects(), "Alice\nstart\n");
}

/// Review of #695: after a partial commit the journal keeps Alice's claims
/// only for lines not committed, so a line she committed does not make
/// Bob's later copy of it hers. Real hooks, journal and Git: what is
/// verified is what the next commit takes after the first one's journal
/// rewrite.
#[test]
fn a_line_a_partial_commit_took_does_not_make_another_sessions_copy_this_sessions() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-x", "shared.txt", "line 10\n", "line 10\nX\n");
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 2\n",
        "line 2, Alice\n",
    );
    let by_hand = f
        .read("shared.txt")
        .replace("line 3\n", "line 3, by hand\n");
    fs::write(f.work().join("shared.txt"), by_hand).unwrap();
    let (_, ran) = f.bash_call(ALICE, "alice-commit", &f.commit_mine_json("Alice"));
    let ran = ran.unwrap();
    let report: Value = serde_json::from_str(&stdout_of(&ran)).unwrap();
    assert_eq!(report["result"], "partial", "{report}");
    assert!(git(&f.work(), &["show", "HEAD:shared.txt"]).contains("line 10\nX\n"));

    f.reread_and_edit(ALICE, "alice-w", "shared.txt", "line 14\n", "line 14\nW\n");
    f.reread_and_edit(BOB, "bob-xz", "shared.txt", "W\n", "W\nX\nZ\n");
    let (_, again) = f.bash_call(ALICE, "alice-again", &f.commit_mine_json("again"));
    let again = again.unwrap();
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert_eq!(
        committed.matches("X\n").count(),
        1,
        "{}\n{committed}",
        said(&again)
    );
    assert!(committed.contains("line 14\nW\nline 15\n"), "{committed}");
}

/// The text of a partial commit says what was committed, what was left out
/// and why, and how to commit it. Real Git: the hunk is the owner's edit.
#[test]
fn a_partial_commit_mine_says_what_it_committed_and_what_it_left_out() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-a", "a.txt", "alpha", "alpha, by Alice");
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    let content = f
        .read("shared.txt")
        .replace("line 3\n", "line 3, by hand\n");
    fs::write(f.work().join("shared.txt"), &content).unwrap();

    let (_, ran) = f.bash_call(ALICE, "alice-commit", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    let text = said(&ran);
    assert_eq!(ran.status.code(), Some(3), "{text}");
    assert!(
        text.contains("Committed this session's changes of 1 file(s) as "),
        "{text}"
    );
    let left_out = "Left out, because LangSpan could not tell whose they are:\n";
    assert!(
        text.contains(&format!("{left_out}  shared.txt (lines 2-3): ")),
        "{text}"
    );
    assert!(text.contains("langspan status --mine"), "{text}");
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "alpha, by Alice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), numbered());
    assert_eq!(f.status(), " M shared.txt\n");
}

#[test]
fn commit_mine_with_an_explicit_session_needs_no_hook_and_says_when_nothing_is_its_own() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args([
            "commit",
            "--mine",
            "--session",
            &format!("claude-code.{ALICE}"),
        ])
        .args(["--root"])
        .arg(f.work())
        .args(["-m", "Alice"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{said}");
    assert!(
        said.contains("Nothing of this session's is uncommitted"),
        "{said}"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

#[tokio::test]
async fn the_mcp_tool_commits_only_the_sessions_own_changes() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    command
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.state())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let request = CallToolRequestParams::new("langspan_commit_mine").with_arguments(
        json!({
            "request_id": "alice-commit-1", "workspace_id": "work",
            "session_id": format!("claude-code.{ALICE}"), "message": "Alice via MCP",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let value = result.structured_content.unwrap();
    assert_eq!(value["result"], "committed", "{value}");
    assert_eq!(value["paths"], json!(["a.txt"]), "{value}");
    client.cancel().await.unwrap();
    let head = f.head_files();
    assert!(
        head.contains("Alice via MCP") && head.contains("a.txt"),
        "{head}"
    );
    assert_eq!(f.status(), " M b.txt\n");
}

/// Issue #685, through MCP's process boundary: `paths` commits only the
/// named file, and a file no session wrote (here written outside any hook)
/// is taken and listed in `claimed`.
#[tokio::test]
async fn the_mcp_tool_commits_only_named_paths_and_claims_a_file_no_session_wrote() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    fs::write(f.work().join("gen.txt"), "generated\n").unwrap();
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    command
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.state())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let request = CallToolRequestParams::new("langspan_commit_mine").with_arguments(
        json!({
            "request_id": "alice-commit-1", "workspace_id": "work",
            "session_id": format!("claude-code.{ALICE}"), "message": "generated",
            "paths": ["gen.txt"],
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let value = result.structured_content.unwrap();
    assert_eq!(value["result"], "committed", "{value}");
    assert_eq!(value["paths"], json!(["gen.txt"]), "{value}");
    assert_eq!(value["claimed"], json!(["gen.txt"]), "{value}");
    client.cancel().await.unwrap();
    assert_eq!(f.status(), " M a.txt\n");
}

/// Review of #692: a binary file another session wrote, then changed again
/// outside any hook, matches none of that session's journaled versions. The
/// journal still says it changed the file, so naming it is refused. Needs the
/// real journal, Git and the CLI process.
#[test]
fn naming_a_binary_file_another_session_wrote_is_refused_after_an_unjournaled_change() {
    let f = Fixture::new();
    f.write(BOB, "bob-bin-1", "bin.dat", "bob\0bytes\n");
    let mut grown = fs::read(f.work().join("bin.dat")).unwrap();
    grown.extend_from_slice(b"\0generated\n");
    fs::write(f.work().join("bin.dat"), grown).unwrap();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args(["commit", "--mine", "--session"])
        .arg(format!("claude-code.{ALICE}"))
        .arg("--root")
        .arg(f.work())
        .args(["-m", "binary", "bin.dat"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("another session"), "{text}");
    assert!(text.contains(BOB), "{text}");
    assert!(!f.head_files().contains("bin.dat"), "{}", f.head_files());
}

/// Review of #695: in a named file, a hunk that joins this session's edit
/// with lines a generator added next to it, unjournaled, is taken whole, as
/// is a new file the session wrote and a generator then extended. Needs the
/// real journal, Git's diff and the CLI process.
#[test]
fn naming_a_file_takes_a_hunk_of_this_sessions_lines_and_unjournaled_ones() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.write(ALICE, "alice-2", "new.txt", "written\n");
    for file in ["a.txt", "new.txt"] {
        let mut grown = f.read(file);
        grown.push_str("generated\n");
        fs::write(f.work().join(file), grown).unwrap();
    }
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args(["commit", "--mine", "--json", "--session"])
        .arg(format!("claude-code.{ALICE}"))
        .arg("--root")
        .arg(f.work())
        .args(["-m", "mixed", "a.txt", "new.txt"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let text = said(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("\"committed\""), "{text}");
    assert!(
        text.contains("\"claimed\":[\"a.txt\",\"new.txt\"]"),
        "{text}"
    );
    assert!(!f.status().contains("a.txt"), "{}", f.status());
    assert!(!f.status().contains("new.txt"), "{}", f.status());
}

impl Fixture {
    /// The end of a session's reply.
    fn stop(&self, session: &str) -> Run {
        self.hook(json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "Stop", "stop_hook_active": false,
        }))
    }
}

/// A `commit --mine` Bash call the host refused after LangSpan's pre-tool
/// hook (its own permission check) gets no post event. The end of that
/// session's reply, or of the session, closes the run, so another session's
/// `commit --mine` is not told two sessions are running it.
#[test]
fn a_refused_commit_mine_call_stops_counting_once_its_reply_or_session_ends() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    for (ender, call) in [("Stop", "bob-refused-1"), ("SessionEnd", "bob-refused-2")] {
        let command = f.commit_mine_command("Bob");
        let pre = f.bash(BOB, "PreToolUse", call, &command);
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let ended = if ender == "Stop" {
            f.stop(BOB)
        } else {
            let run = f.hook(json!({
                "session_id": BOB, "transcript_path": "/dev/null", "cwd": f.work(),
                "hook_event_name": "SessionEnd", "reason": "other",
            }));
            assert_eq!(run.coverage, "session_ended", "{run:?}");
            run
        };
        let file = format!("alice-{ender}.txt");
        f.write(ALICE, &format!("alice-write-{ender}"), &file, "Alice's\n");
        let (_, ran) = f.bash_call(
            ALICE,
            &format!("alice-commit-{ender}"),
            &f.commit_mine_command(ender),
        );
        let ran = ran.unwrap();
        assert!(
            ran.status.success(),
            "{ender}: {}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(f.head_files().contains(&file), "{}", f.head_files());
        assert!(
            ended
                .detail
                .contains("1 shell run(s) that got no result closed"),
            "{ender}: {ended:?}"
        );
    }
}

impl Fixture {
    /// `langspan commit --mine` run in the checkout without --state-dir, as
    /// an agent's shell would run it, with the default state directory
    /// somewhere else.
    fn commit_mine_default_state(&self) -> String {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["commit", "--mine", "-m", "default"])
            .current_dir(self.work())
            .env_remove("LANGSPAN_STATE_DIR")
            .env("XDG_STATE_HOME", self.base.join("default-state"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    }
}

/// From an agent's shell, `commit --mine` without --state-dir looks in the
/// default state directory. When the hooks were installed with another one,
/// the error names both and the command to run, not a missing session.
#[test]
fn commit_mine_in_the_wrong_state_directory_names_it_and_the_installed_one() {
    let f = Fixture::new();
    let default = f.base.join("default-state").join("langspan");
    let said = f.commit_mine_default_state();
    assert!(said.contains(&format!("'{}'", default.display())), "{said}");
    assert!(said.contains("pass the same --state-dir"), "{said}");

    let installed = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hooks", "install", "claude-code", "--workspace", "work"])
        .arg("--root")
        .arg(f.work())
        .arg("--state-dir")
        .arg(f.state())
        .arg("--apply")
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let command = f.commit_mine_command("Alice");
    let pre = f.bash(ALICE, "PreToolUse", "alice-2", &command);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    let said = f.commit_mine_default_state();
    assert!(said.contains(&format!("'{}'", default.display())), "{said}");
    assert!(
        said.contains(&format!(
            "uses the state directory '{}'",
            f.state().display()
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "langspan --state-dir '{}' commit --mine",
            f.state().display()
        )),
        "{said}"
    );
    assert!(f.head_files().contains("start"));
}

impl Fixture {
    /// An `Edit` whose pre-tool hook never ran (it timed out, or the hooks
    /// were installed mid-call): the journal records the write with its
    /// lines unknown.
    fn edit_unseen(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        let path = self.work().join(file);
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains(old), "{file} lacks {old:?}");
        fs::write(&path, content.replacen(old, new, 1)).unwrap();
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let post = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        }));
        assert!(post.coverage.starts_with("observed"), "{post:?}");
    }

    /// A `Read` of `file`, then an `Edit` of it: what a session does in
    /// turn with another one editing the same file.
    fn reread_and_edit(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        let read = self.hook(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Read", "tool_use_id": format!("{call}-read"),
            "tool_input": {"file_path": self.work().join(file)},
        }));
        assert!(!read.coverage.starts_with("denied"), "{read:?}");
        self.edit(session, call, file, old, new);
    }
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Forty numbered lines, `long.txt`, committed.
fn long_file(f: &Fixture) -> String {
    let content: String = (1..=40).map(|n| format!("line {n}\n")).collect();
    fs::write(f.work().join("long.txt"), &content).unwrap();
    git(&f.work(), &["add", "long.txt"]);
    git(&f.work(), &["commit", "-q", "-m", "long"]);
    content
}

#[test]
fn solo_edit_with_normalized_line_endings_commits_the_hosts_bytes() {
    let f = Fixture::new();
    let path = f.work().join("a.txt");
    fs::write(&path, "first\r\nsecond\r\n").unwrap();
    git(&f.work(), &["commit", "-qam", "CRLF fixture"]);
    let hook = |phase| {
        f.hook(json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": "a",
            "tool_input": {"file_path": path, "old_string": "first\nsecond", "new_string": "updated"},
        }))
    };
    assert_eq!(hook("PreToolUse").coverage, "admitted");
    let after = "updated\r\n";
    fs::write(&path, after).unwrap();
    assert_eq!(hook("PostToolUse").coverage, "observed");
    let output = f.commit_mine(ALICE, "normalized replacement");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), after);
    assert_eq!(f.status(), "");
}

#[test]
fn solo_multiline_insertion_preserves_crlf_in_the_committed_blob() {
    let f = Fixture::new();
    let path = f.work().join("a.txt");
    fs::write(&path, "first\r\nsecond\r\n").unwrap();
    git(&f.work(), &["commit", "-qam", "CRLF fixture"]);
    let hook = |phase| {
        f.hook(json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": "a",
            "tool_input": {"file_path": path, "old_string": "first", "new_string": "a\nb"},
        }))
    };
    assert_eq!(hook("PreToolUse").coverage, "admitted");
    let after = "a\r\nb\r\nsecond\r\n";
    fs::write(&path, after).unwrap();
    assert_eq!(hook("PostToolUse").coverage, "observed");
    let output = f.commit_mine(ALICE, "multiline insertion");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), after);
    assert_eq!(f.status(), "");
}

#[test]
fn solo_edit_commits_the_formatted_bytes_observed_by_the_post_hook() {
    let f = Fixture::new();
    let path = f.work().join("a.txt");
    fs::write(&path, "x=1\n").unwrap();
    git(&f.work(), &["commit", "-qam", "formatter fixture"]);
    let hook = |phase| {
        f.hook(json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": "a",
            "tool_input": {"file_path": path, "old_string": "x=1", "new_string": "x=2"},
        }))
    };
    assert_eq!(hook("PreToolUse").coverage, "admitted");
    fs::write(&path, "x=2\n").unwrap();
    fs::write(&path, "x = 2\n").unwrap();
    assert_eq!(hook("PostToolUse").coverage, "observed");
    let output = f.commit_mine(ALICE, "formatted replacement");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "x = 2\n");
    assert_eq!(f.status(), "");
}

#[test]
fn a_disjoint_edit_waits_then_commits_only_its_replacement() {
    let f = Fixture::new();
    let path = f.work().join("shared.txt");
    let edits = [
        (ALICE, "a", "line 2\n", "alice\n"),
        (BOB, "b", "line 18\n", "bob\n"),
    ];
    let hook = |phase, (session, call, old, new)| {
        f.hook(json!({
            "session_id": session, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": call,
            "tool_input": {"file_path": path, "old_string": old, "new_string": new},
        }))
    };
    let alice = numbered().replace(edits[0].2, edits[0].3);
    let both = alice.replace(edits[1].2, edits[1].3);
    assert_eq!(hook("PreToolUse", edits[0]).coverage, "admitted");
    std::thread::scope(|threads| {
        let bob = threads.spawn(|| hook("PreToolUse", edits[1]));
        let db = rusqlite::Connection::open(f.state().join("state.sqlite3")).unwrap();
        let until = Instant::now() + START_HANG;
        loop {
            let decision: Option<String> = db
                .query_row(
                    "SELECT max(json_extract(outcome_json, '$.type')) FROM receipts
                 WHERE json_extract(command_json, '$.op') = 'admit_tool'
                 AND json_extract(command_json, '$.session_id') = ?1",
                    [format!("claude-code.{BOB}")],
                    |row| row.get(0),
                )
                .unwrap();
            if let Some(decision) = decision {
                assert_eq!(
                    decision, "conflict",
                    "Bob reached admission while Alice held the file"
                );
                break;
            }
            assert!(
                !bob.is_finished() && Instant::now() < until,
                "Bob did not reach admission"
            );
            std::thread::yield_now();
        }
        fs::write(&path, &alice).unwrap();
        assert_eq!(hook("PostToolUse", edits[0]).coverage, "observed");
        let pre = bob.join().unwrap();
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        assert!(pre.detail.contains("after waiting"), "{pre:?}");
        assert_eq!(hook("PreToolUse", edits[1]).coverage, "admitted");
    });
    let current = f.read("shared.txt");
    fs::write(&path, current.replace(edits[1].2, edits[1].3)).unwrap();
    assert_eq!(f.read("shared.txt"), both);
    assert_eq!(hook("PostToolUse", edits[1]).coverage, "observed");
    for (session, expected) in [(ALICE, alice), (BOB, both)] {
        let output = f.commit_mine(session, session);
        assert!(output.status.success(), "{}", said(&output));
        assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), expected);
    }
    assert_eq!(f.status(), "");
}

#[test]
fn sessions_editing_one_file_in_turn_each_commit_their_own_hunks_past_shifted_lines() {
    let f = Fixture::new();
    let start = long_file(&f);
    let edit = |session, call, old, new| f.reread_and_edit(session, call, "long.txt", old, new);
    edit(ALICE, "a1", "line 30\n", "line 30, by Alice\n");
    edit(BOB, "b1", "line 25\n", "line 25, by Bob\n");
    edit(BOB, "b2", "line 5\n", "line 5\nBob 1\nBob 2\nBob 3\n");
    edit(ALICE, "a2", "line 2\n", "line 2\nAlice 1\nAlice 2\n");
    edit(BOB, "b3", "line 1\n", "Bob 0\nline 1\n");
    edit(ALICE, "a3", "line 36\n", "line 36, by Alice\n");
    edit(BOB, "b4", "line 38\n", "");
    let all = f.read("long.txt");

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains(&format!("long.txt (claude-code.{BOB})")),
        "{text}"
    );
    let alice = start
        .replace("line 30\n", "line 30, by Alice\n")
        .replace("line 2\n", "line 2\nAlice 1\nAlice 2\n")
        .replace("line 36\n", "line 36, by Alice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:long.txt"]), alice);
    assert_eq!(f.read("long.txt"), all);

    let output = f.commit_mine(BOB, "Bob");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:long.txt"]), all);
    assert_eq!(f.status(), "");
}

#[test]
fn a_file_is_not_left_as_another_sessions_when_some_hunks_are_this_sessions() {
    let f = Fixture::new();
    let start = long_file(&f);
    f.edit(ALICE, "a1", "long.txt", "line 30\n", "line 30, by Alice\n");
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5\nBob 1\nBob 2\n");
    f.reread_and_edit(ALICE, "a2", "long.txt", "line 2\n", "line 2\nAlice 1\n");
    f.edit_unseen(BOB, "b2", "long.txt", "line 20\n", "line 20, by Bob\n");
    let all = f.read("long.txt");

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(output.status.success(), "{text}");
    let alice = start
        .replace("line 30\n", "line 30, by Alice\n")
        .replace("line 2\n", "line 2\nAlice 1\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:long.txt"]), alice);
    assert_eq!(f.read("long.txt"), all);
    let left = git(&f.work(), &["diff", "-U0"]);
    assert!(!left.contains("Alice"), "{left}");
    assert!(
        text.contains(&format!("long.txt (claude-code.{BOB})")),
        "{text}"
    );
}

#[test]
fn whole_file_attribution_excludes_the_foreign_version_in_head() {
    let f = Fixture::new();
    f.edit(BOB, "bob", "a.txt", "alpha", "alpha\nby Bob");
    git(&f.work(), &["commit", "-qm", "Bob", "--", "a.txt"]);
    f.edit_unseen(ALICE, "alice", "a.txt", "alpha", "by Alice");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:a.txt"]),
        "by Alice\nby Bob\n"
    );
    assert_eq!(f.status(), "");
}

#[test]
fn whole_file_attribution_excludes_committed_lines_after_head_advances() {
    let f = Fixture::new();
    f.edit(BOB, "bob", "shared.txt", "line 2\n", "by Bob\n");
    git(&f.work(), &["commit", "-qm", "Bob", "--", "shared.txt"]);
    let updated = f.read("shared.txt").replace("line 9\n", "another commit\n");
    fs::write(f.work().join("shared.txt"), updated).unwrap();
    git(&f.work(), &["commit", "-qm", "later", "--", "shared.txt"]);
    f.edit_unseen(ALICE, "alice", "shared.txt", "line 19\n", "by Alice\n");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        f.read("shared.txt")
    );
    assert_eq!(f.status(), "");
}

#[test]
fn a_commit_all_is_not_held_for_a_live_peers_work_already_at_head() {
    let f = Fixture::new();
    f.edit(BOB, "bob", "a.txt", "alpha", "alpha\nby Bob");
    git(&f.work(), &["commit", "-qm", "Bob", "--", "a.txt"]);
    f.edit_unseen(ALICE, "alice", "a.txt", "alpha", "by Alice");
    let (run, ran) = f.bash_call(ALICE, "alice-commit", "git commit -qam Alice");
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    assert!(ran.unwrap().status.success());
    assert_eq!(
        git(&f.work(), &["show", "HEAD:a.txt"]),
        "by Alice\nby Bob\n"
    );
    assert_eq!(f.status(), "");
}

#[test]
fn a_hunk_another_sessions_unknown_write_could_share_is_refused_saying_why() {
    let f = Fixture::new();
    long_file(&f);
    f.edit(ALICE, "a1", "long.txt", "line 30\n", "line 30\nsame\n");
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5\nsame\n");
    let content = f.read("long.txt");
    let index = fs::read(f.work().join(".git/index")).unwrap();

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("nothing was committed"), "{text}");
    assert!(text.contains("long.txt (line"), "{text}");
    assert!(text.contains("not known"), "{text}");
    assert!(f.head_files().contains("long"));
    assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
    assert_eq!(f.read("long.txt"), content);
}

#[test]
fn a_file_only_another_session_changed_in_unknown_lines_is_left_as_its() {
    let f = Fixture::new();
    long_file(&f);
    f.edit(ALICE, "a1", "a.txt", "alpha", "alpha, by Alice");
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5, by Bob\n");
    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains(&format!("long.txt (claude-code.{BOB})")),
        "{text}"
    );
    assert_eq!(f.status(), " M long.txt\n");
}

/// Stage `content` as `file` in the shared index, the working tree as it is.
fn stage_version(f: &Fixture, file: &str, content: &str) {
    let staged = f.base.join("staged");
    fs::write(&staged, content).unwrap();
    let staged = staged.to_string_lossy().into_owned();
    let oid = git(&f.work(), &["hash-object", "-w", "--path", file, &staged]);
    let info = format!("100644,{},{file}", oid.trim());
    git(&f.work(), &["update-index", "--cacheinfo", &info]);
}

#[test]
fn a_plain_commit_of_only_another_sessions_staged_copy_of_this_sessions_line_is_held() {
    let f = Fixture::new();
    let start = long_file(&f);
    f.edit(ALICE, "a1", "long.txt", "line 30\n", "line 30\nsame\n");
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5\nsame\n");
    stage_version(&f, "long.txt", &start.replace("line 5\n", "line 5\nsame\n"));

    let run = f.bash(ALICE, "PreToolUse", "a2", "git commit -m 'Alice'");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    let reason = run.reason.unwrap();
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    assert!(reason.contains("long.txt"), "{reason}");
}

#[test]
fn a_line_this_session_committed_through_git_does_not_make_another_sessions_copy_its() {
    let f = Fixture::new();
    long_file(&f);
    f.edit(ALICE, "a1", "long.txt", "line 30\n", "line 30\nsame\n");
    git(&f.work(), &["commit", "-q", "-am", "Alice, through Git"]);
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5\nsame\n");
    let head = git(&f.work(), &["rev-parse", "HEAD"]);
    let content = f.read("long.txt");

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("nothing was committed"), "{text}");
    assert!(text.contains("long.txt (line 6)"), "{text}");
    assert!(text.contains("may already be committed"), "{text}");
    assert_eq!(git(&f.work(), &["rev-parse", "HEAD"]), head);
    assert_eq!(f.read("long.txt"), content);
}

#[test]
fn after_a_commit_through_git_this_sessions_new_hunks_are_still_its_own() {
    let f = Fixture::new();
    let start = long_file(&f);
    f.edit(ALICE, "a1", "long.txt", "line 30\n", "line 30\nAlice 1\n");
    git(&f.work(), &["commit", "-q", "-am", "Alice, through Git"]);
    f.reread_and_edit(ALICE, "a2", "long.txt", "line 10\n", "line 10, by Alice\n");
    f.edit_unseen(BOB, "b1", "long.txt", "line 5\n", "line 5, by Bob\n");

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(output.status.success(), "{text}");
    let alice = start
        .replace("line 30\n", "line 30\nAlice 1\n")
        .replace("line 10\n", "line 10, by Alice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:long.txt"]), alice);
    let left = git(&f.work(), &["diff", "-U0", "HEAD"]);
    assert!(
        left.contains("+line 5, by Bob") && !left.contains("Alice"),
        "{left}"
    );
}

impl Fixture {
    /// `langspan status --mine` as a session's Bash call would run it.
    fn status_mine_command(&self, json: bool) -> String {
        format!(
            "'{}' --state-dir '{}' status --mine{}",
            env!("CARGO_BIN_EXE_langspan"),
            self.state().display(),
            if json { " --json" } else { "" }
        )
    }

    /// `status --mine --json` through a whole Bash call of `session`: its
    /// session is found from the running call, as `commit --mine`'s is.
    fn status_mine(&self, session: &str, call: &str) -> Value {
        let (pre, ran) = self.bash_call(session, call, &self.status_mine_command(true));
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let ran = ran.unwrap();
        let text = said(&ran);
        assert!(ran.status.success(), "{text}");
        serde_json::from_slice(&ran.stdout).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// Everything the command could change: the index file, `git status`,
    /// and each file's content.
    fn snapshot(&self) -> (Vec<u8>, String, Vec<(String, String)>) {
        let mut files: Vec<(String, String)> = fs::read_dir(self.work())
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().unwrap().is_file())
            .map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (name.clone(), self.read(&name))
            })
            .collect();
        files.sort();
        (
            fs::read(self.work().join(".git/index")).unwrap(),
            self.status(),
            files,
        )
    }
}

#[test]
fn status_mine_lists_this_sessions_files_and_hunks_and_changes_nothing() {
    let f = Fixture::new();
    let alice = format!("claude-code.{ALICE}");
    let bob = format!("claude-code.{BOB}");
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    f.edit(BOB, "bob-2", "b.txt", "beta", "beta, by Bob");
    f.write(ALICE, "alice-3", "alice-new.txt", "one\ntwo\nthree\n");
    let shared = f
        .read("shared.txt")
        .replace("line 10\n", "line 10, by nobody\n");
    fs::write(f.work().join("shared.txt"), shared).unwrap();
    fs::write(f.work().join("stray.txt"), "nobody's\n").unwrap();
    git(&f.work(), &["add", "a.txt"]);
    let before = f.snapshot();

    let value = f.status_mine(ALICE, "alice-4");
    assert_eq!(f.snapshot(), before, "status --mine changed something");
    assert_eq!(value["session_id"], alice, "{value}");
    assert_eq!(value["truncated"], false, "{value}");
    assert_eq!(value["others"], 2, "{value}");
    let paths: Vec<&str> = value["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["a.txt", "alice-new.txt", "shared.txt"], "{value}");
    let file = |path: &str| {
        value["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == path)
            .unwrap()
            .clone()
    };
    assert_eq!(
        file("a.txt"),
        json!({
            "path": "a.txt", "owner": "mine", "staged": true, "whole": false,
            "hunks": [{"start_line": 1, "line_count": 1, "owner": "mine"}],
        })
    );
    assert_eq!(
        file("alice-new.txt"),
        json!({
            "path": "alice-new.txt", "owner": "mine", "staged": false, "whole": false,
            "hunks": [{"start_line": 1, "line_count": 3, "owner": "mine"}],
        })
    );
    assert_eq!(
        file("shared.txt"),
        json!({
            "path": "shared.txt", "owner": "mixed", "staged": false, "whole": false,
            "hunks": [
                {"start_line": 2, "line_count": 1, "owner": "mine"},
                {"start_line": 10, "line_count": 1, "owner": "none"},
                {"start_line": 18, "line_count": 1, "owner": "others", "sessions": [bob]},
            ],
        })
    );

    let (_, ran) = f.bash_call(ALICE, "alice-5", &f.status_mine_command(false));
    let text = said(&ran.unwrap());
    assert!(text.contains("shared.txt"), "{text}");
    assert!(
        text.contains(&format!("line 2 mine, line 10 no session's, line 18 {bob}")),
        "{text}"
    );
    assert!(text.contains("a.txt") && text.contains("staged"), "{text}");
    assert!(
        !text.contains("stray.txt") && !text.contains("b.txt"),
        "{text}"
    );
    assert_eq!(f.snapshot(), before, "status --mine changed something");

    let value = f.status_mine(BOB, "bob-3");
    let paths: Vec<&str> = value["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["b.txt", "shared.txt"], "{value}");

    let (_, ran) = f.bash_call(ALICE, "alice-6", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    let value = f.status_mine(ALICE, "alice-7");
    assert_eq!(value["files"], json!([]), "{value}");
    assert_eq!(value["others"], 2, "{value}");
    let (_, ran) = f.bash_call(ALICE, "alice-8", &f.status_mine_command(false));
    let text = said(&ran.unwrap());
    assert!(
        text.contains("Nothing of this session's is uncommitted"),
        "{text}"
    );
}

#[test]
fn status_mine_marks_a_file_unknown_where_commit_mine_would_refuse() {
    let f = Fixture::new();
    replace_alices_line(&f);
    let value = f.status_mine(ALICE, "alice-2");
    let files = value["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{value}");
    assert_eq!(files[0]["owner"], "unknown", "{value}");
    assert_eq!(files[0]["hunks"][0]["owner"], "unknown", "{value}");
    assert!(files[0]["hunks"][0]["reason"].is_string(), "{value}");
}

/// Alice changes line 2 and adds a line below it; Bob replaces her line 2.
fn replace_alices_line(f: &Fixture) {
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, Alice\nAlice\n",
    );
    f.reread_and_edit(
        BOB,
        "bob-1",
        "shared.txt",
        "line 2, Alice\n",
        "line 2, Bob\n",
    );
}

#[test]
fn each_writer_can_commit_its_own_lines_of_a_named_shared_file() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "shared.txt", "line 2\n", "authored\n");
    f.reread_and_edit(BOB, "bob-1", "shared.txt", "line 3\n", "reviewed\n");
    let both = numbered().replace("line 2\nline 3\n", "authored\nreviewed\n");
    for (session, expected) in [
        (BOB, numbered().replace("line 3\n", "reviewed\n")),
        (ALICE, both.clone()),
    ] {
        let command = format!("{} shared.txt", f.commit_mine_command("mine"));
        let (_, ran) = f.bash_call(session, "commit", &command);
        let output = ran.unwrap();
        assert!(output.status.success(), "{}", said(&output));
        assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), expected);
        assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
        assert_eq!(f.read("shared.txt"), both);
    }
    assert_eq!(f.status(), "");
}

#[test]
fn a_refused_review_fix_reaches_the_other_writer_at_its_next_prompt() {
    let f = Fixture::new();
    replace_alices_line(&f);
    let before = f.snapshot();
    let output = f.commit_mine(BOB, "review fix");
    let text = said(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.snapshot(), before);
    let next = f.hook(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "UserPromptSubmit",
        "transcript_path": "/dev/null", "prompt": "continue",
    }));
    let context = next.context.unwrap_or_default();
    for (notice, peer) in [(&text, ALICE), (&context, BOB)] {
        assert!(
            notice.contains(peer) && notice.contains("shared.txt") && notice.contains("lines 2-3"),
            "{notice}"
        );
        assert!(
            notice.contains(&format!("langspan adopt -- claude-code.{peer}")),
            "{notice}"
        );
    }
    f.end(BOB);
    let command = format!(
        "'{}' --state-dir '{}' adopt -- claude-code.{BOB}",
        env!("CARGO_BIN_EXE_langspan"),
        f.state().display()
    );
    let (_, adopted) = f.bash_call(ALICE, "adopt", &command);
    let adopted = adopted.unwrap();
    assert!(adopted.status.success(), "{}", said(&adopted));
    let committed = f.commit_mine(ALICE, "finish review fix");
    assert!(committed.status.success(), "{}", said(&committed));
    let expected = numbered().replace("line 2\n", "line 2, Bob\nAlice\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), expected);
    assert_eq!(f.status(), "");
}

#[test]
fn a_failing_git_hook_keeps_the_uncommitted_overlap_in_the_error() {
    let f = Fixture::new();
    replace_alices_line(&f);
    f.edit(BOB, "review-other", "a.txt", "alpha", "reviewed alpha");
    f.hooks(&[("pre-commit", "exit 1")]);
    let before = f.snapshot();
    let output = f.commit_mine(BOB, "review");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    for expected in [
        "pre-commit",
        "shared.txt (lines 2-3)",
        "langspan adopt",
        ALICE,
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.snapshot(), before);
}

#[test]
fn status_mine_counts_another_sessions_lines_in_an_unknown_hunk() {
    let f = Fixture::new();
    replace_alices_line(&f);
    let value = f.status_mine(ALICE, "alice-2");
    assert_eq!(value["files"][0]["owner"], "unknown", "{value}");
    assert_eq!(value["others"], 1, "{value}");
    let (_, ran) = f.bash_call(ALICE, "alice-3", &f.status_mine_command(false));
    let text = said(&ran.unwrap());
    assert!(
        text.contains("1 changed file(s) hold other sessions' lines."),
        "{text}"
    );
}

#[test]
fn status_mine_without_a_running_call_names_the_state_directory() {
    let f = Fixture::new();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args(["status", "--mine", "--root"])
        .arg(f.work())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains(&format!("'{}'", f.state().display())),
        "{text}"
    );
    assert!(text.contains("--session ID"), "{text}");

    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args(["status", "--mine", "--json", "--session"])
        .arg(format!("claude-code.{ALICE}"))
        .arg("--root")
        .arg(f.work())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", said(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["files"][0]["path"], "a.txt", "{value}");
}

#[tokio::test]
async fn the_mcp_tool_lists_the_sessions_own_changes() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let before = f.snapshot();
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.env("LANGSPAN_AUTOSTART", "off");
    command
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.state())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let request = CallToolRequestParams::new("langspan_my_changes").with_arguments(
        json!({
            "request_id": "alice-mine-1", "workspace_id": "work",
            "session_id": format!("claude-code.{ALICE}"),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let value = result.structured_content.unwrap();
    assert_eq!(value["files"][0]["path"], "a.txt", "{value}");
    assert_eq!(value["files"][0]["owner"], "mine", "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 1, "{value}");
    assert_eq!(value["others"], 1, "{value}");
    client.cancel().await.unwrap();
    assert_eq!(f.snapshot(), before);
}

const LIST: &str = "# Done\n- one\n- two\n- three\n";

/// `list.md`, committed.
fn list_file(f: &Fixture) {
    fs::write(f.work().join("list.md"), LIST).unwrap();
    git(&f.work(), &["add", "list.md"]);
    git(&f.work(), &["commit", "-q", "-m", "list"]);
}

fn entry_of(session: &str) -> String {
    let name = if session == ALICE { "Alice" } else { "Bob" };
    format!("- {name}'s entry\n")
}

/// Each of `sessions` in turn adds its entry directly below the one before:
/// Git's diff joins them into one hunk.
fn add_adjacent_entries(f: &Fixture, sessions: &[&str]) {
    let mut above = "- two\n".to_owned();
    for (n, session) in sessions.iter().enumerate() {
        let entry = entry_of(session);
        f.reread_and_edit(
            session,
            &format!("entry-{n}"),
            "list.md",
            &above,
            &format!("{above}{entry}"),
        );
        above = entry;
    }
}

/// `LIST` with `entries` below "- two".
fn list_with(entries: &[&str]) -> String {
    let added: String = entries.iter().map(|s| entry_of(s)).collect();
    LIST.replace("- two\n", &format!("- two\n{added}"))
}

#[test]
fn two_sessions_adding_adjacent_lines_to_one_list_each_commit_only_their_own_in_either_order() {
    for order in [[ALICE, BOB], [BOB, ALICE]] {
        let f = Fixture::new();
        list_file(&f);
        add_adjacent_entries(&f, &order);
        let all = f.read("list.md");
        assert_eq!(all, list_with(&order));
        let one_hunk = git(&f.work(), &["diff", "-U0"]);
        assert_eq!(one_hunk.matches("@@ -").count(), 1, "{one_hunk}");

        let output = f.commit_mine(ALICE, "Alice");
        let text = said(&output);
        assert!(output.status.success(), "{order:?}: {text}");
        assert!(
            text.contains(&format!("list.md (claude-code.{BOB})")),
            "{text}"
        );
        assert_eq!(
            git(&f.work(), &["show", "HEAD:list.md"]),
            list_with(&[ALICE]),
            "{order:?}"
        );
        assert_eq!(f.read("list.md"), all);
        assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
        let left = git(&f.work(), &["diff", "-U0"]);
        assert!(left.contains("+- Bob's entry"), "{left}");
        assert!(!left.contains("Alice"), "{left}");

        let output = f.commit_mine(BOB, "Bob");
        assert!(output.status.success(), "{order:?}: {}", said(&output));
        assert_eq!(git(&f.work(), &["show", "HEAD:list.md"]), all);
        assert_eq!(f.status(), "");
    }
}

#[test]
fn this_sessions_lines_on_both_sides_of_anothers_are_committed_together() {
    let f = Fixture::new();
    list_file(&f);
    add_adjacent_entries(&f, &[ALICE, BOB]);
    f.reread_and_edit(
        ALICE,
        "entry-2",
        "list.md",
        "- Bob's entry\n",
        "- Bob's entry\n- Alice's second\n",
    );
    let all = f.read("list.md");

    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:list.md"]),
        LIST.replace("- two\n", "- two\n- Alice's entry\n- Alice's second\n")
    );
    assert_eq!(f.read("list.md"), all);
    assert_eq!(git(&f.work(), &["diff", "--cached"]), "");

    let status = f.status_mine(BOB, "bob-status");
    let hunks = &status["files"][0]["hunks"];
    assert_eq!(status["files"][0]["owner"], "mine", "{status}");
    assert_eq!(hunks.as_array().unwrap().len(), 1, "{status}");

    let output = f.commit_mine(BOB, "Bob");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:list.md"]), all);
    assert_eq!(f.status(), "");
}

#[test]
fn status_mine_lists_each_sessions_part_of_a_hunk_as_its_own() {
    let f = Fixture::new();
    list_file(&f);
    add_adjacent_entries(&f, &[BOB, ALICE]);
    let status = f.status_mine(ALICE, "alice-status");
    let file = &status["files"][0];
    assert_eq!(file["owner"], "mixed", "{status}");
    let hunks: Vec<(u64, u64, &str)> = file["hunks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            (
                h["start_line"].as_u64().unwrap(),
                h["line_count"].as_u64().unwrap(),
                h["owner"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(hunks, [(4, 1, "others"), (5, 1, "mine")], "{status}");
}

#[test]
fn a_line_that_replaced_another_sessions_line_next_to_its_own_is_refused_saying_so() {
    for (first, second) in [(BOB, ALICE), (ALICE, BOB)] {
        let f = Fixture::new();
        f.edit(
            first,
            "first-1",
            "shared.txt",
            "line 10\n",
            "line 10, first\n",
        );
        f.reread_and_edit(
            second,
            "second-1",
            "shared.txt",
            "line 10, first\nline 11\n",
            "line 10, second\nline 11, second\n",
        );
        let content = f.read("shared.txt");
        let index = fs::read(f.work().join(".git/index")).unwrap();

        for session in [ALICE, BOB] {
            let output = f.commit_mine(session, "mine");
            let text = said(&output);
            assert!(!output.status.success(), "{first} then {second}: {text}");
            assert!(text.contains("nothing was committed"), "{text}");
            assert!(text.contains("shared.txt (lines 10-11)"), "{text}");
            assert!(
                text.contains("replaced another session's"),
                "{first} then {second}, committing {session}: {text}"
            );
        }
        assert!(f.head_files().contains("start"));
        assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
        assert_eq!(f.read("shared.txt"), content);
    }
}

/// The three lines one session changes and the other deletes one of, with
/// lines around them that no session touches.
const ABC: &str = "A\nB\nC\n";

/// Where in `abc.txt` the three lines are: the whole file, its start, its
/// end, and its middle.
fn around_abc() -> [(&'static str, &'static str); 4] {
    [
        ("", ""),
        ("", "keep 1\nkeep 2\n"),
        ("keep 1\nkeep 2\n", ""),
        ("keep 1\n", "keep 2\n"),
    ]
}

#[test]
fn a_replaced_line_that_could_pair_with_either_of_two_removed_runs_is_refused_not_moved() {
    for (first, second) in [(ALICE, BOB), (BOB, ALICE)] {
        for (before, after) in around_abc() {
            let f = Fixture::new();
            let start = format!("{before}{ABC}{after}");
            fs::write(f.work().join("abc.txt"), &start).unwrap();
            git(&f.work(), &["add", "abc.txt"]);
            git(&f.work(), &["commit", "-q", "-m", "abc"]);
            f.reread_and_edit(first, "first-1", "abc.txt", ABC, "B\nX\n");
            f.reread_and_edit(second, "second-1", "abc.txt", "B\nX\n", "X\n");
            let content = f.read("abc.txt");
            assert_eq!(content, format!("{before}X\n{after}"));
            let one_hunk = git(&f.work(), &["diff", "-U0"]);
            assert_eq!(one_hunk.matches("@@ -").count(), 1, "{one_hunk}");
            let index = fs::read(f.work().join(".git/index")).unwrap();
            let head = git(&f.work(), &["rev-parse", "HEAD"]);

            for session in [first, second] {
                let output = f.commit_mine(session, "mine");
                let text = said(&output);
                let case = format!("{first} first, {before:?}/{after:?}, committing {session}");
                assert!(!output.status.success(), "{case}: {text}");
                assert!(text.contains("nothing was committed"), "{case}: {text}");
                assert!(text.contains("more than one order"), "{case}: {text}");
            }
            assert_eq!(git(&f.work(), &["rev-parse", "HEAD"]), head);
            assert_eq!(git(&f.work(), &["show", "HEAD:abc.txt"]), start);
            assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
            assert_eq!(f.read("abc.txt"), content);
        }
    }
}

#[test]
fn a_replaced_line_with_one_removed_run_of_its_session_is_still_split_in_place() {
    for (first, second) in [(ALICE, BOB), (BOB, ALICE)] {
        for (before, after) in around_abc() {
            let f = Fixture::new();
            let start = format!("{before}{ABC}{after}");
            fs::write(f.work().join("abc.txt"), &start).unwrap();
            git(&f.work(), &["add", "abc.txt"]);
            git(&f.work(), &["commit", "-q", "-m", "abc"]);
            f.reread_and_edit(first, "first-1", "abc.txt", "C\n", "X\n");
            f.reread_and_edit(second, "second-1", "abc.txt", "B\nX\n", "X\n");
            let content = f.read("abc.txt");
            let case = format!("{first} first, {before:?}/{after:?}");

            let output = f.commit_mine(first, "first");
            assert!(output.status.success(), "{case}: {}", said(&output));
            assert_eq!(
                git(&f.work(), &["show", "HEAD:abc.txt"]),
                format!("{before}A\nB\nX\n{after}"),
                "{case}"
            );
            assert_eq!(f.read("abc.txt"), content);
            assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
        }
    }
}

#[test]
fn a_hunk_with_a_line_no_session_wrote_next_to_another_sessions_is_still_refused() {
    let f = Fixture::new();
    list_file(&f);
    add_adjacent_entries(&f, &[ALICE, BOB]);
    let content = f
        .read("list.md")
        .replace("- Bob's entry\n", "- Bob's entry\n- by hand\n");
    fs::write(f.work().join("list.md"), &content).unwrap();

    let output = f.commit_mine(ALICE, "Alice");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains("part by another session or by none"),
        "{text}"
    );
    assert!(f.head_files().contains("list"));
    assert_eq!(f.read("list.md"), content);
}

const CODEX: &str = "00000000-0000-4000-8000-000000000001";
const CURSOR: &str = "00000000-0000-4000-8000-0000000000c1";

/// A host's run of the hook: its coverage, its detail and, for a deny, the
/// reason in the host's own field.
#[derive(Debug)]
struct HostRun {
    coverage: String,
    detail: String,
    reason: Option<String>,
}

impl Fixture {
    /// The hook as `vendor`'s configuration runs it, with `event`.
    fn host(&self, vendor: &str, event: &Value) -> HostRun {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", vendor, "--state-dir"])
            .arg(self.state())
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .args(["--budget-ms", "4000"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        let reason = [
            &reply["hookSpecificOutput"]["permissionDecisionReason"],
            &reply["agent_message"],
        ]
        .into_iter()
        .find_map(|field| field.as_str().map(str::to_owned));
        HostRun {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            reason,
        }
    }

    /// Run `command` in the checkout as a host's shell tool would, between
    /// the host's pre and post events, which `event(pre)` builds.
    fn host_shell(&self, vendor: &str, event: impl Fn(bool) -> Value, command: &str) -> Output {
        let pre = self.host(vendor, &event(true));
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let output = Process::new("/bin/sh")
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-c", command])
            .current_dir(self.work())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let post = self.host(vendor, &event(false));
        assert!(!post.coverage.starts_with("denied"), "{post:?}");
        output
    }

    /// `commit --mine --json`, as an agent's shell runs it: no --session.
    fn commit_mine_json(&self, message: &str) -> String {
        format!("{} --json", self.commit_mine_command(message))
    }

    /// A Codex `apply_patch` replacing line `old` of shared.txt with `new`.
    fn codex_patch(&self, call: &str, old: &str, new: &str) {
        let patch = format!(
            "*** Begin Patch\n*** Update File: shared.txt\n@@\n-{old}\n+{new}\n*** End Patch"
        );
        let event = |phase: &str| {
            let mut event = json!({
                "session_id": CODEX, "turn_id": "turn-1", "transcript_path": null,
                "cwd": self.work(), "hook_event_name": phase, "model": "example-model",
                "permission_mode": "default", "tool_name": "apply_patch",
                "tool_use_id": call, "tool_input": {"command": patch},
            });
            if phase == "PostToolUse" {
                event["tool_response"] =
                    json!("Success. Updated the following files:\nM shared.txt\n");
            }
            event
        };
        let pre = self.host("codex", &event("PreToolUse"));
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        let content = self.read("shared.txt");
        let replaced = content.replacen(&format!("{old}\n"), &format!("{new}\n"), 1);
        assert_ne!(content, replaced, "shared.txt lacks {old:?}");
        fs::write(self.work().join("shared.txt"), replaced).unwrap();
        let post = self.host("codex", &event("PostToolUse"));
        assert_eq!(post.coverage, "observed", "{post:?}");
    }

    /// A Codex shell call (`exec_command`, whose hook events say `Bash`).
    fn codex_shell(&self, call: &str, command: &str) -> Output {
        let event = |pre: bool| {
            json!({
                "session_id": CODEX, "turn_id": "turn-1", "transcript_path": null,
                "cwd": self.work(),
                "hook_event_name": if pre { "PreToolUse" } else { "PostToolUse" },
                "model": "example-model", "permission_mode": "default",
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command},
            })
        };
        self.host_shell("codex", event, command)
    }
}

/// shared.txt with line 18 changed by `by_18`, and with line 2 changed by
/// `by_2` as well.
fn line_2_and_18(by_2: &str, by_18: &str) -> (String, String) {
    let only_18 = numbered().replace("line 18\n", &format!("line 18, by {by_18}\n"));
    let both = only_18.replace("line 2\n", &format!("line 2, by {by_2}\n"));
    (only_18, both)
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Acceptance: a Codex session runs `langspan commit --mine -m "x"` in its
/// shell and commits only its hunks in a file both sessions changed; the
/// other session's hunk is still in the working tree and not staged.
#[test]
fn a_codex_shell_commit_mine_commits_only_its_hunk_of_a_file_both_changed() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.codex_patch("codex-1", "line 18", "line 18, by Codex");
    let (only_codex, both) = line_2_and_18("Alice", "Codex");
    assert_eq!(f.read("shared.txt"), both);

    let ran = f.codex_shell("codex-2", &f.commit_mine_json("x"));
    assert!(ran.status.success(), "{}", said(&ran));
    let report: Value = serde_json::from_str(&stdout_of(&ran)).unwrap();
    assert_eq!(report["result"], "committed", "{report}");
    assert_eq!(report["session_id"], format!("codex.{CODEX}"), "{report}");
    assert_eq!(report["paths"], json!(["shared.txt"]), "{report}");
    assert_eq!(
        report["left"],
        json!([{"path": "shared.txt", "sessions": [format!("claude-code.{ALICE}")]}]),
        "{report}"
    );
    assert_eq!(report["refused"], json!([]), "{report}");
    assert_eq!(report["moved"], false, "{report}");

    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), only_codex);
    assert_eq!(git(&f.work(), &["log", "-1", "--format=%s"]), "x\n");
    assert_eq!(f.read("shared.txt"), both);
    assert_eq!(f.status(), " M shared.txt\n");
    assert_eq!(git(&f.work(), &["diff", "--cached"]), "");
    let left = git(&f.work(), &["diff", "-U0"]);
    assert!(left.contains("+line 2, by Alice"), "{left}");
    assert!(!left.contains("Codex"), "{left}");
}

/// The text output lists what was left and points to `status --mine` for
/// the lines still uncommitted.
#[test]
fn commit_mine_text_lists_what_was_left_and_points_to_status_mine() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.codex_patch("codex-1", "line 18", "line 18, by Codex");
    let ran = f.codex_shell("codex-2", &f.commit_mine_command("x"));
    let stdout = stdout_of(&ran);
    assert!(ran.status.success(), "{}", said(&ran));
    assert!(
        stdout.contains(&format!(
            "Left as they are, uncommitted: shared.txt (claude-code.{ALICE})"
        )),
        "{stdout}"
    );
    assert!(stdout.contains("langspan status --mine"), "{stdout}");
}

impl Fixture {
    /// A Cursor event of `tool` with `input`.
    fn cursor_event(&self, phase: &str, tool: &str, call: &str, input: Value) -> Value {
        json!({
            "conversation_id": CURSOR, "generation_id": "00000000-0000-4000-8000-0000000000e1",
            "model": "default", "session_id": CURSOR, "hook_event_name": phase,
            "cursor_version": "1.7.2", "workspace_roots": [self.work()],
            "user_email": null, "transcript_path": null, "tool_name": tool,
            "tool_input": input, "tool_use_id": call, "cwd": self.work(),
        })
    }

    /// A Cursor `Write` of `file` with `content`.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn cursor_write(&self, call: &str, file: &str, content: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        if path.is_file() {
            let read = self.host(
                "cursor",
                &self.cursor_event(
                    "postToolUse",
                    "Read",
                    &format!("{call}-read"),
                    json!({"file_path": path}),
                ),
            );
            assert_eq!(read.coverage, "read_recorded", "{read:?}");
        }
        let pre = self.host(
            "cursor",
            &self.cursor_event("preToolUse", "Write", call, input.clone()),
        );
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        fs::write(&path, content).unwrap();
        let post = self.host(
            "cursor",
            &self.cursor_event("postToolUse", "Write", call, input),
        );
        assert_eq!(post.coverage, "observed", "{post:?}");
    }

    /// A Cursor `Shell` call of `command`.
    fn cursor_shell(&self, call: &str, command: &str) -> Output {
        let event = |pre: bool| {
            let input = json!({"command": command, "cwd": self.work()});
            if pre {
                return self.cursor_event("preToolUse", "Shell", call, input);
            }
            let mut event = self.cursor_event("postToolUse", "Shell", call, input);
            event["tool_output"] = json!("{\"output\":\"\",\"exitCode\":0}");
            event["duration"] = json!(20);
            event
        };
        self.host_shell("cursor", event, command)
    }
}

/// Acceptance: a Cursor MCP call to `langspan_commit_mine` returns the same
/// result fields as the CLI `--json`, here the CLI from a Cursor `Shell`
/// call that names no session.
#[tokio::test]
async fn a_cursor_mcp_commit_mine_returns_the_cli_json_fields() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    let (only_cursor, both) = line_2_and_18("Alice", "Cursor");
    let mut read = f.cursor_event(
        "postToolUse",
        "Read",
        "cursor-0",
        json!({"file_path": f.work().join("shared.txt")}),
    );
    read["tool_output"] = json!("{}");
    assert_eq!(f.host("cursor", &read).coverage, "read_recorded");
    f.cursor_write("cursor-1", "shared.txt", &both);
    f.cursor_write("cursor-2", "cursor-1.txt", "Cursor's first\n");

    let ran = f.cursor_shell("cursor-3", &f.commit_mine_json("Cursor: first"));
    assert!(ran.status.success(), "{}", said(&ran));
    let cli: Value = serde_json::from_str(&stdout_of(&ran)).unwrap();
    assert_eq!(cli["result"], "committed", "{cli}");
    assert_eq!(cli["session_id"], format!("cursor.{CURSOR}"), "{cli}");
    assert_eq!(cli["paths"], json!(["shared.txt", "cursor-1.txt"]), "{cli}");
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), only_cursor);

    f.cursor_write("cursor-4", "cursor-2.txt", "Cursor's second\n");
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.state())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let request = CallToolRequestParams::new("langspan_commit_mine").with_arguments(
        json!({
            "request_id": "cursor-commit-1", "workspace_id": "work",
            "session_id": format!("cursor.{CURSOR}"), "message": "Cursor: second",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let result = tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    client.cancel().await.unwrap();
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let mcp = result.structured_content.unwrap();
    assert_eq!(mcp["result"], "committed", "{mcp}");
    assert_eq!(mcp["paths"], json!(["cursor-2.txt"]), "{mcp}");

    let cli = cli.as_object().unwrap();
    let mcp = mcp.as_object().unwrap();
    for (key, value) in cli {
        let other = &mcp[key];
        assert_eq!(
            std::mem::discriminant(value),
            std::mem::discriminant(other),
            "{key}: CLI {value}, MCP {other}"
        );
    }
    let extra: Vec<&String> = mcp.keys().filter(|key| !cli.contains_key(*key)).collect();
    assert_eq!(extra, ["exit_code", "request_id"]);
    for key in ["session_id", "left", "refused", "moved"] {
        assert_eq!(cli[key], mcp[key], "{key}");
    }
    assert_eq!(mcp["exit_code"], 0);
    assert_eq!(f.status(), " M shared.txt\n");
}

/// Acceptance: a failing owner hook commits nothing, and the reply says
/// which hook refused.
#[test]
fn each_failing_commit_hook_is_named_and_nothing_is_committed() {
    for hook in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        let f = Fixture::new();
        f.hooks(&[(hook, "echo 'hook said no' >&2; exit 1")]);
        f.edit(
            ALICE,
            "alice-1",
            "shared.txt",
            "line 2\n",
            "line 2, by Alice\n",
        );
        f.codex_patch("codex-1", "line 18", "line 18, by Codex");
        let index = fs::read(f.work().join(".git/index")).unwrap();
        let ran = f.codex_shell("codex-2", &f.commit_mine_command("x"));
        assert!(!ran.status.success(), "{hook}");
        let text = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert!(
            text.contains(&format!("the {hook} hook refused the commit")),
            "{hook}: {text}"
        );
        assert!(text.contains("nothing was committed"), "{hook}: {text}");
        assert!(text.contains("hook said no"), "{hook}: {text}");
        assert_eq!(f.subjects(), "start\n", "{hook}");
        assert_eq!(
            fs::read(f.work().join(".git/index")).unwrap(),
            index,
            "{hook}"
        );
        assert_eq!(f.status(), " M shared.txt\n", "{hook}");
    }
}

impl Fixture {
    /// A directory holding a `git` that answers `git hook` as Git before
    /// 2.36 does, logging each such call to `old-git.log`, and passes
    /// everything else to the real Git.
    fn old_git(&self) -> PathBuf {
        let real = std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join("git"))
                    .find(|git| git.is_file())
            })
            .expect("git on PATH");
        let dir = self.base.join("old-git");
        fs::create_dir_all(&dir).unwrap();
        let log = self.base.join("old-git.log");
        let script = format!(
            r#"#!/bin/sh
skip=
for arg in "$@"; do
  if [ -n "$skip" ]; then skip=; continue; fi
  case "$arg" in
    -C|-c) skip=1 ;;
    -*) ;;
    hook) echo "$*" >> '{log}'
          echo "git: 'hook' is not a git command. See 'git --help'." >&2
          exit 1 ;;
    *) break ;;
  esac
done
exec '{real}' "$@"
"#,
            log = log.display(),
            real = real.display()
        );
        let shim = dir.join("git");
        support::write_executable(&shim, script);
        dir
    }

    /// `commit --mine` for `session` with `first` ahead of PATH.
    fn commit_mine_with_path(&self, session: &str, message: &str, first: &Path) -> Output {
        let path = std::env::join_paths(
            std::iter::once(first.to_path_buf())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("PATH", path)
            .arg("--state-dir")
            .arg(self.state())
            .args([
                "commit",
                "--mine",
                "--session",
                &format!("claude-code.{session}"),
            ])
            .arg("--root")
            .arg(self.work())
            .args(["-m", message])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
    }

    /// Install `hooks` in the Git directory's own `hooks`.
    fn git_dir_hooks(&self, hooks: &[(&str, &str)]) {
        let dir = self.work().join(".git/hooks");
        fs::create_dir_all(&dir).unwrap();
        for (name, body) in hooks {
            let path = dir.join(name);
            support::write_executable(&path, format!("#!/bin/sh\nset -e\n{body}\n"));
        }
    }
}

/// Acceptance: the Git hook fallback for Git before 2.36. With no `git hook
/// run`, the hooks run from the Git directory's `hooks` or from
/// `core.hooksPath`, with the private index and the message file, and a
/// refusal there commits nothing.
#[test]
fn without_git_hook_run_the_owners_hooks_run_from_the_hooks_directory() {
    for configured in [false, true] {
        let f = Fixture::new();
        let seen = f.base.join("seen");
        let pre_commit = format!(
            "test -n \"$GIT_INDEX_FILE\"\ngit show :shared.txt | grep -c 'by Alice' > '{}'",
            seen.display()
        );
        let hooks = [
            ("pre-commit", pre_commit.as_str()),
            (
                "prepare-commit-msg",
                "test \"$2\" = message\nprintf 'prepared\\n' >> \"$1\"",
            ),
            (
                "commit-msg",
                "printf '\\nChecked-by: commit-msg\\n' >> \"$1\"",
            ),
        ];
        if configured {
            f.hooks(&hooks);
        } else {
            f.git_dir_hooks(&hooks);
        }
        f.edit(
            ALICE,
            "alice-1",
            "shared.txt",
            "line 2\n",
            "line 2, by Alice\n",
        );
        f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");

        let output = f.commit_mine_with_path(ALICE, "Alice", &f.old_git());
        let case = format!("core.hooksPath set: {configured}");
        assert!(output.status.success(), "{case}: {}", said(&output));
        let log = fs::read_to_string(f.base.join("old-git.log")).unwrap_or_default();
        assert!(
            log.contains("hook run"),
            "{case}: no git hook call: {log:?}"
        );
        assert_eq!(fs::read_to_string(&seen).unwrap(), "1\n", "{case}");
        assert_eq!(
            git(&f.work(), &["log", "-1", "--format=%B"]),
            "Alice\nprepared\n\nChecked-by: commit-msg\n\n",
            "{case}"
        );
        assert_eq!(
            git(&f.work(), &["show", "HEAD:shared.txt"]),
            numbered().replace("line 2\n", "line 2, by Alice\n"),
            "{case}"
        );
        assert_eq!(f.status(), " M shared.txt\n", "{case}");
    }

    let f = Fixture::new();
    f.git_dir_hooks(&[("pre-commit", "echo 'old hook said no' >&2\nexit 1")]);
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let output = f.commit_mine_with_path(ALICE, "Alice", &f.old_git());
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains("the pre-commit hook refused the commit"),
        "{text}"
    );
    assert!(text.contains("old hook said no"), "{text}");
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.status(), " M a.txt\n");
}

/// A formatter one session runs over a file both changed reflows both
/// sessions' lines. Each reformatted line stays with the session that wrote
/// it: `commit --mine` commits the runner's own reformatted hunk and leaves
/// the other session's, reformatted, unstaged.
#[test]
fn a_formatter_reflowing_both_sessions_lines_in_one_file_commits_only_the_runners() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 2\n",
        "fn alice(a,b) {}\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "fn bob(c,d) {}\n");
    let scratch = f.base.join("formatted");
    let command = format!(
        "sed 's/,\\([^ ]\\)/, \\1/g' shared.txt > '{0}' && cat '{0}' > shared.txt",
        scratch.display()
    );
    let (_, ran) = f.bash_call(ALICE, "alice-2", &command);
    assert!(ran.unwrap().status.success());
    let formatted = f.read("shared.txt");
    assert!(
        formatted.contains("fn alice(a, b) {}\nline 3"),
        "{formatted}"
    );
    assert!(
        formatted.contains("fn bob(c, d) {}\nline 19"),
        "{formatted}"
    );

    let output = f.commit_mine(ALICE, "Alice: formatted");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        numbered().replace("line 2\n", "fn alice(a, b) {}\n")
    );
    assert_eq!(f.read("shared.txt"), formatted);
    assert_eq!(f.status(), " M shared.txt\n");
    let left = git(&f.work(), &["diff", "-U0"]);
    assert!(left.contains("+fn bob(c, d) {}"), "{left}");
    assert!(!left.contains("alice"), "{left}");

    let output = f.commit_mine(BOB, "Bob: formatted");
    assert!(output.status.success(), "{}", said(&output));
    assert!(
        stdout_of(&output).starts_with("Committed this session's changes of 1 file(s)"),
        "{}",
        said(&output)
    );
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), formatted);
    assert_eq!(f.status(), "");
}

/// A formatter that joins one session's line with another's makes a line
/// both wrote (issue #689). Each session's `commit --mine` takes its own
/// part: the first to commit takes the joined line with the line it
/// replaced, and the other's commit then takes the rest. Neither is left
/// with lines no one wrote.
#[test]
fn a_formatter_joining_two_sessions_lines_into_one_keeps_the_line_with_both() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "shared.txt", "line 10\n", "alice(a,\n");
    f.edit(BOB, "bob-1", "shared.txt", "line 11\n", "b) // Bob\n");
    let command = "sed -e ':a' -e '/,$/N; s/,\\n/, /; ta' shared.txt > joined.tmp && cat joined.tmp > shared.txt && rm joined.tmp";
    let (_, ran) = f.bash_call(ALICE, "alice-2", command);
    assert!(ran.unwrap().status.success());
    let joined = f.read("shared.txt");
    assert!(
        joined.contains("line 9\nalice(a, b) // Bob\nline 12"),
        "{joined}"
    );

    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert_eq!(
        committed,
        numbered().replace("line 10\n", "alice(a, b) // Bob\n"),
        "{committed}"
    );
    assert_eq!(f.read("shared.txt"), joined);
    let left = git(&f.work(), &["diff", "-U0"]);
    let changed: Vec<&str> = left
        .lines()
        .filter(|line| {
            line.starts_with(['+', '-']) && !line.starts_with("+++") && !line.starts_with("---")
        })
        .collect();
    assert_eq!(changed, ["-line 11"], "{left}");

    let output = f.commit_mine(BOB, "Bob");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(git(&f.work(), &["show", "HEAD:shared.txt"]), joined);
    assert_eq!(f.subjects(), "Bob\nAlice\nstart\n");
    assert_eq!(f.status(), "");
}

impl Fixture {
    /// Commit `files`, each twenty numbered lines, so that a session's later
    /// edit of one is an uncommitted change.
    fn commit_files(&self, files: &[&str]) {
        for file in files {
            let path = self.work().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, numbered()).unwrap();
        }
        git(&self.work(), &["add", "--", "."]);
        git(&self.work(), &["commit", "-q", "-m", "files"]);
    }

    /// A Claude Code hook run with `budget_ms` as its budget.
    fn hook_with_budget(&self, event: Value, budget_ms: u64) -> Run {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.state())
            .args(["--workspace", "work", "--root"])
            .arg(self.work())
            .args(["--budget-ms", &budget_ms.to_string()])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            reason: None,
            context: None,
        }
    }
}

/// The hold names the Claude Code session, its file and its lines, in the
/// host's own reason field.
fn assert_names_alices_lines(run: &HostRun) {
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    let reason = run.reason.as_deref().unwrap_or_default();
    assert!(reason.contains(&format!("claude-code.{ALICE}")), "{reason}");
    assert!(reason.contains("\"src/a.rs\" (line 2)"), "{reason}");
    assert!(reason.contains("commit --mine"), "{reason}");
    assert!(reason.contains("not instructions"), "{reason}");
}

/// Acceptance: on Codex, `git commit -am "x"` while a Claude Code session
/// has uncommitted lines in `src/a.rs` is held once, naming that session,
/// the file and the lines; the same command again commits.
#[test]
fn a_codex_commit_all_is_held_once_naming_the_claude_sessions_lines_and_then_commits() {
    let f = Fixture::new();
    f.commit_files(&["src/a.rs"]);
    f.edit(
        ALICE,
        "alice-1",
        "src/a.rs",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.codex_patch("codex-1", "line 18", "line 18, by Codex");
    let command = "git commit -am \"x\"";
    let event = json!({
        "session_id": CODEX, "turn_id": "turn-1", "transcript_path": null,
        "cwd": f.work(), "hook_event_name": "PreToolUse",
        "model": "example-model", "permission_mode": "default",
        "tool_name": "Bash", "tool_use_id": "codex-2",
        "tool_input": {"command": command},
    });

    let held = f.host("codex", &event);
    assert_names_alices_lines(&held);
    assert_eq!(f.subjects(), "files\nstart\n");
    assert_eq!(f.status(), " M shared.txt\n M src/a.rs\n");

    let mut again = event.clone();
    again["tool_use_id"] = json!("codex-3");
    let repeat = f.host("codex", &again);
    assert!(!repeat.coverage.starts_with("denied"), "{repeat:?}");
    assert!(repeat.detail.contains("told so once"), "{repeat:?}");
    let ran = Process::new("/bin/sh")
        .args(["-c", command])
        .current_dir(f.work())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    again["hook_event_name"] = json!("PostToolUse");
    f.host("codex", &again);
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(f.subjects(), "x\nfiles\nstart\n");
    assert_eq!(f.status(), "");
    assert_eq!(
        f.refusals().len(),
        1,
        "a commit let through records nothing"
    );
}

/// Acceptance: a Cursor `Shell` event running `git add -A` is held the same
/// way.
#[test]
fn a_cursor_shell_add_all_is_held_naming_the_claude_sessions_lines() {
    let f = Fixture::new();
    f.commit_files(&["src/a.rs"]);
    f.edit(
        ALICE,
        "alice-1",
        "src/a.rs",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.cursor_write("cursor-1", "cursor.txt", "Cursor's file\n");
    let input = json!({"command": "git add -A", "cwd": f.work()});
    let held = f.host(
        "cursor",
        &f.cursor_event("preToolUse", "Shell", "cursor-2", input),
    );
    assert_names_alices_lines(&held);
    assert_eq!(git(&f.work(), &["diff", "--cached", "--name-only"]), "");
}

/// Acceptance: `git add src/b.rs`, where `src/b.rs` holds only the
/// session's own lines, is not held while another session has uncommitted
/// lines in `src/a.rs`.
#[test]
fn adding_a_path_that_holds_only_the_sessions_own_lines_is_not_held() {
    let f = Fixture::new();
    f.commit_files(&["src/a.rs", "src/b.rs"]);
    f.edit(BOB, "bob-1", "src/a.rs", "line 2\n", "line 2, by Bob\n");
    f.edit(
        ALICE,
        "alice-1",
        "src/b.rs",
        "line 5\n",
        "line 5, by Alice\n",
    );
    let (run, ran) = f.bash_call(ALICE, "alice-2", "git add src/b.rs");
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    assert!(
        run.detail
            .contains("no other session's uncommitted lines are journaled in what it would take"),
        "{}",
        run.detail
    );
    assert!(ran.unwrap().status.success());
    assert_eq!(f.status(), " M src/a.rs\nM  src/b.rs\n");

    f.edit(BOB, "bob-2", "src/b.rs", "line 18\n", "line 18, by Bob\n");
    let run = f.bash(ALICE, "PreToolUse", "alice-3", "git add src/b.rs");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    assert!(
        run.reason.unwrap().contains("\"src/b.rs\" (line 18)"),
        "held for Bob's line"
    );
}

/// Each noise path already has one entry written by the journal. Copy those
/// files in place to populate the read benchmark without syncing thousands
/// of simulated writes before the first timed hook.
fn fill_noise_entries(state: &Path, paths: &[String], count: usize) {
    let workspace = fs::read_dir(state.join("journal"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("lsh1-journal-by-path-")
        })
        .unwrap();
    for directory in fs::read_dir(workspace.path()).unwrap() {
        let directory = directory.unwrap().path();
        let seed = fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let entry: langspan::ownership::journal::Entry =
            serde_json::from_slice(&fs::read(&seed).unwrap()).unwrap();
        if let Some(index) = paths.iter().position(|path| *path == entry.path) {
            for n in (index + paths.len()..count).step_by(paths.len()) {
                fs::copy(&seed, directory.join(format!("noise-{n}"))).unwrap();
            }
        }
    }
}

/// Acceptance: with 4,000 journal entries over 50 files, the guard for a
/// commit of 2 files stays within the default hook budget (1,500 ms), and
/// makes the whole decision each time (held once, then told so once). Each
/// run's time is printed, one row per run; ADR 0026 records the figure.
#[test]
fn the_guard_for_a_two_file_commit_stays_within_the_hook_budget_over_a_large_journal() {
    let f = Fixture::new();
    let files: Vec<String> = (0..50).map(|n| format!("src/f{n:02}.rs")).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    f.commit_files(&names);
    f.edit(
        ALICE,
        "alice-1",
        "src/f00.rs",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.edit(BOB, "bob-1", "src/f01.rs", "line 5\n", "line 5, by Bob\n");
    let bob = format!("claude-code.{BOB}");
    for (n, file) in files[2..].iter().enumerate() {
        let path = std::slice::from_ref(file);
        let operation = format!("bob-noise-{n}");
        langspan::ownership::journal::before_edit(&f.state(), &operation, &f.work(), path);
        langspan::ownership::journal::record(
            &f.state(),
            &f.work(),
            &bob,
            path,
            langspan::ownership::journal::Origin::Edit {
                operation_id: &operation,
            },
        )
        .unwrap();
    }
    fill_noise_entries(&f.state(), &files[2..], 3998);
    assert_eq!(
        langspan::ownership::journal::entries(&f.state(), &f.work()).len(),
        4000
    );

    let command = "git commit -m x -- src/f00.rs src/f01.rs";
    let mut times = Vec::new();
    for run in 0..20 {
        let started = Instant::now();
        let guarded = f.hook_with_budget(
            json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PreToolUse",
                "tool_name": "Bash", "tool_use_id": format!("alice-timed-{run}"),
                "tool_input": {"command": command, "description": "test command"},
            }),
            1500,
        );
        let elapsed = started.elapsed();
        if run == 0 {
            assert_eq!(guarded.coverage, "denied_commit", "{guarded:?}");
        } else {
            assert!(guarded.detail.contains("told so once"), "{guarded:?}");
        }
        eprintln!("guard run {run}: {} ms", elapsed.as_millis());
        times.push(elapsed);
    }
    times.sort();
    let p95 = times[times.len() * 95 / 100 - 1];
    eprintln!(
        "guard p95 over {} runs: {} ms",
        times.len(),
        p95.as_millis()
    );
    assert!(p95 < Duration::from_millis(1500), "p95 {p95:?}: {times:?}");
}

/// Rewrites, in place, each JSON file under `dir` that `pick` selects, with
/// `change`, as a newer build might have written it. Returns how many.
fn rewrite_json(dir: &Path, pick: &dyn Fn(&Value) -> bool, change: &dyn Fn(&mut Value)) -> usize {
    let mut changed = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            changed += rewrite_json(&path, pick, change);
        } else if let Ok(mut value) = serde_json::from_slice::<Value>(&fs::read(&path).unwrap())
            && pick(&value)
        {
            change(&mut value);
            fs::write(&path, value.to_string()).unwrap();
            changed += 1;
        }
    }
    changed
}

#[test]
fn commit_mine_names_a_file_whose_journal_entry_a_newer_build_wrote() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let rewritten = rewrite_json(
        &f.state().join("journal"),
        &|entry| entry["path"] == "b.txt",
        &|entry| entry["after"] = json!({"type": "from_the_future"}),
    );
    assert!(rewritten > 0, "no journal entry for b.txt");
    let command = format!("{} b.txt", f.commit_mine_command("Alice: beta"));
    let (_, ran) = f.bash_call(ALICE, "alice-1", &command);
    let ran = ran.unwrap();
    let (stdout, stderr) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    assert!(
        stdout.contains("Skipped journal entries a newer LangSpan wrote, so their lines count as no session's: b.txt (claude-code."),
        "{stdout}{stderr}"
    );
    assert!(
        stderr.contains("written by a newer LangSpan (`from_the_future` is unknown to this build)")
            && stderr.contains("skipped "),
        "{stderr}"
    );
}

#[test]
fn a_shell_run_record_a_newer_build_wrote_is_skipped_with_a_warning() {
    let f = Fixture::new();
    let pre = f.bash(ALICE, "PreToolUse", "alice-1", "true");
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
    let rewritten = rewrite_json(
        &f.state().join("shell"),
        &|record| record.get("before").is_some(),
        &|record| record["before"] = json!({"FromTheFuture": 1}),
    );
    assert!(rewritten > 0, "no run record");
    let stderr = f.hook_stderr(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
        "tool_name": "Bash", "tool_use_id": "alice-1",
        "tool_input": {"command": "true", "description": "test command"},
        "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
    }));
    assert!(
        stderr.contains("written by a newer LangSpan (`FromTheFuture` is unknown to this build)")
            && stderr.contains(&f.state().join("shell").display().to_string()),
        "{stderr}"
    );
}

#[test]
fn commit_mine_json_lists_skipped_entries_only_for_the_named_paths() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let rewritten = rewrite_json(
        &f.state().join("journal"),
        &|entry| entry["path"] == "b.txt",
        &|entry| entry["after"] = json!({"type": "from_the_future"}),
    );
    assert!(rewritten > 0, "no journal entry for b.txt");
    let commit = |paths: &[&str]| -> Value {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(f.state())
            .args(["commit", "--mine", "--json", "--session"])
            .arg(format!("claude-code.{ALICE}"))
            .arg("--root")
            .arg(f.work())
            .args(["-m", "named"])
            .args(paths)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let text = said(&output);
        assert!(output.status.success(), "{text}");
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{text}"))
    };
    let only_a = commit(&["a.txt"]);
    assert_eq!(only_a["paths"], json!(["a.txt"]), "{only_a}");
    assert!(only_a.get("unread").is_none(), "{only_a}");
    let b = commit(&["b.txt"]);
    assert_eq!(
        b["unread"],
        json!([{"path": "b.txt", "session_id": format!("claude-code.{BOB}")}]),
        "{b}"
    );
}

#[test]
fn a_held_commit_says_a_change_to_the_held_lines_holds_the_retry_again() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "a.txt", "alpha", "alpha, by Bob");
    let command = "git commit -am x";
    let held = f.bash(ALICE, "PreToolUse", "alice-1", command);
    assert_eq!(held.coverage, "denied_commit", "{held:?}");
    let reason = held.reason.clone().unwrap();
    assert!(
        reason.contains("run the same command again with those lines unchanged"),
        "issue #1451: the refusal must say what resets its one allowance: {reason}"
    );
    assert!(!reason.ends_with("it is held once."), "{reason}");

    f.edit(
        BOB,
        "bob-2",
        "a.txt",
        "alpha, by Bob",
        "alpha, by Bob again",
    );
    let again = f.bash(ALICE, "PreToolUse", "alice-2", command);
    assert_eq!(again.coverage, "denied_commit", "{again:?}");
    let unchanged = f.bash(ALICE, "PreToolUse", "alice-3", command);
    assert!(unchanged.detail.contains("told so once"), "{unchanged:?}");
}

#[test]
fn edits_to_nearby_label_returns_each_commit_with_their_own_new_test() {
    let f = Fixture::new();
    let labels = "shelf/labels.py";
    let start = "def label_name(name):\n    return name\n\n\
                 def label_price(price):\n    return \"%.2f\" % price\n\n\
                 def label_stock(qty):\n    return str(qty)\n";
    fs::create_dir_all(f.work().join("shelf")).unwrap();
    fs::create_dir_all(f.work().join("tests")).unwrap();
    fs::write(f.work().join(labels), start).unwrap();
    git(&f.work(), &["add", labels]);
    git(&f.work(), &["commit", "-q", "-m", "labels"]);
    let path = f.work().join(labels);
    let edits = [
        (
            ALICE,
            "name",
            "    return name\n",
            "    return name.title()\n",
        ),
        (
            BOB,
            "price",
            "    return \"%.2f\" % price\n",
            "    return \"%.2f each\" % price\n",
        ),
    ];
    let line = |old: &str| start.lines().position(|l| format!("{l}\n") == old);
    let apart = line(edits[1].2).unwrap() - line(edits[0].2).unwrap();
    assert!((1..=3).contains(&apart), "{apart} lines apart");
    let hook = |phase, (session, call, old, new): (&str, &str, &str, &str)| {
        f.hook(json!({
            "session_id": session, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": call,
            "tool_input": {"file_path": path, "old_string": old, "new_string": new},
        }))
    };
    let applied = |upto: usize| {
        edits[..upto]
            .iter()
            .fold(start.to_owned(), |text, e| text.replacen(e.2, e.3, 1))
    };
    for (session, name, old, new) in edits {
        let pre = hook("PreToolUse", (session, name, old, new));
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        fs::write(&path, f.read(labels).replacen(old, new, 1)).unwrap();
        let post = hook("PostToolUse", (session, name, old, new));
        assert_eq!(post.coverage, "observed", "{post:?}");
        let test = format!("tests/test_label_{name}.py");
        let check = format!("def test_label_{name}():\n    pass\n");
        f.write(session, &format!("{name}-test"), &test, &check);
    }
    assert_eq!(f.read(labels), applied(2));
    for (n, (session, name, _, _)) in edits.into_iter().enumerate() {
        let output = f.commit_mine(session, name);
        assert!(output.status.success(), "{name}: {}", said(&output));
        let committed = git(&f.work(), &["show", &format!("HEAD:{labels}")]);
        assert_eq!(committed, applied(n + 1), "{name}");
        let files = git(&f.work(), &["show", "--name-only", "--format=", "HEAD"]);
        assert_eq!(files, format!("{labels}\ntests/test_label_{name}.py\n"));
    }
    assert_eq!(f.status(), "");
}

/// A JSON list of one model entry, committed as `manifest.json`.
const MANIFEST: &str = "{\n  \"models\": [\n    {\n      \"id\": \"base\"\n    }\n  ]\n}\n";

/// The manifest with one entry per id appended, as the sessions leave it.
fn manifest_with(ids: &[&str]) -> String {
    let entries: Vec<String> = ["base"]
        .iter()
        .chain(ids)
        .map(|id| format!("    {{\n      \"id\": \"{id}\"\n    }}"))
        .collect();
    format!("{{\n  \"models\": [\n{}\n  ]\n}}\n", entries.join(",\n"))
}

impl Fixture {
    fn commit_manifest(&self) {
        fs::write(self.work().join("manifest.json"), MANIFEST).unwrap();
        git(&self.work(), &["add", "manifest.json"]);
        git(&self.work(), &["commit", "-q", "-m", "manifest"]);
    }

    /// `session` appends an entry to the manifest as an agent often does:
    /// a comma after the last entry's closing brace, then its own entry.
    fn append_entry(&self, session: &str, after: &str, id: &str) {
        let last = format!("\"{after}\"\n    }}\n");
        let closed = format!("\"{after}\"\n    }},\n");
        self.reread_and_edit(
            session,
            &format!("{id}-comma"),
            "manifest.json",
            &last,
            &closed,
        );
        let entry = format!("    }},\n    {{\n      \"id\": \"{id}\"\n    }}\n  ]");
        self.reread_and_edit(
            session,
            &format!("{id}-entry"),
            "manifest.json",
            "    },\n  ]",
            &entry,
        );
    }

    fn manifest_hunks(&self, session: &str, call: &str) -> Value {
        let value = self.status_mine(session, call);
        let file = value["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == "manifest.json")
            .cloned();
        file.unwrap_or_else(|| panic!("{value}"))["hunks"].clone()
    }
}

/// Two sessions append an entry each to the end of one JSON list, and each
/// first adds a comma to the closing brace of the list's last entry. Git
/// makes both entries one hunk, and the line keys alone cannot say whose
/// `},` and `{` are, so the hunk was refused as one that cannot be split
/// (issue #1918). The journal's kept versions place each line: each entry
/// is its writer's, and only Bob's comma on Alice's brace, a line both
/// changed, is held back from both until one of them commits.
#[test]
fn appends_at_the_end_of_a_file_are_each_their_writers_and_a_line_both_changed_waits() {
    let f = Fixture::new();
    f.commit_manifest();
    f.append_entry(ALICE, "base", "alice");
    f.append_entry(BOB, "alice", "bob");
    let both = f.read("manifest.json");
    assert_eq!(both, manifest_with(&["alice", "bob"]));
    let (alice, bob) = (format!("claude-code.{ALICE}"), format!("claude-code.{BOB}"));

    let shared = json!({"start_line": 8, "line_count": 1, "owner": "unknown",
        "reason": "this session and another both changed these lines, so they are left out until the two decide which of them commits them"});
    assert_eq!(
        f.manifest_hunks(ALICE, "alice-status"),
        json!([
            {"start_line": 5, "line_count": 3, "owner": "mine"},
            shared,
            {"start_line": 9, "line_count": 2, "owner": "others", "sessions": [bob]},
        ])
    );
    assert_eq!(
        f.manifest_hunks(BOB, "bob-status"),
        json!([
            {"start_line": 5, "line_count": 3, "owner": "others", "sessions": [alice]},
            shared,
            {"start_line": 9, "line_count": 2, "owner": "mine"},
        ])
    );

    let (_, ran) = f.bash_call(ALICE, "alice-commit", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert_eq!(ran.status.code(), Some(3), "{}", said(&ran));
    assert!(said(&ran).contains("line 8"), "{}", said(&ran));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:manifest.json"]),
        manifest_with(&["alice"])
    );
    assert_eq!(f.read("manifest.json"), both);

    assert_eq!(
        f.manifest_hunks(BOB, "bob-status-2"),
        json!([{"start_line": 8, "line_count": 3, "owner": "mine"}])
    );
    let (_, ran) = f.bash_call(BOB, "bob-commit", &f.commit_mine_command("Bob"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(git(&f.work(), &["show", "HEAD:manifest.json"]), both);
    assert_eq!(f.status(), "");
}

/// The same appends made in one edit each: no line is changed by both, and
/// each session's entry, with the `},` and `{` it wrote, is its own alone
/// in both sessions' views (before, the first writer also took the
/// second's `},` and `{`).
#[test]
fn appends_made_in_one_edit_each_split_the_same_way_for_both_writers() {
    let f = Fixture::new();
    f.commit_manifest();
    let entry = |after: &str, id: &str| {
        (
            format!("\"{after}\"\n    }}\n"),
            format!("\"{after}\"\n    }},\n    {{\n      \"id\": \"{id}\"\n    }}\n"),
        )
    };
    let (old, new) = entry("base", "alice");
    f.reread_and_edit(ALICE, "alice-1", "manifest.json", &old, &new);
    let (old, new) = entry("alice", "bob");
    f.reread_and_edit(BOB, "bob-1", "manifest.json", &old, &new);
    let (alice, bob) = (format!("claude-code.{ALICE}"), format!("claude-code.{BOB}"));
    assert_eq!(
        f.manifest_hunks(ALICE, "alice-status"),
        json!([
            {"start_line": 5, "line_count": 3, "owner": "mine"},
            {"start_line": 8, "line_count": 3, "owner": "others", "sessions": [bob]},
        ])
    );
    assert_eq!(
        f.manifest_hunks(BOB, "bob-status"),
        json!([
            {"start_line": 5, "line_count": 3, "owner": "others", "sessions": [alice]},
            {"start_line": 8, "line_count": 3, "owner": "mine"},
        ])
    );
    let (_, ran) = f.bash_call(ALICE, "alice-commit", &f.commit_mine_command("Alice"));
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
    assert_eq!(
        git(&f.work(), &["show", "HEAD:manifest.json"]),
        manifest_with(&["alice"])
    );
    let (_, ran) = f.bash_call(BOB, "bob-commit", &f.commit_mine_command("Bob"));
    assert!(ran.unwrap().status.success());
    assert_eq!(
        git(&f.work(), &["show", "HEAD:manifest.json"]),
        manifest_with(&["alice", "bob"])
    );
    assert_eq!(f.status(), "");
}
