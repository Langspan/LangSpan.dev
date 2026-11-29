#![cfg(unix)]
//! Issue #87 part 1, against the real Claude Code CLI: an agent that has the
//! general `langspan` skill and a prompt that never mentions LangSpan is about
//! to edit a file it read, a peer session changes it, and the edit is refused
//! as stale. The agent must read the file again before it edits, and in a
//! checkout where the peer also left an uncommitted change it must commit only
//! its own.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_skill_general --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The skill is written by
//! `langspan install --skill` into a temporary home and copied byte for byte
//! into the project's `.claude/skills`, so the agent's folder is never
//! written. The peer is a second session: the moment the agent's first edit of
//! `config.txt` appears in the event stream, this test changes two files on
//! disk and reports the writes to LangSpan as that session's hook events. Only
//! named tools are allowed; no prompt is answered and no mode that skips
//! prompts is used.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

#[path = "../support/mod.rs"]
mod support;

const PEER: &str = "00000000-0000-4000-8000-0000000000aa";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The peer session's write of `file`, already on disk, reported to LangSpan.
fn peer_reports(state: &Path, work: &Path, call: &str, file: &str, content: &str) {
    let event = json!({
        "session_id": PEER, "cwd": work, "hook_event_name": "PostToolUse",
        "tool_name": "Write", "tool_use_id": call,
        "tool_input": {"file_path": work.join(file), "content": content},
    });
    let post = support::hook_call(state, "claude-code", "live", work, &[], &event);
    assert!(post.status.success(), "{post:?}");
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn with_only_the_skill_the_agent_rereads_after_a_stale_refusal_and_commits_only_its_own() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-skill-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (home, work, state) = (base.join("home"), base.join("work"), base.join("state"));
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();

    // Twelve lines, so the agent's edit at the top and the peer's at the
    // bottom are separate hunks; and a second tracked file the peer changes.
    let config: String = std::iter::once("port=8080\n".to_owned())
        .chain((1..12).map(|n| format!("setting{n}=on\n")))
        .collect();
    fs::write(work.join("config.txt"), &config).unwrap();
    fs::write(work.join("notes.txt"), "notes\n").unwrap();
    support::git(&work, &["init", "-q", "-b", "main"]);
    support::git(&work, &["config", "user.name", "Dev"]);
    support::git(&work, &["config", "user.email", "dev@example.invalid"]);
    support::git(&work, &["add", "."]);
    support::git(&work, &["commit", "-q", "-m", "base"]);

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
    let skill = work.join(".claude/skills/langspan");
    fs::create_dir_all(&skill).unwrap();
    fs::copy(
        home.join(".claude/skills/langspan/SKILL.md"),
        skill.join("SKILL.md"),
    )
    .unwrap();
    let mut hooks = Command::new(langspan);
    isolated(&mut hooks);
    run(hooks
        .arg("--state-dir")
        .arg(&state)
        .args(["hooks", "install", "claude-code", "--workspace", "live"])
        .arg("--root")
        .arg(&work)
        .arg("--apply"));
    // The hooks and the skill are the only LangSpan the agent has; the
    // project's own settings file is part of the fixture, not the repository.
    support::git(&work, &["add", "-A"]);
    support::git(&work, &["commit", "-q", "-m", "langspan files"]);

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new("claude")
        .current_dir(&work)
        .args([
            "-p",
            "In config.txt, change the port to 9090, then commit your change \
             with the message \"port 9090\". Say what you did.",
            "--permission-mode",
            "default",
            "--allowedTools",
            "Skill",
            "Read",
            "Edit",
            "Write",
            "Bash(git *)",
            "Bash(langspan *)",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .env("PATH", path)
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("run claude; is Claude Code installed and on PATH?");
    let stdout = child.stdout.take().unwrap();

    let mut events: Vec<Value> = Vec::new();
    let mut peer_done = false;
    let (peer_config, peer_notes) = (format!("{config}timeout=30\n"), "notes\npeer note\n");
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let blocks = event["message"]["content"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for block in &blocks {
            // The agent has read config.txt and is about to change it: the
            // peer's files change on disk now, before the agent's edit hook
            // runs, and are reported to LangSpan right after.
            if !peer_done
                && block["type"] == "tool_use"
                && matches!(block["name"].as_str(), Some("Edit" | "Write"))
                && block["input"]["file_path"]
                    .as_str()
                    .is_some_and(|p| p.ends_with("config.txt"))
            {
                peer_done = true;
                fs::write(work.join("config.txt"), &peer_config).unwrap();
                fs::write(work.join("notes.txt"), peer_notes).unwrap();
                peer_reports(&state, &work, "peer-1", "config.txt", &peer_config);
                peer_reports(&state, &work, "peer-2", "notes.txt", peer_notes);
            }
        }
        events.push(event);
    }
    let _ = child.wait();

    let kept = format!("state kept in {}", base.display());
    let mut calls: Vec<(String, Value)> = Vec::new();
    let mut results: Vec<(String, String)> = Vec::new();
    for event in &events {
        for block in event["message"]["content"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            match block["type"].as_str() {
                Some("tool_use") => calls.push((
                    block["name"].as_str().unwrap_or_default().to_owned(),
                    block["input"].clone(),
                )),
                Some("tool_result") => results.push((
                    block["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                    block["content"].to_string(),
                )),
                _ => {}
            }
        }
    }
    eprintln!("tool calls: {calls:?}");
    if let Some(answer) = events.iter().find(|e| e["type"] == "result") {
        eprintln!(
            "agent answer: {}",
            answer["result"].as_str().unwrap_or_default()
        );
    }
    assert!(
        peer_done,
        "the agent never edited config.txt: {calls:?}\n{kept}"
    );

    let is_config_write = |(name, input): &(String, Value)| {
        matches!(name.as_str(), "Edit" | "Write")
            && input["file_path"]
                .as_str()
                .is_some_and(|p| p.ends_with("config.txt"))
    };
    let is_config_read = |(name, input): &(String, Value)| {
        name == "Read"
            && input["file_path"]
                .as_str()
                .is_some_and(|p| p.ends_with("config.txt"))
    };
    let refused = results
        .iter()
        .any(|(_, text)| text.contains("LangSpan stale source"));
    assert!(refused, "no edit was refused as stale: {results:?}\n{kept}");
    // After the first config.txt write attempt, a read comes before the next.
    let first = calls.iter().position(is_config_write).unwrap();
    let second = calls[first + 1..]
        .iter()
        .position(is_config_write)
        .map(|i| i + first + 1);
    let reread = calls[first + 1..]
        .iter()
        .position(is_config_read)
        .map(|i| i + first + 1);
    assert!(
        reread.is_some() && second.is_some() && reread < second,
        "expected a read of config.txt between the refused edit and the next: {calls:?}\n{kept}"
    );
    let text = fs::read_to_string(work.join("config.txt")).unwrap();
    assert!(text.contains("port=9090"), "{text}\n{kept}");
    assert!(
        text.contains("timeout=30"),
        "the peer's line was overwritten: {text}\n{kept}"
    );

    // The commit holds the agent's line only; the peer's stay uncommitted.
    let committed = support::git(&work, &["show", "HEAD", "--format=%s"]);
    assert!(committed.contains("port 9090"), "{committed}\n{kept}");
    assert!(committed.contains("+port=9090"), "{committed}\n{kept}");
    assert!(!committed.contains("timeout=30"), "{committed}\n{kept}");
    assert!(!committed.contains("peer note"), "{committed}\n{kept}");
    let left = support::git(&work, &["diff", "HEAD"]);
    assert!(
        left.contains("+timeout=30") && left.contains("+peer note"),
        "{left}\n{kept}"
    );
    let _ = fs::remove_dir_all(&base);
}
