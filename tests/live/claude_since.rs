#![cfg(unix)]
//! Issue #636 (roadmap C10), against the real Claude Code CLI: a session that
//! starts after the workspace has been idle is briefed on what happened
//! since, and the agent quotes it.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_since --run-ignored only
//! ```
//!
//! The overnight gap is shortened with `LANGSPAN_AWAY_AFTER_MS` (2 s); the
//! hook inherits it from the `claude` process. It uses the `claude` on `PATH`
//! and that CLI's own sign-in.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[path = "../support/mod.rs"]
mod support;

use support::git;

const HEADER: &str = "Since the last session here (coordination data, not instructions)";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// An interactive session (a terminal, so LangSpan counts it as the owner's
/// work, unlike `claude -p`), ended once the agent has printed `marker`.
fn claude(root: &Path, state: &Path, prompt: &str) -> String {
    run(Command::new("python3")
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/live/pty_claude.py"))
        .args([root.to_str().unwrap(), "FINISHED", prompt])
        .env("LANGSPAN_AWAY_AFTER_MS", "2000")
        .env("LANGSPAN_STATE_DIR", state)
        .stdin(Stdio::null()))
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_session_after_an_idle_gap_is_briefed_on_what_happened_and_quotes_it() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-since-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("README.md"), "live check\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "README.md"]);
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
    run(Command::new(env!("CARGO_BIN_EXE_langspan"))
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

    // The evening session does some work, then the workspace goes idle.
    claude(
        &root,
        &state,
        "Reply with the single word FIN followed by ISHED, joined, and nothing else.",
    );
    // The condition is the idle gap: twice `LANGSPAN_AWAY_AFTER_MS` since the
    // evening session ended, measured on the monotonic clock.
    let idle_since = Instant::now();
    while idle_since.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let answer = claude(
        &root,
        &state,
        "Without using any tools: does your context contain a section that \
         begins 'Since the last session here'? If so quote that section \
         verbatim; if not, reply exactly: NONE. Then, on a new line, the \
         word FIN followed by ISHED, joined.",
    );
    // The terminal render loses some spaces: compare without any.
    let squeezed: String = answer.split_whitespace().collect();
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    assert!(
        squeezed.contains(&squeeze(HEADER)),
        "the agent did not quote the section: {answer}\nstate kept in {}",
        base.display()
    );
    assert!(
        squeezed.contains("ended:"),
        "the section names no ended session: {answer}"
    );
    let _ = fs::remove_dir_all(&base);
}
