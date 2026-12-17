#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const ZERO: &str = "0000000000000000000000000000000000000000";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(name: &str) -> Repo {
        let root = std::env::temp_dir().join(format!("gate-checks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tree")).expect("make the repo");
        std::fs::write(root.join("blocklist.txt"), "1 5 000000000000000000000000\n")
            .expect("write a blocklist");
        let repo = Repo(root);
        repo.git(&["init", "-q"]);
        repo
    }

    fn tree(&self) -> PathBuf {
        self.0.join("tree")
    }

    fn git_output(&self, args: &[&str]) -> Output {
        Command::new("git")
            .arg("-C")
            .arg(self.tree())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("run git")
    }

    fn git(&self, args: &[&str]) {
        let output = self.git_output(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn commit(&self, file: &str, message: &str) -> String {
        std::fs::write(self.tree().join(file), "plain words\n").expect("write a file");
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Planted",
            "-c",
            "user.email=planted@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ]);
        let head = self.git_output(&["rev-parse", "HEAD"]);
        String::from_utf8_lossy(&head.stdout).trim()[..12].to_string()
    }

    fn content(&self, base: &str) -> Output {
        Command::new(BINARY)
            .arg("content")
            .arg("--committed")
            .arg("--blocklist")
            .arg(self.0.join("blocklist.txt"))
            .arg(self.tree())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LANGSPAN_GATE_BASE", base)
            .env_remove("LANGSPAN_GATE_TIP")
            .output()
            .expect("run gate-checks content")
    }
}

#[test]
fn a_zero_push_base_checks_the_commits_after_origin_trunk() {
    let repo = Repo::new("content-zero-base");
    let on_trunk = repo.commit("trunk.txt", "planted trunk subject");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.commit("good.txt", "fix(planted): keep a good subject");
    let bad = repo.commit("bad.txt", "planted branch subject");
    repo.commit("tip.txt", "fix(planted): add a valid tip");

    let output = repo.content(ZERO);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!stderr.contains("git log"), "{stderr}");
    let flagged: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("commit "))
        .collect();
    assert_eq!(flagged.len(), 1, "{stdout}");
    assert!(
        flagged[0].starts_with(&format!(
            "commit {bad}:1: subject not in Conventional Commits form"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains(&on_trunk), "{stdout}");
}
