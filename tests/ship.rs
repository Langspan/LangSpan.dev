#![cfg(unix)]
//! `langspan ship`: a session's own commits put on its pull-request branch,
//! and that branch brought up to date with the default branch, without a
//! checkout. These run the real binary against real Git repositories with a
//! bare remote, because what they verify is Git's behavior: the in-memory
//! cherry-pick, the fast-forward-only push and that the shared checkout is
//! left exactly as it was. `ship` does not talk to the coordinator.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A bare remote with `main`, and a shared checkout on `trunk` holding
/// commits of two sessions and another session's uncommitted edit.
struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-ship-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&base).unwrap();
        let hub = base.join("hub.git");
        git(
            &base,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                hub.to_str().unwrap(),
            ],
        );
        let work = base.join("work");
        git(
            &base,
            &[
                "clone",
                "--quiet",
                hub.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["checkout", "--quiet", "-b", "main"]);
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(work.join(file), "base\n").unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "base"]);
        git(&work, &["push", "--quiet", "origin", "main"]);
        git(&work, &["remote", "set-head", "origin", "--auto"]);
        git(&work, &["checkout", "--quiet", "-b", "trunk"]);
        Self { base }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn hub(&self) -> PathBuf {
        self.base.join("hub.git")
    }

    /// Commit `text` to `file` on the shared checkout's branch as `author`.
    fn commit(&self, file: &str, text: &str, author: &str) -> String {
        let work = self.work();
        fs::write(work.join(file), text).unwrap();
        git(&work, &["add", file]);
        git(
            &work,
            &[
                "commit",
                "--quiet",
                "--author",
                &format!("{author} <{author}@example.invalid>"),
                "-m",
                &format!("change {file}"),
            ],
        );
        git(&work, &["rev-parse", "HEAD"])
    }

    fn ship(&self, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .arg("ship")
            .args(args)
            .current_dir(self.work())
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// `file` as `branch` of the remote has it.
    fn remote_file(&self, branch: &str, file: &str) -> String {
        git(&self.hub(), &["show", &format!("{branch}:{file}")])
    }

    /// HEAD, the index and the working tree of the shared checkout.
    fn checkout_state(&self) -> (String, String, String) {
        let work = self.work();
        (
            git(&work, &["rev-parse", "HEAD"]),
            git(&work, &["status", "--porcelain=v1", "--branch"]),
            fs::read_to_string(work.join("b.txt")).unwrap(),
        )
    }
}

#[test]
fn ships_only_the_named_commits_onto_a_new_branch_from_the_default_branch() {
    let world = World::new();
    let mine_a = world.commit("a.txt", "mine\n", "me");
    world.commit("b.txt", "theirs\n", "other");
    let mine_c = world.commit("c.txt", "mine\n", "me");
    // Another session's uncommitted edit, staged and not.
    fs::write(world.work().join("b.txt"), "theirs, uncommitted\n").unwrap();
    git(&world.work(), &["add", "b.txt"]);
    fs::write(world.work().join("b.txt"), "theirs, unstaged\n").unwrap();
    let before = world.checkout_state();

    let (code, out, err) = world.ship(&["feat", &mine_a, &mine_c]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 2 commit(s) to origin/feat"), "{out}");
    assert!(out.contains("a new branch from origin/main"), "{out}");

    assert_eq!(world.remote_file("feat", "a.txt"), "mine");
    assert_eq!(world.remote_file("feat", "c.txt"), "mine");
    assert_eq!(world.remote_file("feat", "b.txt"), "base");
    let hub = world.hub();
    assert_eq!(git(&hub, &["rev-list", "--count", "main..feat"]), "2");
    assert_eq!(
        git(&hub, &["log", "-1", "--format=%an %s", "feat"]),
        "me change c.txt"
    );
    assert_eq!(
        git(&hub, &["rev-parse", "feat~2"]),
        git(&hub, &["rev-parse", "main"])
    );
    // The default branch and the shared checkout are as they were.
    assert_eq!(git(&hub, &["rev-list", "--count", "main"]), "1");
    assert_eq!(world.checkout_state(), before);
}

#[test]
fn a_second_ship_fast_forwards_the_branch_and_a_repeat_ships_nothing() {
    let world = World::new();
    let first = world.commit("a.txt", "one\n", "me");
    assert_eq!(world.ship(&["feat", &first]).0, 0);
    let tip = git(&world.hub(), &["rev-parse", "feat"]);
    let second = world.commit("c.txt", "two\n", "me");

    let (code, out, err) = world.ship(&["feat", &first, &second]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 1 commit(s) to origin/feat"), "{out}");
    assert!(out.contains("a fast-forward"), "{out}");
    assert_eq!(git(&world.hub(), &["rev-parse", "feat~1"]), tip);

    let (code, out, _) = world.ship(&["feat", &second]);
    assert_eq!(code, 0);
    assert!(out.contains("Nothing to ship"), "{out}");
    let (code, out, _) = world.ship(&["feat", &second, "--json"]);
    assert_eq!(code, 0);
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "nothing_to_ship", "{out}");
    assert_eq!(answer["onto"], "origin/feat", "{out}");
}

#[test]
fn a_conflict_pushes_nothing_and_names_the_paths() {
    let world = World::new();
    let first = world.commit("a.txt", "one\n", "me");
    assert_eq!(world.ship(&["feat", &first]).0, 0);
    let tip = git(&world.hub(), &["rev-parse", "feat"]);
    // A commit made on another base that changes a.txt's same line.
    let work = world.work();
    git(&work, &["checkout", "--quiet", "-b", "elsewhere", "main"]);
    let clash = world.commit("a.txt", "clash\n", "me");
    git(&work, &["checkout", "--quiet", "trunk"]);

    let (code, out, err) = world.ship(&["feat", &clash]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("does not apply cleanly onto origin/feat"),
        "{out}"
    );
    assert!(out.contains("  a.txt"), "{out}");
    assert!(out.contains("Nothing was pushed"), "{out}");
    assert_eq!(git(&world.hub(), &["rev-parse", "feat"]), tip);
}

#[test]
fn a_push_the_remote_refuses_is_reported_and_not_forced() {
    let world = World::new();
    let hook = world.hub().join("hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\necho 'protected by policy' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let first = world.commit("a.txt", "one\n", "me");

    let (code, out, err) = world.ship(&["feat", &first]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("origin refused the push"), "{out}");
    assert!(out.contains("protected by policy"), "{out}");
    assert!(out.contains("Nothing was forced"), "{out}");
}

#[test]
fn refuses_the_default_branch_merges_and_an_empty_list() {
    let world = World::new();
    let mine = world.commit("a.txt", "one\n", "me");
    for branch in ["main", "HEAD", "refs/heads/feat"] {
        let (code, _, err) = world.ship(&[branch, &mine]);
        assert_eq!(code, 1, "{branch}: {err}");
        assert!(err.contains("not shipped to"), "{branch}: {err}");
    }
    let (code, _, err) = world.ship(&["feat"]);
    assert_eq!(code, 1);
    assert!(err.contains("name the commits to ship"), "{err}");

    let work = world.work();
    git(&work, &["checkout", "--quiet", "-b", "side", "main"]);
    world.commit("c.txt", "side\n", "me");
    git(&work, &["checkout", "--quiet", "trunk"]);
    git(&work, &["merge", "--quiet", "--no-edit", "side"]);
    let merge = git(&work, &["rev-parse", "HEAD"]);
    let (code, out, err) = world.ship(&["feat", &merge]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("is a merge commit"), "{err}");
    assert!(git(&world.hub(), &["branch", "--list", "feat"]).is_empty());
}

#[test]
fn sync_merges_the_default_branch_into_the_pull_request_branch() {
    let world = World::new();
    let mine = world.commit("a.txt", "mine\n", "me");
    assert_eq!(world.ship(&["feat", &mine]).0, 0);
    let (code, out, _) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 0);
    assert!(out.contains("already contains origin/main"), "{out}");

    // main moves on, in a file the branch did not change.
    let work = world.work();
    git(&work, &["checkout", "--quiet", "main"]);
    world.commit("c.txt", "main moved\n", "other");
    git(&work, &["push", "--quiet", "origin", "main"]);
    git(&work, &["checkout", "--quiet", "trunk"]);
    let before = world.checkout_state();

    let (code, out, err) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Merged origin/main into origin/feat"), "{out}");
    let hub = world.hub();
    git(&hub, &["merge-base", "--is-ancestor", "main", "feat"]);
    assert_eq!(world.remote_file("feat", "a.txt"), "mine");
    assert_eq!(world.remote_file("feat", "c.txt"), "main moved");
    assert_eq!(world.checkout_state(), before);
}

#[test]
fn sync_with_a_conflict_pushes_nothing_and_names_the_paths() {
    let world = World::new();
    let mine = world.commit("a.txt", "mine\n", "me");
    assert_eq!(world.ship(&["feat", &mine]).0, 0);
    let tip = git(&world.hub(), &["rev-parse", "feat"]);
    let work = world.work();
    git(&work, &["checkout", "--quiet", "main"]);
    world.commit("a.txt", "main's\n", "other");
    git(&work, &["push", "--quiet", "origin", "main"]);
    git(&work, &["checkout", "--quiet", "trunk"]);

    let (code, out, err) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("Merging origin/main into origin/feat conflicts"),
        "{out}"
    );
    assert!(out.contains("  a.txt"), "{out}");
    assert_eq!(git(&world.hub(), &["rev-parse", "feat"]), tip);

    let (code, _, err) = world.ship(&["missing", "--sync"]);
    assert_eq!(code, 1);
    assert!(err.contains("origin has no branch missing"), "{err}");
}
