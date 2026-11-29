#![cfg(unix)]
//! The dashboard's event feed serves a landing (issue #755): a real daemon,
//! real Git repositories with a shared remote, the real CLI landing two
//! branches, and the page's own `/api/events` over real TCP. Processes, Git
//! and a socket are what is verified here: the feed must carry what the
//! daemon recorded.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn git(root: &Path, args: &[&str]) -> String {
    let output = Process::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

struct World {
    base: PathBuf,
    daemon: Option<Child>,
    dashboard: Option<Child>,
}

impl World {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-moments-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&base).unwrap();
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
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut world = Self {
            base,
            daemon: None,
            dashboard: None,
        };
        world.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(&state)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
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

    /// `/api/events` from the page's own server, as parsed JSON.
    fn feed(&mut self) -> Value {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["dashboard", "--listen", "127.0.0.1:0", "--state-dir"])
            .arg(self.base.join("state"))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        self.dashboard = Some(child);
        let rest = line.trim().strip_prefix("http://127.0.0.1:").expect(&line);
        let (port, query) = rest.split_once("/?t=").unwrap();
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "GET /api/events?after=0&limit=1000 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-LangSpan-Token: {query}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{reply}");
        serde_json::from_str(body).unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for child in [self.dashboard.take(), self.daemon.take()]
            .into_iter()
            .flatten()
        {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn the_event_feed_serves_a_landing_with_its_branch_and_commits() {
    let mut w = World::new();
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
    let landed = git(&w.base.join("hub.git"), &["rev-parse", "refs/heads/main"]);

    let feed = w.feed();
    let row = feed["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["type"] == "landed")
        .unwrap_or_else(|| panic!("no landed row in the feed: {feed}"));
    assert_eq!(row["landing"]["onto"], "main", "{row}");
    assert_eq!(row["landing"]["commit"], landed.as_str(), "{row}");
    assert!(
        row["seq"].as_u64().is_some() && row["at_ms"].is_null(),
        "{row}"
    );
    let inputs = row["landing"]["inputs"].as_array().unwrap();
    assert!(
        !inputs.is_empty() && inputs.iter().all(Value::is_string),
        "{row}"
    );
    assert_eq!(row["workspace_id"], "app", "{row}");
    // Rows of other types carry no landing, and a version 2 reader's own
    // fields are all still there.
    assert_eq!(feed["version"], 2);
    assert!(
        feed["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["type"] != "landed")
            .all(|r| r.get("landing").is_none())
    );
}
