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

fn check(tree: &Path) -> Output {
    Command::new("python3")
        .args(["-I", "-B"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/content-check.py"))
        .arg(tree)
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
