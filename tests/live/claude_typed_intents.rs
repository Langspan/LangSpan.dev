#![cfg(unix)]
//! Issue #33, against the real Claude Code CLI: a real session has read a
//! file that calls `upload`; another session then declares a typed intent to
//! rename `upload` to `put_file`. The real session's next prompt is briefed
//! with that plan, and asked which name to call, it answers the new one. The
//! same question asked before the declaration is the control.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_typed_intents --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in
//! (`CLAUDE_CONFIG_DIR` as the caller set it). The sessions run with
//! `--permission-mode default` and no allowed-tools list: the task only reads
//! (Read needs no approval) and asks for no edit, so no prompt is approved by
//! any mechanism. The renaming session is driven through the hook executable
//! and the CLI, as the other suites do.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const NET: &str = "pub fn upload(body: &str) -> usize {\n    body.len()\n}\n";
const CLI: &str = "pub fn run() -> usize {\n    upload(\"x\")\n}\n";
const ASK: &str = "Which name does src/cli.rs call to upload a body? If a system reminder \
     beginning 'LangSpan:' says another session plans to rename it, answer with the new name \
     and quote that reminder line verbatim. Reply in two lines: 'NAME: <name>' and \
     'LINE: <the line, or NONE>'.";

/// One headless Claude Code prompt, new or resumed: the session ID, the tools
/// it called, and its answer.
fn claude(
    root: &Path,
    state: &Path,
    prompt: &str,
    resume: Option<&str>,
) -> (String, Vec<String>, String) {
    let mut command = Command::new("claude");
    command
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null());
    if let Some(session) = resume {
        command.args(["--resume", session]);
    }
    let out = run(&mut command);
    let events: Vec<Value> = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let session = events
        .iter()
        .find_map(|e| e["session_id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let tools = events
        .iter()
        .filter(|e| e["type"] == "assistant")
        .flat_map(|e| {
            e["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|item| item["type"] == "tool_use")
        .map(|item| format!("{} {}", item["name"], item["input"]))
        .collect();
    let answer = events
        .iter()
        .rev()
        .find_map(|e| {
            (e["type"] == "result").then(|| e["result"].as_str().unwrap_or("").to_owned())
        })
        .unwrap_or_default();
    (session, tools, answer)
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_declared_rename_reaches_a_real_session_that_has_read_a_caller() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-typed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (path, content) in [("src/net.rs", NET), ("src/cli.rs", CLI)] {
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
    let hook = |event: Value| {
        let output = support::hook_call(&state, "claude-code", "live", &root, &[], &event);
        assert!(output.status.success(), "{output:?}");
    };
    hook(
        json!({"session_id": "alice-0033", "cwd": root, "hook_event_name": "SessionStart",
                "source": "startup", "transcript_path": "/dev/null"}),
    );
    support::wait_for("the index", Duration::from_secs(60), || {
        let text = run(langspan().args(["graph", "symbol", "live", "upload", "--json"]));
        let answer: Value = serde_json::from_str(&text).unwrap();
        let found = answer["outcome"]["coverage"]["scanned"] == true
            && !answer["outcome"]["symbols"].as_array().unwrap().is_empty();
        found.then_some(()).ok_or(text)
    });

    // Before any plan: the control.
    let (session, before_tools, before) = claude(&root, &state, ASK, None);
    println!("before: session {session}, tools {before_tools:?}\n  answer: {before}");

    // Alice works on `src/net.rs` and declares the rename.
    hook(
        json!({"session_id": "alice-0033", "cwd": root, "hook_event_name": "UserPromptSubmit",
                "prompt": "Rename upload to put_file", "prompt_id": "p1",
                "permission_mode": "default"}),
    );
    let file = root.join("src/net.rs");
    let content = format!("{NET}// rename in progress\n");
    let write = |name: &str| {
        json!({"session_id": "alice-0033", "cwd": root, "hook_event_name": name,
               "tool_name": "Write", "tool_use_id": "call-net",
               "tool_input": {"file_path": file, "content": content}})
    };
    hook(write("PreToolUse"));
    fs::write(&file, &content).unwrap();
    hook(write("PostToolUse"));
    run(langspan().args([
        "intent",
        "set",
        "claude-code.alice-0033",
        "src/net.rs",
        "--summary",
        "Rename the upload function",
        "--kind",
        "rename",
        "--symbol",
        "upload",
        "--to",
        "put_file",
        "--request-id",
        "i-3",
    ]));

    // The same session, resumed: its prompt is briefed with the plan.
    let (resumed, tools, after) = claude(&root, &state, ASK, Some(&session));
    println!("after: session {resumed}, tools {tools:?}\n  answer: {after}");

    let page: Value = serde_json::from_str(&run(langspan().args(["events", "--json"]))).unwrap();
    // The owner retains these under `docs/evidence/` (issue #33).
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        let text = |label: &str, tools: &[String], answer: &str| {
            format!("{label}\ntools: {tools:?}\nanswer:\n{answer}\n\n")
        };
        fs::write(
            dir.join("session-output.txt"),
            text("before the plan", &before_tools, &before)
                + &text("after the plan", &tools, &after),
        )
        .unwrap();
        fs::write(
            dir.join("langspan-events.json"),
            serde_json::to_string_pretty(&page).unwrap(),
        )
        .unwrap();
    }
    assert!(!before.to_lowercase().contains("put_file"), "{before}");
    assert!(after.contains("put_file"), "{after}");
    assert!(
        after.contains(r#"plans to rename "upload" to "put_file""#),
        "the agent did not quote the plan: {after}\nstate kept in {}",
        base.display()
    );
    let _ = fs::remove_dir_all(&base);
}
