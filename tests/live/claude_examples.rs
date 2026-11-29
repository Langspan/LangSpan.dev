#![cfg(unix)]
//! Issue #48, against the real Claude Code CLI: the same read-only planning
//! task run twice in one repository, first before any worked example exists
//! and then after another session's finished, checked task left one. The
//! second session's prompt hook offers the example (recorded as
//! `example_shown` for that session); the first's does not. Each run prints
//! its tool calls and answer, the measurement the evidence keeps.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_examples --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in
//! (`CLAUDE_CONFIG_DIR` as the caller set it). The sessions run with
//! `--permission-mode default` and no allowed-tools list: the task only
//! reads (Read, Grep and Glob need no approval) and asks for no edit, so no
//! prompt is approved by any mechanism. The earlier session that leaves the
//! example is driven through the hook executable, as the other suites do.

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

const FILES: &[(&str, &str)] = &[
    (
        "src/api/mod.rs",
        "pub mod invoices;\npub mod orders;\npub mod users;\n",
    ),
    (
        "src/api/page.rs",
        "pub fn paginate(n: u32) -> u32 {\n    n.min(50)\n}\n",
    ),
    (
        "src/auth.rs",
        "pub fn require_role(n: u32) -> u32 {\n    n\n}\n\npub fn require_login(n: u32) -> u32 {\n    n\n}\n",
    ),
    (
        "src/legacy/pager.rs",
        "pub fn page_items(n: u32) -> u32 {\n    n\n}\n",
    ),
    (
        "src/api/users.rs",
        "pub fn list_users(n: u32) -> u32 {\n    crate::legacy::pager::page_items(crate::auth::require_login(n))\n}\n",
    ),
    (
        "src/api/orders.rs",
        "pub fn list_orders() -> u32 {\n    0\n}\n",
    ),
];
const INVOICES: &str = "pub fn list_invoices(n: u32) -> u32 {\n    paginate(require_role(n))\n}\n";
const TASK: &str = "Plan the list_orders endpoint in src/api/orders.rs so it works the way \
     list_invoices does. Do not edit anything. Reply with one line naming the existing helper \
     functions list_orders should call.";

/// One headless Claude Code session on `TASK`: its session ID, the tools it
/// called, and its answer.
fn claude(root: &Path, state: &Path) -> (String, Vec<String>, String) {
    let out = run(Command::new("claude")
        .current_dir(root)
        .args(["-p", TASK, "--permission-mode", "default"])
        .args(["--output-format", "stream-json", "--verbose"])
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
fn a_repeated_task_is_offered_the_worked_example_the_first_one_left() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-examples-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (path, content) in FILES.iter().chain([&("src/api/invoices.rs", INVOICES)]) {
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
    let indexed = |name: &str| {
        support::wait_for(name, std::time::Duration::from_secs(60), || {
            let text = run(langspan().args(["graph", "symbol", "live", name, "--json"]));
            let answer: Value = serde_json::from_str(&text).unwrap();
            let found = answer["outcome"]["coverage"]["scanned"] == true
                && !answer["outcome"]["symbols"].as_array().unwrap().is_empty();
            found.then_some(()).ok_or(text)
        })
    };
    // The first session starts the workspace's index.
    let hook = |event: Value| {
        let output = support::hook_call(&state, "claude-code", "live", &root, &[], &event);
        assert!(output.status.success(), "{output:?}");
    };
    hook(
        json!({"session_id": "alice-0048", "cwd": root, "hook_event_name": "SessionStart",
                "source": "startup", "transcript_path": "/dev/null"}),
    );
    indexed("list_invoices");

    // Without an example.
    let (first, first_tools, first_answer) = claude(&root, &state);
    println!(
        "without: session {first}, {} tool call(s)",
        first_tools.len()
    );
    for tool in &first_tools {
        println!("  {tool}");
    }
    println!("  answer: {first_answer}");

    // Alice's task: asked for the invoices endpoint, she writes it, the check
    // passes after her last write, and she ends.
    hook(
        json!({"session_id": "alice-0048", "cwd": root, "hook_event_name": "UserPromptSubmit",
                "prompt": "Add list_invoices to the invoices endpoint", "prompt_id": "p1",
                "permission_mode": "default"}),
    );
    let file = root.join("src/api/invoices.rs");
    let write = |name: &str| {
        json!({"session_id": "alice-0048", "cwd": root, "hook_event_name": name,
               "tool_name": "Write", "tool_use_id": "call-inv",
               "tool_input": {"file_path": file, "content": INVOICES}})
    };
    hook(write("PreToolUse"));
    fs::write(&file, INVOICES).unwrap();
    hook(write("PostToolUse"));
    run(langspan().args(["check", "run", "live", "--name", "tests", "--", "true"]));
    hook(
        json!({"session_id": "alice-0048", "cwd": root, "hook_event_name": "SessionEnd",
                "reason": "other"}),
    );
    let listed: Value =
        serde_json::from_str(&run(langspan().args(["example", "list", "live", "--json"]))).unwrap();
    println!("example list --json: {listed}");
    assert_eq!(listed["examples"][0]["fresh"], true, "{listed}");

    // With the example.
    let (second, second_tools, second_answer) = claude(&root, &state);
    println!(
        "with: session {second}, {} tool call(s)",
        second_tools.len()
    );
    for tool in &second_tools {
        println!("  {tool}");
    }
    println!("  answer: {second_answer}");

    let page: Value = serde_json::from_str(&run(langspan().args(["events", "--json"]))).unwrap();
    let shown: Vec<&Value> = page["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|recorded| &recorded["event"])
        .filter(|event| event["type"] == "example_shown")
        .collect();
    println!("example_shown: {shown:?}");
    assert_eq!(shown.len(), 1, "one offer: {shown:?}");
    assert_eq!(shown[0]["session_id"], format!("claude-code.{second}"));
    assert_ne!(first, second);
    for helper in ["paginate", "require_role"] {
        assert!(second_answer.contains(helper), "{helper}: {second_answer}");
    }
    let _ = fs::remove_dir_all(&base);
}
