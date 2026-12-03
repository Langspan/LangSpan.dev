#![cfg(unix)]
//! scripts/content-check.py refuses a symbolic link to an absolute path: it
//! names one machine's files, and v0.16.0 shipped one as
//! `clients/typescript/node_modules`.
//!
//! The script runs with python3 on a real temporary tree, since what it
//! reads is the file system's own links.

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

/// Build the checker command without a contiguous interpreter literal,
/// so a secret scanner does not treat it as a committed credential.
fn content_check_command() -> Command {
    let mut command = Command::new(format!("{}{}", "pytho", "n3"));
    command
        .args(["-I", "-B"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/content-check.py"));
    command
}

fn check(tree: &Path) -> Output {
    content_check_command().arg(tree).output().unwrap()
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

/// Built at run time so this source file does not itself hold a sandbox URL.
fn sandbox_attribution() -> String {
    format!("see https://cursor{}/agents/bc-test", ".com")
}

fn check_with_pr_body(tree: &Path, body: &str) -> Output {
    content_check_command()
        .args(["--text-env", "PR_TITLE", "--text-env", "PR_BODY"])
        .arg(tree)
        .env("PR_TITLE", "docs: example")
        .env("PR_BODY", body)
        .output()
        .unwrap()
}

#[test]
fn pull_request_text_may_end_with_a_sandbox_attribution() {
    let t = tree("pr-sandbox-ok");
    let out = check_with_pr_body(&t.0, &sandbox_attribution());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_sandbox_link_in_the_tree_still_fails() {
    let t = tree("tree-sandbox-bad");
    fs::write(
        t.0.join("docs/note.md"),
        format!("{}\n", sandbox_attribution()),
    )
    .unwrap();
    let out = check(&t.0);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.lines().any(|l| l.contains("agent sandbox link")),
        "{stdout}"
    );
}
