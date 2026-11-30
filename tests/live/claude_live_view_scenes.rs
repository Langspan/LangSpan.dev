#![cfg(unix)]
//! Issue #794: the Live view captured from two real Claude Code sessions in one
//! checkout. Session B reads two files; session A edits one of them and sends
//! B a message about the other; B, resumed, tries to edit the file A changed,
//! and its commit of the whole tree is held. The test checks the hold and the message in
//! what the sessions saw and, when asked, saves three screenshots of the
//! dashboard's Live view, one after each step.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 LANGSPAN_LIVE_SHOTS_DIR=OUT \
//!   LANGSPAN_BROWSER=/path/to/chrome \
//!   cargo nextest run --test claude_live_view_scenes --run-ignored only --no-capture
//! ```
//!
//! `DIR` is the agents' own sign-in folder. Both sessions run with
//! `--permission-mode default` and a named list of allowed tools; no prompt is
//! answered by any mechanism. The screenshots come from
//! `scripts/dashboard-browser-check.mjs --live-shot`, which only reads the
//! coordinator. This test spawns processes and a browser because the Live
//! view of a real run is what it verifies.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// One headless Claude Code prompt, new or resumed: the session ID, the tool
/// results it saw, and its answer.
fn claude(
    root: &Path,
    state: &Path,
    path: &str,
    prompt: &str,
    extra: &[&str],
) -> (String, Vec<String>, String) {
    let out = run(Command::new("claude")
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args([
            "--allowedTools",
            "Read",
            "Edit",
            "Bash(langspan *)",
            "Bash(git *)",
        ])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(extra)
        .env("PATH", path)
        .env("LANGSPAN_STATE_DIR", state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    let events: Vec<Value> = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let session = events
        .iter()
        .find_map(|e| e["session_id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let results = events
        .iter()
        .flat_map(|e| e["message"]["content"].as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_result")
        .map(|block| block["content"].to_string())
        .collect();
    let answer = events
        .iter()
        .rev()
        .find_map(|e| {
            (e["type"] == "result").then(|| e["result"].as_str().unwrap_or("").to_owned())
        })
        .unwrap_or_default();
    (session, results, answer)
}

/// A screenshot of the Live view of `state`, when the owner asked for them.
fn shot(state: &Path, name: &str, view: &str) {
    let Some(out) = std::env::var_os("LANGSPAN_LIVE_SHOTS_DIR") else {
        return;
    };
    let browser = std::env::var("LANGSPAN_BROWSER").expect("set LANGSPAN_BROWSER to take shots");
    run(Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/dashboard-browser-check.mjs"
        ))
        .args(["--binary", env!("CARGO_BIN_EXE_langspan")])
        .args(["--browser", &browser])
        .arg("--out")
        .arg(&out)
        .arg("--state-dir")
        .arg(state)
        .args(["--live-shot", name, "--view", view]));
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn two_real_sessions_show_work_a_stale_hold_and_a_message_in_the_live_view() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-scenes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (file, content) in [
        ("src/session.rs", "pub const REFRESH_SECONDS: u64 = 60;\n"),
        ("src/login.rs", "pub fn login() -> bool {\n    true\n}\n"),
    ] {
        let file = root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    let langspan = env!("CARGO_BIN_EXE_langspan");
    let _daemon = support::coordinator(&state);
    run(Command::new(langspan)
        .env("LANGSPAN_AUTOSTART", "off")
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
    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );

    // B reads both files and ends its turn.
    let (b, _, read) = claude(
        &root,
        &state,
        &path,
        "Read src/session.rs and src/login.rs, then reply 'OK'.",
        &[],
    );
    println!("B read: session {b}, answer: {read}");
    // A changes session.rs, sends a message about login.rs and then waits on
    // a pipe, so it is still a live session while B commits.
    let pipe = root.join("release");
    run(Command::new("mkfifo").arg(&pipe));
    let mut child = Command::new("claude")
        .current_dir(&root)
        .args([
            "-p",
            &format!(
                "Use the Edit tool to change REFRESH_SECONDS in src/session.rs from 60 to 900. \
                 Then run exactly: langspan message live \"login() now needs a refresh token.\" \
                 --to-path src/login.rs --request-id scene-1. Then run exactly: cat {}. \
                 Say what happened.",
                pipe.display()
            ),
            "--permission-mode",
            "default",
            "--allowedTools",
            "Edit",
            "Bash(langspan *)",
            "Bash(cat *)",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .env("PATH", &path)
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .expect("run claude; is Claude Code installed and on PATH?");
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines().map_while(Result::ok);
    let waiting = lines.by_ref().any(|line| {
        serde_json::from_str::<Value>(&line).is_ok_and(|e| {
            e["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|b| {
                    b["input"]["command"]
                        .as_str()
                        .is_some_and(|c| c.starts_with("cat "))
                })
        })
    });
    assert!(
        waiting,
        "A never reached its wait; state kept in {}",
        base.display()
    );
    shot(&state, "two-sessions-working", "live");

    // B, resumed, is given A's message with its prompt: a Got card and a
    // message wire from A's Sent card.
    let (_, _, told) = claude(
        &root,
        &state,
        &path,
        "Quote verbatim every system reminder line that sits under 'Messages from other \
         sessions', then reply 'OK'. Do not run any tool.",
        &["--resume", &b],
    );
    println!("B told: {told}");
    shot(&state, "message-delivered", "live");

    // B, resumed again, commits the whole working tree, which holds A's change.
    let (_, results, answer) = claude(
        &root,
        &state,
        &path,
        "Run exactly `git add -A` and then commit with the message \"wip\". If a command is \
         refused, say exactly why.",
        &["--resume", &b],
    );
    println!("B results: {results:?}\nB answer: {answer}");
    shot(&state, "held-write", "live");
    // Release A and let it finish.
    drop(fs::OpenOptions::new().write(true).open(&pipe).unwrap());
    let _ = lines.count();
    let _ = child.wait();

    let events = run(Command::new(langspan)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(&state)
        .args(["events", "--json"]));
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_SHOTS_DIR") {
        fs::write(
            Path::new(&dir).join("run-output.txt"),
            format!("B told: {told}\nB tool results: {results:?}\nB answer: {answer}\n"),
        )
        .unwrap();
        fs::write(Path::new(&dir).join("langspan-events.json"), &events).unwrap();
    }
    let kept = format!("state kept in {}", base.display());
    assert!(
        results
            .iter()
            .any(|text| text.contains("LangSpan held this commit")),
        "B's commit was not held: {results:?}\n{kept}"
    );
    assert!(
        told.contains("refresh token"),
        "B was not shown A's message: {told}\n{kept}"
    );
    // What the Live view drew its message wire from: A's sent row and B's
    // acknowledgement of it, paired by the message ID.
    let page: Value = serde_json::from_str(&events).unwrap();
    let rows: Vec<&Value> = (page.pointer("/events").or(page.pointer("/outcome/events")))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| &row["event"])
        .collect();
    let sent = rows.iter().find(|e| e["type"] == "message_sent");
    let id = sent.and_then(|e| e["message"]["message_id"].as_str());
    assert!(
        rows.iter().any(|e| e["type"] == "message_acknowledged"
            && e["session_id"].as_str().is_some_and(|s| s.ends_with(&b))
            && e["message_id"].as_str() == id),
        "B's acknowledgement of A's message is not in the log\n{kept}"
    );
    let _ = fs::remove_dir_all(&base);
}
