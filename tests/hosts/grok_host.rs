#![cfg(unix)]
use crate::support;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Event, Outcome, RecordedEvent};
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
};

const CLAUDE: &str = ".claude/settings.json";
const NATIVE: &str = ".grok/hooks/langspan.json";
const CONFIG: &str = ".grok/config.toml";
const CLAUDE_MARK: &str = " # langspan-managed:claude-code:user:v1";
const GROK_MARK: &str = " # langspan-managed:grok:v1";
const SNIPPET: &str = "[compat.claude]\nhooks = false";

struct Home {
    base: PathBuf,
    home: PathBuf,
    state: PathBuf,
}

impl Home {
    fn new() -> Self {
        let base = support::scratch_dir("ls-grok");
        let home = base.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(CLAUDE), "{}\n").unwrap();
        Self {
            state: base.join("state"),
            base,
            home,
        }
    }

    fn with_grok() -> Self {
        let home = Self::new();
        fs::create_dir(home.home.join(".grok")).unwrap();
        home
    }

    fn process(&self, executable: &str) -> Process {
        let mut command = Process::new(executable);
        support::in_home(&mut command, &self.home)
            .current_dir(&self.base)
            .env("LANGSPAN_AUTOSTART", "off");
        for key in [
            "CLAUDE_PROJECT_DIR",
            "GROK_HOME",
            "GROK_HOOK_EVENT",
            "GROK_HOOK_NAME",
            "GROK_SESSION_ID",
            "GROK_WORKSPACE_ROOT",
            "GROK_CLAUDE_HOOKS_ENABLED",
        ] {
            command.env_remove(key);
        }
        command
    }

    fn cli_command(&self, args: &[&str]) -> Process {
        let mut command = self.process(env!("CARGO_BIN_EXE_langspan"));
        command
            .args(args)
            .arg("--home")
            .arg(&self.home)
            .arg("--state-dir")
            .arg(&self.state);
        command
    }

    fn cli(&self, args: &[&str]) -> String {
        let output = self.cli_command(args).output().unwrap();
        if args != ["doctor"] {
            assert!(output.status.success(), "{args:?}: {output:?}");
        }
        format!(
            "{}{}",
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap()
        )
    }

    fn settings(&self, path: &str) -> Value {
        let bytes = fs::read(self.home.join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"));
        serde_json::from_slice(&bytes).unwrap()
    }

    fn prompt_command(&self, path: &str) -> String {
        let settings = self.settings(path);
        let hook = settings["hooks"]["UserPromptSubmit"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hooks"].as_array().unwrap())
            .next()
            .unwrap();
        hook["command"].as_str().unwrap().to_owned()
    }

    fn start(&self) -> (support::Owned, PathBuf) {
        self.cli(&["install", "--apply"]);
        let repo = self.base.join("repo");
        fs::create_dir(&repo).unwrap();
        support::git(&repo, &["init", "--quiet"]);
        let mut daemon = support::Owned::spawn(
            self.process(env!("CARGO_BIN_EXE_langspan"))
                .args(["daemon", "--state-dir"])
                .arg(&self.state)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
        support::daemon_started(&self.state, &mut daemon);
        (daemon, repo)
    }

    fn prompt(&self, command: &str, repo: &Path, session: &str, grok: bool) -> support::Owned {
        let mut shell = self.process("/bin/sh");
        shell
            .args(["-c", &format!("exec {command}")])
            .current_dir(repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if grok {
            shell
                .env("GROK_HOOK_EVENT", "user_prompt_submit")
                .env("GROK_SESSION_ID", session);
        }
        let event = json!({"session_id": session, "cwd": repo, "hook_event_name": "UserPromptSubmit",
                           "prompt_id": "p1", "prompt": "Inspect the example"});
        let mut child = support::Owned::spawn(&mut shell);
        if let Err(e) = child
            .child()
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
        {
            assert_eq!(e.kind(), ErrorKind::BrokenPipe, "{e}");
        }
        child
    }

    fn events(&self) -> Vec<RecordedEvent> {
        let request = Request::new(
            "events",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        let Outcome::Events { events } = client::call(&self.state, &request).unwrap().outcome
        else {
            panic!("expected coordinator event log")
        };
        assert!(events.len() < 1000);
        events
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn setup_writes_where_grok_looks_and_ignores_a_grok_home_it_cannot_use() {
    for value in ["missing-relative", ".", "missing-absolute", "absolute-file"] {
        let h = Home::new();
        let cwd = h.base.join("cwd");
        fs::create_dir(&cwd).unwrap();
        let bin = h.base.join("bin");
        fs::create_dir(&bin).unwrap();
        support::write_executable(bin.join("grok"), "#!/bin/sh\nexit 0\n");
        let grok_home = match value {
            "missing-absolute" => h.base.join(value),
            "absolute-file" => {
                let file = h.base.join(value);
                fs::write(&file, "keep").unwrap();
                file
            }
            _ => PathBuf::from(value),
        };
        let output = h
            .process(env!("CARGO_BIN_EXE_langspan"))
            .args(["setup", "--yes", "--state-dir"])
            .arg(&h.state)
            .current_dir(&cwd)
            .env("PATH", &bin)
            .env("GROK_HOME", &grok_home)
            .output()
            .unwrap();
        assert!(output.status.success(), "{value}: {output:?}");
        assert_eq!(fs::read_dir(&cwd).unwrap().count(), 0, "{value}");
        let own = value == "missing-absolute";
        for file in [NATIVE, CONFIG] {
            let there = grok_home.join(file.strip_prefix(".grok/").unwrap());
            assert_eq!(there.is_file(), own, "{value}: Grok reads its named home");
            assert_eq!(h.home.join(file).is_file(), !own, "{value}");
        }
        if own {
            let doctor = h
                .process(env!("CARGO_BIN_EXE_langspan"))
                .args(["doctor", "--state-dir"])
                .arg(&h.state)
                .env("PATH", &bin)
                .env("GROK_HOME", &grok_home)
                .output()
                .unwrap();
            let found = String::from_utf8(doctor.stdout).unwrap();
            let there = format!(
                "ok grok: LangSpan's hooks are in {}",
                grok_home.join("hooks/langspan.json").display()
            );
            assert!(found.contains(&there), "{found}");
        }
        if value == "absolute-file" {
            assert_eq!(fs::read(grok_home).unwrap(), b"keep");
        }
    }
}

#[test]
fn approving_claude_does_not_write_grok_when_grok_is_off() {
    let h = Home::with_grok();
    let output = h
        .cli_command(&[
            "install",
            "--apply",
            "--hosts",
            "claude-code",
            "--grok",
            "no",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(h.home.join(CLAUDE).is_file());
    assert!(
        !h.home.join(NATIVE).exists(),
        "grok hooks were written for an unchecked Grok"
    );
}

#[test]
fn approving_grok_alone_writes_its_hooks() {
    let base = support::scratch_dir("ls-grok-only");
    let home = base.join("home");
    fs::create_dir_all(home.join(".grok")).unwrap();
    let state = base.join("state");
    let output = support::in_home(&mut Process::new(env!("CARGO_BIN_EXE_langspan")), &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .args([
            "install",
            "--apply",
            "--grok",
            "yes",
            "--home",
            home.to_str().unwrap(),
            "--state-dir",
            state.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(home.join(NATIVE).is_file(), "grok hooks were not written");
    assert!(!home.join(CLAUDE).exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn approving_grok_alone_leaves_unchecked_claude_settings_unchanged() {
    let base = support::scratch_dir("ls-grok-leaves-claude");
    let home = base.join("home");
    fs::create_dir_all(home.join(".grok")).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    let claude_bytes = b"{\r\n  \"theme\": \"dark\",\r\n  \"custom\": [1, 2, 3]\r\n}\r\n";
    fs::write(home.join(CLAUDE), claude_bytes).unwrap();
    let state = base.join("state");
    let output = support::in_home(&mut Process::new(env!("CARGO_BIN_EXE_langspan")), &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .args([
            "install",
            "--apply",
            "--hosts",
            "",
            "--grok",
            "yes",
            "--home",
            home.to_str().unwrap(),
            "--state-dir",
            state.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(home.join(NATIVE).is_file(), "grok hooks were not written");
    assert_eq!(fs::read(home.join(CLAUDE)).unwrap(), claude_bytes);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn grok_native_hook_groups_round_trip_without_post_tool_batch() {
    let h = Home::with_grok();
    h.cli(&["install", "--apply"]);
    let mut expected = h.settings(CLAUDE)["hooks"].clone();
    for event in ["PostToolBatch", "Interrupt"] {
        expected.as_object_mut().unwrap().remove(event).unwrap();
    }
    expected["SubagentStart"] = expected["SubagentStop"].clone();
    expected["PermissionDenied"] = expected["PreToolUse"].clone();
    for event in ["PostToolUse", "PostToolUseFailure"] {
        let every_tool = expected[event][0].as_object_mut().unwrap();
        every_tool.remove("matcher").unwrap();
    }
    let mut native = h.settings(NATIVE);
    for groups in native["hooks"].as_object_mut().unwrap().values_mut() {
        for group in groups.as_array_mut().unwrap() {
            for hook in group["hooks"].as_array_mut().unwrap() {
                let command = hook["command"].as_str().unwrap();
                let body = command.strip_suffix(GROK_MARK).expect("native marker");
                let (before, after) = body.split_once(" --caller grok").expect("native caller");
                assert!(after.is_empty() || after.starts_with(' '));
                hook["command"] = json!(format!("{before}{after}{CLAUDE_MARK}"));
            }
        }
    }
    assert_eq!(native, json!({"hooks": expected}));
    let path = h.home.join(NATIVE);
    let first = fs::read(&path).unwrap();
    let mut nine = h.settings(NATIVE);
    for event in ["SubagentStart", "PermissionDenied"] {
        nine["hooks"]
            .as_object_mut()
            .unwrap()
            .remove(event)
            .unwrap();
    }
    fs::write(&path, nine.to_string()).unwrap();
    let other = h.home.join(".grok/hooks/other.json");
    let foreign = b"{ \"hooks\": {} }\r\n";
    fs::write(&other, foreign).unwrap();
    h.cli(&["install", "--apply"]);
    assert_eq!(fs::read(&path).unwrap(), first);
    h.cli(&["uninstall", "--apply"]);
    assert!(!path.exists());
    assert_eq!(fs::read(other).unwrap(), foreign);
}

#[test]
fn dry_run_leaves_grok_empty_and_install_never_creates_a_grok_home() {
    let h = Home::new();
    h.cli(&["install", "--apply"]);
    let dir = h.home.join(".grok");
    assert!(!dir.exists());
    fs::create_dir(&dir).unwrap();
    h.cli(&["install"]);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}

#[test]
fn config_and_its_directory_survive_install_and_uninstall_without_a_backup() {
    let h = Home::with_grok();
    let config = b"# keep my settings\r\n[compat.cursor]\r\nhooks = false # just Cursor\r\n";
    fs::write(h.home.join(CONFIG), config).unwrap();
    for action in ["install", "uninstall"] {
        h.cli(&[action, "--apply"]);
        let now = fs::read(h.home.join(CONFIG)).unwrap();
        assert!(now.starts_with(config));
        assert_eq!(now == config, action == "uninstall");
        for entry in fs::read_dir(h.home.join(".grok")).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(
                name == "config.toml" || name == "hooks",
                "unexpected {name:?}"
            );
        }
    }
}

#[test]
fn a_grok_config_that_is_a_symlink_stops_neither_install_nor_uninstall() {
    let h = Home::with_grok();
    let (link, target) = (h.home.join(CONFIG), h.home.join("dotfiles.toml"));
    fs::write(&target, "[compat.cursor]\nhooks = false\n").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    for action in ["install", "uninstall"] {
        let shown = h.cli(&[action, "--apply"]);
        let named = shown.contains("is a symlink, so it was left as it is");
        assert_eq!(named, action == "install", "{shown}");
        assert_eq!(h.home.join(NATIVE).exists(), action == "install");
        assert!(link.is_symlink());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "[compat.cursor]\nhooks = false\n"
        );
    }
}

fn has_snippet(text: &str) -> bool {
    let lines: Vec<_> = text.lines().collect();
    lines
        .windows(2)
        .any(|w| w == ["[compat.claude]", "hooks = false"])
}

#[test]
fn grok_import_on_warns_without_adding_a_doctor_failure() {
    let h = Home::with_grok();
    fs::write(h.home.join(CONFIG), "[compat.cursor]\nhooks = false\n").unwrap();
    fs::write(h.home.join(".claude.json"), "{}").unwrap();
    let (_daemon, _repo) = h.start();
    let install = h.cli(&["install", "--apply"]);
    let doctor = h.cli(&["doctor"]);
    for text in [&install, &doctor] {
        assert!(has_snippet(text), "{text}");
        assert!(
            text.contains(h.home.join(CONFIG).to_str().unwrap()),
            "{text}"
        );
        assert!(text.contains(".claude/settings.json"), "{text}");
    }
    assert!(install.to_lowercase().contains("warn"), "{install}");
    assert!(
        doctor
            .lines()
            .any(|line| line.contains("warn") && line.contains("grok:")),
        "{doctor}"
    );
    assert!(!doctor.contains("FIX grok:"), "{doctor}");
    fs::write(h.home.join(CONFIG), SNIPPET).unwrap();
    let import_off = h.cli(&["doctor"]);
    assert_eq!(
        import_off.lines().last(),
        Some("Nothing needs attention."),
        "{import_off}"
    );
    fs::remove_file(h.home.join(CONFIG)).unwrap();
    assert!(
        h.cli_command(&["doctor"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn import_off_uses_the_explicit_home_config_and_doctor_reports_it() {
    let h = Home::with_grok();
    for config in [
        SNIPPET,
        " [compat.claude] # Grok\r\n hooks  =  false # local choice\r\n",
        "compat.claude.hooks = false\n",
        "[compat]\nclaude.hooks = false\n",
    ] {
        fs::write(h.home.join(CONFIG), config).unwrap();
        let install = h.cli(&["install", "--apply"]);
        assert!(!has_snippet(&install), "{install}");
        assert!(
            !install.lines().any(|line| {
                let line = line.to_lowercase();
                line.contains("warn") && line.contains("grok")
            }),
            "{install}"
        );
        let doctor = h.cli(&["doctor"]);
        assert!(
            doctor.contains("ok grok: Claude Code hook import is off"),
            "{doctor}"
        );
    }
}

#[test]
fn doctor_reports_missing_and_installed_native_hooks_only_when_grok_exists() {
    let h = Home::new();
    assert!(!h.cli(&["doctor"]).contains("grok:"));
    fs::create_dir(h.home.join(".grok")).unwrap();
    let path = h.home.join(NATIVE);
    let before = h.cli(&["doctor"]);
    assert!(
        before.contains(&format!(
            "FIX grok: LangSpan's hooks are missing or out of date in {}; run langspan install --apply",
            path.display()
        )),
        "{before}"
    );
    h.cli(&["install", "--apply"]);
    let after = h.cli(&["doctor"]);
    assert!(
        after.contains(&format!(
            "ok grok: LangSpan's hooks are in {}",
            path.display()
        )),
        "{after}"
    );
}

fn prompt_count(events: &[RecordedEvent], attributed: &str) -> usize {
    events.iter().filter(|record| {
        matches!(&record.event, Event::SessionPrompted { session_id, .. } if session_id == attributed)
    }).count()
}

#[test]
fn imported_and_native_hooks_record_exactly_one_grok_prompt() {
    let h = Home::with_grok();
    let (_daemon, repo) = h.start();
    let imported = h.prompt_command(CLAUDE);
    let before = h.events();

    let ignored = h
        .prompt(&imported, &repo, "shared", true)
        .wait_with_output();
    assert_eq!(ignored.status.code(), Some(0));
    assert_eq!(
        h.events().len(),
        before.len(),
        "imported hook appended coordinator events"
    );
    assert!(ignored.stdout.is_empty(), "{ignored:?}");

    let native = h.prompt_command(NATIVE);
    let result = h.prompt(&native, &repo, "shared", true).wait_with_output();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(prompt_count(&h.events(), "grok.shared"), 1);
    assert_eq!(prompt_count(&h.events(), "claude-code.shared"), 0);
    let status = h
        .process(env!("CARGO_BIN_EXE_langspan"))
        .args(["status", "--state-dir"])
        .arg(&h.state)
        .output()
        .unwrap();
    let status = String::from_utf8(status.stdout).unwrap();
    assert!(status.contains("grok.shared"), "{status}");
    assert!(!status.contains("claude-code"), "{status}");

    let plain = h
        .prompt(&imported, &repo, "plain", false)
        .wait_with_output();
    assert!(plain.status.success(), "{plain:?}");
    assert_eq!(prompt_count(&h.events(), "claude-code.plain"), 1);
}

#[test]
fn exported_grok_hook_event_warns_in_doctor() {
    let h = Home::with_grok();
    h.cli(&["install", "--apply"]);
    let plain = h.cli(&["doctor"]);
    assert!(!plain.contains("GROK_HOOK_EVENT"));
    let output = h
        .cli_command(&["doctor"])
        .env("GROK_HOOK_EVENT", "PreToolUse")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.lines()
            .any(|line| line.contains("warn") && line.contains("GROK_HOOK_EVENT")),
        "{text}"
    );
    assert_eq!(text.lines().last(), plain.lines().last());
}

#[test]
fn imported_grok_command_accepts_a_large_prompt() {
    let h = Home::with_grok();
    h.cli(&["install", "--apply"]);
    let command = h.prompt_command(CLAUDE);
    let mut child = support::Owned::spawn(
        h.process("/bin/sh")
            .args(["-c", &format!("exec {command}")])
            .env("GROK_HOOK_EVENT", "UserPromptSubmit")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    );
    let payload = json!({"prompt": "x".repeat(200 * 1024)}).to_string();
    child
        .child()
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let output = child.wait_with_output();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
}

#[test]
fn grok_import_warning_appears_once_per_install_or_setup() {
    for args in [&["install", "--apply"][..], &["setup"], &["setup", "--yes"]] {
        let h = Home::with_grok();
        let text = h.cli(args);
        assert_eq!(text.matches(SNIPPET).count(), 1, "{args:?}: {text}");
    }
}

fn grok_status_command(text: &str) -> String {
    let table: toml::Table = toml::from_str(text).unwrap();
    let line = &table["ui"]["status_line"];
    assert_eq!(line["type"].as_str(), Some("command"), "{text}");
    line["command"].as_str().unwrap().to_owned()
}

#[test]
fn statusline_on_writes_grok_command_line_and_uninstall_removes_only_it() {
    let h = Home::with_grok();
    let config = "# keep my settings\n[compat.cursor]\nhooks = false\n";
    let path = h.home.join(CONFIG);
    fs::write(&path, config).unwrap();
    let dry = h.cli(&["install"]);
    assert!(dry.contains("config.toml would become:"), "{dry}");
    assert!(dry.contains("[ui.status_line]"), "{dry}");
    assert_eq!(fs::read_to_string(&path).unwrap(), config);

    h.cli(&["install", "--apply"]);
    let written = fs::read_to_string(&path).unwrap();
    let claude = h.settings(CLAUDE)["statusLine"]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    let command = grok_status_command(&written);
    assert_eq!(command, claude);
    let block = written
        .strip_prefix(config)
        .expect("the person's lines stay first");
    let quoted = block
        .strip_prefix("\n[ui.status_line]\ntype = \"command\"\ncommand = ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{block}"));
    assert_eq!(
        grok_status_command(&format!(
            "[ui.status_line]\ntype = \"command\"\ncommand = {quoted}"
        )),
        claude
    );
    let output = h
        .process("/bin/sh")
        .args(["-c", &command])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim_end(),
        "◆ langspan  paused · run langspan to restart"
    );

    for again in [&["install", "--apply"][..], &["install", "--apply"]] {
        h.cli(again);
        assert_eq!(fs::read_to_string(&path).unwrap(), written, "{again:?}");
    }
    h.cli(&["uninstall", "--apply"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), config);
}

#[test]
fn statusline_on_creates_grok_config_and_off_removes_the_file_it_made() {
    let h = Home::with_grok();
    let path = h.home.join(CONFIG);
    h.cli(&["install", "--apply"]);
    let written = fs::read_to_string(&path).unwrap();
    assert!(
        written.starts_with("[ui.status_line]\ntype = \"command\"\n"),
        "{written}"
    );
    assert!(
        grok_status_command(&written)
            .ends_with(" statusline # langspan-managed:claude-code:statusline:v1")
    );
    h.cli(&["install", "--statusline", "off", "--apply"]);
    assert!(!path.exists());
    let shown = h.cli(&["install", "--apply"]);
    assert!(
        shown.contains("Grok Build's status line from LangSpan stays off"),
        "{shown}"
    );
    assert!(!path.exists());
    for again in [
        &["install", "--statusline", "on", "--apply"][..],
        &["install", "--apply"],
    ] {
        h.cli(again);
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
    }
    h.cli(&["uninstall", "--apply"]);
    assert!(!path.exists());
}

#[test]
fn grok_gets_its_status_line_before_its_hooks_and_a_linked_config_is_named_on_uninstall() {
    let h = Home::with_grok();
    let path = h.home.join(CONFIG);
    let shown = h.cli(&["install", "--apply"]);
    let wrote = |file: &str| shown.find(&format!("Wrote {}", file)).expect(&shown);
    let hooks = h.home.join(NATIVE);
    assert!(
        wrote(path.to_str().unwrap()) < wrote(hooks.to_str().unwrap()),
        "{shown}"
    );
    let target = h.home.join("grok-config.toml");
    fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let shown = h.cli(&["uninstall", "--apply"]);
    let line = format!(
        "{} is a symlink, so it was left as it is; LangSpan's part in it stays",
        path.display()
    );
    assert!(shown.contains(&line), "{shown}");
    assert!(!hooks.exists());
}

#[test]
fn statusline_on_leaves_a_grok_status_line_of_the_persons_own_and_says_so() {
    let h = Home::with_grok();
    let mine = "[ui.status_line]\ntype = \"builtin\"\nitems = [\"cwd\", \"model\"]\n";
    let path = h.home.join(CONFIG);
    fs::write(&path, mine).unwrap();
    let applied = h.cli(&["install", "--apply"]);
    assert!(
        applied.contains("Grok Build already has a status line"),
        "{applied}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
    h.cli(&["uninstall", "--apply"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
}

#[test]
fn statusline_on_reaches_grok_build_selected_alone() {
    let h = Home::with_grok();
    let path = h.home.join(CONFIG);
    let alone = |choice: &str| {
        h.cli(&[
            "install",
            "--hosts",
            "",
            "--grok",
            "yes",
            "--statusline",
            choice,
            "--apply",
        ])
    };
    alone("on");
    let written = fs::read_to_string(&path).unwrap();
    assert!(
        grok_status_command(&written)
            .ends_with(" statusline # langspan-managed:claude-code:statusline:v1"),
        "{written}"
    );
    assert_eq!(h.settings(CLAUDE), json!({}));
    alone("on");
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
    alone("off");
    assert!(!path.exists());
}

#[test]
fn grok_build_alone_uninstall_removes_only_the_status_line_and_its_plan_hides_the_rest() {
    let h = Home::with_grok();
    fs::remove_dir_all(h.home.join(".claude")).unwrap();
    let path = h.home.join(CONFIG);
    let mine = "[mcp_servers.example.env]\nEXAMPLE_VALUE = \"PUBLIC_REVIEW_CANARY\"\n";
    fs::write(&path, mine).unwrap();
    let alone = ["--hosts", "", "--grok", "yes"];
    let install = [&["install"][..], &alone].concat();
    let dry = h.cli(&install);
    assert!(dry.contains("[ui.status_line]"), "{dry}");
    assert!(!dry.contains("PUBLIC_REVIEW_CANARY"), "{dry}");
    let apply = [&install[..], &["--apply"]].concat();
    h.cli(&apply);
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.starts_with(mine), "{written}");
    assert!(written.contains("[ui.status_line]"), "{written}");
    assert!(h.home.join(NATIVE).exists());

    h.cli(&[&["uninstall"][..], &alone, &["--apply"]].concat());
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
    assert!(!h.home.join(NATIVE).exists());

    h.cli(&apply);
    h.cli(&["uninstall", "--apply"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
    assert!(!h.home.join(NATIVE).exists(), "every host is Grok too");
}

#[test]
fn setup_with_grok_build_alone_installs_its_status_line() {
    let h = Home::with_grok();
    fs::remove_dir_all(h.home.join(".claude")).unwrap();
    let path = h.home.join(CONFIG);
    let plan = h.cli(&["setup", "--grok", "yes", "--verbose"]);
    assert!(plan.contains("[ui.status_line]"), "{plan}");
    assert!(!path.exists(), "{plan}");
    h.cli(&["setup", "--grok", "yes", "--yes"]);
    let written = fs::read_to_string(&path).unwrap();
    assert!(
        grok_status_command(&written)
            .ends_with(" statusline # langspan-managed:claude-code:statusline:v1"),
        "{written}"
    );
    assert!(h.home.join(NATIVE).exists());
    assert!(!h.home.join(".claude").exists());
    h.cli(&["setup", "--grok", "yes", "--yes"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
    h.cli(&["uninstall", "--hosts", "", "--grok", "yes", "--apply"]);
    assert!(!path.exists());
}

#[test]
fn what_grok_build_shares_with_codex_stays_until_grok_build_goes_too() {
    let h = Home::with_grok();
    fs::remove_dir_all(h.home.join(".claude")).unwrap();
    fs::create_dir(h.home.join(".codex")).unwrap();
    let grok = ["--grok", "yes", "--apply"];
    h.cli(&[&["install", "--hosts", "codex"][..], &grok].concat());
    let skill = h.home.join(".agents/skills/langspan-start/SKILL.md");
    let push_check = || {
        fs::read_to_string(h.home.join(".gitconfig"))
            .unwrap_or_default()
            .contains("langspan")
    };
    assert!(skill.is_file() && push_check());

    h.cli(&["uninstall", "--hosts", "codex", "--apply"]);
    assert!(h.home.join(NATIVE).is_file());
    assert!(skill.is_file() && push_check(), "Grok Build uses both");

    h.cli(&[&["uninstall", "--hosts", ""][..], &grok].concat());
    assert!(!h.home.join(NATIVE).exists() && !skill.exists() && !push_check());
}
