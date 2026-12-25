use super::{NO_REPOSITORY, event_root};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const NOT_A_REPOSITORY: &str = "host cwd is not inside a Git repository";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ls-hook-workspace-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub(crate) fn init_repository(dir: &Path) {
    let status = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success());
}

fn detail(dir: &Path, deadline: Instant) -> String {
    let reply = event_root(dir.to_str(), deadline).expect_err("the hook must not place this cwd");
    let outside = reply.detail == NOT_A_REPOSITORY;
    assert_eq!(reply.coverage == NO_REPOSITORY, outside, "{reply:?}");
    reply.detail
}

#[test]
fn an_elapsed_deadline_reports_the_timeout_before_git_runs() {
    let dir = scratch("elapsed");
    init_repository(&dir);
    let elapsed = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let detail = detail(&dir, elapsed);
    fs::remove_dir_all(&dir).unwrap();
    assert_ne!(detail, NOT_A_REPOSITORY);
    assert!(
        detail.contains("did not answer within the hook's budget"),
        "{detail}"
    );
}

#[test]
fn a_directory_outside_any_repository_reports_that() {
    let dir = scratch("outside");
    let detail = detail(&dir, Instant::now() + Duration::from_secs(10));
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(detail, NOT_A_REPOSITORY);
}

#[test]
fn a_git_dir_without_a_work_tree_is_not_called_a_missing_repository() {
    let dir = scratch("git-dir");
    init_repository(&dir);
    let detail = detail(&dir.join(".git"), Instant::now() + Duration::from_secs(10));
    fs::remove_dir_all(&dir).unwrap();
    assert_ne!(detail, NOT_A_REPOSITORY);
    assert!(detail.contains("Git could not place host cwd"), "{detail}");
}
