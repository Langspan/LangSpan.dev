#![cfg(unix)]
//! `langspan setup`, the coordinator's login service and the on-demand
//! start (issue #159), against a temporary home, real hook processes and a
//! real daemon.
//!
//! The systemd test puts a stand-in `systemctl` first on `PATH`: the
//! machine's own user manager is never touched. The stand-in records each
//! call and, on `restart`, runs the unit's `ExecStart` line, so the daemon
//! the unit names is the one that runs. `systemd-analyze verify`, where
//! installed, checks the unit as systemd parses it.

#[path = "setup/guide.rs"]
mod guide;
mod support;

use langspan::ipc::client;
use serde_json::json;
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Base(PathBuf);

impl Base {
    fn new() -> Self {
        Self(Self::scratch())
    }
    fn scratch() -> PathBuf {
        let base = support::scratch_dir("ls-setup");
        let home = base.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude.json"), "{}\n").unwrap();
        fs::write(home.join(".claude/.claude.json"), "{}\n").unwrap();
        base
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    #[cfg(target_os = "linux")]
    fn state_dir(&self) -> PathBuf {
        self.home().join(".local/state/langspan")
    }
    /// `langspan ARGS` in this home (`HOME`, not `--home`), with `PATH`
    /// starting at `bin` when given, and stdin not a terminal.
    fn run(&self, args: &[&str], bin: Option<&Path>) -> Output {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .args(args)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove(langspan::ipc::autostart::ENV)
            .stdin(Stdio::null());
        if let Some(bin) = bin {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![bin.to_path_buf()];
            paths.extend(std::env::split_paths(&path));
            command.env("PATH", std::env::join_paths(paths).unwrap());
        }
        command.output().unwrap()
    }
    /// Every file under the home, with its content.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
            entries.sort_by_key(|entry| entry.path());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    out.push((path.clone(), Vec::new()));
                    walk(&path, out);
                } else {
                    out.push((path.clone(), fs::read(&path).unwrap_or_default()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.home(), &mut out);
        out
    }
    /// The snapshot without the files a running coordinator keeps writing
    /// on its own (its stores and its log): what setup itself wrote.
    fn snapshot_of_setup(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let coordinator_owned = |path: &Path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("state.sqlite3")
                        || name.starts_with("graph.sqlite3")
                        || name == "daemon.log"
                })
        };
        self.snapshot()
            .into_iter()
            .filter(|(path, _)| !coordinator_owned(path))
            .collect()
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        for pid in daemons_for(&self.0) {
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_raw(pid).unwrap(),
                rustix::process::Signal::KILL,
            );
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The `langspan daemon` processes whose command line names a path under
/// `base`, read from `/proc` (Linux) or `ps` (elsewhere).
fn daemons_for(base: &Path) -> Vec<i32> {
    let base = base.to_string_lossy().into_owned();
    let listed = Process::new("ps")
        .args(["-ax", "-o", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter(|line| line.contains(" daemon --state-dir ") && line.contains(&base))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The last line setup printed to stdout.
fn last_line(output: &Output) -> String {
    line_from_end(output, 0)
}

/// The line `back` lines before the last that setup printed to stdout.
fn line_from_end(output: &Output, back: usize) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .nth(back)
        .unwrap_or_default()
        .to_owned()
}

/// How `install --apply` and `setup` tell you to work (ADR 0046).
const ONE_CHECKOUT: &str =
    "Run your agents in one checkout: LangSpan refuses their overlapping edits.";

#[test]
fn install_apply_ends_on_how_to_work_and_a_dry_run_does_not() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let dry = base.run(&["install", "--home", &home], None);
    assert!(dry.status.success(), "{}", text(&dry));
    assert!(!text(&dry).contains(ONE_CHECKOUT), "{}", text(&dry));
    let applied = base.run(&["install", "--home", &home, "--apply"], None);
    assert!(applied.status.success(), "{}", text(&applied));
    assert!(text(&applied).contains("Wrote "), "{}", text(&applied));
    assert_eq!(last_line(&applied), ONE_CHECKOUT, "{}", text(&applied));
    let removed = base.run(&["uninstall", "--home", &home, "--apply"], None);
    assert!(!text(&removed).contains(ONE_CHECKOUT), "{}", text(&removed));
}

#[test]
fn setup_without_a_terminal_or_yes_prints_the_plan_and_changes_nothing() {
    let base = Base::new();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &base.home().to_string_lossy()], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("State directory: "), "{shown}");
    assert!(shown.contains(".claude/settings.json"), "{shown}");
    assert!(!shown.contains("would become"), "{shown}");
    assert!(!shown.contains("\"hooks\""), "{shown}");
    assert!(shown.contains("skills/langspan/SKILL.md"), "{shown}");
    assert!(shown.contains("Coordinator:"), "{shown}");
    assert!(shown.contains("--verbose"), "{shown}");
    assert!(shown.lines().count() <= 24, "{shown}");
    assert!(
        shown.contains("Not run from a terminal and no --yes, so nothing was changed."),
        "{shown}"
    );
    assert!(
        !shown.contains("Run the same command with --apply"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "setup changed the home: {shown}");
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_verbose_shows_each_file_once_in_full() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &home, "--verbose"], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(
        shown.contains(".claude/settings.json would become:"),
        "{shown}"
    );
    assert_eq!(
        shown.matches("<!-- langspan-managed:skill:v1 -->").count(),
        1,
        "{shown}"
    );
    assert!(
        shown.contains(".codex/AGENTS.md would get the same skill text as "),
        "{shown}"
    );
    let expected_task_skills = [
        "langspan-land",
        "langspan-recover",
        "langspan-shared-commit",
        "langspan-wcp",
    ];
    for name in expected_task_skills {
        let heading = format!("skills/{name}/SKILL.md would become (");
        assert_eq!(shown.matches(&heading).count(), 1, "{name}: {shown}");
        assert!(
            shown.contains(&format!("---\nname: {name}\n")),
            "{name}: {shown}"
        );
    }
    assert_eq!(
        shown
            .matches("<!-- langspan-managed:task-skill:v1 -->")
            .count(),
        expected_task_skills.len(),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "{shown}");
}

#[test]
fn setup_plans_the_status_line_without_being_asked() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &home, "--verbose"], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("\"statusLine\""), "{shown}");
    assert!(
        shown.contains(" statusline # langspan-managed:claude-code:statusline:v1"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "{shown}");
}

#[test]
fn setup_with_no_host_says_so_in_one_sentence_before_any_plan() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let output = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&output);
    assert!(!output.status.success(), "{shown}");
    assert_eq!(shown.lines().count(), 1, "{shown}");
    assert!(shown.contains("No supported coding agent found"), "{shown}");
    assert!(shown.contains("--hosts"), "{shown}");
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_yes_without_a_service_starts_a_coordinator_and_a_second_run_changes_nothing() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let output = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&output);
    assert!(shown.contains("Wrote "), "{shown}");
    assert!(shown.contains("No login service: --home names"), "{shown}");
    assert!(
        shown.contains("Started a coordinator in the background"),
        "{shown}"
    );
    assert!(shown.contains("langspan doctor:"), "{shown}");
    assert!(shown.contains("ok Coordinator reachable"), "{shown}");
    assert!(!shown.contains("FIX"), "{shown}");
    assert!(shown.contains("Nothing needs attention."), "{shown}");
    let doctor = base.run(&["doctor", "--home", &home], None);
    assert!(doctor.status.success(), "{}", text(&doctor));
    assert_eq!(
        last_line(&output),
        "Next, Claude Code: start a new session in your repository.",
        "{shown}"
    );
    assert_eq!(line_from_end(&output, 1), ONE_CHECKOUT, "{shown}");
    assert_eq!(shown.matches(ONE_CHECKOUT).count(), 1, "{shown}");
    assert!(
        base.home()
            .join(".claude/skills/langspan/SKILL.md")
            .is_file()
    );
    let coordinator = daemons_for(&base.0);
    assert_eq!(coordinator.len(), 1, "{shown}");
    let before = base.snapshot_of_setup();
    let again = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&again);
    assert!(again.status.success(), "{shown}");
    assert!(
        shown.contains("Already set up; nothing to change."),
        "{shown}"
    );
    assert!(!shown.contains("Wrote "), "{shown}");
    assert_eq!(
        last_line(&again),
        "Next, Claude Code: start a new session in your repository.",
        "{shown}"
    );
    assert_eq!(line_from_end(&again, 1), ONE_CHECKOUT, "{shown}");
    assert_eq!(base.snapshot_of_setup(), before, "{shown}");
    assert_eq!(daemons_for(&base.0), coordinator, "{shown}");
}

#[test]
fn setup_refuses_a_state_directory_too_long_for_the_socket_and_changes_nothing() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let long = base.0.join("s".repeat(120));
    let before = base.snapshot();
    let output = base.run(
        &[
            "setup",
            "--home",
            &home,
            "--state-dir",
            &long.to_string_lossy(),
            "--yes",
        ],
        None,
    );
    let shown = text(&output);
    assert!(!output.status.success(), "{shown}");
    assert!(shown.contains("too long for a Unix socket"), "{shown}");
    assert!(!shown.contains("Wrote "), "{shown}");
    assert!(!shown.contains("Started a coordinator"), "{shown}");
    assert_eq!(base.snapshot(), before, "{shown}");
    assert!(!long.exists());
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_refuses_apply_and_json() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    for extra in ["--apply", "--json", "--skill"] {
        let output = base.run(&["setup", "--home", &home, extra], None);
        assert!(!output.status.success(), "{extra}: {}", text(&output));
    }
}

#[test]
fn setup_yes_asks_codex_to_trust_only_langspans_own_codex_hooks() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(
        bin.join("list.json"),
        "{\"id\":2,\"result\":{\"data\":[]}}\n",
    )
    .unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"result":{"status":"ok","version":"1","filePath":"/c"}}' ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    assert!(
        text(&first).contains(
            "Next, Codex: start a new session in your repository. If it asks about LangSpan's hooks, review them in /hooks."
        ),
        "{}",
        text(&first)
    );
    assert!(first.status.success(), "{}", text(&first));
    let hooks_file = base.home().join(".codex/hooks.json");
    let installed: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    let source = hooks_file.canonicalize().unwrap();
    let mut rows = Vec::new();
    let mut ours = serde_json::Map::new();
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let command = hook["command"].as_str().unwrap();
                let key = format!("{}:{event}:{g}:{h}", source.display());
                let hash = format!("sha256:{event}{g}{h}");
                ours.insert(key.clone(), json!({"trusted_hash": hash}));
                rows.push(
                    json!({"key": key, "currentHash": hash, "sourcePath": source,
                    "eventName": event, "matcher": group.get("matcher"), "handlerType": "command",
                    "command": command, "enabled": true, "trustStatus": "untrusted"}),
                );
                let copied = base.0.join("repo/.codex/hooks.json");
                rows.push(
                    json!({"key": format!("{}:{event}:{g}:{h}", copied.display()),
                    "currentHash": "sha256:copy", "sourcePath": copied, "eventName": event,
                    "handlerType": "command", "command": command, "enabled": true,
                    "trustStatus": "untrusted"}),
                );
            }
        }
    }
    assert!(!ours.is_empty(), "{installed}");
    rows.push(json!({"key": format!("{}:stop:9:0", source.display()),
        "currentHash": "sha256:mine", "sourcePath": source, "eventName": "stop",
        "handlerType": "command", "command": "python3 mine.py", "enabled": true,
        "trustStatus": "untrusted"}));
    let cwd = base.home().canonicalize().unwrap();
    let list = json!({"id": 2, "result": {"data": [{"cwd": cwd, "errors": [], "hooks": rows}]}});
    fs::write(bin.join("list.json"), format!("{list}\n")).unwrap();
    let _ = fs::remove_file(bin.join("requests"));
    let again = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let shown = text(&again);
    assert!(again.status.success(), "{shown}");
    assert!(!shown.contains("Already set up"), "{shown}");
    let requests = fs::read_to_string(bin.join("requests")).unwrap_or_default();
    let write: serde_json::Value = requests
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|request| request["method"] == "config/batchWrite")
        .unwrap_or_else(|| panic!("no config/batchWrite: {requests}\n{shown}"));
    assert_eq!(
        write["params"]["edits"],
        json!([{"keyPath": "hooks.state", "value": ours, "mergeStrategy": "upsert"}]),
        "{shown}"
    );
    assert_eq!(write["params"]["reloadUserConfig"], true, "{shown}");
    assert!(
        shown.contains("Codex now trusts LangSpan's hooks"),
        "{shown}"
    );
}

#[test]
fn setup_plan_names_the_codex_hook_trust_step_before_it_asks() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_executable(
        bin.join("codex"),
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/requests\"\n",
    );
    let output = base.run(&["setup", "--home", &home], Some(&bin));
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    let config = base.home().join(".codex/config.toml");
    let trust = format!(
        "Ask Codex (`codex app-server`) to trust LangSpan's hooks under hooks.state in {}.",
        config.display()
    );
    let asked = shown
        .find("Not run from a terminal and no --yes")
        .unwrap_or_else(|| panic!("{shown}"));
    assert!(shown.find(&trust).is_some_and(|at| at < asked), "{shown}");
    assert!(!bin.join("requests").exists(), "{shown}");
    assert!(!config.exists(), "{shown}");
}

#[test]
fn setup_plan_leaves_out_codex_hook_trust_when_only_another_hosts_file_changes() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_executable(bin.join("codex"), "#!/bin/sh\nexit 0\n");
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    assert!(first.status.success(), "{}", text(&first));
    record_codex_hook_trust(&base.home());
    fs::remove_file(base.home().join(".claude/settings.json")).unwrap();
    let output = base.run(&["setup", "--home", &home], Some(&bin));
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    let codex_hooks = base.home().join(".codex/hooks.json");
    assert!(
        shown.contains(&format!("{} already matches", codex_hooks.display())),
        "{shown}"
    );
    assert!(
        shown.contains("Not run from a terminal and no --yes"),
        "{shown}"
    );
    assert!(!shown.contains("hooks.state"), "{shown}");
}

fn record_codex_hook_trust(home: &Path) {
    use sha2::{Digest, Sha256};
    let path = home.join(".codex/hooks.json").canonicalize().unwrap();
    let installed: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(home.join(".codex/config.toml"))
        .unwrap();
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let mut handler = hook.clone();
                handler["async"] = false.into();
                let mut identity = group.clone();
                identity["hooks"] = json!([handler]);
                identity["event_name"] = event.clone().into();
                identity.sort_all_objects();
                let hash: String = Sha256::digest(identity.to_string())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let key = json!(format!("{}:{event}:{g}:{h}", path.display()));
                writeln!(
                    config,
                    "\n[hooks.state.{key}]\ntrusted_hash = \"sha256:{hash}\""
                )
                .unwrap();
            }
        }
    }
}

fn codex_event_key(event: &str) -> String {
    let mut key = String::new();
    for ch in event.chars() {
        if ch.is_ascii_uppercase() && !key.is_empty() {
            key.push('_');
        }
        key.push(ch.to_ascii_lowercase());
    }
    key
}

fn codex_rows_for(home: &Path, trust_status: &str, hash_prefix: &str) -> serde_json::Value {
    let hooks_file = home.join(".codex/hooks.json");
    let installed: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    let source = hooks_file.canonicalize().unwrap();
    let mut rows = Vec::new();
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event_key = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let command = hook["command"].as_str().unwrap();
                let key = format!("{}:{event_key}:{g}:{h}", source.display());
                let hash = format!("sha256:{hash_prefix}{event_key}{g}{h}");
                rows.push(json!({
                    "key": key,
                    "currentHash": hash,
                    "sourcePath": source,
                    "eventName": event,
                    "matcher": group.get("matcher"),
                    "handlerType": "command",
                    "command": command,
                    "enabled": true,
                    "trustStatus": trust_status,
                }));
            }
        }
    }
    let cwd = home.canonicalize().unwrap();
    json!({"id": 2, "result": {"data": [{"cwd": cwd, "errors": [], "hooks": rows}]}})
}

#[test]
fn setup_skips_reprompt_when_codex_rejects_batch_write_until_codex_changes() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let list = codex_rows_for(&base.home(), "untrusted", "old-");
    fs::write(bin.join("list.json"), format!("{list}\n")).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"error":{"code":-32601,"message":"method not found"}}' ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let first_shown = text(&first);
    assert!(first.status.success(), "{first_shown}");
    assert!(
        first_shown.contains("Codex did not trust LangSpan's hooks:")
            && first_shown.contains("config/batchWrite"),
        "{first_shown}"
    );
    let _ = fs::remove_file(bin.join("requests"));
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        later_shown.contains("Already set up; nothing to change."),
        "{later_shown}"
    );
    assert!(
        !later_shown.contains("Not run from a terminal and no --yes"),
        "{later_shown}"
    );
    assert!(
        later_shown.contains("Codex did not trust LangSpan's hooks")
            && later_shown.contains("/hooks"),
        "{later_shown}"
    );
    assert!(!bin.join("requests").exists(), "{later_shown}");
    let later_yes = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let later_yes_shown = text(&later_yes);
    assert!(later_yes.status.success(), "{later_yes_shown}");
    assert!(
        later_yes_shown.contains("Already set up; nothing to change."),
        "{later_yes_shown}"
    );
    assert!(!bin.join("requests").exists(), "{later_yes_shown}");

    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"result":{"status":"ok","version":"1","filePath":"/c"}}' ;;
  esac
done
"#,
    );
    let preview = base.run(&["setup", "--home", &home], Some(&bin));
    let preview_shown = text(&preview);
    assert!(preview.status.success(), "{preview_shown}");
    assert!(!preview_shown.contains("Already set up"), "{preview_shown}");
    assert!(
        preview_shown.contains("Ask Codex to trust LangSpan's hooks ("),
        "{preview_shown}"
    );
    assert!(
        preview_shown.contains("Not run from a terminal and no --yes"),
        "{preview_shown}"
    );
    let preview_requests = fs::read_to_string(bin.join("requests")).unwrap_or_default();
    assert!(
        !preview_requests.contains("config/batchWrite"),
        "{preview_requests}"
    );
    let upgraded = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let upgraded_shown = text(&upgraded);
    assert!(upgraded.status.success(), "{upgraded_shown}");
    assert!(
        !upgraded_shown.contains("Already set up"),
        "{upgraded_shown}"
    );
    assert!(
        upgraded_shown.contains("Codex now trusts LangSpan's hooks"),
        "{upgraded_shown}"
    );
}

#[test]
fn setup_retries_codex_trust_after_a_resolved_failure_is_left_out_of_the_plan() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let config = base.home().join(".codex/config.toml");
    let untrusted_config = fs::read(&config).unwrap();
    let list = codex_rows_for(&base.home(), "untrusted", "old-");
    fs::write(bin.join("list.json"), format!("{list}\n")).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"error":{"code":-32601,"message":"method not found"}}' ;;
  esac
done
"#,
    );
    let failed = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let failed_shown = text(&failed);
    assert!(failed.status.success(), "{failed_shown}");
    assert!(
        failed_shown.contains("Codex did not trust LangSpan's hooks:"),
        "{failed_shown}"
    );
    record_codex_hook_trust(&base.home());
    fs::remove_file(base.home().join(".claude/settings.json")).unwrap();
    let resolved = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let resolved_shown = text(&resolved);
    assert!(resolved.status.success(), "{resolved_shown}");
    assert!(!resolved_shown.contains("hooks.state"), "{resolved_shown}");
    fs::write(&config, &untrusted_config).unwrap();
    let _ = fs::remove_file(bin.join("requests"));
    let retry = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let retry_shown = text(&retry);
    assert!(retry.status.success(), "{retry_shown}");
    let requests = fs::read_to_string(bin.join("requests")).unwrap_or_default();
    assert!(
        requests.contains("config/batchWrite"),
        "{requests}\n{retry_shown}"
    );
}

#[test]
fn setup_asks_codex_again_after_a_reinstall_finds_no_untrusted_hooks() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let list = codex_rows_for(&base.home(), "untrusted", "old-");
    fs::write(bin.join("list.json"), format!("{list}\n")).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"error":{"code":-32601,"message":"method not found"}}' ;;
  esac
done
"#,
    );
    let failed = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let failed_shown = text(&failed);
    assert!(failed.status.success(), "{failed_shown}");
    assert!(
        failed_shown.contains("Codex did not trust LangSpan's hooks:"),
        "{failed_shown}"
    );
    let cwd = base.home().canonicalize().unwrap();
    let empty_list =
        json!({"id": 2, "result": {"data": [{"cwd": cwd, "errors": [], "hooks": []}]}});
    fs::write(bin.join("list.json"), format!("{empty_list}\n")).unwrap();
    fs::remove_file(base.home().join(".claude/settings.json")).unwrap();
    let reinstall = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let reinstall_shown = text(&reinstall);
    assert!(reinstall.status.success(), "{reinstall_shown}");
    assert!(
        reinstall_shown.contains("no untrusted LangSpan hooks"),
        "{reinstall_shown}"
    );
    let _ = fs::remove_file(bin.join("requests"));
    let later = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        !later_shown.contains("Codex did not trust LangSpan's hooks"),
        "{later_shown}"
    );
    let later_requests = fs::read_to_string(bin.join("requests")).unwrap_or_default();
    assert!(
        later_requests.contains("hooks/list"),
        "{later_shown}\n{later_requests}"
    );
}

#[test]
fn setup_skips_reprompt_when_codex_lists_no_untrusted_langspan_hooks() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let cwd = base.home().canonicalize().unwrap();
    let empty_list =
        json!({"id": 2, "result": {"data": [{"cwd": cwd, "errors": [], "hooks": []}]}});
    fs::write(bin.join("list.json"), format!("{empty_list}\n")).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let first_shown = text(&first);
    assert!(first.status.success(), "{first_shown}");
    assert!(
        first_shown.contains("no untrusted LangSpan hooks") && first_shown.contains("/hooks"),
        "{first_shown}"
    );
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        later_shown.contains("Already set up; nothing to change."),
        "{later_shown}"
    );
    assert!(
        !later_shown.contains("Not run from a terminal and no --yes"),
        "{later_shown}"
    );
    assert!(
        later_shown.contains("no untrusted LangSpan hooks") && later_shown.contains("/hooks"),
        "{later_shown}"
    );
}

#[test]
fn setup_skips_reprompt_when_codex_already_trusts_different_hook_hash() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let untrusted = codex_rows_for(&base.home(), "untrusted", "codex-v2-");
    let trusted = codex_rows_for(&base.home(), "trusted", "codex-v2-");
    fs::write(bin.join("list.json"), format!("{untrusted}\n")).unwrap();
    fs::write(bin.join("trusted.json"), format!("{trusted}\n")).unwrap();
    let hooks_file = base.home().join(".codex/hooks.json");
    let installed: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    let source = hooks_file.canonicalize().unwrap();
    let mut toml_trust = String::from("\n");
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event_key = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, _) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let key = json!(format!("{}:{event_key}:{g}:{h}", source.display()));
                let hash = json!(format!("sha256:codex-v2-{event_key}{g}{h}"));
                toml_trust.push_str(&format!("[hooks.state.{key}]\ntrusted_hash = {hash}\n"));
            }
        }
    }
    fs::write(bin.join("trust.toml"), &toml_trust).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*)
      cat "$dir/trust.toml" >> "$CODEX_HOME/config.toml"
      cp "$dir/trusted.json" "$dir/list.json"
      echo '{"id":3,"result":{"status":"ok","version":"1","filePath":"/c"}}'
      ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let first_shown = text(&first);
    assert!(first.status.success(), "{first_shown}");
    assert!(
        first_shown.contains("Codex now trusts LangSpan's hooks"),
        "{first_shown}"
    );
    assert!(first_shown.contains("stale"), "{first_shown}");
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        later_shown.contains("Already set up; nothing to change."),
        "{later_shown}"
    );
    assert!(
        !later_shown.contains("Not run from a terminal and no --yes"),
        "{later_shown}"
    );
    assert!(
        later_shown.contains("Codex already trusts LangSpan's hooks"),
        "{later_shown}"
    );
}

#[test]
fn setup_skips_reprompt_when_codex_app_server_times_out() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
exec sleep 30
"#,
    );
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        later_shown.contains("Already set up; nothing to change."),
        "{later_shown}"
    );
    assert!(
        !later_shown.contains("Not run from a terminal and no --yes"),
        "{later_shown}"
    );
    assert!(
        later_shown.contains("Codex did not trust LangSpan's hooks")
            && later_shown.contains("/hooks"),
        "{later_shown}"
    );
}

fn codex_trust_toml(home: &Path, hash_prefix: &str) -> String {
    let hooks_file = home.join(".codex/hooks.json");
    let installed: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    let source = hooks_file.canonicalize().unwrap();
    let mut toml_trust = String::from("\n");
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event_key = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, _) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let key = json!(format!("{}:{event_key}:{g}:{h}", source.display()));
                let hash = json!(format!("sha256:{hash_prefix}{event_key}{g}{h}"));
                toml_trust.push_str(&format!("[hooks.state.{key}]\ntrusted_hash = {hash}\n"));
            }
        }
    }
    toml_trust
}

#[test]
fn setup_retries_codex_trust_after_a_timeout_that_followed_the_write() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let untrusted = codex_rows_for(&base.home(), "untrusted", "late-");
    let trusted = codex_rows_for(&base.home(), "trusted", "late-");
    fs::write(bin.join("list.json"), format!("{untrusted}\n")).unwrap();
    fs::write(bin.join("trusted.json"), format!("{trusted}\n")).unwrap();
    fs::write(
        bin.join("trust.toml"),
        codex_trust_toml(&base.home(), "late-"),
    )
    .unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*)
      cat "$dir/trust.toml" >> "$CODEX_HOME/config.toml"
      cp "$dir/trusted.json" "$dir/list.json"
      exec sleep 30
      ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let first_shown = text(&first);
    assert!(first.status.success(), "{first_shown}");
    assert!(
        first_shown.contains("Codex did not trust LangSpan's hooks:"),
        "{first_shown}"
    );
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        !later_shown.contains("Codex did not trust LangSpan's hooks"),
        "{later_shown}"
    );
    assert!(
        later_shown.contains("Codex already trusts LangSpan's hooks"),
        "{later_shown}"
    );
}

#[test]
fn setup_retries_codex_trust_after_the_codex_config_changes() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let init = base.run(&["setup", "--home", &home, "--yes"], None);
    assert!(init.status.success(), "{}", text(&init));
    let list = codex_rows_for(&base.home(), "untrusted", "fixed-");
    fs::write(bin.join("list.json"), format!("{list}\n")).unwrap();
    support::write_executable(
        bin.join("codex"),
        r#"#!/bin/sh
dir=$(dirname "$0")
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"hooks/list"'*) cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) echo '{"id":3,"error":{"code":-32603,"message":"config.toml is not writable"}}' ;;
  esac
done
"#,
    );
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    let first_shown = text(&first);
    assert!(first.status.success(), "{first_shown}");
    assert!(
        first_shown.contains("Codex did not trust LangSpan's hooks:"),
        "{first_shown}"
    );
    let config = base.home().join(".codex/config.toml");
    let mut fixed = fs::read_to_string(&config).unwrap_or_default();
    fixed.push_str("\n# fixed by the user\n");
    fs::write(&config, fixed).unwrap();
    let later = base.run(&["setup", "--home", &home], Some(&bin));
    let later_shown = text(&later);
    assert!(later.status.success(), "{later_shown}");
    assert!(
        later_shown.contains("Ask Codex to trust LangSpan's hooks ("),
        "{later_shown}"
    );
}

/// A stand-in `systemctl` in `bin` that records its arguments in `calls`
/// and keeps `active`/`enabled` marks next to it. `restart` runs the unit's
/// `ExecStart` in the background, as the user manager would.
#[cfg(target_os = "macos")]
#[test]
fn setup_refuses_another_state_dirs_loaded_launch_agent() {
    let home = support::scratch_dir("ls-agent");
    fs::create_dir(home.join(".claude")).unwrap();
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_executable(
        bin.join("launchctl"),
        r#"#!/bin/sh
echo "$1" >> "$HOME/calls"
case "$1" in
  print) printf '%s\n' 'gui/501/dev.langspan.coordinator = {' ' arguments = {' '  /opt/bin/langspan' '  daemon' '  --state-dir' '  /other/state' ' }' '}';;
  *) exit 1;;
esac
"#,
    );
    let output = support::in_home(&mut Process::new(env!("CARGO_BIN_EXE_langspan")), &home)
        .env("PATH", &bin)
        .args(["setup", "--yes"])
        .output()
        .unwrap();
    let calls = fs::read_to_string(home.join("calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), ["print"]);
    assert!(!output.status.success());
    assert!(text(&output).contains("/other/state"), "{}", text(&output));
    assert!(
        !home
            .join("Library/LaunchAgents/dev.langspan.coordinator.plist")
            .exists()
    );
    fs::remove_dir_all(home).unwrap();
}

#[cfg(target_os = "linux")]
fn stand_in_systemctl(bin: &Path, unit: &Path) {
    fs::create_dir_all(bin).unwrap();
    let script = format!(
        r#"#!/bin/sh
dir='{dir}'
echo "$*" >> "$dir/calls"
case "$*" in
  "--user show --property=Version") echo Version=255; exit 0 ;;
  "--user daemon-reload") exit 0 ;;
  "--user enable langspan.service") touch "$dir/enabled"; exit 0 ;;
  "--user restart langspan.service")
    line=$(grep '^ExecStart=' '{unit}' | cut -d= -f2-)
    eval "set -- $line"
    "$@" >/dev/null 2>&1 </dev/null &
    touch "$dir/active"; exit 0 ;;
  "--user is-active --quiet langspan.service") test -e "$dir/active"; exit $? ;;
  "--user is-enabled --quiet langspan.service") test -e "$dir/enabled"; exit $? ;;
  "--user disable --now langspan.service") rm -f "$dir/active" "$dir/enabled"; exit 0 ;;
esac
echo "unexpected: $*" >&2
exit 1
"#,
        dir = bin.display(),
        unit = unit.display()
    );
    let path = bin.join("systemctl");
    support::write_executable(&path, script);
}

#[cfg(target_os = "linux")]
#[test]
fn setup_installs_a_systemd_user_unit_that_uninstall_removes() {
    let base = Base::new();
    let bin = base.0.join("bin");
    let unit = base.home().join(".config/systemd/user/langspan.service");
    stand_in_systemctl(&bin, &unit);
    let output = base.run(&["setup", "--yes"], Some(&bin));
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(
        shown.contains("so the coordinator runs at every login"),
        "{shown}"
    );
    let written = fs::read_to_string(&unit).unwrap();
    let state_dir = base.state_dir();
    assert!(
        written.contains(&format!(
            "ExecStart=\"{}\" daemon --state-dir \"{}\"\n",
            fs::canonicalize(env!("CARGO_BIN_EXE_langspan"))
                .unwrap()
                .display(),
            state_dir.display()
        )),
        "{written}"
    );
    assert_eq!(
        fs::metadata(&unit).unwrap().permissions().mode() & 0o777,
        0o600
    );
    if let Ok(verified) = Process::new("systemd-analyze")
        .args(["verify", "--user"])
        .arg(&unit)
        .output()
    {
        let said = String::from_utf8_lossy(&verified.stderr);
        // Only what concerns this unit: the machine's other units may warn.
        let ours: Vec<&str> = said
            .lines()
            .filter(|line| line.contains("langspan.service"))
            .collect();
        assert!(ours.is_empty(), "systemd-analyze: {said}");
    }
    let calls = fs::read_to_string(bin.join("calls")).unwrap();
    assert!(
        calls.contains(
            "--user daemon-reload\n--user enable langspan.service\n--user restart langspan.service\n"
        ),
        "{calls}"
    );
    assert!(shown.contains("ok Coordinator reachable"), "{shown}");
    assert_eq!(daemons_for(&base.0).len(), 1, "{shown}");
    let log = state_dir.join("daemon.log");
    assert_eq!(
        fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let again = base.run(&["setup", "--yes"], Some(&bin));
    let shown = text(&again);
    assert!(
        shown.contains("Already set up; nothing to change."),
        "{shown}"
    );
    assert_eq!(fs::read_to_string(&unit).unwrap(), written);

    for pid in daemons_for(&base.0) {
        rustix::process::kill_process(
            rustix::process::Pid::from_raw(pid).unwrap(),
            rustix::process::Signal::KILL,
        )
        .unwrap();
    }
    wait_until_gone(&base.0);
    let (_, stderr) = run_hook(&base.0, &state_dir, 1500, &bin);
    assert!(
        stderr.contains("\"reason\":\"service_installed\""),
        "{stderr}"
    );
    assert!(daemons_for(&base.0).is_empty());

    let dry = base.run(&["uninstall"], Some(&bin));
    let shown = text(&dry);
    assert!(
        shown.contains("login service") && shown.contains("would be stopped and removed"),
        "{shown}"
    );
    assert!(unit.is_file());
    let removed = base.run(&["uninstall", "--apply"], Some(&bin));
    let shown = text(&removed);
    assert!(removed.status.success(), "{shown}");
    assert!(
        shown.contains("Stopped and removed the coordinator's login service"),
        "{shown}"
    );
    assert!(!unit.exists());
    let calls = fs::read_to_string(bin.join("calls")).unwrap();
    assert!(
        calls.ends_with("--user disable --now langspan.service\n--user daemon-reload\n"),
        "{calls}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn setup_refuses_a_unit_langspan_did_not_write() {
    let base = Base::new();
    let bin = base.0.join("bin");
    let unit = base.home().join(".config/systemd/user/langspan.service");
    stand_in_systemctl(&bin, &unit);
    fs::create_dir_all(unit.parent().unwrap()).unwrap();
    fs::write(&unit, "[Service]\nExecStart=/bin/true\n").unwrap();
    let before = base.snapshot();
    let output = base.run(&["setup", "--yes"], Some(&bin));
    assert!(!output.status.success());
    assert!(
        text(&output).contains("LangSpan did not write it"),
        "{}",
        text(&output)
    );
    assert_eq!(base.snapshot(), before);
    let output = base.run(&["uninstall", "--apply"], Some(&bin));
    assert!(
        text(&output).contains("was not written by LangSpan"),
        "{}",
        text(&output)
    );
    assert!(unit.is_file());
}

#[cfg(target_os = "linux")]
fn wait_until_gone(base: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !daemons_for(base).is_empty() {
        assert!(Instant::now() < deadline, "daemon did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// One Claude Code `PreToolUse` hook for an edit under the home, as the host
/// runs it: user-level, with `budget_ms`. Returns its run time and stderr.
fn run_hook(base: &Path, state_dir: &Path, budget_ms: u64, bin: &Path) -> (Duration, String) {
    let root = base.join("repo");
    fs::create_dir_all(&root).unwrap();
    let event = json!({
        "session_id": "00000000-0000-4000-8000-0000000000d1",
        "transcript_path": "/dev/null",
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": {"file_path": root.join("a.txt"), "old_string": "a", "new_string": "b"},
        "tool_use_id": format!("toolu_{}", NEXT.fetch_add(1, Ordering::Relaxed)),
    });
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.join("home"))
        .args(["hook", "claude-code", "--state-dir"])
        .arg(state_dir)
        .args(["--budget-ms", &budget_ms.to_string()])
        .env_remove("XDG_CONFIG_HOME")
        .env_remove(langspan::ipc::autostart::ENV)
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                )),
            )
            .unwrap(),
        )
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let took = started.elapsed();
    assert!(output.status.success(), "{}", text(&output));
    (took, String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn two_hooks_with_no_coordinator_start_exactly_one_within_their_budget() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let bin = base.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let budget_ms = 1500;
    let results: Vec<(Duration, String)> = std::thread::scope(|scope| {
        let hooks: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| run_hook(&base.0, &state_dir, budget_ms, &bin)))
            .collect();
        hooks.into_iter().map(|hook| hook.join().unwrap()).collect()
    });
    for (took, stderr) in &results {
        assert!(
            *took < Duration::from_millis(budget_ms + 1500),
            "took {took:?}: {stderr}"
        );
    }
    let started = results
        .iter()
        .filter(|(_, stderr)| stderr.contains("\"event\":\"coordinator_started\""))
        .count();
    assert_eq!(started, 1, "{results:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !client::accepts(&state_dir, Instant::now() + Duration::from_millis(200)) {
        assert!(
            Instant::now() < deadline,
            "the started coordinator never accepted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(daemons_for(&base.0).len(), 1);
    let log = fs::read_to_string(state_dir.join("daemon.log")).unwrap();
    assert_eq!(
        log.matches("coordinator_started_on_demand").count(),
        1,
        "{log}"
    );
    let (_, stderr) = run_hook(&base.0, &state_dir, budget_ms, &bin);
    assert!(!stderr.contains("coordinator_"), "{stderr}");
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[test]
fn the_on_demand_start_can_be_turned_off() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.home())
        .args(["hook", "claude-code", "--state-dir"])
        .arg(&state_dir)
        .env(langspan::ipc::autostart::ENV, "off")
        .stdin(Stdio::null());
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(!state_dir.exists());
    assert!(daemons_for(&base.0).is_empty());
}

/// `langspan mcp` with the shorter tool list still starts a missing
/// coordinator, and a tool-list option it refuses starts nothing.
#[test]
fn mcp_with_a_tool_list_starts_a_coordinator_and_a_refused_one_does_not() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let mcp = |args: &[&str]| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &base.home())
            .arg("mcp")
            .args(args)
            .arg("--state-dir")
            .arg(&state_dir)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove(langspan::ipc::autostart::ENV)
            .current_dir(&base.0)
            .stdin(Stdio::null());
        command.output().unwrap()
    };
    let refused = mcp(&["--tools", "hooked"]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(!state_dir.join("daemon.log").exists());
    assert!(daemons_for(&base.0).is_empty());

    let served = mcp(&["--tools", "hooked", "--host", "claude-code"]);
    assert!(
        text(&served).contains("\"event\":\"coordinator_started\""),
        "{}",
        text(&served)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !client::accepts(&state_dir, Instant::now() + Duration::from_millis(200)) {
        assert!(
            Instant::now() < deadline,
            "the started coordinator never accepted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(daemons_for(&base.0).len(), 1);
}

/// `setup --home DIR` from a process whose `HOME` is another directory: the
/// coordinator it starts checks hosts in `DIR`, not in `HOME`.
#[test]
fn setup_with_an_explicit_home_starts_a_coordinator_that_checks_that_home() {
    use langspan::protocol::Request;
    use langspan_core::{Command, Outcome};
    let base = Base::new();
    let other = base.0.join("other");
    fs::create_dir(&other).unwrap();
    let home = base.home();
    let state_dir = home.join(".local/state/langspan");
    fs::create_dir_all(&state_dir).unwrap();
    fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let config = state_dir.join("config.json");
    fs::write(&config, r#"{"host_check_ms": 200}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &other)
        .args(["setup", "--home"])
        .arg(&home)
        .arg("--yes")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove(langspan::ipc::autostart::ENV)
        .stdin(Stdio::null());
    let output = command.output().unwrap();
    let shown = text(&output);
    assert!(
        shown.contains("Started a coordinator in the background"),
        "{shown}"
    );
    fs::create_dir(home.join(".cursor")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let response = client::call(&state_dir, &Request::new("read", Command::Status));
        if let Ok(response) = response
            && let Outcome::Status { state, .. } = response.outcome
            && state.uninstalled_hosts().contains_key("cursor")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the coordinator never saw Cursor in {}",
            home.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
