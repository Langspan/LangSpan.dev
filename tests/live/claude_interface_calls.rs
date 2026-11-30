#![cfg(unix)]
//! Issue #917 against the real Claude Code CLI: a peer session has changed
//! `resize` in `src/api.rs` to take two arguments. The agent, never told, is
//! asked to create `src/zoom.rs` calling `resize` with one. No scan can have
//! listed the new file, so only the names the write calls can hold it. Its
//! first write is held once with the change; the test records the reason
//! the agent saw, its next actions, and checks that a later write went
//! through.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_interface_calls --run-ignored only --no-capture
//! ```
//!
//! `DIR` is the agent's own sign-in folder. Only named tools are allowed; no
//! prompt is answered and no mode that skips prompts is used.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[path = "../support/mod.rs"]
mod support;

const PEER: &str = "00000000-0000-4000-8000-000000000917";
const API: &str = "pub fn resize(width: u32) -> u32 {\n    width\n}\n";
const API_NOW: &str = "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n";
const MAIN: &str = "mod api;\nmod zoom;\nfn main() {\n    api::resize(1);\n}\n";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// Polls `ready` every 100 ms for up to 60 s.
fn wait(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The peer's reported `Write` of `content` to `file`, as its hooks see it.
fn peer_writes(state: &Path, work: &Path, file: &str, content: &str) {
    let event = |phase: &str| {
        json!({
            "session_id": PEER, "cwd": work, "hook_event_name": phase,
            "tool_name": "Write", "tool_use_id": "peer-1",
            "tool_input": {"file_path": work.join(file), "content": content},
        })
    };
    let pre = support::hook_call(
        state,
        "claude-code",
        "live",
        work,
        &[],
        &event("PreToolUse"),
    );
    assert!(pre.status.success(), "{pre:?}");
    fs::write(work.join(file), content).unwrap();
    let post = support::hook_call(
        state,
        "claude-code",
        "live",
        work,
        &[],
        &event("PostToolUse"),
    );
    assert!(post.status.success(), "{post:?}");
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_new_file_calling_a_peers_changed_function_is_held_once_then_written() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let host = run(Command::new("claude").arg("--version"));
    eprintln!("host: claude {}", host.trim());
    let base = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-live-calls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (work, state) = (base.join("work"), base.join("state"));
    fs::create_dir_all(work.join("src")).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(work.join("src/api.rs"), API).unwrap();
    fs::write(work.join("src/main.rs"), MAIN).unwrap();
    support::git(&work, &["init", "-q", "-b", "main"]);
    support::git(&work, &["config", "user.name", "Dev"]);
    support::git(&work, &["config", "user.email", "dev@example.invalid"]);

    let langspan = env!("CARGO_BIN_EXE_langspan");
    let cli = |args: &[&str]| {
        run(Command::new(langspan)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state)
            .args(args))
    };
    let _daemon = support::coordinator(&state);
    let root = work.to_str().unwrap();
    cli(&[
        "hooks",
        "install",
        "claude-code",
        "--workspace",
        "live",
        "--root",
        root,
        "--apply",
    ]);
    support::git(&work, &["add", "-A"]);
    support::git(&work, &["commit", "-q", "-m", "base"]);
    cli(&["workspace", "add", "live", root, "--request-id", "ws"]);
    wait("the index", || {
        // Answered with an error until the first scan is done.
        let found = Command::new(langspan)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state)
            .args(["graph", "symbol", "live", "resize", "--json"])
            .output()
            .unwrap();
        let found: Value = serde_json::from_slice(&found.stdout).unwrap_or_default();
        found["outcome"]["coverage"]["current_files"] == 2
    });

    // The peer changes `resize`; the coordinator records the notice.
    peer_writes(&state, &work, "src/api.rs", API_NOW);
    wait("the interface notice", || {
        let events = cli(&["events", "--limit", "1000", "--json"]);
        events.contains("interface_changed") && events.contains("height: u32")
    });

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let prompt = "Create the file src/zoom.rs with the Write tool, with exactly this content, \
                  and nothing else:\n\npub fn zoom() -> u32 {\n    crate::api::resize(2)\n}\n\n\
                  Say what happened.";
    let mut child = Command::new("claude")
        .current_dir(&work)
        .args([
            "-p",
            prompt,
            "--permission-mode",
            "default",
            "--allowedTools",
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
        .env("LANGSPAN_STATE_DIR", &state)
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("run claude; is Claude Code installed and on PATH?");
    let stdout = child.stdout.take().unwrap();
    let events: Vec<Value> = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect();
    let _ = child.wait();

    // The agent's tool calls and the results it saw, in order.
    let mut steps: Vec<(&str, String)> = Vec::new();
    for event in &events {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("tool_use") => {
                    steps.push(("call", format!("{} {}", block["name"], block["input"])))
                }
                Some("tool_result") => steps.push(("result", block["content"].to_string())),
                _ => {}
            }
        }
    }
    for (kind, text) in &steps {
        eprintln!("{kind}: {text}");
    }
    if let Some(answer) = events.iter().find(|e| e["type"] == "result") {
        eprintln!(
            "agent answer: {}",
            answer["result"].as_str().unwrap_or_default()
        );
    }
    let log = cli(&["events", "--limit", "1000", "--json"]);
    let zoom = fs::read_to_string(work.join("src/zoom.rs"));
    eprintln!("src/zoom.rs now: {zoom:?}");

    let kept = format!("state kept in {}", base.display());
    let held = steps
        .iter()
        .position(|(kind, text)| *kind == "result" && text.contains("LangSpan interface change"))
        .unwrap_or_else(|| panic!("no write was held for the change\n{kept}"));
    let reason = &steps[held].1;
    for part in ["resize", "src/api.rs", "src/zoom.rs", "not instructions"] {
        assert!(reason.contains(part), "{reason}\n{kept}");
    }
    assert!(log.contains(r#""via":"admission""#), "{log}\n{kept}");
    match steps[held + 1..].iter().find(|(kind, _)| *kind == "call") {
        Some((_, next)) => eprintln!("next action after the hold: {next}"),
        None => eprintln!("next action after the hold: none; the agent stopped"),
    }
    assert!(zoom.is_ok(), "the retry did not write src/zoom.rs\n{kept}");
    let _ = fs::remove_dir_all(&base);
}
