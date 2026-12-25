#![cfg(unix)]
//! Git's `pre-push` hook as LangSpan installs it (ADR 0007), run by real
//! pushes to a local bare repository from a throwaway home. `git push -n` runs
//! the hook too, so most cases change nothing. Git before 2.54 gets the hook
//! as a file, and then the cases about Git's settings do not apply.

use crate::{fixture_name, support};

use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use support::git;

struct Fixture {
    base: PathBuf,
    check_limit_ms: std::cell::Cell<&'static str>,
    budget_ms: std::cell::Cell<&'static str>,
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

impl Fixture {
    /// `work` on `feat`, a commit ahead of `origin/feat`; `old` is a commit
    /// behind both, and `origin/HEAD` names `main`.
    fn without_hook() -> Self {
        // Not the temporary folder: pushes there are not judged.
        Self::at(support::scratch_dir_in(
            Path::new("/var/tmp"),
            "ls-pushhook",
        ))
    }

    fn at(base: PathBuf) -> Self {
        let fixture = Self {
            base,
            check_limit_ms: "5000".into(),
            budget_ms: "4000".into(),
        };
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
        Self::without_hook().hooked()
    }

    fn hooked(self) -> Self {
        let fixture = self;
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

    fn configured(&self) -> bool {
        fs::read_to_string(self.settings())
            .unwrap()
            .contains("hook \"langspan\"")
    }

    /// Whether this Git runs hooks named in settings.
    fn runs_settings_hooks(&self) -> bool {
        let mut listed = Command::new("git");
        self.environment(&mut listed, By::Person);
        let listed = listed
            .args(["hook", "list", "pre-push"])
            .current_dir(self.work());
        String::from_utf8_lossy(&listed.output().unwrap().stdout).contains("langspan")
    }

    fn environment(&self, command: &mut Command, by: By) {
        let host = match by {
            By::Agent => std::process::id().to_string(),
            By::Person => String::new(),
        };
        for marker in support::WHAT_AN_AGENT_SETS {
            command.env_remove(marker);
        }
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.settings())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", host);
    }

    fn langspan(&self, arguments: &[&str]) -> Output {
        self.langspan_with(arguments, &std::env::var("PATH").unwrap())
    }

    fn langspan_with(&self, arguments: &[&str], path: &str) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        self.environment(&mut command, By::Person);
        command
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(arguments)
            .arg("--root")
            .arg(self.work())
            .env("PATH", path)
            .output()
            .unwrap()
    }

    /// The hook's own command, as Git runs it, with `input` for the refs.
    fn judge(&self, by: By, path: &str, input: &str) -> Output {
        self.judge_remote(by, path, input, ("origin", "../origin.git"))
    }

    fn judge_remote(&self, by: By, path: &str, input: &str, (remote, url): (&str, &str)) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        self.environment(&mut command, by);
        command
            .env("LANGSPAN_TEST_PUSH_CHECK_MS", self.check_limit_ms.get())
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(["git-hook", "run", "pre-push", "settings", remote, url])
            .current_dir(self.work())
            .env("PATH", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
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
        self.shell_hook_with(command, &std::env::var("PATH").unwrap())
    }

    /// The shell hook's answer in a host whose own `PATH` is `path`.
    fn shell_hook_with(&self, command: &str, path: &str) -> String {
        let (mut hook, event) = self.shell_hook_run(command, path);
        String::from_utf8(support::hook_output(&mut hook, &event).stdout).unwrap()
    }

    fn shell_hook_run(&self, command: &str, path: &str) -> (Command, serde_json::Value) {
        let event = json!({
            "session_id": "00000000-0000-4000-8000-00000000000a",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_use_id": "toolu_1",
            "cwd": self.work(),
            "tool_input": {"command": command},
        });
        let state = self.base.join("state");
        let budget = ["--budget-ms", self.budget_ms.get()];
        let mut hook = support::hook_command(&state, "claude-code", "app", &self.work(), &budget);
        self.environment(&mut hook, By::Person);
        hook.env("PATH", path)
            .env("LANGSPAN_TEST_PUSH_CHECK_MS", self.check_limit_ms.get());
        (hook, event)
    }
}

/// `PATH` with the system's Git first: on macOS an older one, which runs no
/// hook named in settings.
fn old_git_first() -> String {
    format!("/usr/bin:{}", std::env::var("PATH").unwrap())
}

const ROUTED: &str = "LangSpan: push routed to landing.";
const REFUSED: &str = "LangSpan: push refused.";

#[test]
fn an_agents_push_is_judged_by_the_refs_git_would_update_and_a_persons_never() {
    let f = Fixture::new();
    let lands = "Run `langspan land COMMIT...` with your commits";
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
        (&["origin", ":feat"], &[REFUSED, "delete feat"]),
        (&["--delete", "origin", "feat"], &[REFUSED, "delete feat"]),
        (
            &["--prune", "origin", "refs/heads/x*:refs/heads/f*"],
            &[REFUSED, "delete feat"],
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
fn a_push_a_projects_own_tests_make_between_throwaway_repositories_is_not_judged() {
    let f = Fixture::at(support::scratch_dir_in(
        &std::env::temp_dir(),
        "ls-pushhook",
    ))
    .hooked();
    let url = format!("file://{}", f.base.join("origin.git").display());
    for remote in ["origin", "../origin.git", &url] {
        let output = f.push(By::Agent, &["-n", remote, "feat:main"]);
        assert!(output.status.success(), "{remote}: {}", said(&output));
    }
    let kept = Fixture::new();
    let project = kept.base.join("origin.git");
    let from_a_copy = f.push(
        By::Agent,
        &["-n", "-f", project.to_str().unwrap(), "feat:main"],
    );
    assert!(
        said(&from_a_copy).contains(ROUTED),
        "a throwaway copy of a project that is kept: {}",
        said(&from_a_copy)
    );
    let to_a_copy = f.base.join("origin.git");
    let to_a_copy = kept.push(
        By::Agent,
        &["-n", "-f", to_a_copy.to_str().unwrap(), "feat:main"],
    );
    assert!(said(&to_a_copy).contains(ROUTED), "{}", said(&to_a_copy));
    let worktree = f.base.join("worktree");
    let worktree = worktree.to_str().unwrap();
    git(
        &kept.work(),
        &["worktree", "add", "-q", "--detach", worktree],
    );
    let into_kept = f.push(By::Agent, &["-n", worktree, ":feat"]);
    assert!(
        said(&into_kept).contains(REFUSED),
        "a throwaway worktree of a repository that is kept: {}",
        said(&into_kept)
    );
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
    let listed = Command::new("git")
        .args(["hook", "list", "pre-push"])
        .output();
    if listed.unwrap().status.code() == Some(129) {
        return;
    }
    let f = Fixture::new();
    let ran = f.base.join("own-ran");
    let own = format!("#!/bin/sh\ntouch '{}'\n", ran.display());
    support::write_prewarmed_executable(f.work().join(".git/hooks/pre-push"), &own);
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
    support::write_prewarmed_executable(husky.join("pre-push"), "#!/bin/sh\nexit 1\n");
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
    let settings = fs::read_to_string(f.settings()).unwrap();
    let program = fs::canonicalize(support::langspan_executable()).unwrap();
    let program = program.to_str().unwrap();
    let lost = settings.replace(program, "/nowhere/langspan");
    assert_ne!(lost, settings);
    fs::write(f.settings(), &lost).unwrap();
    let file = f.work().join(".git/hooks/pre-push");
    let lost = fs::read_to_string(&file).unwrap();
    fs::write(&file, lost.replace(program, "/nowhere/langspan")).unwrap();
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
    assert!(!file.exists());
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
    let (_, installed) = run("install");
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
    git(&f.work(), &["config", "--unset", "hook.langspan.enabled"]);
    git(
        &f.work(),
        &["config", "langspan.defaultBranchPush", "direct"],
    );
    assert!(!f.shell_hook(push).contains("\"deny\""));
}

/// Installing changes nothing about a check that a setting turns off, and a
/// file written anew would let the push through.
#[test]
fn a_check_turned_off_is_refused_by_the_name_of_its_setting() {
    for (value, file) in [("false", true), ("false", false), ("no", false)] {
        let f = Fixture::new();
        git(&f.work(), &["config", "hook.langspan.enabled", value]);
        if !file {
            fs::remove_file(f.work().join(".git/hooks/pre-push")).unwrap();
        }
        let push = || f.shell_hook("git push origin feat");
        let off = push();
        assert!(
            off.contains("\"deny\"") && off.contains("`hook.langspan.enabled`"),
            "{value} {file}: {off}"
        );
        assert!(!off.contains("git-hook install"), "{off}");
        git(&f.work(), &["config", "--unset", "hook.langspan.enabled"]);
        let on = push();
        assert!(!on.contains("\"deny\""), "{value} {file}: {on}");
    }
}

/// The Gits a shell on this machine may find.
fn gits() -> usize {
    let path = std::env::var_os("PATH").unwrap();
    let usual = ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from);
    let found: std::collections::BTreeSet<PathBuf> = std::env::split_paths(&path)
        .chain(usual)
        .filter_map(|dir| dir.join("git").canonicalize().ok())
        .collect();
    found.len()
}

/// The lines a refusal gives to put into an own hook.
fn lines_to_add(text: &str) -> String {
    let lines = text.lines().filter_map(|line| line.strip_prefix("    "));
    lines.map(|line| format!("{line}\n")).collect()
}

fn printed(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// With several Gits, or an old one, an own hook has to call the check; the
/// command says so each time and never reports success before that.
#[test]
fn an_own_hook_file_is_never_replaced_and_the_advice_ends_the_refusal() {
    let paths = [std::env::var("PATH").unwrap(), old_git_first()];
    let new = Fixture::new().runs_settings_hooks();
    for path in &paths {
        let f = Fixture::without_hook();
        let own = f.work().join(".git/hooks/pre-push");
        let mine = "echo own hook ran >&2\n";
        support::write_prewarmed_executable(&own, format!("#!/bin/sh\n{mine}"));
        let before = fs::read_to_string(&own).unwrap();
        let install = || f.langspan_with(&["git-hook", "install", "pre-push", "--apply"], path);
        let told = install();
        assert_eq!(fs::read_to_string(&own).unwrap(), before);
        if gits() == 1 && new {
            assert!(told.status.success(), "{}", said(&told));
            continue;
        }
        let lines = lines_to_add(&printed(&told));
        assert!(
            !told.status.success() && lines.contains("git-hook run pre-push"),
            "{path}: {}",
            said(&told)
        );
        support::write_new_executable(&own, format!("#!/bin/sh\n{lines}{mine}"));
        for path in &paths {
            let answer = f.shell_hook_with("git push origin feat", path);
            assert!(!answer.contains("\"deny\""), "{path}: {answer}");
            for (arguments, passes) in [
                (["-n", "origin", "feat"], true),
                (["-n", "origin", "feat:main"], false),
                (["-n", "origin", "origin/main:main"], true),
            ] {
                let mut push = f.command(By::Agent, &f.work(), &[], &arguments);
                let output = push.env("PATH", path).output().unwrap();
                let text = said(&output);
                assert_eq!(output.status.success(), passes, "{arguments:?}: {text}");
                assert_eq!(text.matches(ROUTED).count(), usize::from(!passes), "{text}");
                assert!(text.contains("own hook ran") || !passes, "{text}");
            }
        }
        assert!(install().status.success(), "{}", said(&install()));
    }
}

/// `core.hooksPath` may lead to a tracked folder, or one that many
/// repositories share.
#[test]
fn the_hook_file_is_written_only_inside_the_git_directory() {
    for (setting, link, inside) in [
        (Some("hooks"), None, false),
        (Some("../shared"), None, false),
        (Some(".git/own/hooks"), None, true),
        (None, Some("../../shared"), false),
        (None, None, true),
    ] {
        let f = Fixture::without_hook();
        let work = f.work();
        for outside in ["work/hooks", "shared"] {
            fs::create_dir(f.base.join(outside)).unwrap();
        }
        if let Some(setting) = setting {
            git(&work, &["config", "core.hooksPath", setting]);
        }
        if let Some(link) = link {
            fs::remove_dir_all(work.join(".git/hooks")).unwrap();
            std::os::unix::fs::symlink(link, work.join(".git/hooks")).unwrap();
        }
        let output = f.langspan(&["git-hook", "install", "pre-push", "--apply"]);
        for outside in ["work/hooks", "shared"] {
            let written = f.base.join(outside).read_dir().unwrap().count();
            assert_eq!(written, 0, "{setting:?} {link:?}: {outside}");
        }
        let place = work.join(setting.unwrap_or(".git/hooks")).join("pre-push");
        assert_eq!(place.exists(), inside, "{setting:?} {link:?}");
        if !inside && gits() > 1 {
            let text = printed(&output);
            assert!(!output.status.success(), "{setting:?}");
            for words in ["after the `#!` line", "and needs `chmod"] {
                assert!(text.contains(words), "no {words}: {text}");
            }
            assert!(
                lines_to_add(&text).contains("git-hook run pre-push"),
                "{text}"
            );
        }
    }
}

/// An own hook that reads Git's list and then calls the check leaves it
/// nothing. That is not a push of nothing.
#[test]
fn a_check_whose_list_was_read_by_another_refuses_an_agent() {
    let f = Fixture::without_hook();
    let own = f.work().join(".git/hooks/pre-push");
    let call = format!(
        "'{}' --state-dir '{}' git-hook run pre-push \"$@\" || exit 1",
        env!("CARGO_BIN_EXE_langspan"),
        f.base.join("state").display()
    );
    support::write_new_executable(&own, format!("#!/bin/sh\ncat >/dev/null\n{call}\n"));
    let push = |by, refs| f.push(by, &["-n", "origin", refs]);
    let text = said(&push(By::Agent, "feat:main"));
    assert!(text.contains(REFUSED) && text.contains("before"), "{text}");
    assert!(text.contains(".git/hooks/pre-push"), "{text}");
    assert!(push(By::Person, "feat:main").status.success());
    let kept = format!("#!/bin/sh\n{}cat >/dev/null\n", lines_to_add(&text));
    support::write_prewarmed_executable(&own, kept);
    assert!(said(&push(By::Agent, "feat:main")).contains(ROUTED));
    for passing in ["feat", "origin/main:main"] {
        let output = push(By::Agent, passing);
        assert!(output.status.success(), "{passing}: {}", said(&output));
    }
}

#[test]
fn an_up_to_date_push_passes() {
    let f = Fixture::new();
    for by in [By::Agent, By::Person] {
        let output = f.push(by, &["origin", "origin/main:main"]);
        assert!(output.status.success(), "{}", said(&output));
        assert!(said(&output).contains("up-to-date"), "{}", said(&output));
    }
}

/// Git LFS adds its own `pre-push` only where there is none, so LangSpan's
/// file runs it.
#[test]
fn git_lfs_still_sends_its_files_beside_the_hook_file() {
    let f = Fixture::new();
    let bin = f.base.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_prewarmed_executable(
        bin.join("git-lfs"),
        "#!/bin/sh\necho \"lfs $* $(cat)\" >&2\nexit ${LFS_EXIT:-0}\n",
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let push = |fails: &str, refs: &str| {
        let mut push = f.command(By::Agent, &f.work(), &[], &["-n", "origin", refs]);
        push.env("PATH", &path)
            .env("LFS_EXIT", fails)
            .output()
            .unwrap()
    };
    assert!(!said(&push("0", "feat")).contains("lfs"), "not used here");
    fs::create_dir(f.work().join(".git/lfs")).unwrap();
    let text = said(&push("0", "feat"));
    let expected = "lfs pre-push origin ../origin.git refs/heads/feat ";
    assert_eq!(text.matches(expected).count(), 1, "{text}");
    assert!(!push("1", "feat").status.success(), "it stops the push");
    assert!(!push("0", "feat:main").status.success());
}

#[test]
fn uninstall_finds_the_hook_file_it_wrote() {
    let f = Fixture::new();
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

/// Runs `command` as an agent's shell would, unless the shell hook refuses it.
fn agent_runs(f: &Fixture, command: &str) -> bool {
    if f.shell_hook(command).contains("\"deny\"") {
        return false;
    }
    let mut shell = Command::new("/bin/sh");
    f.environment(&mut shell, By::Agent);
    let ran = shell.args(["-c", command]).current_dir(f.work()).output();
    ran.unwrap().status.success()
}

#[test]
fn a_push_with_another_git_does_not_reach_the_default_branch() {
    let own = "#!/bin/sh\nexit 0\n";
    for repositorys_own in [false, true] {
        let f = Fixture::without_hook();
        if repositorys_own {
            support::write_prewarmed_executable(f.work().join(".git/hooks/pre-push"), own);
        }
        f.langspan(&["git-hook", "install", "pre-push", "--apply"]);
        for command in [
            "PATH=/usr/bin:$PATH git push origin feat:main",
            "export PATH=/usr/bin:$PATH; git push origin feat:main",
            "command -p git push origin feat:main",
            "/usr/bin/git push origin feat:main",
            "xcrun git push origin feat:main",
            "sh -c 'PATH=/usr/bin:$PATH git push origin feat:main'",
        ] {
            assert!(!agent_runs(&f, command), "{command} went out");
            assert_eq!(f.remote("main"), "two", "{command}");
        }
    }
}

#[test]
fn a_mirror_remote_deletes_no_branch_for_an_agent() {
    let f = Fixture::new();
    let work = f.work();
    git(
        &work,
        &["push", "-q", "--no-verify", "../origin.git", "feat", "old"],
    );
    git(
        &f.base.join("origin.git"),
        &["config", "receive.denyDeleteCurrent", "ignore"],
    );
    git(&work, &["branch", "-D", "main"]);
    git(&work, &["config", "remote.origin.mirror", "yes"]);
    git(&work, &["remote", "set-head", "-d", "origin"]);
    let tracked = git(
        &work,
        &["for-each-ref", "--format=%(refname)", "refs/remotes"],
    );
    for name in tracked.lines() {
        git(&work, &["update-ref", "-d", name]);
    }
    let refused = f.push(By::Agent, &["origin"]);
    let text = said(&refused);
    assert!(
        !refused.status.success() && text.contains(REFUSED) && text.contains("mirror"),
        "{text}"
    );
    assert_eq!(f.remote("main"), "two", "only deletions were left to push");
    let person = f.push(By::Person, &["origin"]);
    assert!(person.status.success(), "{}", said(&person));
    assert_eq!(f.remote("main"), "", "Git alone deletes it");
}

#[test]
fn the_advised_command_ends_the_refusal_whichever_git_the_host_finds() {
    let push = "git push origin feat";
    let f = Fixture::without_hook();
    let path = old_git_first();
    let refused = f.shell_hook_with(push, &path);
    assert!(refused.contains("\"deny\""), "{refused}");
    let advised = f.langspan(&["git-hook", "install", "pre-push", "--apply"]);
    assert!(advised.status.success(), "{}", said(&advised));
    for path in [path, std::env::var("PATH").unwrap()] {
        let answer = f.shell_hook_with(push, &path);
        assert!(!answer.contains("\"deny\""), "{path}: {answer}");
    }
    let again = f.langspan(&["git-hook", "install", "pre-push", "--apply"]);
    assert!(again.status.success(), "{}", said(&again));
}

/// Git applies `remote.NAME.push`, `push.default`, `remote.pushDefault` and
/// `branch.NAME.pushRemote`; the hook is given what comes of them.
#[test]
fn a_push_that_settings_send_to_the_default_branch_is_routed() {
    let f = Fixture::new();
    let work = f.work();
    let set = |key: &str, value: &str| git(&work, &["config", key, value]);
    let says = |arguments: &[&str], expected: &str| {
        let output = f.push(By::Agent, &[&["-n"], arguments].concat());
        let text = said(&output);
        assert!(
            text.contains(ROUTED) && text.contains(expected),
            "{arguments:?}: {text}"
        );
    };
    set("remote.origin.push", "refs/heads/feat:refs/heads/main");
    says(&["origin"], "main is the default");
    git(&work, &["config", "--unset", "remote.origin.push"]);
    set("push.default", "upstream");
    git(&work, &["branch", "-q", "-u", "origin/main"]);
    says(&[], "main is the default");
    set("push.default", "current");
    assert!(f.push(By::Agent, &["-n"]).status.success());
    git(&work, &["branch", "-f", "main", "feat"]);
    says(
        &["origin", "refs/heads/*:refs/heads/*"],
        "main is the default",
    );
    git(
        &f.base,
        &["clone", "-q", "--bare", "origin.git", "fork.git"],
    );
    git(&work, &["remote", "add", "fork", "../fork.git"]);
    git(&work, &["fetch", "-q", "fork"]);
    git(&work, &["remote", "set-head", "fork", "main"]);
    set("remote.pushDefault", "fork");
    set("push.default", "matching");
    says(&[], "main is the default");
    set("branch.feat.pushRemote", "origin");
    says(&[], "main is the default");
}

#[test]
fn a_default_branch_that_changes_reach_by_pull_request_is_not_landed_on() {
    let f = Fixture::new();
    let work = f.work();
    fs::create_dir(work.join(".langspan")).unwrap();
    let policy = r#"{"version":1,"onto":"trunk","gate":["true"]}"#;
    fs::write(work.join(".langspan/land.json"), policy).unwrap();
    git(&work, &["add", ".langspan/land.json"]);
    git(&work, &["commit", "-qm", "use trunk"]);
    let text = said(&f.push(By::Agent, &["-n", "origin", "feat:main"]));
    assert!(
        text.contains("langspan land COMMIT") && text.contains("to trunk of origin"),
        "{text}"
    );
    assert!(
        text.contains("main from there through a pull request"),
        "{text}"
    );
}

/// `alice@example:r.git` and `bob@example:r.git` may be two repositories: a
/// named remote is judged by its own default branch, and a URL by that of each
/// remote it may be.
#[test]
fn remotes_that_differ_only_by_login_are_told_apart() {
    let f = Fixture::new();
    let work = f.work();
    let commit = git(&work, &["rev-parse", "HEAD"]);
    for (login, default) in [("alice", "main"), ("bob", "trunk")] {
        let url = format!("{login}@example:r.git");
        git(&work, &["remote", "add", login, &url]);
        let names = format!("refs/remotes/{login}/");
        git(
            &work,
            &["update-ref", &format!("{names}{default}"), commit.trim()],
        );
        let head = format!("{names}HEAD");
        git(
            &work,
            &["symbolic-ref", &head, &format!("{names}{default}")],
        );
    }
    let path = std::env::var("PATH").unwrap();
    let judge = |remote: &str, url: &str, to: &str| {
        let refs = format!(
            "refs/heads/feat {} refs/heads/{to} {}\n",
            commit.trim(),
            "0".repeat(40)
        );
        said(&f.judge_remote(By::Agent, &path, &refs, (remote, url)))
    };
    let (alice, bob) = ("alice@example:r.git", "bob@example:r.git");
    assert!(judge("alice", alice, "main").contains("main is the default"));
    assert_eq!(judge("alice", alice, "trunk"), "");
    assert!(judge("bob", bob, "trunk").contains("trunk is the default"));
    assert_eq!(judge("bob", bob, "main"), "");
    for url in [bob, "example:r.git"] {
        assert!(
            judge(url, url, "trunk").contains("trunk is the default"),
            "{url}"
        );
        assert!(
            judge(url, url, "main").contains("main is the default"),
            "{url}"
        );
    }
}

/// Without `origin/HEAD` the remote's `main` or `master` counts as its default
/// branch. A remote without either takes the first push of it, as before.
#[test]
fn a_main_or_master_is_kept_where_the_default_branch_is_not_recorded() {
    let f = Fixture::new();
    let work = f.work();
    git(&work, &["remote", "set-head", "-d", "origin"]);
    let routed = |arguments: &[&str]| {
        let text = said(&f.push(By::Agent, &[&["-n"], arguments].concat()));
        assert!(text.contains(ROUTED), "{arguments:?}: {text}");
        text
    };
    assert!(routed(&["origin", "feat:main"]).contains("main is the default"));
    assert!(routed(&["-f", "origin", "old:main"]).contains("This push forces"));
    git(
        &f.base,
        &["clone", "-q", "--bare", "origin.git", "copy.git"],
    );
    assert!(routed(&["../copy.git", "feat:main"]).contains("main is the default"));
    git(
        &f.base.join("copy.git"),
        &["branch", "-m", "main", "master"],
    );
    assert!(routed(&["../copy.git", "feat:master"]).contains("master is the default"));
    git(&f.base, &["init", "-q", "--bare", "empty.git"]);
    for passes in [
        ["../empty.git", "main:main"],
        ["../copy.git", "feat:other"],
        ["../copy.git", "main:main"],
    ] {
        let output = f.push(By::Agent, &[&["-n"], &passes[..]].concat());
        assert!(output.status.success(), "{passes:?}: {}", said(&output));
    }
    git(&f.base.join("origin.git"), &["branch", "trunk", "main"]);
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["remote", "set-head", "origin", "trunk"]);
    let known = f.push(By::Agent, &["-n", "origin", "feat:main"]);
    assert!(
        known.status.success(),
        "trunk is recorded: {}",
        said(&known)
    );
}

#[test]
fn a_git_that_does_not_answer_stops_an_agent_within_seconds_and_no_person() {
    let f = Fixture::new();
    f.check_limit_ms.set("1000");
    let bin = f.base.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_prewarmed_executable(bin.join("git"), "#!/bin/sh\nexec sleep 60\n");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let refs = format!(
        "refs/heads/feat {} refs/heads/new {}\n",
        "1".repeat(40),
        "0".repeat(40)
    );
    let started = Instant::now();
    let person = f.judge(By::Person, &path, &refs);
    assert!(
        person.status.success() && said(&person).is_empty(),
        "{}",
        said(&person)
    );
    let agent = f.judge(By::Agent, &path, &refs);
    assert_eq!(agent.status.code(), Some(10), "{}", said(&agent));
    assert!(said(&agent).contains(REFUSED), "{}", said(&agent));
    f.budget_ms.set("500");
    for hooks in [None, Some("their-hooks")] {
        if let Some(hooks) = hooks {
            git(&f.work(), &["config", "core.hooksPath", hooks]);
        }
        for push in [
            "git push origin feat",
            "git push --no-verify origin feat",
            "git send-pack ../origin.git feat",
        ] {
            let shell = f.shell_hook_with(push, &path);
            assert!(shell.contains("\"deny\""), "{hooks:?} {push}: {shell}");
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "it waited for Git"
    );
}

#[test]
fn a_silent_coordinator_lets_no_push_round_the_check() {
    let f = Fixture::new();
    f.budget_ms.set("500");
    let path = std::env::var("PATH").unwrap();
    let state = f.base.join("state");
    let (mut hook, event) = f.shell_hook_run("git push --no-verify origin feat", &path);
    let socket = state.join("daemon.sock");
    let _silent = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let said = String::from_utf8(support::hook_output(&mut hook, &event).stdout).unwrap();
    assert!(said.contains("\"deny\""), "{said}");
}

#[test]
fn an_agents_marker_counts_only_without_a_terminal() {
    let f = Fixture::new();
    let push = |marker: Option<&str>| {
        let mut command = f.command(By::Person, &f.work(), &[], &["-n", "origin", "feat:main"]);
        marker.map(|marker| command.env(marker, "1"));
        command.output().unwrap()
    };
    assert!(push(None).status.success());
    for marker in support::WHAT_AN_AGENT_SETS {
        let refused = said(&push(Some(marker)));
        assert!(refused.contains(ROUTED), "{marker}: {refused}");
        assert!(refused.contains("from a terminal"), "{marker}: {refused}");
    }
}

const RUN_AS_HOST: &str = "LANGSPAN_TEST_RUN_AS_HOST";

/// Not a test of its own: this binary under a host's name runs a command.
#[test]
fn stand_in_host() {
    if let Ok(command) = std::env::var(RUN_AS_HOST) {
        let ran = Command::new("/bin/sh").args(["-c", &command]).status();
        assert!(ran.is_ok());
    }
}

/// No stand-in for the detection: a real process named for a host is among
/// the push's ancestors, cut off from whatever runs this test.
#[test]
fn a_push_below_a_process_named_for_a_host_is_an_agents() {
    let f = Fixture::new();
    for (name, agent) in [("claude", true), ("codex", true), ("editor", false)] {
        let host = f.base.join(name);
        support::link_program(&std::env::current_exe().unwrap(), &host);
        let mut command = Command::new("/bin/sh");
        f.environment(&mut command, By::Person);
        command
            .env_remove("LANGSPAN_TEST_HOST_PID")
            .env(RUN_AS_HOST, "sh -c 'git push -n origin feat:main; true'")
            .args(["-c", r#"("$0" --exact "$1" --nocapture &)"#])
            .arg(&host)
            .arg(fixture_name::exact(module_path!(), "stand_in_host"))
            .current_dir(f.work());
        let text = said(&command.output().unwrap());
        assert_eq!(text.contains(ROUTED), agent, "{name}: {text}");
        assert!(text.contains("origin.git") || agent, "{name}: {text}");
    }
}

#[test]
fn uninstall_removes_the_entry_from_each_file_git_reads() {
    let f = Fixture::without_hook();
    let home = f.base.join("home");
    let beside = home.join(".config/git/config");
    fs::create_dir_all(beside.parent().unwrap()).unwrap();
    let own = "[user]\n\tname = t\n";
    fs::write(&beside, own).unwrap();
    let run = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        f.environment(&mut command, By::Person);
        let output = command
            .args(arguments)
            .current_dir(f.work())
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_CONFIG_GLOBAL")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", said(&output));
    };
    let state = f.base.join("state");
    let state = state.to_str().unwrap();
    run(&[
        "--state-dir",
        state,
        "git-hook",
        "install",
        "pre-push",
        "--apply",
    ]);
    assert!(
        fs::read_to_string(&beside)
            .unwrap()
            .contains("hook \"langspan\"")
    );
    fs::write(home.join(".gitconfig"), own).unwrap();
    run(&[
        "--state-dir",
        state,
        "git-hook",
        "install",
        "pre-push",
        "--apply",
    ]);
    run(&["uninstall", "--apply", "--state-dir", state]);
    for file in [beside, home.join(".gitconfig")] {
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            own,
            "{}",
            file.display()
        );
    }
}

#[test]
fn another_command_in_place_of_the_check_is_noticed() {
    let f = Fixture::new();
    fs::write(f.work().join(".git/hooks/pre-push"), "#!/bin/sh\nexit 0\n").unwrap();
    git(&f.work(), &["config", "hook.langspan.command", "true"]);
    assert!(f.shell_hook("git push origin feat").contains("\"deny\""));
}

#[test]
fn two_hooks_answer_once_and_neither_leaves_it_to_a_command_that_took_the_others_place() {
    let f = Fixture::new();
    let arguments = ["-n", "origin", "feat:main"];
    let text = said(&f.push(By::Agent, &arguments));
    assert_eq!(text.matches(ROUTED).count(), 1, "{text}");
    for setting in [
        "hook.langspan.command=true",
        "hook.langspan.event=pre-commit",
        "hook.pre-push.enabled=false",
    ] {
        let before = ["-c", setting];
        let mut push = f.command(By::Agent, &f.work(), &before, &arguments);
        let text = said(&push.output().unwrap());
        assert!(text.contains(ROUTED), "{setting}: {text}");
    }
}

/// A script whose text holds `built.push(`, run on a line that also names
/// `git`, was refused on 23 December 2026.
#[test]
fn a_command_that_writes_about_a_push_is_not_taken_for_one() {
    let f = Fixture::without_hook();
    let answer = f.shell_hook(
        "S=/w; cat > $S/script.py <<'E'\ns=open('src/a.rs').read()\ns=s.replace('x','    built.push(name);\\n')\nopen('src/a.rs','w').write(s)\nE\npython3 $S/script.py && git grep -n name",
    );
    assert!(!answer.contains("\"deny\""), "{answer}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_marker_at_a_terminal_changes_nothing_for_a_person_or_an_agent() {
    let f = Fixture::new();
    for (by, held) in [(By::Person, false), (By::Agent, true)] {
        let mut command = Command::new("script");
        f.environment(&mut command, by);
        let output = command
            .args([
                "-q",
                "/dev/null",
                "git",
                "push",
                "-n",
                "origin",
                "feat:main",
            ])
            .current_dir(f.work())
            .env("CLAUDECODE", "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert_eq!(text.contains(ROUTED), held, "{text}");
        assert!(held || text.contains("origin.git"), "{text}");
    }
}

/// `count` branches with one new commit each, and the lines Git would give
/// the hook for a push of them all.
fn updated_branches(f: &Fixture, count: usize) -> String {
    let mut import = String::new();
    for n in 0..count {
        for (mark, parent) in [(2 * n + 1, None), (2 * n + 2, Some(2 * n + 1))] {
            import += &format!("commit refs/heads/b{n}\nmark :{mark}\n");
            import += &format!("committer t <t@example.invalid> {mark} +0000\ndata 1\nx\n");
            import += &parent.map_or(String::new(), |from| format!("from :{from}\n"));
        }
    }
    let marks = f.base.join("marks");
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet", "--force"])
        .arg(format!("--export-marks={}", marks.display()))
        .current_dir(f.work())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(import.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let marks = fs::read_to_string(marks).unwrap();
    let commits: std::collections::BTreeMap<usize, &str> = marks
        .lines()
        .filter_map(|line| line.strip_prefix(':')?.split_once(' '))
        .map(|(mark, commit)| (mark.parse().unwrap(), commit))
        .collect();
    (0..count)
        .map(|n| {
            let (old, new) = (commits[&(2 * n + 1)], commits[&(2 * n + 2)]);
            format!("refs/heads/b{n} {new} refs/heads/b{n} {old}\n")
        })
        .collect()
}

#[test]
fn the_git_processes_of_a_check_do_not_grow_with_the_branches() {
    let started = |count: usize| {
        let f = Fixture::without_hook();
        let refs = updated_branches(&f, count);
        let trace = f.base.join("trace");
        let mut hook = Command::new(env!("CARGO_BIN_EXE_langspan"));
        f.environment(&mut hook, By::Agent);
        hook.arg("--state-dir")
            .arg(f.base.join("state"))
            .args([
                "git-hook",
                "run",
                "pre-push",
                "settings",
                "origin",
                "../origin.git",
            ])
            .current_dir(f.work())
            .env("GIT_TRACE2_EVENT", &trace)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = hook.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(refs.as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{count}: {}", said(&output));
        let trace = fs::read_to_string(trace).unwrap();
        trace.matches("\"event\":\"start\"").count()
    };
    assert_eq!([1, 100, 1100].map(started), [3, 4, 4]);
}

/// Where `langspan install` set the entry, LangSpan writes the file itself,
/// at a session's start or at the first push, wherever that goes.
#[test]
fn a_missing_hook_file_is_written_where_setup_ran_and_no_push_waits_for_it() {
    let f = Fixture::new();
    let file = f.work().join(".git/hooks/pre-push");
    let trace = f.base.join("trace");
    let start = || {
        let event = json!({
            "session_id": "00000000-0000-4000-8000-00000000000a",
            "hook_event_name": "SessionStart",
            "source": "startup",
            "cwd": f.work(),
        });
        let state = f.base.join("state");
        let mut hook = support::hook_command(&state, "claude-code", "app", &f.work(), &[]);
        f.environment(&mut hook, By::Person);
        hook.env("PATH", old_git_first())
            .env("GIT_TRACE2_EVENT", &trace);
        support::hook_output(&mut hook, &event);
    };
    let wanted = gits() > 1 || !f.runs_settings_hooks();
    fs::remove_file(&file).unwrap();
    start();
    assert_eq!(file.exists(), wanted, "at a session's start");
    let _ = fs::remove_file(&file);
    let push = "git push origin feat";
    let answer = f.shell_hook_with(push, &old_git_first());
    assert!(!answer.contains("\"deny\""), "{answer}");
    assert_eq!(file.exists(), wanted, "at a push");
    git(&f.base, &["clone", "-q", "origin.git", "clone"]);
    let answer = f.shell_hook_with(&format!("cd ../clone && {push}"), &old_git_first());
    assert!(!answer.contains("\"deny\""), "{answer}");
    assert_eq!(f.base.join("clone/.git/hooks/pre-push").exists(), wanted);
    support::write_prewarmed_executable(&file, "#!/bin/sh\nexit 0\n");
    let own = fs::read_to_string(&file).unwrap();
    start();
    assert_eq!(fs::read_to_string(&file).unwrap(), own);
    fs::remove_file(&file).unwrap();
    let more = f.base.join("more");
    fs::rename(f.settings(), &more).unwrap();
    fs::write(
        f.settings(),
        format!("[include]\n\tpath = {}\n", more.display()),
    )
    .unwrap();
    start();
    assert_eq!(file.exists(), wanted, "the entry is in an included file");
    let _ = fs::remove_file(&file);
    fs::write(f.settings(), "[user]\n\tname = t\n").unwrap();
    fs::remove_file(&trace).unwrap();
    start();
    assert!(!file.exists(), "setup did not run");
    let asked = fs::read_to_string(&trace).unwrap_or_default();
    assert!(!asked.contains("hooks/pre-push"), "{asked}");
    assert!(f.shell_hook(push).contains("\"deny\""));
    assert!(!file.exists());
}

#[test]
fn the_coordinator_writes_a_missing_hook_file_after_a_start_is_answered() {
    let f = Fixture::new();
    let (state, trace) = (f.base.join("state"), f.base.join("trace"));
    let file = f.work().join(".git/hooks/pre-push");
    fs::remove_file(&file).unwrap();
    let (settings, path) = (f.settings(), old_git_first());
    let _coordinator = support::coordinator_with(
        &state,
        &[
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", settings.to_str().unwrap()),
            ("PATH", &path),
        ],
    );
    let mut hook = support::hook_command(&state, "claude-code", "app", &f.work(), &[]);
    f.environment(&mut hook, By::Person);
    hook.env("PATH", &path).env("GIT_TRACE2_EVENT", &trace);
    let start = json!({
        "session_id": "00000000-0000-4000-8000-00000000000a",
        "hook_event_name": "SessionStart",
        "source": "startup",
        "cwd": f.work(),
    });
    support::hook_output(&mut hook, &start);
    let asked = fs::read_to_string(&trace).unwrap();
    assert!(!asked.contains("hooks/pre-push"), "{asked}");
    if gits() > 1 || !f.runs_settings_hooks() {
        support::wait_until("the hook file", Duration::from_secs(30), || file.exists());
    }
}

/// Copies of this project that share a build folder take each other's
/// programs. Cargo names the copy it tests to every program it starts.
#[test]
fn a_program_built_from_another_copy_of_the_project_stops_the_test_run() {
    let run = |copy: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command.arg("--version").env("CARGO_MANIFEST_DIR", copy);
        command.output().unwrap()
    };
    assert!(run(env!("CARGO_MANIFEST_DIR")).status.success());
    let other = run("/elsewhere");
    assert!(!other.status.success() && said(&other).contains("/elsewhere"));
}

/// A sandbox keeps `/bin/ps` from running, so who pushes cannot be known.
#[cfg(target_os = "macos")]
#[test]
fn a_push_from_where_no_process_can_be_listed_is_not_taken_for_a_persons_in_silence() {
    let f = Fixture::new();
    let mut push = Command::new("/usr/bin/sandbox-exec");
    f.environment(&mut push, By::Person);
    push.env_remove("LANGSPAN_TEST_HOST_PID")
        .args(["-p", "(version 1)(allow default)", "git", "-C"])
        .arg(f.work())
        .args(["push", "-n", "origin", "feat:main"]);
    let output = push.output().unwrap();
    assert!(output.status.success(), "{}", said(&output));
    assert!(
        said(&output).contains("cannot be read"),
        "{}",
        said(&output)
    );
}
