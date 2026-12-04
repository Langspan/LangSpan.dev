#![cfg(unix)]
//! `langspan_doctor` (roadmap I10, ADR 0025) over the real MCP stdio server
//! and a real daemon, with a temporary home. The process, the socket and the
//! files of a home are what is verified, so these are process tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use langspan::mcp::TOOL_NAMES;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(300);

const DEADLINE: Duration = Duration::from_secs(30);
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A temporary home with a state directory in it; removed on drop.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        // A short name: under macOS's long temporary folder the state
        // directory's `daemon.sock` must still fit in a socket address.
        let path = std::env::temp_dir().join(format!(
            "ls-mcpd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(path.join(".claude")).expect("create home");
        let home = Self(path);
        // The owner's own command installs the hooks; then the Stop hook is
        // taken out, as an install from an earlier version would lack it.
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        isolate(&mut command, &home);
        let installed = command
            .args(["install", "--hosts", "claude-code", "--apply", "--home"])
            .arg(&home.0)
            .arg("--state-dir")
            .arg(home.state())
            .output()
            .expect("run install");
        assert!(installed.status.success(), "{installed:?}");
        let settings = home.0.join(".claude/settings.json");
        let mut config: Value =
            serde_json::from_slice(&fs::read(&settings).expect("read config")).expect("json");
        config["hooks"]
            .as_object_mut()
            .expect("hooks")
            .remove("Stop");
        fs::write(&settings, config.to_string()).expect("write config");
        home
    }
    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {}: {error}", self.0.display());
        }
    }
}

/// The environment that makes a `langspan` child read only `home`.
fn isolate(command: &mut Command, home: &Home) {
    command
        .env("HOME", &home.0)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("GEMINI_CLI_HOME")
        .env_remove("LANGSPAN_STATE_DIR")
        .env_remove("XDG_STATE_HOME");
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill() {
            eprintln!("doctor test daemon termination failed: {error}");
        }
        if let Err(error) = self.0.wait() {
            eprintln!("doctor test daemon reap failed: {error}");
        }
    }
}

async fn start_daemon(home: &Home) -> Daemon {
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    isolate(&mut command, home);
    let child = command
        .arg("daemon")
        .arg("--state-dir")
        .arg(home.state())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start real daemon");
    let daemon = Daemon(child);
    let deadline = Instant::now() + START_HANG;
    while !home.state().join("daemon.sock").exists() {
        assert!(Instant::now() < deadline, "daemon startup timed out");
        sleep(Duration::from_millis(10)).await;
    }
    daemon
}

/// Every file under `dir` with its bytes, for a before and after.
fn digest(dir: &Path, skip: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        if next == skip {
            continue;
        }
        for entry in fs::read_dir(&next).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

/// The CLI's `doctor --json` in the same home, as the baseline.
fn cli_doctor(home: &Home) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    isolate(&mut command, home);
    let output = command
        .args(["doctor", "--json", "--state-dir"])
        .arg(home.state())
        .output()
        .expect("run doctor");
    serde_json::from_slice(&output.stdout).expect("doctor --json")
}

#[tokio::test]
async fn doctor_matches_the_cli_and_writes_nothing() {
    let home = Home::new();
    let _daemon = start_daemon(&home).await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("HOME", &home.0)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("GEMINI_CLI_HOME")
        .env_remove("LANGSPAN_STATE_DIR")
        .env_remove("XDG_STATE_HOME")
        .arg("mcp")
        .arg("--state-dir")
        .arg(home.state());
    let client = timeout(
        DEADLINE,
        ().serve(TokioChildProcess::new(command).expect("spawn MCP")),
    )
    .await
    .expect("initialize timed out")
    .expect("initialize failed");

    // No tool that writes host configuration, hooks or remote settings.
    let tools = client.list_all_tools().await.expect("list tools");
    for tool in &tools {
        let name = tool.name.as_ref();
        assert!(
            !name.contains("install") && !name.contains("uninstall") && !name.contains("enable"),
            "a tool that could change host configuration: {name}"
        );
    }
    assert!(TOOL_NAMES.contains(&"langspan_doctor"));
    let doctor = tools
        .iter()
        .find(|tool| tool.name == "langspan_doctor")
        .expect("langspan_doctor is listed");
    assert_eq!(
        doctor.annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true)
    );

    let before = digest(&home.0, &home.state());
    // The coordinator records events in the background after it starts,
    // such as the hosts its first check finds without hooks, and the
    // doctor counts the event log. So the CLI's answer is taken before and
    // after the MCP call, and compared only when the two agree: the state
    // the MCP doctor read did not change between them.
    let started = Instant::now();
    let (value, expected) = loop {
        let expected = cli_doctor(&home);
        let call = CallToolRequestParams::new("langspan_doctor")
            .with_arguments(json!({}).as_object().expect("object").clone());
        let result = timeout(DEADLINE, client.call_tool(call))
            .await
            .expect("call timed out")
            .expect("call failed");
        let value = result.structured_content.expect("structured result");
        let after = cli_doctor(&home);
        if after == expected {
            break (value, expected);
        }
        assert!(
            started.elapsed() < DEADLINE,
            "the coordinator's state kept changing around the MCP doctor: {expected} then {after}"
        );
    };

    assert_eq!(value["problems"], expected["problems"], "{value}");
    assert_eq!(value["findings"], expected["findings"], "{value}");
    assert_eq!(
        value["exit_code"],
        json!(u8::from(expected["problems"] != json!(0)))
    );
    // The missing hook is reported, with the command the person runs.
    assert!(
        value["findings"].to_string().contains("not for Stop"),
        "the missing Stop hook is not reported: {value}"
    );
    assert_eq!(value["exit_code"], 1);
    assert_eq!(
        before,
        digest(&home.0, &home.state()),
        "the host configuration changed"
    );
    client.cancel().await.expect("close MCP");
}
