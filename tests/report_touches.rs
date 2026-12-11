#![cfg(unix)]

mod support;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/person-touches")
}

const PR_FIELDS: &str =
    "number,mergedAt,mergedBy,labels,closingIssuesReferences,reviews,comments,commits";

struct Cli {
    dir: PathBuf,
}

impl Cli {
    fn new() -> Self {
        let dir = support::scratch_dir("ls-touch");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn stub_gh(&self, body: &str) {
        support::write_executable(self.path("bin/gh"), format!("#!/bin/sh\n{body}"));
    }

    fn answering_gh(&self) {
        let fixtures = fixtures();
        self.stub_gh(&format!(
            "printf '%s\\n' \"$*\" >> '{calls}'\ncase \"$1\" in\n  pr) cat '{pr}' ;;\n  issue) cat '{issue}' ;;\nesac\n",
            calls = self.path("calls").display(),
            pr = fixtures.join("gh-pr-list.json").display(),
            issue = fixtures.join("gh-issue-list.json").display(),
        ));
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let path = format!("{}:/usr/bin:/bin", self.path("bin").display());
        self.run_with_path(&path, args)
    }

    fn run_with_path(&self, path: &str, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(support::langspan_executable())
            .args(["report", "touches"])
            .args(args)
            .arg("--state-dir")
            .arg(self.path("state"))
            .env("PATH", path)
            .env("HOME", &self.dir)
            .current_dir(&self.dir)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn after_source(text: &str) -> &str {
    text.splitn(4, '\n').nth(3).unwrap()
}

#[test]
fn a_saved_read_reproduces_the_same_report_without_github() {
    let cli = Cli::new();
    cli.answering_gh();
    let saved = cli.path("r.json");
    let saved = saved.to_str().unwrap();
    let (status, live, err) = cli.run(&[
        "--repo",
        "o/r",
        "--person",
        "alice",
        "--person",
        "bob",
        "--since",
        "2026-11-01",
        "--save",
        saved,
    ]);
    assert_eq!(status, 0, "{err}");
    let calls = std::fs::read_to_string(cli.path("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            format!(
                "pr list --repo o/r --state merged --limit 500 --search merged:>=2026-11-01 --json {PR_FIELDS}"
            ),
            "issue list --repo o/r --state all --label needs-owner --limit 1000 --json number"
                .to_owned(),
        ]
    );
    assert!(
        live.contains("Source: GitHub o/r, 3 merged pull requests since 2026-11-01."),
        "{live}"
    );
    let saved_record: Value =
        serde_json::from_slice(&std::fs::read(cli.path("r.json")).unwrap()).unwrap();
    assert_eq!(saved_record["version"], json!(2));
    let (status, replay, err) = cli.run(&["--from", saved, "--person", "alice", "--person", "bob"]);
    assert_eq!(status, 0, "{err}");
    assert_eq!(after_source(&replay), after_source(&live));
    assert!(
        replay.contains(&format!(
            "Source: recorded file {saved}, 3 merged pull requests."
        )),
        "{replay}"
    );
}

#[test]
fn a_read_that_fills_the_limit_says_it_is_the_newest_only() {
    let cli = Cli::new();
    cli.answering_gh();
    let (status, text, err) = cli.run(&["--repo", "o/r", "--person", "alice", "--limit", "3"]);
    assert_eq!(status, 0, "{err}");
    assert!(text.contains("(the newest 3 only)"), "{text}");
    let (status, text, err) = cli.run(&["--repo", "o/r", "--person", "alice", "--limit", "4"]);
    assert_eq!(status, 0, "{err}");
    assert!(!text.contains("the newest"), "{text}");
}

#[test]
fn an_unreadable_or_old_record_says_what_failed() {
    let cli = Cli::new();
    std::fs::write(
        cli.path("old.json"),
        json!({"version": 1, "needs_owner_issues": [], "pulls": []}).to_string(),
    )
    .unwrap();
    for (name, says) in [
        ("missing.json", "cannot read"),
        ("old.json", "not a version 2 record"),
    ] {
        let path = cli.path(name);
        let (status, out, err) = cli.run(&["--from", path.to_str().unwrap(), "--person", "alice"]);
        assert_eq!((status, out.as_str()), (1, ""), "{err}");
        assert!(err.contains(says), "{err}");
    }
}

#[test]
fn a_record_of_the_wrong_shape_says_so_instead_of_failing() {
    let cli = Cli::new();
    let path = cli.path("bad.json");
    for pulls in [
        json!("x"),
        json!([{"number": 1}]),
        json!([{"number": 1, "merged_at": "May", "merged_by": "", "labels": [], "closes": [], "reviews": [], "comments": [], "commits": []}]),
    ] {
        std::fs::write(
            &path,
            json!({"version": 2, "needs_owner_issues": [], "pulls": pulls}).to_string(),
        )
        .unwrap();
        let (status, out, err) = cli.run(&["--from", path.to_str().unwrap(), "--person", "alice"]);
        assert_eq!((status, out.as_str()), (1, ""), "{err}");
        assert!(err.contains("has an unexpected shape"), "{err}");
        assert!(!err.contains("panicked"), "{err}");
    }
}

#[test]
fn no_gh_on_path_says_how_to_get_it() {
    let cli = Cli::new();
    let empty = cli.path("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let (status, _, err) = cli.run_with_path(
        empty.to_str().unwrap(),
        &["--repo", "o/r", "--person", "alice"],
    );
    assert_eq!(status, 1, "{err}");
    assert!(err.contains("gh is not on PATH"), "{err}");
}

#[test]
fn a_failing_gh_says_so() {
    let cli = Cli::new();
    cli.stub_gh("echo 'HTTP 404' >&2\nexit 1\n");
    let (status, out, err) = cli.run(&["--repo", "o/missing", "--person", "alice"]);
    assert_eq!((status, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("gh pr list failed: HTTP 404"), "{err}");
}

#[test]
fn bad_arguments_are_refused() {
    let cli = Cli::new();
    cli.answering_gh();
    for (args, says) in [
        (
            &["--repo", "o/r", "--person", "a", "--limit", "0"][..],
            "--limit must be from 1 to 1000",
        ),
        (
            &["--repo", "o/r", "--person", "a", "--since", "May"][..],
            "--since must be a date",
        ),
        (&["--repo", "o/r"][..], "needs --person"),
        (
            &["--repo", "o/r", "--from", "f", "--person", "a"][..],
            "give one of --repo",
        ),
    ] {
        let (status, out, err) = cli.run(args);
        assert_eq!((status, out.as_str()), (1, ""), "{args:?}: {err}");
        assert!(err.contains(says), "{args:?}: {err}");
    }
    assert!(!cli.path("calls").exists());
}
