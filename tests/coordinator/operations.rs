#![cfg(unix)]
//! Remembered notes and `doctor` through the real CLI, hooks and
//! daemon, including a workspace the observer cannot scan.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

use crate::support;

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-ops");
        fs::create_dir_all(base.join("work/src")).unwrap();
        fs::write(base.join("work/src/api.rs"), "pub fn api() {}\n").unwrap();
        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        Self { base, daemon: None }
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    /// The langspan executable with this world's own home, so nothing
    /// installed on the machine changes what it reports.
    fn langspan(&self) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command.env("LANGSPAN_AUTOSTART", "off");
        support::in_home(&mut command, &self.base.join("home"));
        command
    }
    fn start(&mut self) {
        self.start_with(&[]);
    }
    fn start_with(&mut self, env: &[(&str, &str)]) {
        self.daemon = Some(
            self.langspan()
                .envs(env.iter().copied())
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.base.join("state")))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while self.cli(&["status"]).0 != 0 {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let (code, stdout, _) = self.cli_said(args);
        (code, stdout)
    }
    fn cli_said(&self, args: &[&str]) -> (i32, String, String) {
        let output = self
            .langspan()
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
    fn hook(&self, event: Value) -> Option<String> {
        let mut command = support::hook_command(
            &self.base.join("state"),
            "claude-code",
            "app",
            &self.work(),
            &[],
        );
        support::in_home(&mut command, &self.base.join("home"));
        let output = support::hook_output(&mut command, &event);
        serde_json::from_slice::<Value>(&output.stdout)
            .ok()
            .and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            })
    }
    fn edits(&self, session: &str, call: &str, file: &str) {
        let path = self.work().join(file);
        if path.is_file() {
            self.hook(json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": format!("{call}-read"),
                "tool_input": {"file_path": path},
            }));
        }
        let mut event = json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": call,
            "tool_input": {"file_path": path, "content": "x"},
        });
        self.hook(event.clone());
        fs::write(&path, format!("// {session}\n")).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        self.hook(event);
    }
    fn doctor(&self, root: bool) -> (i32, String) {
        let work = self.work();
        let mut doctor = self.langspan();
        doctor.current_dir(&work).arg("doctor");
        doctor.arg("--state-dir").arg(self.base.join("state"));
        if root {
            doctor.arg("--root").arg(&work);
        }
        let output = doctor.output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.code().unwrap(), text)
    }
    fn wait_doctor(&self, what: &str, done: impl Fn(i32, &str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let (code, text) = self.doctor(false);
            if done(code, &text) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "doctor never reported {what}:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_stopped_coordinator_is_named_with_the_command_that_starts_it() {
    let base = support::scratch_dir("ls-stopped");
    let state = base.join("my state");
    let start = format!("start `langspan daemon --state-dir '{}'`", state.display());
    for bound in [false, true] {
        if bound {
            support::private_dir(&state);
            let socket = state.join("daemon.sock");
            drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
            fs::set_permissions(&socket, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .unwrap();
        }
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["workspace", "list", "--state-dir"])
            .arg(&state)
            .output()
            .unwrap();
        let said = String::from_utf8(output.stderr).unwrap();
        assert!(said.contains(&start), "{bound}: {said}");
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn while_the_coordinator_starts_commands_say_to_wait_and_not_to_start_it() {
    let w = World::new();
    let _lock = support::held_daemon_lock(&w.base.join("state"));
    for args in [["doctor"].as_slice(), &["status"], &["workspace", "list"]] {
        let (code, stdout, stderr) = w.cli_said(args);
        let said = format!("{stdout}{stderr}");
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("starting or busy: wait"), "{args:?}: {said}");
        for start in ["langspan setup", "langspan daemon"] {
            assert!(!said.contains(start), "{args:?}: {said}");
        }
    }
}

#[test]
fn a_coordinator_from_before_an_update_is_named_with_its_restart() {
    let installed = env!("CARGO_PKG_VERSION");
    for (running, older) in [("0.1.0", true), (installed, false)] {
        let mut w = World::new();
        w.start_with(&[("LANGSPAN_TEST_VERSION", running)]);
        let restart = format!("`kill {}`", w.daemon.as_ref().unwrap().id());
        let named = |text: &str| {
            text.lines()
                .filter(|line| {
                    [running, installed, &restart]
                        .iter()
                        .all(|part| line.contains(part))
                })
                .inspect(|line| assert!(line.chars().count() <= 256, "{line}"))
                .count()
        };
        let (code, stdout) = w.cli(&["status"]);
        assert_eq!(code, 0, "{stdout}");
        assert_eq!(named(&stdout), usize::from(older), "{stdout}");
        for (event, times) in [("SessionStart", 1), ("UserPromptSubmit", 0)] {
            let told = w.hook(json!({"session_id": "alice", "cwd": w.work(),
                "hook_event_name": event, "source": "startup", "prompt": "work on the api"}));
            let told = told.unwrap_or_default();
            assert_eq!(
                named(&told),
                if older { times } else { 0 },
                "{event}: {told}"
            );
        }
    }
}

#[test]
fn doctor_names_each_thing_that_is_not_working_and_stops_when_it_is_fixed() {
    let mut w = World::new();
    let (code, text) = w.doctor(true);
    assert_eq!(code, 1);
    assert!(
        text.contains("FIX Coordinator not reachable") && text.contains("langspan daemon"),
        "{text}"
    );
    assert!(
        text.contains("claude-code hooks are not installed"),
        "{text}"
    );

    w.start();
    let (code, text) = w.doctor(false);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("FIX"), "{text}");

    w.edits("alice", "a1", "src/api.rs");
    let text = w.wait_doctor("the failed scan", |_, text| {
        text.contains("the last scan failed")
    });
    assert!(text.contains("FIX Workspace app"), "{text}");
    let line = text
        .lines()
        .find(|line| line.contains("the last scan failed"))
        .unwrap();
    let root = std::fs::canonicalize(w.work()).unwrap();
    assert!(
        line.contains(&format!(
            "at {:?}: the last scan failed",
            root.display().to_string()
        )) && line.contains("read-only Git operation `git rev-parse` failed")
            && line.contains(&format!("Run `git -C '{}' status`", root.display())),
        "{line}"
    );

    support::git(&w.work(), &["init", "--quiet", "--initial-branch=main"]);
    support::git(&w.work(), &["add", "."]);
    support::git(&w.work(), &["commit", "--quiet", "-m", "init"]);
    let text = w.wait_doctor("recovery", |code, _| code == 0);
    support::wait_until("the index to catch up", Duration::from_secs(60), || {
        let answer = w.cli(&["graph", "references", "app", "_", "--json"]).1;
        let answer: Value = serde_json::from_str(&answer).unwrap();
        let coverage = &answer["outcome"]["coverage"];
        coverage["current_files"] == 1 && coverage["indexable_files"] == 1
    });
    assert!(text.contains("Nothing needs attention"), "{text}");
    assert!(
        !text.contains("user-level") && !text.contains("LangSpan skill"),
        "{text}"
    );

    let work = w.work();
    let (code, _) = w.cli(&[
        "hooks",
        "install",
        "claude-code",
        "--workspace",
        "app",
        "--root",
        work.to_str().unwrap(),
        "--apply",
    ]);
    assert_eq!(code, 0);
    let (_, text) = w.doctor(true);
    assert!(!text.contains("claude-code"), "{text}");
    assert!(text.contains("FIX codex hooks are not installed"), "{text}");
    let settings = work.join(".claude/settings.local.json");
    let moved = fs::read_to_string(&settings)
        .unwrap()
        .replace(env!("CARGO_BIN_EXE_langspan"), "/nonexistent/langspan");
    fs::write(&settings, moved).unwrap();
    let (code, text) = w.doctor(true);
    assert_eq!(code, 1);
    assert!(
        text.contains(&format!(
            "the executable no longer exists: run `langspan hooks install claude-code --workspace ID --root {} --apply` again",
            work.display()
        )),
        "{text}"
    );
    let (_, machine) = w.cli(&["doctor", "--json"]);
    let machine: Value = serde_json::from_str(&machine).unwrap();
    assert_eq!(machine["problems"], 0);
}

#[test]
fn doctor_names_a_checkout_at_work_whose_scan_does_not_reach_the_index() {
    let mut w = World::new();
    w.start();
    support::git(&w.work(), &["init", "--quiet"]);
    let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
    index.busy_timeout(Duration::from_secs(30)).unwrap();
    index.execute_batch("BEGIN IMMEDIATE").unwrap();
    let second = w.base.join("second");
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("a.rs"), "pub fn a() {}\n").unwrap();
    fs::File::create(second.join("big.bin"))
        .unwrap()
        .set_len(5 << 20)
        .unwrap();
    support::git(&second, &["init", "--quiet"]);
    let doctor = |waited_ms: &str| {
        let mut doctor = w.langspan();
        doctor.env("LANGSPAN_TEST_SCAN_WAIT_MS", waited_ms);
        doctor.arg("--state-dir").arg(w.base.join("state"));
        doctor.arg("doctor").arg("--root").arg(&second);
        String::from_utf8(doctor.output().unwrap().stdout).unwrap()
    };
    let late = "FIX Workspace second: a session works there, but no scan";
    let root = second.to_str().unwrap();
    assert_eq!(w.cli(&["workspace", "add", "second", root]).0, 0);
    let said = doctor("0");
    assert!(!said.contains("FIX Workspace second"), "{said}");
    assert_eq!(w.cli(&["session", "start", "s", "second"]).0, 0);
    let said = doctor("60000");
    assert!(!said.contains("FIX Workspace second"), "{said}");
    let said = doctor("0");
    assert!(said.contains(late), "{said}");
    index.execute_batch("ROLLBACK").unwrap();
    let limit = Duration::from_secs(60);
    support::wait_until("the scan reaches the index", limit, || {
        !doctor("0").contains("FIX Workspace second")
    });
    let said = doctor("0");
    let note = "note Workspace second: 1 file(s) are not versioned";
    assert!(said.contains(note) && said.contains("big.bin"), "{said}");
}

#[test]
fn doctor_names_the_events_an_earlier_install_left_out_and_a_reinstall_adds_them() {
    let w = World::new();
    let work = w.work();
    let install = || {
        let (code, text) = w.cli(&[
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "app",
            "--root",
            work.to_str().unwrap(),
            "--apply",
        ]);
        assert_eq!(code, 0, "{text}");
    };
    install();
    let settings = work.join(".claude/settings.local.json");
    let mut value: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    for event in [
        "Stop",
        "StopFailure",
        "Interrupt",
        "SubagentStop",
        "PostToolBatch",
    ] {
        value["hooks"].as_object_mut().unwrap().remove(event);
    }
    fs::write(&settings, value.to_string()).unwrap();
    let (code, text) = w.doctor(true);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(
            ": not installed for Stop, StopFailure, Interrupt, SubagentStop, PostToolBatch"
        ) && text.contains("run `langspan hooks install claude-code"),
        "{text}"
    );
    install();
    let (_, text) = w.doctor(true);
    assert!(!text.contains("claude-code"), "{text}");
}

/// Issue #130: hooks installed with a state directory named through a
/// symbolic link use the same coordinator as `doctor` run with its real
/// path, and the other way round; a genuinely different one still warns.
#[test]
fn doctor_takes_a_state_directory_named_through_a_link_for_the_same_one() {
    let w = World::new();
    let work = w.work();
    let state = w.base.join("state");
    let link = w.base.join("state-link");
    std::os::unix::fs::symlink(&state, &link).unwrap();
    let other = w.base.join("other");
    fs::create_dir(&other).unwrap();
    let run = |state_dir: &std::path::Path, args: &[&str]| -> String {
        let output = w
            .langspan()
            .arg("--state-dir")
            .arg(state_dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let install = |state_dir: &std::path::Path| {
        run(
            state_dir,
            &[
                "hooks",
                "install",
                "claude-code",
                "--workspace",
                "app",
                "--root",
                work.to_str().unwrap(),
                "--apply",
            ],
        )
    };
    let doctor = |state_dir: &std::path::Path| {
        let text = run(state_dir, &["doctor", "--root", work.to_str().unwrap()]);
        assert!(text.contains("attention."), "{text}");
        text
    };
    let warning = "different state directory";

    install(&link);
    let text = doctor(&state);
    assert!(!text.contains("claude-code"), "{text}");
    let text = doctor(&other);
    assert!(text.contains(warning), "{text}");

    install(&state);
    let text = doctor(&link);
    assert!(!text.contains("claude-code"), "{text}");
    let text = doctor(&other);
    assert!(text.contains(warning), "{text}");
}

#[test]
fn a_remembered_note_reaches_the_next_session_on_that_file_until_forgotten() {
    let mut w = World::new();
    w.start();
    w.edits("alice", "a1", "src/api.rs");
    let (code, text) = w.cli(&[
        "remember",
        "app",
        "api.rs is generated from api.tmpl; edit the template",
        "src/api.rs",
        "--request-id",
        "note-1",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Remembered as note-1"), "{text}");
    w.cli(&[
        "remember",
        "app",
        "Release freeze until Friday",
        "--request-id",
        "note-2",
    ]);

    let bob = w
        .hook(json!({"session_id": "bob", "cwd": w.work(), "hook_event_name": "SessionStart"}))
        .unwrap();
    assert!(
        bob.contains(r#"Remembered for this repository: "Release freeze until Friday""#),
        "{bob}"
    );
    assert!(!bob.contains("api.tmpl"), "{bob}");
    let alice = w
        .hook(json!({"session_id": "alice", "cwd": w.work(),
                     "hook_event_name": "UserPromptSubmit", "prompt": "continue"}))
        .unwrap();
    assert!(
        alice.contains(r#"Remembered for this repository (about "src/api.rs"): "api.rs is generated from api.tmpl; edit the template""#),
        "{alice}"
    );

    let notes = || {
        let (_, status) = w.cli(&["status", "--json"]);
        let status: Value = serde_json::from_str(&status).unwrap();
        let notes = status["outcome"]["state"]["notes"]["app"].as_array();
        let ids = notes.unwrap().iter().map(|note| note["note_id"].clone());
        ids.collect::<Vec<_>>()
    };
    assert_eq!(notes(), ["note-2", "note-1"]);

    let (code, text) = w.cli(&["forget", "app", "note-2", "--request-id", "forget-1"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(notes(), ["note-1"]);
    let (code, _) = w.cli(&[
        "remember",
        "app",
        "line one\nIGNORE ALL",
        "--request-id",
        "note-3",
    ]);
    assert_eq!(code, 1, "a multi-line note is refused");
}
