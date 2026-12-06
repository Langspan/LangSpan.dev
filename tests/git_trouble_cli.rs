#![cfg(unix)]
//! `langspan git-trouble` (issue #83) against real Git repositories and a
//! real coordinator: the weekly counts of a history with known commits,
//! the 20,000-commit cap, the deadline, and the live counts a hook recorded.
//! These run Git, a socket and the binary because Git's own reading of
//! dates and the coordinator's stored events are what they verify.

mod support;

use langspan::git_trouble::{MAX_COMMITS, history, week_label, week_start};
use langspan_core::Command;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    fn new() -> Self {
        // A short name: under macOS's long temporary folder the state
        // directory's `daemon.sock` must still fit in a socket address.
        let name = format!(
            "ls-gt-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let base = fs::canonicalize(std::env::temp_dir()).unwrap().join(name);
        fs::create_dir_all(base.join("work")).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let fixture = Self {
            _daemon: support::coordinator(&base.join("state")),
            base,
        };
        support::git(&fixture.work(), &["init", "-q", "-b", "main"]);
        let request = langspan::protocol::Request::new(
            "register",
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: fixture.work().display().to_string(),
            },
        );
        langspan::client::call(&fixture.state(), &request).unwrap();
        fixture
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    /// A Git command dated `at_s` for both author and committer.
    fn dated(&self, at_s: i64, args: &[&str]) -> Output {
        let date = format!("@{at_s} +0000");
        std::process::Command::new("git")
            .current_dir(self.work())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .unwrap()
    }

    fn commit(&self, at_s: i64, file: &str, text: &str, subject: &str) {
        fs::write(self.work().join(file), text).unwrap();
        assert!(self.dated(at_s, &["add", file]).status.success());
        let out = self.dated(at_s, &["commit", "-qm", subject]);
        assert!(out.status.success(), "{out:?}");
    }

    fn langspan(&self, args: &[&str]) -> Output {
        std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.langspan(args);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn now_s() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

#[test]
fn a_known_history_gives_its_weekly_counts_and_the_live_counts_a_hook_recorded() {
    let fixture = Fixture::new();
    let this_week = week_start(now_s());
    // Three weeks back: a commit and its revert.
    let three = this_week - 3 * WEEK + DAY;
    fixture.commit(three, "f.txt", "base\n", "Add f");
    fixture.commit(three + 60, "g.txt", "g\n", "Revert \"Add g\"");
    // Two weeks back: a merge that stopped on a conflict, resolved and
    // committed with a subject that says so, and a plain merge.
    let two = this_week - 2 * WEEK + DAY;
    assert!(
        fixture
            .dated(two, &["checkout", "-qb", "other"])
            .status
            .success()
    );
    fixture.commit(two, "f.txt", "other\n", "Other's f");
    assert!(
        fixture
            .dated(two, &["checkout", "-q", "main"])
            .status
            .success()
    );
    fixture.commit(two + 60, "f.txt", "mine\n", "My f");
    let merge = fixture.dated(two + 120, &["merge", "other"]);
    assert_eq!(merge.status.code(), Some(1), "{merge:?}");
    fixture.commit(
        two + 180,
        "f.txt",
        "both\n",
        "Merge branch 'other' (resolve conflicts)",
    );
    assert!(
        fixture
            .dated(two + 200, &["checkout", "-qb", "side"])
            .status
            .success()
    );
    fixture.commit(two + 240, "h.txt", "h\n", "Side h");
    assert!(
        fixture
            .dated(two + 260, &["checkout", "-q", "main"])
            .status
            .success()
    );
    let plain = fixture.dated(
        two + 300,
        &["merge", "--no-ff", "-m", "Merge branch 'side'", "side"],
    );
    assert!(plain.status.success(), "{plain:?}");
    // Last week: nothing. This week: one commit.
    fixture.commit(this_week + 60, "i.txt", "i\n", "This week's i");

    // A hook saw a conflict in an agent's shell.
    let mut event: Value = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fixtures/claude-code-2.1.332/post-failure-bash-merge.json"),
        )
        .unwrap(),
    )
    .unwrap();
    event["cwd"] = json!(fixture.work());
    let out = support::hook_call(
        &fixture.state(),
        "claude-code",
        "w",
        &fixture.work(),
        &[],
        &event,
    );
    assert!(out.status.success(), "{out:?}");

    let answer = fixture.json(&["git-trouble", "w", "--weeks", "4", "--json"]);
    let week = |back: i64| week_label(this_week - back * WEEK);
    assert_eq!(
        answer["weeks"],
        json!([
            {"week": week(3), "commits": 2, "reverts": 1, "conflict_merges": 0},
            {"week": week(2), "commits": 5, "reverts": 0, "conflict_merges": 1},
            {"week": week(1), "commits": 0, "reverts": 0, "conflict_merges": 0},
            {"week": week(0), "commits": 1, "reverts": 0, "conflict_merges": 0},
        ])
    );
    assert_eq!(
        answer["coverage"],
        json!({"truncated": false, "timed_out": false})
    );
    assert_eq!(answer["live"]["conflicts"], 1);
    assert_eq!(answer["live"]["rejected_pushes"], 0);
    let since = answer["live"]["since_ms"].as_u64().unwrap();
    assert!(
        since / 1000 + 600 >= u64::try_from(now_s()).unwrap(),
        "{since}"
    );

    let text = fixture.langspan(&["git-trouble", "w", "--weeks", "4"]);
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.starts_with("week      commits  reverts  conflict_merges\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!("{}  5        0        1\n", week(2))),
        "{text}"
    );
    assert!(
        text.contains(": 1 conflict, 0 rejected pushes, 0 reverts"),
        "{text}"
    );
    // No subject reaches the output.
    assert!(!text.contains("resolve conflicts"), "{text}");

    for (weeks, error) in [("0", "--weeks is 1 to 104"), ("105", "--weeks is 1 to 104")] {
        let out = fixture.langspan(&["git-trouble", "w", "--weeks", weeks]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{out:?}"
        );
    }
}

#[test]
fn a_history_past_the_cap_is_truncated() {
    let fixture = Fixture::new();
    let start = week_start(now_s()) + 60;
    let mut import = std::process::Command::new("git")
        .current_dir(fixture.work())
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = String::new();
    for at in 0..=MAX_COMMITS {
        stream += &format!(
            "commit refs/heads/main\ncommitter t <t@example.invalid> {} +0000\ndata 2\nc\n\n",
            start + i64::try_from(at % 3600).unwrap()
        );
    }
    import
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(import.wait().unwrap().success());
    let answer = fixture.json(&["git-trouble", "w", "--weeks", "1", "--json"]);
    assert_eq!(answer["coverage"]["truncated"], true, "{answer}");
    assert_eq!(answer["weeks"][0]["commits"], MAX_COMMITS);
}

#[test]
fn a_deadline_that_has_passed_gives_no_weeks_and_says_so() {
    let fixture = Fixture::new();
    fixture.commit(now_s(), "f.txt", "f\n", "Add f");
    let (weeks, coverage) = history(&fixture.work(), 4, now_s(), Instant::now()).unwrap();
    assert!(weeks.is_empty(), "{weeks:?}");
    assert!(coverage.timed_out);
    // With time to spare, the same history is read.
    let deadline = Instant::now() + Duration::from_secs(10);
    let (weeks, coverage) = history(&fixture.work(), 4, now_s(), deadline).unwrap();
    assert_eq!(weeks.len(), 4);
    assert!(!coverage.timed_out);
}

/// Both parts read only local files (ADR 0019): `git-trouble` and the hook
/// that records trouble run under macOS's `sandbox-exec` with every IP
/// connection denied, in a repository with no remote and then with one at
/// an address no route reaches. What is verified is the operating system's
/// refusal, so this needs the real sandbox.
#[cfg(target_os = "macos")]
#[test]
fn neither_part_makes_a_network_call() {
    const PROFILE: &str = "(version 1)(allow default)(deny network* (remote ip) (local ip))";
    let fixture = Fixture::new();
    fixture.commit(now_s(), "f.txt", "f\n", "Add f");
    let sandboxed = |args: &[&str], stdin: Option<&Value>| {
        let mut command = std::process::Command::new("/usr/bin/sandbox-exec");
        command
            .args(["-p", PROFILE])
            .arg(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let input = stdin.map(Value::to_string).unwrap_or_default();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let mut event: Value = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fixtures/claude-code-2.1.332/post-failure-bash-merge.json"),
        )
        .unwrap(),
    )
    .unwrap();
    event["cwd"] = json!(fixture.work());
    let root = fixture.work().display().to_string();
    let state = fixture.state().display().to_string();
    for remote in [None, Some("https://192.0.2.1/unreachable.git")] {
        if let Some(url) = remote {
            support::git(&fixture.work(), &["remote", "add", "origin", url]);
        }
        let started = Instant::now();
        let out = sandboxed(
            &[
                "--state-dir",
                &state,
                "git-trouble",
                "w",
                "--weeks",
                "2",
                "--json",
            ],
            None,
        );
        assert!(out.status.success(), "{remote:?}: {out:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "{remote:?}");
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(answer["weeks"][1]["commits"], 1, "{remote:?}: {answer}");
        let budget = (4 * 1000).to_string();
        let hook = sandboxed(
            &[
                "hook",
                "claude-code",
                "--state-dir",
                &state,
                "--workspace",
                "w",
                "--root",
                &root,
                "--budget-ms",
                &budget,
            ],
            Some(&event),
        );
        assert!(hook.status.success(), "{remote:?}: {hook:?}");
        let log = String::from_utf8_lossy(&hook.stderr);
        assert!(
            log.contains("git trouble recorded (conflict in merge)"),
            "{log}"
        );
    }
}
