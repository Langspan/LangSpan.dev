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
fn doctor_names_a_user_level_mcp_server_without_its_hooks() {
    let Registered { base, _daemon } = Registered::start();
    let home = base.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/settings.json"), "{}").unwrap();
    fs::write(home.join(".claude.json"), "{}").unwrap();
    let home_text = home.to_str().unwrap();
    base.stdout(&["install", "--apply", "--home", home_text]);
    let doctor = || {
        let output = base.langspan(&["doctor", "--home", home_text]);
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.success(), text)
    };
    let (healthy, text) = doctor();
    assert!(healthy, "{text}");
    fs::write(home.join(".claude/settings.json"), "{}").unwrap();
    let (healthy, text) = doctor();
    let line = line_with(
        &text,
        "the MCP server is registered but the user-level hooks are not installed",
    );
    assert!(line.starts_with("FIX "), "{line}");
    assert!(line.contains("langspan install --hosts"), "{line}");
    assert!(!healthy, "{text}");
}

#[test]
fn doctor_names_an_mcp_file_without_the_server_langspan_wrote() {
    let Registered { base, _daemon } = Registered::start();
    let home = base.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    let mcp = home.join(".claude.json");
    fs::write(&mcp, "{}").unwrap();
    let home_text = home.to_str().unwrap();
    base.stdout(&["install", "--apply", "--home", home_text]);
    let doctor = || {
        let output = base.langspan(&["doctor", "--home", home_text]);
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.success(), text)
    };
    let (healthy, text) = doctor();
    assert!(healthy, "{text}");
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
        let (healthy, text) = doctor();
        let line = line_with(&text, expected);
        assert!(!line.starts_with("ok "), "{contents}: {line}");
        assert!(line.contains(mcp.to_str().unwrap()), "{line}");
        assert!(!healthy, "{contents}: a finding fails doctor");
    }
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
        fs::create_dir_all(&root).unwrap();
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

#[test]
fn doctor_says_nothing_of_other_workspaces_whose_folder_is_gone() {
    let f = Registered::start();
    support::git(&f.base.0, &["init", "--quiet", "own"]);
    let own = f.add("own");
    for n in 0..50 {
        fs::remove_dir(f.add(&format!("gone-{n:02}"))).unwrap();
    }
    let (code, text) = f.doctor_in(&own);
    assert_eq!(code, Some(0), "{text}");
    assert!(!text.contains("gone-"), "{text}");
    assert!(!text.contains("other workspace"), "{text}");
    assert!(!text.contains("workspace remove"), "{text}");
}

#[test]
fn doctor_in_a_renamed_checkout_says_how_to_move_its_workspace() {
    let f = Registered::start();
    let old = f.add("app");
    support::git(&old, &["init", "--quiet"]);
    let new = old.with_file_name("renamed");
    fs::rename(&old, &new).unwrap();
    fs::create_dir(new.join("src")).unwrap();

    let (code, text) = f.doctor_in(&new.join("src"));
    assert_eq!(code, Some(1), "{text}");
    let first = text.lines().next().unwrap();
    assert!(first.starts_with("FIX "), "{text}");
    let command = format!("`langspan workspace move 'app' '{}'`", new.display());
    assert!(first.contains(&command), "{first}");

    let plain = old.with_file_name("plain");
    fs::create_dir(&plain).unwrap();
    let (code, text) = f.doctor_in(&plain);
    assert_eq!(code, Some(0), "no checkout, no renamed project: {text}");
    support::git(&plain, &["init", "--quiet"]);
    fs::remove_dir(f.add("elsewhere")).unwrap();
    let (code, text) = f.doctor_in(&plain);
    assert_eq!(code, Some(1), "{text}");
    let command = format!("`langspan workspace move ID '{}'`", plain.display());
    let first = text.lines().next().unwrap();
    assert!(
        first.contains(&command),
        "one of two, not known which: {first}"
    );

    let (_, text) = f.doctor_in(&new);
    assert!(text.contains("workspace move ID"), "{text}");
    let words = ["workspace", "move", "app", new.to_str().unwrap()];
    f.base.stdout(&words);
    let (_, text) = f.doctor_in(&new);
    assert!(!text.contains("workspace move"), "{text}");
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
