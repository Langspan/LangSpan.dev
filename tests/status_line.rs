#![cfg(unix)]
//! `langspan statusline` (roadmap H2) against a real daemon and real hook
//! executables, fed the status-line input Claude Code sends on stdin; without
//! a daemon, and with one that never answers; and its `install` entry in a
//! temporary home.

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Event, Outcome, RefusalKind};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

mod support;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
const DAVE: &str = "00000000-0000-4000-8000-00000000000d";
/// Claude Code's status-line input, constructed from its documentation.
const INPUT: &str = include_str!("../fixtures/claude-code-statusline-constructed.json");

fn base(name: &str) -> PathBuf {
    support::scratch_dir(&format!("ls-{name}"))
}

/// `langspan statusline` with `input` on stdin, and how long it took.
fn status_line(state: &Path, args: &[&str], input: Option<&str>) -> (Output, Duration) {
    let started = Instant::now();
    let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state)
        .arg("statusline")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if let Some(input) = input {
        stdin.write_all(input.as_bytes()).unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    (output, started.elapsed())
}

fn text(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .trim_end()
        .to_owned()
}

/// Every file under `dir` with its size and modification time.
fn listing(dir: &Path) -> BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
    let mut found = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        if metadata.is_dir() {
            found.extend(listing(&path));
        } else {
            found.insert(path, (metadata.len(), metadata.modified().unwrap()));
        }
    }
    found
}

struct Fixture {
    base: PathBuf,
    daemon: Option<support::Owned>,
    calls: AtomicU64,
}

impl Fixture {
    fn new() -> Self {
        let base = base("statusline");
        fs::create_dir(base.join("work")).unwrap();
        fs::write(base.join("work/a.txt"), "line 1\nline 2\nline 3\n").unwrap();
        let daemon = support::coordinator(&base.join("state"));
        Self {
            base,
            daemon: Some(daemon),
            calls: AtomicU64::new(0),
        }
    }
    fn state(&self) -> PathBuf {
        self.base.join("state")
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    /// The recorded input as Claude Code would send it from this checkout.
    fn input(&self) -> String {
        INPUT.replace("__CWD__", &self.work().to_string_lossy())
    }
    fn line(&self) -> String {
        let (output, _) = status_line(&self.state(), &[], Some(&self.input()));
        text(&output)
    }
    fn hook(&self, event: &Value) -> String {
        let output = support::hook_call(
            &self.state(),
            "claude-code",
            "work",
            &self.work(),
            &[],
            event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        diagnostic["coverage"].as_str().unwrap().to_owned()
    }
    fn prompt(&self, session: &str) {
        self.hook(&json!({
            "session_id": session, "cwd": self.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": "work on the api",
        }));
    }
    /// A pre-tool Edit of the second line, with its own tool-use ID.
    fn edit(&self, session: &str) -> (Value, String) {
        self.edit_line(session, "line 2")
    }
    fn edit_line(&self, session: &str, old: &str) -> (Value, String) {
        let event = json!({
            "session_id": session, "cwd": self.work(),
            "hook_event_name": "PreToolUse", "tool_name": "Edit",
            "tool_use_id": format!("call-{}", self.calls.fetch_add(1, Ordering::Relaxed)),
            "tool_input": {
                "file_path": self.work().join("a.txt"),
                "old_string": old, "new_string": format!("{old} {session}"),
            },
        });
        let coverage = self.hook(&event);
        (event, coverage)
    }
    fn refusals(&self) -> Vec<Event> {
        let response = client::call(
            &self.state(),
            &Request::new(
                "read",
                Command::Events {
                    after: 0,
                    limit: 1000,
                },
            ),
        )
        .unwrap();
        let Outcome::Events { events } = response.outcome else {
            panic!("{:?}", response.outcome);
        };
        events
            .into_iter()
            .map(|recorded| recorded.event)
            .filter(|event| matches!(event, Event::WriteRefused { .. }))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.daemon = None;
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn retries_count_once_until_the_holder_releases() {
    let fixture = Fixture::new();
    for session in [ALICE, BOB, CAROL] {
        fixture.prompt(session);
    }
    let (mut held, coverage) = fixture.edit(BOB);
    assert_eq!(coverage, "admitted");
    for _ in 0..3 {
        assert_eq!(fixture.edit(ALICE).1, "denied");
    }
    let count = || {
        let (out, _) = status_line(&fixture.state(), &["--json"], Some(&fixture.input()));
        let status: Value = serde_json::from_str(&text(&out)).unwrap();
        status["summary"]["collisions_avoided_today"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(count(), 1);
    assert_eq!(fixture.edit(CAROL).1, "denied");
    assert_eq!(count(), 2);
    held["hook_event_name"] = json!("PostToolUse");
    fixture.hook(&held);
    assert_eq!(fixture.edit(BOB).1, "admitted");
    assert_eq!(fixture.edit(ALICE).1, "denied");
    assert_eq!(count(), 3);
}

#[test]
fn the_line_counts_current_sessions_and_each_refusal_once() {
    let fixture = Fixture::new();
    assert_eq!(fixture.line(), "◆ langspan  0 working · all clear");
    for session in [ALICE, BOB, CAROL, DAVE] {
        fixture.prompt(session);
    }
    fixture.hook(&json!({
        "session_id": DAVE, "cwd": fixture.work(),
        "hook_event_name": "SessionEnd", "reason": "exit",
    }));
    assert_eq!(fixture.line(), "◆ langspan  3 working · all clear");

    let (bob_event, bob) = fixture.edit(BOB);
    assert_eq!(bob, "admitted");
    let (alice_event, alice) = fixture.edit(ALICE);
    assert_eq!(alice, "denied");
    let refusals = fixture.refusals();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    match &refusals[0] {
        Event::WriteRefused {
            session_id,
            kind,
            paths,
            peer_session_id,
            ..
        } => {
            assert_eq!(session_id, &format!("claude-code.{ALICE}"));
            assert_eq!(*kind, RefusalKind::Conflict);
            assert_eq!(paths, &vec!["a.txt".to_owned()]);
            assert_eq!(peer_session_id, &Some(format!("claude-code.{BOB}")));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fixture.line(),
        "◆ langspan  2 working · all clear · 1 conflict prevented"
    );
    let (output, _) = status_line(
        &fixture.state(),
        &["--json", "--root", &fixture.work().to_string_lossy()],
        None,
    );
    let blocked: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(blocked["summary"]["waiting"], 1);
    assert_eq!(fixture.hook(&alice_event), "unknown");
    assert_eq!(fixture.refusals().len(), 1);
    let mut bob_post = bob_event.clone();
    bob_post["hook_event_name"] = json!("PostToolUse");
    fs::write(fixture.work().join("a.txt"), "line 1\nline 2 bob\nline 3\n").unwrap();
    fixture.hook(&bob_post);
    fixture.hook(&json!({
        "session_id": ALICE, "cwd": fixture.work(),
        "hook_event_name": "PostToolUse", "tool_name": "Read",
        "tool_use_id": "read-alice",
        "tool_input": {"file_path": fixture.work().join("a.txt")},
        "tool_response": {"type": "text", "file": {
            "filePath": fixture.work().join("a.txt"),
            "content": "line 1\nline 2 bob\nline 3\n",
            "numLines": 3, "startLine": 1, "totalLines": 3,
        }},
    }));
    let (_, again) = fixture.edit_line(ALICE, "line 2 bob");
    assert_eq!(again, "admitted");
    assert_eq!(fixture.refusals().len(), 1);

    let (output, _) = status_line(
        &fixture.state(),
        &["--json", "--root", &fixture.work().to_string_lossy()],
        None,
    );
    let answer: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(
        answer,
        json!({
            "workspace_id": "work", "sessions_here": 3,
            "refusals_today": 1, "coordinator": "running",
            "summary": {"active":3,"waiting":0,"needs_human":0,"total":3,"settled":1,"snoozed":0,
            "collisions_avoided_today":1,"shipped_today":0,"broken_builds_today":0},
        })
    );
    assert!(!fixture.line().contains("a.txt"));
}

/// A client may name the folder through a symbolic link (on macOS the
/// temporary directory is one): the daemon resolves it before matching the
/// registered root, so the session there still counts.
#[test]
fn a_session_reached_through_a_symlinked_folder_counts_as_here() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    let ask = |root: &Path| {
        let command = Command::StatusLine {
            root: root.to_string_lossy().into_owned(),
            from_ms: 0,
        };
        match client::call(&fixture.state(), &Request::new("read", command))
            .unwrap()
            .outcome
        {
            Outcome::StatusLine { line } => line,
            other => panic!("{other:?}"),
        }
    };
    let link = fixture.base.join("link");
    std::os::unix::fs::symlink(fixture.work(), &link).unwrap();
    fs::create_dir(fixture.work().join("sub")).unwrap();
    for root in [link.clone(), link.join("sub")] {
        let line = ask(&root);
        assert_eq!(line.workspace_id.as_deref(), Some("work"), "{root:?}");
        assert_eq!(line.sessions_here, 1, "{root:?}");
    }
    assert_eq!(ask(&fixture.base.join("gone")).workspace_id, None);
}

#[test]
fn the_command_writes_nothing_to_the_state_directory() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    // The daemon's own work after the prompt (its first scan of the
    // workspace) writes for a moment; wait until the directory is quiet.
    support::settles(
        "the state directory",
        Duration::from_millis(500),
        Duration::from_secs(20),
        || listing(&fixture.state()),
    );
    let events = fixture.refusals();
    let before = listing(&fixture.state());
    for _ in 0..3 {
        fixture.line();
    }
    assert_eq!(listing(&fixture.state()), before);
    assert_eq!(fixture.refusals(), events);
}

#[test]
fn statusline_outside_a_registered_workspace_keeps_the_coordinator_running() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    let input = INPUT.replace("__CWD__", &fixture.base.to_string_lossy());
    let (out, _) = status_line(&fixture.state(), &[], Some(&input));
    assert_eq!(text(&out), "◆ langspan  0 working · all clear");
    let (out, _) = status_line(&fixture.state(), &["--json"], Some(&input));
    let answer: Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(answer["coordinator"], "running");
    assert!(answer["workspace_id"].is_null());
}

#[test]
fn a_workspace_refusal_is_an_answer_from_the_coordinator() {
    use std::io::{BufRead, BufReader};
    let base = base("refused-line");
    let state = base.join("state");
    support::private_dir(&state);
    let path = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut input = String::new();
            BufReader::new(&socket).read_line(&mut input).unwrap();
            let request: Value = serde_json::from_str(&input).unwrap();
            let answer = json!({
                "version": request["version"], "request_id": request["request_id"],
                "replayed": false, "generation": 1, "lease_valid": null,
                "outcome": {"type": "error", "code": "unknown_workspace", "message": "unknown workspace"}
            });
            writeln!(socket, "{answer}").unwrap();
        }
    });
    let args = ["--root", ".", "--deadline-ms", "2000"];
    assert_eq!(
        text(&status_line(&state, &args, None).0),
        "langspan · not set up here"
    );
    let args = [args.as_slice(), &["--json"]].concat();
    let answer: Value = serde_json::from_str(&text(&status_line(&state, &args, None).0)).unwrap();
    assert_eq!(answer["coordinator"], "running");
    assert!(answer["sessions_here"].is_null());
    server.join().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn with_no_coordinator_it_prints_the_unavailable_line_within_its_deadline() {
    let base = base("line-down");
    let work = base.join("work");
    fs::create_dir(&work).unwrap();
    let input = INPUT.replace("__CWD__", &work.to_string_lossy());

    let state = base.join("state");
    let (output, took) = status_line(&state, &[], Some(&input));
    assert_eq!(
        text(&output),
        "◆ langspan  paused · run langspan to restart"
    );
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert!(
        !state.exists(),
        "the command never creates the state directory"
    );
    let (output, _) = status_line(&state, &["--json"], Some(&input));
    let answer: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(answer["coordinator"], "unavailable");
    assert!(answer["sessions_here"].is_null());

    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let before = listing(&state);
    let (output, took) = status_line(&state, &["--deadline-ms", "200"], Some(&input));
    assert_eq!(
        text(&output),
        "◆ langspan  paused · run langspan to restart"
    );
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(listing(&state), before);
    drop(listener);
    for wrong in ["50", "6000"] {
        let (output, _) = status_line(&state, &["--deadline-ms", wrong], Some(&input));
        assert_ne!(output.status.code(), Some(0));
    }
    let _ = fs::remove_dir_all(&base);
}

struct Home {
    base: PathBuf,
}

impl Home {
    fn new() -> Self {
        let base = base("line-home");
        fs::create_dir_all(base.join("home/.claude")).unwrap();
        Self { base }
    }
    fn settings(&self) -> PathBuf {
        self.base.join("home/.claude/settings.json")
    }
    fn langspan(&self, args: &[&str]) -> String {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .args(["--hosts", "claude-code", "--home"])
            .arg(self.base.join("home"))
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CLAUDE_PROJECT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
    fn on_hosts(&self, hosts: &str, args: &[&str]) -> String {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .args(["--hosts", hosts, "--home"])
            .arg(self.base.join("home"))
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CLAUDE_PROJECT_DIR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{hosts} {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
    fn read(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.settings()).unwrap()).unwrap()
    }
    fn cursor_config(&self, contents: Option<&Value>) -> PathBuf {
        let path = self.base.join("home/.cursor/cli-config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if let Some(contents) = contents {
            fs::write(&path, contents.to_string()).unwrap();
        }
        path
    }
}

fn json_at(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn cursor_alone_gets_the_status_line_and_uninstall_removes_only_it() {
    let home = Home::new();
    let before = json!({"version": 1, "permissions": {"allow": ["Shell(ls)"], "deny": []}});
    let path = home.cursor_config(Some(&before));
    let dry = home.on_hosts("cursor", &["install", "--statusline", "on"]);
    assert!(dry.contains("cli-config.json"), "{dry}");
    assert_eq!(fs::read_to_string(&path).unwrap(), before.to_string());
    home.on_hosts("cursor", &["install", "--statusline", "on", "--apply"]);
    let written = fs::read_to_string(&path).unwrap();
    let settings = json_at(&path);
    let command = settings["statusLine"]["command"].as_str().unwrap();
    assert_eq!(settings["statusLine"]["type"], "command");
    assert!(
        command.ends_with(" statusline # langspan-managed:claude-code:statusline:v1"),
        "{command}"
    );
    assert_eq!(settings["version"], before["version"]);
    assert_eq!(settings["permissions"], before["permissions"]);
    let output = Process::new("/bin/sh")
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["-c", command])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        text(&output),
        "◆ langspan  paused · run langspan to restart"
    );
    for again in [
        &["install", "--statusline", "on", "--apply"][..],
        &["install", "--apply"],
    ] {
        home.on_hosts("cursor", again);
        assert_eq!(fs::read_to_string(&path).unwrap(), written, "{again:?}");
    }
    home.on_hosts("cursor", &["uninstall", "--apply"]);
    assert_eq!(json_at(&path), before);
}

#[test]
fn cursor_status_line_plan_shows_only_the_status_line() {
    let home = Home::new();
    let before =
        json!({"version": 1, "example": {"env": {"EXAMPLE_VALUE": "PUBLIC_REVIEW_CANARY"}}});
    let path = home.cursor_config(Some(&before));
    let dry = home.on_hosts("cursor", &["install", "--statusline", "on"]);
    assert!(dry.contains("\"statusLine\""), "{dry}");
    assert!(!dry.contains("PUBLIC_REVIEW_CANARY"), "{dry}");
    home.on_hosts("cursor", &["install", "--statusline", "on", "--apply"]);
    assert_eq!(json_at(&path)["example"], before["example"]);
}

#[test]
fn cursor_keeps_a_status_line_of_the_persons_own_and_says_so() {
    let home = Home::new();
    let mine =
        json!({"version": 1, "statusLine": {"type": "command", "command": "~/.cursor/my-line.sh"}});
    let path = home.cursor_config(Some(&mine));
    let applied = home.on_hosts("cursor", &["install", "--statusline", "on", "--apply"]);
    assert!(
        applied.contains("The CLI already has a status line"),
        "{applied}"
    );
    assert_eq!(json_at(&path), mine);
    home.on_hosts("cursor", &["uninstall", "--apply"]);
    assert_eq!(json_at(&path), mine);
}

#[test]
fn cursor_without_its_cli_config_is_not_given_one() {
    let home = Home::new();
    let path = home.cursor_config(None);
    let applied = home.on_hosts("cursor", &["install", "--statusline", "on", "--apply"]);
    assert!(!path.exists(), "{applied}");
    assert!(
        applied.contains("cli-config.json does not exist yet"),
        "{applied}"
    );
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn install_leaves_a_status_line_of_the_persons_own_and_says_so() {
    let home = Home::new();
    let mine = "{\n  \"theme\": \"dark\",\n  \"statusLine\": {\n    \"type\": \"command\",\n    \"command\": \"~/.claude/my-line.sh\"\n  }\n}\n";
    fs::write(home.settings(), mine).unwrap();
    let dry = home.langspan(&["install", "--statusline", "on"]);
    assert!(
        dry.contains("Claude Code already has a status line"),
        "{dry}"
    );
    assert_eq!(fs::read_to_string(home.settings()).unwrap(), mine);
    let applied = home.langspan(&["install", "--statusline", "on", "--apply"]);
    assert!(applied.contains("already has a status line"), "{applied}");
    let settings = home.read();
    assert_eq!(
        settings["statusLine"],
        json!({"type": "command", "command": "~/.claude/my-line.sh"})
    );
    home.langspan(&["uninstall", "--apply"]);
    assert_eq!(
        home.read(),
        serde_json::from_str::<Value>(mine).unwrap(),
        "only LangSpan's entries are removed"
    );
}

#[test]
fn install_adds_the_status_line_and_uninstall_removes_only_it() {
    let home = Home::new();
    let before = json!({"theme": "dark", "model": "m"});
    fs::write(home.settings(), before.to_string()).unwrap();
    let dry = home.langspan(&["install", "--statusline", "on"]);
    assert!(dry.contains("statusline"), "{dry}");
    assert_eq!(home.read(), before);
    home.langspan(&["install", "--statusline", "on", "--apply"]);
    let settings = home.read();
    let command = settings["statusLine"]["command"].as_str().unwrap();
    assert_eq!(settings["statusLine"]["type"], "command");
    assert!(command.contains(" statusline"), "{command}");
    assert!(command.ends_with(" # langspan-managed:claude-code:statusline:v1"));
    assert_eq!(settings["theme"], "dark");
    let output = Process::new("/bin/sh")
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["-c", command])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        text(&output),
        "◆ langspan  paused · run langspan to restart"
    );
    home.langspan(&["install", "--apply"]);
    assert_eq!(home.read()["statusLine"], settings["statusLine"]);
    home.langspan(&["uninstall", "--apply"]);
    assert_eq!(home.read(), before);
}

#[test]
fn headless_status_and_watch_share_the_snapshot_and_stream_persisted_events() {
    use std::io::{BufRead, BufReader};
    let fixture = Fixture::new();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .arg("--state-dir")
        .arg(fixture.state())
        .args(["status", "--json"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(status["summary"]["total"], 0);
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .arg("--state-dir")
        .arg(fixture.state())
        .args(["watch", "--ndjson", "--max-lines", "2"])
        .stdout(Stdio::piped());
    let mut child = support::Owned::spawn(&mut command);
    let mut lines = BufReader::new(child.child().stdout.take().unwrap()).lines();
    let snapshot: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(snapshot["type"], "snapshot");
    assert_eq!(snapshot["summary"], status["summary"]);
    fixture.prompt(ALICE);
    let event: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(event["type"], "event");
    assert_eq!(
        event["seq"].as_u64(),
        snapshot["seq"].as_u64().map(|s| s + 1)
    );
    let response = client::call(
        &fixture.state(),
        &Request::new(
            "read",
            Command::Events {
                after: snapshot["seq"].as_u64().unwrap(),
                limit: 1,
            },
        ),
    )
    .unwrap();
    let Outcome::Events { events } = response.outcome else {
        panic!("no event page")
    };
    assert_eq!(
        event["event_type"],
        serde_json::to_value(&events[0].event).unwrap()["type"]
    );
    assert!(event["summary"]["total"].is_number());
    assert!(child.child().wait().unwrap().success());
}

#[test]
fn watch_reports_unavailability_and_requires_ndjson() {
    let base = base("watch-down");
    let ask = |args: &[&str]| {
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .arg("--state-dir")
            .arg(base.join("state"))
            .arg("watch")
            .args(args)
            .output()
            .unwrap()
    };
    let down = ask(&["--ndjson"]);
    assert_eq!(down.status.code(), Some(1));
    assert_eq!(down.stdout, b"{\"type\":\"unavailable\"}\n");
    let missing = ask(&[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--ndjson"));
}

#[test]
fn summary_line_grammar_and_width_keep_human_attention_visible() {
    use langspan::person::status_line::summary_text;
    use langspan_core::StateSummary;
    for (n, attention, conflicts, checks) in [
        (0, "all clear", "", ""),
        (
            1,
            "1 needs you",
            " · 1 conflict prevented",
            " · 1 broken build",
        ),
        (
            2,
            "2 need you",
            " · 2 conflicts prevented",
            " · 2 broken builds",
        ),
    ] {
        let s = StateSummary {
            needs_human: n,
            active: n,
            total: n,
            collisions_avoided_today: n,
            broken_builds_today: n,
            ..Default::default()
        };
        let short = format!("◆ langspan  {n} working · {attention}");
        let middle = format!("{short}{checks}");
        let full = format!("{short}{conflicts}{checks}");
        assert_eq!(summary_text(&s, n, None), full);
        assert_eq!(summary_text(&s, n, Some(full.chars().count())), full);
        assert_eq!(summary_text(&s, n, Some(middle.chars().count())), middle);
        assert_eq!(summary_text(&s, n, Some(1)), short);
    }
}

#[test]
fn checks_tick_needs_a_passing_check_and_no_broken_build_today() {
    use langspan::person::status_line::summary_text;
    use langspan_core::StateSummary;
    let calm = StateSummary::default();
    let broken = StateSummary {
        broken_builds_today: 1,
        ..Default::default()
    };
    let base = "◆ langspan  0 working · all clear";
    assert_eq!(summary_text(&calm, 0, None), base);
    assert_eq!(summary_text(&calm, 3, None), format!("{base} · checks ✓"));
    assert_eq!(
        summary_text(&broken, 3, None),
        format!("{base} · 1 broken build")
    );
}

#[test]
fn the_line_shows_checks_only_after_a_check_passed_today() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    assert_eq!(fixture.line(), "◆ langspan  1 working · all clear");
    fixture.pass_check();
    assert_eq!(
        fixture.line(),
        "◆ langspan  1 working · all clear · checks ✓"
    );
}

impl Fixture {
    fn pass_check(&self) {
        let response = client::call(
            &self.state(),
            &Request::new(
                "record-check-work",
                Command::RecordCheck {
                    workspace_id: "work".into(),
                    name: "unit".into(),
                    command: "cargo test".into(),
                    tree_oid: "a".repeat(40),
                    head_oid: None,
                    inputs: Vec::new(),
                    result: langspan_core::CheckResult::Passed {},
                    duration_ms: 10,
                    report: None,
                    tests: None,
                    rerun: None,
                    writes_before: None,
                    command_id: None,
                    symbol_findings: None,
                },
            ),
        )
        .unwrap();
        assert!(
            !matches!(response.outcome, Outcome::Error { .. }),
            "{response:?}"
        );
    }
}

#[test]
fn the_tick_waits_for_a_failure_free_view_of_todays_checks() {
    use std::io::{BufRead, BufReader};
    let base = base("racing-checks");
    let state = base.join("state");
    support::private_dir(&state);
    let path = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let summary = |broken| {
        let summary = langspan_core::StateSummary {
            broken_builds_today: broken,
            ..Default::default()
        };
        json!({"type":"state_summary","summary":summary})
    };
    let runs = [(1, 1, ""), (0, 1, ""), (0, 0, " · checks ✓")];
    let server = std::thread::spawn(move || {
        for (failed, last, _) in runs {
            for (step, op) in ["state_summary", "status_line", "today", "state_summary"]
                .into_iter()
                .enumerate()
            {
                let (mut socket, _) = listener.accept().unwrap();
                let mut input = String::new();
                BufReader::new(&socket).read_line(&mut input).unwrap();
                let request: Value = serde_json::from_str(&input).unwrap();
                assert_eq!(request["command"]["op"], op);
                let outcome = match op {
                    "state_summary" => summary(if step == 0 { 0 } else { last }),
                    "status_line" => {
                        json!({"type":"status_line","line":{"workspace_id":"w","sessions_here":0,"refusals_today":0}})
                    }
                    _ => json!({"type":"today","today":{
                        "workspace_id":"w","window":{"from_ms":0,"to_ms":1},"sessions":[],
                        "refusals":{},"checks":{"passed":1,"failed":failed,"inconclusive":0},
                        "landings":{"landed":0,"refused":0,"not_combinable":0,"other":0},
                        "open":{"admissions":[],"intents":[],"messages":[],"handoffs":[],"failing_checks":[]},
                        "truncated":false}}),
                };
                let answer = json!({"version":request["version"],"request_id":request["request_id"],"replayed":false,"generation":1,"lease_valid":null,"outcome":outcome});
                writeln!(socket, "{answer}").unwrap();
            }
        }
    });
    let args = ["--root", ".", "--deadline-ms", "2000"];
    for (_, _, checks) in runs {
        assert_eq!(
            text(&status_line(&state, &args, None).0),
            format!("◆ langspan  0 working · all clear{checks}")
        );
    }
    server.join().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn watch_resolves_relative_roots_from_the_calling_checkout() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .arg("--state-dir")
        .arg(fixture.state())
        .current_dir(fixture.work())
        .args(["watch", "--ndjson", "--max-lines", "1", "--root", "."])
        .output()
        .unwrap();
    let snapshot: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(snapshot["summary"]["active"], 1);
}

#[test]
fn coordinator_refuses_unnegotiated_state_summaries_at_each_wire_version() {
    let fixture = Fixture::new();
    for version in 3..=10 {
        let mut request = Request::new(
            "read",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .with_version(version);
        request.capabilities = None;
        let response = client::call(&fixture.state(), &request).unwrap();
        assert!(
            matches!(response.outcome,Outcome::Error{ref code,..} if code=="invalid_request"),
            "{response:?}"
        );
        assert_eq!(response.version, version);
    }
}

#[test]
fn status_line_falls_back_on_a_capability_refusal_and_preserves_legacy_counts() {
    use std::io::{BufRead, BufReader};
    let base = base("old-line");
    let state = base.join("state");
    support::private_dir(&state);
    let path = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let server = std::thread::spawn(move || {
        for op in [
            "state_summary",
            "status_line",
            "state_summary",
            "status_line",
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut input = String::new();
            BufReader::new(&socket).read_line(&mut input).unwrap();
            let request: Value = serde_json::from_str(&input).unwrap();
            assert_eq!(request["command"]["op"], op);
            let outcome = if op == "state_summary" {
                json!({"type":"error","code":"invalid_request","message":"unknown command"})
            } else {
                json!({"type":"status_line","line":{"workspace_id":"w","sessions_here":2,"refusals_today":1}})
            };
            let answer = json!({"version":10,"request_id":request["request_id"],"replayed":false,"generation":1,"lease_valid":null,"outcome":outcome,"capabilities":[]});
            writeln!(socket, "{answer}").unwrap();
        }
    });
    let args = ["--root", ".", "--deadline-ms", "2000"];
    assert_eq!(
        text(&status_line(&state, &args, None).0),
        "langspan · 2 sessions here · 1 refusal today"
    );
    let args = [args.as_slice(), &["--json"]].concat();
    let answer: Value = serde_json::from_str(&text(&status_line(&state, &args, None).0)).unwrap();
    assert_eq!(
        answer,
        json!({"workspace_id":"w","sessions_here":2,"refusals_today":1,"coordinator":"running","summary":null})
    );
    server.join().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn statusline_honors_width_before_columns_and_ignores_color_settings() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    fixture.pass_check();
    let render = |width: Option<&str>, no_color: bool| {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        cmd.arg("--state-dir")
            .arg(fixture.state())
            .args(["statusline", "--root"])
            .arg(fixture.work())
            .env("COLUMNS", "1");
        if let Some(width) = width {
            cmd.args(["--width", width]);
        }
        if no_color {
            cmd.env("NO_COLOR", "1");
        } else {
            cmd.env_remove("NO_COLOR");
        }
        text(&cmd.output().unwrap())
    };
    for no_color in [false, true] {
        assert_eq!(render(None, no_color), "◆ langspan  1 working · all clear");
        assert_eq!(
            render(Some("200"), no_color),
            "◆ langspan  1 working · all clear · checks ✓"
        );
    }
}

#[test]
fn watch_exits_successfully_when_the_snapshot_reader_closes() {
    use std::io::{BufRead, BufReader};
    let fixture = Fixture::new();
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    cmd.arg("--state-dir")
        .arg(fixture.state())
        .args(["watch", "--ndjson"])
        .stdout(Stdio::piped());
    let mut child = support::Owned::spawn(&mut cmd);
    let mut reader = BufReader::new(child.child().stdout.take().unwrap());
    let mut snapshot = String::new();
    reader.read_line(&mut snapshot).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&snapshot).unwrap()["type"],
        "snapshot"
    );
    drop(reader);
    let started = Instant::now();
    let status = support::wait_for(
        "watch to exit after stdout closes",
        Duration::from_secs(5),
        || {
            child
                .child()
                .try_wait()
                .unwrap()
                .ok_or_else(|| "still running".into())
        },
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "watch still polling after stdout closed"
    );
    assert_eq!(status.code(), Some(0));
}
