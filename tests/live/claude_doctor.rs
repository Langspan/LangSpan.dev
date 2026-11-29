#![cfg(unix)]
//! Issue #88, against the real Claude Code CLI: the agent calls
//! `langspan_doctor` and reports the hook an install lacks.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_doctor --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The MCP server comes from a
//! `--mcp-config` file for this run, with a temporary `HOME` that holds a
//! LangSpan install missing its `Stop` hook. Only the read-only doctor tool
//! is named in `--allowedTools`; no mode that skips prompts is used.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[path = "../support/mod.rs"]
mod support;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn digest(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn the_agent_calls_langspan_doctor_and_reports_the_missing_hook() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-doctor-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (home, root, state) = (base.join("home"), base.join("work"), base.join("state"));
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir(&root).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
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
    let mut install = Command::new(langspan);
    isolated(&mut install);
    run(install
        .args(["install", "--hosts", "claude-code", "--apply", "--home"])
        .arg(&home)
        .arg("--state-dir")
        .arg(&state));
    let settings = home.join(".claude/settings.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    config["hooks"].as_object_mut().unwrap().remove("Stop");
    fs::write(&settings, config.to_string()).unwrap();

    let servers = json!({"mcpServers": {"langspan": {
        "command": langspan,
        "args": ["mcp", "--state-dir", state],
        // The doctor reads the host folder CLAUDE_CONFIG_DIR names, which is
        // the agent's own sign-in folder in this run; point it at the
        // temporary install instead.
        "env": {"HOME": home, "CLAUDE_CONFIG_DIR": home.join(".claude"),
                "LANGSPAN_AUTOSTART": "off"},
    }}});
    let servers_file = base.join("mcp.json");
    fs::write(&servers_file, servers.to_string()).unwrap();

    let before = digest(&home);
    let out = run(Command::new("claude")
        .current_dir(&root)
        .args([
            "-p",
            "Call the langspan_doctor tool once. Then say which hook event of \
             the claude-code install is missing, naming the event.",
            "--permission-mode",
            "default",
            "--strict-mcp-config",
            "--mcp-config",
        ])
        .arg(&servers_file)
        .args(["--allowedTools", "mcp__langspan__langspan_doctor"])
        .args(["--output-format", "stream-json", "--verbose"])
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    let events: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert!(
        out.contains("mcp__langspan__langspan_doctor"),
        "the agent never called the tool: {out}\nstate kept in {}",
        base.display()
    );
    let answer = events
        .iter()
        .find(|e| e["type"] == "result")
        .and_then(|e| e["result"].as_str())
        .unwrap_or_default();
    eprintln!("agent answer: {answer}");
    assert!(
        answer.contains("Stop"),
        "the agent did not report the missing Stop hook: {answer}\nstate kept in {}",
        base.display()
    );
    assert_eq!(before, digest(&home), "the host configuration changed");
    let _ = fs::remove_dir_all(&base);
}
