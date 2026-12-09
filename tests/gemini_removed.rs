#![cfg(unix)]
//! Gemini CLI support is removed (issue #246, ADR 0033). `langspan hook
//! gemini-cli` and `--hosts gemini-cli` are refused in one line that names
//! the Gemini CLI files an earlier install wrote, to be cleaned by hand.
//! These tests run the real executable against settings files written the
//! way the last release with the adapter wrote them.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
};

mod support;

/// The refusal's start, and the files it names.
const REFUSAL: &str = "Gemini CLI support was removed";
const FILES: [&str; 3] = [
    "~/.gemini/settings.json",
    ".gemini/settings.json",
    "~/.gemini/GEMINI.md",
];

struct Fixture {
    base: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-gemini");
        fs::create_dir(base.join("work")).unwrap();
        Self { base }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }

    /// Runs `langspan` with this fixture's home and state directory.
    fn langspan(&self, args: &[&str]) -> Output {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .arg("--state-dir")
            .arg(self.state_dir())
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn refused(args: &[&str], output: &Output) {
    assert!(!output.status.success(), "{args:?}: {output:?}");
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{args:?}: one line: {stderr}");
    let stderr = serde_json::from_str::<serde_json::Value>(&stderr)
        .ok()
        .and_then(|error| error["message"].as_str().map(str::to_owned))
        .unwrap_or(stderr);
    assert!(stderr.starts_with(REFUSAL), "{args:?}: {stderr}");
    for file in FILES {
        assert!(stderr.contains(file), "{args:?}: {file}: {stderr}");
    }
    assert!(stderr.contains("by hand"), "{args:?}: {stderr}");
    assert!(!stderr.contains("state directory"), "{args:?}: {stderr}");
}

/// The command the last release wrote for a Gemini CLI hook.
fn old_command(state_dir: &Path) -> String {
    format!(
        "'{}' hook gemini-cli --state-dir '{}' # langspan-managed:gemini-cli:user:v1",
        env!("CARGO_BIN_EXE_langspan"),
        state_dir.display()
    )
}

#[test]
fn the_gemini_hook_is_refused_in_one_line_that_names_the_files_to_clean() {
    let f = Fixture::new();
    for host in ["gemini-cli", "gemini"] {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["hook", host, "--state-dir"])
            .arg(f.state_dir())
            .current_dir(f.work())
            .env_remove("LANGSPAN_AUTOSTART")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let event = serde_json::json!({"session_id":"s","hook_event_name":"BeforeTool",
            "tool_name":"write_file","tool_input":{"content":"x".repeat(1024 * 1024)}});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .expect("the whole event is read, so the host never sees a broken pipe");
        let output = child.wait_with_output().unwrap();
        refused(&["hook", host], &output);
        assert_eq!(
            output.status.code(),
            Some(1),
            "not 2, which Gemini CLI reads as blocking"
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), "", "{host}");
    }
    assert!(
        !f.state_dir().exists(),
        "no coordinator was started and no state was written"
    );
}

#[test]
fn hosts_gemini_cli_is_refused_and_changes_nothing() {
    let f = Fixture::new();
    let settings = f.home().join(".gemini/settings.json");
    let notes = f.home().join(".gemini/GEMINI.md");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let installed = serde_json::to_string_pretty(&serde_json::json!({"hooks": {"BeforeTool": [
        {"hooks": [{"type": "command", "command": old_command(&f.state_dir())}]}
    ]}}))
    .unwrap()
        + "\n";
    fs::write(&settings, &installed).unwrap();
    fs::write(&notes, "# My notes\n").unwrap();
    let project = f.work().join(".gemini/settings.json");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, &installed).unwrap();
    let root = f.work();
    let root = root.to_str().unwrap();
    for args in [
        &["install", "--hosts", "gemini-cli", "--apply"][..],
        &["install", "--hosts", "claude-code,gemini-cli", "--apply"][..],
        &["uninstall", "--hosts", "gemini-cli", "--apply"][..],
        &["uninstall", "--hosts", "gemini", "--apply"][..],
        &["hooks", "remove", "gemini-cli", "--root", root, "--apply"][..],
        &[
            "hooks",
            "install",
            "gemini-cli",
            "--workspace",
            "demo",
            "--root",
            root,
            "--apply",
        ][..],
    ] {
        refused(args, &f.langspan(args));
    }
    assert_eq!(fs::read_to_string(&settings).unwrap(), installed);
    assert_eq!(fs::read_to_string(&project).unwrap(), installed);
    assert_eq!(fs::read_to_string(&notes).unwrap(), "# My notes\n");
    assert!(!f.home().join(".claude").exists());
}
