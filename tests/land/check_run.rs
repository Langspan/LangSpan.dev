#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    time::Duration,
};

use crate::support;

fn git(root: &Path, args: &[&str]) -> String {
    let output = Process::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.invalid",
        ])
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

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-land");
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
        for file in ["a.txt", "b.txt"] {
            fs::write(work.join(file), "base\n").unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "base"]);
        git(&work, &["push", "--quiet", "origin", "main"]);
        let state = base.join("state");
        support::private_dir(&state);
        let mut world = Self { base, daemon: None };
        let mut daemon = support::gate_command();
        daemon.env("LANGSPAN_AUTOSTART", "off");
        world.daemon = Some(
            daemon
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&state))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        support::wait_until("the daemon to answer", support::DAEMON_START_HANG, || {
            world.cli(&["status"]).0 == 0
        });
        let root = world.work();
        let (code, text) = world.cli(&[
            "workspace",
            "add",
            "app",
            root.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        assert_eq!(code, 0, "{text}");
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = support::gate_command()
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }
    /// Everything about the owner's checkout that these commands must not move.
    fn checkout(&self) -> String {
        let work = self.work();
        format!(
            "{}\n{}\n{}\n{}",
            git(&work, &["symbolic-ref", "HEAD"]),
            git(
                &work,
                &[
                    "for-each-ref",
                    "--format=%(refname) %(objectname)",
                    "refs/heads/"
                ]
            ),
            git(&work, &["status", "--porcelain"]),
            git(&work, &["worktree", "list", "--porcelain"]),
        )
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_check_result_stops_applying_the_moment_the_working_tree_differs() {
    let w = World::new();
    let before = w.checkout();
    let (code, text) = w.cli(&[
        "check", "run", "app", "--name", "unit", "--", "test", "-f", "a.txt",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("unit passed on tree"), "{text}");
    let (_, status) = w.cli(&["check", "status", "app"]);
    assert!(
        status.contains("Applies to the working tree as it is now"),
        "{status}"
    );
    assert_eq!(w.checkout(), before, "snapshotting moved nothing");

    fs::write(w.work().join("new-untracked.txt"), "x").unwrap();
    let (_, status) = w.cli(&["check", "status", "app"]);
    assert!(status.contains("Does NOT apply"), "{status}");
    assert!(
        status.contains("passed"),
        "the old result is kept as history: {status}"
    );
    fs::remove_file(w.work().join("new-untracked.txt")).unwrap();
    let (_, status) = w.cli(&["check", "status", "app"]);
    assert!(
        status.contains("Applies to the working tree"),
        "the same tree again: {status}"
    );

    let (code, text) = w.cli(&["check", "run", "app", "--name", "lint", "--", "false"]);
    assert_eq!(code, 1, "{text}");
    let (code, text) = w.cli(&[
        "check",
        "run",
        "app",
        "--name",
        "gen",
        "--",
        "sh",
        "-c",
        "echo generated >> b.txt",
    ]);
    assert_eq!(code, 5, "{text}");
    assert!(text.contains("inconclusive"), "{text}");
    let (code, text) = w.cli(&[
        "check",
        "run",
        "app",
        "--name",
        "slow",
        "--timeout-s",
        "1",
        "--",
        "sleep",
        "30",
    ]);
    assert_eq!(code, 5, "{text}");
}

#[test]
fn a_timed_out_check_leaves_nothing_running() {
    let w = World::new();
    let marker = w.base.join("late-write");
    let script = format!("(sleep 2; touch {}) & sleep 30", marker.display());
    let (code, text) = w.cli(&[
        "check",
        "run",
        "app",
        "--name",
        "slow",
        "--timeout-s",
        "1",
        "--",
        "sh",
        "-c",
        &script,
    ]);
    assert_eq!(code, 5, "{text}");
    support::holds_for(
        "no descendant of the check runs after its time limit",
        Duration::from_secs(3),
        || !marker.exists(),
    );
}

fn recorded_tree(text: &str) -> String {
    text.split("passed on tree ")
        .nth(1)
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_hexdigit()).next())
        .unwrap_or_else(|| panic!("no tree in: {text}"))
        .to_owned()
}

#[test]
fn check_run_in_a_sparse_checkout_records_heads_tree_when_nothing_changed() {
    let w = World::new();
    let work = w.work();
    for file in ["docs/guide.txt", "src/main.txt"] {
        fs::create_dir_all(work.join(file).parent().unwrap()).unwrap();
        fs::write(work.join(file), "content\n").unwrap();
    }
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "-m", "dirs"]);
    git(&work, &["sparse-checkout", "set", "src"]);
    assert!(!work.join("docs").exists());
    let head_tree = git(&work, &["rev-parse", "HEAD^{tree}"]);
    let (code, text) = w.cli(&["check", "run", "app", "--name", "unit", "--", "true"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(recorded_tree(&text), head_tree, "{text}");
    let (_, status) = w.cli(&["check", "status", "app"]);
    assert!(status.contains("Applies to the working tree"), "{status}");
    assert!(
        git(&work, &["status", "--porcelain"]).is_empty(),
        "the owner's index is untouched"
    );
}

/// Git LFS is configured, required and not
/// installed. Its filters are not run; the tree is HEAD plus the raw local
/// change.
#[test]
fn check_run_with_a_required_filter_that_is_not_installed_records_the_raw_tree() {
    let w = World::new();
    let work = w.work();
    // Not named `lfs`: a machine with Git LFS installed (GitHub's macOS
    // image) defines that filter globally, and it would run on the commit.
    fs::write(work.join(".gitattributes"), "*.bin filter=missing-tool\n").unwrap();
    fs::write(work.join("asset.bin"), "pointer-like text\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "-m", "asset"]);
    let missing = w.base.join("no-such-git-lfs");
    for (key, value) in [
        (
            "filter.missing-tool.clean",
            format!("{} clean -- %f", missing.display()),
        ),
        (
            "filter.missing-tool.smudge",
            format!("{} smudge -- %f", missing.display()),
        ),
        (
            "filter.missing-tool.process",
            format!("{} filter-process", missing.display()),
        ),
        ("filter.missing-tool.required", "true".into()),
    ] {
        git(&work, &["config", key, &value]);
    }
    let (code, text) = w.cli(&["check", "run", "app", "--name", "unit", "--", "true"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        recorded_tree(&text),
        git(&work, &["rev-parse", "HEAD^{tree}"])
    );

    fs::write(work.join("asset.bin"), "local change\n").unwrap();
    let blob = git(&work, &["hash-object", "-w", "--no-filters", "asset.bin"]);
    let index = w.base.join("expected-index");
    let with_index = |args: &[&str]| {
        let output = Process::new("git")
            .arg("-C")
            .arg(&work)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    with_index(&["read-tree", "HEAD"]);
    with_index(&[
        "update-index",
        "--cacheinfo",
        &format!("100644,{blob},asset.bin"),
    ]);
    let expected = with_index(&["write-tree"]);
    let (code, text) = w.cli(&["check", "run", "app", "--name", "unit", "--", "true"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(recorded_tree(&text), expected, "{text}");
}

#[test]
fn a_secret_on_a_check_command_line_never_reaches_the_store_or_the_cli() {
    let w = World::new();
    let token = format!("ghp_{}", "aB3".repeat(12));
    let password = "hunter2-plain";
    let (code, shown) = w.cli(&[
        "check", "run", "app", "--name", "deploy", "--json", "--", "true", "--token", password,
        &token,
    ]);
    assert_eq!(code, 0, "{shown}");
    let (_, status) = w.cli(&["check", "status", "app", "--json"]);
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    let mut stored = Vec::new();
    for entry in fs::read_dir(w.base.join("state")).unwrap() {
        let path = entry.unwrap().path();
        if path.to_str().unwrap().contains("state.sqlite3") {
            stored.extend(fs::read(path).unwrap());
        }
    }
    let stored = String::from_utf8_lossy(&stored).into_owned();
    for (place, text) in [("status", status), ("events", events), ("store", stored)] {
        assert!(
            text.contains("true --token [redacted] [redacted]"),
            "{place}"
        );
        assert!(
            !text.contains(&token) && !text.contains(password),
            "{place}"
        );
    }
    assert!(
        !shown.contains(&token) && !shown.contains(password),
        "{shown}"
    );
}
