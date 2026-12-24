#![cfg(unix)]

use crate::support;

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

struct Fixture {
    base: PathBuf,
    home: PathBuf,
    state: PathBuf,
    repo: PathBuf,
    shared_target: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let base = fs::canonicalize(support::scratch_dir("ls-d1249")).unwrap();
        let home = base.join("home");
        let state = base.join("state");
        let repo = base.join("repo");
        let shared_target = base.join("shared-target");
        fs::create_dir_all(&home).unwrap();
        support::private_dir(&state);
        fs::create_dir_all(repo.join(".langspan")).unwrap();
        fs::create_dir_all(&shared_target).unwrap();
        fs::write(shared_target.join("cache"), vec![0u8; 4096]).unwrap();

        support::git(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(repo.join(".gitignore"), "/target\n").unwrap();
        fs::write(
            repo.join(".langspan/land.json"),
            r#"{"version":1,"onto":"main","gate":["true"]}"#,
        )
        .unwrap();
        support::git(&repo, &["add", "."]);
        support::git_fixed_date(&repo, &["commit", "-m", "initial"]);

        let fixture = Self {
            base,
            home,
            state,
            repo,
            shared_target,
        };
        for name in ["landed", "dirty", "ahead"] {
            support::git(
                &fixture.repo,
                &[
                    "worktree",
                    "add",
                    "-b",
                    name,
                    fixture.worktree(name).to_str().unwrap(),
                ],
            );
        }
        fs::write(
            fixture.worktree("dirty").join("Cargo.toml"),
            "[workspace]\n# edited\n",
        )
        .unwrap();
        fs::write(fixture.worktree("ahead").join("new.txt"), "new\n").unwrap();
        support::git(&fixture.worktree("ahead"), &["add", "new.txt"]);
        support::git_fixed_date(&fixture.worktree("ahead"), &["commit", "-m", "ahead"]);
        fs::create_dir_all(fixture.repo.join("target/debug")).unwrap();
        fs::write(fixture.repo.join("target/debug/a"), vec![0u8; 1000]).unwrap();
        fs::create_dir_all(fixture.worktree("landed").join("target")).unwrap();
        fs::write(fixture.worktree("landed").join("target/b"), vec![0u8; 2000]).unwrap();
        fixture
    }

    fn worktree(&self, name: &str) -> PathBuf {
        self.base.join(format!("wt-{name}"))
    }

    fn doctor(&self, json: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("CARGO_TARGET_DIR", &self.shared_target)
            .arg("--state-dir")
            .arg(&self.state)
            .arg("doctor")
            .args(if json { &["--json"][..] } else { &[][..] })
            .arg("--root")
            .arg(&self.repo)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.output().expect("run langspan doctor")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn details(output: &Output) -> Vec<(bool, String)> {
    let report: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("doctor --json: {error}: {output:?}"));
    report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|item| {
            (
                item["ok"].as_bool().expect("ok"),
                item["detail"].as_str().expect("detail").to_owned(),
            )
        })
        .collect()
}

fn line_about<'a>(findings: &'a [(bool, String)], prefix: &str) -> &'a (bool, String) {
    findings
        .iter()
        .find(|(_, detail)| detail.starts_with(prefix))
        .unwrap_or_else(|| panic!("no finding starts with {prefix:?}: {findings:#?}"))
}

fn checkout_line<'a>(findings: &'a [(bool, String)], path: &Path) -> &'a str {
    &line_about(findings, &format!("Checkout {}", path.display())).1
}

#[test]
fn doctor_reports_each_checkout_its_changes_and_whether_it_landed() {
    let fixture = Fixture::new();
    let findings = details(&fixture.doctor(true));

    let summary = line_about(&findings, "Checkouts of the repository at ");
    assert!(summary.0, "{summary:?}");
    assert!(
        summary.1.contains(&format!(
            "{}: 4 (the main checkout and 3 linked worktrees); integration branch main.",
            fixture.repo.display()
        )),
        "{summary:?}"
    );

    let main = checkout_line(&findings, &fixture.repo);
    assert!(
        main.contains("(main checkout), branch main: last commit "),
        "{main}"
    );
    assert!(
        main.contains("; no uncommitted changes; fully landed on main."),
        "{main}"
    );

    let landed = checkout_line(&findings, &fixture.worktree("landed"));
    assert!(landed.contains(", branch landed: last commit "), "{landed}");
    assert!(landed.contains(" days ago;"), "{landed}");
    assert!(
        landed.ends_with("; no uncommitted changes; fully landed on main."),
        "{landed}"
    );

    let dirty = checkout_line(&findings, &fixture.worktree("dirty"));
    assert!(
        dirty.ends_with("; uncommitted changes; fully landed on main."),
        "{dirty}"
    );

    let ahead = checkout_line(&findings, &fixture.worktree("ahead"));
    assert!(
        ahead.ends_with("; no uncommitted changes; 1 commit not yet on main."),
        "{ahead}"
    );

    let removable = line_about(&findings, "1 worktree has fully landed on main");
    assert!(removable.0, "{removable:?}");
    assert_eq!(
        removable.1,
        format!(
            "1 worktree has fully landed on main and has no uncommitted changes: remove it with `git worktree remove <path>`, which removes only the worktree and keeps its branch: {}.",
            fixture.worktree("landed").display()
        )
    );
}

#[test]
fn a_worktree_whose_commit_was_cherry_picked_onto_the_integration_branch_has_landed() {
    let fixture = Fixture::new();
    let picked = fixture.worktree("picked");
    support::git(
        &fixture.repo,
        &["worktree", "add", "-b", "picked", picked.to_str().unwrap()],
    );
    fs::write(picked.join("picked.txt"), "picked\n").unwrap();
    support::git(&picked, &["add", "picked.txt"]);
    support::git_fixed_date(&picked, &["commit", "-m", "picked"]);
    let original = support::git(&picked, &["rev-parse", "HEAD"]);
    support::git(&fixture.repo, &["cherry-pick", original.trim()]);
    let landed_copy = support::git(&fixture.repo, &["rev-parse", "HEAD"]);
    assert_ne!(
        original, landed_copy,
        "the cherry-pick must make a new commit"
    );

    let findings = details(&fixture.doctor(true));

    let line = checkout_line(&findings, &picked);
    assert!(
        line.ends_with("; no uncommitted changes; fully landed on main."),
        "{line}"
    );
    let ahead = checkout_line(&findings, &fixture.worktree("ahead"));
    assert!(
        ahead.ends_with("; no uncommitted changes; 1 commit not yet on main."),
        "{ahead}"
    );
    let removable = &line_about(&findings, "2 worktrees have fully landed on main").1;
    assert!(
        removable.contains(&picked.display().to_string())
            && removable.contains(&fixture.worktree("landed").display().to_string())
            && !removable.contains(&fixture.worktree("ahead").display().to_string()),
        "{removable}"
    );
}

#[test]
fn doctor_sizes_the_build_caches_and_says_when_checkouts_keep_separate_ones() {
    let fixture = Fixture::new();
    let findings = details(&fixture.doctor(true));

    assert_eq!(
        line_about(&findings, "Build cache CARGO_TARGET_DIR").1,
        format!(
            "Build cache CARGO_TARGET_DIR={}: 4.0 KiB.",
            fixture.shared_target.display()
        )
    );
    assert_eq!(
        line_about(
            &findings,
            &format!("Build cache {}", fixture.repo.join("target").display())
        )
        .1,
        format!(
            "Build cache {}: 1000 bytes.",
            fixture.repo.join("target").display()
        )
    );
    assert_eq!(
        line_about(
            &findings,
            &format!(
                "Build cache {}",
                fixture.worktree("landed").join("target").display()
            )
        )
        .1,
        format!(
            "Build cache {}: 2.0 KiB.",
            fixture.worktree("landed").join("target").display()
        )
    );
    let separate = line_about(
        &findings,
        "2 checkouts build into their own target/ directory",
    );
    assert!(separate.0, "{separate:?}");
    assert_eq!(
        separate.1,
        "2 checkouts build into their own target/ directory (2.9 KiB in all), so each compiles everything again: to share one build cache, set CARGO_TARGET_DIR to one directory for every agent on this machine."
    );
}

#[test]
fn doctor_counts_heavy_builds_and_prints_the_same_lines_as_text() {
    let fixture = Fixture::new();
    let findings = details(&fixture.doctor(true));
    let heavy = line_about(&findings, "Heavy builds on this machine now: ");
    assert!(heavy.0, "{heavy:?}");
    assert!(
        heavy.1.contains("the budget is about one per three cores"),
        "{heavy:?}"
    );

    let text = String::from_utf8(fixture.doctor(false).stdout).unwrap();
    for (_, detail) in findings.iter().filter(|(_, detail)| {
        detail.starts_with("Checkout")
            || detail.starts_with("Build cache")
            || detail.contains("worktree has fully landed")
            || detail.contains("build into their own target/")
    }) {
        assert!(text.contains(&format!("ok {detail}\n")), "{detail}\n{text}");
    }
    assert!(
        text.contains("ok Heavy builds on this machine now: "),
        "{text}"
    );
}
