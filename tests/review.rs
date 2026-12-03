#![cfg(unix)]
//! Integration tests for `langspan review` (issue #1072): real Git repositories,
//! a real LangSpan coordinator, and the real `langspan` binary.

mod support;

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct ReviewFixture {
    base: PathBuf,
    repo: PathBuf,
    state: PathBuf,
    home: PathBuf,
}

impl ReviewFixture {
    fn new(name: &str) -> Self {
        let base = support::scratch_path(name);
        support::private_dir(&base);
        let repo = base.join("repo");
        let state = base.join("state");
        let home = base.join("home");
        fs::create_dir(&repo).unwrap();
        support::private_dir(&state);
        fs::create_dir(&home).unwrap();
        support::git(&repo, &["init", "-b", "main"]);
        Self {
            base,
            repo,
            state,
            home,
        }
    }

    fn run_cli(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &self.home)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args);
        cmd.output().unwrap()
    }

    fn cli_ok(&self, args: &[&str]) -> String {
        let out = self.run_cli(args);
        assert!(
            out.status.success(),
            "langspan {args:?} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn cli_json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let text = self.cli_ok(&full);
        serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("invalid JSON from {full:?}: {e}\n{text}"))
    }

    fn commit_file(&self, rel: &str, content: &str, message: &str) -> (String, String) {
        let path = self.repo.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, content).unwrap();
        support::git(&self.repo, &["add", rel]);
        support::git(&self.repo, &["commit", "-m", message]);
        let commit = support::git(&self.repo, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        let tree = support::git(&self.repo, &["rev-parse", "HEAD^{tree}"])
            .trim()
            .to_owned();
        (commit, tree)
    }

    fn register_workspace(&self, id: &str) {
        let root = self.repo.to_str().unwrap();
        self.cli_ok(&["workspace", "add", id, root, "--request-id", "ws-add"]);
    }
}

impl Drop for ReviewFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn root_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Acceptance 1: Replay #1066 with a reviewed base, a code fix (with failed and
/// passing local checks), and a docs-only follow-up commit. Both deltas are
/// identified, every check (including failed runs) shows command, outcome and
/// tree, and earlier-tree checks retain that identity even when only docs changed.
#[test]
fn replay_1066_identifies_both_deltas_and_retains_earlier_tree_check_identity() {
    let fx = ReviewFixture::new("rev-1066");
    let _daemon = support::coordinator(&fx.state);
    fx.register_workspace("app");

    let (base_commit, _base_tree) = fx.commit_file(
        "tests/batch.rs",
        "assert_eq!(1, 1);\n",
        "base: initial batch tests",
    );
    let (fix_commit, fix_tree) = fx.commit_file(
        "tests/batch.rs",
        "assert_eq!(1, 1);\nassert_eq!(2, 2);\nassert_eq!(3, 3);\nassert_eq!(4, 4);\n",
        "fix: tighten four batch assertions",
    );

    // Record a failed check AND a passing check on the code-fix tree.
    let fail_out = fx.run_cli(&[
        "check",
        "run",
        "app",
        "--name",
        "batch-tests",
        "--",
        "sh",
        "-c",
        "echo failing run; exit 1",
    ]);
    assert_eq!(fail_out.status.code(), Some(1));
    let pass_out = fx.run_cli(&[
        "check",
        "run",
        "app",
        "--name",
        "batch-tests",
        "--",
        "sh",
        "-c",
        "echo 20 tests passed",
    ]);
    assert_eq!(pass_out.status.code(), Some(0));

    // Advance HEAD with a docs-only follow-up commit; no check runs on it.
    let (docs_commit, docs_tree) = fx.commit_file(
        "docs/notes.md",
        "# Batch assertion notes\nDocumented the four assertions.\n",
        "docs: note batch assertion fix",
    );
    assert_ne!(fix_tree, docs_tree);

    let root = root_str(&fx.repo);
    let human = fx.cli_ok(&["review", "--since", &base_commit, "--root", root]);
    assert!(human.contains("tests/batch.rs"), "{human}");
    assert!(human.contains("docs/notes.md"), "{human}");
    assert!(human.contains("failed (exit 1)"), "{human}");
    assert!(human.contains("passed"), "{human}");
    assert!(human.contains(&fix_tree), "{human}");
    assert!(
        human.contains("earlier tree only (does NOT match candidate tree)"),
        "{human}"
    );
    assert!(
        human.contains(&format!("no check found for candidate tree {docs_tree}")),
        "{human}"
    );

    let json = fx.cli_json(&["review", "--since", &base_commit, "--root", root]);
    assert_eq!(json["base"]["commit_oid"], base_commit);
    assert_eq!(json["candidate"]["head"]["commit_oid"], docs_commit);
    assert_eq!(json["candidate"]["tree_oid"], docs_tree);
    assert_eq!(json["identity"]["relation"], "advanced");

    let deltas = json["deltas"].as_array().unwrap();
    assert_eq!(deltas.len(), 2, "expected code-fix and docs deltas: {json}");
    assert_eq!(deltas[0]["to_commit"], fix_commit);
    assert_eq!(deltas[0]["to_tree"], fix_tree);
    assert_eq!(deltas[0]["files"][0]["path"], "tests/batch.rs");
    assert_eq!(deltas[1]["to_commit"], docs_commit);
    assert_eq!(deltas[1]["to_tree"], docs_tree);
    assert_eq!(deltas[1]["files"][0]["path"], "docs/notes.md");

    let checks = json["checks"].as_array().unwrap();
    assert_eq!(
        checks.len(),
        2,
        "must include both failed and passing checks: {json}"
    );
    assert_eq!(checks[0]["outcome"], "failed");
    assert_eq!(checks[0]["exit_code"], 1);
    assert_eq!(checks[0]["tree_oid"], fix_tree);
    assert_eq!(checks[0]["applies_to_candidate"], false);
    assert!(
        checks[0]["command"]
            .as_str()
            .unwrap()
            .contains("echo failing run")
    );
    assert_eq!(checks[1]["outcome"], "passed");
    assert_eq!(checks[1]["tree_oid"], fix_tree);
    assert_eq!(checks[1]["applies_to_candidate"], false);
    assert!(
        checks[1]["command"]
            .as_str()
            .unwrap()
            .contains("echo 20 tests passed")
    );

    let missing = json["missing_evidence"].as_array().unwrap();
    assert!(
        missing
            .iter()
            .any(|m| m.as_str().is_some_and(|s| s.contains(&docs_tree))),
        "candidate tree must be flagged as missing checks: {json}"
    );
}

/// Acceptance 2a: Uncommitted changes distinguish HEAD tree from working-tree
/// content OID, show uncommitted deltas, do not promote HEAD checks to the
/// dirty working tree, and do not mutate the repository's index or files.
#[test]
fn uncommitted_changes_distinguish_head_tree_from_working_tree_and_leave_repo_untouched() {
    let fx = ReviewFixture::new("rev-dirty");
    let _daemon = support::coordinator(&fx.state);
    fx.register_workspace("app");

    let (base_commit, head_tree) =
        fx.commit_file("src/lib.rs", "pub fn value() -> u32 { 1 }\n", "base");
    let pass_out = fx.run_cli(&[
        "check", "run", "app", "--name", "unit", "--", "sh", "-c", "true",
    ]);
    assert_eq!(pass_out.status.code(), Some(0));

    // Create both a modified tracked file and an untracked file.
    fs::write(fx.repo.join("src/lib.rs"), "pub fn value() -> u32 { 2 }\n").unwrap();
    fs::write(fx.repo.join("notes.tmp"), "untracked review scratch\n").unwrap();

    let status_before = support::git(&fx.repo, &["--no-optional-locks", "status", "--porcelain"]);
    let index_before = fs::read(fx.repo.join(".git/index")).unwrap();

    let root = root_str(&fx.repo);
    let json = fx.cli_json(&["review", "--since", &base_commit, "--root", root]);

    let index_after = fs::read(fx.repo.join(".git/index")).unwrap();
    let status_after = support::git(&fx.repo, &["--no-optional-locks", "status", "--porcelain"]);
    assert_eq!(
        index_before, index_after,
        "review must not mutate .git/index"
    );
    assert_eq!(
        status_before, status_after,
        "review must not mutate working tree status"
    );

    assert_eq!(json["candidate"]["status"], "working_tree");
    assert_eq!(json["candidate"]["has_uncommitted"], true);
    assert_eq!(json["candidate"]["head"]["tree_oid"], head_tree);
    let wt_tree = json["candidate"]["tree_oid"].as_str().unwrap();
    assert_ne!(wt_tree, head_tree);
    assert_eq!(json["identity"]["relation"], "uncommitted_changes");
    assert_eq!(json["identity"]["commit_changed"], false);
    assert_eq!(json["identity"]["tree_changed"], true);

    let deltas = json["deltas"].as_array().unwrap();
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0]["kind"], "working_tree");
    let files = deltas[0]["files"].as_array().unwrap();
    assert!(
        files
            .iter()
            .any(|f| f["path"] == "src/lib.rs" && f["status"] == "M"),
        "{files:?}"
    );
    assert!(
        files
            .iter()
            .any(|f| f["path"] == "notes.tmp" && f["status"] == "A" && f["untracked"] == true),
        "{files:?}"
    );

    let checks = json["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["tree_oid"], head_tree);
    assert_eq!(checks[0]["applies_to_candidate"], false);
    assert!(
        json["missing_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m.as_str().is_some_and(|s| s.contains(wt_tree))),
        "{json}"
    );
}

#[test]
fn clean_candidate_recovers_its_checks_after_an_uncommitted_handoff() {
    let fx = ReviewFixture::new("rev-restored");
    let _daemon = support::coordinator(&fx.state);
    fx.register_workspace("app");
    let (_, clean_tree) = fx.commit_file("source", "base", "base");
    fx.cli_ok(&["check", "run", "app", "--name", "clean", "--", "true"]);
    fs::write(fx.repo.join("source"), "pending edit").unwrap();
    let root = root_str(&fx.repo);
    fx.cli_ok(&[
        "review",
        "handoff",
        "--root",
        root,
        "--summary",
        "Review pending edit",
    ]);
    fs::write(fx.repo.join("source"), "base").unwrap();

    let view = fx.cli_json(&["review", "--root", root]);
    assert_eq!(view["identity"]["commit_changed"], false);
    assert_eq!(view["identity"]["tree_changed"], true);
    assert_eq!(view["checks"][0]["tree_oid"], clean_tree);
    assert_eq!(view["checks"][0]["applies_to_candidate"], true);
    assert!(view["missing_evidence"].as_array().unwrap().is_empty());
}

/// Acceptance 2b: A rewritten commit that preserves the exact tree distinguishes
/// commit identity from content identity and keeps tree-bound check evidence
/// applicable to the identical tree OID.
#[test]
fn rewritten_commit_preserving_tree_distinguishes_commit_identity_from_content_identity() {
    let fx = ReviewFixture::new("rev-rewrite");
    let _daemon = support::coordinator(&fx.state);
    fx.register_workspace("app");

    let (orig_commit, orig_tree) = fx.commit_file(
        "src/lib.rs",
        "pub fn ok() -> bool { true }\n",
        "initial message",
    );
    let pass_out = fx.run_cli(&[
        "check", "run", "app", "--name", "unit", "--", "sh", "-c", "true",
    ]);
    assert_eq!(pass_out.status.code(), Some(0));

    // Rewrite commit message without changing any file content.
    support::git(&fx.repo, &["commit", "--amend", "-m", "rewritten message"]);
    let new_commit = support::git(&fx.repo, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let new_tree = support::git(&fx.repo, &["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_owned();
    assert_ne!(orig_commit, new_commit);
    assert_eq!(orig_tree, new_tree);

    let root = root_str(&fx.repo);
    let human = fx.cli_ok(&["review", "--since", &orig_commit, "--root", root]);
    assert!(
        human.contains("commit changed, tree unchanged (same content identity)"),
        "{human}"
    );
    assert!(human.contains("applies to candidate tree"), "{human}");

    let json = fx.cli_json(&["review", "--since", &orig_commit, "--root", root]);
    assert_eq!(json["base"]["commit_oid"], orig_commit);
    assert_eq!(json["candidate"]["head"]["commit_oid"], new_commit);
    assert_eq!(json["identity"]["relation"], "commit_rewritten_same_tree");
    assert_eq!(json["identity"]["commit_changed"], true);
    assert_eq!(json["identity"]["tree_changed"], false);
    assert!(json["deltas"].as_array().unwrap().is_empty());

    let checks = json["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["tree_oid"], new_tree);
    assert_eq!(checks[0]["applies_to_candidate"], true);
    assert!(json["missing_evidence"].as_array().unwrap().is_empty());
}

/// Acceptance 2c: Missing or unavailable revisions and unavailable check
/// records are reported explicitly in both human and JSON output.
#[test]
fn missing_evidence_is_shown_explicitly_for_unavailable_revisions_and_checks() {
    let fx = ReviewFixture::new("rev-missing");
    let (_commit, tree) = fx.commit_file("README.md", "hello\n", "init");
    let root = root_str(&fx.repo);

    // No coordinator running, no --since, no prior handoff.
    let human = fx.cli_ok(&["review", "--root", root]);
    assert!(human.contains("Missing evidence:"), "{human}");
    assert!(human.contains("no previously reviewed revision"), "{human}");
    assert!(human.contains("coordinator unavailable"), "{human}");

    let json = fx.cli_json(&["review", "--since", "nonexistent-rev-999", "--root", root]);
    assert_eq!(json["base"]["status"], "unavailable");
    assert_eq!(json["candidate"]["tree_oid"], tree);
    assert_eq!(json["checks_source"]["status"], "unavailable");
    let missing = json["missing_evidence"].as_array().unwrap();
    assert!(
        missing.iter().any(|m| m
            .as_str()
            .is_some_and(|s| s.contains("nonexistent-rev-999"))),
        "{json}"
    );
    assert!(
        missing.iter().any(|m| m
            .as_str()
            .is_some_and(|s| s.contains("coordinator unavailable"))),
        "{json}"
    );
}

/// Acceptance 3 & 4: Explicitly recorded unresolved concerns carry forward
/// across file edits, new commits, rewritten commits, and passing checks until
/// a reviewer records an explicit disposition with evidence or a note.
#[test]
fn unresolved_concerns_carry_forward_until_explicit_disposition_with_evidence() {
    let fx = ReviewFixture::new("rev-concerns");
    let _daemon = support::coordinator(&fx.state);
    fx.register_workspace("app");

    let (base_commit, base_tree) =
        fx.commit_file("src/retry.rs", "pub fn retry() -> bool { false }\n", "base");
    let root = root_str(&fx.repo);

    // Previous reviewer records a short handoff with failure checked for,
    // unverified area, and an explicit unresolved concern.
    let handoff_json = fx.cli_json(&[
        "review",
        "handoff",
        "--summary",
        "initial pass on retry logic",
        "--checking-for",
        "silent drop when retry returns false",
        "--unverified",
        "error recovery under concurrent writes",
        "--concern",
        "verify src/retry.rs returns true after transient error",
        "--rev",
        &base_commit,
        "--root",
        root,
    ]);
    assert_eq!(handoff_json["handoff"]["commit_oid"], base_commit);
    assert_eq!(handoff_json["handoff"]["tree_oid"], base_tree);
    assert_eq!(handoff_json["added_concerns"][0]["id"], "C1");
    assert_eq!(handoff_json["unresolved_concerns"], 1);

    // Edit the file, make a new commit, run a passing check on the new tree,
    // AND amend the commit.
    let (_fix_commit, _fix_tree) = fx.commit_file(
        "src/retry.rs",
        "pub fn retry() -> bool { true }\n",
        "fix: return true on retry",
    );
    let pass_out = fx.run_cli(&[
        "check", "run", "app", "--name", "unit", "--", "sh", "-c", "true",
    ]);
    assert_eq!(pass_out.status.code(), Some(0));
    support::git(&fx.repo, &["commit", "--amend", "-m", "fix: retry amended"]);

    // Default `langspan review` uses the prior handoff as the reviewed base,
    // shows the passing check on the current tree, AND STILL carries C1 forward!
    let view = fx.cli_json(&["review", "--root", root]);
    assert_eq!(view["base"]["commit_oid"], base_commit);
    assert_eq!(view["checks"].as_array().unwrap().len(), 1);
    assert_eq!(view["checks"][0]["applies_to_candidate"], true);
    assert_eq!(
        view["handoff"]["checking_for"],
        "silent drop when retry returns false"
    );
    assert_eq!(
        view["handoff"]["unverified"],
        "error recovery under concurrent writes"
    );
    let unresolved = view["unresolved_concerns"].as_array().unwrap();
    assert_eq!(
        unresolved.len(),
        1,
        "a changed file, new commit, and passing check must NOT clear C1: {view}"
    );
    assert_eq!(unresolved[0]["id"], "C1");

    // Resolving without --evidence or --note is refused.
    let refused = fx.run_cli(&[
        "review",
        "resolve",
        "C1",
        "--disposition",
        "addressed",
        "--root",
        root,
    ]);
    assert!(!refused.status.success());

    // Resolving with explicit disposition and evidence clears C1 into resolved_concerns.
    let resolved_json = fx.cli_json(&[
        "review",
        "resolve",
        "C1",
        "--disposition",
        "addressed",
        "--evidence",
        "inspected src/retry.rs diff and verified transient error test passes",
        "--root",
        root,
    ]);
    assert_eq!(resolved_json["concern"]["id"], "C1");
    assert_eq!(
        resolved_json["concern"]["resolution"]["disposition"],
        "addressed"
    );

    let after = fx.cli_json(&["review", "--root", root]);
    assert!(after["unresolved_concerns"].as_array().unwrap().is_empty());
    let resolved = after["resolved_concerns"].as_array().unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0]["id"], "C1");
    assert_eq!(resolved[0]["resolution"]["disposition"], "addressed");
    assert_eq!(
        resolved[0]["resolution"]["evidence"],
        "inspected src/retry.rs diff and verified transient error test passes"
    );
}

#[test]
fn concurrent_review_handoffs_and_resolutions_lose_no_concerns_or_dispositions() {
    use std::collections::BTreeSet;
    use std::process::Stdio;

    let fx = ReviewFixture::new("review-concurrent-writers");
    fx.commit_file("src/lib.rs", "pub fn a() -> i32 { 1 }\n", "base commit");
    let root = fx.repo.to_str().unwrap().to_string();

    // Seed two concerns C1 and C2 so concurrent processes can resolve them
    // while other processes concurrently append new handoffs and concerns.
    let seeded = fx.cli_json(&[
        "review",
        "handoff",
        "--summary",
        "initial review",
        "--concern",
        "seeded C1",
        "--concern",
        "seeded C2",
        "--root",
        &root,
    ]);
    assert_eq!(seeded["added_concerns"].as_array().unwrap().len(), 2);

    let spawn = |args: Vec<String>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &fx.home)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&fx.state)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().expect("spawn concurrent langspan review")
    };

    // Launch 4 concurrent `review handoff` processes and 2 concurrent
    // `review resolve` processes simultaneously against the same repo store.
    let mut children = Vec::new();
    for idx in 1..=4usize {
        children.push((
            format!("handoff-{idx}"),
            spawn(vec![
                "review".into(),
                "handoff".into(),
                "--summary".into(),
                format!("reviewer {idx} pass"),
                "--concern".into(),
                format!("parallel concern {idx}"),
                "--root".into(),
                root.clone(),
                "--json".into(),
            ]),
        ));
    }
    for cid in ["C1", "C2"] {
        children.push((
            format!("resolve-{cid}"),
            spawn(vec![
                "review".into(),
                "resolve".into(),
                cid.into(),
                "--disposition".into(),
                "addressed".into(),
                "--evidence".into(),
                format!("verified {cid} concurrently"),
                "--root".into(),
                root.clone(),
                "--json".into(),
            ]),
        ));
    }

    for (label, child) in children {
        let out = child.wait_with_output().expect("wait for child");
        assert!(
            out.status.success(),
            "{label} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let view = fx.cli_json(&["review", "--root", &root]);
    let unresolved = view["unresolved_concerns"].as_array().unwrap();
    let resolved = view["resolved_concerns"].as_array().unwrap();

    assert_eq!(
        unresolved.len(),
        4,
        "all 4 concurrently added concerns must survive: {view}"
    );
    assert_eq!(
        resolved.len(),
        2,
        "both concurrently recorded dispositions must survive: {view}"
    );

    let unresolved_texts: BTreeSet<&str> = unresolved
        .iter()
        .map(|c| c["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        unresolved_texts,
        BTreeSet::from([
            "parallel concern 1",
            "parallel concern 2",
            "parallel concern 3",
            "parallel concern 4",
        ])
    );

    let resolved_ids: BTreeSet<&str> = resolved.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(resolved_ids, BTreeSet::from(["C1", "C2"]));

    let all_ids: BTreeSet<&str> = unresolved
        .iter()
        .chain(resolved.iter())
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        all_ids,
        BTreeSet::from(["C1", "C2", "C3", "C4", "C5", "C6"]),
        "every concern ID C1..=C6 must be unique and preserved"
    );
}

#[test]
fn long_review_history_includes_the_actual_candidate_delta() {
    let fx = ReviewFixture::new("rev-long");
    let (base, _) = fx.commit_file("source", "base", "base");
    use std::io::Write;
    use std::process::Stdio;

    let mut commits = String::new();
    for n in 0..64 {
        let parent = if n == 0 {
            format!("from {base}\n")
        } else {
            String::new()
        };
        commits.push_str(&format!("commit refs/heads/main\ncommitter Test <test@example.org> {n} +0000\ndata 4\nstep\n{parent}\n"));
    }
    let mut import = Command::new("git")
        .current_dir(&fx.repo)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    import
        .stdin
        .take()
        .unwrap()
        .write_all(commits.as_bytes())
        .unwrap();
    assert!(import.wait().unwrap().success());
    let (head, tree) = fx.commit_file("source", "candidate", "candidate only change");
    let json = fx.cli_json(&["review", "--since", &base, "--root", root_str(&fx.repo)]);
    assert_eq!(json["steps_truncated"], true);
    let last = json["deltas"].as_array().unwrap().last().unwrap();
    assert_eq!(last["to_commit"], head);
    assert_eq!(last["to_tree"], tree);
    assert_eq!(last["files"][0]["path"], "source");
}
