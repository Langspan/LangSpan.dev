#![cfg(unix)]
//! Issue #31, against the real Claude Code CLI: a tripwire note recorded by
//! one session is in the context the host gives another session after its first write
//! of the file it names, and the agent quotes it.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_tripwire --run-ignored only
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in. The writing
//! session runs with `--permission-mode default` and `--allowedTools Edit`
//! for this throwaway repository only; no mode that skips prompts is used.

use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[path = "../support/mod.rs"]
mod support;

use support::git;

const NOTE: &str = "Token checks must stay constant-time.";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// One headless turn; returns its stream-json events.
fn claude(root: &Path, state: &Path, prompt: &str, tools: &[&str]) -> Vec<Value> {
    let out = run(Command::new("claude")
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(tools)
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    out.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_tripwire_note_is_in_the_tool_result_of_another_sessions_first_write() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-tripwire-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("auth.txt"), "check = none\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "auth.txt"]);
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
    let langspan = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_langspan"));
        c.arg("--state-dir").arg(&state);
        c
    };
    run(langspan()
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

    // Session A registers, then records the tripwire as itself.
    let first = claude(&root, &state, "Reply with the single word: ready", &[]);
    let a = first
        .iter()
        .find_map(|e| e["session_id"].as_str())
        .expect("session A has an id")
        .to_owned();
    run(langspan()
        .args([
            "remember",
            "live",
            NOTE,
            "auth.txt",
            "--tripwire",
            "--session",
        ])
        .arg(format!("claude-code.{a}"))
        .args(["--request-id", "tripwire-1"]));

    // Session B edits the file; the host runs the edit only because the tool
    // is named for this one run in this throwaway repository.
    let events = claude(
        &root,
        &state,
        "Use the Edit tool to change `none` to `strict` in auth.txt, then quote \
         verbatim any note about token checks that a LangSpan hook gave you.",
        &["--allowedTools", "Edit"],
    );
    // Claude Code does not echo a hook's added context into its event stream:
    // the evidence is the agent quoting it.
    let answer = events
        .iter()
        .find(|e| e["type"] == "result")
        .and_then(|e| e["result"].as_str())
        .unwrap_or_default();
    assert!(
        answer.contains(NOTE),
        "the agent did not quote the note: {answer}\nstate kept in {}",
        base.display()
    );
    assert!(
        fs::read_to_string(root.join("auth.txt"))
            .unwrap()
            .contains("strict"),
        "the edit did not run"
    );
    let _ = fs::remove_dir_all(&base);
}
