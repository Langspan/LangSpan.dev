use super::read_json;
use crate::support;
use serde_json::{Value, json};
use std::{fs, path::Path, path::PathBuf, process::Command};

const HOOK: &str = ".claude/hooks/issue-close.sh";

struct Fixture {
    root: PathBuf,
    head: String,
    landed: String,
    side: String,
}

impl Fixture {
    fn new() -> Self {
        let root = support::scratch_dir("ls-issue-close");
        fs::create_dir(root.join("bin")).unwrap();
        support::write_prewarmed_executable(
            root.join("bin/gh"),
            r#"#!/bin/sh
if [ "$1 $2" = "issue view" ]; then
  printf '%s\n' "$*" >> "${FAKE_VIEW_LOG:-/dev/null}"
  if [ -n "${FAKE_VIEW_ERROR:-}" ]; then echo "$FAKE_VIEW_ERROR" >&2; exit 1; fi
  if [ -z "${FAKE_LABELS:-}" ]; then echo '{"labels":[]}'; else printf '%s\n' "$FAKE_LABELS"; fi
  exit 0
fi
printf '%s\n' "$*" >> "$FAKE_GH_LOG"
if [ -n "${FAKE_GH_ERROR:-}" ]; then echo "$FAKE_GH_ERROR" >&2; exit 1; fi
if [ -n "${FAKE_GH_HANG:-}" ]; then exec sleep 30; fi
printf '%s\n' "$FAKE_RUNS"
"#,
        );
        support::write_prewarmed_executable(
            root.join("bin/git"),
            r#"#!/bin/sh
if [ -n "${FAKE_GIT_LOG:-}" ]; then printf '%s\n' "$*" >> "$FAKE_GIT_LOG"; fi
exec /usr/bin/git "$@"
"#,
        );
        let repo = root.join("repo");
        fs::create_dir(&repo).unwrap();
        support::git(&repo, &["init", "-q", "-b", "main"]);
        let commit = |name: &str| {
            fs::write(repo.join(name), name).unwrap();
            support::git(&repo, &["add", name]);
            support::git(&repo, &["commit", "-qm", name]);
            support::git(&repo, &["rev-parse", "HEAD"])
                .trim()
                .to_owned()
        };
        let landed = commit("landed");
        let head = commit("head");
        support::git(&repo, &["update-ref", "refs/remotes/origin/main", &head]);
        support::git(&repo, &["checkout", "-qb", "side", &landed]);
        let side = commit("side");
        Fixture {
            root,
            head,
            landed,
            side,
        }
    }

    fn run(&self, command: &str, runs: Value, gh_error: Option<&str>) -> (String, Vec<String>) {
        let mut env = vec![("FAKE_RUNS", runs.to_string())];
        if let Some(error) = gh_error {
            env.push(("FAKE_GH_ERROR", error.to_owned()));
        }
        self.run_raw(
            &self.event(command, &self.root.join("repo")).to_string(),
            &env,
        )
    }

    fn event(&self, command: &str, cwd: &Path) -> Value {
        json!({
            "session_id": "s",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "cwd": cwd,
        })
    }

    fn run_raw(&self, stdin: &str, env: &[(&str, String)]) -> (String, Vec<String>) {
        let log = self.root.join("gh.log");
        let _ = fs::remove_file(&log);
        let mut child = support::gate_checks_command("issue-close")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env("FAKE_GH_LOG", &log)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), stdin.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let calls = fs::read_to_string(&log).unwrap_or_default();
        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.is_empty() || !calls.is_empty() {
            let probe = self.root.join("probe");
            fs::create_dir_all(probe.join("scripts")).unwrap();
            support::write_executable(
                probe.join("scripts/gate-checks.sh"),
                "cat >/dev/null\nprintf probe\n",
            );
            let (handed, _) = wrapper(&probe, stdin, &[]);
            assert_eq!(handed, "probe", "the hook wrapper skipped {stdin}");
        }
        (stdout, calls.lines().map(str::to_owned).collect())
    }
}

fn wrapper(project: &Path, stdin: &str, env: &[(&str, &str)]) -> (String, std::time::Duration) {
    let started = std::time::Instant::now();
    let mut child = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(HOOK))
        .env("CLAUDE_PROJECT_DIR", project)
        .env("PATH", "/usr/bin:/bin")
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), stdin.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    (String::from_utf8(output.stdout).unwrap(), started.elapsed())
}

fn bash_event(command: &str) -> String {
    json!({"tool_input": {"command": command}, "cwd": "/nonexistent-issue-close-cwd"}).to_string()
}

#[test]
fn the_hook_wrapper_hands_every_possible_close_to_gate_checks() {
    let project = support::scratch_dir("ls-issue-close-wrapper");
    let log = project.join("handed.log");
    fs::create_dir_all(project.join("scripts")).unwrap();
    support::write_executable(
        project.join("scripts/gate-checks.sh"),
        format!(
            "printf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            support::gate_checks().display()
        ),
    );
    for command in ["git status", "echo close the door", "cargo test --api"] {
        let (stdout, _) = wrapper(&project, &bash_event(command), &[]);
        assert_eq!(stdout, "", "{command}");
        assert!(!log.exists(), "{command} reached gate-checks");
    }
    for command in [
        "echo hi\ngh issue close 5",
        "g\\\nh issue close 5",
        "\tGH\tapi repos/a/b/issues/1 -f state=closed",
        "gh issue close 5 # \u{e9}",
    ] {
        let (stdout, _) = wrapper(&project, &bash_event(command), &[]);
        assert!(
            denial(&stdout).starts_with("issue-close guard: "),
            "{command}: {stdout}"
        );
    }
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["issue-close"; 4]
    );
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn the_hook_wrapper_denies_a_possible_close_when_gate_checks_fails_or_is_slow() {
    let project = support::scratch_dir("ls-issue-close-wrapper");
    let script = project.join("scripts/gate-checks.sh");
    fs::create_dir_all(project.join("scripts")).unwrap();
    support::write_executable(&script, "cat >/dev/null\necho broken >&2\nexit 3\n");
    let (stdout, _) = wrapper(&project, &bash_event("gh issue close 5"), &[]);
    assert!(
        denial(&stdout).contains("gate-checks failed (exit 3)"),
        "{stdout}"
    );
    let (stdout, _) = wrapper(&project, &bash_event("ls"), &[]);
    assert_eq!(stdout, "");

    support::write_executable(&script, "cat >/dev/null\nexec sleep 5\n");
    let (stdout, took) = wrapper(
        &project,
        &bash_event("gh issue close 5"),
        &[("ISSUE_CLOSE_HOOK_WAIT_S", "1")],
    );
    assert!(
        denial(&stdout).contains("did not answer within 1 seconds"),
        "{stdout}"
    );
    assert!(took < std::time::Duration::from_secs(4), "{took:?}");
    let (stdout, took) = wrapper(
        &project,
        &bash_event("ls"),
        &[("ISSUE_CLOSE_HOOK_WAIT_S", "1")],
    );
    assert_eq!(stdout, "");
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    let _ = fs::remove_dir_all(&project);
}

fn stand_ins(project: &Path, grep: &str, cat: &str) -> String {
    let bin = project.join("bin");
    fs::create_dir_all(&bin).unwrap();
    support::write_executable(bin.join("grep"), grep);
    support::write_executable(bin.join("cat"), cat);
    format!("{}:/usr/bin:/bin", bin.display())
}

#[test]
fn cancelling_the_watchdog_preserves_the_completed_guards_answer() {
    let project = support::scratch_dir("ls-issue-close-watchdog");
    fs::create_dir_all(project.join("scripts")).unwrap();
    assert!(
        Command::new("mkfifo")
            .args([project.join("ready"), project.join("hold")])
            .status()
            .unwrap()
            .success()
    );
    fs::write(
        project.join("scripts/gate-checks.sh"),
        "read -r ready < \"$CLAUDE_PROJECT_DIR/ready\"\nprintf probe\n",
    )
    .unwrap();
    let startup = project.join("startup.sh");
    fs::write(
        &startup,
        r#"exec 9>&1
function sleep {
  trap 'finish >&9' TERM
  echo ready > "$CLAUDE_PROJECT_DIR/ready"
  read -r -t "$1" blocked <> "$CLAUDE_PROJECT_DIR/hold"
}
kill() {
  builtin kill "$@" || return
  if [ -n "${timer:-}" ]; then wait "$timer" || :; fi
}
"#,
    )
    .unwrap();
    let (answer, _) = wrapper(
        &project,
        &bash_event("gh issue close 5"),
        &[("BASH_ENV", startup.to_str().unwrap())],
    );
    assert_eq!(answer, "probe");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn the_hook_wrapper_denies_when_a_tool_it_runs_fails() {
    let project = support::scratch_dir("ls-issue-close-tools");
    fs::create_dir_all(project.join("scripts")).unwrap();
    support::write_executable(
        project.join("scripts/gate-checks.sh"),
        "/bin/cat >/dev/null\n",
    );
    let real_cat = "exec /bin/cat \"$@\"\n";
    let path = stand_ins(&project, "exit 2\n", real_cat);
    for command in ["gh issue close 5", "ls"] {
        let (stdout, _) = wrapper(&project, &bash_event(command), &[("PATH", &path)]);
        assert!(
            denial(&stdout).contains("could not read the command (grep failed)"),
            "{command}: {stdout}"
        );
    }

    let real_grep = "exec /usr/bin/grep \"$@\"\n";
    let path = stand_ins(&project, real_grep, "exit 1\n");
    let (stdout, _) = wrapper(
        &project,
        &bash_event("gh issue close 5"),
        &[("PATH", &path)],
    );
    assert!(
        denial(&stdout).contains("could not read the hook input"),
        "{stdout}"
    );

    let path = stand_ins(
        &project,
        real_grep,
        "case \"${1:-}\" in */issue-close.*) exit 1 ;; esac\nexec /bin/cat \"$@\"\n",
    );
    let (stdout, _) = wrapper(
        &project,
        &bash_event("gh issue close 5"),
        &[("PATH", &path)],
    );
    assert!(
        denial(&stdout).contains("could not read gate-checks' answer"),
        "{stdout}"
    );
    let (stdout, _) = wrapper(&project, &bash_event("ls"), &[("PATH", &path)]);
    assert_eq!(stdout, "");
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn the_hook_wrapper_denies_with_exit_0_when_the_gate_checks_binary_is_missing_or_cannot_build() {
    let project = support::scratch_dir("ls-issue-close-no-binary");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::create_dir_all(project.join("scripts")).unwrap();
    fs::create_dir_all(project.join("tools/gate-checks/src")).unwrap();
    fs::copy(
        source.join("scripts/gate-checks.sh"),
        project.join("scripts/gate-checks.sh"),
    )
    .unwrap();
    support::write_executable(
        project.join("tools/gate-checks/Cargo.toml"),
        "[package]\nname = \"gate-checks\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    );
    support::write_executable(
        project.join("tools/gate-checks/src/main.rs"),
        "fn main() {}\n",
    );
    let cache = project.join("cache");
    let cache_env = cache.to_str().unwrap();
    let bin = project.join("bin");
    fs::create_dir_all(&bin).unwrap();
    support::write_executable(
        bin.join("cargo"),
        "echo 'error: could not compile' >&2\nexit 101\n",
    );
    let failing_cargo = format!("{}:/usr/bin:/bin", bin.display());
    let no_cargo = "/usr/bin:/bin";
    let built = || {
        fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .any(|key| key.path().join("gate-checks").exists())
    };

    for (case, path, exit) in [
        ("cargo cannot build", failing_cargo.as_str(), "exit 101"),
        ("cargo is missing", no_cargo, "exit 127"),
    ] {
        let env = [
            ("PATH", path),
            ("LANGSPAN_GATE_CHECKS_CACHE", cache_env),
            ("ISSUE_CLOSE_HOOK_WAIT_S", "20"),
        ];
        for command in [
            "gh issue close 5",
            "gh api -X PATCH repos/o/r/issues/5 -f state=closed",
        ] {
            let (stdout, _) = wrapper(&project, &bash_event(command), &env);
            let reason = denial(&stdout);
            assert!(
                reason.contains(&format!("gate-checks failed ({exit})")),
                "{case}, {command}: {stdout}"
            );
            assert!(
                reason.contains("scripts/gate-checks.sh --binary"),
                "{reason}"
            );
        }
        assert!(
            !built(),
            "{case}: a gate-checks binary appeared in the cache"
        );
        let (stdout, _) = wrapper(&project, &bash_event("git status"), &env);
        assert_eq!(
            stdout, "",
            "{case}: a command that closes nothing still passes"
        );
    }

    fs::remove_file(project.join("scripts/gate-checks.sh")).unwrap();
    let (stdout, _) = wrapper(&project, &bash_event("gh issue close 5"), &[]);
    assert!(
        denial(&stdout).contains("gate-checks failed (exit 127)"),
        "no gate-checks.sh: {stdout}"
    );
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn the_hook_wrapper_denies_when_it_stops_before_deciding() {
    let project = support::scratch_dir("ls-issue-close-stopped");
    let started = project.join("started");
    fs::create_dir_all(project.join("scripts")).unwrap();
    support::write_executable(
        project.join("scripts/gate-checks.sh"),
        format!(
            "cat >/dev/null\n: > '{}'\nexec sleep 3\n",
            started.display()
        ),
    );
    let mut child = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(HOOK))
        .env("CLAUDE_PROJECT_DIR", &project)
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(
        &mut child.stdin.take().unwrap(),
        bash_event("gh issue close 5").as_bytes(),
    )
    .unwrap();
    support::wait_until(
        "gate-checks to start",
        std::time::Duration::from_secs(10),
        || started.exists(),
    );
    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        denial(&stdout).contains("the guard stopped before it decided"),
        "{stdout}"
    );
    let _ = fs::remove_dir_all(&project);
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
        commands
            .iter()
            .any(|command| command == &format!("bash \"$CLAUDE_PROJECT_DIR/{HOOK}\"")),
        "{commands:?}"
    );
    let wrapper = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(HOOK)).unwrap();
    assert!(
        wrapper.contains("bash \"$root/scripts/gate-checks.sh\" issue-close"),
        "{wrapper}"
    );
}

#[test]
fn closing_as_not_planned_reads_only_the_labels_and_passes_without_main_red() {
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
        "gh issue list --label main-red",
        "gh pr close 12",
        "gh issue comment 12 --body 'close soon'",
    ] {
        let (stdout, calls) = f.run(command, json!([]), Some("unreachable"));
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn a_completed_close_passes_only_when_every_main_run_on_the_head_succeeded() {
    let f = Fixture::new();
    for command in [
        "gh issue close 12",
        "gh issue close 12 --reason completed --comment 'Fixed.'",
    ] {
        let (stdout, calls) = f.run(command, green(), None);
        assert_eq!(stdout, "", "{command}");
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(
            calls[0].starts_with(&format!("run list --branch main --commit {} ", f.head)),
            "{calls:?}"
        );
        assert!(
            calls[0].contains("--json status,conclusion,name"),
            "{calls:?}"
        );
    }
}

#[test]
fn a_completed_close_is_denied_while_main_is_red_running_or_unrun() {
    let f = Fixture::new();
    let command = "gh issue close 12 --reason completed";
    let cases = [
        (
            json!([
                run("Check", "completed", "success"),
                run("Workflows", "completed", "failure")
            ]),
            "Workflows: failure",
        ),
        (
            json!([
                run("Check", "completed", "success"),
                run("Workflows", "in_progress", "")
            ]),
            "still running (Workflows)",
        ),
        (
            json!([run("Check", "completed", "cancelled")]),
            "Check: cancelled",
        ),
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
fn the_comment_names_the_landing_commit_when_it_is_on_main() {
    let f = Fixture::new();
    let on_main = format!(
        "gh issue close 12 --reason completed --comment 'Landed on main as {}.'",
        &f.landed[..9]
    );
    let (stdout, calls) = f.run(&on_main, green(), None);
    assert_eq!(stdout, "");
    assert!(
        calls[0].contains(&format!("--commit {} ", f.landed)),
        "{calls:?}"
    );

    let off_main = format!("gh issue close 12 -c \"Fixed in {}\"", f.side);
    let (_, calls) = f.run(&off_main, green(), None);
    assert!(
        calls[0].contains(&format!("--commit {} ", f.head)),
        "{calls:?}"
    );
}

#[test]
fn the_repository_comes_from_the_repo_flag_or_the_issue_url() {
    let f = Fixture::new();
    for (command, repo) in [
        (
            "cd /tmp && gh issue close -R Langspan/LangSpan.dev 12 --reason completed",
            "Langspan/LangSpan.dev",
        ),
        ("gh issue close --repo=acme/widgets 12", "acme/widgets"),
        (
            "gh issue close https://github.com/acme/widgets/issues/7 --comment 'done'",
            "acme/widgets",
        ),
    ] {
        let (stdout, calls) = f.run(command, json!([run("Check", "completed", "failure")]), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert!(
            calls[0].ends_with(&format!("-R {repo}")),
            "{command}: {calls:?}"
        );
    }
    let (stdout, calls) = f.run(
        "gh issue close https://github.com/acme/widgets/issues/7 --reason 'not planned'",
        json!([]),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty());
}

fn red_runs() -> Value {
    json!([run("Check", "completed", "failure")])
}

#[test]
fn every_line_of_a_multi_line_command_is_its_own_close() {
    let f = Fixture::new();
    for command in [
        "gh issue close 12 -c fixed\ngh issue close 13 --reason 'not planned'",
        "gh issue close 13 --reason 'not planned'\ngh issue close 12 -c fixed",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command:?}");
        assert_eq!(calls.len(), 1, "{command:?}: {calls:?}");
    }
}

#[test]
fn a_repo_flag_before_the_subcommand_or_a_gh_repo_prefix_names_the_repository() {
    let f = Fixture::new();
    for command in [
        "gh -R acme/widgets issue close 12",
        "gh issue -R acme/widgets close 12",
        "gh issue --repo=acme/widgets close 12 --reason completed",
        "GH_REPO=acme/widgets gh issue close 12",
        "env GH_REPO=acme/widgets gh issue close 12",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert!(
            calls[0].ends_with("-R acme/widgets"),
            "{command}: {calls:?}"
        );
    }
    let (stdout, calls) = f.run(
        "gh -R acme/widgets issue close 12 --reason 'not planned'",
        red_runs(),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty());
}

#[test]
fn gh_api_setting_an_issue_closed_is_a_completed_close() {
    let f = Fixture::new();
    for (command, repo) in [
        (
            "gh api -X PATCH repos/acme/widgets/issues/12 -f state=closed",
            Some("acme/widgets"),
        ),
        (
            "gh api --method=PATCH /repos/acme/widgets/issues/12 --field 'state=closed'",
            Some("acme/widgets"),
        ),
        (
            "gh api repos/{owner}/{repo}/issues/12 --raw-field=state=closed -X PATCH",
            None,
        ),
        (
            "gh api -XPATCH repos/acme/widgets/issues/12 -Fstate=closed",
            Some("acme/widgets"),
        ),
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
        match repo {
            Some(repo) => assert!(calls[0].ends_with(&format!("-R {repo}")), "{calls:?}"),
            None => assert!(!calls[0].contains("-R"), "{calls:?}"),
        }
    }
    for command in [
        "gh api -X PATCH repos/acme/widgets/issues/12 -f state=closed -f state_reason=not_planned",
        "gh api -X PATCH repos/acme/widgets/issues/12 -f state=open",
        "gh api repos/acme/widgets/issues/12",
        "gh api -X PATCH repos/acme/widgets/pulls/12 -f state=closed",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn a_guard_failure_denies_the_close_instead_of_letting_it_run() {
    let f = Fixture::new();
    let gone = f.root.join("removed-worktree");
    let event = f.event("gh issue close 12", &gone).to_string();
    let (stdout, _) = f.run_raw(&event, &[("FAKE_RUNS", green().to_string())]);
    assert!(denial(&stdout).contains("issue-close guard"), "{stdout}");

    let (stdout, _) = f.run("gh issue close 12", json!({"runs": []}), None);
    assert!(denial(&stdout).contains("issue-close guard"), "{stdout}");

    let (stdout, _) = f.run_raw(
        "{\"tool_input\": {\"command\": \"gh issue close 12\"",
        &[("FAKE_RUNS", green().to_string())],
    );
    assert!(denial(&stdout).contains("issue-close guard"), "{stdout}");

    let (stdout, _) = f.run_raw("not json at all", &[]);
    assert_eq!(stdout, "");
}

#[test]
fn a_gh_call_past_the_deadline_denies_the_close() {
    let f = Fixture::new();
    let event = f
        .event("gh issue close 12", &f.root.join("repo"))
        .to_string();
    let started = std::time::Instant::now();
    let (stdout, _) = f.run_raw(
        &event,
        &[
            ("FAKE_RUNS", green().to_string()),
            ("FAKE_GH_HANG", "1".to_owned()),
            ("ISSUE_CLOSE_GUARD_DEADLINE_S", "1".to_owned()),
        ],
    );
    assert!(denial(&stdout).contains("in time"), "{stdout}");
    assert!(started.elapsed() < std::time::Duration::from_secs(15));
}

#[test]
fn one_repository_and_commit_is_checked_once() {
    let f = Fixture::new();
    let (stdout, calls) = f.run(
        "gh issue close 12\ngh issue close 13 && gh issue close 14",
        green(),
        None,
    );
    assert_eq!(stdout, "");
    assert_eq!(calls.len(), 1, "{calls:?}");
}

#[test]
fn a_continued_line_keeps_its_flags_with_the_close() {
    let f = Fixture::new();
    let (stdout, calls) = f.run(
        "gh issue close 5 \\\n  --reason \"not planned\"",
        red_runs(),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");

    let (stdout, calls) = f.run("gh issue close 5 \\\n  -R acme/widgets", red_runs(), None);
    assert!(denial(&stdout).contains("Check: failure"));
    assert!(calls[0].ends_with("-R acme/widgets"), "{calls:?}");

    let command = format!("gh issue close 5 \\\n  --comment \"fixed in {}\"", f.landed);
    let (stdout, calls) = f.run(&command, green(), None);
    assert_eq!(stdout, "");
    assert!(
        calls[0].contains(&format!("--commit {} ", f.landed)),
        "{calls:?}"
    );
}

#[test]
fn gh_api_sending_an_issue_a_json_body_is_a_completed_close() {
    let f = Fixture::new();
    for command in [
        "gh api repos/acme/widgets/issues/5 -X PATCH --input - <<'EOF'\n{\"state\":\"closed\"}\nEOF",
        "echo '{\"state\":\"closed\"}' | gh api repos/acme/widgets/issues/5 --method PATCH --input -",
        "gh api repos/acme/widgets/issues/5 --input body.json",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert!(
            calls[0].ends_with("-R acme/widgets"),
            "{command}: {calls:?}"
        );
    }
    for command in [
        "gh api repos/acme/widgets/issues/5/comments --input body.json",
        "gh api -X GET repos/acme/widgets/issues/5 --input body.json",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn full_api_urls_placeholders_upper_case_states_and_hashes_are_read() {
    let f = Fixture::new();
    for (command, repo) in [
        (
            "gh api -X PATCH https://api.github.com/repos/acme/widgets/issues/5 -f state=closed",
            Some("acme/widgets"),
        ),
        (
            "gh api -X PATCH repos/acme/widgets/issues/5 -f state=CLOSED",
            Some("acme/widgets"),
        ),
        (
            "gh api -X PATCH repos/:owner/:repo/issues/5 -f state=closed",
            None,
        ),
        (
            "gh api graphql -f query='mutation { updateIssue(input: {id: \"I_1\", state: CLOSED}) { issue { id } } }'",
            None,
        ),
        (
            "GH api graphql -f query='mutation { CLOSEISSUE(input: {issueId: \"I_1\"}) { clientMutationId } }'",
            None,
        ),
        (
            "gh issue close 5 -c done#3 -R acme/widgets",
            Some("acme/widgets"),
        ),
        (
            "gh issue close 5 -c \"#12 covers it\" -R acme/widgets",
            Some("acme/widgets"),
        ),
        ("gh issue close 5 # --reason \"not planned\"", None),
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
        match repo {
            Some(repo) => assert!(
                calls[0].ends_with(&format!("-R {repo}")),
                "{command}: {calls:?}"
            ),
            None => assert!(!calls[0].contains("-R"), "{command}: {calls:?}"),
        }
    }
}

#[test]
fn an_expired_deadline_starts_no_child() {
    let f = Fixture::new();
    let git_log = f.root.join("git.log");
    let event = f
        .event("gh issue close 12", &f.root.join("repo"))
        .to_string();
    let (stdout, calls) = f.run_raw(
        &event,
        &[
            ("FAKE_RUNS", green().to_string()),
            ("FAKE_GIT_LOG", git_log.display().to_string()),
            ("ISSUE_CLOSE_GUARD_DEADLINE_S", "0".to_owned()),
        ],
    );
    assert!(denial(&stdout).contains("in time"), "{stdout}");
    assert!(calls.is_empty(), "{calls:?}");
    support::holds_for(
        "no git started past the deadline",
        std::time::Duration::from_secs(1),
        || !git_log.exists(),
    );
}

#[test]
fn a_backslash_newline_joins_the_words_it_splits() {
    let f = Fixture::new();
    let (stdout, calls) = f.run("gh issue cl\\\nose 5", red_runs(), None);
    assert!(denial(&stdout).contains("Check: failure"), "{stdout}");
    assert_eq!(calls.len(), 1, "{calls:?}");

    let (stdout, calls) = f.run(
        "gh issue close 5 --re\\\nason \"not planned\"",
        red_runs(),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn graphql_bodies_from_files_or_variables_are_completed_closes() {
    let f = Fixture::new();
    for command in [
        "gh api graphql --input mutation.json",
        "gh api graphql -F query=@m.graphql",
        "gh api graphql -f query='mutation($s: IssueState!) { updateIssue(input: {id: \"I_1\", state: $s}) { issue { id } } }' -f s=CLOSED",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
    }
    let (stdout, calls) = f.run(
        "gh api graphql -f query='query { viewer { login } }'",
        red_runs(),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn short_flags_with_an_equals_sign_keep_their_values() {
    let f = Fixture::new();
    let (stdout, calls) = f.run(
        "gh api -X PATCH repos/acme/widgets/issues/5 -f=state=closed",
        red_runs(),
        None,
    );
    assert!(denial(&stdout).contains("Check: failure"), "{stdout}");
    assert!(calls[0].ends_with("-R acme/widgets"), "{calls:?}");

    let (stdout, calls) = f.run(
        "gh api -X=GET repos/acme/widgets/issues/5 --input body.json",
        red_runs(),
        None,
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn heredoc_bodies_and_unparsed_text_that_runs_no_gh_pass() {
    let f = Fixture::new();
    for command in [
        "cat <<'EOF' > notes.md\nWe can't use gh api to close issues here.\nEOF",
        "cat <<-EOF\n\tDon't run gh issue close yet.\n\tEOF\necho done",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
    for command in [
        "cat <<'EOF' > notes.md\nWe can't use gh api here.\nEOF\ngh issue close 5",
        "gh api repos/acme/widgets/issues/5 -f state=closed -f note='oops",
        "echo don't run gh api here",
    ] {
        let (stdout, _) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("issue-close guard"), "{command}");
    }
}

#[test]
fn a_heredoc_inside_a_command_substitution_is_part_of_the_argument() {
    let f = Fixture::new();
    for command in [
        "gh api graphql -f query=\"$(cat <<'EOF'\nmutation { closeIssue(input: {issueId: \"I_1\"}) { issue { id } } }\nEOF\n)\"",
        "gh api graphql -f query=\"$(cat <<'EOF'\nmutation { updateIssue(input: {id: \"I_1\", state: CLOSED}) { issue { id } } }\nEOF\n)\"",
        "gh api graphql -f query=\"$(cat m.graphql)\"",
        "gh api graphql -f query=`cat m.graphql`",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
    }
    let command = format!(
        "gh issue close 5 --comment \"$(cat <<'EOF'\nFixed in {} on main.\nEOF\n)\"",
        &f.landed[..12]
    );
    let (stdout, calls) = f.run(&command, green(), None);
    assert_eq!(stdout, "");
    assert!(
        calls[0].contains(&format!("--commit {} ", f.landed)),
        "{calls:?}"
    );
}

#[test]
fn an_unreadable_command_naming_gh_outside_heredoc_data_is_denied() {
    let f = Fixture::new();
    for prefix in [
        "sudo -u bot gh issue close 5",
        "timeout 30 gh issue close 5",
        "nice gh issue close 5",
        "echo 5 | xargs gh issue close",
        "( gh issue close 5 )",
        "{ gh issue close 5; }",
        "! gh issue close 5",
        "if true; then gh issue close 5; fi",
        "for i in 5; do gh issue close $i; done",
        "GH_REPO=acme/widgets gh issue close 5",
        "/opt/homebrew/bin/gh issue close 5",
    ] {
        let command = format!("{prefix}\necho \"oops");
        let (stdout, calls) = f.run(&command, green(), None);
        assert!(
            denial(&stdout).contains("can't read the command"),
            "{command}"
        );
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
}

#[test]
fn a_heredoc_fed_to_a_shell_is_read_as_commands() {
    let f = Fixture::new();
    for command in [
        "bash <<'EOF'\ngh issue close 5\nEOF",
        "sh <<EOF\ngh issue close 5 -c 'done'\nEOF",
        "ssh host <<'EOF'\necho don't\ngh issue close 5\nEOF",
    ] {
        let (stdout, _) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("issue-close guard"), "{command}");
    }
}

#[test]
fn apostrophes_in_heredoc_prose_cannot_hide_a_close_between_heredocs() {
    let f = Fixture::new();
    for command in [
        "gh issue comment 5 --body-file - <<'EOF'\nI can't reproduce this on main.\nEOF\ngh issue close 5\ngh issue comment 6 --body-file - <<'EOF'\nWon't fix: out of scope.\nEOF",
        "gh issue comment 5 --body \"$(cat <<'EOF'\nDidn't reproduce.\nEOF\n)\"\ngh issue close 5\ngh issue comment 6 --body \"$(cat <<'EOF'\nWon't fix.\nEOF\n)\"",
        "cat <<'EOF' \\\n  | bash\ngh issue close 5\nEOF",
        "\"$SHELL\" -s <<'EOF'\ngh issue close 5\nEOF",
        "cat <<EOF > notes.md\nclosed: $(gh issue close 5)\nEOF",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert!(denial(&stdout).contains("Check: failure"), "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
    }
}

#[test]
fn heredoc_prose_beside_a_command_that_closes_nothing_or_not_planned_passes() {
    let f = Fixture::new();
    for command in [
        "gh issue comment 5 --body-file - <<'EOF'\nCan't reproduce; closing.\nEOF\ngh issue close 5 -r \"not planned\"",
        "gh pr create --title \"Close leaked fds\" --body-file - <<'EOF'\nIt's fixed.\nEOF",
        "gh pr create --title \"Close stale sockets\" --body \"$(cat <<'EOF'\nAdds a \"grace period.\nEOF\n)\"",
        "gh api graphql -f query='query($o:String!){ repository(owner:$o,name:\"r\"){ id } }' -f o=\"$(gh repo view --json owner -q .owner.login)\"",
    ] {
        let (stdout, calls) = f.run(command, red_runs(), None);
        assert_eq!(stdout, "", "{command}");
        assert!(calls.is_empty(), "{command}: {calls:?}");
    }
    let command = format!(
        "gh issue close 5 --comment \"$(cat <<'EOF'\nFixed in {}; it's on main.\nEOF\n)\"",
        &f.landed[..10]
    );
    let (stdout, calls) = f.run(&command, green(), None);
    assert_eq!(stdout, "");
    assert!(
        calls[0].contains(&format!("--commit {} ", f.landed)),
        "{calls:?}"
    );
}

fn labeled_main_red() -> String {
    json!({"labels": [{"name": "bug"}, {"name": "main-red"}]}).to_string()
}

#[test]
fn closing_a_main_red_issue_needs_green_main_ci_whatever_the_reason() {
    let f = Fixture::new();
    let views = f.root.join("views.log");
    for command in [
        "gh issue close 7 --reason \"not planned\"",
        "gh issue close 7 -R acme/widgets -r 'not planned'",
        "gh api -X PATCH repos/acme/widgets/issues/7 -f state=closed -f state_reason=not_planned",
    ] {
        let event = f.event(command, &f.root.join("repo")).to_string();
        let red_env = [
            ("FAKE_RUNS", red_runs().to_string()),
            ("FAKE_LABELS", labeled_main_red()),
            ("FAKE_VIEW_LOG", views.display().to_string()),
        ];
        let (stdout, calls) = f.run_raw(&event, &red_env);
        let reason = denial(&stdout);
        assert!(
            reason.contains("#7 is labeled main-red"),
            "{command}: {reason}"
        );
        assert!(reason.contains("Check: failure"), "{command}: {reason}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
        let viewed = fs::read_to_string(&views).unwrap();
        assert!(
            viewed.lines().last().unwrap().starts_with("issue view 7 "),
            "{viewed}"
        );
        if command.contains("acme/widgets") {
            assert!(
                viewed.lines().last().unwrap().ends_with("-R acme/widgets"),
                "{viewed}"
            );
        }

        let green_env = [
            ("FAKE_RUNS", green().to_string()),
            ("FAKE_LABELS", labeled_main_red()),
        ];
        let (stdout, calls) = f.run_raw(&event, &green_env);
        assert_eq!(stdout, "", "{command}");
        assert_eq!(calls.len(), 1, "{command}: {calls:?}");
    }
}

#[test]
fn a_not_planned_close_denies_when_the_labels_cannot_be_read_and_passes_without_main_red() {
    let f = Fixture::new();
    let event = f
        .event(
            "gh issue close 7 --reason 'not planned'",
            &f.root.join("repo"),
        )
        .to_string();
    let (stdout, calls) = f.run_raw(
        &event,
        &[
            ("FAKE_RUNS", green().to_string()),
            ("FAKE_VIEW_ERROR", "HTTP 401: Bad credentials".to_owned()),
        ],
    );
    assert!(denial(&stdout).contains("HTTP 401"), "{stdout}");
    assert!(calls.is_empty(), "{calls:?}");

    let (stdout, calls) = f.run_raw(
        &event,
        &[
            ("FAKE_RUNS", red_runs().to_string()),
            (
                "FAKE_LABELS",
                json!({"labels": [{"name": "bug"}]}).to_string(),
            ),
        ],
    );
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn a_not_planned_graphql_close_of_an_unknown_issue_needs_green_main_ci() {
    let f = Fixture::new();
    let (stdout, calls) = f.run(
        "gh api graphql -f query='mutation { closeIssue(input: {issueId: \"I_1\", stateReason: NOT_PLANNED}) { issue { id } } }'",
        red_runs(),
        None,
    );
    assert!(denial(&stdout).contains("Check: failure"), "{stdout}");
    assert_eq!(calls.len(), 1, "{calls:?}");
}

#[test]
fn publication_guard_checks_agent_gh_before_running_the_publisher() {
    let f = Fixture::new();
    let publisher = f.root.join("bin/agent-gh");
    let receipt = f.root.join("published");
    support::write_executable(
        &publisher,
        "#!/bin/sh\nprintf '%s' \"$5\" >> \"$RECEIPT\"\n",
    );
    let project = &f.root;
    fs::create_dir_all(project.join("scripts")).unwrap();
    support::write_executable(
        project.join("scripts/gate-checks.sh"),
        format!("exec '{}' \"$@\"\n", support::gate_checks().display()),
    );
    let link = format!("https://{}/code/session_{}", "claude.ai", "0123");
    for body in ["ready".to_owned(), format!("ready\n{link}")] {
        let args = ["pr", "review", "4", "--body", &body];
        let command = format!("'{}' pr review 4 --body '{body}'", publisher.display());
        let event = f.event(&command, &f.root.join("repo")).to_string();
        let (decision, _) = wrapper(project, &event, &[]);
        if decision.is_empty() {
            assert!(
                Command::new(&publisher)
                    .args(args)
                    .env("RECEIPT", &receipt)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        if body == "ready" {
            assert!(decision.is_empty(), "{decision}");
        } else {
            assert!(denial(&decision).contains("review:2: agent session link"));
        }
    }
    assert_eq!(fs::read_to_string(receipt).unwrap(), "ready");
}

#[test]
fn publication_guard_distinguishes_parameter_expansions_from_literal_dollars() {
    let f = Fixture::new();
    for body in [r#""$BODY""#, r#""prefix ${BODY}""#, r#""$1""#] {
        let command = format!("gh pr review 4 --body {body}");
        let (decision, _) = f.run(&command, json!([]), None);
        assert!(denial(&decision).contains("can't read a body"));
    }
    for body in ["'$BODY'", r#""\$BODY""#, r#""cost $""#] {
        let (decision, _) = f.run(&format!("gh pr review 4 --body {body}"), json!([]), None);
        assert!(decision.is_empty(), "{body}: {decision}");
    }
}

#[test]
fn publication_guard_scans_decoded_json_values_on_their_body_lines() {
    let f = Fixture::new();
    let link = format!("https://{}/code/session_{}", "claude.ai", "0123");
    for (endpoint, payload) in [
        (
            "repos/a/b/pulls/4/reviews",
            json!({"comments": [{"body": format!("ready\n{link}")}]}),
        ),
        (
            "graphql",
            json!({"query": "mutation { addComment }", "variables": {"input": {"body": format!("ready\n{link}")}}}),
        ),
    ] {
        let encoded = payload
            .to_string()
            .replace("claude", r"\u0063laude")
            .replace("mutation", r"mut\u0061tion");
        fs::write(f.root.join("repo/input.json"), encoded).unwrap();
        let (decision, _) = f.run(
            &format!("gh api {endpoint} --input input.json"),
            green(),
            None,
        );
        assert!(denial(&decision).contains("body:2: agent session link"));
    }
}

#[test]
fn a_bot_review_with_a_session_link_is_refused_and_a_clean_comment_is_allowed() {
    let f = Fixture::new();
    let (stdout, calls) = f.run("gh issue comment 12 --body 'close soon'", json!([]), None);
    assert_eq!(stdout, "");
    assert!(calls.is_empty(), "{calls:?}");

    let link = format!("https://{}/code/session_{}", "claude.ai", "0123");
    let command = format!("gh pr review 4 --body 'looks fine\n{link}'");
    let (stdout, calls) = f.run(&command, json!([]), None);
    let reason = denial(&stdout);
    assert!(reason.contains("review:2: agent session link"), "{reason}");
    assert!(!reason.contains(&link), "{reason}");
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn an_unreadable_graphql_query_is_denied_when_main_ci_is_green() {
    let f = Fixture::new();
    for command in [
        "gh api graphql --input -",
        "gh api graphql -F query=@-",
        "gh api graphql -f query=\"$(cat mut.graphql)\"",
        "gh api graphql -F query=@missing-d06c-query.graphql",
    ] {
        let (stdout, calls) = f.run(command, green(), None);
        assert!(!stdout.is_empty(), "{command} was allowed on green main CI");
        let reason = denial(&stdout);
        assert!(reason.contains("can't read a body"), "{command}: {reason}");
        assert!(!calls.is_empty(), "{command}: {calls:?}");
    }
}
