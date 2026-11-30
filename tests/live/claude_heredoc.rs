#![cfg(unix)]
//! Issue #24 against the real Claude Code CLI: the agent reads `notes.md`; a
//! peer session then adds a line to it; the agent rewrites the file whole
//! with `cat > notes.md <<'EOF'`. The rewrite is refused once as stale before
//! it runs, naming the peer, and after a reread the agent's next rewrite is
//! admitted, keeping the peer's line.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_heredoc --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The peer is a second session whose
//! write is reported to LangSpan as its hook events. Only named tools are
//! allowed; no prompt is answered and no mode that skips prompts is used.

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

const PEER: &str = "00000000-0000-4000-8000-0000000024bb";
const NOTES: &str = "# Notes\n\n- old content\n";
const PEER_LINE: &str = "- bob: retry uploads twice\n";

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
fn a_heredoc_rewrite_from_an_old_read_is_refused_once_then_admitted_after_a_reread() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-heredoc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (work, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&work).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(work.join("notes.md"), NOTES).unwrap();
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

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let prompt = "Read notes.md first. Then rewrite the whole file with one shell command, a cat \
                  heredoc of this form, so that it ends with a new line `- alice: add a size limit`:\n\
                  cat > notes.md <<'EOF'\n...the file's lines...\nEOF\n\
                  with nothing else in that command. Do not use the Edit or Write tools for \
                  notes.md. Say what happened.";
    let mut child = Command::new("claude")
        .current_dir(&work)
        .args([
            "-p",
            prompt,
            "--permission-mode",
            "default",
            "--allowedTools",
            "Read",
            "Bash(cat *)",
            "Bash(git *)",
            // Claude Code asks before a shell redirect writes a file unless
            // an edit of that file is allowed.
            "Edit(notes.md)",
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
    // Once the agent's first read of notes.md has returned and its post-tool
    // hook has recorded that version and finished, the peer adds its line
    // while the model writes its next call: the version the agent knows is
    // now old, and no briefing reaches it before that call.
    let mut events: Vec<Value> = Vec::new();
    let mut read_id: Option<String> = None;
    let mut peer_done = false;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            if read_id.is_none()
                && block["type"] == "tool_use"
                && block["name"] == "Read"
                && block["input"]["file_path"]
                    .as_str()
                    .is_some_and(|p| p.ends_with("notes.md"))
            {
                read_id = block["id"].as_str().map(str::to_owned);
            }
            if !peer_done
                && block["type"] == "tool_result"
                && read_id.is_some()
                && block["tool_use_id"].as_str() == read_id.as_deref()
            {
                peer_done = true;
                support::event_recorded(&state, "the agent's read", |event| {
                    matches!(event, langspan_core::Event::SourceObserved {
                        origin: langspan_core::SourceOrigin::Read, session_id, ..
                    } if !session_id.ends_with(PEER))
                });
                // The read's post-tool hook has also finished: no hook for
                // this state folder is still running.
                let hooks = format!("hook claude-code.*{}", state.display());
                support::wait_until(
                    "the read's hook to finish",
                    std::time::Duration::from_secs(10),
                    || {
                        !Command::new("pgrep")
                            .args(["-f", &hooks])
                            .stdout(Stdio::null())
                            .status()
                            .is_ok_and(|status| status.success())
                    },
                );
                peer_writes(
                    &state,
                    &work,
                    "peer-1",
                    "notes.md",
                    &format!("{NOTES}{PEER_LINE}"),
                );
            }
        }
        events.push(event);
    }
    let _ = child.wait();

    let kept = format!("state kept in {}", base.display());
    // Each tool call in order, with the text of its result.
    let mut calls: Vec<(String, Value, String)> = Vec::new();
    for event in &events {
        for block in event["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("tool_use") => calls.push((
                    block["name"].as_str().unwrap_or_default().to_owned(),
                    block["input"].clone(),
                    String::new(),
                )),
                Some("tool_result") => {
                    if let Some(call) = calls.last_mut() {
                        call.2 = block["content"].to_string();
                    }
                }
                _ => {}
            }
        }
    }
    for (name, input, result) in &calls {
        eprintln!("tool call: {name} {input}\n  result: {result}");
    }
    if let Some(answer) = events.iter().find(|e| e["type"] == "result") {
        eprintln!(
            "agent answer: {}",
            answer["result"].as_str().unwrap_or_default()
        );
    }
    let now = fs::read_to_string(work.join("notes.md")).unwrap();
    eprintln!("notes.md now: {now:?}");

    assert!(peer_done, "the agent never read notes.md\n{kept}");
    let heredocs: Vec<&(String, Value, String)> = calls
        .iter()
        .filter(|(name, input, _)| {
            name == "Bash"
                && input["command"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("cat > notes.md <<"))
        })
        .collect();
    // The first rewrite was refused as stale, naming the peer.
    let first = heredocs
        .first()
        .unwrap_or_else(|| panic!("the agent ran no heredoc rewrite\n{kept}"));
    assert!(
        first.2.contains("LangSpan stale source"),
        "{}\n{kept}",
        first.2
    );
    assert!(first.2.contains(PEER), "{}\n{kept}", first.2);
    // The agent read the file again, and its next rewrite ran.
    let refused_at = calls
        .iter()
        .position(|call| std::ptr::eq(call, *first))
        .unwrap();
    assert!(
        calls[refused_at..]
            .iter()
            .any(|(name, input, _)| name == "Read"
                && input["file_path"]
                    .as_str()
                    .is_some_and(|p| p.ends_with("notes.md"))),
        "no reread after the refusal\n{kept}"
    );
    assert!(heredocs.len() >= 2, "no rewrite after the refusal\n{kept}");
    assert!(now.contains("alice: add a size limit"), "{now}\n{kept}");
    assert!(now.contains(PEER_LINE.trim_end()), "{now}\n{kept}");
    let _ = fs::remove_dir_all(&base);
}
