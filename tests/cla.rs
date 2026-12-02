#![cfg(unix)]
//! The contributor license agreement check (issue #539): .github/workflows/cla.yml
//! runs for every pull request, forks included, and scripts/cla.py records
//! each signature on the `cla-signatures` branch and decides the `CLA`
//! status.
//!
//! The script runs here with python3 against a real bare Git repository as
//! the remote, since storing a signature is a Git fetch, commit and push;
//! the pull request, its commits and its comments are written as the files
//! the workflow fetches with `gh api`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};

static NEXT: AtomicU64 = AtomicU64::new(0);
const BRANCH: &str = "cla-signatures";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The sign line, read from the script that owns it.
fn sign_line() -> String {
    let script = fs::read_to_string(root().join("scripts/cla.py")).unwrap();
    let line = script
        .lines()
        .find_map(|l| l.strip_prefix("SIGN_LINE = \""))
        .expect("scripts/cla.py defines SIGN_LINE");
    line.trim_end_matches('"').to_string()
}

struct Remote(PathBuf);

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn user(login: &str, id: u64) -> Value {
    let kind = if login.ends_with("[bot]") {
        "Bot"
    } else {
        "User"
    };
    json!({"login": login, "id": id, "type": kind})
}

/// Pull request 7 as `gh api repos/R/pulls/7` gives it.
fn pull(author: Value, association: &str, commits: usize) -> Value {
    json!({"number": 7, "user": author, "author_association": association, "commits": commits})
}

fn commit(sha: &str, author: Value) -> Value {
    json!({"sha": sha, "author": author})
}

fn comment(by: Value, body: &str) -> Value {
    json!({"user": by, "body": body, "html_url": "https://github.com/o/r/pull/7#c1",
           "created_at": "2026-11-29T10:00:00Z"})
}

impl Remote {
    fn new() -> Remote {
        let dir = std::env::temp_dir().join(format!(
            "ls-cla-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let remote = Remote(dir);
        let init = Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(remote.bare())
            .status();
        assert!(init.unwrap().success(), "git init --bare");
        fs::write(remote.0.join("CLA.md"), "# CLA\n\nVersion 1, today\n").unwrap();
        remote
    }

    fn bare(&self) -> PathBuf {
        self.0.join("remote.git")
    }

    /// Runs the script once for pull request 7, opened by AUTHOR from outside
    /// the organization.
    fn check(&self, author: Value, commits: &[Value], comments: &[Value]) -> (bool, Value, String) {
        self.run(&pull(author, "NONE", commits.len()), commits, comments, "")
    }

    /// Runs the script once, in a work directory of its own as each CI run
    /// has. Returns its exit success, the status it printed and stderr.
    fn run(
        &self,
        pull: &Value,
        commits: &[Value],
        comments: &[Value],
        exempt: &str,
    ) -> (bool, Value, String) {
        self.run_with_permission(pull, commits, comments, exempt, &Value::Null)
    }

    fn run_with_permission(
        &self,
        pull: &Value,
        commits: &[Value],
        comments: &[Value],
        exempt: &str,
        permission: &Value,
    ) -> (bool, Value, String) {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let run = self.0.join(format!("run-{n}"));
        fs::create_dir_all(&run).unwrap();
        fs::write(run.join("pull.json"), pull.to_string()).unwrap();
        let lines = |items: &[Value]| items.iter().map(|v| format!("{v}\n")).collect::<String>();
        fs::write(run.join("commits.jsonl"), lines(commits)).unwrap();
        fs::write(run.join("comments.jsonl"), lines(comments)).unwrap();
        fs::write(run.join("permission.json"), permission.to_string()).unwrap();
        let out = Command::new("python3")
            .args(["-I", "-B"])
            .arg(root().join("scripts/cla.py"))
            .arg("--pull")
            .arg(run.join("pull.json"))
            .arg("--commits")
            .arg(run.join("commits.jsonl"))
            .arg("--comments")
            .arg(run.join("comments.jsonl"))
            .arg("--cla")
            .arg(self.0.join("CLA.md"))
            .args(["--exempt", exempt])
            .arg("--opener-permission")
            .arg(run.join("permission.json"))
            .arg("--work")
            .arg(run.join("signatures"))
            .arg("--remote")
            .arg(self.bare())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("python3 runs scripts/cla.py");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let status = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        (
            out.status.success(),
            status,
            String::from_utf8_lossy(&out.stderr).into(),
        )
    }

    /// The signatures stored on the remote's branch, or None without the branch.
    fn stored(&self) -> Option<Vec<Value>> {
        let shown = Command::new("git")
            .arg("--git-dir")
            .arg(self.bare())
            .args(["show", &format!("{BRANCH}:signatures.json")])
            .output()
            .unwrap();
        shown
            .status
            .success()
            .then(|| serde_json::from_slice(&shown.stdout).unwrap())
    }
}

fn state(status: &Value) -> &str {
    status["state"].as_str().unwrap_or("none")
}

#[test]
fn a_fork_contributor_signs_by_comment_once_for_every_later_pull_request() {
    let remote = Remote::new();
    let alice = user("alice", 101);
    let commits = [commit("a".repeat(40).as_str(), alice.clone())];

    let (ok, status, err) = remote.check(alice.clone(), &commits, &[]);
    assert!(ok, "{err}");
    assert_eq!(state(&status), "failure");
    assert_eq!(status["context"], "CLA");
    assert!(
        status["description"].as_str().unwrap().contains("alice"),
        "{status}"
    );
    assert!(status["description"].as_str().unwrap().len() <= 140);
    assert_eq!(
        remote.stored(),
        None,
        "nothing is stored before a signature"
    );

    let signed = [comment(alice.clone(), &format!("  {}\n", sign_line()))];
    let (ok, status, err) = remote.check(alice.clone(), &commits, &signed);
    assert!(ok, "{err}");
    assert_eq!(state(&status), "success", "{status}");
    let stored = remote
        .stored()
        .expect("the signature is pushed to the branch");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0]["id"], 101);
    assert_eq!(stored[0]["login"], "alice");
    assert_eq!(stored[0]["cla_version"], 1);
    assert_eq!(stored[0]["pull_request"], 7);

    // A later pull request, with no comment, passes on the stored record;
    // a second contributor's signature is added beside the first.
    let (_, status, _) = remote.check(alice.clone(), &commits, &[]);
    assert_eq!(state(&status), "success", "{status}");
    let bob = user("bob", 202);
    let both = [
        commit(&"b".repeat(40), bob.clone()),
        commit(&"c".repeat(40), alice.clone()),
    ];
    let (_, status, _) = remote.check(bob.clone(), &both, &[comment(bob.clone(), &sign_line())]);
    assert_eq!(state(&status), "success", "{status}");
    let ids: Vec<_> = remote
        .stored()
        .unwrap()
        .iter()
        .map(|s| s["id"].clone())
        .collect();
    assert_eq!(ids, [json!(101), json!(202)]);

    // A new version of the agreement asks everyone again.
    fs::write(remote.0.join("CLA.md"), "# CLA\n\nVersion 2, later\n").unwrap();
    let (_, status, _) = remote.check(alice, &commits, &[]);
    assert_eq!(state(&status), "failure", "{status}");
}

/// Two pull requests' runs can push at once, and GitHub refuses the one
/// that is no longer a fast-forward; that run fetches the branch again and
/// records its signature on top. A pre-receive hook refuses the first push;
/// bob's signature, stored before, must survive the retry.
#[test]
fn a_refused_push_is_retried_on_the_branch_as_it_now_is() {
    use std::os::unix::fs::PermissionsExt;
    let remote = Remote::new();
    let bob = user("bob", 202);
    let (_, status, _) = remote.check(
        bob.clone(),
        &[commit(&"b".repeat(40), bob.clone())],
        &[comment(bob, &sign_line())],
    );
    assert_eq!(state(&status), "success", "{status}");
    let hook = remote.bare().join("hooks/pre-receive");
    let marker = remote.0.join("refused-once");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\ncat >/dev/null\n[ -e '{}' ] && exit 0\ntouch '{}'\necho busy >&2\nexit 1\n",
            marker.display(),
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let alice = user("alice", 101);
    let commits = [commit(&"a".repeat(40), alice.clone())];
    let (ok, status, err) = remote.check(alice.clone(), &commits, &[comment(alice, &sign_line())]);
    assert!(ok, "{err}");
    assert_eq!(state(&status), "success", "{status}");
    assert!(err.contains("trying again"), "{err}");
    let ids: Vec<_> = remote
        .stored()
        .unwrap()
        .iter()
        .map(|s| s["id"].clone())
        .collect();
    assert_eq!(
        ids,
        [json!(101), json!(202)],
        "both signatures survive the retry"
    );
}

#[test]
fn maintainers_and_bots_pass_without_signing() {
    let remote = Remote::new();
    let owner = user("the-owner", 1);
    let commits = [
        commit(&"a".repeat(40), owner.clone()),
        commit(&"b".repeat(40), user("dependabot[bot]", 49699333)),
    ];
    for association in ["OWNER", "MEMBER"] {
        let opened = pull(owner.clone(), association, commits.len());
        let (ok, status, err) = remote.run(&opened, &commits, &[], "");
        assert!(ok, "{err}");
        assert_eq!(state(&status), "success", "{association}: {status}");
    }
    // A collaborator outside the organization signs like anyone else.
    let opened = pull(owner.clone(), "COLLABORATOR", commits.len());
    let (_, status, _) = remote.run(&opened, &commits, &[], "");
    assert_eq!(state(&status), "failure", "{status}");

    // Another maintainer's commit in an outside pull request: exempt only
    // when CLA_EXEMPT names them (any case, commas or spaces).
    let alice = user("alice", 101);
    let mixed = [commit(&"c".repeat(40), user("Second-Maintainer", 2))];
    let signs = [comment(alice.clone(), &sign_line())];
    let opened = pull(alice.clone(), "NONE", mixed.len());
    let (_, status, _) = remote.run(&opened, &mixed, &signs, "");
    assert_eq!(state(&status), "failure", "{status}");
    let (_, status, _) = remote.run(&opened, &mixed, &signs, "x-y, second-maintainer");
    assert_eq!(state(&status), "success", "{status}");
    let ids: Vec<_> = remote
        .stored()
        .unwrap()
        .iter()
        .map(|s| s["id"].clone())
        .collect();
    assert_eq!(ids, [json!(101)], "an exempt maintainer gets no signature");

    let (ok, _, err) = remote.run(&opened, &mixed, &signs, "not/a-login");
    assert!(!ok && err.contains("not/a-login"), "{err}");
}

#[test]
fn an_unsigned_opener_or_an_author_email_without_an_account_fails() {
    let remote = Remote::new();
    // Commits that name a maintainer as author, opened by someone else:
    // the author is only an email anyone can set, the opener is not.
    let mallory = user("mallory", 666);
    let spoofed = [commit(&"a".repeat(40), user("the-owner", 1))];
    let opened = pull(mallory, "NONE", spoofed.len());
    let (_, status, _) = remote.run(&opened, &spoofed, &[], "the-owner");
    assert_eq!(state(&status), "failure");
    assert!(
        status["description"].as_str().unwrap().contains("mallory"),
        "{status}"
    );

    // A signed outside opener's commit under an email no account has:
    // nobody signed for its author.
    let alice = user("alice", 101);
    let no_account = [commit(&"d".repeat(40), Value::Null)];
    let signs = [comment(alice.clone(), &sign_line())];
    let opened = pull(alice, "NONE", no_account.len());
    let (_, status, _) = remote.run(&opened, &no_account, &signs, "");
    assert_eq!(state(&status), "failure");
    assert!(
        status["description"]
            .as_str()
            .unwrap()
            .contains("dddddddddddd"),
        "{status}"
    );
    // A maintainer who opens it answers for such a commit, as the owner's
    // own rolling pull request does for commits made under a test's
    // identity (seen on 29 November 2026).
    let opened = pull(user("the-owner", 1), "OWNER", no_account.len());
    let (_, status, _) = remote.run(&opened, &no_account, &[], "");
    assert_eq!(state(&status), "success", "{status}");
}

#[test]
fn an_admin_opener_covers_unknown_authors_on_an_internal_promotion() {
    let remote = Remote::new();
    let mut pr = pull(user("lead", 70), "CONTRIBUTOR", 1);
    pr["base"] = json!({"repo":{"id":31}});
    pr["head"] = pr["base"].clone();
    let unknown = [commit(&"a".repeat(40), Value::Null)];
    let admin = json!({"permission":"admin","user":{"id":70}});
    let check = |pr: &Value, permission: &Value, commits: &[Value], expected| {
        let (ok, status, err) = remote.run_with_permission(pr, commits, &[], "", permission);
        assert!(ok, "{err}");
        assert_eq!(state(&status), expected, "{status}");
    };
    check(&pr, &admin, &unknown, "success");
    let unsigned = [commit(&"b".repeat(40), user("contributor", 71))];
    check(&pr, &admin, &unsigned, "failure");
    check(&pr, &Value::Null, &unknown, "failure");
    for permission in [
        json!({"permission":"admin","user":{"id":71}}),
        json!({"permission":"write","user":{"id":70}}),
    ] {
        check(&pr, &permission, &unknown, "failure");
    }
    pr["head"]["repo"]["id"] = json!(32);
    check(&pr, &admin, &unknown, "failure");
}

#[test]
fn only_an_author_s_comment_of_the_exact_line_signs() {
    let remote = Remote::new();
    let alice = user("alice", 101);
    let commits = [commit(&"a".repeat(40), alice.clone())];
    let comments = [
        // Someone who wrote none of the pull request cannot sign for it.
        comment(user("eve", 303), &sign_line()),
        // A quote of the line inside other text is not a signature.
        comment(
            alice.clone(),
            &format!("Do I have to say \"{}\"?", sign_line()),
        ),
        comment(user("helper[bot]", 404), &sign_line()),
    ];
    let (ok, status, err) = remote.check(alice, &commits, &comments);
    assert!(ok, "{err}");
    assert_eq!(state(&status), "failure", "{status}");
    assert_eq!(remote.stored(), None);
}

#[test]
fn more_commits_than_were_read_is_an_error_not_a_status() {
    let remote = Remote::new();
    let alice = user("alice", 101);
    // A commit list shorter than the pull request's count (GitHub's
    // pull-request commits endpoint stops at 250) must not pass on the
    // commits that were listed.
    let cut_short = pull(alice.clone(), "NONE", 300);
    let listed = [commit(&"a".repeat(40), alice.clone())];
    let (ok, status, err) = remote.run(&cut_short, &listed, &[comment(alice, &sign_line())], "");
    assert!(!ok);
    assert_eq!(
        status,
        Value::Null,
        "no status is printed, so a required check stays unset"
    );
    assert!(err.contains("300 commits and 1 were read"), "{err}");
    assert_eq!(remote.stored(), None);
}

/// The workflow's own text, read as data: it runs for fork pull requests,
/// never on their code, and uses the script's sign line and files.
#[test]
fn the_workflow_runs_on_fork_pull_requests_without_their_code() {
    let text = fs::read_to_string(root().join(".github/workflows/cla.yml")).unwrap();
    let on = text
        .split("\non:\n")
        .nth(1)
        .unwrap()
        .split("\npermissions:")
        .next()
        .unwrap();
    // pull_request_target is the trigger that gets a writing token for a
    // fork's pull request; pull_request gets a read-only one there.
    assert!(
        on.lines().any(|l| l.starts_with("  pull_request_target:")),
        "{on}"
    );
    assert!(
        !on.lines().any(|l| l.starts_with("  pull_request:")),
        "{on}"
    );
    assert!(on.lines().any(|l| l.trim_end() == "  merge_group:"), "{on}");
    assert!(text.contains("\npermissions: {}\n"));
    // Checkout takes its default ref (the base branch); nothing names the head.
    assert!(
        !text.contains("ref:"),
        "the workflow checks out something other than the base"
    );
    assert!(!text.contains(".head.ref") && !text.contains("head_ref"));
    assert!(!text.contains("github.event.pull_request.head"));
    assert!(text.contains("persist-credentials: false"));
    assert!(text.contains(&format!(
        "contains(github.event.comment.body, '{}')",
        sign_line()
    )));
    // Every commit is read: compare pages past the 250 the pull request's
    // own commits endpoint stops at (the rolling pull request had 323).
    assert!(text.contains("\"repos/$REPO/compare/$base...$sha?per_page=100\""));
    assert!(!text.contains("pulls/$PR/commits\""));
    // Maintainers come from a repository variable, through the environment.
    assert!(text.contains("CLA_EXEMPT: ${{ vars.CLA_EXEMPT }}"));
    assert!(text.contains("--exempt \"$CLA_EXEMPT\""));
    for doc in ["CLA.md", "CONTRIBUTING.md"] {
        let body = fs::read_to_string(root().join(doc)).unwrap();
        assert!(
            body.contains(&sign_line()),
            "{doc} does not quote the sign line"
        );
    }
}
