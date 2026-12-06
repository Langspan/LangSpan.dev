#![cfg(unix)]
//! scripts/content-check.py refuses a symbolic link to an absolute path: it
//! names one machine's files, and v0.16.0 shipped one as
//! `clients/typescript/node_modules`.
//!
//! The script runs with python3 on a real temporary tree, since what it
//! reads is the file system's own links.

mod support;

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A tree that passes the check: the licence it requires and a relative
/// link, which stays inside the tree.
fn tree(name: &str) -> Tree {
    let dir = std::env::temp_dir().join(format!("content-check-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("LICENSE"), "Apache License\nVersion 2.0\n").unwrap();
    fs::write(dir.join("docs/a.txt"), "text\n").unwrap();
    symlink("docs/a.txt", dir.join("relative")).unwrap();
    Tree(dir)
}

fn check(tree: &Path) -> Output {
    check_with(tree, &[], &[])
}

fn check_with(tree: &Path, extra: &[&str], env: &[(&str, &str)]) -> Output {
    Command::new("python3")
        .args(["-I", "-B"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/content-check.py"))
        .args(extra)
        .arg(tree)
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

#[test]
fn relative_links_pass() {
    let t = tree("relative");
    let out = check(&t.0);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn links_to_absolute_paths_fail_whether_file_or_directory() {
    let t = tree("absolute");
    fs::create_dir_all(t.0.join("clients")).unwrap();
    symlink(t.0.join("docs"), t.0.join("clients/node_modules")).unwrap();
    symlink(t.0.join("docs/a.txt"), t.0.join("file-link")).unwrap();
    let out = check(&t.0);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let hits: Vec<&str> = stdout.lines().collect();
    assert_eq!(hits.len(), 2, "{stdout}");
    assert!(
        hits.iter().any(|l| l.starts_with("clients/node_modules: ")),
        "{stdout}"
    );
    assert!(
        hits.iter().any(|l| l.starts_with("file-link: ")),
        "{stdout}"
    );
}

#[test]
fn the_landing_checks_committed_files_while_cargo_builds_beside_them() {
    let t = tree("landing");
    support::git(&t.0, &["init", "-q"]);
    support::git(&t.0, &["add", "LICENSE", "docs", "relative"]);
    support::git(&t.0, &["commit", "-qm", "candidate"]);
    symlink(t.0.join("docs"), t.0.join("build-output")).unwrap();
    let committed = || {
        Command::new("python3")
            .args(["-I", "-B", "scripts/content-check.py", "--committed"])
            .arg(&t.0)
            .output()
            .unwrap()
    };
    assert!(!check(&t.0).status.success());
    assert!(committed().status.success());
    support::git(&t.0, &["add", "build-output"]);
    support::git(&t.0, &["commit", "-qm", "track the absolute link"]);
    let output = committed();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("build-output: symbolic link"));
}

#[test]
fn agent_session_links_and_trailers_fail_in_text_env_and_in_the_tree() {
    let t = tree("session-links");
    let link = concat!(
        "https://claude.ai/",
        "code/session_01TbzpEDDzWRQiLDD7awgh5M"
    );
    let trailer = concat!("Claude-", "Session: https://example.invalid/s");
    let run_with_body =
        |body: &str| check_with(&t.0, &["--text-env", "PR_BODY"], &[("PR_BODY", body)]);

    let clean = run_with_body("Summary\n\nCo-Authored-By: Example <example@example.invalid>\n");
    assert_eq!(clean.status.code(), Some(0));

    let with_link = run_with_body(&format!("Summary\n\n{link}\n"));
    assert_eq!(with_link.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&with_link.stdout).contains("PR_BODY:3: agent session link"),
        "{}",
        String::from_utf8_lossy(&with_link.stdout)
    );

    let with_trailer = run_with_body(&format!("Summary\n\n{trailer}\n"));
    assert_eq!(with_trailer.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&with_trailer.stdout).contains("PR_BODY:3: agent session trailer"),
        "{}",
        String::from_utf8_lossy(&with_trailer.stdout)
    );

    fs::write(t.0.join("docs/a.txt"), format!("{trailer}\n")).unwrap();
    let in_tree = check(&t.0);
    assert_eq!(in_tree.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&in_tree.stdout).contains("docs/a.txt:1: agent session trailer"),
        "{}",
        String::from_utf8_lossy(&in_tree.stdout)
    );
}
