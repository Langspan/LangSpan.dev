#![cfg(unix)]
//! The sender of `langspan message` comes from the session whose shell tool
//! runs it (issue #64). A process, a socket and the real hook executable are
//! what is verified: the pre-tool hook marks the call, and the CLI reads the
//! mark.

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const ALICE: &str = "00000000-0000-4000-8000-0000000000a1";
const BOB: &str = "00000000-0000-4000-8000-0000000000b2";

fn id(session: &str) -> String {
    format!("claude-code.{session}")
}

struct Fixture {
    base: PathBuf,
    child: Child,
}

impl Fixture {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-sender-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "alpha\n").unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["config", "user.name", "Owner"]);
        git(&work, &["config", "user.email", "owner@example.invalid"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "start"]);
        let child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["daemon", "--state-dir"])
            .arg(base.join("state"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let socket = base.join("state").join("daemon.sock");
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        let fixture = Self { base, child };
        for session in [ALICE, BOB] {
            fixture.host_event(json!({
                "session_id": session, "transcript_path": "/dev/null",
                "cwd": fixture.work(), "hook_event_name": "SessionStart",
                "source": "startup",
            }));
        }
        fixture
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    /// The reply's additional context, when the hook sent one.
    fn host_event(&self, event: Value) -> Option<String> {
        self.host_event_of("claude-code", event)
    }

    fn host_event_of(&self, vendor: &str, event: Value) -> Option<String> {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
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
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Option<Value> = serde_json::from_slice(&output.stdout).ok();
        reply.and_then(|reply| {
            reply["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .map(str::to_owned)
        })
    }

    fn bash(&self, session: &str, phase: &str, call: &str, command: &str) {
        self.host_event(json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": phase,
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": command, "description": "test command"},
            "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
        }));
    }

    fn command(&self, args: &str) -> String {
        format!(
            "'{}' --state-dir '{}' {args}",
            env!("CARGO_BIN_EXE_langspan"),
            self.state().display()
        )
    }

    fn shell(&self, command: &str) -> Output {
        Process::new("/bin/sh")
            .args(["-c", command])
            .current_dir(self.work())
            .output()
            .unwrap()
    }

    /// `langspan ARGS` run in the checkout from a terminal: no hook saw it.
    fn terminal(&self, args: &str) -> Output {
        self.shell(&self.command(args))
    }

    /// `langspan ARGS` run through `session`'s shell tool: the pre hook, the
    /// command, the post hook.
    fn through(&self, session: &str, call: &str, args: &str) -> Output {
        let command = self.command(args);
        self.bash(session, "PreToolUse", call, &command);
        let output = self.shell(&command);
        self.bash(session, "PostToolUse", call, &command);
        output
    }

    fn sent_messages(&self) -> usize {
        let output = self.terminal("events --json");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .matches("\"message_sent\"")
            .count()
    }

    fn briefing(&self, session: &str) -> String {
        self.host_event(json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": "continue",
        }))
        .unwrap_or_default()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn sent(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    reply["outcome"]["message"].clone()
}

fn refused(output: &Output) -> String {
    assert!(!output.status.success(), "the command was not refused");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_message_from_an_agents_shell_names_that_agent_without_from() {
    let f = Fixture::new();
    let output = f.through(
        ALICE,
        "c1",
        "message work 'taking a.txt' --request-id m-1 --json",
    );
    let message = sent(&output);
    assert_eq!(message["from"], id(ALICE));
    assert_eq!(message["sender_source"], "shell_hook");
    // `--from` naming the same session is accepted.
    let again = f.through(
        ALICE,
        "c2",
        &format!(
            "message work 'again' --from {} --request-id m-2 --json",
            id(ALICE)
        ),
    );
    assert_eq!(sent(&again)["sender_source"], "shell_hook");
}

#[test]
fn from_naming_another_session_is_refused_and_nothing_is_sent() {
    let f = Fixture::new();
    let output = f.through(
        ALICE,
        "c1",
        &format!(
            "message work 'x' --from {} --request-id m-1 --json",
            id(BOB)
        ),
    );
    let error = refused(&output);
    assert!(
        error.contains("sender_differs") && error.contains(&id(ALICE)) && error.contains(&id(BOB)),
        "{error}"
    );
    assert_eq!(f.sent_messages(), 0);
}

#[test]
fn two_sessions_running_it_at_once_are_refused_and_asked_for_from() {
    let f = Fixture::new();
    let command = f.command("message work 'x' --request-id m-1 --json");
    f.bash(ALICE, "PreToolUse", "c1", &command);
    f.bash(BOB, "PreToolUse", "c2", &command);
    let error = refused(&f.shell(&command));
    assert!(error.contains("--from"), "{error}");
    assert_eq!(f.sent_messages(), 0);
    // `--from` picks one of them.
    let picked = f.shell(&f.command(&format!(
        "message work 'x' --from {} --request-id m-2 --json",
        id(BOB)
    )));
    assert_eq!(sent(&picked)["from"], id(BOB));
    f.bash(ALICE, "PostToolUse", "c1", &command);
    f.bash(BOB, "PostToolUse", "c2", &command);
}

#[test]
fn from_a_terminal_the_sender_is_the_owner_or_given_by_hand() {
    let f = Fixture::new();
    let owner = sent(&f.terminal("message work 'hello' --request-id m-1 --json"));
    assert!(
        owner["from"].is_null() && owner["sender_source"].is_null(),
        "{owner}"
    );

    let by_hand = sent(&f.terminal(&format!(
        "message work 'from alice' --from {} --request-id m-2 --json",
        id(ALICE)
    )));
    assert_eq!(by_hand["from"], id(ALICE));
    assert_eq!(by_hand["sender_source"], "given");
    // The reader's line says so; the sender's own shell message does not.
    let line = f.briefing(BOB);
    assert!(
        line.contains(&format!(
            "From session {} (sender given by hand)",
            id(ALICE)
        )),
        "{line}"
    );
}

#[test]
fn a_shell_message_reads_without_the_note() {
    let f = Fixture::new();
    sent(&f.through(
        ALICE,
        "c1",
        "message work 'taking a.txt' --request-id m-1 --json",
    ));
    let line = f.briefing(BOB);
    assert!(
        line.contains(&format!("From session {}", id(ALICE))) && !line.contains("by hand"),
        "{line}"
    );
}

#[test]
fn remember_and_handoff_take_the_running_session_too() {
    let f = Fixture::new();
    let note = f.through(
        ALICE,
        "c1",
        "remember work 'a note' --request-id n-1 --json",
    );
    assert!(
        note.status.success(),
        "{}",
        String::from_utf8_lossy(&note.stderr)
    );
    let reply: Value = serde_json::from_slice(&note.stdout).unwrap();
    assert_eq!(reply["outcome"]["note"]["author"], id(ALICE), "{reply}");
    // From a terminal the note stays the owner's.
    let owned = f.terminal("remember work 'owner note' --request-id n-2 --json");
    let reply: Value = serde_json::from_slice(&owned.stdout).unwrap();
    assert!(reply["outcome"]["note"]["author"].is_null(), "{reply}");

    // A handoff names its own session: another one's shell may not send it.
    let error = refused(&f.through(
        BOB,
        "c2",
        &format!("handoff {} 'done' --request-id h-1 --json", id(ALICE)),
    ));
    assert!(error.contains("sender_differs"), "{error}");
    let own = f.through(
        ALICE,
        "c3",
        &format!("handoff {} 'done' --request-id h-2 --json", id(ALICE)),
    );
    assert_eq!(sent(&own)["from"], id(ALICE));
}

/// Codex and Cursor shell events, constructed in each host's own shape, mark
/// the call the same way: the sender is the session, with no `--from`.
/// (Gemini CLI support is removed, ADR 0033.)
#[test]
fn codex_and_cursor_shell_calls_name_their_own_session() {
    let f = Fixture::new();
    let work = f.work();
    let codex = "codex.00000000-0000-4000-8000-0000000000c3";
    let cursor = "cursor.00000000-0000-4000-8000-0000000000d4";
    let cases = [
        ("codex", codex, "00000000-0000-4000-8000-0000000000c3"),
        ("cursor", cursor, "00000000-0000-4000-8000-0000000000d4"),
    ];
    for (n, (vendor, expected, raw)) in cases.into_iter().enumerate() {
        let command = f.command(&format!("message work 'hi' --request-id h-{n} --json"));
        let event = |phase: &str| {
            if vendor == "codex" {
                json!({
                    "session_id": raw, "turn_id": "turn-1", "transcript_path": null,
                    "cwd": work, "hook_event_name": phase, "model": "example-model",
                    "permission_mode": "default", "tool_name": "Bash",
                    "tool_use_id": "k1", "tool_input": {"command": command},
                })
            } else {
                json!({
                    "conversation_id": raw, "generation_id": raw, "model": "default",
                    "session_id": raw, "hook_event_name": phase,
                    "cursor_version": "1.7.2", "workspace_roots": [work],
                    "user_email": null, "transcript_path": null, "tool_name": "Shell",
                    "tool_input": {"command": command, "cwd": work},
                    "tool_use_id": "k1", "cwd": work,
                })
            }
        };
        let (pre, post) = if vendor == "codex" {
            ("PreToolUse", "PostToolUse")
        } else {
            ("preToolUse", "postToolUse")
        };
        f.host_event_of(
            vendor,
            json!({
                "session_id": raw, "conversation_id": raw, "transcript_path": null,
                "cwd": work, "workspace_roots": [work], "model": "example-model",
                "hook_event_name": if vendor == "codex" { "SessionStart" } else { "sessionStart" },
                "source": "startup", "cursor_version": "1.7.2",
            }),
        );
        f.host_event_of(vendor, event(pre));
        let output = f.shell(&command);
        let mut done = event(post);
        if vendor == "cursor" {
            done["tool_output"] = json!("{\"output\":\"\",\"exitCode\":0}");
            done["duration"] = json!(20);
        }
        f.host_event_of(vendor, done);
        let message = sent(&output);
        assert_eq!(message["from"], expected, "{vendor}");
        assert_eq!(message["sender_source"], "shell_hook", "{vendor}");
    }
}
