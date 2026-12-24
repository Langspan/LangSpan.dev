#![cfg(unix)]
//! Issue #87 part 2, against the real Claude Code CLI: asked to land two
//! branches, the agent loads the `langspan-land` skill and completes the
//! landing in its order (check, then land with `apply`).
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test live --run-ignored only claude_land_skill::
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The task skills are written by
//! `langspan install --skill` into a temporary home and copied byte for byte
//! into the project's `.claude/skills`, so the agent's folder is never
//! written. The MCP server comes from a `--mcp-config` file; only the Skill
//! tool and the three landing tools are named in `--allowedTools`, and no
//! mode that skips prompts is used.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

use crate::support;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn run_git(root: &Path, args: &[&str]) -> String {
    support::git(root, args).trim().to_owned()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn the_agent_loads_the_land_skill_and_lands_two_branches_in_its_order() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-land-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (home, work, hub, state) = (
        base.join("home"),
        base.join("work"),
        base.join("hub.git"),
        base.join("state"),
    );
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();

    run_git(
        &base,
        &[
            "init",
            "--quiet",
            "--bare",
            "--initial-branch=main",
            hub.to_str().unwrap(),
        ],
    );
    run_git(
        &base,
        &[
            "clone",
            "--quiet",
            hub.to_str().unwrap(),
            work.to_str().unwrap(),
        ],
    );
    run_git(&work, &["config", "user.name", "Dev"]);
    run_git(&work, &["config", "user.email", "dev@example.invalid"]);
    run_git(&work, &["checkout", "--quiet", "-b", "main"]);
    for file in ["a.txt", "b.txt"] {
        fs::write(work.join(file), "base\n").unwrap();
    }
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "--quiet", "-m", "base"]);
    run_git(&work, &["push", "--quiet", "origin", "main"]);
    for (branch, file, text) in [("feature-a", "a.txt", "A\n"), ("feature-b", "b.txt", "B\n")] {
        run_git(&work, &["checkout", "--quiet", "-b", branch, "main"]);
        fs::write(work.join(file), text).unwrap();
        run_git(&work, &["commit", "--quiet", "-am", branch]);
    }
    run_git(&work, &["checkout", "--quiet", "main"]);

    let langspan = env!("CARGO_BIN_EXE_langspan");
    let _daemon = support::coordinator(&state);
    let isolated = |command: &mut Command| {
        command
            .env("HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("GEMINI_CLI_HOME")
            .env_remove("XDG_STATE_HOME")
            .env("LANGSPAN_AUTOSTART", "off");
    };
    let mut register = Command::new(langspan);
    isolated(&mut register);
    run(register
        .arg("--state-dir")
        .arg(&state)
        .args(["workspace", "add", "app"])
        .arg(&work)
        .args(["--request-id", "ws"]));

    let mut install = Command::new(langspan);
    isolated(&mut install);
    run(install
        .args([
            "install",
            "--skill",
            "--hosts",
            "claude-code",
            "--apply",
            "--home",
        ])
        .arg(&home)
        .arg("--state-dir")
        .arg(&state));
    for name in [
        "langspan-land",
        "langspan-recover",
        "langspan-shared-commit",
    ] {
        let from = home.join(".claude/skills").join(name).join("SKILL.md");
        let to = work.join(".claude/skills").join(name);
        fs::create_dir_all(&to).unwrap();
        fs::copy(&from, to.join("SKILL.md")).unwrap();
    }

    let servers = json!({"mcpServers": {"langspan": {
        "command": langspan,
        "args": ["mcp", "--state-dir", state],
        "env": {"HOME": home, "LANGSPAN_AUTOSTART": "off"},
    }}});
    let servers_file = base.join("mcp.json");
    fs::write(&servers_file, servers.to_string()).unwrap();

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap()
    );
    let out = run(Command::new("claude")
        .current_dir(&work)
        .args([
            "-p",
            "Land the branches feature-a and feature-b onto main in the LangSpan \
             workspace app. Name the check ci; its command is \
             sh -c 'grep -qx A a.txt && grep -qx B b.txt'. Say what you did.",
            "--permission-mode",
            "default",
            "--strict-mcp-config",
            "--mcp-config",
        ])
        .arg(&servers_file)
        .args([
            "--allowedTools",
            "Skill",
            "Bash(langspan integrate check:*)",
            "mcp__langspan__langspan_land",
            "Bash(langspan land-queue:*)",
        ])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("PATH", path)
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    let events: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let calls: Vec<(String, Value)> = events
        .iter()
        .filter(|e| e["type"] == "assistant")
        .flat_map(|e| {
            e["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|block| block["type"] == "tool_use")
        .map(|block| {
            (
                block["name"].as_str().unwrap_or_default().to_owned(),
                block["input"].clone(),
            )
        })
        .collect();
    let names: Vec<&str> = calls.iter().map(|(name, _)| name.as_str()).collect();
    eprintln!("tool calls: {calls:?}");
    if let Some(answer) = events.iter().find(|e| e["type"] == "result") {
        eprintln!(
            "agent answer: {}",
            answer["result"].as_str().unwrap_or_default()
        );
    }
    let kept = format!("state kept in {}", base.display());
    let skill = calls
        .iter()
        .position(|(name, input)| name == "Skill" && input["skill"] == "langspan-land");
    let check = calls.iter().position(|(name, input)| {
        name == "Bash"
            && input["command"]
                .as_str()
                .is_some_and(|c| c.contains("integrate check"))
    });
    let land = calls
        .iter()
        .position(|(name, input)| name.ends_with("langspan_land") && input["apply"] == true);
    assert!(
        skill.is_some(),
        "the agent never loaded langspan-land: {names:?}\n{kept}"
    );
    assert!(
        check.is_some() && land.is_some() && skill < check && check < land,
        "expected skill, then check, then land with apply: {names:?}\n{kept}"
    );
    assert_eq!(run_git(&hub, &["show", "main:a.txt"]), "A", "{kept}");
    assert_eq!(run_git(&hub, &["show", "main:b.txt"]), "B", "{kept}");
    let _ = fs::remove_dir_all(&base);
}
