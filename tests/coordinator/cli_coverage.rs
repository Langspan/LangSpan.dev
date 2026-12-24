#![cfg(unix)]
//! CLI paths no other test reaches (issue #325), through the real binary:
//! what each verifies is the argv, the exit status and what the process
//! prints, so each one runs `langspan` as a child process.

use crate::support;

use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
};

/// An owner-only temporary directory, removed when dropped.
struct Base(PathBuf);

impl Base {
    fn new() -> Self {
        let base = support::scratch_dir("ls-cli-coverage");
        Self(base)
    }
    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    /// `langspan --state-dir STATE ARGS`, with no coordinator started for
    /// it and a home of its own.
    fn langspan(&self, args: &[&str]) -> Output {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap()
    }
    fn stdout(&self, args: &[&str]) -> String {
        let output = self.langspan(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
    fn stdout_any(&self, args: &[&str]) -> String {
        String::from_utf8(self.langspan(args).stdout).unwrap()
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?} in:\n{text}"))
}

#[test]
fn doctor_names_a_project_mcp_file_langspan_did_not_write() {
    let base = Base::new();
    let root = base.0.join("repo");
    fs::create_dir(&root).unwrap();
    let root_text = root.to_str().unwrap();
    base.stdout(&[
        "hooks",
        "install",
        "antigravity",
        "--workspace",
        "work",
        "--root",
        root_text,
        "--apply",
    ]);
    let mcp = root.join(".agents/mcp_config.json");
    let unreadable = format!("{}: ", mcp.display());
    for (contents, expected) in [
        ("{}", "the MCP server is not registered in"),
        (
            r#"{"mcpServers":{"langspan":{"command":"someone-else"}}}"#,
            "but LangSpan did not write it",
        ),
        ("not json", unreadable.as_str()),
    ] {
        fs::write(&mcp, contents).unwrap();
        let output = base.langspan(&["doctor", "--root", root_text]);
        let text = String::from_utf8(output.stdout).unwrap();
        let line = line_with(&text, expected);
        assert!(!line.starts_with("ok "), "{contents}: {line}");
        assert!(line.contains(&mcp.display().to_string()), "{line}");
        assert!(
            !output.status.success(),
            "{contents}: a finding fails doctor"
        );
    }
}

#[test]
fn doctor_names_a_user_level_mcp_server_without_its_hooks() {
    let base = Base::new();
    let home = base.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/settings.json"), "{}").unwrap();
    fs::write(home.join(".claude.json"), "{}").unwrap();
    let home_text = home.to_str().unwrap();
    base.stdout(&["install", "--apply", "--home", home_text]);
    fs::write(home.join(".claude/settings.json"), "{}").unwrap();
    let output = base.langspan(&["doctor", "--home", home_text]);
    let text = String::from_utf8(output.stdout).unwrap();
    let line = line_with(
        &text,
        "the MCP server is registered but the user-level hooks are not installed",
    );
    assert!(line.contains("langspan install --hosts"), "{line}");
    assert!(!output.status.success(), "{text}");
}

/// Needs a real coordinator: `land-queue` and `doctor` read its state.
/// The coordinator gets the test's home too, so its host worker never
/// reads the machine's own host files.
#[test]
fn queue_cancel_and_doctor_against_a_coordinator() {
    let base = Base::new();
    let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut daemon, &base.home())
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("daemon")
        .arg("--state-dir")
        .arg(support::socket_fits(base.state()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _daemon = support::Owned::spawn(&mut daemon);
    support::daemon_ready(&base.state());
    let gone = base.0.join("gone");
    fs::create_dir(&gone).unwrap();
    base.stdout(&[
        "workspace",
        "add",
        "app",
        gone.to_str().unwrap(),
        "--request-id",
        "r-app",
    ]);

    let queue = base.stdout(&["land-queue", "app", "--onto", "main"]);
    assert_eq!(
        queue,
        "The push turn of \"main\" is free.\nNobody is waiting for it.\n"
    );
    let cancel = base.stdout(&[
        "land-cancel",
        "app",
        "--onto",
        "main",
        "--request-id",
        "t-1",
        "--json",
    ]);
    let cancel: serde_json::Value = serde_json::from_str(&cancel).unwrap();
    assert_eq!(cancel, serde_json::json!({"ticket": "t-1", "left": false}));

    fs::remove_dir(&gone).unwrap();
    let output = base.langspan(&["doctor", "--all"]);
    let text = String::from_utf8(output.stdout).unwrap();
    let line = line_with(&text, "Workspace app: its root");
    assert!(line.contains("no longer exists"), "{line}");
    let first = assert_stale_suggestion_follows_id_and_root(line, "app");
    assert!(!line.starts_with("ok "), "{line}");
    assert_eq!(
        line,
        line_with(
            &base.stdout_any(&["doctor", "--all"]),
            "Workspace app: its root"
        ),
        "the suggestion holds no clock, so every doctor run names the same request IDs"
    );

    support::owner_grants(&base.state(), true);
    base.stdout(&[
        "workspace",
        "remove",
        "app",
        "--apply",
        "--request-id",
        &format!("remove-app-{first}"),
    ]);
    let elsewhere = base.0.join("gone-elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    base.stdout(&[
        "workspace",
        "add",
        "app",
        elsewhere.to_str().unwrap(),
        "--request-id",
        "r-app-again",
    ]);
    fs::remove_dir(&elsewhere).unwrap();
    let text = base.stdout_any(&["doctor", "--all"]);
    let second = assert_stale_suggestion_follows_id_and_root(
        line_with(&text, "Workspace app: its root"),
        "app",
    );
    assert_ne!(
        first, second,
        "a workspace re-added at another root gets new request IDs"
    );
}

struct Registered {
    base: Base,
    _daemon: support::Owned,
}

impl Registered {
    fn start() -> Self {
        let base = Base::new();
        let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon, &base.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("daemon")
            .arg("--state-dir")
            .arg(support::socket_fits(base.state()))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _daemon = support::Owned::spawn(&mut daemon);
        support::daemon_ready(&base.state());
        Self { base, _daemon }
    }

    fn add(&self, id: &str) -> PathBuf {
        let root = self.base.0.join(id);
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let (text, request) = (root.to_str().unwrap(), format!("add-{id}"));
        self.base
            .stdout(&["workspace", "add", id, text, "--request-id", &request]);
        root
    }

    fn doctor_in(&self, folder: &Path) -> (Option<i32>, String) {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut command, &self.base.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_STATE_DIR", self.base.state())
            .current_dir(folder)
            .arg("doctor")
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.code(), text)
    }
}

/// Issue #1869: the person's own workspace first and in full, all others in one line.
#[test]
fn doctor_leads_with_its_own_workspace_and_counts_the_others() {
    let f = Registered::start();
    let own = f.add("own");
    support::git(&own, &["init", "--quiet"]);
    for n in 0..50 {
        fs::remove_dir(f.add(&format!("gone-{n:02}"))).unwrap();
    }
    support::wait_for("the scan", std::time::Duration::from_secs(20), || {
        let (_, text) = f.doctor_in(&own);
        let scanned = text.contains("Workspace own: scanned");
        scanned.then_some(()).ok_or(text)
    });
    let (code, text) = f.doctor_in(&own);
    assert_eq!(code, Some(0), "{text}");
    assert!(text.starts_with("ok Workspace own: scanned"), "{text}");
    assert!(!text.contains("gone-"), "{text}");
    let others = line_with(&text, "50 other workspace(s)");
    let why = "The folder of 50 was not found (deleted, moved, or on a disk that is not connected)";
    assert!(others.contains(why), "{others}");
    let moved = others
        .find("`langspan workspace move ID NEW_ROOT`")
        .unwrap();
    let removed = others.find("`langspan workspace remove ID`").unwrap();
    assert!(moved < removed, "{others}");
    assert!(!others.contains("--request-id"), "{others}");
    let every = f.base.stdout_any(&["doctor", "--all"]);
    let stale = every.matches("no longer exists, so the workspace is stale");
    assert_eq!(stale.count(), 50);
}

#[test]
fn doctor_in_a_renamed_checkout_says_how_to_move_its_workspace() {
    let f = Registered::start();
    let old = f.add("app");
    support::git(&old, &["init", "--quiet"]);
    let install = ["hooks", "install", "claude-code", "--workspace", "app"];
    let at = ["--root", old.to_str().unwrap(), "--apply"];
    f.base.stdout(&[&install[..], &at].concat());
    fs::remove_dir(f.add("elsewhere")).unwrap();
    let new = old.with_file_name("renamed");
    fs::rename(&old, &new).unwrap();
    fs::create_dir(new.join("src")).unwrap();

    let (code, text) = f.doctor_in(&new.join("src"));
    assert_eq!(code, Some(1), "{text}");
    let first = text.lines().next().unwrap();
    assert!(first.starts_with("FIX "), "{text}");
    let command = format!(
        "langspan workspace move 'app' '{}' --request-id ",
        new.display()
    );
    assert!(first.contains(&command), "{first}");

    let plain = old.with_file_name("plain");
    fs::create_dir(&plain).unwrap();
    let (code, text) = f.doctor_in(&plain);
    assert_eq!(code, Some(0), "no checkout, no renamed project: {text}");
    support::git(&plain, &["init", "--quiet"]);
    let (code, text) = f.doctor_in(&plain);
    assert_eq!(code, Some(1), "{text}");
    let command = format!(
        "langspan workspace move ID '{}' --request-id ",
        plain.display()
    );
    let first = text.lines().next().unwrap();
    assert!(
        first.contains(&command),
        "one of two, not known which: {first}"
    );

    let (_, text) = f.doctor_in(&new);
    let words: Vec<&str> = line_with(&text, "workspace move 'app'")
        .split('`')
        .find(|part| part.starts_with("langspan workspace move"))
        .unwrap()
        .split(' ')
        .skip(1)
        .map(|word| word.trim_matches('\''))
        .collect();
    f.base.stdout(&words);
    let (_, text) = f.doctor_in(&new);
    assert!(text.contains("Workspace app: "), "{text}");
}

#[test]
fn doctor_suggests_request_ids_within_the_cap_for_a_128_character_workspace_id() {
    let base = Base::new();
    let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut daemon, &base.home())
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("daemon")
        .arg("--state-dir")
        .arg(support::socket_fits(base.state()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _daemon = support::Owned::spawn(&mut daemon);
    support::daemon_ready(&base.state());
    let id = "w".repeat(128);
    let gone = base.0.join("gone-long");
    fs::create_dir(&gone).unwrap();
    base.stdout(&[
        "workspace",
        "add",
        &id,
        gone.to_str().unwrap(),
        "--request-id",
        "r-long",
    ]);
    fs::remove_dir(&gone).unwrap();
    let text = base.stdout_any(&["doctor", "--all"]);
    let line = line_with(&text, &format!("Workspace {id}: its root"));
    let suggested: Vec<&str> = line
        .split("--request-id '")
        .skip(1)
        .filter_map(|rest| rest.split_once('\'').map(|(request_id, _)| request_id))
        .collect();
    assert_eq!(suggested.len(), 2, "{line}");
    for request_id in &suggested {
        assert!(
            (1..=128).contains(&request_id.len()),
            "a suggested request ID must pass the 128-character cap: {request_id}"
        );
    }
    support::owner_grants(&base.state(), true);
    base.stdout(&[
        "workspace",
        "remove",
        &id,
        "--apply",
        "--request-id",
        suggested[1],
    ]);
}

fn id_and_root_hash(id: &str, root: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(format!("{id}\0{root}").as_bytes());
    digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[track_caller]
fn assert_stale_suggestion_follows_id_and_root(line: &str, id: &str) -> String {
    let root = line
        .split_once("its root \"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(root, _)| root)
        .unwrap_or_else(|| panic!("{line}"));
    let hash = id_and_root_hash(id, root);
    let move_at = line
        .find(&format!("`langspan workspace move '{id}' NEW_ROOT --request-id 'move-{id}-{hash}'`"))
        .unwrap_or_else(|| panic!("doctor suggests moving first, with a request ID from the workspace's ID and root (issue #1267): {line}"));
    let remove_at = line
        .find(&format!("`langspan workspace remove '{id}' --apply --request-id 'remove-{id}-{hash}'`"))
        .unwrap_or_else(|| panic!("doctor names the removal, with a request ID from the workspace's ID and root (issue #1267): {line}"));
    assert!(move_at < remove_at, "{line}");
    assert!(
        line.contains("replayed"),
        "doctor says what to do when the reply is a replay: {line}"
    );
    hash
}

#[test]
fn a_hook_copies_its_input_into_the_capture_directory() {
    let base = Base::new();
    let capture = base.0.join("capture");
    fs::create_dir(&capture).unwrap();
    let root = base.0.join("work");
    fs::create_dir(&root).unwrap();
    let input = br#"{"hook_event_name":"Stop","session_id":"s"}"#;
    let mut command = support::hook_command(&base.state(), "claude-code", "work", &root, &[]);
    support::in_home(&mut command, &base.home())
        .env("LANGSPAN_CAPTURE_DIR", &capture)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Owned::spawn(&mut command);
    child
        .child()
        .stdin
        .take()
        .unwrap()
        .write_all(input)
        .unwrap();
    let output = child.wait_with_output();
    assert!(output.status.success(), "{output:?}");
    let captured: Vec<_> = fs::read_dir(&capture)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(captured.len(), 1, "{captured:?}");
    let file = &captured[0];
    let name = file.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("claude-code-") && name.ends_with(".json"),
        "{name}"
    );
    assert_eq!(fs::read(file).unwrap(), input);
    assert_eq!(
        fs::metadata(file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_capture_skipped_for_a_file(&base, &root, input);
}

/// A capture variable naming something other than a directory captures
/// nothing and leaves the hook's answer as it was.
fn assert_capture_skipped_for_a_file(base: &Base, root: &Path, input: &[u8]) {
    let not_dir = base.0.join("not-a-directory");
    fs::write(&not_dir, "").unwrap();
    let mut command = support::hook_command(&base.state(), "claude-code", "work", root, &[]);
    support::in_home(&mut command, &base.home())
        .env("LANGSPAN_CAPTURE_DIR", &not_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Owned::spawn(&mut command);
    child
        .child()
        .stdin
        .take()
        .unwrap()
        .write_all(input)
        .unwrap();
    let output = child.wait_with_output();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(&not_dir).unwrap(), b"");
}
