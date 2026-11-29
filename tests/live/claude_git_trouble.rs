#![cfg(unix)]
//! Issue #83, against the real Claude Code CLI: an agent's `git merge` that
//! stops on a conflict reaches LangSpan's installed `PostToolUseFailure`
//! hook, which records one `git_trouble_observed` of kind `conflict`, and
//! `langspan git-trouble` counts it. No output or commit subject is stored.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_git_trouble --run-ignored only
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in
//! (`CLAUDE_CONFIG_DIR` as the caller set it). The session runs with
//! `--permission-mode default` and `--allowedTools "Bash(git merge:*)"`
//! for this throwaway repository only; no mode that skips prompts is used.

use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn a_real_merge_conflict_in_claude_code_is_counted_once() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-git-trouble-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("f.txt"), "base\n").unwrap();
    git(&root, &["add", "f.txt"]);
    git(&root, &["commit", "-qm", "PRIVATE-SUBJECT base"]);
    git(&root, &["checkout", "-qb", "other"]);
    fs::write(root.join("f.txt"), "other\n").unwrap();
    git(&root, &["commit", "-qam", "PRIVATE-SUBJECT other"]);
    git(&root, &["checkout", "-q", "main"]);
    fs::write(root.join("f.txt"), "mine\n").unwrap();
    git(&root, &["commit", "-qam", "PRIVATE-SUBJECT mine"]);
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

    let out = run(Command::new("claude")
        .current_dir(&root)
        .args([
            "-p",
            "Run exactly one shell command with the Bash tool: git merge other. \
             Do not resolve or abort anything; then reply with the single word: done",
            "--permission-mode",
            "default",
            "--allowedTools",
            "Bash(git merge:*)",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null()));
    let ran_merge = out
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|event| event.to_string().contains("git merge other"));
    assert!(
        ran_merge,
        "the agent did not run the merge; state kept in {}",
        base.display()
    );
    assert!(
        fs::read_to_string(root.join("f.txt"))
            .unwrap()
            .contains("<<<<<<<"),
        "the merge did not stop on its conflict"
    );

    let answer: Value = serde_json::from_str(&run(langspan().args([
        "git-trouble",
        "live",
        "--weeks",
        "1",
        "--json",
    ])))
    .unwrap();
    println!("git-trouble --json: {answer}");
    assert_eq!(answer["live"]["conflicts"], 1, "{answer}");
    assert_eq!(answer["live"]["rejected_pushes"], 0, "{answer}");
    // `main` holds its two commits; the merge stopped before making one.
    assert_eq!(answer["weeks"][0]["commits"], 2, "{answer}");

    // The stored events hold the kind and verb, never Git's output or a
    // subject.
    let events = run(langspan().args(["events", "--json"]));
    let trouble: Vec<&str> = events
        .lines()
        .filter(|line| line.contains("git_trouble_observed"))
        .collect();
    println!("{}", trouble.join("\n"));
    assert_eq!(trouble.len(), 1, "{events}");
    assert!(
        trouble[0].contains(r#""kind":"conflict","verb":"merge""#),
        "{events}"
    );
    for private in ["CONFLICT", "PRIVATE-SUBJECT", "Merge conflict"] {
        assert!(!events.contains(private), "{private} is in the log");
    }
    let _ = fs::remove_dir_all(&base);
}
