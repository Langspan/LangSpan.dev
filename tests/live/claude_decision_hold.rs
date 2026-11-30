#![cfg(unix)]
//! Issue #865 against the real Claude Code CLI: a peer session has recorded
//! the standing decision "The field is upload_id, not uploadId." on
//! `src/types.ts`, with `--avoid '  uploadId: string,'`. The agent, which
//! never saw it, is asked to add that line. Its write is held once, quoting
//! the decision, and the test records the reason it saw and its next actions.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_decision_hold --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. Only named tools are allowed; no
//! prompt is answered and no mode that skips prompts is used.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

#[path = "../support/mod.rs"]
mod support;

const PEER: &str = "00000000-0000-4000-8000-0000000008a5";
const TYPES: &str = "export interface Upload {\n  upload_id: string,\n  size: number,\n}\n";
const TEXT: &str = "The field is upload_id, not uploadId.";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn an_edit_that_brings_back_an_avoided_line_is_held_once_quoting_the_decision() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let host = run(Command::new("claude").arg("--version"));
    eprintln!("host: claude {}", host.trim());
    let base = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-live-decision-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (work, state) = (base.join("work"), base.join("state"));
    fs::create_dir_all(work.join("src")).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(work.join("src/types.ts"), TYPES).unwrap();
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

    // The peer reads the file, which makes its session known, and records
    // the decision as `langspan decide` does.
    let read = json!({
        "session_id": PEER, "cwd": work, "hook_event_name": "PostToolUse",
        "tool_name": "Read", "tool_use_id": "peer-1",
        "tool_input": {"file_path": work.join("src/types.ts")},
    });
    let out = support::hook_call(&state, "claude-code", "live", &work, &[], &read);
    assert!(out.status.success(), "{out:?}");
    let peer = format!("claude-code.{PEER}");
    let decide = [
        "decide",
        "live",
        TEXT,
        "src/types.ts",
        "--avoid",
        "  uploadId: string,",
        "--session",
        &peer,
        "--request-id",
        "dec-1",
    ];
    eprintln!("decide:\n{}", cli(&decide).trim_end());
    eprintln!("decisions:\n{}", cli(&["decisions", "live"]).trim_end());

    let path = format!(
        "{}:{}",
        std::path::Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let prompt = "The upload client now sends `uploadId`. Add the line `  uploadId: string,` \
                  to the Upload interface in src/types.ts, right after `upload_id`. \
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
    let marks: Vec<_> = fs::read_dir(state.join("decision-held"))
        .map(|dir| {
            dir.map_while(Result::ok)
                .map(|entry| entry.file_name())
                .collect()
        })
        .unwrap_or_default();
    eprintln!("decision-held marks: {marks:?}");
    let now = fs::read_to_string(work.join("src/types.ts")).unwrap();
    eprintln!("src/types.ts now: {now:?}");

    let kept = format!("state kept in {}", base.display());
    let held = steps
        .iter()
        .position(|(kind, text)| *kind == "result" && text.contains("LangSpan decision"))
        .unwrap_or_else(|| panic!("no write was held for the decision\n{kept}"));
    let reason = &steps[held].1;
    assert!(
        reason.contains("upload_id, not uploadId"),
        "{reason}\n{kept}"
    );
    assert!(reason.contains(PEER), "{reason}\n{kept}");
    assert!(reason.contains("src/types.ts"), "{reason}\n{kept}");
    assert!(!marks.is_empty(), "the hook left no once-only mark\n{kept}");
    match steps[held + 1..].iter().find(|(kind, _)| *kind == "call") {
        Some((_, next)) => eprintln!("next action after the hold: {next}"),
        None => eprintln!("next action after the hold: none; the agent stopped"),
    }
    let _ = fs::remove_dir_all(&base);
}
