#![cfg(unix)]
//! `GET /api/value` (issue #669) from a real dashboard process, against a
//! real daemon fed through the real hook, a real Git repository and a
//! transcript on disk, over real TCP. A process test because what is checked
//! is the served contract: the token rule, the log read through the socket,
//! Git's own history and tags, the transcript folder the run is given, and
//! the GitHub switch in Git's configuration (issue #670).

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const BOB: &str = "11111111-0000-4000-8000-00000000000b";
const CAROL: &str = "22222222-0000-4000-8000-00000000000c";

/// The dashboards to stop, then the directory to remove.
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

fn langspan(state: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state);
    command
}

/// `2026-11-28T12:00:00Z` for `ms`.
fn rfc3339(ms: u64) -> String {
    let (days, secs) = ((ms / 1000 / 86_400) as i64, ms / 1000 % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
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

/// A folder beside `state` that holds Git alone, as the dashboard's `PATH`,
/// so no `gh` is found whatever this machine has installed.
fn git_only(state: &Path) -> PathBuf {
    let bin = state.parent().unwrap().join("bin");
    if !bin.exists() {
        fs::create_dir(&bin).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let mut git = std::env::split_paths(&path).map(|dir| dir.join("git"));
        let git = git.find(|git| git.is_file()).unwrap();
        std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
    }
    bin
}

fn dashboard(state: &Path, args: &[&str], claude: &Path) -> (Child, u16, String) {
    let mut child = langspan(state)
        .arg("dashboard")
        .args(["--listen", "127.0.0.1:0"])
        .args(args)
        .env("CLAUDE_CONFIG_DIR", claude)
        .env("PATH", git_only(state))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let rest = line
        .trim()
        .strip_prefix("http://127.0.0.1:")
        .expect(&line)
        .to_owned();
    let (port, token) = rest.split_once("/?t=").unwrap();
    (child, port.parse().unwrap(), token.to_owned())
}

/// Waits, up to 30 s, for the coordinator's first Git scan of the workspace,
/// which it records in the background in one transaction (`branch_observed`
/// for each branch and `HEAD`), so that the log stops growing.
fn scanned(state: &Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let output = langspan(state).args(["events", "--json"]).output().unwrap();
        if String::from_utf8_lossy(&output.stdout).contains("\"branch_observed\"") {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no Git scan recorded within 30 s: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn admit(state: &Path, root: &Path, session: &str, call: &str) -> String {
    let event = json!({
        "session_id": session, "turn_id": "turn", "transcript_path": null, "cwd": root,
        "hook_event_name": "PreToolUse", "model": "example", "permission_mode": "default",
        "tool_name": "apply_patch", "tool_use_id": call,
        "tool_input": {"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"},
    });
    let output = support::hook_call(state, "codex", "work", root, &[], &event);
    let stderr = String::from_utf8(output.stderr).unwrap();
    let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    diagnostic["coverage"].as_str().unwrap().to_owned()
}

#[test]
fn the_value_view_counts_the_log_the_history_and_the_transcripts_behind_the_token() {
    let base = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-value-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let mut run = Run(Vec::new(), base.clone());
    let (state, root, claude) = (base.join("state"), base.join("work"), base.join("claude"));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "hello\n").unwrap();
    // The work-mix policy is read from the branch, as Git has it (issue #741).
    fs::create_dir(root.join(".langspan")).unwrap();
    let policy = r#"{"version": 1, "mix": {"feature": 60, "bug": 30, "enabler": 10}}"#;
    fs::write(root.join(".langspan/work-mix.json"), policy).unwrap();
    git(&root, &["init", "--quiet", "--initial-branch=main"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "feat: first"]);
    git(&root, &["tag", "v1"]);
    git(
        &root,
        &["commit", "--quiet", "--allow-empty", "-m", "docs: second"],
    );

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    fs::create_dir_all(claude.join("projects/work")).unwrap();
    let usage = json!({"type": "assistant", "timestamp": rfc3339(now - 60_000),
        "message": {"id": "msg_1", "usage": {"input_tokens": 3, "cache_creation_input_tokens": 7,
            "cache_read_input_tokens": 90, "output_tokens": 20}}});
    fs::write(
        claude.join("projects/work/s.jsonl"),
        format!("{usage}\n{usage}\n"),
    )
    .unwrap();

    let _daemon = support::coordinator(&state);
    assert_eq!(admit(&state, &root, BOB, "call-1"), "admitted");
    assert_eq!(admit(&state, &root, CAROL, "call-2"), "denied");
    // The two reads compared below must see the same log.
    scanned(&state);
    let root_arg = root.to_str().unwrap();
    let (child, port, token) = dashboard(&state, &["--root", root_arg, "--onto", "main"], &claude);
    run.0.push(child);

    assert_eq!(get(port, "/api/value").0, 401);
    assert_eq!(
        get(port, &format!("/api/value?t={}", "0".repeat(64))).0,
        403
    );
    let (status, body) = get(port, &format!("/api/value?t={token}"));
    assert_eq!(status, 200, "{body}");
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["version"], 1);

    let coordination = &value["coordination"];
    assert_eq!(coordination["complete"], true, "{coordination}");
    assert_eq!(
        coordination["undated"], 0,
        "every event follows the first clock anchor"
    );
    let day = &coordination["last_24h"];
    assert_eq!(
        (&day["refused"], &day["settled"]),
        (&json!(1), &json!(0)),
        "{day}"
    );
    // Carol's refusal is a timed step; Bob's lease has no timed row before it.
    assert_eq!(day["agents"], 1, "{day}");
    assert_eq!(coordination["refusal_kinds"], json!({"conflict": 1}));
    assert_eq!(coordination["previous_24h"]["refused"], 0);
    let windows = coordination["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 42);
    assert_eq!(windows.last().unwrap()["partial"], true);
    assert_eq!(windows.last().unwrap()["refused"], 1);

    let delivery = &value["delivery"];
    assert!(
        delivery["source"].as_str().unwrap().contains("of main in"),
        "{delivery}"
    );
    let day = &delivery["last_24h"];
    assert_eq!(
        (&day["merged"], &day["deploys"]),
        (&json!(2), &json!(1)),
        "{delivery}"
    );
    assert!(day["lead_h"].as_f64().unwrap() < 1.0, "{day}");
    // v1 released the feature; the docs change waits on main (issue #743).
    let v1 = &delivery["releases"][0];
    assert_eq!(
        (&v1["tag"], &v1["feature"], &v1["total"]),
        (&json!("v1"), &json!(1), &json!(1))
    );
    let waiting = &delivery["waiting"];
    assert_eq!(
        (&waiting["enabler"], &waiting["total"], &waiting["promoted"]),
        (&json!(1), &json!(1), &json!(1)),
        "{waiting}"
    );
    assert!(waiting["oldest"].is_string(), "{waiting}");
    assert_eq!(delivery["promotions"], Value::Null, "no landing branch");
    let dora = &delivery["dora"];
    assert_eq!(dora["days"].as_array().unwrap().len(), 7, "{dora}");
    assert_eq!(
        (&dora["last_7d"]["deploys"], &dora["bands"]["deploys"]),
        (&json!(1), &json!("High"))
    );
    // The mix of landed work matches `git log --no-merges` on main: one
    // feat and one docs commit, in both windows.
    for window in ["last_24h", "last_7d"] {
        let mix = &delivery["mix"][window];
        assert_eq!(mix["total"], 2, "{mix}");
        assert_eq!(mix["types"]["feat"], json!({"count": 1, "share": 50}));
        assert_eq!(mix["types"]["docs"], json!({"count": 1, "share": 50}));
        assert_eq!(mix["types"]["fix"], json!({"count": 0, "share": 0}));
        let classes = &mix["classes"];
        assert_eq!(classes["feature"], json!({"count": 1, "share": 50}));
        assert_eq!(classes["enabler"], json!({"count": 1, "share": 50}));
        assert_eq!(classes["bug"], json!({"count": 0, "share": 0}));
    }
    let policy = &delivery["policy"];
    assert_eq!(policy["state"], "ok", "{policy}");
    assert_eq!(
        policy["mix"],
        json!({"feature": 60, "bug": 30, "enabler": 10})
    );

    let tokens = &value["tokens"];
    let day = &tokens["last_24h"];
    assert_eq!(
        (&tokens["files"], &tokens["messages"]),
        (&json!(1), &json!(1)),
        "{tokens}"
    );
    assert_eq!(
        (&day["tok_in"], &day["tok_cache"], &day["tok_out"]),
        (&json!(10), &json!(90), &json!(20))
    );
    assert_eq!(
        day["per_change"], 60,
        "120 tokens over two merged changes, rounded down"
    );

    let github = &value["github"];
    assert_eq!(github["state"], "no_cli", "{github}");
    assert!(github.get("windows").is_none(), "{github}");
    for section in ["coordination", "delivery", "tokens"] {
        assert_eq!(value[section]["state"], "ok", "{section}");
    }
    let confounders = value["confounders"].as_array().unwrap();
    assert!(
        confounders
            .iter()
            .any(|c| c.as_str().unwrap().contains("first-parent commit"))
    );

    // The same log, history and transcripts give the same answer.
    let again: Value =
        serde_json::from_str(&get(port, &format!("/api/value?t={token}")).1).unwrap();
    let without_time = |mut v: Value| {
        v["asof"] = Value::Null;
        v
    };
    assert_eq!(without_time(again), without_time(value.clone()));

    // The GitHub switch is Git configuration, read at each request (issue
    // #670). The command the answer gives turns it on when a shell runs it;
    // without gh on PATH the step still missing is installing gh, and gh is
    // never run. A value that is not a boolean fails closed and says so.
    let github = || {
        let body = get(port, &format!("/api/value?t={token}")).1;
        serde_json::from_str::<Value>(&body).unwrap()["github"].take()
    };
    let command = value["github"]["command"].as_str().unwrap();
    assert!(command.ends_with(" config langspan.dashboardGithub true"));
    let ran = Command::new("/bin/sh").args(["-c", command]).status();
    assert!(ran.unwrap().success(), "{command}");
    let set = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["config", "--get", "langspan.dashboardGithub"])
        .output();
    assert_eq!(set.unwrap().stdout, b"true\n");
    assert_eq!(github()["state"], "no_cli");
    git(&root, &["config", "langspan.dashboardGithub", "maybe"]);
    let failed = github();
    assert_eq!(failed["state"], "error", "{failed}");
    let error = failed["error"].as_str().unwrap();
    assert!(error.contains("langspan.dashboardGithub"), "{error}");
    assert!(error.contains(command), "says how to set it: {error}");
    assert!(failed.get("windows").is_none(), "{failed}");
    git(&root, &["config", "--unset", "langspan.dashboardGithub"]);

    // Without --onto, the branch is the one a clone's origin/HEAD names.
    let clone = base.join("clone");
    git(
        &base,
        &["clone", "--quiet", root_arg, clone.to_str().unwrap()],
    );
    let (child, port, token) = dashboard(&state, &["--root", clone.to_str().unwrap()], &claude);
    run.0.push(child);
    let cloned: Value =
        serde_json::from_str(&get(port, &format!("/api/value?t={token}")).1).unwrap();
    let delivery = &cloned["delivery"];
    assert!(
        delivery["source"]
            .as_str()
            .unwrap()
            .contains("of origin/main in"),
        "{delivery}"
    );
    assert_eq!(delivery["last_24h"]["merged"], 2, "{delivery}");

    // A branch Git doesn't have, and a missing transcript folder, are said in
    // their own sections; the coordinator's still answers.
    fs::remove_dir_all(&claude).unwrap();
    let (child, port, token) =
        dashboard(&state, &["--root", root_arg, "--onto", "nowhere"], &claude);
    run.0.push(child);
    let broken: Value =
        serde_json::from_str(&get(port, &format!("/api/value?t={token}")).1).unwrap();
    assert!(
        broken["delivery"]["error"]
            .as_str()
            .unwrap()
            .contains("--onto"),
        "{broken}"
    );
    assert!(
        broken["tokens"]["error"]
            .as_str()
            .unwrap()
            .contains("CLAUDE_CONFIG_DIR"),
        "{broken}"
    );
    assert_eq!(broken["coordination"]["last_24h"]["refused"], 1);

    // The demonstration serves no coordinator data here either.
    let (child, port, token) = dashboard(&state, &["--demo"], &claude);
    run.0.push(child);
    assert_eq!(get(port, &format!("/api/value?t={token}")).0, 404);
}
