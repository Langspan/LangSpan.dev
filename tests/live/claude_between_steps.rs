#![cfg(unix)]
//! Issue #282, against the real Claude Code CLI: an interactive session that
//! makes no hook call for 30 seconds, because a long command runs, is told
//! an interface notice between its steps, and the agent quotes it.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_between_steps --run-ignored only
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in. The session
//! runs with `--permission-mode default` and `--allowedTools` naming the one
//! command of this throwaway repository; no mode that skips prompts is used.
//! The changing session is a second LangSpan session driven through the
//! real hook binary, as in `tests/between_steps.rs`; the receiving session,
//! its hooks, its watcher and the wake are real.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

#[path = "../support/mod.rs"]
mod support;

use support::{git, wait_until};

/// Longer than the 30 s quiet period the issue names.
const QUIET: Duration = Duration::from_secs(35);

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_notice_reaches_an_interactive_session_that_is_idle_for_30_seconds() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-between-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/upload.rs"),
        "pub fn upload(path: &str) -> bool {\n    !path.is_empty()\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "mod upload;\nfn main() {\n    upload::upload(\"a.txt\");\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("wait.sh"),
        "touch started\nsleep 100\ntouch done\n",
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

    // The receiving session: reads `src/main.rs`, which calls `upload`, then
    // runs a 100 s command (no hook call from it meanwhile).
    let session = Command::new("python3")
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/live/pty_claude_between.py"))
        .args([
            root.to_str().unwrap(),
            "ENDOFRUN",
            "Read src/main.rs. Then run `sh wait.sh` with the Bash tool and wait for it. \
             If a system reminder that begins 'LangSpan:' reaches you while it runs, or \
             after it, quote its 'Interface change' line verbatim; if none did, write NONE. \
             Last, on a new line, write END and OFRUN joined, with nothing after it.",
            "--permission-mode",
            "default",
            "--allowedTools",
            "Bash(sh wait.sh)",
        ])
        .env("LANGSPAN_STATE_DIR", &state)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    wait_until(
        "the long command to start",
        Duration::from_secs(150),
        || root.join("started").exists(),
    );
    // The condition is a quiet period: the 100 s command is still running,
    // so the session makes no hook call, for 35 s on the monotonic clock.
    support::holds_for("the command is still running", QUIET, || {
        !root.join("done").exists()
    });
    // A peer changes the signature `src/main.rs` calls, as a complete edit
    // through the real hook binary.
    let content = "pub fn upload(path: &str, retries: u32) -> bool {\n    retries > 0 && !path.is_empty()\n}\n";
    let mut event = json!({
        "session_id": "peer", "cwd": root, "hook_event_name": "PreToolUse",
        "tool_name": "Write", "tool_use_id": "p1",
        "tool_input": {"file_path": root.join("src/upload.rs"), "content": content},
    });
    let hook = |event: &Value| {
        let budget = (4 * 1000).to_string();
        let mut child = langspan()
            .args(["hook", "claude-code", "--workspace", "live", "--root"])
            .arg(&root)
            .args(["--budget-ms", &budget])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        child.wait().unwrap();
    };
    hook(&event);
    fs::write(root.join("src/upload.rs"), content).unwrap();
    event["hook_event_name"] = json!("PostToolUse");
    hook(&event);

    let output = session.wait_with_output().unwrap();
    let answer = String::from_utf8(output.stdout).unwrap();
    let squeezed: String = answer.split_whitespace().collect();
    // The prompt, echoed in the output, names "Interface change", so match
    // the notice's own words.
    assert!(
        squeezed.contains(r#"Interfacechangein"src/upload.rs""#)
            && squeezed.contains("retries:u32"),
        "the agent did not quote the notice: {answer}\nstate kept in {}",
        base.display()
    );
    let events = run(langspan().args(["events", "--limit", "1000", "--json"]));
    let events: Value = serde_json::from_str(&events).unwrap();
    let told = events["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["event"]["type"] == "interface_notices_told" && e["event"]["via"] == "between_steps"
        })
        .count();
    assert_eq!(told, 1, "{events:#}\nstate kept in {}", base.display());
    // The owner retains these under `docs/evidence/` (issue #282).
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        fs::write(dir.join("session-output.txt"), &answer).unwrap();
        fs::write(
            dir.join("langspan-events.json"),
            serde_json::to_string_pretty(&events).unwrap(),
        )
        .unwrap();
    }
    let _ = fs::remove_dir_all(&base);
}
