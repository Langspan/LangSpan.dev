#![cfg(unix)]
//! `langspan promote` (issue #727): one rolling pull request from the
//! integration branch to the default branch. These run the real binary on
//! real Git repositories with a bare remote, because what they verify is
//! Git's answer to which commits are new since the last promotion after a
//! squash merge and a merge back. GitHub is the one thing not run: a `gh`
//! first on `PATH` answers `pr list` from files and records every call, so
//! the test can see what was asked and that nothing was merged unless every
//! check passed. The pure parts (the body, the checks' verdict) are tested
//! in `src/landing/promote.rs`.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);
const URL: &str = "https://github.com/acme/shop.git";

/// Answers `pr list --state S` with `S.json` (default `[]`), `pr create`
/// with a URL, `api` with `rules.json` (none: it fails), and writes each
/// call's words, each ended by a NUL byte, to `calls/N`, numbered in order.
const GH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
mkdir -p "$dir/calls"
printf '%s\0' "$@" > "$dir/calls/$(ls "$dir/calls" | wc -l | tr -d ' ')"
[ "$1" = api ] && exec cat "$dir/rules.json"
case "$1 $2" in
  "repo view") cat "$dir/methods.json" 2>/dev/null || echo '{"mergeCommitAllowed":true,"squashMergeAllowed":true}' ;;
  "pr list")
    while [ $# -gt 0 ]; do [ "$1" = --state ] && state=$2; shift; done
    cat "$dir/$state.json" 2>/dev/null || echo "[]" ;;
  "pr create") echo "https://github.com/acme/shop/pull/7" ;;
esac
"#;

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

use support::git;

impl World {
    /// `main` and `trunk` on a bare remote that `work` reaches by a GitHub
    /// URL. An earlier promotion's head `old` was squash-merged into main
    /// as a different commit, main was merged back into trunk, and two
    /// commits landed after it.
    fn new() -> (Self, String, String) {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-promote-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(base.join("bin")).unwrap();
        let hub = base.join("hub.git");
        let hub = hub.to_str().unwrap();
        git(
            &base,
            &["init", "-q", "--bare", "--initial-branch=main", hub],
        );
        git(&base, &["init", "-q", "--initial-branch=main", "work"]);
        let world = Self { base };
        let work = world.work();
        git(&work, &["remote", "add", "origin", URL]);
        git(&work, &["config", &format!("url.{hub}.insteadOf"), URL]);
        fs::create_dir(work.join(".langspan")).unwrap();
        let config = json!({"version": 1, "onto": "trunk", "gate": ["true"]});
        fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
        world.commit("a.txt", "chore: start");
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "trunk"]);
        let old = world.commit("old.txt", "feat: old work\n\nFixes #5");
        git(&work, &["push", "-q", "origin", "trunk"]);
        // The promotion of `old`, squash-merged: main gets its tree as a
        // new commit, and trunk takes main back with a merge.
        git(&work, &["checkout", "-q", "main"]);
        git(&work, &["merge", "-q", "--squash", "trunk"]);
        git(
            &work,
            &["commit", "-q", "-m", "Landed on trunk: 1 change(s) (#6)"],
        );
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "trunk"]);
        git(&work, &["merge", "-q", "--no-edit", "main"]);
        world.commit("b.txt", "feat: b\n\nFixes #12");
        let c = world.commit("c.txt", "fix: c\n\nPart of #9");
        git(&work, &["push", "-q", "origin", "trunk"]);
        let gh = world.base.join("bin/gh");
        fs::write(&gh, GH).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        (world, old, c)
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn commit(&self, file: &str, message: &str) -> String {
        fs::write(self.work().join(file), message).unwrap();
        git(&self.work(), &["add", "."]);
        git(&self.work(), &["commit", "-q", "-m", message]);
        git(&self.work(), &["rev-parse", "HEAD"]).trim().to_owned()
    }
    /// What GitHub answers `pr list --state STATE` with.
    fn github(&self, state: &str, answer: Value) {
        fs::write(
            self.base.join(format!("bin/{state}.json")),
            answer.to_string(),
        )
        .unwrap();
    }
    /// The `gh` calls since the last look, each as its words.
    fn calls(&self) -> Vec<Vec<String>> {
        let dir = self.base.join("bin/calls");
        let mut calls = Vec::new();
        for n in 0.. {
            let Ok(text) = fs::read_to_string(dir.join(n.to_string())) else {
                break;
            };
            calls.push(text.split_terminator('\0').map(str::to_owned).collect());
        }
        let _ = fs::remove_dir_all(&dir);
        calls
    }
    /// `langspan promote` with `flags`, the fake `gh` first on `PATH`.
    fn run(&self, flags: &[&str]) -> std::process::Output {
        let state = self.base.join("state");
        let state = state.to_str().unwrap();
        self.langspan(&[&["promote", "--state-dir", state], flags].concat())
    }
    fn ship_sync(&self) -> Value {
        let output = self.langspan(&["ship", "trunk", "--sync", "--json"]);
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| json!({"said": format!("{output:?}")}))
    }
    fn langspan(&self, args: &[&str]) -> std::process::Output {
        self.command(args).output().unwrap()
    }
    fn command(&self, args: &[&str]) -> Command {
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new(support::langspan_executable());
        command
            .args(args)
            .current_dir(self.work())
            .env("PATH", path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }
    fn promote(&self, flags: &[&str]) -> (i32, Value) {
        let output = self.run(&[&["--json"], flags].concat());
        let stdout = String::from_utf8_lossy(&output.stdout);
        let value = serde_json::from_str(&stdout).unwrap_or_else(
            |_| json!({"stdout": stdout, "stderr": String::from_utf8_lossy(&output.stderr)}),
        );
        (output.status.code().unwrap(), value)
    }
}

#[path = "promote/admission.rs"]
mod admission;

/// The value after `flag` in a call's words.
fn after<'a>(call: &'a [String], flag: &str) -> &'a str {
    let at = call.iter().position(|word| word == flag).unwrap();
    &call[at + 1]
}

#[test]
fn the_pull_request_lists_only_what_landed_since_the_last_promotion_merged() {
    let (world, old, c) = World::new();
    // Counted from main alone, the squash-merged commit is new again.
    let (code, first) = world.promote(&["--dry-run"]);
    assert_eq!(code, 0, "{first}");
    assert_eq!(
        (first["changes"].as_u64(), first["since"].as_str()),
        (Some(3), None),
        "{first}"
    );
    // The promotion came from a snapshot branch of trunk; a newer pull
    // request merged from a branch trunk never had is not a promotion.
    let elsewhere = "f".repeat(40);
    world.github(
        "merged",
        json!([{"headRefOid": elsewhere, "headRefName": "feature", "isCrossRepository": false, "mergedAt": "2026-11-29T10:00:00Z"},
            {"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    world.calls();
    let (code, opened) = world.promote(&[]);
    assert_eq!(code, 0, "{opened}");
    assert_eq!(opened["result"], "opened", "{opened}");
    assert_eq!(
        (opened["changes"].as_u64(), opened["since"].as_str()),
        (Some(2), Some(old.as_str()))
    );
    assert_eq!(
        opened["fixes"],
        json!([12]),
        "Part of #9 closes nothing; #5 was promoted before"
    );
    assert_eq!(opened["head"], c.as_str());
    let calls = world.calls();
    let create = calls
        .iter()
        .find(|call| call[..2] == ["pr", "create"])
        .unwrap();
    assert_eq!(
        (
            after(create, "--head"),
            after(create, "--base"),
            after(create, "-R")
        ),
        ("trunk", "main", "acme/shop")
    );
    let body = after(create, "--body");
    assert!(
        body.contains("    ") && body.contains("feat: b") && body.contains("fix: c"),
        "{create:?}"
    );
    assert!(
        !body.contains("old work") && !body.contains("#5"),
        "{create:?}"
    );
    assert_eq!(body.matches("\nFixes #12\n").count(), 1, "{create:?}");
    assert!(calls.iter().all(|call| call[1] != "merge"), "{calls:?}");
    // Merged pull requests are read from every branch; the open one only
    // from the integration branch.
    let lists: Vec<&Vec<String>> = calls.iter().filter(|call| call[1] == "list").collect();
    let state = |call: &[String]| after(call, "--state").to_owned();
    let merged = lists.iter().find(|call| state(call) == "merged").unwrap();
    let open = lists.iter().find(|call| state(call) == "open").unwrap();
    assert!(!merged.iter().any(|word| word == "--head"), "{merged:?}");
    assert_eq!(
        (after(open, "--head"), after(open, "--base")),
        ("trunk", "main")
    );
}

/// Issue #979: after trunk's history was rewritten, the recorded head of
/// the last promotion is no longer an ancestor, but a commit with its tree
/// is. The promotion after the rewrite lists only what landed since.
#[test]
fn a_rewritten_promotion_head_is_placed_by_its_tree() {
    let (world, old, _) = World::new();
    let work = world.work();
    git(&work, &["checkout", "-q", &old]);
    git(
        &work,
        &[
            "commit",
            "-q",
            "--amend",
            "--no-edit",
            "--author=Re Writer <rewrite@example.invalid>",
        ],
    );
    let rewritten = git(&work, &["rev-parse", "HEAD"]).trim().to_owned();
    assert_ne!(rewritten, old);
    git(&work, &["checkout", "-q", "trunk"]);
    git(&work, &["rebase", "-q", "--onto", &rewritten, &old]);
    git(&work, &["push", "-q", "--force", "origin", "trunk"]);
    world.github(
        "merged",
        json!([{"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    let (code, opened) = world.promote(&["--dry-run"]);
    assert_eq!(code, 0, "{opened}");
    assert_eq!(
        (opened["changes"].as_u64(), opened["since"].as_str()),
        (Some(2), Some(rewritten.as_str())),
        "{opened}"
    );
    assert_eq!(opened["fixes"], json!([12]), "{opened}");
}

/// A recorded head known to this repository whose tree no commit in
/// trunk's history carries: the body warns, and `--merge` still merges the
/// green pull request at its head (issue #1179).
#[test]
fn an_unplaceable_promotion_head_still_merges_the_green_pull_request() {
    let (world, old, c) = World::new();
    // A commit this repository knows (it was made here) that trunk's
    // history does not contain and whose tree no trunk commit carries.
    let work = world.work();
    git(&work, &["checkout", "-q", "-b", "elsewhere"]);
    let stray = world.commit("stray.txt", "feat: stray\n\nFixes #77");
    git(&work, &["checkout", "-q", "trunk"]);
    // Fetching an unrelated PR head (including one from a fork with an
    // integration-like branch name) cannot make an ordinary promotion stop.
    world.github("merged", json!([
        {"headRefOid": stray, "headRefName": "release-please", "isCrossRepository": false, "mergedAt": "2026-11-29"},
        {"headRefOid": stray, "headRefName": "trunk", "isCrossRepository": true, "mergedAt": "2026-11-28"},
        {"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-27"}
    ]));
    let (_, unrelated) = world.promote(&["--dry-run"]);
    assert!(
        !unrelated["body"]
            .as_str()
            .unwrap()
            .contains("could not be placed"),
        "{unrelated}"
    );
    world.github(
        "merged",
        json!([{"headRefOid": stray, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"},
               {"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-27T10:00:00Z"}]),
    );
    let (_, plan) = world.promote(&["--dry-run"]);
    let body = plan["body"].as_str().unwrap();
    assert!(body.contains("could not be placed"), "{plan}");
    world.github(
        "open",
        json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": plan["title"], "body": "stale", "headRefOid": c,
            "statusCheckRollup": [{"name": "Linux", "status": "COMPLETED", "conclusion": "SUCCESS"}]}]),
    );
    world.calls();
    let (code, merged) = world.promote(&["--merge"]);
    assert_eq!(code, 0, "{merged}");
    assert_eq!(merged["result"], "merge_requested", "{merged}");
    let calls = world.calls();
    let merge = calls
        .iter()
        .find(|call| call[1] == "merge")
        .unwrap_or_else(|| panic!("nothing was merged: {calls:?}"));
    assert_eq!(after(merge, "--match-head-commit"), c, "{merge:?}");
}

#[test]
fn merge_waits_for_every_check_on_the_head_and_never_pushes() {
    let (world, old, c) = World::new();
    world.github(
        "merged",
        json!([{"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    let (_, plan) = world.promote(&["--dry-run"]);
    let main = git(&world.work(), &["ls-remote", "origin", "main"]);
    let open = |head: &str, checks: Value| {
        world.github("open", json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": plan["title"], "body": plan["body"], "headRefOid": head, "statusCheckRollup": checks}]));
        world.calls();
    };
    let passed = json!({"name": "Linux", "status": "COMPLETED", "conclusion": "SUCCESS"});
    let running = json!({"name": "macOS", "status": "IN_PROGRESS", "conclusion": null});
    let failed = json!({"context": "ci/legacy", "state": "FAILURE"});
    let merges = |calls: Vec<Vec<String>>| {
        calls
            .into_iter()
            .filter(|call| call[1] == "merge")
            .collect::<Vec<_>>()
    };
    // Without --merge it is only kept current: the same text is not edited.
    open(&c, json!([passed]));
    let (code, kept) = world.promote(&[]);
    assert_eq!(
        (code, &kept["result"], &kept["changed"]),
        (0, &json!("updated"), &json!(false)),
        "{kept}"
    );
    assert!(
        world
            .calls()
            .iter()
            .all(|call| call[1] != "edit" && call[1] != "merge")
    );
    for (checks, expected, result) in [
        (json!([passed, running]), 7, "checks_pending"),
        (json!([passed, failed]), 1, "checks_failed"),
        (json!([]), 7, "checks_pending"),
    ] {
        open(&c, checks);
        let (code, said) = world.promote(&["--merge"]);
        assert_eq!(
            (code, said["result"].as_str()),
            (expected, Some(result)),
            "{said}"
        );
        assert!(merges(world.calls()).is_empty());
    }
    // GitHub's head is not trunk's yet: what passed is not what is listed.
    open(&old, json!([passed]));
    let (code, said) = world.promote(&["--merge"]);
    assert_eq!(
        (code, said["result"].as_str()),
        (7, Some("head_not_current")),
        "{said}"
    );
    assert!(merges(world.calls()).is_empty());
    open(
        &c,
        json!([passed, {"name": "Docs", "status": "COMPLETED", "conclusion": "SKIPPED"}]),
    );
    let (code, said) = world.promote(&["--merge"]);
    assert_eq!(
        (code, said["result"].as_str(), said["checks"].as_u64()),
        (0, Some("merge_requested"), Some(2)),
        "{said}"
    );
    let merged = merges(world.calls());
    assert_eq!(merged.len(), 1);
    assert_eq!(
        (
            after(&merged[0], "merge"),
            after(&merged[0], "--match-head-commit")
        ),
        ("7", c.as_str())
    );
    assert_eq!(
        git(&world.work(), &["ls-remote", "origin", "main"]),
        main,
        "promote never pushes"
    );
}

/// With main's required checks read, running ones no longer leave the
/// promotion for someone to merge later: GitHub is asked to merge it at the
/// head those checks run on once they pass. A failure still merges nothing.
#[test]
fn merge_with_required_checks_running_asks_github_to_merge_at_the_head_once_they_pass() {
    let (world, old, c) = World::new();
    world.github(
        "merged",
        json!([{"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    fs::write(
        world.base.join("bin/rules.json"),
        json!([{"type": "required_status_checks", "parameters": {"required_status_checks":
            [{"context": "Linux"}, {"context": "macOS"}]}}])
        .to_string(),
    )
    .unwrap();
    let (_, plan) = world.promote(&["--dry-run"]);
    let open = |checks: Value| {
        world.github("open", json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": plan["title"], "body": plan["body"], "headRefOid": c, "statusCheckRollup": checks}]));
        world.calls();
    };
    let passed = json!({"name": "Linux", "status": "COMPLETED", "conclusion": "SUCCESS"});
    let running = json!({"name": "macOS", "status": "IN_PROGRESS", "conclusion": null});
    let failed = json!({"name": "macOS", "status": "COMPLETED", "conclusion": "FAILURE"});
    let merges = |calls: Vec<Vec<String>>| {
        calls
            .into_iter()
            .filter(|call| call[1] == "merge")
            .collect::<Vec<_>>()
    };
    for checks in [json!([passed, running]), json!([])] {
        open(checks);
        let (code, said) = world.promote(&["--merge"]);
        assert_eq!(
            (code, said["result"].as_str()),
            (0, Some("auto_merge_requested")),
            "{said}"
        );
        let merged = merges(world.calls());
        assert_eq!(merged.len(), 1, "{merged:?}");
        assert!(merged[0].iter().any(|word| word == "--auto"), "{merged:?}");
        assert!(merged[0].iter().any(|word| word == "--merge"), "{merged:?}");
        assert_eq!(after(&merged[0], "--match-head-commit"), c);
    }
    open(json!([passed, failed]));
    let (code, said) = world.promote(&["--merge"]);
    assert_eq!(
        (code, said["result"].as_str()),
        (1, Some("checks_failed")),
        "{said}"
    );
    assert!(merges(world.calls()).is_empty());
}

#[test]
fn promotion_auto_merge_respects_repository_and_branch_merge_methods() {
    let (world, _, head) = World::new();
    let required = json!({"type":"required_status_checks","parameters":{
        "required_status_checks":[{"context":"Linux"}]}});
    for (merge, squash, branch_methods, expected) in [
        (false, true, json!(["merge", "squash"]), Some("--squash")),
        (true, true, json!(["squash"]), Some("--squash")),
        (true, true, json!(["merge", "squash"]), Some("--merge")),
        (true, false, json!(["squash"]), None),
    ] {
        world.github(
            "methods",
            json!({"mergeCommitAllowed":merge,"squashMergeAllowed":squash}),
        );
        world.github(
            "rules",
            json!([required,{"type":"pull_request","parameters":{
            "allowed_merge_methods":branch_methods}}]),
        );
        let result = world.run(&["--merge"]);
        let calls = world.calls();
        let merged = calls.iter().find(|call| call[..2] == ["pr", "merge"]);
        assert_eq!(result.status.success(), expected.is_some(), "{result:?}");
        if let Some(flag) = expected {
            let merged = merged.unwrap();
            assert!(merged.iter().any(|arg| arg == flag), "{merged:?}");
            assert!(merged.iter().any(|arg| arg == "--auto"), "{merged:?}");
            assert_eq!(after(merged, "--match-head-commit"), head);
            if flag == "--squash" {
                assert!(
                    !merged
                        .iter()
                        .any(|arg| arg == "--subject" || arg == "--body")
                );
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("squash"),
                    "{result:?}"
                );
            } else {
                assert_eq!(after(merged, "--subject"), "Merge promotion into main");
                assert_eq!(after(merged, "--body"), format!("Promoted head {head}"));
            }
        } else {
            assert!(merged.is_none(), "{calls:?}");
        }
    }
}

/// Issue #740. Real Git, because the batch's oldest landing is Git's
/// committer time across the range, which history order doesn't give.
#[test]
fn each_promotion_records_its_batch_and_warns_over_max_batch() {
    let (world, old, _) = World::new();
    world.github(
        "merged",
        json!([{"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    let (code, small) = world.promote(&["--dry-run"]);
    assert_eq!(code, 0, "{small}");
    assert_eq!(
        (&small["batch"]["over"], &small["batch"]["max_batch"]),
        (&json!(false), &json!(20)),
        "{small}"
    );
    assert!(
        !small["body"].as_str().unwrap().contains("max_batch"),
        "{small}"
    );
    // A landing in the middle of the history is the oldest by its landing
    // time, and it lowers the repository's limit below the four landings
    // then waiting.
    let work = world.work();
    let config = json!({"version": 1, "onto": "trunk", "gate": ["true"], "max_batch": 2});
    fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
    git(&work, &["add", "."]);
    let landed_s: u64 = 1_793_491_200; // 2026-11-01T00:00:00Z
    let status = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["commit", "-q", "-m", "chore: smaller batches"])
        .current_dir(&work)
        .env("GIT_COMMITTER_DATE", format!("@{landed_s} +0000"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success());
    let oldest = git(&work, &["rev-parse", "--short", "HEAD"]);
    world.commit("e.txt", "feat: e");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, large) = world.promote(&["--dry-run"]);
    assert_eq!(code, 0, "a large batch still promotes: {large}");
    let batch = &large["batch"];
    assert_eq!(
        (
            large["changes"].as_u64(),
            batch["over"].as_bool(),
            batch["max_batch"].as_u64()
        ),
        (Some(4), Some(true), Some(2)),
        "{large}"
    );
    assert_eq!(batch["oldest"], oldest.trim(), "{large}");
    assert_eq!(batch["oldest_landed_ms"], landed_s * 1000, "{large}");
    assert!(
        batch["oldest_age_s"].as_u64().unwrap() >= 28 * 86_400,
        "{large}"
    );
    // Git writes a zero offset as `Z` or `+00:00`, by version.
    let at = batch["oldest_landed_at"].as_str().unwrap();
    assert!(at.starts_with("2026-11-01T00:00:00"), "{large}");
    let body = large["body"].as_str().unwrap();
    assert!(body.contains(oldest.trim()) && body.contains(at), "{body}");
    assert!(body.contains("max_batch of 2"), "{body}");
    // The person reading the plain output is warned too.
    let said = String::from_utf8_lossy(&world.run(&["--dry-run"]).stdout).into_owned();
    let warned: Vec<&str> = said
        .lines()
        .filter(|line| line.contains("max_batch 2"))
        .collect();
    assert_eq!(warned.len(), 1, "{said}");
}

#[test]
fn nothing_is_opened_when_the_default_branch_has_every_change() {
    let (world, _, c) = World::new();
    world.github(
        "merged",
        json!([{"headRefOid": c, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-29T10:00:00Z"}]),
    );
    let (code, said) = world.promote(&[]);
    assert_eq!(
        (code, said["result"].as_str(), said["changes"].as_u64()),
        (0, Some("nothing_to_promote"), Some(0)),
        "{said}"
    );
    assert!(world.calls().iter().all(|call| call[1] == "list"));
}

/// With `snapshot` (issue #877), the pull request comes from
/// `promote/<commit>`, a branch pushed once at the integration branch's head
/// and never moved, so landings that arrive meanwhile don't restart its
/// checks. An open snapshot is kept while its checks run, even when the
/// integration branch moved on; a failed one is closed and replaced by the
/// newest head. With `commit_override`, the body lists each landed
/// conventional commit for release-please, and the title is conventional.
#[test]
fn a_snapshot_branch_is_pushed_once_and_replaced_only_when_its_checks_fail() {
    let (world, old, c) = World::new();
    world.github(
        "methods",
        json!({"mergeCommitAllowed":false,"squashMergeAllowed":true}),
    );
    let work = world.work();
    let config = json!({"version": 1, "onto": "trunk", "gate": ["true"],
        "snapshot": true, "commit_override": true});
    fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
    git(
        &work,
        &["commit", "-q", "-am", "chore: promote from snapshots"],
    );
    world.github(
        "merged",
        json!([{"headRefOid": old, "headRefName": "trunk", "isCrossRepository": false, "mergedAt": "2026-11-28T10:00:00Z"}]),
    );
    let branch = format!("promote/{}", &c[..12]);
    let remote_branch = |name: &str| git(&work, &["ls-remote", "origin", name]);

    // Nothing open: the snapshot branch is pushed at trunk's head, and the
    // pull request is opened from it.
    let (code, opened) = world.promote(&[]);
    assert_eq!((code, &opened["result"]), (0, &json!("opened")), "{opened}");
    assert!(remote_branch(&branch).starts_with(&c), "{branch} is at {c}");
    let calls = world.calls();
    let create = calls.iter().find(|call| call[1] == "create").unwrap();
    assert_eq!(after(create, "--head"), branch);
    assert_eq!(
        after(create, "--title"),
        "feat: land 2 change(s) from trunk"
    );
    let body = after(create, "--body");
    assert!(
        body.ends_with("BEGIN_COMMIT_OVERRIDE\nfix: c\nfeat: b\nEND_COMMIT_OVERRIDE\n"),
        "{body}"
    );
    world.github(
        "methods",
        json!({"mergeCommitAllowed":true,"squashMergeAllowed":true}),
    );
    let (code, merge) = world.promote(&["--dry-run"]);
    assert_eq!(code, 0, "{merge}");
    assert!(
        !merge["body"]
            .as_str()
            .unwrap()
            .contains("BEGIN_COMMIT_OVERRIDE"),
        "{merge}"
    );

    // Trunk moves on while the snapshot's checks run: nothing is pushed or
    // opened, and --merge waits.
    let d = world.commit("d.txt", "feat: d");
    git(&work, &["push", "-q", "origin", "HEAD:trunk"]);
    let running = json!({"name": "Linux", "status": "IN_PROGRESS", "conclusion": null});
    let snapshot = |checks: Value| {
        world.github(
            "open",
            json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": "t", "body": "b", "headRefOid": c, "headRefName": branch,
            "statusCheckRollup": checks}]),
        );
        world.calls();
    };
    snapshot(json!([running]));
    let (code, said) = world.promote(&["--merge"]);
    assert_eq!(
        (code, &said["result"]),
        (7, &json!("checks_pending")),
        "{said}"
    );
    assert!(
        world
            .calls()
            .iter()
            .all(|call| call[1] != "create" && call[1] != "close")
    );
    let newer = format!("promote/{}", &d[..12]);
    assert_eq!(
        remote_branch(&newer),
        "",
        "no second snapshot while one runs"
    );

    // Its checks failed: it is closed with its branch, and a snapshot of
    // the newest head replaces it.
    let failed = json!({"name": "Linux", "status": "COMPLETED", "conclusion": "FAILURE"});
    snapshot(json!([failed]));
    let (code, said) = world.promote(&[]);
    assert_eq!(code, 0, "{said}");
    let calls = world.calls();
    let close = calls.iter().find(|call| call[1] == "close").unwrap();
    assert!(
        close.iter().any(|word| word == "--delete-branch"),
        "{close:?}"
    );
    assert!(remote_branch(&newer).starts_with(&d));
    let create = calls.iter().find(|call| call[1] == "create").unwrap();
    assert_eq!(after(create, "--head"), newer);
}

fn squash_promoted_then_trunk_edited_its_files_and_removed_its_paragraph(edited: usize) -> World {
    let (world, _, _) = World::new();
    let work = world.work();
    git(&work, &["config", "user.name", "Dev"]);
    git(&work, &["config", "user.email", "dev@example.invalid"]);
    let write = |path: &str, text: &str| fs::write(work.join(path), text).unwrap();
    let commit = |message: &str| {
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", message]);
        git(&work, &["rev-parse", "HEAD"]).trim().to_owned()
    };
    git(&work, &["checkout", "-q", "main"]);
    write("notes.md", "keep\n");
    commit("docs: notes");
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-q", "trunk"]);
    git(&work, &["merge", "-q", "--no-edit", "main"]);
    for n in 0..edited {
        write(&format!("doc{n}.md"), "first\n");
    }
    write("notes.md", "keep\nparagraph\n");
    let promoted = commit("docs: promoted");
    git(&work, &["push", "-q", "origin", "trunk"]);
    git(&work, &["checkout", "-q", "main"]);
    git(&work, &["merge", "-q", "--squash", "trunk"]);
    let squash = commit("docs: land 1 change(s) from trunk (#8)");
    write("CHANGELOG.md", "## 1.0.0\n");
    commit("chore(main): release 1.0.0 (#9)");
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-q", "trunk"]);
    for n in 0..edited {
        write(&format!("doc{n}.md"), "newer\n");
    }
    write("notes.md", "keep\n");
    commit("docs: newer");
    git(&work, &["push", "-q", "origin", "trunk"]);
    world.github(
        "merged",
        json!([{"headRefOid": promoted, "headRefName": format!("promote/{}", &promoted[..12]),
            "isCrossRepository": false, "mergedAt": "2026-12-04T15:30:26Z",
            "mergeCommit": {"oid": squash}}]),
    );
    world
}

#[test]
fn syncing_main_back_after_a_squash_promotion_keeps_what_trunk_changed_since_issue_1192() {
    for edited in [0, 7] {
        let world = squash_promoted_then_trunk_edited_its_files_and_removed_its_paragraph(edited);
        let synced = world.ship_sync();
        assert_eq!(synced["result"], "pushed", "{edited} file(s): {synced}");
        let hub = world.base.join("hub.git");
        let show = |path: &str| git(&hub, &["show", &format!("trunk:{path}")]);
        for n in 0..edited {
            assert_eq!(show(&format!("doc{n}.md")), "newer\n");
        }
        assert_eq!(show("notes.md"), "keep\n", "{edited} file(s)");
        assert_eq!(show("CHANGELOG.md"), "## 1.0.0\n");
    }
}
