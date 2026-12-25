#![cfg(unix)]
//! Observations the coordinator never got, kept and sent again at the next
//! hook run that reaches it (ADR 0014). A real daemon that is really stopped
//! or stopped answering, the real hook executable and a real Git repository.

use crate::support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command as Process, Stdio},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";

struct Fixture {
    hooks_ask: PathBuf,
    autostart: &'static str,
    base: PathBuf,
    child: Option<support::Owned>,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    detail: String,
    context: Option<String>,
    stderr: String,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-spool");
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "a line\n").unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["add", "a.txt"]);
        git(
            &work,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "start",
            ],
        );
        let mut fixture = Self {
            hooks_ask: base.join("state"),
            autostart: "off",
            base,
            child: None,
        };
        fixture.start();
        fixture
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn start(&mut self) {
        assert!(self.child.is_none());
        self.child = Some(support::coordinator(&self.state()));
    }

    /// The daemon really stops: the process has exited and its socket is gone.
    fn stop(&mut self) {
        self.child.take().unwrap().stop();
        let _ = fs::remove_file(self.state().join("daemon.sock"));
    }

    /// Send the daemon a signal, such as `STOP` or `CONT`.
    fn signal(&self, signal: &str) {
        let pid = self.child.as_ref().unwrap().id().to_string();
        let status = Process::new("kill")
            .args([&format!("-{signal}"), &pid])
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    fn events(&self) -> Vec<Value> {
        let (code, text) = self.cli(&["events", "--limit", "1000", "--json"]);
        assert_eq!(code, 0, "{text}");
        let value: Value = serde_json::from_str(&text).unwrap();
        value["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["event"].clone())
            .collect()
    }

    /// The recorded observations of tool calls by `session` of `path`.
    fn observations(&self, session: &str, path: &str) -> Vec<Value> {
        self.events()
            .into_iter()
            .filter(|event| event["type"] == "operation_observed")
            .map(|event| event["observation"].clone())
            .filter(|observation| {
                observation["session_id"] == format!("claude-code.{session}")
                    && observation["paths"] == json!([path])
            })
            .collect()
    }

    fn spool(&self) -> Vec<Value> {
        let Ok(entries) = fs::read_dir(self.state().join("spool")) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .map(|path| serde_json::from_slice(&fs::read(path).unwrap()).unwrap())
            .collect()
    }

    fn run(&self, event: Value, budget_ms: u64) -> Run {
        self.run_with(&[], event, budget_ms)
    }

    /// A hook run with the install's own options, such as `--presence off`.
    fn run_with(&self, extra: &[&str], event: Value, budget_ms: u64) -> Run {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", self.autostart)
            .args(["hook", "claude-code", "--state-dir"])
            .arg(&self.hooks_ask)
            .args(["--budget-ms", &budget_ms.to_string()])
            .args(extra)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", crate::support::GIT_SETTINGS)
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
        let stdout = String::from_utf8(output.stdout).unwrap();
        let reply: Option<Value> = serde_json::from_str(&stdout).ok();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            context: reply
                .as_ref()
                .and_then(|reply| reply["hookSpecificOutput"]["additionalContext"].as_str())
                .map(str::to_owned),
            stderr,
        }
    }

    /// A Claude Code `Write` hook event of `file`.
    /// No automatic Read: these tests often run while the daemon is down, and
    /// a Read kept to send again would inflate the superseded count. Callers
    /// that need an admitted write of a present file record a Read themselves
    /// (or accept the one-time unread refusal).
    fn write(&self, session: &str, phase: &str, call: &str, file: &str) -> Run {
        let path = self.work().join(file);
        self.run(
            json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Write", "tool_use_id": call,
                "tool_input": {"file_path": path, "content": "x\n"},
            }),
            4_000,
        )
    }

    fn prompt(&self, session: &str) -> Run {
        self.run(
            json!({"session_id": session, "cwd": self.work(),
                   "hook_event_name": "UserPromptSubmit", "prompt": "continue"}),
            2_000,
        )
    }

    /// Alice's whole `Write` of `file`, whose PostToolUse finds the daemon
    /// really stopped. The daemon is started again afterwards.
    fn write_while_stopped(&mut self, call: &str, file: &str) {
        assert_eq!(
            self.write(ALICE, "PreToolUse", call, file).coverage,
            "admitted"
        );
        fs::write(self.work().join(file), format!("{call}\n")).unwrap();
        self.stop();
        let down = self.write(ALICE, "PostToolUse", call, file);
        assert_eq!(down.coverage, "unavailable", "{down:?}");
        assert!(down.detail.contains("kept to send again"), "{down:?}");
        self.start();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            let _ = Process::new("kill")
                .args(["-CONT", &child.id().to_string()])
                .status();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn an_edit_finished_while_the_coordinator_was_down_is_recorded_once_at_the_next_hook_run() {
    let mut f = Fixture::new();
    f.write_while_stopped("alice-1", "b.txt");
    assert_eq!(f.spool().len(), 1, "the observation is kept");
    let mode = fs::metadata(f.state().join("spool"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(f.observations(ALICE, "b.txt").is_empty());

    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert_eq!(next.coverage, "admitted", "{next:?}");
    assert!(
        next.detail.contains("1 earlier observation(s) sent again"),
        "{next:?}"
    );
    assert!(f.spool().is_empty(), "nothing is owed any more");
    let recorded = f.observations(ALICE, "b.txt");
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["lease_relation"], "invalidated");

    let again = f.write(BOB, "PreToolUse", "bob-2", "d.txt");
    assert!(!again.detail.contains("sent again"), "{again:?}");
    assert_eq!(f.observations(ALICE, "b.txt").len(), 1);
    let context = f.prompt(BOB).context.unwrap_or_default();
    assert!(context.contains(r#"edited: "b.txt""#), "{context}");
    let read = f.run(
        json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Read", "tool_use_id": "alice-2-read",
            "tool_input": {"file_path": f.work().join("b.txt")},
        }),
        2_000,
    );
    assert_eq!(read.coverage, "read_recorded", "{read:?}");
    let own = f.write(ALICE, "PreToolUse", "alice-2", "b.txt");
    assert_eq!(own.coverage, "admitted", "{own:?}");
    assert!(
        own.detail.contains("source version current")
            || own.detail.contains("not compared for 1 file"),
        "{own:?}"
    );
}

#[test]
fn hooks_go_on_while_a_start_carries_an_older_store_along_and_a_kill_there_costs_nothing() {
    let mut f = Fixture::new();
    let admitted = f.write(ALICE, "PreToolUse", "alice-1", "b.txt");
    assert_eq!(admitted.coverage, "admitted");
    fs::write(f.work().join("b.txt"), "x\n").unwrap();
    f.stop();
    let state = f.state();
    let store = || rusqlite::Connection::open(state.join("state.sqlite3")).unwrap();
    store().pragma_update(None, "user_version", 10).unwrap();
    let held = || -> (i64, i64, String) {
        let sql = "SELECT (SELECT user_version FROM pragma_user_version), max(seq),
                          (SELECT digest FROM events ORDER BY seq DESC LIMIT 1) FROM events";
        let row = store().query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        row.unwrap()
    };
    let before = held();
    f.autostart = "on";
    let gate = [("LANGSPAN_TEST_CARRY_GATE", "1")];
    for killed in [true, false] {
        f.child = Some(support::coordinator_not_awaited(&state, &gate));
        let carrying = support::fixture_entered(&state, "carrying");
        let of_the_start = |run: &Run| {
            assert!(carrying.exists(), "answered while the store is worked out");
            assert_eq!(run.coverage, "unavailable", "{run:?}");
            let why = "another_coordinator_holds_the_lock";
            assert!(run.stderr.contains(why), "{run:?}");
        };
        let edit = f.write(BOB, "PreToolUse", &format!("bob-{killed}"), "c.txt");
        of_the_start(&edit);
        let told = edit.context.unwrap_or_default();
        let away = told.contains("your edits are not coordinated");
        assert_eq!(away, killed, "said once: {told}");
        of_the_start(&f.write(ALICE, "PostToolUse", "alice-1", "b.txt"));
        assert_eq!(f.spool().len(), 1);
        if killed {
            f.stop();
            fs::remove_file(&carrying).unwrap();
            assert_eq!(held(), before);
        } else {
            support::release_fixture(&carrying);
            support::daemon_started(&state, f.child.as_mut().unwrap());
        }
    }
    assert_eq!(held().0, 11);
    let next = f.write(BOB, "PreToolUse", "bob-1", "d.txt");
    assert!(next.detail.contains("1 earlier"), "{next:?}");
    f.write(BOB, "PreToolUse", "bob-2", "e.txt");
    assert_eq!(f.observations(ALICE, "b.txt").len(), 1);
    assert!(f.spool().is_empty());
}

#[test]
fn an_edit_in_a_sessions_second_repository_is_kept_and_recorded_there() {
    let mut f = Fixture::new();
    f.prompt(ALICE);
    let second = f.base.join("second");
    fs::create_dir(&second).unwrap();
    git(&second, &["init", "-q"]);
    let write = |f: &Fixture, phase: &str| {
        f.run(
            json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Write", "tool_use_id": "alice-1",
                "tool_input": {"file_path": second.join("b.txt"), "content": "x\n"},
            }),
            2_000,
        )
    };
    assert_eq!(write(&f, "PreToolUse").coverage, "admitted");
    fs::write(second.join("b.txt"), "x\n").unwrap();
    f.stop();
    let down = write(&f, "PostToolUse");
    assert!(down.detail.contains("kept to send again"), "{down:?}");
    f.start();
    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert!(next.detail.contains("sent again"), "{next:?}");
    let recorded: Vec<Value> = f
        .events()
        .into_iter()
        .filter(|event| event["type"] == "operation_observed")
        .collect();
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let session = recorded[0]["observation"]["session_id"].as_str().unwrap();
    assert!(
        session.starts_with(&format!("claude-code.{ALICE}.w")),
        "{session}"
    );
}

#[test]
fn a_report_whose_workspace_was_not_answered_is_kept_and_not_sent_under_a_guess() {
    let mut f = Fixture::new();
    let second = f.base.join("second");
    fs::create_dir(&second).unwrap();
    git(&second, &["init", "-q"]);
    let words = ["workspace", "add", "app", second.to_str().unwrap()];
    assert_eq!(f.cli(&[&words[..], &["--request-id", "add"]].concat()).0, 0);
    fs::write(second.join("b.txt"), "x\n").unwrap();

    let front = f.base.join("front");
    fs::create_dir(&front).unwrap();
    fs::set_permissions(&front, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = front.join("daemon.sock");
    let door = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let real = f.state().join("daemon.sock");
    std::thread::spawn(move || {
        let mut never_answered = None;
        for mut caller in door.incoming().flatten() {
            let mut asked = [0; 4096];
            let read = std::io::Read::read(&mut caller, &mut asked).unwrap_or(0);
            if read == 0 {
                continue;
            }
            if never_answered.is_none() {
                never_answered = Some(caller);
                continue;
            }
            let there = std::os::unix::net::UnixStream::connect(&real).unwrap();
            let (mut from, mut to) = (caller.try_clone().unwrap(), there.try_clone().unwrap());
            to.write_all(&asked[..read]).unwrap();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(std::net::Shutdown::Write);
            });
            let _ = std::io::copy(&mut &there, &mut &caller);
            let _ = caller.shutdown(std::net::Shutdown::Both);
        }
    });
    f.hooks_ask = front;
    let write = |session: &str, phase: &str, call: &str, file: &str| {
        let event = json!({
            "session_id": session, "cwd": second, "hook_event_name": phase,
            "tool_name": "Write", "tool_use_id": call,
            "tool_input": {"file_path": second.join(file), "content": "x\n"},
        });
        f.run(event, 2_000)
    };
    let guessed = write(CAROL, "PostToolUse", "carol-1", "b.txt");
    assert!(guessed.detail.contains("kept to send again"), "{guessed:?}");
    let next = write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert!(next.detail.contains("sent again"), "{next:?}");
    assert_eq!(f.observations(CAROL, "b.txt").len(), 1);
}

#[test]
fn a_kept_report_this_build_cannot_read_is_dropped_with_a_line_that_counts_it() {
    let mut f = Fixture::new();
    f.write_while_stopped("alice-1", "b.txt");
    let spool = f.state().join("spool");
    let path = fs::read_dir(&spool)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut entry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    entry["presence"] = json!({"shown": true, "window_ms": 600_000});
    fs::write(&path, entry.to_string()).unwrap();

    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert_eq!(next.coverage, "admitted", "{next:?}");
    assert!(f.spool().is_empty());
    let line = r#"{"event":"kept_reports_not_read","count":1}"#;
    assert_eq!(next.stderr.matches(line).count(), 1, "{next:?}");
}

#[test]
fn an_observation_older_than_an_hour_is_dropped_unsent() {
    let mut f = Fixture::new();
    f.write_while_stopped("alice-1", "b.txt");
    let spool = f.state().join("spool");
    let path = fs::read_dir(&spool)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut entry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let hour_and_a_bit = 3_600_000 + 60_000;
    for clock in ["created_ms", "created_wall_ms"] {
        let at = entry[clock].as_u64().unwrap();
        entry[clock] = json!(at.saturating_sub(hour_and_a_bit));
    }
    fs::write(&path, entry.to_string()).unwrap();

    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert_eq!(next.coverage, "admitted", "{next:?}");
    assert!(next.detail.contains("1 too old to send"), "{next:?}");
    assert!(f.spool().is_empty(), "the old entry is dropped");
    assert!(f.observations(ALICE, "b.txt").is_empty(), "and never sent");
}

#[test]
fn an_entry_is_tried_three_times_at_most_and_each_try_is_counted_before_sending() {
    let mut f = Fixture::new();
    f.write_while_stopped("alice-1", "b.txt");
    f.signal("STOP");
    for tries in 1..=3 {
        let run = f.run(
            json!({
                "session_id": BOB, "cwd": f.work(), "hook_event_name": "PostToolUse",
                "tool_name": "Write", "tool_use_id": format!("bob-{tries}"),
                "tool_input": {"file_path": f.work().join("c.txt"), "content": "x\n"},
                "tool_response": {"type": "update"},
            }),
            800,
        );
        assert_eq!(run.coverage, "timeout", "{run:?}");
        let mut spool = f.spool();
        spool.retain(|entry| entry["host_session"] == ALICE);
        if tries < 3 {
            assert_eq!(spool.len(), 1, "after try {tries}");
            assert_eq!(spool[0]["tries"], tries, "after try {tries}");
        } else {
            assert!(spool.is_empty(), "its last try spent, it is owed no longer");
            let told = run.context.unwrap_or_default();
            assert!(
                told.contains("could not pass on 1 earlier report"),
                "{told}"
            );
        }
    }
    f.signal("CONT");
    let (code, _) = f.cli(&["status", "--json"]);
    assert_eq!(code, 0);
    assert!(f.observations(ALICE, "b.txt").len() <= 1);
    let owed = f.spool();
    assert!(
        owed.iter().all(|entry| entry["host_session"] == BOB),
        "and it is not sent again: {owed:?}"
    );
}

#[test]
fn a_spooled_report_superseded_by_a_live_one_is_dropped_and_not_sent_again() {
    let mut f = Fixture::new();
    assert_eq!(
        f.write(ALICE, "PreToolUse", "alice-1", "b.txt").coverage,
        "admitted"
    );
    fs::write(f.work().join("b.txt"), "one\n").unwrap();
    f.stop();
    assert_eq!(
        f.write(ALICE, "PostToolUse", "alice-1", "b.txt").coverage,
        "unavailable"
    );
    f.write(ALICE, "PreToolUse", "alice-2", "b.txt");
    fs::write(f.work().join("b.txt"), "two\n").unwrap();
    f.write(ALICE, "PostToolUse", "alice-2", "b.txt");
    assert_eq!(f.spool().len(), 1, "{:?}", f.spool());
    f.write(ALICE, "PreToolUse", "alice-3", "b.txt");
    fs::write(f.work().join("b.txt"), "three\n").unwrap();
    f.start();
    let live = f.write(ALICE, "PostToolUse", "alice-3", "b.txt");
    assert!(
        live.coverage.starts_with("observed") || live.coverage == "late_observation",
        "{live:?}"
    );
    assert!(live.detail.contains("1 superseded"), "{live:?}");
    assert!(f.spool().is_empty());
    let recorded = f.observations(ALICE, "b.txt");
    assert_eq!(recorded.len(), 1, "only the live report: {recorded:?}");
}

#[test]
fn a_shell_commands_changes_found_while_the_coordinator_was_down_are_recorded_once() {
    let mut f = Fixture::new();
    let bash = |f: &Fixture, phase: &str| {
        f.run(
            json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": "alice-sh",
                "tool_input": {"command": "for f in e.tx*; do printf 1 > $f; done"},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
            }),
            4_000,
        )
    };
    assert_eq!(bash(&f, "PreToolUse").coverage, "shell_observing");
    fs::write(f.work().join("e.txt"), "1").unwrap();
    f.stop();
    let down = bash(&f, "PostToolUse");
    assert_eq!(down.coverage, "unavailable", "{down:?}");
    assert!(down.detail.contains("kept to send again"), "{down:?}");
    f.start();
    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert!(
        next.detail.contains("1 earlier observation(s) sent again"),
        "{next:?}"
    );
    assert_eq!(f.observations(ALICE, "e.txt").len(), 1);
    f.write(BOB, "PreToolUse", "bob-2", "d.txt");
    assert_eq!(f.observations(ALICE, "e.txt").len(), 1, "recorded once");
}

#[test]
fn a_report_sent_again_is_not_counted_as_a_command_nobody_saw() {
    let mut f = Fixture::new();
    let bash = |f: &Fixture, phase: &str, call: &str| {
        f.run(
            json!({
                "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": "make thing"},
                "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
            }),
            4_000,
        )
    };
    let kept = ["kept-1", "kept-2", "kept-3"];
    for call in kept {
        assert_eq!(bash(&f, "PreToolUse", call).coverage, "shell_observing");
    }
    fs::write(f.work().join("e.txt"), "1").unwrap();
    f.stop();
    for call in kept {
        let down = bash(&f, "PostToolUse", call);
        assert!(down.detail.contains("kept to send again"), "{down:?}");
    }
    f.start();
    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert!(
        next.detail.contains("3 earlier observation(s) sent again"),
        "{next:?}"
    );
    let many = f.work().join("many");
    fs::create_dir(&many).unwrap();
    for n in 0..1025 {
        fs::write(many.join(n.to_string()), "").unwrap();
    }
    let told: Vec<bool> = (1..=6)
        .map(|n| {
            let call = format!("live-{n}");
            assert_eq!(bash(&f, "PreToolUse", &call).coverage, "shell_unobserved");
            let after = bash(&f, "PostToolUse", &call).context.unwrap_or_default();
            after.contains("could not see what your last 5")
        })
        .collect();
    assert_eq!(told, [false, false, false, false, true, false]);
}

#[test]
fn a_kept_read_is_sent_again_and_its_version_recorded() {
    let mut f = Fixture::new();
    let (code, text) = f.cli(&[
        "workspace",
        "add",
        "work",
        f.work().to_str().unwrap(),
        "--request-id",
        "register-work",
    ]);
    assert_eq!(code, 0, "{text}");
    f.stop();
    let down = f.run_with(
        &[],
        json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Read", "tool_use_id": "alice-read",
            "tool_input": {"file_path": f.work().join("a.txt")},
            "tool_response": {"type": "text", "file": {"filePath": f.work().join("a.txt"), "content": "a line\n"}},
        }),
        2_000,
    );
    assert_eq!(down.coverage, "unavailable", "{down:?}");
    assert!(down.detail.contains("kept to send again"), "{down:?}");
    f.start();
    let next = f.write(BOB, "PreToolUse", "bob-1", "c.txt");
    assert!(
        next.detail.contains("1 earlier observation(s) sent again"),
        "{next:?}"
    );
    let (code, text) = f.cli(&["status", "--json"]);
    assert_eq!(code, 0, "{text}");
    let status: Value = serde_json::from_str(&text).unwrap();
    let state = &status["outcome"]["state"];
    let alice = format!("claude-code.{ALICE}");
    let activity = &state["activity"][&alice];
    assert!(
        activity["known"]
            .as_array()
            .unwrap()
            .iter()
            .any(|known| known["path"] == "a.txt"),
        "{activity}"
    );
}
