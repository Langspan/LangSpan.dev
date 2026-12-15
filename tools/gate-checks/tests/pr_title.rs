#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
static SCRATCH: AtomicUsize = AtomicUsize::new(0);

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new() -> Repo {
        let dir = std::env::temp_dir().join(format!(
            "gate-checks-pr-title-{}-{}",
            std::process::id(),
            SCRATCH.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make the scratch repository");
        let repo = Repo(dir);
        repo.git(&["init", "-q", "-b", "main"]);
        repo.commit("chore: start");
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self, message: &str) -> String {
        let n = SCRATCH.fetch_add(1, Ordering::Relaxed);
        std::fs::write(self.0.join(format!("f{n}")), message).expect("write a file");
        self.git(&["add", "."]);
        self.git(&["commit", "-q", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn run(&self, args: &[&str], title: Option<&str>) -> Output {
        let mut command = Command::new(BINARY);
        command
            .arg("pr-title")
            .args(args)
            .current_dir(&self.0)
            .env_remove("PR_TITLE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        if let Some(title) = title {
            command.env("PR_TITLE", title);
        }
        command.output().expect("run gate-checks pr-title")
    }
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_conventional_title_passes_and_any_other_fails_with_the_fix() {
    let repo = Repo::new();
    for title in [
        "feat: a user-facing change",
        "fix(cli): name the missing flag",
        "feat(release)!: tag the soaked commit",
        "chore(main): release 0.61.0",
        "build(deps): bump regex from 1.13.1 to 1.13.2",
        "Revert \"feat: a user-facing change\"",
    ] {
        let out = repo.run(&["--title-env", "PR_TITLE"], Some(title));
        assert_eq!(out.status.code(), Some(0), "{title}: {}", said(&out));
        assert!(said(&out).contains("pr-title: clean"), "{title}");
    }
    for title in [
        "Add a flag",
        "feat:missing space",
        "feature: not a type the notes know",
        "fix (cli): a space before the scope",
        "",
    ] {
        let out = repo.run(&["--title-env", "PR_TITLE"], Some(title));
        assert_eq!(out.status.code(), Some(1), "{title:?}: {}", said(&out));
        assert!(
            said(&out).contains("is not a Conventional Commit; write it as type(scope): summary"),
            "{title:?}: {}",
            said(&out)
        );
    }
}

#[test]
fn a_title_read_from_an_unset_variable_or_given_no_mode_is_a_usage_error() {
    let repo = Repo::new();
    assert_eq!(
        repo.run(&["--title-env", "PR_TITLE"], None).status.code(),
        Some(2)
    );
    assert_eq!(repo.run(&[], Some("feat: x")).status.code(), Some(2));
    assert_eq!(
        repo.run(&["--queue"], Some("feat: x")).status.code(),
        Some(2)
    );
}

#[test]
fn a_breaking_commit_needs_the_bang_in_the_title_that_the_squash_keeps() {
    for message in [
        "feat!: drop the old flag",
        "fix(store): move the store\n\nBREAKING CHANGE: the store moved",
        "refactor: rename\n\nBREAKING-CHANGE: the old name is gone",
    ] {
        let repo = Repo::new();
        let base = repo.git(&["rev-parse", "HEAD"]);
        repo.commit("docs: a note");
        repo.commit(message);
        let out = repo.run(
            &["--title-env", "PR_TITLE", "--base", &base],
            Some("feat: a new flag"),
        );
        assert_eq!(out.status.code(), Some(1), "{message}: {}", said(&out));
        assert!(
            said(&out).contains("marks a breaking change, but the title does not"),
            "{message}: {}",
            said(&out)
        );
        let out = repo.run(
            &["--title-env", "PR_TITLE", "--base", &base],
            Some("feat!: a new flag"),
        );
        assert_eq!(out.status.code(), Some(0), "{message}: {}", said(&out));
    }
}

#[test]
fn the_merge_commit_github_makes_for_a_pull_request_run_is_not_read_as_breaking() {
    let repo = Repo::new();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit("fix: a fix");
    repo.git(&["checkout", "-q", "main"]);
    repo.commit("docs: main moved");
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "Merge feat!: words GitHub wrote\n\nBREAKING CHANGE: not a commit of the pull request",
        "topic",
    ]);
    let out = repo.run(
        &["--title-env", "PR_TITLE", "--base", &base],
        Some("fix: a fix"),
    );
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
}

#[test]
fn a_squashing_queue_passes_and_a_merge_commit_or_a_bad_subject_fails() {
    let repo = Repo::new();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("feat: the first queued pull request (#1)");
    repo.commit("fix(cli): the second (#2)");
    let squashed = repo.git(&["rev-parse", "HEAD"]);
    let out = repo.run(&["--queue", "--base", &base, "--head", &squashed], None);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));

    repo.git(&["checkout", "-q", "-b", "topic", &base]);
    repo.commit("fix: on a branch");
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "Merge pull request #3",
        "topic",
    ]);
    let out = repo.run(&["--queue", "--base", &base], None);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("has 2 parents: the merge queue must squash"),
        "{}",
        said(&out)
    );

    let repo = Repo::new();
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("Update things (#4)");
    let out = repo.run(&["--queue", "--base", &base], None);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("is not a Conventional Commit; the pull request's title becomes it"),
        "{}",
        said(&out)
    );
}

#[test]
fn an_empty_queue_range_is_an_error_rather_than_a_pass() {
    let repo = Repo::new();
    let out = repo.run(&["--queue", "--base", "HEAD"], None);
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
}
