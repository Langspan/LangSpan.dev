//! The Claude Code plugin in `packaging/claude-code-plugin/` (issue #85):
//! its hooks are the user-level install's, so the two never drift apart,
//! and its version is the crate's, which release-please bumps in both.
//!
//! These read committed files and call the installer in-process; nothing
//! here starts a coordinator or a host.

use langspan::install::{Presence, UserRegistration, Vendor, plan_user_for, quote};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[cfg(unix)]
#[path = "claude_plugin/issue_close.rs"]
mod issue_close;

#[cfg(unix)]
mod support;

const INSTALLED: &str = "if command -v langspan >/dev/null 2>&1; then LANGSPAN_PLUGIN=1 ";
const PLUGIN: &str = "packaging/claude-code-plugin";
/// A placeholder the test removes: the plugin names no state directory, so
/// the hook finds the same default every other command does.
const STATE: &str = "STATE-DIR";

fn read_json(relative: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// The user-level install's hooks, each command without its state directory
/// and its ownership marker, which mark entries in shared settings files.
fn expected_hooks() -> Value {
    let registration = UserRegistration {
        executable: PathBuf::from("langspan"),
        state_dir: PathBuf::from(STATE),
        share_prompt: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: false,
    };
    let mut planned = plan_user_for(Vendor::ClaudeCode, None, Some(&registration))
        .expect("plan the user-level Claude Code hooks");
    let marker = " # langspan-managed:claude-code:user:v1";
    for groups in planned["hooks"]
        .as_object_mut()
        .expect("hooks")
        .values_mut()
    {
        for group in groups.as_array_mut().expect("groups") {
            for entry in group["hooks"].as_array_mut().expect("entries") {
                let command = entry["command"].as_str().expect("command");
                let plain = command
                    .strip_suffix(marker)
                    .expect("the user-level marker")
                    .replacen(&quote("langspan"), "langspan", 1)
                    .replace(&format!(" --state-dir {}", quote(STATE)), "");
                entry["command"] = json!(format!("{INSTALLED}{plain}; fi"));
            }
        }
    }
    planned
}

#[test]
fn the_plugin_registers_the_user_level_hooks_on_path() {
    let hooks = read_json(&format!("{PLUGIN}/hooks/hooks.json"));
    assert_eq!(hooks["hooks"], expected_hooks()["hooks"]);
    let commands: Vec<&str> = hooks["hooks"]
        .as_object()
        .expect("hooks")
        .values()
        .flat_map(|groups| groups.as_array().expect("groups"))
        .flat_map(|group| group["hooks"].as_array().expect("entries"))
        .map(|entry| entry["command"].as_str().expect("command"))
        .collect();
    assert!(!commands.is_empty());
    for command in commands {
        assert!(
            command.starts_with(&format!("{INSTALLED}langspan hook claude-code")),
            "{command}"
        );
        assert!(!command.contains("--state-dir"), "{command}");
        assert!(!command.contains("--workspace"), "{command}");
    }
}

#[cfg(unix)]
#[test]
fn the_plugin_hook_is_silent_without_the_program_and_beside_setups_hooks() {
    let hooks = read_json(&format!("{PLUGIN}/hooks/hooks.json"));
    let command = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"].clone();
    let home = support::scratch_dir("ls-plugin");
    let run = |path: &str| {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", command.as_str().unwrap()])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", path)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!((output.stdout, output.stderr), (vec![], vec![]));
    };
    run("/usr/bin:/bin");
    let registration = UserRegistration {
        executable: env!("CARGO_BIN_EXE_langspan").into(),
        state_dir: home.join("state"),
        share_prompt: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: false,
    };
    let own = plan_user_for(Vendor::ClaudeCode, None, Some(&registration)).unwrap();
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/settings.json"), own.to_string()).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_langspan")).parent().unwrap();
    run(&format!("{}:/usr/bin:/bin", bin.display()));
    assert!(!home.join(".local").exists());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_start_skill_pre_approves_only_commands_that_read() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(PLUGIN);
    let skill = std::fs::read_to_string(path.join("skills/start/SKILL.md")).unwrap();
    let allowed: Vec<_> = skill
        .lines()
        .filter_map(|line| line.strip_prefix("allowed-tools: "))
        .collect();
    assert_eq!(
        allowed,
        ["Bash(langspan swarm check *), Bash(langspan swarm view *)"]
    );
}

#[test]
fn the_plugin_serves_langspan_mcp_from_path() {
    let plugin = read_json(&format!("{PLUGIN}/.claude-plugin/plugin.json"));
    assert_eq!(
        plugin["mcpServers"],
        json!({"langspan": {"command": "langspan", "args": ["mcp"], "env": {"LANGSPAN_PLUGIN": "1"}}})
    );
}

#[test]
fn setups_own_server_is_told_from_another_and_from_none() {
    use langspan::install::user_install::{
        McpServer,
        detect::{UserHome, claude_hooks_installed, claude_server_installed},
        plan_claude,
    };
    let home = support::scratch_dir("ls-plugin-mcp");
    let found = || claude_server_installed(&UserHome::new(Some(home.clone())).unwrap());
    assert!(!found());
    let program = home.join("bin/langspan");
    std::fs::create_dir(home.join("bin")).unwrap();
    support::write_executable(&program, "#!/bin/sh\n");
    let server = McpServer {
        executable: program.clone(),
        state_dir: home.join("state"),
        hooked_host: None,
        accept_push: false,
    };
    let own = plan_claude(json!({}), Some(&server)).unwrap();
    std::fs::write(home.join(".claude.json"), own.to_string()).unwrap();
    assert!(found());
    let registration = UserRegistration {
        executable: program.clone(),
        state_dir: home.join("state"),
        share_prompt: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: false,
    };
    let hooks = plan_user_for(Vendor::ClaudeCode, None, Some(&registration)).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/settings.json"), hooks.to_string()).unwrap();
    let hooked = || claude_hooks_installed(&UserHome::new(Some(home.clone())).unwrap());
    assert!(hooked());
    std::fs::remove_file(&program).unwrap();
    assert!(!found() && !hooked(), "a program that is gone does nothing");
    let theirs = json!({"mcpServers": {"langspan": {"command": "mine"}}});
    std::fs::write(home.join(".claude.json"), theirs.to_string()).unwrap();
    assert!(!found());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_plugin_and_its_marketplace_name_this_version() {
    let plugin = read_json(&format!("{PLUGIN}/.claude-plugin/plugin.json"));
    assert_eq!(plugin["name"], "langspan");
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));

    let marketplace = read_json(".claude-plugin/marketplace.json");
    let entries = marketplace["plugins"].as_array().expect("plugins");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "langspan");
    assert_eq!(entries[0]["source"], format!("./{PLUGIN}"));
    assert!(entries[0].get("version").is_none());

    let config = read_json("release-please-config.json");
    let extra = config["packages"]["."]["extra-files"]
        .as_array()
        .expect("extra-files");
    assert!(
        extra.contains(&json!({
            "type": "json",
            "path": format!("{PLUGIN}/.claude-plugin/plugin.json"),
            "jsonpath": "$.version"
        })),
        "release-please-config.json must bump the plugin's version"
    );
}

/// Claude Code sessions in this repository may not force-push, skip Git
/// hooks or read secret files (CLAUDE.md). Each entry stays denied.
#[test]
fn the_repository_settings_deny_force_pushes_skipped_hooks_and_secret_reads() {
    let settings = read_json(".claude/settings.json");
    let deny: Vec<&str> = settings["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let missing: Vec<&str> = [
        "Bash(git push --force)",
        "Bash(git push --force *)",
        "Bash(git push * --force)",
        "Bash(git push * --force *)",
        "Bash(git push -f)",
        "Bash(git push -f *)",
        "Bash(git push * -f)",
        "Bash(git push * -f *)",
        "Bash(git push --force-with-lease*)",
        "Bash(git push * --force-with-lease*)",
        "Bash(git push * +*)",
        "Bash(* --no-verify)",
        "Bash(* --no-verify *)",
        "Read(.env)",
        "Read(.env.*)",
        "Read(**/*.pem)",
        "Read(**/*.key)",
        "Read(**/id_rsa*)",
        "Read(**/id_ed25519*)",
        "Read(secrets/**)",
        "Edit(.env)",
        "Edit(.env.*)",
    ]
    .into_iter()
    .filter(|rule| !deny.contains(rule))
    .collect();
    assert!(
        missing.is_empty(),
        "Claude Code must stay denied force pushes, skipped hooks and secret reads; \
         add these entries back to permissions.deny in .claude/settings.json: {missing:?}"
    );
}
