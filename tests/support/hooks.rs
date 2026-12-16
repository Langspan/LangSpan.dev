#![allow(dead_code)]

use std::io::Write;

/// Runs one `langspan hook VENDOR --state-dir STATE --workspace WORKSPACE
/// --root ROOT EXTRA` with autostart off, a 4 s budget unless EXTRA sets
/// one, and `event` as JSON on stdin, and returns its exit status, stdout
/// and stderr.
pub fn hook_call(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
    event: &serde_json::Value,
) -> std::process::Output {
    hook_output(
        &mut hook_command(state_dir, vendor, workspace, root, extra),
        event,
    )
}

const CLEAR_TEST_HOST_ANCESTOR: &str = "";

/// The command [`hook_call`] runs, for a test that changes its environment
/// before [`hook_output`] runs it.
pub fn hook_command(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
) -> std::process::Command {
    let max_budget_ms = langspan::hook::MAX_BUDGET.as_millis().to_string();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_HOST_PID", CLEAR_TEST_HOST_ANCESTOR)
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .env_remove("LANGSPAN_HEADLESS")
        .args(["hook", vendor, "--state-dir"])
        .arg(state_dir)
        .args(["--workspace", workspace, "--root"])
        .arg(root)
        .args(extra);
    if !extra.contains(&"--budget-ms") {
        command.args(["--budget-ms", &max_budget_ms]);
    }
    command
}

/// Runs a hook `command` with `event` as JSON on stdin and returns its exit
/// status, stdout and stderr.
pub fn hook_output(
    command: &mut std::process::Command,
    event: &serde_json::Value,
) -> std::process::Output {
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
