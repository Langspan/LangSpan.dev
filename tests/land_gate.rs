#![cfg(unix)]
//! `langspan land COMMIT...` (issue #725, ADR 0054): a session's own commits
//! landed on the integration branch under the gate the repository declares.
//! What is verified is Git (in-memory replay, a fast-forward push to a real
//! remote), the coordinator's push turn across processes and a real gate
//! command, so these run the real CLI against a real coordinator and real
//! repositories.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
    time::Duration,
};

#[path = "land_gate/checkout.rs"]
mod checkout;
#[path = "land_gate/direct.rs"]
mod direct;
#[path = "land_gate/land_json.rs"]
mod land_json;
#[path = "land_gate/ready.rs"]
mod ready;
#[path = "land_gate/submission.rs"]
mod submission;
mod support;
use support::{Owned, git};

/// Fails when the tree holds `fail.txt`; waits for `$LAND_HOLD` to exist,
/// at most 20 s, when that is set; adds a line to `$LAND_COUNT` per run
/// when that is set.
const GATE: &str = r#"#!/bin/sh
if [ -n "$LANGSPAN_TEST_GATE_PATH" ]; then pwd -P > "$LANGSPAN_TEST_GATE_PATH"; fi
if [ -n "$LAND_HOLD" ]; then
  n=0; while [ ! -e "$LAND_HOLD" ] && [ $n -lt 400 ]; do sleep 0.05; n=$((n+1)); done
fi
if [ -n "$LAND_COUNT" ]; then echo "$(ls | tr '\n' ' ')" >> "$LAND_COUNT"; fi
echo "gate ran on $(cat a.txt)"
if [ -e fail.txt ]; then echo "error: fail.txt says $(cat fail.txt)"; exit 3; fi
"#;
const CONFIG: &str = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"]}"#;

struct World {
    base: PathBuf,
    daemon: Owned,
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-land-gate");
        let hub = base.join("hub.git");
        git(
            &base,
            &["init", "-q", "--bare", "-b", "main", hub.to_str().unwrap()],
        );
        let work = base.join("work");
        git(
            &base,
            &["clone", "-q", hub.to_str().unwrap(), work.to_str().unwrap()],
        );
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["checkout", "-q", "-b", "trunk"]);
        fs::create_dir(work.join(".langspan")).unwrap();
        fs::write(work.join(".langspan/land.json"), CONFIG).unwrap();
        fs::write(work.join("gate.sh"), GATE).unwrap();
        fs::write(work.join("a.txt"), "base\n").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "base"]);
        git(&work, &["push", "-q", "origin", "trunk"]);
        let state = base.join("state");
        support::private_dir(&state);
        let daemon = support::coordinator(&state);
        let world = Self { base, daemon };
        let add = [
            "workspace",
            "add",
            "app",
            work.to_str().unwrap(),
            "--request-id",
            "ws",
        ];
        let added = world.land_cli(&add, &[]);
        assert!(added.status.success(), "{added:?}");
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn hub(&self) -> PathBuf {
        self.base.join("hub.git")
    }
    fn command(&self, args: &[&str], env: &[(&str, &Path)]) -> Process {
        let mut command = support::gate_command();
        command
            .current_dir(self.work())
            .env("TMPDIR", &self.base)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("LANGSPAN_TEST_GATE_PATH")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in env {
            command.env(name, value);
        }
        command
    }
    fn land_cli(&self, args: &[&str], env: &[(&str, &Path)]) -> Output {
        let mut args = args.to_vec();
        if args.first() != Some(&"workspace") {
            args.extend(["--session", "s1"]);
        }
        self.command(&args, env).output().unwrap()
    }
    /// A commit on the shared checkout's `trunk`, by `author`, as `commit
    /// --mine` would make it.
    fn commit(&self, author: &str, file: &str, text: &str) -> String {
        let work = self.work();
        fs::write(work.join(file), text).unwrap();
        git(&work, &["add", file]);
        let name = format!("user.name={author}");
        git(&work, &["-c", &name, "commit", "-q", "-m", file]);
        git(&work, &["rev-parse", "HEAD"]).trim().to_owned()
    }
    fn hub_trunk(&self) -> String {
        git(&self.hub(), &["rev-parse", "trunk"]).trim().to_owned()
    }
    fn hub_file(&self, file: &str) -> Option<String> {
        let output = Process::new("git")
            .arg("-C")
            .arg(self.hub())
            .args(["show", &format!("trunk:{file}")])
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
    /// Everything about the shared checkout a landing must not move.
    fn checkout(&self) -> String {
        let work = self.work();
        [
            &["symbolic-ref", "HEAD"][..],
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads/",
            ],
            &["status", "--porcelain"],
            &["worktree", "list", "--porcelain"],
        ]
        .iter()
        .map(|args| git(&work, args))
        .collect()
    }
    fn queue(&self) -> serde_json::Value {
        let output = self
            .command(&["land-queue", "app", "--onto", "trunk", "--json"], &[])
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.daemon.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn lands_only_the_named_commits_once_the_gate_passes_on_exactly_that_result() {
    let w = World::new();
    w.commit("Other", "other.txt", "theirs\n");
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let before = w.checkout();
    let gate_path = w.base.join("gate-path");
    let refused = w.land_cli(&["land", &mine], &[]);
    let said = text(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("builds on 1 unlanded commit(s) not named here: ")
            && said.contains(
                " other.txt (no session recorded making it). Landing without them would leave their changes out"
            )
            && said.contains("or pass --alone"),
        "{said}"
    );
    assert_eq!(w.hub_file("mine.txt"), None, "nothing lands when refused");
    let landed = w.land_cli(
        &["land", &mine, "--alone"],
        &[("LANGSPAN_TEST_GATE_PATH", &gate_path)],
    );
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(said.contains("LANDED "), "{said}");
    assert!(said.contains("1 commit(s)"), "{said}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
    assert_eq!(w.hub_file("other.txt"), None, "only the named commit lands");
    let hub = w.hub();
    assert_eq!(
        git(&hub, &["log", "-1", "--format=%an %s", "trunk"]).trim(),
        "Alice mine.txt"
    );
    assert_eq!(
        git(&hub, &["rev-list", "--count", "trunk"]).trim(),
        "2",
        "linear"
    );
    let path = fs::read_to_string(gate_path).unwrap();
    let kept = format!(
        "worktree {}\nHEAD {}\ndetached\n\n",
        path.trim_end(),
        w.hub_trunk()
    );
    assert_eq!(w.checkout(), format!("{before}{kept}"));
    let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert_eq!(log, "gate ran on base\n");
    let again = w.land_cli(&["land", &mine], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again));
    assert!(text(&again).contains("Nothing to land"), "{}", text(&again));
}

/// Issue #1874: `land` cherry-picks, so the landed commit has a new ID
/// and the local branch was left "ahead 1, behind 1" with the same tree;
/// every lead realigned it by hand. When the local tip's tree is exactly
/// the landed tree, `land` moves the branch to the landed commit, and
/// nobody's uncommitted work changes. A tip with other content stays.
/// A commit whose parent is the remote tip lands as it is (#1883), so the
/// remote here already holds Bob's change under another ID, as an earlier
/// landing that rebuilt it leaves it, and Alice's commit is replayed; for
/// the second landing the remote has moved on, so `next` is replayed too
/// and the local tip, which lacks the remote's commit, stays.
#[test]
fn land_moves_the_local_branch_to_the_landed_commit_only_when_the_trees_match() {
    let w = World::new();
    let work = w.work();
    let bobs = w.commit("Bob", "bobs.txt", "bobs\n");
    let tree = git(&work, &["rev-parse", &format!("{bobs}^{{tree}}")]);
    let parent = format!("{bobs}~1");
    let rebuilt = ["commit-tree", tree.trim(), "-p", &parent, "-m", "bobs.txt"];
    let rebuilt = git(&work, &rebuilt).trim().to_owned();
    let to_trunk = format!("{rebuilt}:refs/heads/trunk");
    git(&work, &["push", "-q", "origin", &to_trunk]);
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    fs::write(work.join("a.txt"), "uncommitted by Bob\n").unwrap();
    let landed = w.land_cli(&["land", &mine], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    let hub_tip = w.hub_trunk();
    assert_ne!(hub_tip, mine, "the landing is a cherry-pick");
    assert!(
        said.contains(&format!(
            "Moved your local trunk from {mine} to the landed commit {hub_tip}"
        )),
        "{said}"
    );
    assert_eq!(git(&work, &["rev-parse", "trunk"]).trim(), hub_tip);
    assert_eq!(git(&work, &["status", "--porcelain"]), " M a.txt\n");
    let next = w.commit("Alice", "next.txt", "next\n");
    let theirs = w.commit("Bob", "theirs.txt", "theirs\n");
    let tree = format!("{hub_tip}^{{tree}}");
    let meanwhile = ["commit-tree", &tree, "-p", &hub_tip, "-m", "meanwhile"];
    let meanwhile = git(&work, &meanwhile).trim().to_owned();
    let to_trunk = format!("{meanwhile}:refs/heads/trunk");
    git(&work, &["push", "-q", "origin", &to_trunk]);
    let landed = w.land_cli(&["land", &next], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(
        said.contains("Your local trunk was not moved: its tree is not the landed commit's."),
        "{said}"
    );
    assert_eq!(git(&work, &["rev-parse", "trunk"]).trim(), theirs);
}

/// A field landing of commits on the tip, kept as they are (#1883), with
/// another local commit already on top: the local branch contains the
/// landed commit, so `land` says so rather than reporting a tree mismatch.
#[test]
fn land_says_the_local_branch_already_contains_a_landed_commit_it_kept() {
    let w = World::new();
    let work = w.work();
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let later = w.commit("Alice", "later.txt", "later\n");
    let landed = w.land_cli(&["land", &mine], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(w.hub_trunk(), mine);
    assert!(
        said.contains("Your local trunk already contains the landed commit, so it was not moved."),
        "{said}"
    );
    assert_eq!(git(&work, &["rev-parse", "trunk"]).trim(), later);
}

#[test]
fn with_no_commits_named_land_takes_the_sessions_own_unlanded_commit_mine_commits() {
    let w = World::new();
    let commit_mine = |session: &str, file: &str| {
        fs::write(w.work().join(file), format!("{file}\n")).unwrap();
        let args = ["commit", "--mine", "-m", file, "--session", session, file];
        let made = w.command(&args, &[]).output().unwrap();
        assert!(made.status.success(), "{}", text(&made));
    };
    commit_mine("s1", "one.txt");
    commit_mine("s2", "theirs.txt");
    commit_mine("s1", "two.txt");
    let landed = w.land_cli(&["land"], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(said.contains("2 commit(s)"), "{said}");
    let hub = w.hub();
    assert_eq!(
        git(&hub, &["log", "--format=%s", "trunk"]),
        "two.txt\none.txt\nbase\n",
        "this session's two, oldest first, and not the other session's"
    );
    let again = w.land_cli(&["land"], &[]);
    let said = text(&again);
    assert_eq!(again.status.code(), Some(0), "{said}");
    assert!(
        said.contains("No unlanded `commit --mine` commit"),
        "{said}"
    );
    assert_eq!(git(&hub, &["rev-list", "--count", "trunk"]).trim(), "3");
    let theirs = w
        .command(&["land", "--session", "s2"], &[])
        .output()
        .unwrap();
    assert_eq!(theirs.status.code(), Some(0), "{}", text(&theirs));
    assert_eq!(w.hub_file("theirs.txt").as_deref(), Some("theirs.txt\n"));
}

/// Issue #1884, owner decision of 20 December 2026: a named commit past
/// an unlanded commit that isn't named is refused whoever made it. A lead
/// landing its own commit over a worker's left the worker's changes out.
#[test]
fn a_named_commit_past_any_unlanded_commit_is_refused_until_named_or_alone() {
    let w = World::new();
    let commit_mine = |session: &str, file: &str| {
        fs::write(w.work().join(file), format!("{file}\n")).unwrap();
        let args = ["commit", "--mine", "-m", file, "--session", session, file];
        let made = w.command(&args, &[]).output().unwrap();
        assert!(made.status.success(), "{}", text(&made));
        git(&w.work(), &["rev-parse", "HEAD"]).trim().to_owned()
    };
    commit_mine("s1", "one.txt");
    let two = commit_mine("s1", "two.txt");
    let refused = w.land_cli(&["land", &two], &[]);
    let said = text(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("not named here: ") && said.contains(" one.txt (by s1)"),
        "{said}"
    );
    assert_eq!(w.hub_file("two.txt"), None, "{said}");
    let three = commit_mine("s2", "three.txt");
    let lead = w
        .command(&["land", &three, "--session", "s2"], &[])
        .output()
        .unwrap();
    let said = text(&lead);
    assert_eq!(lead.status.code(), Some(1), "{said}");
    assert!(
        said.contains("builds on 2 unlanded commit(s) not named here: ")
            && said.contains(" one.txt (by s1); ")
            && said.contains(" two.txt (by s1). Landing without them"),
        "{said}"
    );
    assert_eq!(w.hub_file("three.txt"), None, "{said}");
    let alone = w
        .command(&["land", &three, "--session", "s2", "--alone"], &[])
        .output()
        .unwrap();
    assert_eq!(alone.status.code(), Some(0), "{}", text(&alone));
    assert_eq!(w.hub_file("three.txt").as_deref(), Some("three.txt\n"));
    assert_eq!(w.hub_file("one.txt"), None);
}

/// The `close_issue` command of the test below: records its words, and
/// fails for issue 99.
const CLOSE: &str = "#!/bin/sh\necho \"$*\" >> \"$CLOSED\"\n[ \"$2\" != 99 ]\n";

fn land_with_issue_ci(green: bool) {
    let w = World::new();
    let work = w.work();
    let config = serde_json::json!({
        "version": 1, "onto": "main", "gate": ["sh", "gate.sh"],
        "close_issue": ["sh", "close.sh", "issue", "{issue}", "{commit}"],
        "issue_ci": ["sh", "ci.sh", "{commit}"]
    });
    fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
    fs::write(work.join("close.sh"), CLOSE).unwrap();
    fs::write(
        work.join("ci.sh"),
        "echo \"$1\" > \"$CHECKED\"\nread -r result < \"$CI_RESULT\"\n[ \"$result\" = green ]\n",
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "configure main"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    w.commit("Alice", "mine.txt", "mine\n");
    git(
        &work,
        &[
            "commit",
            "--amend",
            "-qm",
            "feat: one\n\nRefs #8\nCloses-after-green: #7",
        ],
    );
    let checked = w.base.join("checked");
    let result = w.base.join("ci-result");
    let closed = w.base.join("closed");
    assert!(
        Process::new("mkfifo")
            .arg(&result)
            .status()
            .unwrap()
            .success()
    );
    let child = Owned::spawn(&mut w.command(
        &["land", "HEAD", "--session", "s1"],
        &[
            ("CHECKED", &checked),
            ("CI_RESULT", &result),
            ("CLOSED", &closed),
        ],
    ));
    support::wait_until(
        "the landed commit's main CI check",
        Duration::from_secs(10),
        || fs::read_to_string(&checked).is_ok_and(|s| !s.trim().is_empty()),
    );
    let tip = git(&w.hub(), &["rev-parse", "main"]);
    assert_eq!(fs::read_to_string(checked).unwrap(), tip);
    assert!(!closed.exists());
    fs::write(result, if green { "green\n" } else { "red\n" }).unwrap();
    let out = child.wait_with_output();
    assert!(out.status.success(), "{}", text(&out));
    if green {
        assert_eq!(
            fs::read_to_string(closed).unwrap(),
            format!("issue 7 {tip}")
        );
    } else {
        assert!(!closed.exists());
        assert!(text(&out).contains("Not closed: #7."), "{}", text(&out));
    }
}

#[test]
fn deferred_issue_waits_for_green_main_ci() {
    land_with_issue_ci(true);
}

#[test]
fn deferred_issue_stays_open_after_red_main_ci() {
    land_with_issue_ci(false);
}

#[test]
fn repository_issue_ci_uses_the_policy_base_and_exact_main_sha() {
    let w = World::new();
    let work = w.work();
    fs::create_dir(work.join("scripts")).unwrap();
    fs::copy(".langspan/issue-ci.sh", work.join(".langspan/issue-ci.sh")).unwrap();
    fs::write(
        work.join("scripts/green-sha.sh"),
        "test \"$1\" = \"$EXPECTED_SHA\" && echo true",
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "trusted proof"]);
    let base = git(&work, &["rev-parse", "HEAD"]);
    let sha = w.commit("Dev", "scripts/green-sha.sh", "exit 1\n");
    let policy: serde_json::Value =
        serde_json::from_str(include_str!("../.langspan/land.json")).unwrap();
    let argv: Vec<_> = policy["issue_ci"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| {
            word.as_str()
                .unwrap()
                .replace("{base}", base.trim())
                .replace("{commit}", &sha)
                .replace("{repo}", "example/repo")
        })
        .collect();
    let gh = w.base.join("gh");
    support::write_executable(
        &gh,
        r#"#!/bin/sh
test "$1 $2 $3 $4 $5" = "run list --repo example/repo --workflow" || exit 1
test "$7 $8 $9" = "--branch main --event" || exit 1
test "${10} ${11} ${12}" = "push --commit $EXPECTED_SHA" || exit 1
case "$6" in
  check.yml) echo success ;;
  windows.yml) echo "$WINDOWS" ;;
  *) exit 1 ;;
esac
"#,
    );
    let mut dirs = vec![w.base.clone()];
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let path = std::env::join_paths(dirs).unwrap();
    for (windows, expected) in [("failure", false), ("success", true)] {
        let out = Process::new(&argv[0])
            .args(&argv[1..])
            .current_dir(&work)
            .env("PATH", &path)
            .env("EXPECTED_SHA", &sha)
            .env("WINDOWS", windows)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), expected, "{}", text(&out));
    }
}

#[test]
fn a_landing_runs_close_issue_for_each_issue_its_commits_fix() {
    let w = World::new();
    let work = w.work();
    let config = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "close_issue": ["sh", "close.sh", "issue", "{issue}", "landed as {commit}"]}"#;
    fs::write(work.join(".langspan/land.json"), config).unwrap();
    fs::write(work.join("close.sh"), CLOSE).unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "close issues"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let commit = |file: &str, message: &str| {
        fs::write(work.join(file), "x\n").unwrap();
        git(&work, &["add", file]);
        git(&work, &["commit", "-q", "-m", message]);
        git(&work, &["rev-parse", "HEAD"]).trim().to_owned()
    };
    let first = commit("one.txt", "feat: one\n\nFixes #7\nPart of #8");
    let second = commit("two.txt", "fix: two (closes #99, fixes #7)");
    let closed = w.base.join("closed.txt");
    let landed = w.land_cli(&["land", &first, &second], &[("CLOSED", &closed)]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    let tip = w.hub_trunk();
    assert_eq!(
        fs::read_to_string(&closed).unwrap(),
        format!("issue 7 landed as {tip}\nissue 99 landed as {tip}\n"),
        "once per issue, with the landed commit; never #8"
    );
    assert!(
        said.contains("Closed #7, which these commits fix."),
        "{said}"
    );
    assert!(said.contains("Not closed: #99."), "{said}");
    fs::remove_file(&closed).unwrap();
    let broken = commit("fail.txt", "fix: broken\n\nFixes #5");
    let refused = w.land_cli(&["land", &broken], &[("CLOSED", &closed)]);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert!(!closed.exists(), "{}", text(&refused));
}

/// With `"promote": true`, a pushed landing starts `promote --follow` in the
/// background and names its log. Here the remote is not on GitHub, so the
/// follower's run fails: the landing still stands, and a refused landing
/// starts nothing.
#[test]
fn with_promote_a_landing_starts_a_follower_once_pushed_and_a_failed_promotion_leaves_it_landed() {
    let w = World::new();
    let work = w.work();
    let config = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "promote": true}"#;
    fs::write(work.join(".langspan/land.json"), config).unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "promote after landing"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let landed = w.land_cli(&["land", &mine, "--json"], &[]);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    let said: serde_json::Value = serde_json::from_slice(&landed.stdout).unwrap();
    assert_eq!(said["landing"]["result"], "landed", "{said}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
    let log = said["promotion"]["following"]["log"]
        .as_str()
        .unwrap_or_else(|| panic!("no follower was started: {said}"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let ran = loop {
        let ran = fs::read_to_string(log).unwrap_or_default();
        if ran.contains(r#""level":"error""#) || std::time::Instant::now() > deadline {
            break ran;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert!(ran.contains("nothing was shipped"), "{ran}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
    let next = w.commit("Alice", "next.txt", "next\n");
    let printed = w.land_cli(&["land", &next], &[]);
    let said = text(&printed);
    assert_eq!(printed.status.code(), Some(0), "{said}");
    assert!(
        said.contains("Promotion follows in the background"),
        "{said}"
    );
    let broken = w.commit("Alice", "fail.txt", "broken\n");
    let refused = w.land_cli(&["land", &broken, "--json"], &[]);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    let said: serde_json::Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert!(said.get("promotion").is_none(), "{said}");
}

#[test]
fn the_first_failed_gate_keeps_its_reported_log_after_a_second_gate() {
    let w = World::new();
    let broken = w.commit(
        "Alice",
        "fail.txt",
        "FAIL inventory::counts\nerror: expected three items\n",
    );
    let first = w.land_cli(&["land", &broken], &[]);
    let message = text(&first);
    assert_eq!(first.status.code(), Some(1), "{message}");
    let (_, location) = message.split_once("its whole output is in ").unwrap();
    let (reported, _) = location.split_once(". Fix it here").unwrap();
    let passing = w.commit("Bob", "a.txt", "second gate\n");
    let second = w.land_cli(&["land", &passing, "--alone"], &[]);
    assert!(second.status.success(), "{}", text(&second));
    let original = fs::read_to_string(reported).unwrap();
    assert!(original.contains("FAIL inventory::counts"), "{original}");
    assert!(
        original.contains("error: expected three items"),
        "{original}"
    );
    let latest = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert_eq!(latest, "gate ran on second gate\n");
    let history = w.queue().to_string();
    assert!(history.contains("inventory::counts"), "{history}");
    assert!(history.contains("expected three items"), "{history}");
}

#[test]
fn the_queue_keeps_tests_named_only_in_the_gates_failure_list() {
    let w = World::new();
    let work = w.work();
    fs::write(
        work.join("gate.sh"),
        r#"
if [ -e fail.txt ]; then
  echo 'stock::count' > "$LANGSPAN_GATE_FAILURES"
  echo 'stock::price' >> "$LANGSPAN_GATE_FAILURES"
  echo 'error: inventory did not match'
  exit 1
fi
"#,
    )
    .unwrap();
    git(&work, &["add", "gate.sh"]);
    git(&work, &["commit", "-qm", "report failed inventory checks"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let commit = w.commit("Alice", "fail.txt", "break stock checks");
    let failed = w.land_cli(&["land", &commit, "--json"], &[]);
    assert_eq!(failed.status.code(), Some(1), "{}", text(&failed));
    let record: serde_json::Value = serde_json::from_slice(&failed.stdout).unwrap();
    fs::remove_file(record["log"].as_str().unwrap()).unwrap();
    let queue = w
        .command(&["land-queue", "app", "--onto", "trunk"], &[])
        .output()
        .unwrap();
    assert!(queue.status.success(), "{}", text(&queue));
    for expected in [
        "stock::count",
        "stock::price",
        "error: inventory did not match",
    ] {
        assert!(text(&queue).contains(expected), "{}", text(&queue));
    }
}

#[test]
fn a_failing_gate_lands_nothing_and_prints_its_real_error_first() {
    let w = World::new();
    let tip = w.hub_trunk();
    let mine = w.commit("Alice", "fail.txt", "broken\n");
    let refused = w.land_cli(&["land", &mine], &[]);
    let stdout = String::from_utf8_lossy(&refused.stdout).into_owned();
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert_eq!(w.hub_trunk(), tip, "nothing was pushed");
    let at = |needle: &str| {
        stdout
            .lines()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not in {stdout}"))
    };
    assert!(
        at("error: fail.txt says broken") < at("Not landed"),
        "{stdout}"
    );
    assert!(stdout.contains("Nothing was pushed."), "{stdout}");
    assert!(stdout.contains("land-gate-app.log"), "{stdout}");
}

/// A gate that fails the tests `failing.txt` lists and names them in
/// `$LANGSPAN_GATE_FAILURES`; with `$LANGSPAN_GATE_ONLY` it runs only the
/// tests that file names. Adds a line to `$LAND_COUNT` per run.
const NAMING_GATE: &str = r#"#!/bin/sh
echo "run only=${LANGSPAN_GATE_ONLY:+yes}" >> "$LAND_COUNT"
[ -e failing.txt ] || exit 0
if [ -n "$LANGSPAN_GATE_ONLY" ]; then
  grep -Fx -f "$LANGSPAN_GATE_ONLY" failing.txt > "$LANGSPAN_GATE_FAILURES" || true
else
  cat failing.txt > "$LANGSPAN_GATE_FAILURES"
fi
if [ -s "$LANGSPAN_GATE_FAILURES" ]; then echo "FAIL $(cat "$LANGSPAN_GATE_FAILURES")"; exit 1; fi
"#;

/// Trunk fails a test: a landing that adds no failure lands, one that adds
/// one is refused, and the base is run once per base commit (issue #877).
#[test]
fn a_landing_is_refused_only_for_a_failure_the_base_does_not_have() {
    let w = World::new();
    let work = w.work();
    let config = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "naming-gate.sh"]}"#;
    fs::write(work.join(".langspan/land.json"), config).unwrap();
    fs::write(work.join("naming-gate.sh"), NAMING_GATE).unwrap();
    fs::write(work.join("failing.txt"), "graph a_red\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "trunk fails a_red"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let count = w.base.join("count");
    let runs = || fs::read_to_string(&count).unwrap_or_default();
    let env = [("LAND_COUNT", count.as_path())];

    let clean = w.commit("Alice", "x.txt", "x\n");
    let landed = w.land_cli(&["land", &clean], &env);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    assert!(text(&landed).contains("LANDED "), "{}", text(&landed));
    assert!(w.hub_file("x.txt").is_some());
    assert_eq!(runs(), "run only=\nrun only=yes\n");
    let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert!(log.contains("FAIL graph a_red"), "{log}");
    assert!(log.contains("fails each of these too"), "{log}");
    assert!(log.contains("  graph a_red"), "{log}");

    let tip = w.hub_trunk();
    let breaking = w.commit("Bob", "failing.txt", "graph a_red\ngraph b_new\n");
    let refused = w.land_cli(&["land", &breaking], &env);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert!(
        text(&refused).contains("Nothing was pushed."),
        "{}",
        text(&refused)
    );
    assert_eq!(w.hub_trunk(), tip);
    assert_eq!(runs().lines().count(), 4, "{}", runs());

    let another = w.commit("Carol", "y.txt", "y\n");
    let landed = w.land_cli(&["land", &another, "--alone"], &env);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    assert!(w.hub_file("y.txt").is_some());
    assert_eq!(w.hub_file("failing.txt").as_deref(), Some("graph a_red\n"));
    assert_eq!(runs().lines().count(), 5, "{}", runs());
}

fn quarantine_of_issue_7(test: &str, expires_in_days: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (year, month, day) = langspan::person::today::civil_from_days(
        i64::try_from(now / 86_400).unwrap() + expires_in_days,
    );
    format!(
        r#"{{"version": 1, "tests": [{{"test": "{test}", "issue": 7, "expires": "{year:04}-{month:02}-{day:02}"}}]}}"#
    )
}

fn two_tier_world() -> World {
    let w = World::new();
    let work = w.work();
    fs::write(
        work.join(".langspan/promotion.json"),
        serde_json::to_vec(&serde_json::json!({
            "full": ["sh", "full.sh"], "platform": std::env::consts::OS,
            "workflow": "ci.yml", "jobs": ["suite"], "hosted_policy": ["full.sh"]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(work.join("gate.sh"), NAMING_GATE).unwrap();
    fs::write(work.join("full.sh"), "test ! -f \"$LAND_FULL_RED\"\n").unwrap();
    fs::write(work.join("failing.txt"), "graph a_red\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "configure full verification"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    w
}

#[test]
fn two_tier_landings_diagnose_from_the_last_full_check_on_the_base_tree() {
    let w = two_tier_world();
    let work = w.work();
    let base = w.hub_trunk();
    let count = w.base.join("count");
    let flag = w.base.join("red");
    let env = [
        ("LAND_COUNT", count.as_path()),
        ("LAND_FULL_RED", flag.as_path()),
    ];
    let record = || {
        w.command(
            &[
                "check",
                "run",
                "app",
                "--name",
                "full-gate",
                "--",
                "sh",
                "full.sh",
            ],
            &env,
        )
        .output()
        .unwrap()
    };
    let mut observed = Vec::new();
    for verdict in ["passed", "failed"] {
        git(&work, &["checkout", "-q", "--detach", &base]);
        if verdict == "failed" {
            fs::write(&flag, "").unwrap();
        }
        let full = record();
        assert_eq!(
            full.status.success(),
            verdict == "passed",
            "{}",
            text(&full)
        );
        let change = w.commit("Alice", "failing.txt", &format!("graph {verdict}\n"));
        if verdict == "passed" {
            fs::write(&flag, "").unwrap();
        } else {
            fs::remove_file(&flag).unwrap();
        }
        let unrelated = record();
        assert_ne!(unrelated.status.success(), verdict == "passed");
        let start = std::time::Instant::now();
        let result = w.land_cli(&["land", &change], &env);
        let elapsed = start.elapsed();
        let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
        eprintln!(
            "base fixture {verdict}: {elapsed:?}, exit {:?}, {}",
            result.status.code(),
            log.lines()
                .find(|line| line.contains("full check on the base tree"))
                .unwrap_or("no recorded result")
        );
        observed.push((
            result.status.code(),
            log.contains(&format!("full check on the base tree {verdict}")),
            fs::read_to_string(&count).unwrap(),
        ));
    }
    assert_eq!(
        observed,
        [
            (Some(1), true, "run only=\n".into()),
            (Some(1), true, "run only=\nrun only=\n".into())
        ]
    );
    assert_eq!(w.hub_trunk(), base);
}

#[test]
fn missing_or_wrong_full_evidence_never_excuses_an_inherited_selected_failure() {
    let w = two_tier_world();
    let base = w.hub_trunk();
    let record = w
        .command(
            &["check", "run", "app", "--name", "full-gate", "--", "true"],
            &[],
        )
        .output()
        .unwrap();
    assert!(record.status.success(), "{}", text(&record));
    let change = w.commit("Alice", "doc.txt", "docs");
    let count = w.base.join("count");
    let result = w.land_cli(&["land", &change], &[("LAND_COUNT", count.as_path())]);
    assert_eq!(result.status.code(), Some(1), "{}", text(&result));
    assert_eq!(w.hub_trunk(), base);
    assert_eq!(fs::read_to_string(count).unwrap(), "run only=\n");
    assert!(
        fs::read_to_string(w.base.join("state/land-gate-app.log"))
            .unwrap()
            .contains("no applicable full check")
    );
}

#[test]
fn a_saved_local_full_verification_diagnoses_a_failed_tier_one_check() {
    let w = two_tier_world();
    let work = w.work();
    let main = w.hub_trunk();
    let head = w.commit("Alice", "new", "snapshot");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let url = "https://github.com/example/app.git";
    git(
        &work,
        &[
            "config",
            &format!("url.{}.insteadOf", w.hub().display()),
            url,
        ],
    );
    git(&work, &["config", "remote.origin.url", url]);
    let tree = git(&work, &["rev-parse", "HEAD^{tree}"]);
    let policy = git(&work, &["rev-parse", "HEAD~1^{tree}"]);
    let id = langspan::hook::wire_id("full", &["example/app", &head, &main, &main]);
    let dir = w.base.join("state/promotion-proof");
    support::private_dir(&dir);
    let path = dir.join(id);
    fs::write(&path, serde_json::to_vec(&serde_json::json!({"version":1, "repository":"example/app",
        "head":head, "base":main,"tree":tree.trim(), "policy":policy.trim(), "platform":std::env::consts::OS,
        "command":["sh","full.sh"],"result":"passed"})).unwrap()).unwrap();
    fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let change = w.commit("Alice", "failing.txt", "graph newly_failed\n");
    let count = w.base.join("count");
    let result = w.land_cli(&["land", &change], &[("LAND_COUNT", count.as_path())]);
    assert_eq!(result.status.code(), Some(1), "{}", text(&result));
    let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert!(log.contains("full check on the base tree passed"), "{log}");
    assert_eq!(fs::read_to_string(count).unwrap(), "run only=\n");
}

#[test]
fn a_quarantined_failure_lands_named_and_a_stale_entry_fails_until_removed() {
    let w = World::new();
    let work = w.work();
    let config = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "naming-gate.sh"], "quarantine": ".langspan/quarantine.json"}"#;
    fs::write(work.join(".langspan/land.json"), config).unwrap();
    fs::write(work.join("naming-gate.sh"), NAMING_GATE).unwrap();
    fs::write(
        work.join(".langspan/quarantine.json"),
        quarantine_of_issue_7("graph flaky", 3),
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "quarantine graph flaky"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let bin = w.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let gh_saying_only_issue_7_is_open = bin.join("gh");
    support::write_executable(
        &gh_saying_only_issue_7_is_open,
        "#!/bin/sh\nif [ \"$3\" = 7 ]; then echo OPEN; else echo CLOSED; fi\n",
    );
    let path = PathBuf::from(format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    ));
    let count = w.base.join("count");
    let runs = || fs::read_to_string(&count).unwrap_or_default();
    let env = [("LAND_COUNT", count.as_path()), ("PATH", path.as_path())];
    let log = || fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    let sync = || {
        git(&work, &["fetch", "-q", "origin"]);
        git(&work, &["reset", "-q", "--hard", "origin/trunk"]);
    };

    let flaky = w.commit("Alice", "failing.txt", "graph flaky\n");
    let landed = w.land_cli(&["land", &flaky], &env);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    assert_eq!(
        runs(),
        "run only=\n",
        "a listed test needs no run on the base"
    );
    assert!(log().contains("FAIL graph flaky"), "{}", log());
    assert!(
        text(&landed).contains("graph flaky (issue #7, quarantined until "),
        "{}",
        text(&landed)
    );
    assert!(
        log().contains("graph flaky (issue #7, quarantined until "),
        "{}",
        log()
    );
    sync();

    let tip = w.hub_trunk();
    fs::write(
        work.join(".langspan/quarantine.json"),
        quarantine_of_issue_7("graph b_new", 3),
    )
    .unwrap();
    git(&work, &["add", ".langspan/quarantine.json"]);
    let widening = w.commit("Bob", "failing.txt", "graph b_new\n");
    let refused = w.land_cli(&["land", &widening], &env);
    assert_eq!(
        refused.status.code(),
        Some(1),
        "a landing listing its own failure must be refused, the list being read from the base: {}",
        text(&refused)
    );
    assert_eq!(w.hub_trunk(), tip);
    sync();

    let expired = w.commit(
        "Carol",
        ".langspan/quarantine.json",
        &quarantine_of_issue_7("graph flaky", -1),
    );
    let landed = w.land_cli(&["land", &expired], &env);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    sync();
    let ran = runs().lines().count();
    let clean = w.commit("Carol", "x.txt", "x\n");
    let refused = w.land_cli(&["land", &clean], &env);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert!(
        log().contains("the quarantine of graph flaky expired on")
            && log().contains("remove its entry"),
        "{}",
        log()
    );
    assert!(
        text(&refused).contains("the quarantine of graph flaky expired on")
            && text(&refused).contains("remove its entry"),
        "{}",
        text(&refused)
    );
    assert_eq!(
        runs().lines().count(),
        ran,
        "a stale entry refuses before the gate runs: {}",
        runs()
    );
    sync();

    let removed = w.commit(
        "Carol",
        ".langspan/quarantine.json",
        r#"{"version": 1, "tests": []}"#,
    );
    let landed = w.land_cli(&["land", &removed], &env);
    assert_eq!(
        landed.status.code(),
        Some(0),
        "the landing removing the stale entry lands: {}",
        text(&landed)
    );
}

/// The end of a real nextest run (cargo-nextest 0.9.152, two retries): two
/// tests failed every try and one passed on its second.
const NEXTEST_SUMMARY: &str = "    Starting 4 tests across 1 binary
  TRY 3 FAIL [   0.005s] (3/4) demo tests::bad
------------
     Summary [   0.023s] 4 tests run: 2 passed (1 flaky), 2 failed, 0 skipped
   FLAKY 2/3 [   0.004s] (1/4) demo tests::sometimes
  TRY 3 FAIL [   0.005s] (2/4) langspan::graph tests::also_bad
  TRY 3 FAIL [   0.005s] (3/4) demo tests::bad
error: test run failed
";

/// This repository's gate names the tests that failed every try, and on
/// the base selects exactly those; a name that isn't one is refused.
#[test]
fn this_repositorys_gate_names_nextests_failures_and_selects_only_those() {
    let dir = std::env::temp_dir().join(format!("ls-gate-tests-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/gate-tests.sh");
    let run = |args: &[&Path]| Process::new("sh").arg(&script).args(args).output().unwrap();
    let log = dir.join("log");
    fs::write(&log, NEXTEST_SUMMARY).unwrap();
    let names = run(&[Path::new("names"), &log]);
    assert!(names.status.success(), "{}", text(&names));
    let listed = String::from_utf8_lossy(&names.stdout).into_owned();
    assert_eq!(listed, "demo tests::bad\nlangspan::graph tests::also_bad\n");
    let file = dir.join("names");
    fs::write(&file, &listed).unwrap();
    let filter = run(&[Path::new("filter"), &file]);
    assert!(filter.status.success(), "{}", text(&filter));
    assert_eq!(
        String::from_utf8_lossy(&filter.stdout),
        "(binary_id(=demo) & test(=tests::bad)) | (binary_id(=langspan::graph) & test(=tests::also_bad))\n"
    );
    let mut padded = String::from(
        "     Summary [1948.522s]\n  TRY 3 FAIL [  21.480s] (  43/3227) langspan::benchmark_harness dry_run_with_stagger_tells_dependents_before_their_first_write\n",
    );
    for total in [9, 10, 99, 100, 999, 1000, 9999] {
        let width = total.to_string().len();
        for position in [1, total / 2, total] {
            padded.push_str(&format!(
                "  TRY 3 FAIL [   0.001s] ({position:width$}/{total}) demo tests::bad\n"
            ));
        }
    }
    fs::write(&log, padded).unwrap();
    let names = run(&[Path::new("names"), &log]);
    assert!(names.status.success(), "{}", text(&names));
    assert_eq!(
        String::from_utf8_lossy(&names.stdout),
        "demo tests::bad\nlangspan::benchmark_harness dry_run_with_stagger_tells_dependents_before_their_first_write\n"
    );
    for bad in ["demo tests::x) | all()", "one-word", ""] {
        fs::write(&file, bad).unwrap();
        let refused = run(&[Path::new("filter"), &file]);
        assert_eq!(
            refused.status.code(),
            Some(1),
            "{bad:?}: {}",
            text(&refused)
        );
        assert!(refused.stdout.is_empty(), "{bad:?}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_gate_comes_from_the_integration_branch_not_from_the_commits_landed() {
    let w = World::new();
    let tip = w.hub_trunk();
    w.commit("Alice", "fail.txt", "broken\n");
    let weakened = r#"{"version": 1, "onto": "trunk", "gate": ["true"]}"#;
    let mine = w.commit("Alice", ".langspan/land.json", weakened);
    let first = git(&w.work(), &["rev-parse", "HEAD~1"]);
    let refused = w.land_cli(&["land", first.trim(), &mine], &[]);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert!(
        text(&refused).contains("error: fail.txt says broken"),
        "{}",
        text(&refused)
    );
    assert_eq!(w.hub_trunk(), tip);
}

/// Issue #1886: a gate script that changes into its own directory once
/// tested the whole base checkout it came from and passed on code it never
/// ran. The policy checkout now holds only `.langspan/`, the script's own
/// directory and what `land.json` lists, so such a gate fails.
#[test]
fn a_gate_script_that_changes_into_its_own_tree_fails_instead_of_testing_the_base() {
    let w = World::new();
    let work = w.work();
    fs::create_dir(work.join("tools")).unwrap();
    let own_tree = "cd \"$(dirname \"$0\")/..\"\nsh gate.sh\n";
    support::write_executable(work.join("tools/check.sh"), own_tree);
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version": 1, "onto": "trunk", "gate": ["sh", "tools/check.sh"]}"#,
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "a gate that tests its own tree"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let base = w.hub_trunk();
    let broken = w.commit("Alice", "fail.txt", "broken");
    let refused = w.land_cli(&["land", &broken], &[]);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused));
    assert_eq!(w.hub_trunk(), base, "{}", text(&refused));
    let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert!(
        log.contains("gate.sh") && !log.contains("gate ran on"),
        "the base's project is not in the policy checkout: {log}"
    );
}

#[test]
fn base_scripts_and_their_delegates_decide_until_a_policy_change_lands() {
    let w = World::new();
    let work = w.work();
    fs::create_dir(work.join("scripts")).unwrap();
    fs::write(
        work.join("gate.sh"),
        r#"exec sh "$(dirname "$0")/scripts/tier1.sh""#,
    )
    .unwrap();
    fs::write(
        work.join("scripts/tier1.sh"),
        r#"exec sh "$(dirname "$0")/full.sh""#,
    )
    .unwrap();
    fs::write(work.join("scripts/full.sh"), GATE).unwrap();
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "policy": ["scripts"]}"#,
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "delegate the gate"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let base = w.hub_trunk();
    let broken = w.commit("Alice", "fail.txt", "broken");
    for (path, body) in [
        ("gate.sh", "exit 0"),
        ("scripts/tier1.sh", "exit 0"),
        ("scripts/full.sh", "exit 0"),
    ] {
        let change = w.commit("Alice", path, body);
        let refused = w.land_cli(&["land", &broken, &change, "--alone"], &[]);
        assert_eq!(refused.status.code(), Some(1), "{path}: {}", text(&refused));
        assert!(
            text(&refused).contains("fail.txt says broken"),
            "{}",
            text(&refused)
        );
        assert_eq!(w.hub_trunk(), base);
    }
    let policy = git(&work, &["rev-parse", "HEAD"]);
    let landed = w.land_cli(&["land", policy.trim(), "--alone"], &[]);
    assert!(landed.status.success(), "{}", text(&landed));
    let next = w.land_cli(&["land", &broken], &[]);
    assert!(next.status.success(), "{}", text(&next));
    assert_eq!(w.hub_file("fail.txt").as_deref(), Some("broken"));
}

#[test]
fn the_full_lane_uses_its_base_runner_when_configured_directly() {
    let w = World::new();
    let work = w.work();
    fs::create_dir(work.join("scripts")).unwrap();
    fs::copy("scripts/check.sh", work.join("scripts/check.sh")).unwrap();
    fs::write(work.join("scripts/test-foreign-home.sh"), GATE).unwrap();
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version":1,"onto":"trunk","gate":["sh","scripts/check.sh"]}"#,
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "use full lane runner"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let base = w.hub_trunk();
    let broken = w.commit("Alice", "fail.txt", "broken");
    let runner = w.commit("Alice", "scripts/test-foreign-home.sh", "exit 0");
    let result = w.land_cli(
        &["land", &broken, &runner],
        &[
            ("LANGSPAN_CHECK_LANE", Path::new("shard")),
            ("LANGSPAN_TEST_ARCHIVE", Path::new("archive")),
            ("LANGSPAN_TEST_PARTITION", Path::new("time:1/6")),
            ("LANGSPAN_CHECK_SKIP_LEFTOVERS", Path::new("true")),
        ],
    );
    assert_eq!(result.status.code(), Some(1), "{}", text(&result));
    assert!(
        text(&result).contains("fail.txt says broken"),
        "{}",
        text(&result)
    );
    assert_eq!(w.hub_trunk(), base);
}

#[test]
fn editing_the_shipped_tier1_selector_cannot_hide_a_generated_docs_failure() {
    let w = World::new();
    let work = w.work();
    fs::create_dir(work.join("scripts")).unwrap();
    for name in ["land-gate.sh", "gate-checks.sh"] {
        let path = Path::new("scripts").join(name);
        fs::copy(path.as_path(), work.join(&path)).unwrap();
    }
    let tool = git(Path::new("."), &["ls-files", "--", "tools/gate-checks"]);
    for input in tool.lines().chain(["rust-toolchain.toml"]) {
        let to = work.join(input);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(input, to).unwrap();
    }
    let inputs = git(
        Path::new("."),
        &[
            "ls-files",
            "--",
            "docs/tables",
            "docs/claims.json",
            "docs/evidence/*/results.md",
            "docs/feature-map.*",
            "docs/usage/mcp.md",
            "docs/usage/retries-and-recovery.md",
            "docs/adr/0037-protocol-capabilities.md",
            "crates/langspan-core/src/protocol.rs",
            "fixtures/event-types",
            "README.md",
        ],
    );
    for input in inputs.lines() {
        let to = work.join(input);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(input, to).unwrap();
    }
    assert!(
        support::gate_checks_command("gen-docs")
            .arg("--check")
            .current_dir(&work)
            .status()
            .unwrap()
            .success()
    );
    let cache = support::gate_checks().parent().unwrap().parent().unwrap();
    fs::create_dir(work.join("src")).unwrap();
    fs::write(work.join("src/lib.rs"), "").unwrap();
    fs::write(
        work.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    let lock = Process::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(&work)
        .status()
        .unwrap();
    assert!(lock.success());
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version":1,"onto":"trunk","gate":["sh","scripts/land-gate.sh","tier1"],"policy":["tools/gate-checks","rust-toolchain.toml",".config"]}"#,
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "run the shipped gate"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    let base = w.hub_trunk();
    let selector = w.commit("Alice", "scripts/gate-checks.sh", "exit 0");
    let checker = w.commit(
        "Alice",
        "tools/gate-checks/src/cmd/gen_docs.rs",
        "pub fn main(_: &[String]) -> i32 {\n    0\n}\n",
    );
    let stale = w.commit("Alice", "docs/tables/mcp-tools/new-tool.txt", "A new tool.");
    let result = w.land_cli(
        &["land", &stale, &selector, &checker],
        &[
            ("LANGSPAN_GATE_CHECKS_CACHE", cache),
            ("CARGO_TARGET_DIR", &w.base.join("target")),
        ],
    );
    assert_eq!(result.status.code(), Some(1), "{}", text(&result));
    let log = fs::read_to_string(w.base.join("state/land-gate-app.log")).unwrap();
    assert!(
        log.contains("gen-docs: docs/usage/mcp.md is out of date"),
        "{log}"
    );
    assert_eq!(w.hub_trunk(), base);
}

#[test]
fn a_conflict_with_the_integration_branch_lands_nothing_and_shows_the_hunks() {
    let w = World::new();
    let teammate = w.base.join("teammate");
    git(
        &w.base,
        &[
            "clone",
            "-q",
            "-b",
            "trunk",
            w.hub().to_str().unwrap(),
            teammate.to_str().unwrap(),
        ],
    );
    fs::write(teammate.join("a.txt"), "theirs\n").unwrap();
    git(&teammate, &["commit", "-q", "-am", "theirs"]);
    git(&teammate, &["push", "-q", "origin", "trunk"]);
    let tip = w.hub_trunk();
    let mine = w.commit("Alice", "a.txt", "mine\n");
    let refused = w.land_cli(&["land", &mine], &[]);
    let said = text(&refused);
    assert_eq!(refused.status.code(), Some(2), "{said}");
    assert!(said.contains("conflicts with"), "{said}");
    assert!(
        said.contains("theirs") && said.contains("mine"),
        "the hunks: {said}"
    );
    assert!(said.contains("Nothing was pushed."), "{said}");
    assert_eq!(w.hub_trunk(), tip);
}

#[test]
fn two_concurrent_landings_queue_for_the_push_turn_and_both_land() {
    let w = World::new();
    let first = w.commit("Alice", "one.txt", "1\n");
    let second = w.commit("Bob", "two.txt", "2\n");
    let hold = w.base.join("hold");
    let one = Owned::spawn(&mut w.command(
        &["land", &first, "--session", "s1"],
        &[("LAND_HOLD", hold.as_path())],
    ));
    support::wait_until(
        "the first landing to hold the turn",
        Duration::from_secs(20),
        || !w.queue()["holder"].is_null(),
    );
    let two = Owned::spawn(&mut w.command(&["land", &second, "--session", "s2", "--alone"], &[]));
    support::wait_until(
        "the second landing to wait in line",
        Duration::from_secs(20),
        || {
            w.queue()["waiting"]
                .as_array()
                .is_some_and(|line| line.len() == 1)
        },
    );
    fs::write(&hold, "").unwrap();
    let (one, two) = (one.wait_with_output(), two.wait_with_output());
    assert_eq!(one.status.code(), Some(0), "{}", text(&one));
    assert_eq!(two.status.code(), Some(0), "{}", text(&two));
    assert_eq!(w.hub_file("one.txt").as_deref(), Some("1\n"));
    assert_eq!(w.hub_file("two.txt").as_deref(), Some("2\n"));
    let log = git(&w.hub(), &["log", "--format=%an", "trunk"]);
    assert_eq!(log, "Bob\nAlice\nt\n", "linear, in turn order");
}

/// Landings that queue behind a running gate (issue #886): the first holds
/// the turn while `n` more queue; then one gate run lands all of them. Each
/// waiting process reports its own landing. Returns the gate's runs, one
/// line each listing the tree's files, and each process's output.
fn batch_of(w: &World, files: &[(&str, &str)]) -> (Vec<String>, Vec<Output>) {
    let count = w.base.join("count");
    let hold = w.base.join("hold");
    let first = w.commit("Alice", "first.txt", "1\n");
    let mut landings = vec![Owned::spawn(&mut w.command(
        &["land", &first, "--session", "s0"],
        &[
            ("LAND_HOLD", hold.as_path()),
            ("LAND_COUNT", count.as_path()),
        ],
    ))];
    support::wait_until(
        "the first landing to hold the turn",
        Duration::from_secs(20),
        || !w.queue()["holder"].is_null(),
    );
    for (n, (file, text)) in files.iter().enumerate() {
        let commit = w.commit(&format!("Dev{n}"), file, text);
        let session = format!("s{}", n + 1);
        landings.push(Owned::spawn(&mut w.command(
            &["land", &commit, "--session", &session, "--alone"],
            &[("LAND_COUNT", count.as_path())],
        )));
        support::wait_until(
            "the landing to wait in line",
            Duration::from_secs(20),
            || {
                w.queue()["waiting"]
                    .as_array()
                    .is_some_and(|line| line.len() == n + 1)
            },
        );
    }
    fs::write(&hold, "").unwrap();
    let outputs: Vec<Output> = landings.into_iter().map(Owned::wait_with_output).collect();
    let runs = fs::read_to_string(&count)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    (runs, outputs)
}

#[test]
fn landings_that_queue_behind_a_gate_land_together_in_one_gate_run() {
    let w = World::new();
    let (runs, outputs) = batch_of(
        &w,
        &[
            ("two.txt", "2\n"),
            ("three.txt", "3\n"),
            ("four.txt", "4\n"),
        ],
    );
    for output in &outputs {
        assert_eq!(output.status.code(), Some(0), "{}", text(output));
        assert!(text(output).contains("LANDED "), "{}", text(output));
    }
    assert_eq!(
        runs.len(),
        2,
        "the first landing's run, then one for the three: {runs:?}"
    );
    assert!(
        ["two.txt", "three.txt", "four.txt"]
            .iter()
            .all(|file| runs[1].contains(file)),
        "the second run gated all three together: {runs:?}"
    );
    for file in ["first.txt", "two.txt", "three.txt", "four.txt"] {
        assert!(w.hub_file(file).is_some(), "{file} landed");
    }
    let log = git(&w.hub(), &["log", "--format=%an", "trunk"]);
    assert_eq!(log, "Dev2\nDev1\nDev0\nAlice\nt\n", "linear, oldest first");
}

#[test]
fn a_batch_that_fails_the_gate_is_bisected_and_only_the_breaking_change_is_refused() {
    let w = World::new();
    let (runs, outputs) = batch_of(
        &w,
        &[
            ("two.txt", "2\n"),
            ("fail.txt", "broken\n"),
            ("four.txt", "4\n"),
        ],
    );
    assert_eq!(outputs[0].status.code(), Some(0), "{}", text(&outputs[0]));
    assert_eq!(outputs[1].status.code(), Some(0), "{}", text(&outputs[1]));
    assert_ne!(outputs[2].status.code(), Some(0), "{}", text(&outputs[2]));
    assert_eq!(outputs[3].status.code(), Some(0), "{}", text(&outputs[3]));
    assert!(w.hub_file("two.txt").is_some());
    assert!(w.hub_file("four.txt").is_some());
    assert_eq!(
        w.hub_file("fail.txt"),
        None,
        "the breaking change did not land"
    );
    assert_eq!(runs.len(), 6, "{runs:?}");
    assert!(
        runs.last().unwrap().contains("four.txt") && !runs.last().unwrap().contains("fail.txt")
    );
}

/// The test-only push turn deadline (`LANGSPAN_TEST_TURN_TTL_MS`).
const TURN_TTL: &str = "LANGSPAN_TEST_TURN_TTL_MS";

/// The push turn is renewed while the landing that holds it lives: a gate
/// that runs several times the turn's deadline keeps the turn, and a landing
/// that arrives meanwhile waits instead of taking it over. Across processes
/// and the coordinator's clock, so this runs real landings.
const TURN_TTL_MS_WITH_RENEWAL_SLACK: &str = "3000";

#[test]
fn a_gate_longer_than_the_turns_deadline_keeps_the_turn_and_lands() {
    let w = World::new();
    let first = w.commit("Alice", "one.txt", "1\n");
    let second = w.commit("Bob", "two.txt", "2\n");
    let hold = w.base.join("hold");
    let ttl = Path::new(TURN_TTL_MS_WITH_RENEWAL_SLACK);
    let one = Owned::spawn(&mut w.command(
        &["land", &first, "--session", "s1"],
        &[("LAND_HOLD", hold.as_path()), (TURN_TTL, ttl)],
    ));
    support::wait_until(
        "the first landing to hold the turn",
        Duration::from_secs(20),
        || !w.queue()["holder"].is_null(),
    );
    let holder = w.queue()["holder"]["turn_id"].clone();
    let two = Owned::spawn(&mut w.command(&["land", &second, "--session", "s2", "--alone"], &[]));
    support::wait_until(
        "the turn to outlive two of its deadlines with its first holder",
        Duration::from_secs(20),
        || {
            let queue = w.queue();
            assert_eq!(queue["holder"]["turn_id"], holder, "{queue}");
            queue["held_ms"].as_u64().is_some_and(|held| held >= 7000)
        },
    );
    fs::write(&hold, "").unwrap();
    let (one, two) = (one.wait_with_output(), two.wait_with_output());
    assert_eq!(one.status.code(), Some(0), "{}", text(&one));
    assert_eq!(two.status.code(), Some(0), "{}", text(&two));
    let log = git(&w.hub(), &["log", "--format=%an", "trunk"]);
    assert_eq!(log, "Bob\nAlice\nt\n", "linear, in turn order");
}

/// A landing killed while its gate runs stops renewing its push turn, so the
/// turn ends at its short deadline and the next landing takes it over,
/// instead of waiting out the gate's timeout (1800 s here). This kills a
/// real landing process, which is what is verified.
#[test]
fn a_killed_landings_turn_passes_to_the_next_landing_at_its_short_deadline() {
    let w = World::new();
    let first = w.commit("Alice", "one.txt", "1\n");
    let second = w.commit("Bob", "two.txt", "2\n");
    let hold = w.base.join("hold");
    let ttl = Path::new("2000");
    let first_path = w.base.join("first-path");
    let second_path = w.base.join("second-path");
    let mut one = Owned::spawn(&mut w.command(
        &["land", &first, "--session", "s1"],
        &[
            ("LAND_HOLD", hold.as_path()),
            ("LANGSPAN_TEST_GATE_PATH", first_path.as_path()),
            (TURN_TTL, ttl),
        ],
    ));
    support::wait_until(
        "the first gate to start under its turn",
        Duration::from_secs(20),
        || first_path.exists() && !w.queue()["holder"].is_null(),
    );
    one.stop();
    // Lets the killed landing's gate, in a process group of its own, end.
    fs::write(&hold, "").unwrap();
    let two = w
        .command(
            &[
                "land",
                &second,
                "--session",
                "s2",
                "--wait-s",
                "60",
                "--alone",
            ],
            &[("LANGSPAN_TEST_GATE_PATH", &second_path)],
        )
        .output()
        .unwrap();
    assert_eq!(two.status.code(), Some(0), "{}", text(&two));
    assert_ne!(
        fs::read(first_path).unwrap(),
        fs::read(second_path).unwrap()
    );
    assert_eq!(w.hub_file("two.txt").as_deref(), Some("2\n"));
    assert_eq!(w.hub_file("one.txt"), None, "the killed landing pushed");
}

#[test]
fn without_the_coordinator_nothing_lands() {
    let mut w = World::new();
    let tip = w.hub_trunk();
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    w.daemon.stop();
    let refused = w.land_cli(&["land", &mine], &[]);
    let said = text(&refused);
    assert_ne!(refused.status.code(), Some(0), "{said}");
    assert!(
        said.contains("no landing without the coordinator"),
        "{said}"
    );
    assert_eq!(w.hub_trunk(), tip);
}
