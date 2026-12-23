#![cfg(unix)]
//! Cursor and Hermes support is removed. A hook an earlier version put in
//! their settings ends quietly, `uninstall` still takes the old entries out,
//! and asking for either tool by name says what to do instead. The settings
//! here are written the way LangSpan 0.70.0 wrote them. What is verified is
//! the real executable's exit status and the files it leaves, so the tests
//! run it.

mod support;

use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Output},
};

const CURSOR: &str = "Cursor support was removed; `langspan uninstall --hosts cursor --apply` takes LangSpan's old hooks and MCP server entry out of its settings.";
const HERMES: &str = "Hermes support was removed; `langspan uninstall --hosts hermes --apply` takes LangSpan's old entries out of its settings.";
const EXE: &str = env!("CARGO_BIN_EXE_langspan");

struct Fixture {
    base: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-removed");
        for dir in ["home/.cursor", "home/.hermes", "work/.cursor/rules"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        Self { base }
    }
    fn state(&self) -> PathBuf {
        self.base.join("state")
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn write(&self, file: &str, text: &str) {
        fs::write(self.base.join(file), text).unwrap();
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.base.join(file)).unwrap()
    }
    fn json(&self, file: &str) -> Value {
        serde_json::from_str(&self.read(file)).unwrap()
    }
    fn exists(&self, file: &str) -> bool {
        self.base.join(file).exists()
    }
    fn langspan(&self, args: &[&str]) -> Output {
        let mut command = Process::new(EXE);
        support::in_home(&mut command, &self.base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .current_dir(&self.base)
            .args(args)
            .arg("--state-dir")
            .arg(self.state())
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.langspan(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
    /// Everything 0.70.0's `install --hosts cursor,hermes --statusline on`
    /// wrote, beside the owner's own entries, for the coordinator in `state`.
    fn old_install(&self, state: &Path) {
        let mut hooks = own_hooks();
        add_cursor_hooks(&mut hooks, "cursor:user:v1", state, "");
        self.write("home/.cursor/hooks.json", &hooks.to_string());
        let mut mcp = own_mcp();
        mcp["mcpServers"]["langspan"] = server(state);
        self.write("home/.cursor/mcp.json", &mcp.to_string());
        let mut config = own_config();
        config["statusLine"] = json!({"type": "command", "command": format!(
            "'{EXE}' --state-dir '{}' statusline # langspan-managed:claude-code:statusline:v1",
            state.display()
        )});
        self.write("home/.cursor/cli-config.json", &config.to_string());
        self.write(
            "home/.hermes/config.yaml",
            &format!("{BEFORE}{}{AFTER}", hermes_block(state)),
        );
    }
    /// The owner's own settings are all that is left of `old_install`.
    fn assert_only_the_owners(&self) {
        assert_eq!(self.json("home/.cursor/hooks.json"), own_hooks());
        assert_eq!(self.json("home/.cursor/mcp.json"), own_mcp());
        assert_eq!(self.json("home/.cursor/cli-config.json"), own_config());
        assert_eq!(
            self.read("home/.hermes/config.yaml"),
            format!("{BEFORE}{AFTER}")
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

const BEFORE: &str = "model:\n  default: example\nmcp_servers: {}\n# kept\n";
const AFTER: &str = "display:\n  compact: true\n";

fn own_hooks() -> Value {
    json!({"version": 1, "hooks": {
        "afterFileEdit": [{"command": ".cursor/hooks/format.sh"}],
        "preToolUse": [{"command": "./guard.sh", "matcher": "Shell"}],
    }})
}

fn own_mcp() -> Value {
    json!({"mcpServers": {"other": {"command": "npx", "args": ["-y", "mcp-server"]}}})
}

fn own_config() -> Value {
    json!({"version": 1, "example": {"env": {"EXAMPLE_VALUE": "PUBLIC_REVIEW_CANARY"}}})
}

fn server(state: &Path) -> Value {
    json!({"type": "stdio", "command": EXE, "args": ["mcp", "--state-dir", state]})
}

/// The hook command 0.70.0 wrote for Cursor: its mark is an assignment
/// before the command, and a project's names its workspace and root.
fn cursor_command(mark: &str, state: &Path, project: &str) -> String {
    format!(
        "LANGSPAN_MANAGED={mark} '{EXE}' hook cursor --state-dir '{}'{project}",
        state.display()
    )
}

fn add_cursor_hooks(settings: &mut Value, mark: &str, state: &Path, project: &str) {
    let command = cursor_command(mark, state, project);
    for (event, matcher) in [
        ("preToolUse", Some("^(Write|Delete|Shell)$")),
        ("postToolUse", Some("^(Write|Delete|Shell|Read|Grep)$")),
        ("postToolUseFailure", Some("^(Write|Delete|Shell)$")),
        ("sessionStart", None),
        ("beforeSubmitPrompt", None),
        ("sessionEnd", None),
    ] {
        let mut entry = json!({"type": "command", "command": command, "timeout": 5});
        if let Some(matcher) = matcher {
            entry["matcher"] = json!(matcher);
        }
        let entries = &mut settings["hooks"][event];
        if entries.is_null() {
            *entries = json!([]);
        }
        entries.as_array_mut().unwrap().push(entry);
    }
}

fn hermes_command(state: &Path) -> String {
    format!("'{EXE}' hook hermes --state-dir '{}'", state.display())
}

fn hermes_block(state: &Path) -> String {
    let command = format!("command: \"{}\"\n      timeout: 5\n", hermes_command(state));
    [
        "# langspan:begin (LangSpan's Hermes agent hooks, ADR 0053; `langspan uninstall --hosts hermes --apply` removes this block)\nhooks:\n",
        "  pre_tool_call:\n    - matcher: \"write_file|patch|terminal\"\n      ",
        &command,
        "  post_tool_call:\n    - matcher: \"write_file|patch|terminal|read_file|search_files\"\n      ",
        &command,
        "  pre_llm_call:\n    - ",
        &command,
        "  on_session_finalize:\n    - ",
        &command,
        "# langspan:end\n",
    ]
    .concat()
}

/// The one line of `output`'s stderr, whether plain or a JSON log line.
fn said(output: &Output) -> String {
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(stderr.lines().count(), 1, "one line: {stderr}");
    serde_json::from_str::<Value>(&stderr)
        .ok()
        .and_then(|line| line["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| stderr.trim_end().to_owned())
}

/// Each old command as its host runs it: through a shell, with an event
/// larger than a pipe holds. A coordinator may start on demand here; none
/// does.
#[test]
fn an_old_hook_decides_nothing_says_one_line_and_starts_no_coordinator() {
    let f = Fixture::new();
    let state = f.state();
    let work = f.work();
    let project = format!(" --workspace 'work' --root '{}'", work.display());
    let project_line = format!(
        "Cursor support was removed, so this project hook did nothing; `langspan hooks remove cursor --root '{}' --apply` takes it and LangSpan's MCP server entry out.",
        work.display()
    );
    let event = json!({
        "hook_event_name": "preToolUse", "tool_name": "Write", "cwd": work,
        "tool_input": {"file_path": work.join("a.txt"), "content": "x".repeat(1 << 18)},
    });
    for (command, expected) in [
        (cursor_command("cursor:user:v1", &state, ""), CURSOR),
        (
            cursor_command("cursor:v1", &state, &project),
            project_line.as_str(),
        ),
        (hermes_command(&state), HERMES),
    ] {
        let script = f.base.join("run.sh");
        fs::write(
            &script,
            format!("{command} <<'EVENT_EOF'\n{event}\nEVENT_EOF\n"),
        )
        .unwrap();
        let mut shell = Process::new("/bin/sh");
        let output = support::in_home(&mut shell, &f.base.join("home"))
            .env_remove("LANGSPAN_AUTOSTART")
            .arg(&script)
            .current_dir(&work)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{command}: {output:?}");
        assert!(output.stdout.is_empty(), "{command}: {output:?}");
        assert_eq!(said(&output), expected, "{command}");
        assert!(!state.exists(), "{command}: no state directory is made");
    }
}

#[test]
fn asking_for_a_removed_tool_by_name_says_so_and_writes_nothing() {
    let f = Fixture::new();
    let root = f.work().display().to_string();
    for (name, sentence) in [("cursor", CURSOR), ("hermes", HERMES)] {
        let both = format!("codex,{name}");
        for args in [
            vec!["install", "--hosts", name, "--apply"],
            vec!["install", "--hosts", &both, "--apply"],
            vec!["setup", "--hosts", name, "--yes"],
            vec![
                "hooks",
                "install",
                name,
                "--workspace",
                "work",
                "--root",
                &root,
                "--apply",
            ],
        ] {
            let output = f.langspan(&args);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
            assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
            assert_eq!(said(&output), sentence, "{args:?}");
            assert!(!f.exists("home/.codex"), "{args:?}");
            assert!(!f.exists("state"), "{args:?}");
        }
    }
}

#[test]
fn uninstall_by_name_takes_out_only_langspans_entries_and_leaves_the_coordinator() {
    let f = Fixture::new();
    let state = f.state();
    let _daemon = support::coordinator(&state);
    f.old_install(&state);
    let before = f.read("home/.cursor/hooks.json");
    let dry = f.ok(&["uninstall", "--hosts", "cursor,hermes"]);
    assert!(
        dry.contains("hooks.json") && dry.contains("config.yaml"),
        "{dry}"
    );
    assert!(!dry.contains("PUBLIC_REVIEW_CANARY"), "{dry}");
    assert!(!dry.contains("coordinator would be stopped"), "{dry}");
    assert_eq!(f.read("home/.cursor/hooks.json"), before, "a dry run");

    let applied = f.ok(&["uninstall", "--hosts", "cursor,hermes", "--apply"]);
    assert!(!applied.contains("Stopped the coordinator"), "{applied}");
    f.assert_only_the_owners();
    f.ok(&["status"]);

    let again = f.ok(&["uninstall", "--hosts", "cursor,hermes", "--apply"]);
    assert_eq!(again.matches("nothing to remove").count(), 2, "{again}");
    f.assert_only_the_owners();
}

#[test]
fn a_list_that_names_a_removed_tool_and_a_supported_one_uninstalls_both() {
    let f = Fixture::new();
    f.ok(&["install", "--hosts", "codex", "--apply"]);
    assert!(f.exists("home/.codex/hooks.json"));
    f.old_install(&f.state());
    f.ok(&["uninstall", "--hosts", "codex,hermes", "--apply"]);
    assert!(!f.exists("home/.codex/hooks.json"));
    assert_eq!(
        f.read("home/.hermes/config.yaml"),
        format!("{BEFORE}{AFTER}")
    );
    let cursor = f.read("home/.cursor/hooks.json");
    assert!(cursor.contains("LANGSPAN_MANAGED"), "{cursor}");
}

#[test]
fn a_plain_uninstall_takes_the_old_entries_out_too() {
    let f = Fixture::new();
    f.old_install(&f.state());
    f.ok(&["uninstall", "--apply"]);
    f.assert_only_the_owners();
}

#[test]
fn files_that_held_only_langspans_entries_are_removed() {
    let f = Fixture::new();
    let state = f.state();
    let mut hooks = json!({"version": 1, "hooks": {}});
    add_cursor_hooks(&mut hooks, "cursor:user:v1", &state, "");
    f.write("home/.cursor/hooks.json", &hooks.to_string());
    let mcp = json!({"mcpServers": {"langspan": server(&state)}});
    f.write("home/.cursor/mcp.json", &mcp.to_string());
    f.write("home/.hermes/config.yaml", &hermes_block(&state));
    f.ok(&["uninstall", "--hosts", "cursor,hermes", "--apply"]);
    for file in [
        "home/.cursor/hooks.json",
        "home/.cursor/mcp.json",
        "home/.hermes/config.yaml",
    ] {
        assert!(!f.exists(file), "{file}");
    }
}

#[test]
fn a_plain_uninstall_leaves_another_coordinators_entries_and_notes_a_file_it_cannot_read() {
    let f = Fixture::new();
    f.old_install(&f.base.join("other-state"));
    let files = ["home/.cursor/hooks.json", "home/.hermes/config.yaml"];
    let before = files.map(|file| f.read(file));
    f.ok(&["uninstall", "--apply"]);
    assert_eq!(files.map(|file| f.read(file)), before);

    f.write("home/.cursor/hooks.json", "{ not json");
    let broken = format!("{BEFORE}# langspan:begin\nhooks: {{}}\n");
    f.write("home/.hermes/config.yaml", &broken);
    let shown = f.ok(&["uninstall", "--apply"]);
    for name in ["cursor", "hermes"] {
        let note = format!("Not checked for LangSpan's old {name} entries: ");
        assert!(shown.contains(&note), "{shown}");
        let named = f.langspan(&["uninstall", "--hosts", name, "--apply"]);
        assert!(!named.status.success(), "{name}: {named:?}");
    }
    assert_eq!(f.read("home/.cursor/hooks.json"), "{ not json");
    assert_eq!(f.read("home/.hermes/config.yaml"), broken);
}

/// A damaged or linked file is noted, and the tool's other files are still
/// cleaned.
#[test]
fn a_plain_uninstall_cleans_the_healthy_files_beside_a_damaged_or_linked_one() {
    let f = Fixture::new();
    f.old_install(&f.state());
    f.write("home/.cursor/hooks.json", "{ not json");
    let mcp = f.read("home/.cursor/mcp.json");
    f.write("mcp-target.json", &mcp);
    let link = f.base.join("home/.cursor/mcp.json");
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(f.base.join("mcp-target.json"), &link).unwrap();
    let shown = f.ok(&["uninstall", "--apply"]);
    let notes: Vec<_> = shown
        .lines()
        .filter(|l| l.contains("Not checked"))
        .collect();
    assert_eq!(notes.len(), 2, "{shown}");
    assert!(notes[0].contains("hooks.json is not valid JSON"), "{shown}");
    assert!(notes[1].contains("refusing settings symlink"), "{shown}");
    assert!(!shown.contains("--settings"), "uninstall has none: {shown}");
    assert_eq!(f.json("home/.cursor/cli-config.json"), own_config());
    assert_eq!(f.read("mcp-target.json"), mcp);
    assert!(link.is_symlink());
}

/// Each file is judged by the coordinator its own entries name.
#[test]
fn a_plain_uninstall_leaves_a_file_that_names_another_coordinator() {
    let f = Fixture::new();
    f.old_install(&f.base.join("other-state"));
    let config = f.read("home/.cursor/cli-config.json");
    let mut mcp = own_mcp();
    mcp["mcpServers"]["langspan"] = server(&f.state());
    f.write("home/.cursor/mcp.json", &mcp.to_string());
    f.ok(&["uninstall", "--apply"]);
    assert_eq!(f.json("home/.cursor/mcp.json"), own_mcp());
    assert_eq!(f.read("home/.cursor/cli-config.json"), config);
    assert!(
        f.read("home/.cursor/hooks.json")
            .contains("LANGSPAN_MANAGED")
    );
}

#[test]
fn a_plain_uninstall_knows_its_state_directory_through_a_link() {
    let f = Fixture::new();
    fs::create_dir(f.state()).unwrap();
    let link = f.base.join("state-link");
    std::os::unix::fs::symlink(f.state(), &link).unwrap();
    f.old_install(&link);
    f.ok(&["uninstall", "--apply"]);
    f.assert_only_the_owners();
}

/// An entry the person changed is theirs, as for every other host.
#[test]
fn an_edited_entry_is_kept() {
    let f = Fixture::new();
    let command = cursor_command("cursor:user:v1", &f.state(), "") + " ; ./mine.sh";
    let entry = json!({"type": "command", "command": command});
    let hooks = json!({"version": 1, "hooks": {"preToolUse": [entry]}});
    f.write("home/.cursor/hooks.json", &hooks.to_string());
    f.ok(&["uninstall", "--hosts", "cursor", "--apply"]);
    assert_eq!(f.json("home/.cursor/hooks.json"), hooks);
}

#[test]
fn a_projects_old_cursor_entries_are_removed_by_the_command_its_hook_names() {
    let f = Fixture::new();
    let state = f.state();
    let root = f.work().display().to_string();
    let project = format!(" --workspace 'work' --root '{root}'");
    let mut hooks = own_hooks();
    add_cursor_hooks(&mut hooks, "cursor:v1", &state, &project);
    f.write("work/.cursor/hooks.json", &hooks.to_string());
    let mut mcp = own_mcp();
    mcp["mcpServers"]["langspan"] = server(&state);
    f.write("work/.cursor/mcp.json", &mcp.to_string());
    let rule = "work/.cursor/rules/langspan.mdc";
    f.write(
        rule,
        "---\nalwaysApply: true\n---\n<!-- langspan-managed:skill:v1 -->\n# Text\n",
    );
    f.ok(&["hooks", "remove", "cursor", "--root", &root]);
    assert!(f.exists(rule), "a dry run");
    let apply = ["hooks", "remove", "cursor", "--root", &root, "--apply"];
    f.ok(&apply);
    assert_eq!(f.json("work/.cursor/hooks.json"), own_hooks());
    assert_eq!(f.json("work/.cursor/mcp.json"), own_mcp());
    assert!(!f.exists(rule));

    f.write(rule, "# My own rule\n");
    let again = f.ok(&apply);
    assert!(again.contains("nothing to remove"), "{again}");
    assert_eq!(f.read(rule), "# My own rule\n");
}

#[test]
fn a_projects_removal_takes_a_settings_file_and_refuses_a_root_that_is_not_there() {
    let f = Fixture::new();
    let root = f.work().display().to_string();
    let project = format!(" --workspace 'work' --root '{root}'");
    let mut hooks = own_hooks();
    add_cursor_hooks(&mut hooks, "cursor:v1", &f.state(), &project);
    f.write("elsewhere.json", &hooks.to_string());
    let settings = f.base.join("elsewhere.json");
    let link = f.work().join(".cursor/hooks.json");
    std::os::unix::fs::symlink(&settings, &link).unwrap();

    let remove = ["hooks", "remove", "cursor", "--apply", "--root"];
    let linked = f.langspan(&[&remove[..], &[&root]].concat());
    assert_eq!(linked.status.code(), Some(1), "{linked:?}");
    assert!(said(&linked).contains("with --settings"), "{linked:?}");
    let named = [
        &remove[..],
        &[&root, "--settings", settings.to_str().unwrap()],
    ]
    .concat();
    f.ok(&named);
    assert_eq!(f.json("elsewhere.json"), own_hooks());

    let missing = f.langspan(&[&remove[..], &["no-such-directory"]].concat());
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(
        said(&missing).contains("cannot resolve --root"),
        "{missing:?}"
    );
}

/// Cursor also runs the hooks in Claude Code's settings, with its own
/// payload. The adapter must not take those for a Claude Code session's, or
/// a person with both open would have writes refused under a session that
/// does not exist. The events are as cursor-agent 2026.12.01 sent them, and
/// another session holds the file, so a decision would be a refusal.
#[test]
fn the_claude_code_adapter_ignores_an_event_cursor_sends_it() {
    const BOB: &str = "00000000-0000-4000-8000-00000000000b";
    const ID: &str = "00000000-0000-4000-8000-0000000000c1";
    let f = Fixture::new();
    let _daemon = support::coordinator(&f.state());
    let work = f.work();
    support::git(&work, &["init", "--quiet", "-b", "main"]);
    let file = work.join("a.txt");
    let run = |event: &Value| {
        let output = support::hook_call(&f.state(), "claude-code", "work", &work, &[], event);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        (line, output.stdout)
    };
    let (held, _) = run(&json!({
        "session_id": BOB, "cwd": work, "hook_event_name": "PreToolUse",
        "tool_name": "Write", "tool_use_id": "bob-1",
        "tool_input": {"file_path": file, "content": "bob\n"},
    }));
    assert_eq!(held["coverage"], "admitted", "{held}");
    for (name, tool) in [
        (
            "preToolUse",
            json!({"tool_name": "Write", "tool_use_id": "tool_0001",
                   "tool_input": {"content": "replacement\n", "file_path": file}}),
        ),
        ("sessionStart", json!({"is_background_agent": false})),
        (
            "postToolUse",
            json!({"tool_name": "Read", "tool_use_id": "tool_0002", "duration": 23.735,
                   "tool_input": {"file_path": file}, "tool_output": "{}"}),
        ),
    ] {
        let mut event = json!({
            "conversation_id": ID, "session_id": ID, "cursor_version": "2026.12.01-2cce722",
            "generation_id": "00000000-0000-4000-8000-0000000000e1", "hook_event_name": name,
            "model": "default", "transcript_path": null, "user_email": null,
            "workspace_roots": [work],
        });
        for (key, value) in tool.as_object().unwrap() {
            event[key] = value.clone();
        }
        let (line, stdout) = run(&event);
        assert!(stdout.is_empty(), "{name}: {stdout:?}");
        assert_eq!(line["coverage"], "unsupported", "{name}: {line}");
        assert!(
            line["detail"].as_str().unwrap().contains("Cursor"),
            "{line}"
        );
    }
}
