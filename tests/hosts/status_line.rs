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
    time::{Duration, Instant},
};

use crate::support;
use support::World;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
const DAVE: &str = "00000000-0000-4000-8000-00000000000d";
/// Claude Code's status-line input, constructed from its documentation.
const INPUT: &str = include_str!("../../fixtures/claude-code-statusline-constructed.json");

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
        let metadata = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            metadata => metadata.unwrap(),
        };
        if metadata.is_dir() {
            found.extend(listing(&path));
        } else {
            found.insert(path, (metadata.len(), metadata.modified().unwrap()));
        }
    }
    found
}
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        let text = "line 1\nline 2\nline 3\n";
        Fixture(World::files("ls-statusline", &[("a.txt", text)]).started(&[]))
    }
    /// The recorded input as Claude Code would send it from this checkout.
    fn input(&self) -> String {
        INPUT.replace("__CWD__", &self.work().to_string_lossy())
    }
    fn line(&self) -> String {
        let (output, _) = status_line(&self.state_dir(), &[], Some(&self.input()));
        text(&output)
    }
    /// What the hook made of `event`.
    fn coverage(&self, event: &Value) -> String {
        self.hook("claude-code", event).coverage
    }
    fn prompt(&self, session: &str) {
        self.claude_prompts(session, "work on the api");
    }
    /// A pre-tool Edit of the second line, with its own tool-use ID.
    fn edit(&self, session: &str) -> (Value, String) {
        self.edit_line(session, "line 2")
    }
    fn edit_line(&self, session: &str, old: &str) -> (Value, String) {
        let input = json!({
            "file_path": self.work().join("a.txt"),
            "old_string": old, "new_string": format!("{old} {session}"),
        });
        let event = self.tool_event(session, "PreToolUse", &self.call_id(), "Edit", input);
        let coverage = self.coverage(&event);
        (event, coverage)
    }
    fn refusals(&self) -> Vec<Event> {
        let mut events = self.events();
        events.retain(|event| matches!(event, Event::WriteRefused { .. }));
        events
    }
}

/// The day starts in the reader's own time zone, read without starting `date`.
#[test]
fn the_line_reads_the_zone_without_starting_date() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    fixture.prompt(BOB);
    assert_eq!(fixture.edit(BOB).1, "admitted");
    assert_eq!(fixture.edit(ALICE).1, "denied");
    let (bin, calls) = (fixture.base.join("bin"), fixture.base.join("date-calls"));
    fs::create_dir(&bin).unwrap();
    let date = format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", calls.display());
    support::write_executable(bin.join("date"), date);
    let path = std::env::var("PATH").unwrap_or_default();
    let run = |args: &[&str], zone: Option<&str>| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .arg("--state-dir")
            .arg(fixture.state_dir())
            .args(args);
        command.env("PATH", format!("{}:{path}", bin.display()));
        command.envs(zone.map(|zone| ("TZ", zone)));
        command.stdin(Stdio::null());
        text(&command.output().unwrap())
    };
    let root = fixture.work().to_string_lossy().into_owned();
    for zone in [
        None,
        Some("America/New_York"),
        Some("EST5EDT,M3.2.0,M11.1.0"),
    ] {
        let line = run(&["statusline", "--root", &root], zone);
        assert!(line.contains("1 refusal today"), "{zone:?}: {line}");
    }
    assert!(!calls.exists(), "`date` was started");
}

#[test]
fn the_line_counts_current_sessions_and_each_refusal_once() {
    let fixture = Fixture::new();
    assert_eq!(fixture.line(), "◆ langspan  not active here");
    for session in [ALICE, BOB, CAROL, DAVE] {
        fixture.prompt(session);
    }
    fixture.coverage(&json!({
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
        "◆ langspan  2 working · 1 waiting · 1 refusal today"
    );
    let (output, _) = status_line(
        &fixture.state_dir(),
        &["--json", "--root", &fixture.work().to_string_lossy()],
        None,
    );
    let blocked: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(blocked["summary"]["waiting"], 1);
    assert_eq!(fixture.coverage(&alice_event), "denied");
    assert_eq!(fixture.refusals().len(), 1);
    let mut bob_post = bob_event.clone();
    bob_post["hook_event_name"] = json!("PostToolUse");
    fs::write(fixture.work().join("a.txt"), "line 1\nline 2 bob\nline 3\n").unwrap();
    fixture.coverage(&bob_post);
    fixture.coverage(&json!({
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
        &fixture.state_dir(),
        &["--json", "--root", &fixture.work().to_string_lossy()],
        None,
    );
    let answer: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(
        answer,
        json!({
            "coordinator": "running",
            "summary": {"active":3,"waiting":0,"total":3,"settled":1,"snoozed":0,
            "refusals_today":1},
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
        let command = Command::WorkspaceAt {
            root: root.to_string_lossy().into_owned(),
        };
        match client::call(&fixture.state_dir(), &Request::new("read", command))
            .unwrap()
            .outcome
        {
            Outcome::WorkspaceAt { workspace } => workspace.map(|at| at.workspace_id),
            other => panic!("{other:?}"),
        }
    };
    let link = fixture.base.join("link");
    std::os::unix::fs::symlink(fixture.work(), &link).unwrap();
    fs::create_dir(fixture.work().join("sub")).unwrap();
    for root in [link.clone(), link.join("sub")] {
        assert_eq!(ask(&root).as_deref(), Some("work"), "{root:?}");
        let args = ["--root", &root.to_string_lossy()];
        let line = text(&status_line(&fixture.state_dir(), &args, None).0);
        assert_eq!(line, "◆ langspan  1 working · all clear", "{root:?}");
    }
    assert_eq!(ask(&fixture.base.join("gone")), None);
}

#[test]
fn the_command_writes_nothing_to_the_state_directory() {
    let files = [("a.rs", "fn indexed() {}\n")];
    let fixture = Fixture(World::files("ls-statusline", &files).started(&[]));
    fixture.prompt(ALICE);
    fixture.wait_for_index("indexed", 1);
    support::settles(
        "the state directory",
        Duration::from_millis(500),
        Duration::from_secs(20),
        || listing(&fixture.state_dir()),
    );
    let events = fixture.refusals();
    let all = || listing(&fixture.state_dir());
    let but_the_index = || {
        let mut files = all();
        files.retain(|path, _| !path.to_string_lossy().contains("/graph.sqlite3"));
        files
    };
    let first = but_the_index();
    support::wait_until(
        "calls that change nothing, not even the index the coordinator writes",
        Duration::from_secs(20),
        || {
            let before = all();
            for _ in 0..3 {
                fixture.line();
            }
            assert_eq!(but_the_index(), first);
            all() == before
        },
    );
    assert_eq!(fixture.refusals(), events);
}

#[test]
fn statusline_outside_a_registered_workspace_says_that_langspan_is_not_active_there() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    let input = INPUT.replace("__CWD__", &fixture.base.to_string_lossy());
    let (out, _) = status_line(&fixture.state_dir(), &[], Some(&input));
    assert_eq!(text(&out), "◆ langspan  not active here");
    let (out, _) = status_line(&fixture.state_dir(), &["--json"], Some(&input));
    let answer: Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(answer["coordinator"], "running");
    assert_eq!(answer["summary"], Value::Null);
}

#[test]
fn a_refusal_is_an_answer_from_the_coordinator() {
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
                "outcome": {"type": "error", "code": "invalid_request", "message": "refused"}
            });
            writeln!(socket, "{answer}").unwrap();
        }
    });
    let args = ["--root", ".", "--deadline-ms", "2000"];
    assert_eq!(
        text(&status_line(&state, &args, None).0),
        "langspan · status unavailable"
    );
    let args = [args.as_slice(), &["--json"]].concat();
    let answer: Value = serde_json::from_str(&text(&status_line(&state, &args, None).0)).unwrap();
    assert_eq!(answer["coordinator"], "running");
    assert!(answer["summary"].is_null());
    server.join().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn it_tells_a_stopped_coordinator_from_a_busy_one_within_its_deadline() {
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
    assert!(answer["summary"].is_null());

    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let lock = support::held_daemon_lock(&state);
    let before = listing(&state);
    let busy = "◆ langspan  starting or busy · wait a moment";
    let (output, took) = status_line(&state, &["--deadline-ms", "200"], Some(&input));
    assert_eq!(text(&output), busy, "it accepts and does not answer");
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(listing(&state), before);
    let (output, _) = status_line(&state, &["--json"], Some(&input));
    let answer: Value = serde_json::from_str(&text(&output)).unwrap();
    assert_eq!(answer["coordinator"], "busy");
    drop(listener);
    fs::remove_file(&socket).unwrap();
    assert_eq!(text(&status_line(&state, &[], Some(&input)).0), busy);
    drop(lock);
    assert_eq!(
        text(&status_line(&state, &[], Some(&input)).0),
        "◆ langspan  paused · run langspan to restart"
    );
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
    fn read(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.settings()).unwrap()).unwrap()
    }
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
    let dry = home.langspan(&["install"]);
    assert!(
        dry.contains("Claude Code already has a status line"),
        "{dry}"
    );
    assert_eq!(fs::read_to_string(home.settings()).unwrap(), mine);
    let applied = home.langspan(&["install", "--apply"]);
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
    let dry = home.langspan(&["install"]);
    assert!(dry.contains("statusline"), "{dry}");
    assert_eq!(home.read(), before);
    home.langspan(&["install", "--apply"]);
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
    home.langspan(&["install", "--statusline", "on", "--apply"]);
    assert_eq!(home.read()["statusLine"], settings["statusLine"]);
    let off = ["install", "--statusline", "off", "--apply"];
    home.langspan(&off);
    let by_hand = || {
        let mut settings = home.read();
        settings.as_object_mut().unwrap().remove("statusLine");
        fs::write(home.settings(), settings.to_string()).unwrap();
    };
    for _ in 0..2 {
        assert!(home.read().get("statusLine").is_none());
        let shown = home.langspan(&["install", "--apply"]);
        assert!(
            shown.contains("`langspan install --statusline on` sets it"),
            "{shown}"
        );
        assert!(home.read().get("statusLine").is_none());
        home.langspan(&["install", "--statusline", "on", "--apply"]);
        assert_eq!(home.read()["statusLine"], settings["statusLine"]);
        by_hand();
    }
    for changed in [
        "~/.claude/my-line.sh".to_owned(),
        format!("~/.claude/my-line.sh; {command}"),
        command.replace(" statusline ", " statusline --width 40 "),
    ] {
        let mut mine = home.read();
        mine["statusLine"] = json!({"type": "command", "command": changed});
        fs::write(home.settings(), mine.to_string()).unwrap();
        for action in ["install", "uninstall"] {
            home.langspan(&[action, "--apply"]);
            assert_eq!(home.read()["statusLine"], mine["statusLine"], "{action}");
        }
    }
    by_hand();
    home.langspan(&["uninstall", "--apply"]);
    assert_eq!(home.read(), before);
}

#[test]
fn the_options_a_person_added_to_our_status_line_stay() {
    let home = Home::new();
    let before = r#"{"model":"m","statusLine":null,"theme":"dark","verbose":true}"#;
    fs::write(home.settings(), before.replace(r#""statusLine":null,"#, "")).unwrap();
    home.langspan(&["install", "--apply"]);
    let mut settings = home.read();
    let ours = settings["statusLine"]["command"].clone();
    settings["statusLine"]["padding"] = json!(2);
    settings["statusLine"]["refreshInterval"] = json!(5);
    fs::write(home.settings(), settings.to_string()).unwrap();
    home.langspan(&["install", "--apply"]);
    assert_eq!(home.read(), settings);
    let shown = home.langspan(&["uninstall", "--apply"]);
    assert!(
        shown.contains("with the options you added to it"),
        "{shown}"
    );
    assert!(home.read().get("statusLine").is_none());

    let first = before.replace(
        "null",
        &json!({"type": "command", "command": ours}).to_string(),
    );
    fs::write(home.settings(), first).unwrap();
    home.langspan(&["uninstall", "--apply"]);
    let left = fs::read_to_string(home.settings()).unwrap();
    let at = |key: &str| left.find(key).unwrap();
    assert!(
        at("model") < at("theme") && at("theme") < at("verbose"),
        "{left}"
    );
}

#[test]
fn statusline_honors_width_before_columns_and_ignores_color_settings() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    fixture.prompt(BOB);
    assert_eq!(fixture.edit(BOB).1, "admitted");
    assert_eq!(fixture.edit(ALICE).1, "denied");
    let render = |width: Option<&str>, no_color: bool| {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        cmd.arg("--state-dir")
            .arg(fixture.state_dir())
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
        let short = "◆ langspan  1 working · 1 waiting";
        assert_eq!(render(None, no_color), short);
        assert_eq!(
            render(Some("200"), no_color),
            format!("{short} · 1 refusal today")
        );
    }
}

#[test]
fn the_line_drops_the_refusals_before_the_waiting_sessions() {
    use langspan::person::status_line::summary_text;
    use langspan_core::StateSummary;
    for (n, attention, refusals) in [
        (0, "all clear", ""),
        (1, "1 waiting", " · 1 refusal today"),
        (2, "2 waiting", " · 2 refusals today"),
    ] {
        let summary = StateSummary {
            waiting: n,
            active: n,
            total: 2 * n,
            refusals_today: n,
            ..Default::default()
        };
        let short = format!("◆ langspan  {n} working · {attention}");
        let full = format!("{short}{refusals}");
        assert_eq!(summary_text(&summary, None), full);
        assert_eq!(summary_text(&summary, Some(full.chars().count())), full);
        assert_eq!(
            summary_text(&summary, Some(full.chars().count() - 1)),
            if n == 0 { full } else { short.clone() }
        );
        assert_eq!(summary_text(&summary, Some(1)), short);
    }
}

/// Another repository's sessions and refusals are not this one's.
#[test]
fn the_line_counts_this_repository_only() {
    let fixture = Fixture::new();
    fixture.prompt(ALICE);
    fixture.prompt(BOB);
    assert_eq!(fixture.edit(BOB).1, "admitted");
    assert_eq!(fixture.edit(ALICE).1, "denied");
    let other = fixture.base.join("other");
    fs::create_dir(&other).unwrap();
    let command = Command::WorkspaceRegister {
        workspace_id: "other".into(),
        root: fs::canonicalize(&other)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
    };
    client::call(
        &fixture.state_dir(),
        &Request::new("register-other", command),
    )
    .unwrap();
    let input = INPUT.replace("__CWD__", &other.to_string_lossy());
    let (output, _) = status_line(&fixture.state_dir(), &[], Some(&input));
    assert_eq!(text(&output), "◆ langspan  0 working · all clear");
    assert!(fixture.line().ends_with("1 refusal today"));
}
