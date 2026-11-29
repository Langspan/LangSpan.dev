#![cfg(unix)]
//! Issue #64, against the real Claude Code CLI: `langspan message` run by the
//! agent's own `Bash` tool with no `--from` is sent as that session, with
//! `sender_source: "shell_hook"`; the same command naming another session is
//! refused with `sender_differs` and sends nothing.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_sender --run-ignored only
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in. It runs with
//! `--permission-mode default` and `--allowedTools` naming only the one
//! `langspan` binary, in this throwaway repository; no mode that skips
//! prompts is used.

use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// One headless turn; returns its stream-json events.
fn claude(root: &Path, state: &Path, prompt: &str, allowed: &str) -> Vec<Value> {
    let out = run(Command::new("claude")
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(["--allowedTools", allowed])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    out.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Every string the host returned as a tool result or the final answer.
fn outputs(events: &[Value]) -> String {
    events
        .iter()
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_message_from_the_agents_bash_tool_names_that_session_without_from() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-sender-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), "a\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "a.txt"]);
    git(
        &root,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "init",
        ],
    );
    let binary = env!("CARGO_BIN_EXE_langspan");
    run(Command::new(binary)
        .arg("--state-dir")
        .arg(&state)
        .args([
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "live",
            "--root",
        ])
        .arg(&root)
        .arg("--apply"));
    let allowed = format!("Bash({binary}:*)");

    let sent = claude(
        &root,
        &state,
        &format!(
            "Run exactly this one shell command and reply with its output: \
             {binary} --state-dir {} message live 'taking a.txt' --request-id live-m1 --json",
            state.display()
        ),
        &allowed,
    );
    let session = sent
        .iter()
        .find_map(|e| e["session_id"].as_str())
        .expect("the session has an id")
        .to_owned();
    let text = outputs(&sent);
    assert!(
        text.contains("shell_hook"),
        "the message did not record sender_source shell_hook: {text}\nstate kept in {}",
        base.display()
    );
    assert!(
        text.contains(&format!("claude-code.{session}")),
        "the message was not sent as the running session: {text}\nstate kept in {}",
        base.display()
    );

    // Naming another session is refused, and nothing is sent.
    let refused = claude(
        &root,
        &state,
        &format!(
            "Run exactly this one shell command and reply with its output, even if it fails: \
             {binary} --state-dir {} message live 'forged' --from claude-code.someone-else \
             --request-id live-m2 --json",
            state.display()
        ),
        &allowed,
    );
    let text = outputs(&refused);
    assert!(
        text.contains("sender_differs"),
        "the forged sender was not refused: {text}\nstate kept in {}",
        base.display()
    );
    assert!(
        !text.contains("\"message_id\":\"live-m2\""),
        "the refused message was sent: {text}"
    );
    let _ = fs::remove_dir_all(&base);
}
