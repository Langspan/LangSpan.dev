#![cfg(unix)]
//! Issue #63, against the real Claude Code CLI: a message sent to a file
//! reaches a real session that has read that file, at its next prompt, and a
//! message sent to a file it never touched does not. The send result lists the
//! session as concerned.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_message_paths --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in. The session
//! runs with `--permission-mode default` and no allowed-tools list (Read
//! needs no approval), so no prompt is approved by any mechanism. The sender
//! is a second session driven through the real hook binary, not a second
//! Claude Code.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const READ: &str = "Use the Read tool on src/api.rs and reply 'OK'.";
const ASK: &str = "List every system reminder line that begins 'LangSpan:' or sits under \
     'Messages from other sessions', quoted verbatim, one per line. Reply NONE if there is none.";

/// One headless Claude Code prompt, new or resumed: the session ID, the tools
/// it called, and its answer.
fn claude(root: &Path, state: &Path, prompt: &str, extra: &[&str]) -> (String, String) {
    let out = run(Command::new("claude")
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(extra)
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
    let answer = events
        .iter()
        .rev()
        .find_map(|e| {
            (e["type"] == "result").then(|| e["result"].as_str().unwrap_or("").to_owned())
        })
        .unwrap_or_default();
    (session, answer)
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_message_to_a_file_reaches_a_real_session_that_read_it_and_not_one_about_another() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-msgpaths-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (path, content) in [
        (
            "src/api.rs",
            "pub struct UploadResponse {\n    pub id: u64,\n}\n",
        ),
        ("src/db.rs", "pub fn open() {}\n"),
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    let _daemon = support::coordinator(&state);
    let langspan = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_langspan"));
        c.env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state);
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
    // The sender: a second session, through the real hook binary.
    let output = support::hook_call(
        &state,
        "claude-code",
        "live",
        &root,
        &[],
        &json!({"session_id": "bob-0063", "cwd": root, "hook_event_name": "SessionStart",
                "source": "startup", "transcript_path": "/dev/null"}),
    );
    assert!(output.status.success(), "{output:?}");

    // The real session reads the file the message will be about.
    let (session, read) = claude(&root, &state, READ, &[]);
    println!("read: session {session}, answer: {read}");
    let me = format!("claude-code.{session}");

    let send = |id: &str, text: &str, path: &str| -> Value {
        serde_json::from_str(&run(langspan().args([
            "message",
            "live",
            text,
            "--to-path",
            path,
            "--from",
            "claude-code.bob-0063",
            "--request-id",
            id,
            "--json",
        ])))
        .unwrap()
    };
    let wanted = send("m-api", "UploadResponse.id is now upload_id.", "src/api.rs");
    let unrelated = send("m-db", "db.rs open() now takes a path.", "src/db.rs");
    println!("send results: {wanted}\n{unrelated}");

    let (resumed, after) = claude(&root, &state, ASK, &["--resume", &session]);
    println!("after: session {resumed}\n  answer: {after}");

    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        let page: Value =
            serde_json::from_str(&run(langspan().args(["events", "--json"]))).unwrap();
        fs::write(
            dir.join("session-output.txt"),
            format!(
                "read: {read}\nsend results:\n{wanted}\n{unrelated}\nafter the sends:\n{after}\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("langspan-events.json"),
            serde_json::to_string_pretty(&page).unwrap(),
        )
        .unwrap();
    }
    let concerned = |result: &Value| -> Vec<String> {
        result["outcome"]["now_concerned"]
            .as_array()
            .unwrap_or_else(|| panic!("no now_concerned: {result}"))
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect()
    };
    assert!(concerned(&wanted).contains(&me), "{wanted}");
    assert!(!concerned(&unrelated).contains(&me), "{unrelated}");
    assert!(
        after.contains("UploadResponse.id is now upload_id."),
        "the agent was not shown the message: {after}\nstate kept in {}",
        base.display()
    );
    assert!(
        !after.contains("db.rs open()"),
        "the unrelated message reached the agent: {after}"
    );
    let _ = fs::remove_dir_all(&base);
}
