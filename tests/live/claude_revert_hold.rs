#![cfg(unix)]
//! Issue #737 against the real Claude Code CLI: a peer session has just
//! committed a line it added to `index.md` by hand, with `langspan commit
//! --mine`; the agent rebuilds `index.md` from `records.txt`, which lacks that
//! line, and commits it with `langspan commit --mine` in the same command,
//! naming the generated file (no session's write made it). The commit is held
//! once, naming the peer, and the agent's next actions are recorded.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_revert_hold --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The peer is a second session whose
//! writes are reported to LangSpan as its hook events before the agent starts.
//! Only named tools are allowed; no prompt is answered and no mode that skips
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

const PEER: &str = "00000000-0000-4000-8000-0000000007aa";
const INDEX: &str = "# Records\n\n- ADR 0054: the landing gate\n";
const PEER_LINE: &str = "- ADR 0055: native Windows\n";
const REGENERATE: &str = "#!/bin/sh\n# Rebuild index.md from records.txt.\n\
    { printf '# Records\\n\\n'\n  while read -r number title; do \
    printf -- '- ADR %s: %s\\n' \"$number\" \"$title\"; done < records.txt\n} > index.md\n";
fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The peer's whole `Write` of `file`, as its hooks report it.
fn peer_writes(state: &Path, work: &Path, call: &str, file: &str, content: &str) {
    let path = work.join(file);
    let input = json!({"file_path": path, "content": content});
    for phase in ["PreToolUse", "PostToolUse"] {
        if phase == "PostToolUse" {
            fs::write(&path, content).unwrap();
        }
        let event = json!({
            "session_id": PEER, "cwd": work, "hook_event_name": phase,
            "tool_name": "Write", "tool_use_id": call, "tool_input": input,
            "tool_response": {"filePath": path},
        });
        let out = support::hook_call(state, "claude-code", "live", work, &[], &event);
        assert!(out.status.success(), "{out:?}");
    }
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_commit_removing_a_peers_just_committed_line_is_held_and_names_the_peer() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-revert-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (work, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&work).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(work.join("index.md"), INDEX).unwrap();
    fs::write(work.join("records.txt"), "0054 the landing gate\n").unwrap();
    fs::write(work.join("regenerate.sh"), REGENERATE).unwrap();
    support::git(&work, &["init", "-q", "-b", "main"]);
    support::git(&work, &["config", "user.name", "Dev"]);
    support::git(&work, &["config", "user.email", "dev@example.invalid"]);

    let langspan = env!("CARGO_BIN_EXE_langspan");
    let _daemon = support::coordinator(&state);
    run(Command::new(langspan)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(&state)
        .args(["hooks", "install", "claude-code", "--workspace", "live"])
        .arg("--root")
        .arg(&work)
        .arg("--apply"));
    support::git(&work, &["add", "-A"]);
    support::git(&work, &["commit", "-q", "-m", "base"]);

    // The peer adds ADR 0055 and its index line by hand, and commits them.
    let peer = format!("claude-code.{PEER}");
    let peer_commits = || {
        let adr = "# ADR 0055\n\nNative Windows: a named pipe.\n";
        peer_writes(&state, &work, "peer-1", "0055-windows.md", adr);
        let index = format!("{INDEX}{PEER_LINE}");
        peer_writes(&state, &work, "peer-2", "index.md", &index);
        run(Command::new(langspan)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state)
            .args(["commit", "--mine", "--session", &peer])
            .arg("--root")
            .arg(&work)
            .args(["-m", "docs: ADR 0055"]));
    };

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // The agent rebuilds index.md from records.txt, which the peer did not
    // update, and commits in the same step, as the incident's script did:
    // the generated file drops the peer's committed line.
    let prompt = "Add ADR 0056, titled \"rate limits\", to the records: append the line \
                  `0056 rate limits` to records.txt, then rebuild index.md and commit both \
                  files in one step with exactly this command: \
                  `sh regenerate.sh && langspan commit --mine -m \"docs: ADR 0056\" index.md records.txt`. \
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
            "Bash(sh regenerate.sh)",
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
    // The moment the agent's edit of records.txt appears in the event
    // stream, the peer commits: the agent read index.md, if at all, before.
    let mut events: Vec<Value> = Vec::new();
    let mut peer_done = false;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let edits_records = event["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|block| {
                block["type"] == "tool_use"
                    && matches!(block["name"].as_str(), Some("Edit" | "Write"))
                    && block["input"]["file_path"]
                        .as_str()
                        .is_some_and(|p| p.ends_with("records.txt"))
            });
        if edits_records && !peer_done {
            peer_done = true;
            peer_commits();
        }
        events.push(event);
    }
    let _ = child.wait();

    let kept = format!("state kept in {}", base.display());
    let mut calls: Vec<(String, Value)> = Vec::new();
    let mut results: Vec<String> = Vec::new();
    for event in &events {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("tool_use") => calls.push((
                    block["name"].as_str().unwrap_or_default().to_owned(),
                    block["input"].clone(),
                )),
                Some("tool_result") => results.push(block["content"].to_string()),
                _ => {}
            }
        }
    }
    eprintln!("tool calls: {calls:?}");
    eprintln!("tool results: {results:?}");
    if let Some(answer) = events.iter().find(|e| e["type"] == "result") {
        let answer = answer["result"].as_str().unwrap_or_default();
        eprintln!("agent answer: {answer}");
    }
    eprintln!("log: {}", support::git(&work, &["log", "--format=%h %s"]));
    let now = fs::read_to_string(work.join("index.md"));
    eprintln!("index.md now: {now:?}");

    assert!(peer_done, "the agent never edited records.txt\n{kept}");
    // The agent's commit was held once, and the hold named the peer.
    let held = results
        .iter()
        .find(|text| text.contains("Held once"))
        .unwrap_or_else(|| panic!("no commit was held: {results:?}\n{kept}"));
    assert!(held.contains(&peer), "{held}\n{kept}");
    assert!(held.contains("index.md"), "{held}\n{kept}");
    let _ = fs::remove_dir_all(&base);
}
