#![cfg(unix)]
//! Issue #59, against the real Claude Code CLI: the activity resource
//! `langspan://activity/{workspace_id}` attached with an `@` mention reaches
//! the model, which quotes a peer's declared path from it.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_activity --run-ignored only
//! ```
//!
//! `DIR` is the agent's own sign-in folder. The MCP server is added with
//! `claude mcp add` in that folder's local scope and removed afterwards; no
//! permission prompt is answered other than the folder-trust one.

use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};

#[path = "../support/claude_pty.rs"]
mod claude_pty;
#[path = "../support/mod.rs"]
mod support;

use support::git;

const SERVER: &str = "activitylive";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn an_attached_activity_resource_reaches_the_model_with_a_peers_declared_path() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-activity-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.join("README.md"), "live check\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "README.md"]);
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
    let langspan = env!("CARGO_BIN_EXE_langspan");
    let _daemon = support::coordinator(&state);
    let cli = |args: &[&str]| {
        run(Command::new(langspan)
            .arg("--state-dir")
            .arg(&state)
            .args(args))
    };
    cli(&[
        "hooks",
        "install",
        "claude-code",
        "--workspace",
        "live",
        "--root",
        root.to_str().unwrap(),
        "--apply",
    ]);
    cli(&[
        "workspace",
        "add",
        "live",
        root.to_str().unwrap(),
        "--request-id",
        "w1",
    ]);
    cli(&["session", "start", "peer-a", "live", "--request-id", "s1"]);
    cli(&[
        "intent",
        "set",
        "peer-a",
        "src/zebra_refresh.rs",
        "--summary",
        "peer-a refreshes tokens",
        "--request-id",
        "i1",
    ]);
    run(Command::new("claude")
        .current_dir(&root)
        .args(["mcp", "add", "--scope", "local", SERVER, "--", langspan])
        .args(["mcp", "--state-dir"])
        .arg(&state));

    let prompt = format!(
        "@{SERVER}:langspan://activity/live Quote the file path in the \
         attached activity that contains the word zebra, then on a new \
         line the word FIN followed by ISHED, joined."
    );
    let typed = claude_pty::Typed {
        prompt: &prompt,
        pause: Duration::from_millis(50),
        bound: Duration::from_secs(90),
    };
    let answer = claude_pty::drive(Command::new("claude"), &root, "FINISHED", Some(typed), None);
    let _ = Command::new("claude")
        .current_dir(&root)
        .args(["mcp", "remove", "--scope", "local", SERVER])
        .output();
    let squeezed: String = answer.split_whitespace().collect();
    assert!(
        squeezed.contains("src/zebra_refresh.rs"),
        "the agent did not quote the peer's path from the resource: {answer}\nstate kept in {}",
        base.display()
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
#[ignore = "leads the Claude Code terminal session for the test here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}
