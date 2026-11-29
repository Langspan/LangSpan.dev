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
//! `--permission-mode default`; the readers have no allowed-tools list (Read
//! needs no approval), and the renaming session's list names the one
//! `langspan` command it runs, so no prompt is approved by any mechanism.
//! Both sessions are real Claude Code sessions.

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
const READ: &str =
    "Use the Read tool on src/cli.rs and reply 'NAME: <the name it calls to upload a body>'.";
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
    extra: &[&str],
) -> (String, Vec<String>, String) {
    parse(&run(&mut claude_command(root, state, prompt, extra)))
}

fn claude_command(root: &Path, state: &Path, prompt: &str, extra: &[&str]) -> Command {
    let mut command = Command::new("claude");
    command
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null());
    command.args(extra);
    command
}

fn parse(out: &str) -> (String, Vec<String>, String) {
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
    // A session that starts the workspace's index and does no work.
    hook(
        json!({"session_id": "starter-0033", "cwd": root, "hook_event_name": "SessionStart",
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
    let (session, before_tools, before) = claude(&root, &state, READ, &[]);
    println!("before: session {session}, tools {before_tools:?}\n  answer: {before}");

    // Alice is a second real session, started with a known ID: she declares
    // the rename with the one command her allowed-tools list names.
    let alice = "00000033-0000-4000-8000-000000000033";
    let command = format!(
        "{} --state-dir {} intent set claude-code.{alice} src/net.rs --summary \"Rename the upload function\" \
         --kind rename --symbol upload --to put_file --request-id i-3",
        env!("CARGO_BIN_EXE_langspan"),
        state.display()
    );
    // She keeps running (a 90 s `sleep`) while the other session is asked, as
    // a session that has ended is no longer a peer.
    let allowed = format!("Bash({} --state-dir:*)", env!("CARGO_BIN_EXE_langspan"));
    let mut alice_run = claude_command(
        &root,
        &state,
        &format!(
            "Run exactly this command with the Bash tool, once: {command}\n\
             Then run `sleep 90` with the Bash tool and wait for it. Then reply DONE."
        ),
        &[
            "--session-id",
            alice,
            "--allowedTools",
            &allowed,
            "Bash(sleep 90)",
        ],
    )
    .stdout(std::process::Stdio::piped())
    .spawn()
    .unwrap();
    support::wait_for("the declared intent", Duration::from_secs(120), || {
        let page: Value = serde_json::from_str(&run(
            langspan().args(["events", "--limit", "1000", "--json"])
        ))
        .unwrap();
        page["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| {
                e["event"]["type"] == "intent_set"
                    && e["event"]["intent"]["parts"][0]["to"] == "put_file"
            })
            .then_some(())
            .ok_or(page.to_string())
    });

    // The first session, resumed: its prompt is briefed with the plan.
    let (resumed, tools, after) = claude(&root, &state, ASK, &["--resume", &session]);
    println!("after: session {resumed}, tools {tools:?}\n  answer: {after}");
    let _ = alice_run.kill();
    let output = alice_run.wait_with_output().unwrap();
    let (_, alice_tools, alice_answer) = parse(&String::from_utf8_lossy(&output.stdout));
    println!("alice: tools {alice_tools:?}\n  answer: {alice_answer}");
    assert!(
        alice_tools.iter().any(|tool| tool.contains("intent set")),
        "alice did not declare: {alice_tools:?}"
    );

    let page: Value = serde_json::from_str(&run(langspan().args(["events", "--json"]))).unwrap();
    // The owner retains these under `docs/evidence/` (issue #33).
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        let text = |label: &str, tools: &[String], answer: &str| {
            format!("{label}\ntools: {tools:?}\nanswer:\n{answer}\n\n")
        };
        fs::write(
            dir.join("session-output.txt"),
            text("session B, before the plan", &before_tools, &before)
                + &text("session A declares the rename", &alice_tools, &alice_answer)
                + &text("session B, after the plan", &tools, &after),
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
