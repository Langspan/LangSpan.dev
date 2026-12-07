#![cfg(unix)]
//! Waking an agent for an owner message nobody has taken (ADR 0049), with a
//! real coordinator, real Git and real timers. A process test because what
//! is verified is the coordinator starting a program: its command line and
//! environment, the worktree Git makes for it, its process group stopped at
//! the run limit, and the hook that runs inside it naming its wake.
//!
//! The host is a stand-in script the test writes, found on the CLI's `PATH`
//! as `claude`. It records its arguments, environment and directory, and as
//! the test asks runs LangSpan's own `SessionStart` hook as Claude Code
//! would, then exits or holds. The coordinator runs with
//! `LANGSPAN_TEST_WAKE_SECOND_MS=50`, so a wake's second lasts 50 ms: the
//! 60-second minimum wait is 3 s, and the 10-second kill delay half a second.

mod support;

use langspan_core::{Event, WakeFailure, WakeResult, WakeStep};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const TEXT: &str = "Finish the retry test in tests/retry.rs.";

/// The stand-in host. `$WAKE_TEST_MODE` is `session` (start a session,
/// then exit 0), `hold` (start one, then stay until stopped) or `silent`
/// (exit 1 without one, as a host that is not signed in does).
const HOST: &str = r#"#!/bin/sh
out="$WAKE_TEST_RECORD"
for arg in "$@"; do printf '%s\n' "$arg"; done > "$out/args"
env > "$out/env"
pwd > "$out/cwd"
echo $$ > "$out/pid"
if [ "$WAKE_TEST_MODE" = silent ]; then exit 1; fi
hook() { "$WAKE_TEST_LANGSPAN" hook claude-code --state-dir "$WAKE_TEST_STATE" --workspace demo --root "$WAKE_TEST_ROOT"; }
printf '{"hook_event_name":"SessionStart","session_id":"woken-1","cwd":"%s","source":"startup","transcript_path":"/tmp/t.jsonl"}' "$PWD" | hook > "$out/briefing"
if [ "$WAKE_TEST_MODE" = hold ]; then trap 'echo term > "$out/signal"; exit 143' TERM; while :; do sleep 1; done; fi
printf '{"hook_event_name":"PreToolUse","session_id":"woken-1","cwd":"%s","transcript_path":"/dev/null","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"git push origin HEAD"}}' "$PWD" | hook > "$out/push"
printf '{"hook_event_name":"Stop","session_id":"woken-1","cwd":"%s","transcript_path":"/dev/null","stop_hook_active":false,"last_assistant_message":"Added the retry test.\\nIt passes."}' "$PWD" | hook > "$out/stop"
exit 0
"#;

struct Wake {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Wake {
    /// A repository `demo`, wake on for it with the stand-in host, and a
    /// coordinator whose wake second is 50 ms.
    fn start(name: &str, mode: &str, extra: &[&str]) -> Self {
        let base = PathBuf::from(format!("/tmp/lswk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for dir in ["state", "root", "bin", "record"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        fs::set_permissions(base.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let root = base.join("root");
        fs::write(root.join("README.md"), "demo\n").unwrap();
        support::git(&root, &["init", "-q", "-b", "main"]);
        support::git(&root, &["add", "README.md"]);
        support::git(&root, &["commit", "-qm", "init"]);
        let host = base.join("bin/claude");
        fs::write(&host, HOST).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(0o755)).unwrap();
        let state = base.join("state");
        support::owner_grants(&state, true);
        let daemon = support::Owned::spawn(
            Command::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env("LANGSPAN_TEST_WAKE_SECOND_MS", "50")
                .env("WAKE_TEST_RECORD", base.join("record"))
                .env("WAKE_TEST_MODE", mode)
                .env("WAKE_TEST_LANGSPAN", env!("CARGO_BIN_EXE_langspan"))
                .env("WAKE_TEST_STATE", &state)
                .env("WAKE_TEST_ROOT", &root)
                .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&state))
                .stdout(Stdio::null())
                .stderr(fs::File::create(base.join("daemon.log")).unwrap()),
        );
        support::daemon_ready(&state);
        let wake = Self {
            base,
            _daemon: daemon,
        };
        wake.cli(&["workspace", "add", "demo"], &[root.to_str().unwrap()]);
        let mut enable = vec!["wake", "enable", "demo", "--host", "claude-code"];
        enable.extend(extra);
        wake.cli(&enable, &[]);
        wake
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn root(&self) -> PathBuf {
        self.base.join("root")
    }

    fn record(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.base.join("record").join(name)).ok()
    }

    /// `langspan WORDS EXTRA --request-id N` with the stand-in first on `PATH`.
    fn cli(&self, words: &[&str], extra: &[&str]) -> String {
        let path = format!("{}:/usr/bin:/bin", self.base.join("bin").display());
        let id = format!(
            "r{}",
            words.len() * 100 + extra.len() + words.concat().len()
        );
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("PATH", path)
            .arg("--state-dir")
            .arg(self.state())
            .args(words)
            .args(extra)
            .args(if words[0] == "request" {
                vec![]
            } else {
                vec!["--request-id", &id, "--json"]
            })
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{words:?}: {stdout}{output:?}");
        stdout
    }

    fn event(&self, what: &str, matches: impl FnMut(&Event) -> bool) -> Event {
        support::event_recorded(&self.state(), what, matches).event
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        if let Some(pid) = self
            .record("pid")
            .and_then(|pid| pid.trim().parse::<i32>().ok())
        {
            let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn ended(event: &Event) -> Option<&langspan_core::WakeEnded> {
    match event {
        Event::WakeFinished { ended, .. } | Event::WakeFailed { ended, .. } => Some(ended),
        _ => None,
    }
}

#[test]
fn an_untaken_owner_message_wakes_the_host_in_its_own_worktree_with_no_bypass_flag() {
    let wake = Wake::start("taken", "session", &["--after-s", "60"]);
    // A session's own message never wakes anything, though the session has
    // ended; the owner's does.
    let gone = r#"{"op":"session_register","session_id":"claude-code.gone","workspace_id":"demo"}"#;
    let body = format!(r#"{{"version":10,"request_id":"s-gone","command":{gone}}}"#);
    wake.cli(&["request", &body], &[]);
    wake.cli(
        &[
            "message",
            "demo",
            "I stopped halfway",
            "--from",
            "claude-code.gone",
        ],
        &[],
    );
    let end = r#"{"version":10,"request_id":"e-gone","command":{"op":"session_end","session_id":"claude-code.gone"}}"#;
    wake.cli(&["request", end], &[]);
    wake.cli(&["message", "demo", TEXT, "tests/retry.rs"], &[]);
    let started = wake.event("wake_started", |event| {
        matches!(event, Event::WakeStarted { .. })
    });
    let Event::WakeStarted { run, .. } = started else {
        unreachable!()
    };
    let finished = wake.event("wake_finished", |event| ended(event).is_some());
    let ended = ended(&finished).unwrap();
    assert!(
        matches!(finished, Event::WakeFinished { .. }),
        "{finished:?}"
    );
    assert!(
        matches!(
            ended.step,
            WakeStep::Finished {
                result: WakeResult::Exited,
                exit_code: Some(0),
                ..
            }
        ),
        "{ended:?}"
    );

    // The command line is exactly `-p PROMPT`: no trust, bypass,
    // permission, model or configuration flag, and no message text.
    let args: Vec<String> = wake
        .record("args")
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(args.len(), 2, "{args:?}");
    assert_eq!(args[0], "-p");
    assert!(
        args[1].contains(&run.message_id) && args[1].contains(&run.wake_id),
        "{args:?}"
    );
    assert!(
        !args[1].contains(TEXT),
        "the text stays off the command line"
    );
    for word in [
        "--",
        "dangerously",
        "bypass",
        "permission",
        "skip",
        "trust",
        "yes",
    ] {
        assert!(
            !args
                .iter()
                .any(|arg| arg.starts_with(word) || arg.contains(&format!(" {word}"))),
            "{word}: {args:?}"
        );
    }
    let env = wake.record("env").unwrap();
    assert!(
        env.lines()
            .any(|line| line == format!("LANGSPAN_WAKE_ID={}", run.wake_id)),
        "{env}"
    );

    // Its own worktree on its own branch; the root's tree, branch and index
    // are as they were.
    let cwd = PathBuf::from(wake.record("cwd").unwrap().trim());
    assert_eq!(
        cwd,
        fs::canonicalize(wake.state().join("wake-worktrees").join(&run.wake_id)).unwrap()
    );
    let branch = support::git(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(branch.trim(), format!("langspan/wake/{}", run.wake_id));
    assert_eq!(
        support::git(&wake.root(), &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );
    assert_eq!(support::git(&wake.root(), &["status", "--porcelain"]), "");

    // The woken session was given the owner's message in its start
    // briefing, and took it.
    let briefing = wake.record("briefing").unwrap();
    assert!(briefing.contains("Finish the retry test"), "{briefing}");
    let bound = wake.event("wake_bound", |event| {
        matches!(event, Event::WakeBound { .. })
    });
    let Event::WakeBound { session_id, .. } = bound else {
        unreachable!()
    };
    wake.event("the message acknowledged", |event| {
        matches!(event, Event::MessageAcknowledged { message_id, session_id: by, .. }
            if *message_id == run.message_id && *by == session_id)
    });
    // One wake only: the session's message never started another.
    let starts = langspan::ipc::client::call(
        &wake.state(),
        &langspan::protocol::Request::new(
            "e",
            langspan_core::Command::Events {
                after: 0,
                limit: 1000,
            },
        ),
    )
    .unwrap();
    let langspan_core::Outcome::Events { events } = starts.outcome else {
        panic!()
    };
    let started = events
        .iter()
        .filter(|e| matches!(e.event, Event::WakeStarted { .. }))
        .count();
    assert_eq!(started, 1);

    // Its push was refused, however its own settings would have let it run.
    let push = wake.record("push").unwrap();
    assert!(
        push.contains("\"permissionDecision\":\"deny\"") && push.contains("never pushes or lands"),
        "{push}"
    );

    // Its final reply is the wake's answer, left as a handoff in the
    // message's own workspace, and the next session there is briefed on it.
    let answer = wake.event("the wake's handoff", |event| {
        matches!(event, Event::MessageSent { message, .. } if message.message_id.ends_with("-done"))
    });
    let Event::MessageSent { message, .. } = answer else {
        unreachable!()
    };
    assert_eq!(
        (message.workspace_id.as_str(), message.from.as_deref()),
        ("demo", Some(session_id.as_str()))
    );
    assert!(
        message
            .text
            .contains("Its answer: \"Added the retry test. It passes.\""),
        "{message:?}"
    );
    assert!(
        message
            .text
            .contains(&format!("langspan/wake/{}", run.wake_id)),
        "{message:?}"
    );
    let next = serde_json::json!({"hook_event_name": "SessionStart", "session_id": "next-1",
        "cwd": wake.root(), "source": "startup", "transcript_path": "/dev/null"});
    let briefed = support::hook_call(
        &wake.state(),
        "claude-code",
        "demo",
        &wake.root(),
        &[],
        &next,
    );
    let briefed = String::from_utf8_lossy(&briefed.stdout).into_owned();
    assert!(briefed.contains("Added the retry test"), "{briefed}");
}

#[test]
fn a_wake_still_running_at_its_limit_is_stopped_and_recorded_with_its_duration() {
    // A 60-second budget: 3 s at the test's wake second.
    let wake = Wake::start("limit", "hold", &["--after-s", "60", "--run-limit-s", "60"]);
    wake.cli(&["message", "demo", TEXT], &[]);
    let finished = wake.event("wake_finished", |event| ended(event).is_some());
    let ended = ended(&finished).unwrap();
    assert!(
        matches!(
            ended.step,
            WakeStep::Finished {
                result: WakeResult::StoppedAtLimit,
                ..
            }
        ),
        "{ended:?}"
    );
    assert!(ended.duration_ms.is_some_and(|ms| ms >= 3_000), "{ended:?}");
    assert_eq!(
        wake.record("signal").as_deref().map(str::trim),
        Some("term"),
        "stopped with SIGTERM first"
    );
    let pid: i32 = wake.record("pid").unwrap().trim().parse().unwrap();
    support::process_gone(pid);
}

#[test]
fn a_host_that_starts_no_session_or_is_missing_fails_the_wake_and_the_message_waits() {
    let wake = Wake::start("silent", "silent", &["--after-s", "60"]);
    wake.cli(&["message", "demo", TEXT], &[]);
    let failed = wake.event("wake_failed", |event| {
        matches!(event, Event::WakeFailed { .. })
    });
    let first = ended(&failed).unwrap();
    assert!(
        matches!(
            first.step,
            WakeStep::Failed {
                reason: WakeFailure::NoSession,
                exit_code: Some(1),
                ..
            }
        ),
        "{first:?}"
    );
    // No retry: the same message starts nothing more.
    fs::remove_file(wake.base.join("record/args")).unwrap();
    support::holds_for("no second wake", Duration::from_secs(2), || {
        wake.record("args").is_none()
    });

    // A host that is gone starts nothing and says so.
    fs::remove_file(wake.base.join("bin/claude")).unwrap();
    wake.cli(&["message", "demo", "Then update the changelog."], &[]);
    wake.event("wake_failed host_missing", |event| {
        ended(event).is_some_and(|ended| {
            matches!(
                ended.step,
                WakeStep::Failed {
                    reason: WakeFailure::HostMissing,
                    ..
                }
            )
        })
    });
    assert!(wake.record("args").is_none(), "no host process started");
}

/// In process: the MCP server serves exactly `TOOL_NAMES`
/// (`tests/mcp.rs`), and none of them can turn wake on, change it or start
/// one, so an agent can't raise its own autonomy through MCP.
#[test]
fn no_mcp_tool_enables_changes_or_starts_a_wake() {
    for name in langspan::mcp::TOOL_NAMES {
        assert!(!name.contains("wake"), "{name}");
    }
    assert!(langspan::mcp::compare_tool_names(["langspan_wake_enable"]).is_err());
}
