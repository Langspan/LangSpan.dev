#![cfg(unix)]
//! Issue #36, against the real Claude Code CLI: the agent calls
//! `langspan_refactor` to rename a definition across two files, a dry run
//! and then an apply as its own LangSpan session. The files change, the
//! journal holds the write as that session's, and a peer that read the
//! caller is told of the rename at its next prompt.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_refactor --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. LangSpan's project hooks come
//! from `langspan hooks install claude-code` in a throwaway repository, so
//! the session is told its LangSpan session ID; the MCP server comes from a
//! `--mcp-config` file for this run. Only `mcp__langspan__langspan_refactor`
//! is named in `--allowedTools`; no mode that skips prompts is used. The
//! peer is the real hook executable called with recorded Claude Code event
//! shapes, not a second model.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

#[path = "../support/mod.rs"]
mod support;

use support::git;

const NET: &str = "pub fn upload(path: &str) -> usize {\n    path.len()\n}\n";
const CLI: &str =
    "mod net;\n\nfn main() {\n    // upload the file\n    net::upload(\"upload\");\n}\n";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The real hook executable, for the peer `bob`: its reply's context.
fn bob(state: &Path, root: &Path, event: Value) -> Option<String> {
    let mut event = event;
    event["session_id"] = json!("bob");
    event["cwd"] = json!(root);
    let output = support::hook_call(state, "claude-code", "live", root, &[], &event);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).ok()?;
    reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .map(str::to_owned)
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn the_agent_renames_through_langspan_refactor_and_a_peer_is_told() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-refactor-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.join("src/net.rs"), NET).unwrap();
    fs::write(root.join("src/cli.rs"), CLI).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "init"]);
    let _daemon = support::coordinator(&state);
    let langspan = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_langspan"));
        c.env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state);
        c
    };
    run(langspan()
        .args(["workspace", "add", "live"])
        .arg(&root)
        .args(["--request-id", "ws"]));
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
    support::wait_for("the index", Duration::from_secs(60), || {
        let answer: Value = serde_json::from_str(&run(
            langspan().args(["graph", "symbol", "live", "upload", "--json"])
        ))
        .unwrap();
        let coverage = &answer["outcome"]["coverage"];
        (coverage["current_files"] == 2 && coverage["indexable_files"] == 2)
            .then_some(())
            .ok_or_else(|| format!("not yet: {coverage}"))
    });
    // Bob works on the caller: he read it before the rename.
    let read = json!({
        "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_use_id": "b0",
        "tool_input": {"file_path": root.join("src/cli.rs")},
    });
    bob(&state, &root, read);

    let servers = json!({"mcpServers": {"langspan": {
        "command": env!("CARGO_BIN_EXE_langspan"),
        "args": ["mcp", "--state-dir", state],
        "env": {"LANGSPAN_AUTOSTART": "off"},
    }}});
    let servers_file = base.join("mcp.json");
    fs::write(&servers_file, servers.to_string()).unwrap();
    let out = run(Command::new("claude")
        .current_dir(&root)
        .args([
            "-p",
            "Rename the function upload to put_file in this project with the \
             langspan_refactor tool only, in workspace live. First call it with \
             operation rename, symbol upload, to put_file and request_id dry-1, \
             which changes nothing. Then call it again with the same fields, \
             request_id apply-1, apply true, and session_id set to your LangSpan \
             session ID, which this session's context gives. Edit no file any \
             other way. Then reply with the applied field of the second result.",
            "--permission-mode",
            "default",
            "--strict-mcp-config",
            "--mcp-config",
        ])
        .arg(&servers_file)
        .args(["--allowedTools", "mcp__langspan__langspan_refactor"])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    let events: Vec<Value> = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let host = events
        .iter()
        .find_map(|event| event["session_id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let session = format!("claude-code.{host}");
    let calls: Vec<&Value> = events
        .iter()
        .flat_map(|event| event["message"]["content"].as_array().into_iter().flatten())
        .filter(|item| {
            item["type"] == "tool_use" && item["name"] == "mcp__langspan__langspan_refactor"
        })
        .map(|item| &item["input"])
        .collect();
    for call in &calls {
        println!("tool call: {call}");
    }
    let answer = events
        .iter()
        .find(|event| event["type"] == "result")
        .and_then(|event| event["result"].as_str())
        .unwrap_or_default();
    println!("agent answer: {answer}");
    println!("session: {session}");
    assert!(
        calls.iter().any(|call| call["apply"] != true)
            && calls
                .iter()
                .any(|call| call["apply"] == true && call["session_id"] == session.as_str()),
        "the agent did not make a dry run and an apply as {session}: {calls:?}\nstate kept in {}",
        base.display()
    );
    assert_eq!(
        fs::read_to_string(root.join("src/net.rs")).unwrap(),
        NET.replace("upload", "put_file")
    );
    assert_eq!(
        fs::read_to_string(root.join("src/cli.rs")).unwrap(),
        CLI.replace("net::upload", "net::put_file"),
        "the comment and the string keep the old name"
    );
    let journaled: Vec<String> = langspan::ownership::journal::entries(&state, &root)
        .into_iter()
        .filter(|entry| entry.session_id == session)
        .map(|entry| entry.path)
        .collect();
    println!("journaled as {session}: {journaled:?}");
    for path in ["src/net.rs", "src/cli.rs"] {
        assert!(journaled.contains(&path.to_owned()), "{journaled:?}");
    }
    let told = support::wait_for("bob to be told", Duration::from_secs(60), || {
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "carry on"});
        bob(&state, &root, prompt)
            .filter(|context| context.contains("Interface change"))
            .ok_or_else(|| "not yet".into())
    });
    println!("bob's next prompt context:\n{told}");
    assert!(
        told.contains(r#""upload" was renamed to "put_file""#),
        "{told}"
    );
    assert!(told.contains(&session), "{told}");
    let _ = fs::remove_dir_all(&base);
}
