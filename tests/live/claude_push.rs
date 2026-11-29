#![cfg(unix)]
//! Issue #21 (ADR 0048), against the real Claude Code CLI: a message sent
//! with `--now` reaches an idle interactive session through LangSpan's
//! channel, with no tool call in between, and the agent quotes it.
//!
//! The owner runs it, in a terminal, and answers Claude Code's startup
//! prompts (folder trust and the warning about development channels)
//! themselves; the driver answers no prompt. It calls a real model and is
//! never part of the fast suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_push --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in. The session
//! runs with `--permission-mode default` and may use no tool.

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[path = "../support/mod.rs"]
mod support;

use support::{git, wait_until};

const TEXT: &str = "Stop editing src/schema.rs; the migration is changing.";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it in a terminal"]
fn a_message_sent_now_reaches_an_idle_claude_code_session_through_its_channel() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-push-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/schema.rs"),
        "pub struct Upload { pub id: u64 }\n",
    )
    .unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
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
    // The server as `install --accept-push on` writes it, given to this
    // session only.
    let server = serde_json::json!({"mcpServers": {"langspan": {
        "type": "stdio", "command": env!("CARGO_BIN_EXE_langspan"),
        "args": ["mcp", "--state-dir", state, "--accept-push", "on"],
    }}});
    let config = base.join("mcp.json");
    fs::write(&config, server.to_string()).unwrap();

    let ready = base.join("ready");
    let session = Command::new("python3")
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/live/pty_claude_push.py"))
        .arg(&root)
        .arg(&ready)
        .arg("ENDOFRUN")
        .arg(
            "Write READY and TOWAIT joined, then end your turn and use no tool. When a \
             <channel source=\"langspan\"> event reaches you, quote its message text \
             verbatim, then on a new line write END and OFRUN joined.",
        )
        .args(["--permission-mode", "default", "--mcp-config"])
        .arg(&config)
        .args(["--dangerously-load-development-channels", "server:langspan"])
        .env("LANGSPAN_STATE_DIR", &state)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until("the session to be ready", Duration::from_secs(330), || {
        ready.exists()
    });
    let status: Value = serde_json::from_str(&run(langspan().args(["status", "--json"]))).unwrap();
    let recipient = status["outcome"]["state"]["sessions"]
        .as_object()
        .unwrap()
        .keys()
        .find(|id| id.starts_with("claude-code."))
        .expect("the session registered")
        .clone();

    let start = Instant::now();
    let sent = run(langspan().args([
        "message",
        "live",
        TEXT,
        "src/schema.rs",
        "--to",
        &recipient,
        "--now",
        "--request-id",
        "push-1",
        "--json",
    ]));
    let waited = start.elapsed();
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["outcome"]["pushed"], true, "{sent}");
    assert!(
        waited < Duration::from_secs(2),
        "the sender waited {waited:?}"
    );

    let output = session.wait_with_output().unwrap();
    let answer = String::from_utf8(output.stdout).unwrap();
    let squeezed: String = answer.split_whitespace().collect();
    let quoted: String = TEXT.split_whitespace().collect();
    assert!(
        squeezed.matches(quoted.as_str()).count() >= 2,
        "the agent did not quote the pushed message: {answer}\nstate kept in {}",
        base.display()
    );
    let events = run(langspan().args(["events", "--limit", "1000", "--json"]));
    let events: Value = serde_json::from_str(&events).unwrap();
    let pushed = events["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["event"]["type"] == "message_acknowledged" && e["event"]["via"] == "push")
        .count();
    assert_eq!(pushed, 1, "{events:#}\nstate kept in {}", base.display());
    // The owner retains these under `docs/evidence/` (issue #21).
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        fs::write(dir.join("session-output.txt"), &answer).unwrap();
        fs::write(
            dir.join("sent.json"),
            serde_json::to_string_pretty(&sent).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("langspan-events.json"),
            serde_json::to_string_pretty(&events).unwrap(),
        )
        .unwrap();
    }
    let _ = fs::remove_dir_all(&base);
}
