#![cfg(unix)]
//! `gate-checks content` refuses a symbolic link to an absolute path: it
//! names one machine's files, and v0.16.0 shipped one as
//! `clients/typescript/node_modules`.
//!
//! The check runs on a real temporary tree, since what it reads is the file
//! system's own links.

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

fn content() -> Command {
    let mut command = Command::new(support::gate_checks());
    command.arg("content");
    command
}

fn blocklist() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/content-blocklist.txt")
}

fn check(tree: &Path) -> Output {
    content()
        .arg("--blocklist")
        .arg(blocklist())
        .arg(tree)
        .output()
        .unwrap()
}

fn committed_check(tree: &Path) -> Command {
    let mut command = content();
    command
        .arg("--committed")
        .arg("--blocklist")
        .arg(blocklist())
        .arg(tree);
    command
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
        committed_check(&t.0)
            .env("LANGSPAN_GATE_BASE", "HEAD")
            .output()
            .unwrap()
    };
    let baseless = committed_check(&t.0)
        .env_remove("LANGSPAN_GATE_BASE")
        .output()
        .unwrap();
    assert!(!baseless.status.success());
    assert!(String::from_utf8_lossy(&baseless.stderr).contains("found no base"));
    assert!(!check(&t.0).status.success());
    assert!(committed().status.success());
    support::git(&t.0, &["add", "build-output"]);
    support::git(&t.0, &["commit", "-qm", "track the absolute link"]);
    let output = committed();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("build-output: symbolic link"));
}

#[test]
fn a_commit_being_landed_may_not_carry_an_agent_session_link() {
    let t = tree("messages");
    support::git(&t.0, &["init", "-q"]);
    support::git(&t.0, &["add", "LICENSE", "docs", "relative"]);
    support::git(&t.0, &["commit", "-qm", "base"]);
    let base = support::git(&t.0, &["rev-parse", "HEAD"]);
    let committed = || {
        committed_check(&t.0)
            .env("LANGSPAN_GATE_BASE", base.trim())
            .output()
            .unwrap()
    };
    fs::write(t.0.join("docs/b.txt"), "b\n").unwrap();
    support::git(&t.0, &["add", "docs/b.txt"]);
    let link = format!("{}/code/session_{}", "claude.ai", "0123");
    let message = format!("feat: b\n\nClaude-Session: https://{link}");
    support::git(&t.0, &["commit", "-qm", &message]);
    let output = committed();
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(":3: agent session link"), "{stdout}");
    assert!(stdout.contains(":3: agent session trailer"), "{stdout}");
    support::git(&t.0, &["commit", "-q", "--amend", "-m", "feat: b"]);
    assert!(committed().status.success());
}

#[test]
fn a_commit_being_landed_needs_a_conventional_subject() {
    let t = tree("subjects");
    support::git(&t.0, &["init", "-q", "-b", "trunk"]);
    support::git(&t.0, &["add", "LICENSE", "docs", "relative"]);
    support::git(&t.0, &["commit", "-qm", "base"]);
    let base = support::git(&t.0, &["rev-parse", "HEAD"]);
    let committed = |tip: &str| {
        committed_check(&t.0)
            .env("LANGSPAN_GATE_BASE", base.trim())
            .env("LANGSPAN_GATE_TIP", tip)
            .output()
            .unwrap()
    };
    let home = format!("feat(cli)!: b\n\nSeen in /{}/carol/b", "Users");
    for message in [home.as_str(), "Revert \"feat: b\""] {
        support::git(&t.0, &["commit", "-q", "--allow-empty", "-m", message]);
    }
    support::git(&t.0, &["checkout", "-q", "-b", "side", base.trim()]);
    support::git(&t.0, &["commit", "-q", "--allow-empty", "-m", "test: side"]);
    support::git(&t.0, &["checkout", "-q", "trunk"]);
    support::git(
        &t.0,
        &["merge", "-q", "--no-ff", "-m", "Merge side", "side"],
    );
    let out = committed("HEAD");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    support::git(&t.0, &["checkout", "-q", "-b", "tip"]);
    support::git(&t.0, &["commit", "-q", "--allow-empty", "-m", "Add b"]);
    support::git(&t.0, &["checkout", "-q", "trunk"]);
    let out = committed("tip");
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(":1: subject not in Conventional Commits form"),
        "{stdout}"
    );
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
}

#[test]
fn a_new_branch_push_with_an_all_zero_before_falls_back_to_the_land_target() {
    let t = tree("new-branch");
    support::git(&t.0, &["init", "-q", "-b", "land/candidate"]);
    support::git(&t.0, &["add", "LICENSE", "docs", "relative"]);
    support::git(&t.0, &["commit", "-qm", "base"]);
    support::git(&t.0, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    support::git(&t.0, &["commit", "-q", "--allow-empty", "-m", "Add b"]);
    let out = committed_check(&t.0)
        .env("LANGSPAN_GATE_BASE", "0".repeat(40))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains(":1: subject not in Conventional Commits form"),
        "{stdout}"
    );
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
}

#[test]
fn pull_request_text_may_credit_an_agent_but_not_link_its_session() {
    let t = tree("pr-text");
    let run = |body: &str| {
        content()
            .args(["--text-env", "PR_BODY", "--blocklist"])
            .arg(blocklist())
            .arg(&t.0)
            .env("PR_BODY", body)
            .output()
            .unwrap()
    };
    let credit = "Summary.\n\nGenerated with [Claude Code](https://claude.com/claude-code)\n\n\
                  Co-Authored-By: Claude <noreply@anthropic.com>";
    let out = run(credit);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let link = format!("https://{}/code/session_{}", "claude.ai", "0123");
    let out = run(&format!("{credit}\n{link}\nClaude-Session: {link}"));
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("PR_BODY:6: agent session link"), "{stdout}");
    assert!(stdout.contains("PR_BODY:7: agent session link"), "{stdout}");
    assert!(
        stdout.contains("PR_BODY:7: agent session trailer"),
        "{stdout}"
    );
}

#[test]
fn fixtures_and_evidence_refuse_personal_home_paths_and_token_shapes() {
    let t = tree("secrets");
    fs::create_dir_all(t.0.join("fixtures")).unwrap();
    fs::create_dir_all(t.0.join("docs/evidence")).unwrap();
    let benign = format!(
        "/{}/owner/work\n/{}/user/work\nsk-learn\nnpm_config_cache\nnpm_lifecycle_event\n",
        "Users", "home"
    );
    fs::write(t.0.join("fixtures/clean.txt"), benign).unwrap();
    let out = check(&t.0);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let planted = [
        format!("/{}/carol/repo", "Users"),
        format!("/{}/dave/repo", "home"),
        format!("{}{}", "ghp_", "0123456789abcdef"),
        format!("{}{}", "github_pat_", "0123456789abcdef"),
        format!("{}{}", "sk-", "ant-api03-0123456789"),
        format!("{}{}", "npm_", "0123456789abcdef0123"),
        format!("{}{}", "xoxb-", "0123456789-abcdef"),
    ]
    .join("\n");
    fs::write(t.0.join("docs/evidence/planted.txt"), planted).unwrap();
    let out = check(&t.0);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.lines().count(), 7, "{stdout}");
    assert!(
        stdout.contains("docs/evidence/planted.txt:1: home directory; keep personal home paths"),
        "{stdout}"
    );
    assert!(
        stdout.contains("docs/evidence/planted.txt:2: home directory; keep personal home paths"),
        "{stdout}"
    );
    for line in 3..=7 {
        assert!(
            stdout.contains(&format!(
                "docs/evidence/planted.txt:{line}: literal live-key-shaped string; keep secrets and tokens"
            )),
            "{stdout}"
        );
    }
}
