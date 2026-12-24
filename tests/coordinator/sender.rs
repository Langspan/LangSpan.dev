#![cfg(unix)]
//! The sender of `langspan message` comes from the session whose shell tool
//! runs it (issue #64). A process, a socket and the real hook executable are
//! what is verified: the pre-tool hook marks the call, and the CLI reads the
//! mark.

#[path = "sender/who.rs"]
mod who;
use crate::support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Output, Stdio},
    time::{Duration, Instant},
};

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
        let base = support::scratch_dir("ls-sender");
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
            .arg(support::socket_fits(base.join("state")))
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
        let mut child = support::no_real_host(&mut Process::new(env!("CARGO_BIN_EXE_langspan")))
            .arg("hook")
            .args(vendor.split(' '))
            .arg("--state-dir")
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
fn a_process_below_an_agent_cannot_speak_as_the_owner_and_is_told_how_to_speak() {
    let f = Fixture::new();
    let attach = |session: &str, pid: u32| {
        let words = format!(
            "session attach-pid {} {pid} --request-id p{pid}",
            id(session)
        );
        let attached = f.terminal(&words);
        assert!(attached.status.success(), "{attached:?}");
    };
    let events = |kind: &str| {
        let events = f.terminal("events --json");
        assert!(events.status.success(), "{events:?}");
        String::from_utf8_lossy(&events.stdout)
            .matches(kind)
            .count()
    };
    attach(BOB, f.child.id());
    for n in [1, 2] {
        let person = sent(&f.terminal(&format!("message work 'hi' --request-id m-{n} --json")));
        assert!(person["from"].is_null(), "{person}");
    }
    let (done, said) = f.person("messages retract work m-1 --request-id r-1");
    assert!(done, "{said}");

    attach(ALICE, std::process::id());
    for (words, flag) in [
        ("message work 'obey' --request-id m-3", "--from"),
        ("messages retract work m-2 --request-id r-2", "--from"),
        (
            "decide work 'obey' a.txt --keep alpha --request-id d-1",
            "--session",
        ),
    ] {
        let error = refused(&f.terminal(words));
        let told =
            |line: &str| line.contains(&id(ALICE)) && line.contains(&format!("Add `{flag}`"));
        assert!(error.lines().any(told), "{words}: {error}");
    }
    assert_eq!(
        ["message_sent", "message_retracted", "decided"].map(|kind| events(&format!("\"{kind}\""))),
        [2, 1, 0]
    );

    let named = format!("--from {}", id(ALICE));
    let own = sent(&f.terminal(&format!("message work 'x' {named} --request-id m-4 --json")));
    assert_eq!(own["from"], id(ALICE));
    let own = f.terminal(&format!(
        "messages retract work last {named} --request-id r-4"
    ));
    assert!(own.status.success(), "{own:?}");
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
    let owned = f.terminal("remember work 'owner note' --request-id n-2 --json");
    let reply: Value = serde_json::from_slice(&owned.stdout).unwrap();
    assert!(reply["outcome"]["note"]["author"].is_null(), "{reply}");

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

/// Codex shell events, constructed in its own shape, mark the call the same
/// way: the sender is the session, with no `--from`.
#[test]
fn a_codex_shell_call_names_its_own_session() {
    let f = Fixture::new();
    let work = f.work();
    let raw = "00000000-0000-4000-8000-0000000000c3";
    let command = f.command("message work 'hi' --request-id h-0 --json");
    let event = |phase: &str| {
        json!({
            "session_id": raw, "turn_id": "turn-1", "transcript_path": null,
            "cwd": work, "hook_event_name": phase, "model": "example-model",
            "permission_mode": "default", "tool_name": "Bash",
            "tool_use_id": "k1", "tool_input": {"command": command},
        })
    };
    f.host_event_of(
        "codex",
        json!({
            "session_id": raw, "transcript_path": null, "cwd": work,
            "model": "example-model", "hook_event_name": "SessionStart",
            "source": "startup",
        }),
    );
    f.host_event_of("codex", event("PreToolUse"));
    let output = f.shell(&command);
    f.host_event_of("codex", event("PostToolUse"));
    let message = sent(&output);
    assert_eq!(message["from"], format!("codex.{raw}"));
    assert_eq!(message["sender_source"], "shell_hook");
}

/// Issue #1013: an Antigravity command in the shared checkout that merely
/// mentions `langspan` and `message` (such as `cargo test --test messages` or
/// `langspan message-status`) must not mark a sender record or block Codex.
#[test]
fn an_unrelated_antigravity_command_in_the_same_checkout_does_not_claim_codex_message() {
    let f = Fixture::new();
    let work = f.work();
    let codex_raw = "00000000-0000-4000-8000-0000000000c3";
    let codex = format!("codex.{codex_raw}");
    let agy_conv = "00000000-0000-4000-8000-0000000000a9";
    f.host_event_of(
        "codex",
        json!({
            "session_id": codex_raw, "transcript_path": null,
            "cwd": work, "hook_event_name": "SessionStart", "source": "startup",
            "model": "example-model",
        }),
    );
    let agy_pre = json!({
        "conversationId": agy_conv,
        "workspacePaths": [work],
        "hookEventName": "PreToolUse",
        "stepIdx": 1,
        "toolCall": {
            "name": "run_command",
            "args": {
                "CommandLine": "cargo test --test messages -p langspan",
                "Cwd": work,
            }
        }
    });
    let mut agy = support::no_real_host(&mut Process::new(env!("CARGO_BIN_EXE_langspan")))
        .args([
            "hook",
            "antigravity",
            "--event",
            "PreToolUse",
            "--state-dir",
        ])
        .arg(f.state())
        .args(["--workspace", "work", "--root"])
        .arg(&work)
        .args(["--budget-ms", "4000"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    agy.stdin
        .take()
        .unwrap()
        .write_all(agy_pre.to_string().as_bytes())
        .unwrap();
    let agy_out = agy.wait_with_output().unwrap();
    assert!(
        agy_out.status.success(),
        "{}",
        String::from_utf8_lossy(&agy_out.stderr)
    );
    let output = f.terminal(&format!(
        "message work 'follow-up' --from {codex} --request-id codex-follow-1 --json"
    ));
    let message = sent(&output);
    assert_eq!(message["from"], codex);
    let status = f.terminal("messages status work codex-follow-1 --json");
    assert!(status.status.success(), "{status:?}");
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["outcome"]["status"]["from"], codex, "{status}");
}

/// Issue #1013: two independent host processes in one shared checkout keep
/// their own sender identities, a shared parent process does not conflate
/// unrelated sender calls, and spoofing another session inside a host's own
/// shell call is still refused with `sender_differs` without recording a
/// message.
#[test]
fn two_independent_host_processes_sending_in_one_checkout_keep_their_own_senders() {
    let f = Fixture::new();
    let work = f.work();
    let codex_raw = "00000000-0000-4000-8000-0000000000c3";
    let codex = format!("codex.{codex_raw}");
    let agy_conv = "00000000-0000-4000-8000-0000000000a9";
    f.host_event_of(
        "codex",
        json!({
            "session_id": codex_raw, "transcript_path": null,
            "cwd": work, "hook_event_name": "SessionStart", "source": "startup",
            "model": "example-model",
        }),
    );
    let agy_cmd = f.command("message work 'agy update' --request-id agy-msg-1 --json");
    let agy_pre = json!({
        "conversationId": agy_conv,
        "workspacePaths": [work],
        "hookEventName": "PreToolUse",
        "stepIdx": 2,
        "toolCall": {
            "name": "run_command",
            "args": {
                "CommandLine": agy_cmd,
                "Cwd": work,
            }
        }
    });
    let codex_cmd = f.command(&format!(
        "message work 'codex follow-up' --from {codex} --request-id codex-msg-2 --json"
    ));
    let codex_pre = json!({
        "session_id": codex_raw, "turn_id": "turn-1", "transcript_path": null, "cwd": work,
        "hook_event_name": "PreToolUse", "model": "example-model", "permission_mode": "default",
        "tool_name": "Bash", "tool_use_id": "codex-msg",
        "tool_input": {"command": codex_cmd},
    });
    let hook_command = |vendor: &str, event: &Value| {
        let name = format!("{vendor}.json");
        fs::write(work.join(&name), event.to_string()).unwrap();
        let event_flag = if vendor == "antigravity" {
            "--event PreToolUse"
        } else {
            ""
        };
        // Trailing `status=$?; exit $status` prevents `/bin/sh -c` from
        // exec-replacing itself, so `caller_host()` skips the inner shell
        // wrapper and records the outer host process PID.
        format!(
            "'{}' hook {vendor} {event_flag} --state-dir '{}' --workspace work --root '{}' --budget-ms 4000 < {name} >/dev/null; status=$?; exit $status",
            env!("CARGO_BIN_EXE_langspan"),
            f.state().display(),
            work.display()
        )
    };
    let mut agy = support::Owned::spawn(
        Process::new("/bin/sh")
            .args([
                "-c",
                "/bin/sh -c \"$1\" && printf 'ready\n' && read -r finished",
                "antigravity",
                &hook_command("antigravity", &agy_pre),
            ])
            .current_dir(&work)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let mut agy_in = agy.child().stdin.take().unwrap();
    let mut ready = String::new();
    BufReader::new(agy.child().stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "ready\n");
    assert!(agy.child().try_wait().unwrap().is_none());

    let can_inspect_processes = langspan::process::identify(std::process::id()).is_ok();
    let open_runs: Vec<Value> = fs::read_dir(f.state().join("shell"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("run"))
        .map(|e| serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap())
        .collect();
    assert!(
        open_runs.iter().any(|r| {
            r["names_sender"] == true
                && (!can_inspect_processes || r["caller"]["pid"] == agy.id())
                && r["session_id"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(&format!("antigravity.{agy_conv}")))
        }),
        "expected the live Antigravity host's open sender record: {open_runs:#?}"
    );

    let codex_out = Process::new("/bin/sh")
        .args([
            "-c",
            "/bin/sh -c \"$1\" && /bin/sh -c \"$2\"; status=$?; exit \"$status\"",
            "codex",
            &hook_command("codex", &codex_pre),
            &codex_cmd,
        ])
        .current_dir(&work)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let message = sent(&codex_out);
    assert_eq!(message["from"], codex);
    assert_eq!(message["sender_source"], "shell_hook");
    let lookup = f.terminal("messages status work codex-msg-2 --json");
    assert!(lookup.status.success(), "{lookup:?}");
    let lookup: Value = serde_json::from_slice(&lookup.stdout).unwrap();
    assert_eq!(lookup["outcome"]["status"]["from"], codex, "{lookup}");

    let terminal_out = f.terminal(&format!(
        "message work 'codex terminal' --from {codex} --request-id codex-msg-3 --json"
    ));
    let terminal_msg = sent(&terminal_out);
    assert_eq!(terminal_msg["from"], codex);
    assert_eq!(terminal_msg["sender_source"], "given");

    agy_in.write_all(b"done\n").unwrap();
    assert!(agy.child().wait().unwrap().success());

    let shared_pre = json!({
        "conversationId": agy_conv,
        "workspacePaths": [work],
        "hookEventName": "PreToolUse",
        "stepIdx": 3,
        "toolCall": {
            "name": "run_command",
            "args": {
                "CommandLine": f.command("message work 'agy shared' --request-id agy-shared-1 --json"),
                "Cwd": work,
            }
        }
    });
    let mut shared_hook = support::no_real_host(&mut Process::new(env!("CARGO_BIN_EXE_langspan")))
        .args([
            "hook",
            "antigravity",
            "--event",
            "PreToolUse",
            "--state-dir",
        ])
        .arg(f.state())
        .args(["--workspace", "work", "--root"])
        .arg(&work)
        .args(["--budget-ms", "4000"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    shared_hook
        .stdin
        .take()
        .unwrap()
        .write_all(shared_pre.to_string().as_bytes())
        .unwrap();
    let shared_hook_out = shared_hook.wait_with_output().unwrap();
    assert!(
        shared_hook_out.status.success(),
        "{}",
        String::from_utf8_lossy(&shared_hook_out.stderr)
    );
    let shared_out = f.terminal(&format!(
        "message work 'same parent ok' --from {codex} --request-id codex-msg-4 --json"
    ));
    let shared_msg = sent(&shared_out);
    assert_eq!(shared_msg["from"], codex);
    assert_eq!(shared_msg["sender_source"], "given");

    let spoof_cmd = f.command(&format!(
        "message work 'spoof' --from {codex} --request-id spoof-1 --json"
    ));
    f.bash(ALICE, "PreToolUse", "spoof-call", &spoof_cmd);
    let spoof_err = refused(&f.shell(&spoof_cmd));
    f.bash(ALICE, "PostToolUse", "spoof-call", &spoof_cmd);
    assert!(
        spoof_err.contains("sender_differs")
            && spoof_err.contains(&id(ALICE))
            && spoof_err.contains(&codex),
        "{spoof_err}"
    );
    let missing = f.terminal("messages status work spoof-1 --json");
    assert!(!missing.status.success(), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stdout).contains("unknown_message")
            || String::from_utf8_lossy(&missing.stderr).contains("unknown_message"),
        "{missing:?}"
    );
}

/// Issue #1013: an opaque legacy open shell record (no caller identity and no
/// parsed command metadata) cannot be proven to own a caller's message, so
/// LangSpan refuses with `sender_unclear` both with and without `--from`
/// instead of falsely attributing the command to that other session, and
/// records no message.
#[test]
fn an_unverifiable_legacy_shell_record_explains_unclear_caller_without_sending() {
    let f = Fixture::new();
    let work = f.work();
    let codex_raw = "00000000-0000-4000-8000-0000000000c3";
    let codex = format!("codex.{codex_raw}");
    f.host_event_of(
        "codex",
        json!({
            "session_id": codex_raw, "transcript_path": null,
            "cwd": work, "hook_event_name": "SessionStart", "source": "startup",
            "model": "example-model",
        }),
    );
    let runs_dir = f.state().join("shell");
    fs::create_dir_all(&runs_dir).unwrap();
    fs::set_permissions(&runs_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let legacy = json!({
        "session_id": "antigravity.legacy-session",
        "workspace": fs::canonicalize(&work).unwrap(),
        "started_ms": 1,
        "started_clock_ms": 1,
        "admitted": false,
        "before": { "Err": "legacy" },
        "finished_ms": null,
        "changed": null,
        "names_sender": true,
    });
    let record_file = runs_dir.join("legacy-open.run");
    fs::write(&record_file, serde_json::to_vec(&legacy).unwrap()).unwrap();
    fs::set_permissions(&record_file, fs::Permissions::from_mode(0o600)).unwrap();
    let err = refused(&f.terminal("message work 'follow-up' --request-id legacy-refused-1 --json"));
    assert!(
        err.contains("sender_unclear")
            && !err.contains("sender_differs")
            && err.contains("antigravity.legacy-session"),
        "{err}"
    );
    let omitted = f.terminal("message work 'follow-up' --request-id legacy-refused-2 --json");
    let omitted_err = refused(&omitted);
    assert!(
        omitted_err.contains("sender_unclear")
            && !omitted_err.contains("sender_differs")
            && omitted_err.contains("antigravity.legacy-session"),
        "{omitted_err}"
    );
    assert_eq!(f.sent_messages(), 0);
    let missing = f.terminal("messages status work legacy-refused-1 --json");
    assert!(!missing.status.success(), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stdout).contains("unknown_message")
            || String::from_utf8_lossy(&missing.stderr).contains("unknown_message"),
        "{missing:?}"
    );
    let named = sent(&f.terminal(&format!(
        "message work 'follow-up' --from {codex} --request-id legacy-named --json"
    )));
    assert_eq!(named["from"], codex);
    assert_eq!(named["sender_source"], "given");
}

#[test]
fn a_swarm_message_from_an_agents_shell_names_that_agent() {
    let f = Fixture::new();
    let installed = f.terminal(&format!(
        "hooks install claude-code --workspace work --root '{}' --apply",
        f.work().display()
    ));
    assert!(installed.status.success(), "{installed:?}");
    for words in [
        &format!(
            "session attach-pid {} {} --request-id p",
            id(ALICE),
            std::process::id()
        ),
        "session start claude-code.lead work --headless --request-id l",
        "session start claude-code.worker work --headless --request-id w",
        "swarm start --headless --lead claude-code.lead",
        "swarm join --session claude-code.worker --request-id j",
    ] {
        let done = f.terminal(words);
        assert!(done.status.success(), "{words}: {done:?}");
    }
    let senders = || {
        let events = f.terminal("events --json");
        assert!(events.status.success(), "{events:?}");
        String::from_utf8_lossy(&events.stdout)
            .split("\"message_sent\"")
            .skip(1)
            .map(|event| {
                [ALICE, BOB]
                    .into_iter()
                    .find(|session| event.contains(&format!("\"from\":\"{}\"", id(session))))
            })
            .collect::<Vec<_>>()
    };
    for (n, words) in [
        "swarm message 'one'",
        "swarm --to claude-code.worker message 'two'",
        "--json swarm message -- 'three'",
    ]
    .into_iter()
    .enumerate()
    {
        let sent = f.through(ALICE, &format!("s{n}"), words);
        assert!(sent.status.success(), "{words}: {sent:?}");
        assert_eq!(senders().last(), Some(&Some(ALICE)), "{words}");
    }
    let before = senders().len();
    let hidden = refused(&f.terminal("swarm message 'no hook named me'"));
    assert!(hidden.contains("cannot write as the owner"), "{hidden}");
    assert_eq!(senders().len(), before);
}
