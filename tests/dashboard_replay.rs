#![cfg(unix)]
//! `GET /api/replay` (issue #495) from a real dashboard process over real
//! TCP, reading real run-record files from a results directory. A process
//! test because what is checked is the served contract: the token rule, the
//! 404 without `--replay`, the pair chosen from a directory of runs, and
//! that records pass through unchanged for the page's model to judge. The
//! model itself and the drawn view are checked by `tests/replay.test.mjs`
//! and `tests/replay-view.test.mjs`, run from `tests/live_view.rs`.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Run(Vec<Child>, PathBuf);
impl Drop for Run {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn get(port: u16, target: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), body.to_owned())
}

fn dashboard(state: &Path, args: &[&str]) -> (Child, u16, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state)
        .arg("dashboard")
        .args(["--listen", "127.0.0.1:0"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let rest = line.trim().strip_prefix("http://127.0.0.1:").expect(&line);
    let (port, token) = rest.split_once("/?t=").unwrap();
    (child, port.parse().unwrap(), token.to_owned())
}

/// A run record as `run-record.schema.json` version 10 has its fields the
/// replay reads: the driver wrote none of these, the test did.
fn record(arm: &str, started: &str, seed: u64) -> Value {
    let langspan = arm == "langspan";
    json!({
        "schema_version": 10, "record_type": "coordination_run", "arm": arm,
        "family": "discovered_change", "sessions": 2, "seed": seed,
        "agent": "claude-code", "dry_run": false, "status": "succeeded", "started_at": started,
        "versions": {"agent_cli": "2.1.332", "requested_model": null, "models": ["claude-opus-5-5"]},
        "integrated_tests": if langspan { "passed" } else { "failed" },
        "stale_callers": {"status": "reported", "writes_admitted": if langspan { 0 } else { 2 },
            "stale_files": 0, "unfixed": 0, "fixed_after_s": null, "items": []},
        "refusals": {"status": "not_applicable", "count": null, "items": []},
    })
}

#[test]
fn replay_serves_the_newest_pair_of_one_task_behind_the_token_and_only_with_replay() {
    let base = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-replay-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let mut run = Run(Vec::new(), base.clone());
    let (state, results) = (base.join("state"), base.join("results"));
    for (dir, arm, started, seed) in [
        ("old-w", "worktrees", "2026-11-01T08:00:00Z", 3),
        ("old-l", "langspan", "2026-11-01T08:10:00Z", 3),
        // Newer, but of another seed: it pairs with nothing, so it is not shown.
        ("new-w", "worktrees", "2026-11-05T08:00:00Z", 8),
        ("new-l", "langspan", "2026-11-05T08:10:00Z", 3),
    ] {
        fs::create_dir_all(results.join(dir)).unwrap();
        fs::write(
            results.join(dir).join("record.json"),
            record(arm, started, seed).to_string(),
        )
        .unwrap();
    }
    // Not a record, and not a directory: both are skipped.
    fs::create_dir_all(results.join("junk")).unwrap();
    fs::write(results.join("junk/record.json"), "not json").unwrap();
    fs::write(results.join("note.txt"), "x").unwrap();

    let (child, port, token) = dashboard(&state, &["--replay", results.to_str().unwrap()]);
    run.0.push(child);
    assert_eq!(get(port, "/api/replay").0, 401);
    assert_eq!(
        get(port, &format!("/api/replay?t={}", "0".repeat(64))).0,
        403
    );
    let (status, body) = get(port, &format!("/api/replay?t={token}"));
    assert_eq!(status, 200);
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["available"], true);
    assert_eq!(body["worktrees"]["started_at"], "2026-11-01T08:00:00Z");
    assert_eq!(body["langspan"]["started_at"], "2026-11-05T08:10:00Z");
    assert_eq!(body["langspan"]["stale_callers"]["writes_admitted"], 0);
    // The page offers the view.
    let (status, page) = get(port, &format!("/?t={token}"));
    assert_eq!(status, 200);
    assert!(page.contains("id=\"view-replay\""));

    // An empty results directory says what to do, in an answer, not an error.
    let empty = base.join("empty");
    fs::create_dir(&empty).unwrap();
    let (child, port, token) = dashboard(&state, &["--replay", empty.to_str().unwrap()]);
    run.0.push(child);
    let (status, body) = get(port, &format!("/api/replay?t={token}"));
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((status, &body["available"]), (200, &json!(false)));
    assert!(body["error"].as_str().unwrap().contains("--replay"));

    // Without --replay there is nothing to serve.
    let (child, port, token) = dashboard(&state, &[]);
    run.0.push(child);
    assert_eq!(get(port, &format!("/api/replay?t={token}")).0, 404);
}
