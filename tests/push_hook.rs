#![cfg(unix)]
//! Git's `pre-push` hook as LangSpan installs it (ADR 0007), run by real
//! pushes to a local bare repository from a throwaway home. `git push -n` runs
//! the hook too, so most cases change nothing. Git before 2.54 gets the hook
//! as a file, and then the cases about Git's settings do not apply.

mod support;

use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use support::git;

struct Fixture {
    base: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    Agent,
    Person,
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn executable(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Fixture {
    /// `work` on `feat`, a commit ahead of `origin/feat`; `old` is a commit
    /// behind both, and `origin/HEAD` names `main`.
    fn without_hook() -> Self {
        let base = support::scratch_dir("ls-pushhook");
        let fixture = Self { base };
        let work = fixture.work();
        fs::write(fixture.settings(), "[user]\n\tname = t\n").unwrap();
        git(
            &fixture.base,
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(&fixture.base, &["init", "-q", "-b", "main", "work"]);
        git(&work, &["remote", "add", "origin", "../origin.git"]);
        let commit = |name: &str| git(&work, &["commit", "-q", "--allow-empty", "-m", name]);
        commit("one");
        git(&work, &["branch", "old"]);
        commit("two");
        git(&work, &["push", "-q", "origin", "main", "main:feat"]);
        git(&work, &["remote", "set-head", "origin", "main"]);
        git(&work, &["switch", "-q", "-c", "feat"]);
        commit("three");
        fixture
    }

    fn new() -> Self {
        let fixture = Self::without_hook();
        let output = fixture.langspan(&["git-hook", "install", "pre-push", "--apply"]);
        assert!(output.status.success(), "{}", said(&output));
        fixture
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn settings(&self) -> PathBuf {
        self.base.join("gitconfig")
    }

    /// Whether this Git runs the hook from its settings.
    fn configured(&self) -> bool {
        fs::read_to_string(self.settings())
            .unwrap()
            .contains("hook \"langspan\"")
    }

    fn environment(&self, command: &mut Command, by: By) {
        let host = match by {
            By::Agent => std::process::id().to_string(),
            By::Person => String::new(),
        };
        for marker in ["CLAUDECODE", "CODEX_THREAD_ID", "GROK_AGENT", "AI_AGENT"] {
            command.env_remove(marker);
        }
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.settings())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", host);
    }

    fn langspan(&self, arguments: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        self.environment(&mut command, By::Person);
        command
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(arguments)
            .arg("--root")
            .arg(self.work())
            .output()
            .unwrap()
    }

    fn command(&self, by: By, dir: &Path, before: &[&str], arguments: &[&str]) -> Command {
        let mut command = Command::new("git");
        self.environment(&mut command, by);
        command
            .arg("-C")
            .arg(dir)
            .args(before)
            .arg("push")
            .args(arguments);
        command
    }

    fn push(&self, by: By, arguments: &[&str]) -> Output {
        self.command(by, &self.work(), &[], arguments)
            .output()
            .unwrap()
    }

    fn remote(&self, branch: &str) -> String {
        let name = format!("refs/heads/{branch}");
        git(
            &self.base.join("origin.git"),
            &["for-each-ref", "--format=%(subject)", &name],
        )
        .trim()
        .to_owned()
    }

    /// Someone else's commit on the remote's `main`, not fetched here.
    fn move_main(&self) {
        git(&self.base, &["clone", "-q", "origin.git", "other"]);
        let other = self.base.join("other");
        git(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        git(&other, &["push", "-q", "origin", "HEAD:main"]);
    }

    fn shell_hook(&self, command: &str) -> String {
        let event = json!({
            "session_id": "00000000-0000-4000-8000-00000000000a",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_use_id": "toolu_1",
            "cwd": self.work(),
            "tool_input": {"command": command},
        });
        let state = self.base.join("state");
        let mut hook = support::hook_command(&state, "claude-code", "app", &self.work(), &[]);
        self.environment(&mut hook, By::Person);
        String::from_utf8(support::hook_output(&mut hook, &event).stdout).unwrap()
    }
}

const ROUTED: &str = "LangSpan: push routed to landing.";
const REFUSED: &str = "LangSpan: push refused.";

#[test]
fn an_agents_push_is_judged_by_the_refs_git_would_update_and_a_persons_never() {
    let f = Fixture::new();
    let lands =
        "--onto main --name CHECK refs/heads/feat --apply --rebase --check-again -- TEST_COMMAND`";
    for (arguments, says) in [
        (&["origin", "feat:main"][..], &[ROUTED, lands][..]),
        (&["origin", "HEAD:refs/heads/main"], &[ROUTED, lands]),
        (&["../origin.git", "feat:main"], &[ROUTED, lands]),
        (
            &["origin", "feat:main", "feat:new"],
            &[ROUTED, "other refs"],
        ),
        (&["-f", "origin", "old:main"], &[ROUTED, "This push forces"]),
        (&["origin", ":main"], &[ROUTED, "would delete main"]),
        (&["origin", ":feat"], &[REFUSED, "deletes feat"]),
        (&["--delete", "origin", "feat"], &[REFUSED, "deletes feat"]),
        (
            &["--prune", "origin", "refs/heads/x*:refs/heads/f*"],
            &[REFUSED, "deletes feat"],
        ),
        (&["-f", "origin", "old:feat"], &[REFUSED, "would drop"]),
        (&["origin", "+old:feat"], &[REFUSED, "would drop"]),
        (
            &["--force-with-lease", "origin", "old:feat"],
            &[REFUSED, "would drop"],
        ),
    ] {
        let dry: Vec<&str> = [&["-n"], arguments].concat();
        let output = f.push(By::Agent, &dry);
        let text = said(&output);
        assert!(!output.status.success(), "{arguments:?} passed");
        for expected in says {
            assert!(text.contains(expected), "{arguments:?}: {text}");
        }
        let person = f.push(By::Person, &dry);
        assert!(person.status.success(), "{arguments:?}: {}", said(&person));
    }
    for arguments in [
        &["origin", "feat"][..],
        &["origin", "feat:new"],
        &["origin", "old:older"],
        &["-f", "origin", "feat"],
        &["origin", "feat", "main"],
        &["origin", "feat:refs/tags/v1"],
    ] {
        let output = f.push(By::Agent, &[&["-n"], arguments].concat());
        assert!(output.status.success(), "{arguments:?}: {}", said(&output));
    }
}

#[test]
fn a_second_name_for_the_remote_does_not_hide_its_default_branch() {
    let f = Fixture::new();
    git(&f.work(), &["remote", "add", "copy", "../origin.git"]);
    let named = f.push(By::Agent, &["-n", "copy", "feat:main"]);
    assert!(said(&named).contains(ROUTED), "{}", said(&named));
    let before = ["-c", "remote.x.url=../origin.git"];
    let on_the_line = f
        .command(By::Agent, &f.work(), &before, &["-n", "x", "feat:main"])
        .output()
        .unwrap();
    assert!(
        said(&on_the_line).contains(ROUTED),
        "{}",
        said(&on_the_line)
    );
}

#[test]
fn a_refused_push_changes_nothing_and_an_allowed_one_arrives() {
    let f = Fixture::new();
    assert!(!f.push(By::Agent, &["origin", "feat:main"]).status.success());
    assert_eq!(f.remote("main"), "two");
    assert!(f.push(By::Agent, &["origin", "feat"]).status.success());
    assert_eq!(f.remote("feat"), "three");
}

#[test]
fn a_moved_main_pushed_beside_ones_own_branch_is_left_to_git() {
    let f = Fixture::new();
    f.move_main();
    let both = ["origin", "main", "feat"];
    git(&f.work(), &["branch", "-f", "main", "feat"]);
    let unfetched = f.push(By::Agent, &both);
    assert!(said(&unfetched).contains(ROUTED), "{}", said(&unfetched));
    assert_eq!(f.remote("feat"), "two", "nothing goes");
    git(&f.work(), &["fetch", "-q", "origin"]);
    let fetched = f.push(By::Agent, &both);
    let text = said(&fetched);
    assert!(
        !fetched.status.success() && !text.contains("LangSpan"),
        "{text}"
    );
    assert!(text.contains("non-fast-forward"), "{text}");
    assert_eq!(
        (f.remote("main"), f.remote("feat")),
        ("theirs".into(), "three".into())
    );
}

#[test]
fn a_woken_session_pushes_nothing_not_even_where_the_repository_allows_it() {
    let f = Fixture::new();
    git(
        &f.work(),
        &["config", "langspan.defaultBranchPush", "direct"],
    );
    let push = |wake: Option<&str>| {
        let mut command = f.command(By::Agent, &f.work(), &[], &["-n", "origin", "feat"]);
        wake.map(|wake| command.env("LANGSPAN_WAKE_ID", wake));
        command.output().unwrap()
    };
    let woken = push(Some("w-1"));
    assert!(!woken.status.success());
    assert!(said(&woken).contains("wake w-1"), "{}", said(&woken));
    assert!(push(None).status.success());
}

#[test]
fn a_repository_may_allow_direct_pushes_and_a_landing_has_its_own_pass() {
    let f = Fixture::new();
    let arguments = ["-n", "origin", "feat:main"];
    let checked = ["-c", "hook.langspan.enabled=false"];
    let landing = f
        .command(By::Agent, &f.work(), &checked, &arguments)
        .output()
        .unwrap();
    assert!(landing.status.success(), "{}", said(&landing));
    assert!(!f.push(By::Agent, &arguments).status.success());
    git(
        &f.work(),
        &["config", "langspan.defaultBranchPush", "direct"],
    );
    assert!(f.push(By::Agent, &arguments).status.success());
}

#[test]
fn the_hook_covers_worktrees_and_clones_beside_a_repositorys_own() {
    let f = Fixture::new();
    if !f.configured() {
        return;
    }
    let ran = f.base.join("own-ran");
    let own = format!("#!/bin/sh\ntouch '{}'\n", ran.display());
    executable(&f.work().join(".git/hooks/pre-push"), &own);
    git(&f.work(), &["worktree", "add", "-q", "../tree", "old"]);
    git(&f.base, &["clone", "-q", "origin.git", "clone"]);
    for dir in ["work", "tree", "clone"] {
        let dir = f.base.join(dir);
        let pushed = |arguments: &[&str]| {
            let mut command = f.command(By::Agent, &dir, &[], arguments);
            command.output().unwrap()
        };
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "more"]);
        let refused = pushed(&["-n", "origin", "HEAD:main", "-f"]);
        assert!(
            said(&refused).contains(ROUTED),
            "{}: {}",
            dir.display(),
            said(&refused)
        );
        assert!(pushed(&["-n", "origin", "HEAD:new"]).status.success());
    }
    assert!(ran.exists(), "the repository's own hook still runs");
    let husky = f.base.join("husky");
    fs::create_dir(&husky).unwrap();
    git(
        &f.work(),
        &["config", "core.hooksPath", husky.to_str().unwrap()],
    );
    let refused = f.push(By::Agent, &["-n", "origin", "feat:main"]);
    assert!(said(&refused).contains(ROUTED), "{}", said(&refused));
    executable(&husky.join("pre-push"), "#!/bin/sh\nexit 1\n");
    let own_says_no = f.push(By::Agent, &["-n", "origin", "feat"]);
    assert!(
        !own_says_no.status.success(),
        "a repository's own refusal stands"
    );
}

#[test]
fn removing_the_hook_restores_the_settings_and_a_lost_program_stops_nobody() {
    let f = Fixture::without_hook();
    let before = fs::read_to_string(f.settings()).unwrap();
    let change = |action: &str| f.langspan(&["git-hook", action, "pre-push", "--apply"]);
    let dry = f.langspan(&["git-hook", "install", "pre-push"]);
    assert!(
        dry.status.success() && !f.configured(),
        "a dry run writes nothing"
    );
    assert!(change("install").status.success());
    if !f.configured() {
        return;
    }
    let settings = fs::read_to_string(f.settings()).unwrap();
    let lost = settings.replace(env!("CARGO_BIN_EXE_langspan"), "/nowhere/langspan");
    assert_ne!(lost, settings);
    fs::write(f.settings(), &lost).unwrap();
    let passed = f.push(By::Agent, &["-n", "origin", "feat:main"]);
    assert!(passed.status.success(), "{}", said(&passed));
    assert!(
        said(&passed).contains("check did not run"),
        "{}",
        said(&passed)
    );
    assert!(
        change("install").status.success(),
        "installs over an old entry"
    );
    assert_eq!(fs::read_to_string(f.settings()).unwrap(), settings);
    assert!(change("remove").status.success());
    assert_eq!(fs::read_to_string(f.settings()).unwrap(), before);
}

#[test]
fn install_and_uninstall_set_and_remove_the_hook_for_the_home() {
    let f = Fixture::without_hook();
    let home = f.base.join("home");
    fs::create_dir(&home).unwrap();
    let settings = home.join(".gitconfig");
    fs::write(&settings, "[user]\n\tname = t\n").unwrap();
    let run = |action: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        f.environment(&mut command, By::Person);
        let output = command
            .args([action, "--apply", "--home"])
            .arg(&home)
            .args(
                ["--hosts", "claude-code"]
                    .iter()
                    .take(if action == "install" { 2 } else { 0 }),
            )
            .output()
            .unwrap();
        assert!(output.status.success(), "{action}: {}", said(&output));
        let text = String::from_utf8(output.stdout).unwrap();
        (text, fs::read_to_string(&settings).unwrap())
    };
    let (text, installed) = run("install");
    assert_eq!(
        text.contains("Git 2.54 or later is needed"),
        !Fixture::new().configured(),
        "{text}"
    );
    assert!(installed.contains("git-hook run pre-push"), "{installed}");
    assert_eq!(
        run("install").1,
        installed,
        "a second install changes nothing"
    );
    assert_eq!(run("uninstall").1, "[user]\n\tname = t\n");
}

#[test]
fn the_shell_hook_refuses_a_push_only_while_nothing_would_judge_it() {
    let f = Fixture::without_hook();
    let push = "git push origin feat";
    let missing = f.shell_hook(push);
    assert!(missing.contains("\"deny\""), "{missing}");
    assert!(
        missing.contains("git-hook install pre-push --apply"),
        "{missing}"
    );
    assert!(!f.shell_hook("echo 'git push'").contains("\"deny\""));
    assert!(
        f.langspan(&["git-hook", "install", "pre-push", "--apply"])
            .status
            .success()
    );
    assert!(!f.shell_hook(push).contains("\"deny\""));
    let round = f.shell_hook("git push --no-verify origin feat");
    assert!(
        round.contains("\"deny\"") && round.contains("--no-verify"),
        "{round}"
    );
    git(&f.work(), &["config", "hook.langspan.enabled", "false"]);
    assert!(f.shell_hook(push).contains("\"deny\""), "turned off here");
    git(
        &f.work(),
        &["config", "langspan.defaultBranchPush", "direct"],
    );
    assert!(!f.shell_hook(push).contains("\"deny\""));
}

#[test]
fn an_own_hook_file_is_never_replaced() {
    let f = Fixture::without_hook();
    let own = f.work().join(".git/hooks/pre-push");
    executable(&own, "#!/bin/sh\nexit 0\n");
    let output = f.langspan(&["git-hook", "install", "pre-push", "--apply"]);
    assert_eq!(fs::read_to_string(&own).unwrap(), "#!/bin/sh\nexit 0\n");
    if f.configured() {
        return;
    }
    let text = said(&output);
    assert!(
        !output.status.success() && text.contains("git-hook run pre-push"),
        "{text}"
    );
    executable(&own, "#!/bin/sh\nlangspan git-hook run pre-push \"$@\"\n");
    assert!(
        !f.shell_hook("git push").contains("\"deny\""),
        "it calls the check"
    );
}

#[test]
fn uninstall_finds_the_hook_file_it_wrote_for_an_older_git() {
    let f = Fixture::new();
    if f.configured() {
        return;
    }
    let file = f.work().join(".git/hooks/pre-push");
    assert!(file.exists());
    let home = f.base.join("home");
    fs::create_dir(&home).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    f.environment(&mut command, By::Person);
    let output = command
        .args(["uninstall", "--apply", "--home"])
        .arg(&home)
        .arg("--state-dir")
        .arg(f.base.join("state"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", said(&output));
    assert!(!file.exists());
}
