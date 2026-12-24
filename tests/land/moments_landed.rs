#![cfg(unix)]

use crate::support;
use support::git;

use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-moments");
        let (hub, work) = (base.join("hub.git"), base.join("work"));
        git(
            &base,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                hub.to_str().unwrap(),
            ],
        );
        git(
            &base,
            &[
                "clone",
                "--quiet",
                hub.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        // `integrate check` and `land` make merge commits with the
        // repository's own identity; a CI runner has no global one.
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["checkout", "--quiet", "-b", "main"]);
        for file in ["a.txt", "b.txt"] {
            fs::write(work.join(file), "base\n").unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "base"]);
        git(&work, &["push", "--quiet", "origin", "main"]);
        for (branch, file, text) in [("feature-a", "a.txt", "A\n"), ("feature-b", "b.txt", "B\n")] {
            git(&work, &["checkout", "--quiet", "-b", branch, "main"]);
            fs::write(work.join(file), text).unwrap();
            git(&work, &["commit", "--quiet", "-am", branch]);
        }
        git(&work, &["checkout", "--quiet", "main"]);
        let state = base.join("state");
        support::private_dir(&state);
        let mut world = Self { base, daemon: None };
        world.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&state))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while world.cli(&["status"]).0 != 0 {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        let (code, text) = world.cli(&[
            "workspace",
            "add",
            "app",
            work.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        assert_eq!(code, 0, "{text}");
        world
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }

    fn feed(&self) -> Value {
        let (code, body) = self.cli(&["events", "--after", "0", "--limit", "1000", "--json"]);
        assert_eq!(code, 0, "{body}");
        serde_json::from_str(&body).unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn the_event_feed_serves_a_landing_with_its_branch_and_commits() {
    let w = World::new();
    let both = ["feature-a", "feature-b"];
    let verify = ["--", "sh", "-c", "grep -q A a.txt && grep -q B b.txt"];
    let (code, text) = w.cli(
        &[
            &[
                "integrate",
                "check",
                "app",
                "--onto",
                "main",
                "--name",
                "unit",
            ][..],
            &both[..],
            &verify[..],
        ]
        .concat(),
    );
    assert_eq!(code, 0, "{text}");
    let (code, text) = w.cli(
        &[
            &["land", "app", "--onto", "main", "--name", "unit"][..],
            &both[..],
            &["--apply"][..],
        ]
        .concat(),
    );
    assert_eq!(code, 0, "{text}");
    let landed = git(&w.base.join("hub.git"), &["rev-parse", "refs/heads/main"])
        .trim()
        .to_owned();

    let feed = w.feed();
    let row = feed["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"]["type"] == "landed")
        .unwrap_or_else(|| panic!("no landed row in the feed: {feed}"));
    assert_eq!(row["event"]["landing"]["onto"], "main", "{row}");
    assert_eq!(
        row["event"]["landing"]["commit_oid"],
        landed.as_str(),
        "{row}"
    );
    assert!(
        row["seq"].as_u64().is_some() && row["event"]["at_ms"].is_null(),
        "{row}"
    );
    let inputs = row["event"]["landing"]["inputs"].as_array().unwrap();
    assert!(
        !inputs.is_empty() && inputs.iter().all(Value::is_string),
        "{row}"
    );
    assert_eq!(row["event"]["landing"]["workspace_id"], "app", "{row}");
    assert!(
        feed["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["event"]["type"] != "landed")
            .all(|r| r["event"].get("landing").is_none())
    );
}
