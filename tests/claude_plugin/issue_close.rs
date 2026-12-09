//! The repository's issue-close guard (`.claude/hooks/issue-close.py`): a
//! Claude Code PreToolUse hook on Bash that lets `gh issue close` mark an
//! issue completed only once trunk CI is green on the landing commit.
//!
//! A fake `gh` on PATH answers `gh run list` and records its arguments, so
//! nothing here reaches GitHub.

use super::read_json;
use crate::support;
use serde_json::{Value, json};
use std::{fs, path::Path, path::PathBuf, process::Command};

const HOOK: &str = ".claude/hooks/issue-close.py";

struct Fixture {
    root: PathBuf,
    /// origin/trunk's head.
    head: String,
    /// The commit before it, also on trunk.
    landed: String,
    /// A commit that never reached trunk.
    side: String,
}

impl Fixture {
    fn new() -> Self {
        let root = support::scratch_dir("ls-issue-close");
        fs::create_dir(root.join("bin")).unwrap();
        support::write_prewarmed_executable(
            root.join("bin/gh"),
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_GH_LOG"
if [ -n "${FAKE_GH_ERROR:-}" ]; then echo "$FAKE_GH_ERROR" >&2; exit 1; fi
printf '%s\n' "$FAKE_RUNS"
"#,
        );
        let repo = root.join("repo");
        fs::create_dir(&repo).unwrap();
        support::git(&repo, &["init", "-q", "-b", "trunk"]);
        let mut commit = |name: &str| {
            fs::write(repo.join(name), name).unwrap();
            support::git(&repo, &["add", name]);
            support::git(&repo, &["commit", "-qm", name]);
            support::git(&repo, &["rev-parse", "HEAD"]).trim().to_owned()
        };
        let landed = commit("landed");
        let head = commit("head");
        support::git(&repo, &["update-ref", "refs/remotes/origin/trunk", &head]);
        support::git(&repo, &["checkout", "-qb", "side", &landed]);
        let side = commit("side");
        Fixture {
            root,
            head,
            landed,
            side,
        }
    }

    /// The hook's stdout for COMMAND and the `gh` calls it made.
    fn run(&self, command: &str, runs: Value, gh_error: Option<&str>) -> (String, Vec<String>) {
        let log = self.root.join("gh.log");
        let _ = fs::remove_file(&log);
        let event = json!({
            "session_id": "s",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "cwd": self.root.join("repo"),
        });
        let mut child = Command::new("python3")
            .args(["-I", "-B"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(HOOK))
            .env("PATH", format!("{}:/usr/bin:/bin", self.root.join("bin").display()))
            .env("FAKE_GH_LOG", &log)
            .env("FAKE_RUNS", runs.to_string())
            .env("FAKE_GH_ERROR", gh_error.unwrap_or(""))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(child.stdin.take().unwrap(), &event).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let calls = fs::read_to_string(&log).unwrap_or_default();
        (
            String::from_utf8(output.stdout).unwrap(),
            calls.lines().map(str::to_owned).collect(),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn denial(stdout: &str) -> String {
    let value: Value = serde_json::from_str(stdout).unwrap_or_else(|e| panic!("{e}: {stdout}"));
    let output = &value["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PreToolUse");
    assert_eq!(output["permissionDecision"], "deny");
    output["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn run(name: &str, status: &str, conclusion: &str) -> Value {
    json!({"name": name, "status": status, "conclusion": conclusion})
}

fn green() -> Value {
    json!([
        run("Check", "completed", "success"),
        run("Content", "completed", "success")
    ])
}

#[test]
fn the_repository_settings_run_the_issue_close_guard_before_every_bash_call() {
    let settings = read_json(".claude/settings.json");
    let groups = settings["hooks"]["PreToolUse"].as_array().unwrap();
    let commands: Vec<&str> = groups
        .iter()
        .filter(|group| group["matcher"] == "Bash")
        .flat_map(|group| group["hooks"].as_array().unwrap())
        .filter_map(|hook| hook["command"].as_str())
        .collect();
    assert!(
        commands.iter().any(|command| command.contains(HOOK)),
        "{commands:?}"
    );
}

#[test]
fn closing_as_not_planned_passes_without_asking_github() {
    let f = Fixture::new();
    for command in [
        r#"gh issue close 12 --reason "not planned""#,
        "gh issue close 12 -r 'not planned' -c 'Superseded by #13.'",
        r#"gh issue close --reason="not planned" 12"#,
    ] {
        let (stdout, calls) = f.run(command, json!([]), Some("unreachable"));
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn commands_that_close_no_issue_pass_untouched_without_asking_github() {
    let f = Fixture::new();
    for command in [
        "git status",
        "gh issue view 12",
        "gh issue list --label trunk-red",
        "gh pr close 12",
        "gh issue comment 12 --body 'close soon'",
    ] {
        let (stdout, calls) = f.run(command, json!([]), Some("unreachable"));
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn a_completed_close_passes_only_when_every_trunk_run_on_the_head_succeeded() {
    let f = Fixture::new();
    for command in [
        "gh issue close 12",
        "gh issue close 12 --reason completed --comment 'Fixed.'",
    ] {
        let (stdout, calls) = f.run(command, green(), None);
        assert_eq!(stdout, "", "{command}");
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(
            calls[0].starts_with(&format!(
                "run list --branch trunk --commit {} ",
                f.head
            )),
            "{calls:?}"
        );
        assert!(calls[0].contains("--json status,conclusion,name"), "{calls:?}");
    }
}

#[test]
fn a_completed_close_is_denied_while_trunk_is_red_running_or_unrun() {
    let f = Fixture::new();
    let command = "gh issue close 12 --reason completed";
    let cases = [
        (
            json!([run("Check", "completed", "success"), run("Workflows", "completed", "failure")]),
            "Workflows: failure",
        ),
        (
            json!([run("Check", "completed", "success"), run("Workflows", "in_progress", "")]),
            "still running (Workflows)",
        ),
        (json!([run("Check", "completed", "cancelled")]), "Check: cancelled"),
        (json!([]), "no workflow runs"),
    ];
    for (runs, expected) in cases {
        let (stdout, calls) = f.run(command, runs.clone(), None);
        let reason = denial(&stdout);
        assert!(reason.contains(expected), "{runs}: {reason}");
        assert!(reason.contains(&f.head[..12]), "{reason}");
        assert_eq!(calls.len(), 1, "{calls:?}");
    }
}

#[test]
fn a_completed_close_is_denied_when_gh_fails() {
    let f = Fixture::new();
    let (stdout, _) = f.run(
        "gh issue close 12",
        green(),
        Some("HTTP 401: Bad credentials"),
    );
    let reason = denial(&stdout);
    assert!(reason.contains("HTTP 401: Bad credentials"), "{reason}");
    assert!(reason.contains("gh auth status"), "{reason}");
}

#[test]
fn the_comment_names_the_landing_commit_when_it_is_on_trunk() {
    let f = Fixture::new();
    let on_trunk = format!(
        "gh issue close 12 --reason completed --comment 'Landed on trunk as {}.'",
        &f.landed[..9]
    );
    let (stdout, calls) = f.run(&on_trunk, green(), None);
    assert_eq!(stdout, "");
    assert!(calls[0].contains(&format!("--commit {} ", f.landed)), "{calls:?}");

    let off_trunk = format!("gh issue close 12 -c \"Fixed in {}\"", f.side);
    let (_, calls) = f.run(&off_trunk, green(), None);
    assert!(calls[0].contains(&format!("--commit {} ", f.head)), "{calls:?}");
}

#[test]
fn the_repository_comes_from_the_repo_flag_or_the_issue_url() {
    let f = Fixture::new();
    for (command, repo) in [
        (
            "cd /tmp && gh issue close -R Langspan/LangSpan.dev 12 --reason completed",
            "Langspan/LangSpan.dev",
        ),
        (
            "gh issue close --repo=acme/widgets 12",
            "acme/widgets",
        ),
        (
            "gh issue close https://github.com/acme/widgets/issues/7 --comment 'done'",
            "acme/widgets",
        ),
    ] {
        let (stdout, calls) = f.run(command, json!([run("Check", "completed", "failure")]), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert!(calls[0].ends_with(&format!("-R {repo}")), "{command}: {calls:?}");
    }
    let (stdout, calls) = f.run(
        "gh issue close https://github.com/acme/widgets/issues/7 --reason 'not planned'",
        json!([]),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty());
}
