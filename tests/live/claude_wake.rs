#![cfg(unix)]
//! Issue #22 (ADR 0049), against the real Claude Code CLI: with wake on, an
//! owner message nobody takes wakes `claude -p` headless in a Git worktree of
//! its own; the woken session takes the message in its start briefing, its
//! final reply comes back as the wake's answer, and the next session in the
//! repository is briefed on it.
//!
//! It calls a real model and is never part of the fast suite. The owner runs
//! it with the agents' own sign-in folder, never their own:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=/path/to/agents/claude LANGSPAN_LIVE_CLAUDE=1 \
//!   cargo nextest run --test claude_wake --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH`. Nothing approves a prompt: the
//! coordinator passes no permission, trust or bypass flag, so the woken
//! session can do only what that folder's settings allow unattended. The
//! hook is installed in the main checkout's local settings, which Claude
//! Code also runs for a session in a linked worktree (ADR 0003). The
//! coordinator runs with `LANGSPAN_TEST_WAKE_SECOND_MS=100`, so the 60-second
//! wait is 6 s and the 1,800-second budget 3 minutes.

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

const TEXT: &str = "Read README.md and reply with only the word on its first line.";
const WORD: &str = "marigold";

fn langspan(state: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn events(state: &Path) -> Vec<Value> {
    let page = langspan(state, &["events", "--limit", "1000"]);
    page["outcome"]["events"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn event<'a>(all: &'a [Value], kind: &str) -> Option<&'a Value> {
    all.iter().find(|e| e["event"]["type"] == kind)
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn an_untaken_owner_message_wakes_real_claude_code_headless_and_its_answer_comes_back() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    assert!(
        std::env::var_os("CLAUDE_CONFIG_DIR").is_some(),
        "set CLAUDE_CONFIG_DIR to the agents' own sign-in folder"
    );
    let base = std::path::PathBuf::from(format!("/tmp/ls-live-wake-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("state")).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(base.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("README.md"),
        format!("{WORD}\n\nA live check of wake.\n"),
    )
    .unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-qm", "init"]);
    let install = Command::new(env!("CARGO_BIN_EXE_langspan"))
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
        .arg("--apply")
        .output()
        .unwrap();
    assert!(install.status.success(), "{install:?}");
    assert!(
        root.join(".claude/settings.local.json").is_file(),
        "{install:?}"
    );
    support::owner_grants(&state, true);
    let log = base.join("daemon.log");
    let mut daemon = support::Owned::spawn(
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_WAKE_SECOND_MS", "100")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .env_remove("CLAUDECODE")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(&state))
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap()),
    );
    support::daemon_ready(&state);
    let root_text = root.to_str().unwrap();
    langspan(
        &state,
        &["workspace", "add", "live", root_text, "--request-id", "w-1"],
    );
    let enabled = langspan(
        &state,
        &[
            "wake",
            "enable",
            "live",
            "--host",
            "claude-code",
            "--after-s",
            "60",
            "--request-id",
            "e-1",
        ],
    );
    assert_eq!(enabled["outcome"]["type"], "wake", "{enabled}");
    let started_at = Instant::now();
    langspan(
        &state,
        &["message", "live", TEXT, "README.md", "--request-id", "m-1"],
    );

    let mut all = Vec::new();
    wait_until("the wake to end", Duration::from_secs(300), || {
        all = events(&state);
        all.iter().any(|e| {
            matches!(
                e["event"]["type"].as_str(),
                Some("wake_finished" | "wake_failed")
            )
        })
    });
    let took = started_at.elapsed();
    daemon.stop();
    for e in &all {
        let kind = e["event"]["type"].as_str().unwrap_or("");
        if kind.starts_with("wake_") || kind.starts_with("message_") {
            println!("{}", serde_json::to_string(&e["event"]).unwrap());
        }
    }
    println!("message to wake end: {} s", took.as_secs());

    let started = event(&all, "wake_started").expect("a wake started");
    let wake_id = started["event"]["run"]["wake_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let bound = event(&all, "wake_bound").expect("the woken session named its wake");
    let session = bound["event"]["session_id"].as_str().unwrap().to_owned();
    assert!(
        all.iter()
            .any(|e| e["event"]["type"] == "message_acknowledged"
                && e["event"]["message_id"] == "m-1"
                && e["event"]["session_id"] == session.as_str()),
        "the woken session took the message in its start briefing"
    );
    let finished = event(&all, "wake_finished").expect("the wake finished");
    assert_eq!(
        finished["event"]["ended"]["step"]["result"], "exited",
        "{finished}"
    );
    let answer = event(&all, "wake_answered").expect("the woken session answered");
    let text = answer["event"]["text"].as_str().unwrap();
    assert!(
        text.to_lowercase().contains(WORD),
        "the answer reflects the request: {text}"
    );

    // The work waits on the wake's branch; the main checkout is untouched.
    let worktree = state.join("wake-worktrees").join(&wake_id);
    let branch = git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(branch.trim(), format!("langspan/wake/{wake_id}"));
    assert_eq!(
        git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "main"
    );

    // The next session in the repository is briefed on what the wake did.
    let _daemon = support::coordinator(&state);
    let next = serde_json::json!({"hook_event_name": "SessionStart", "session_id": "next-1",
        "cwd": root, "source": "startup", "transcript_path": "/dev/null"});
    let briefed = support::hook_call(&state, "claude-code", "live", &root, &[], &next);
    let briefed = String::from_utf8_lossy(&briefed.stdout).into_owned();
    assert!(
        briefed.contains(&format!("langspan/wake/{wake_id}")),
        "{briefed}"
    );
    println!("next session's briefing: {briefed}");
    let _ = fs::remove_dir_all(&base);
}
