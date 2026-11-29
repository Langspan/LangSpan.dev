#![cfg(unix)]
//! Git trouble in agents' shells (issue #83) through the real hook
//! executable and a real coordinator. Each Git command really runs in a
//! temporary repository (a local bare repository is the only remote, so
//! nothing reaches the network), and its exit status and output go into the
//! event shape the host was recorded sending: Claude Code 2.1.332's
//! `PostToolUse` and `PostToolUseFailure` (`fixtures/claude-code-2.1.332`)
//! and Codex's `PostToolUse` (`fixtures/codex-2026-11-26`). These use
//! processes, a socket and Git because what the hook reads from the host's
//! event and what the coordinator stores are what they verify.

mod support;

use langspan_core::{Command, Event, GitTroubleKind, GitVerb, Outcome};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Output,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    /// A repository whose `main` and `other` change one line differently.
    fn new() -> Self {
        let name = format!(
            "ls-git-trouble-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let base = fs::canonicalize(std::env::temp_dir()).unwrap().join(name);
        fs::create_dir_all(base.join("work")).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let fixture = Self {
            _daemon: support::coordinator(&base.join("state")),
            base,
        };
        let work = fixture.work();
        support::git(&work, &["init", "-q", "-b", "main"]);
        fs::write(work.join("f.txt"), "base\n").unwrap();
        support::git(&work, &["add", "f.txt"]);
        support::git(&work, &["commit", "-qm", "PRIVATE-SUBJECT base"]);
        support::git(&work, &["checkout", "-qb", "other"]);
        fs::write(work.join("f.txt"), "other\n").unwrap();
        support::git(&work, &["commit", "-qam", "PRIVATE-SUBJECT other"]);
        support::git(&work, &["checkout", "-q", "main"]);
        fs::write(work.join("f.txt"), "mine\n").unwrap();
        support::git(&work, &["commit", "-qam", "PRIVATE-SUBJECT mine"]);
        fixture
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    /// Run `command`'s Git words for real in the repository.
    fn run(&self, args: &[&str]) -> Output {
        std::process::Command::new("git")
            .current_dir(self.work())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C")
            .output()
            .unwrap()
    }

    /// Run one host event through the hook; returns its log line's detail.
    fn deliver(&self, vendor: &str, event: &Value) -> String {
        let output = support::hook_call(
            &self.base.join("state"),
            vendor,
            "work",
            &self.work(),
            &[],
            event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        // Nothing reaches the agent, and no log line holds the output.
        let stdout = String::from_utf8(output.stdout).unwrap();
        for text in [&stdout, &stderr] {
            for private in ["CONFLICT", "PRIVATE-SUBJECT", "rejected]", "Merge conflict"] {
                assert!(!text.contains(private), "{private} in {text}");
            }
        }
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        line["detail"].as_str().unwrap_or_default().to_owned()
    }

    /// The recorded Claude Code event for `command`'s result: a
    /// `PostToolUseFailure` for a non-zero exit, a `PostToolUse` otherwise.
    fn claude(&self, id: &str, command: &str, output: &Output) -> Value {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
        let mut event: Value = match output.status.code() {
            Some(0) => {
                let mut event = recorded("claude-code-2.1.332/post-bash-status.json");
                event["tool_response"]["stdout"] = json!(stdout.trim_end());
                event["tool_response"]["stderr"] = json!(stderr.trim_end());
                event
            }
            code => {
                let mut event = recorded("claude-code-2.1.332/post-failure-bash-merge.json");
                let combined = format!("{stdout}{stderr}");
                event["error"] = json!(format!(
                    "Exit code {}\n{}",
                    code.unwrap(),
                    combined.trim_end()
                ));
                event
            }
        };
        event["cwd"] = json!(self.work());
        event["tool_use_id"] = json!(id);
        event["tool_input"]["command"] = json!(command);
        event
    }

    /// The recorded Codex event for `command`'s result: its output only.
    fn codex(&self, id: &str, command: &str, output: &Output) -> Value {
        let mut event = recorded("codex-2026-11-26/events.jsonl");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        event["cwd"] = json!(self.work());
        event["tool_use_id"] = json!(id);
        event["tool_input"]["command"] = json!(command);
        event["tool_response"] = json!(text);
        event
    }

    fn events(&self) -> Vec<Event> {
        let request = langspan::protocol::Request::new(
            "read",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        match langspan::client::call(&self.base.join("state"), &request)
            .unwrap()
            .outcome
        {
            Outcome::Events { events } => {
                events.into_iter().map(|recorded| recorded.event).collect()
            }
            other => panic!("{other:?}"),
        }
    }

    fn trouble(&self) -> Vec<(GitTroubleKind, GitVerb)> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::GitTroubleObserved { kind, verb, .. } => Some((kind, verb)),
                _ => None,
            })
            .collect()
    }
}

/// A recorded host event; for a `.jsonl`, its first Bash `PostToolUse`.
fn recorded(name: &str) -> Value {
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(name),
    )
    .unwrap();
    if name.ends_with(".jsonl") {
        return text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|event| event["tool_name"] == "Bash" && event["hook_event_name"] == "PostToolUse")
            .unwrap();
    }
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_claude_code_merge_conflict_is_recorded_once_and_a_status_is_not() {
    let fixture = Fixture::new();
    let status = fixture.run(&["status", "--short"]);
    let detail = fixture.deliver(
        "claude-code",
        &fixture.claude("toolu_status", "git status --short", &status),
    );
    assert!(!detail.contains("git trouble"), "{detail}");
    assert_eq!(fixture.trouble(), []);

    let merge = fixture.run(&["merge", "other"]);
    assert_eq!(merge.status.code(), Some(1), "{merge:?}");
    let event = fixture.claude("toolu_merge", "git merge other", &merge);
    assert_eq!(event["hook_event_name"], "PostToolUseFailure");
    let detail = fixture.deliver("claude-code", &event);
    assert!(
        detail.contains("git trouble recorded (conflict in merge)"),
        "{detail}"
    );
    // The host delivers the same event again: still one.
    fixture.deliver("claude-code", &event);
    assert_eq!(
        fixture.trouble(),
        [(GitTroubleKind::Conflict, GitVerb::Merge)]
    );

    // Nothing of the command or its output is in the log.
    let log = serde_json::to_string(&fixture.events()).unwrap();
    for private in ["CONFLICT", "PRIVATE-SUBJECT", "Merge conflict"] {
        assert!(!log.contains(private), "{private} in the log");
    }
}

#[test]
fn a_claude_code_rejected_push_and_revert_are_recorded() {
    let fixture = Fixture::new();
    let remote = fixture.base.join("remote.git");
    support::git(&fixture.base, &["init", "-q", "--bare", "remote.git"]);
    let remote_path = remote.to_str().unwrap();
    support::git(&fixture.work(), &["remote", "add", "origin", remote_path]);
    support::git(&fixture.work(), &["push", "-q", "origin", "main"]);
    // A peer pushes first, so this checkout's next push is not a fast-forward.
    let peer = fixture.base.join("peer");
    support::git(
        &fixture.base,
        &["clone", "-q", "-b", "main", remote_path, "peer"],
    );
    support::git(
        &peer,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "PRIVATE-SUBJECT peer",
        ],
    );
    support::git(&peer, &["push", "-q", "origin", "main"]);
    support::git(
        &fixture.work(),
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "PRIVATE-SUBJECT local",
        ],
    );

    let push = fixture.run(&["push", "origin", "main"]);
    assert_ne!(push.status.code(), Some(0), "{push:?}");
    let detail = fixture.deliver(
        "claude-code",
        &fixture.claude("toolu_push", "git push origin main", &push),
    );
    assert!(
        detail.contains("git trouble recorded (rejected_push in push)"),
        "{detail}"
    );

    let revert = fixture.run(&["revert", "--no-edit", "HEAD~1"]);
    assert_eq!(revert.status.code(), Some(0), "{revert:?}");
    let event = fixture.claude("toolu_revert", "git revert --no-edit HEAD~1", &revert);
    assert_eq!(event["hook_event_name"], "PostToolUse");
    fixture.deliver("claude-code", &event);

    assert_eq!(
        fixture.trouble(),
        [
            (GitTroubleKind::RejectedPush, GitVerb::Push),
            (GitTroubleKind::Revert, GitVerb::Revert),
        ]
    );
}

#[test]
fn a_codex_merge_conflict_is_recorded_from_its_output_alone() {
    let fixture = Fixture::new();
    let status = fixture.run(&["status"]);
    fixture.deliver(
        "codex",
        &fixture.codex("exec-status", "git status", &status),
    );
    assert_eq!(fixture.trouble(), []);

    let merge = fixture.run(&["merge", "other"]);
    assert_eq!(merge.status.code(), Some(1), "{merge:?}");
    let detail = fixture.deliver(
        "codex",
        &fixture.codex("exec-merge", "git merge other", &merge),
    );
    assert!(
        detail.contains("git trouble recorded (conflict in merge)"),
        "{detail}"
    );
    assert_eq!(
        fixture.trouble(),
        [(GitTroubleKind::Conflict, GitVerb::Merge)]
    );
}
