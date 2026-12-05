#![cfg(unix)]
//! Stop the line (issue #739): while the integration branch's promotion is
//! red, `langspan land` holds every commit but the one that declares it
//! fixes the failure, until a promotion passes. What is verified spans
//! processes: `promote` records the verdict with a real coordinator, and a
//! separate `land` reads it, then fetches and pushes to a real remote. So
//! these run the real CLI. GitHub is the one thing not run: a `gh` first on
//! `PATH` answers `pr list` from files, as in `tests/promote.rs`.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

mod support;
use support::{Owned, git};

const URL: &str = "https://github.com/acme/shop.git";
/// Answers `pr list --state S` with `S.json` (default `[]`); every other
/// call succeeds with no output.
const GH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
case "$1 $2" in
  "pr view")
    if [ -f "$dir/move-trunk" ]; then
      git push -q origin "$(cat "$dir/move-trunk"):refs/heads/trunk" || exit 1
    fi
    cat "$dir/checks.json" ;;
  "api "*) cat "$dir/rules.json" ;;
  "pr list")
    while [ $# -gt 0 ]; do [ "$1" = --state ] && state=$2; shift; done
    cat "$dir/$state.json" 2>/dev/null || echo "[]" ;;
esac
"#;

struct World {
    base: PathBuf,
    daemon: Owned,
    dashboard: Option<(Child, u16, String)>,
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some((mut child, ..)) = self.dashboard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.daemon.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    /// `main` and `trunk`, one commit ahead, on a bare remote that `work`
    /// reaches by a GitHub URL; a coordinator with `work` registered as
    /// workspace `app` and a session `s1` in it.
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-stop-line-{}-{}", std::process::id(), next()));
        fs::create_dir_all(base.join("bin")).unwrap();
        let gh = base.join("bin/gh");
        fs::write(&gh, GH).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        let hub = base.join("hub.git");
        let hub = hub.to_str().unwrap();
        git(
            &base,
            &["init", "-q", "--bare", "--initial-branch=main", hub],
        );
        git(&base, &["init", "-q", "--initial-branch=main", "work"]);
        let work = base.join("work");
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["remote", "add", "origin", URL]);
        git(&work, &["config", &format!("url.{hub}.insteadOf"), URL]);
        fs::create_dir(work.join(".langspan")).unwrap();
        let config = json!({"version": 1, "onto": "trunk", "gate": ["true"]});
        fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
        let state = base.join("state");
        support::private_dir(&state);
        let daemon = support::coordinator(&state);
        let world = Self {
            base,
            daemon,
            dashboard: None,
        };
        world.commit("a.txt", "chore: start");
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "trunk"]);
        world.commit("b.txt", "feat: b");
        git(&work, &["push", "-q", "origin", "trunk"]);
        let add = ["workspace", "add", "app", work.to_str().unwrap()];
        let added = world.run(&[&add[..], &["--request-id", "ws"]].concat());
        assert!(added.status.success(), "{}", text(&added));
        world.request(
            "s1",
            json!({"op": "session_register", "session_id": "s1", "workspace_id": "app"}),
        );
        world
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
    fn hub_trunk(&self) -> String {
        git(&self.base.join("hub.git"), &["rev-parse", "trunk"])
            .trim()
            .to_owned()
    }
    fn command(&self, args: &[&str]) -> Command {
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .current_dir(self.work())
            .env("PATH", path)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    /// `land COMMIT` for `s1`, waiting in line for the push turn.
    fn land_waiting(&self, commit: &str) -> Child {
        self.command(&[
            "land",
            commit,
            "--session",
            "s1",
            "--wait-s",
            "120",
            "--json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
    }
    /// The landings waiting in line for trunk's push turn, once there are
    /// `count`.
    fn waiting_for_turn(&self, count: usize) -> Value {
        let started = std::time::Instant::now();
        loop {
            let (_, line) = self.json(&["land-queue", "app", "--onto", "trunk"]);
            if line["waiting"].as_array().is_some_and(|w| w.len() == count) {
                return line;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{line}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn json(&self, args: &[&str]) -> (i32, Value) {
        let output = self.run(&[args, &["--json"]].concat());
        let value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| json!({"said": text(&output)}));
        (output.status.code().unwrap(), value)
    }
    fn request(&self, request_id: &str, command: Value) -> Value {
        let body = json!({"version": langspan::protocol::PROTOCOL_VERSION,
            "request_id": request_id, "command": command});
        self.json(&["request", &body.to_string()]).1
    }
    /// GitHub's promotion pull request at `head`, its one check `conclusion`.
    fn promotion(&self, head: &str, conclusion: &str) -> (i32, Value) {
        let check = json!({"name": "Linux", "status": "COMPLETED", "conclusion": conclusion});
        let open = json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": "t", "body": "b", "headRefOid": head, "statusCheckRollup": [check]}]);
        fs::write(self.base.join("bin/open.json"), open.to_string()).unwrap();
        self.json(&["promote"])
    }
    fn land(&self, commit: &str) -> (i32, Value) {
        self.json(&["land", commit, "--session", "s1"])
    }
    /// `target` from the Live dashboard, started on a loopback port the
    /// first time, in `work` with an empty Claude Code folder, so
    /// `/api/value` reads this world alone.
    fn live(&mut self, target: &str) -> Value {
        if self.dashboard.is_none() {
            let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
                .current_dir(self.work())
                .env("CLAUDE_CONFIG_DIR", self.base.join("claude"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["dashboard", "--listen", "127.0.0.1:0", "--state-dir"])
                .arg(self.base.join("state"))
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut url = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut url)
                .unwrap();
            let rest = url.trim().strip_prefix("http://127.0.0.1:").unwrap();
            let (port, query) = rest.split_once('/').unwrap();
            let token = query.strip_prefix("?t=").unwrap().to_owned();
            self.dashboard = Some((child, port.parse().unwrap(), token));
        }
        let (_, port, token) = self.dashboard.as_ref().unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", *port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-LangSpan-Token: {token}\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let (_, body) = reply.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(body).unwrap()
    }
}

fn next() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_red_verdict_during_the_supervised_gate_parks_the_same_submission() {
    let w = World::new();
    let release = w.base.join("release");
    let started = w.base.join("started");
    let config = json!({"version":1,"onto":"trunk","timeout_s":30,"gate":["sh","-c","touch \"$1\"; while test ! -f \"$2\"; do sleep 0.05; done","gate",started,release]});
    fs::write(w.work().join(".langspan/land.json"), config.to_string()).unwrap();
    let red = w.commit("policy", "set the gate");
    git(&w.work(), &["push", "origin", "trunk"]);
    let oid = w.commit("worker", "ordinary");
    let (code, reply) = w.json(&["land", &oid, "--submit", "--session", "s1"]);
    assert_eq!(code, 0, "{reply}");
    let path = PathBuf::from(reply["receipt"].as_str().unwrap());
    let read = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
    support::wait_until("gate start", Duration::from_secs(20), || started.exists());
    assert_eq!(w.promotion(&red, "FAILURE").1["line"]["verdict"], "red");
    fs::write(release, "").unwrap();
    support::wait_until(
        "the owner observes the gate verdict",
        Duration::from_secs(20),
        || read()["detail"].is_object(),
    );
    assert_eq!(w.hub_trunk(), red);
    assert_eq!(read()["detail"]["result"], "line_stopped");
    assert!(read()["confirmed_push_ms"].is_null());
    assert_eq!(w.promotion(&red, "SUCCESS").1["line"]["verdict"], "green");
    assert_eq!(read()["commit_oid"], w.hub_trunk());
    assert_eq!(read()["result"], "landed");
}

#[test]
fn supervised_red_submission_resumes_its_receipt_after_the_declared_repair_passes() {
    let w = World::new();
    let red = w.hub_trunk();
    assert_eq!(w.promotion(&red, "FAILURE").1["line"]["verdict"], "red");
    let submit = |oid: &str| {
        let (code, reply) = w.json(&["land", oid, "--submit", "--session", "s1"]);
        assert_eq!(code, 0, "{reply}");
        PathBuf::from(reply["receipt"].as_str().unwrap())
    };
    let read =
        |path: &std::path::Path| serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap();
    let ordinary = submit(&w.commit("c.txt", "feat: ordinary"));
    support::wait_until("the supervised red hold", Duration::from_secs(15), || {
        read(&ordinary)["detail"]["result"] == "line_stopped"
    });
    assert_eq!(w.hub_trunk(), red);
    assert!(read(&ordinary)["gate_start_ms"].is_null());
    let fix = submit(&w.commit(
        "repair.txt",
        &format!("fix: repair\n\nFixes-promotion: {red}"),
    ));
    support::wait_until("a confirmed repair", Duration::from_secs(15), || {
        read(&fix)["result"] == "landed"
    });
    let repaired = w.hub_trunk();
    assert_eq!(read(&fix)["commit_oid"], repaired);
    assert!(read(&ordinary)["result"].is_null());
    assert_eq!(
        w.promotion(&repaired, "SUCCESS").1["line"]["verdict"],
        "green"
    );
    assert_eq!(read(&ordinary)["result"], "landed");
    assert_eq!(read(&ordinary)["commit_oid"], w.hub_trunk());
}

#[test]
fn a_red_promotion_holds_landings_but_its_fix_until_a_promotion_passes() {
    let mut w = World::new();
    let red = w.hub_trunk();
    let fix_line = format!("Fixes-promotion: {red}");
    let (code, said) = w.promotion(&red, "FAILURE");
    assert_eq!(
        (code, &said["line"]),
        (0, &json!({"verdict": "red", "fix_line": fix_line})),
        "{said}"
    );

    // An ordinary landing is held, and says why and what it waits for.
    let ordinary = w.commit("c.txt", "feat: c");
    let (code, said) = w.land(&ordinary);
    assert_eq!(code, 7, "{said}");
    let held = &said["landing"];
    assert_eq!(
        (&held["result"], &held["red"], &held["undeclared"]),
        (&json!("line_stopped"), &json!(red), &json!([ordinary])),
        "{said}"
    );
    assert_eq!(held["fix_line"], json!(fix_line), "{said}");
    assert_eq!(w.hub_trunk(), red, "nothing was pushed");
    let words = text(&w.run(&["land", &ordinary, "--session", "s1"]));
    assert!(
        words.contains(&format!("failed at {red}"))
            && words.contains("when a promotion of trunk passes")
            && words.contains(&format!("Fixes-promotion: {red}")),
        "{words}"
    );

    // A commit that names the red commit as the failure it fixes lands.
    let message = format!("fix: d\n\nFixes-promotion: {}", &red[..12]);
    let fix = w.commit("d.txt", &message);
    let (code, said) = w.land(&fix);
    assert_eq!(
        (code, &said["landing"]["result"]),
        (0, &json!("landed")),
        "{said}"
    );
    let fixed = w.hub_trunk();
    assert_ne!(fixed, red);

    // Still red while the fix's own checks run: nothing is recorded, and
    // the ordinary commit stays held.
    let check = json!({"name": "Linux", "status": "IN_PROGRESS", "conclusion": null});
    let open = json!([{"number": 7, "url": "u", "title": "t", "body": "b",
        "headRefOid": fixed, "statusCheckRollup": [check]}]);
    fs::write(w.base.join("bin/open.json"), open.to_string()).unwrap();
    let (_, said) = w.json(&["promote"]);
    assert!(said.get("line").is_none(), "{said}");
    assert_eq!(w.land(&ordinary).0, 7);

    // The next promotion passes: the line starts again.
    let (code, said) = w.promotion(&fixed, "SUCCESS");
    assert_eq!(
        (code, &said["line"]),
        (0, &json!({"verdict": "green"})),
        "{said}"
    );
    // The held commit was queued; this promotion's green verdict ran it.
    assert_ne!(w.hub_trunk(), fixed, "the queued landing ran");

    // The Live dashboard shows the same flow: each of the three holds in
    // the session's lane with the held file, both verdicts, both landings.
    let events = w.live("/api/events?limit=1000");
    let holds: Vec<_> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["type"] == "write_refused")
        .map(|row| (&row["session_id"], &row["refusal"], &row["paths"]))
        .collect();
    let hold = (&json!("s1"), &json!("landing_held"), &json!(["c.txt"]));
    assert_eq!(holds, [hold; 3], "{events}");
    let state = w.live("/api/state");
    let dashboard = &state["dashboard"];
    let mut verdicts: Vec<_> = dashboard["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["name"] == "promotion")
        .map(|check| check["result"]["type"].as_str().unwrap())
        .collect();
    verdicts.sort();
    assert_eq!(verdicts, ["failed", "passed"], "{state}");
    assert_eq!(
        dashboard["landings"].as_array().unwrap().len(),
        2,
        "{state}"
    );
}

#[test]
fn a_busy_push_turn_keeps_deferred_landings_in_order_for_the_next_promotion() {
    let mut w = World::new();
    let head = w.hub_trunk();
    assert_eq!(w.promotion(&head, "FAILURE").0, 0);
    for file in ["first", "second"] {
        let commit = w.commit(file, &format!("feat: {file}"));
        assert_eq!(w.land(&commit).1["landing"]["queued"], true);
    }
    let held = w.request(
        "holder",
        json!({"op": "take_turn", "workspace_id": "app", "onto": "trunk",
            "session_id": "s1", "ttl_ms": 60000}),
    );
    assert_eq!(held["outcome"]["turn"]["turn_id"], "holder", "{held}");
    assert_eq!(w.promotion(&head, "SUCCESS").0, 0);
    let queue = &w.live("/api/value")["queue"];
    assert_eq!(queue["waiting"].as_array().unwrap().len(), 2, "{queue}");
    assert_eq!(queue["last_24h"]["ran"], 0, "{queue}");
    assert_eq!(w.hub_trunk(), head);

    let released = w.request(
        "release",
        json!({"op": "release_turn", "workspace_id": "app", "onto": "trunk",
            "turn_id": "holder", "attempts": []}),
    );
    assert_eq!(released["outcome"]["released"], true, "{released}");
    assert_eq!(w.promotion(&head, "SUCCESS").0, 0);
    let log = git(
        &w.base.join("hub.git"),
        &["log", "-2", "--format=%s", "trunk"],
    );
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["feat: second", "feat: first"]
    );
    let queue = &w.live("/api/value")["queue"];
    assert_eq!(queue["waiting"], json!([]), "{queue}");
    assert_eq!(queue["last_24h"]["landed"], 2, "{queue}");
}

/// The line stops while ordinary landings wait in line for the push turn,
/// ahead of the fix: they leave the line instead of taking a turn they may
/// not land in, so the fix gets the next one. They keep the place they first
/// queued in, and land in that order once a promotion passes.
#[test]
fn a_fix_gets_the_next_push_turn_ahead_of_ordinary_landings_waiting_when_the_line_stops() {
    let w = World::new();
    let red = w.hub_trunk();
    let held = w.request(
        "holder",
        json!({"op": "take_turn", "workspace_id": "app", "onto": "trunk",
            "session_id": "s1", "ttl_ms": 60000}),
    );
    assert_eq!(held["outcome"]["turn"]["turn_id"], "holder", "{held}");
    let queued = std::time::Instant::now();
    let ordinary: Vec<Child> = ["first", "second"]
        .into_iter()
        .map(|file| {
            let commit = w.commit(file, &format!("feat: {file}"));
            let child = w.land_waiting(&commit);
            w.waiting_for_turn(usize::from(file == "second") + 1);
            child
        })
        .collect();
    assert_eq!(w.promotion(&red, "FAILURE").0, 0);
    let fix = w.commit("fix", &format!("fix: it\n\nFixes-promotion: {red}"));
    let fixing = w.land_waiting(&fix);
    let line = w.waiting_for_turn(1);
    assert_eq!(w.hub_trunk(), red, "{line}");
    for child in ordinary {
        let output = child.wait_with_output().unwrap();
        let said: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            (
                output.status.code(),
                &said["landing"]["result"],
                &said["landing"]["queued"]
            ),
            (Some(7), &json!("line_stopped"), &json!(true)),
            "{said}"
        );
    }

    let released = w.request(
        "release",
        json!({"op": "release_turn", "workspace_id": "app", "onto": "trunk",
            "turn_id": "holder", "attempts": []}),
    );
    assert_eq!(released["outcome"]["released"], true, "{released}");
    let output = fixing.wait_with_output().unwrap();
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        (output.status.code(), &said["landing"]["result"]),
        (Some(0), &json!("landed")),
        "{said}"
    );
    let fixed = w.hub_trunk();
    let log = |count: &str| {
        let log = git(
            &w.base.join("hub.git"),
            &["log", count, "--format=%s", "trunk"],
        );
        log.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(log("-2"), ["fix: it", "feat: b"], "the fix alone landed");

    let since_queued = queued.elapsed().as_millis() as u64;
    assert_eq!(w.promotion(&fixed, "SUCCESS").0, 0);
    assert_eq!(log("-3"), ["feat: second", "feat: first", "fix: it"]);
    let mut w = w;
    let queue = &w.live("/api/value")["queue"];
    let ran = queue["ran"].as_array().unwrap();
    assert_eq!(ran.len(), 2, "{queue}");
    for row in ran {
        // Counted from when each first waited for the push turn, not from
        // when the line stopped 5 s later; 2 s covers starting the landings.
        assert!(
            row["waited_ms"].as_u64().unwrap() + 2000 >= since_queued,
            "{row}"
        );
    }
}

/// Issue #814: a landing held while the line is red is queued and returns at
/// once; the promotion that passes runs the queue in order through the same
/// gate, and each session is told how its landing ended, a conflict
/// included. Real coordinator, repository, remote and CLI.
#[test]
fn held_landings_queue_and_run_in_order_when_a_promotion_passes() {
    let mut w = World::new();
    w.request(
        "s2",
        json!({"op": "session_register", "session_id": "s2", "workspace_id": "app"}),
    );
    let red = w.hub_trunk();
    assert_eq!(w.promotion(&red, "FAILURE").0, 0);
    let c1 = w.commit("c.txt", "feat: c one");
    let c2 = w.commit("c.txt", "feat: c two");
    let d = w.commit("d.txt", "feat: d");

    // c2 needs c1, which is queued behind it: it will conflict.
    let started = std::time::Instant::now();
    for (commit, session) in [(&c2, "s2"), (&c1, "s1"), (&d, "s1")] {
        let (code, said) = w.json(&["land", commit, "--session", session]);
        assert_eq!(
            (code, &said["landing"]["queued"]),
            (7, &json!(true)),
            "{said}"
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "returned at once"
    );
    let words = text(&w.run(&["land", &d, "--session", "s1"]));
    assert!(
        words.contains("Queued") && words.contains("nothing to wait for"),
        "{words}"
    );
    assert_eq!(w.hub_trunk(), red, "nothing was pushed while red");
    // The Value view shows the three waiting, landing d again kept once.
    let queue = &w.live("/api/value")["queue"];
    let waited: Vec<u64> = (queue["waiting"].as_array().unwrap().iter())
        .map(|row| row["waited_ms"].as_u64().unwrap())
        .collect();
    assert_eq!(waited.len(), 3, "{queue}");
    assert!(
        waited.windows(2).all(|pair| pair[0] >= pair[1]),
        "oldest first: {queue}"
    );
    assert_eq!(queue["last_24h"]["ran"], 0, "{queue}");

    // Still red: a promotion that fails again runs nothing.
    assert_eq!(w.promotion(&red, "FAILURE").0, 0);
    assert_eq!(w.hub_trunk(), red);

    let (code, said) = w.promotion(&red, "SUCCESS");
    assert_eq!(
        (code, &said["line"]),
        (0, &json!({"verdict": "green"})),
        "{said}"
    );
    let log = git(&w.base.join("hub.git"), &["log", "--format=%s", "trunk"]);
    let landed: Vec<&str> = log.lines().take(2).collect();
    assert_eq!(
        landed,
        ["feat: d", "feat: c one"],
        "queued order, c two refused"
    );
    assert!(!log.contains("feat: c two"), "{log}");

    // Each session is told once per landing of its own: s2 its conflict,
    // s1 its two landings. A feed row names a message's sender (#794), so
    // each recipient is read from the message itself.
    let events = w.live("/api/events?limit=1000");
    let recipients: Vec<Value> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["type"] == "message_sent")
        .map(|row| {
            let shown = w.request(
                "show",
                json!({"op": "show_message", "workspace_id": "app",
                    "message_id": row["message_id"]}),
            );
            shown["outcome"]["message"]["to"].clone()
        })
        .collect();
    let told = |session: &str| {
        let to = json!({"kind": "session", "session_id": session});
        recipients.iter().filter(|r| **r == to).count()
    };
    assert_eq!(
        (told("s1"), told("s2"), recipients.len()),
        (2, 1, 3),
        "{recipients:?}"
    );
    // s2's next turn carries the message: its briefing says it conflicted.
    let briefed = text(&w.run(&["brief", "s2", "--request-id", "told-s2"]));
    assert!(
        briefed.contains("queued landing") && briefed.contains("conflict"),
        "{briefed}"
    );
    // The Value view: nothing waits; three ran, two landed, each with how
    // long it waited, no longer than the test has run.
    let queue = &w.live("/api/value")["queue"];
    assert_eq!(queue["waiting"], json!([]), "{queue}");
    let day = &queue["last_24h"];
    assert_eq!(
        (&day["ran"], &day["landed"]),
        (&json!(3), &json!(2)),
        "{queue}"
    );
    let ran = queue["ran"].as_array().unwrap();
    assert_eq!(ran.len(), 3, "{queue}");
    let most = started.elapsed().as_millis() as u64;
    for row in ran {
        let waited = row["waited_ms"].as_u64().unwrap();
        assert!(waited > 0 && waited <= most, "{row}");
    }
    let results: Vec<&str> = ran
        .iter()
        .map(|row| row["result"].as_str().unwrap())
        .collect();
    assert_eq!(
        results.iter().filter(|r| **r == "landed").count(),
        2,
        "{results:?}"
    );
    assert!(!results.contains(&"not_run"), "{results:?}");
    // The queue is empty: another green promotion lands and tells nothing.
    let trunk = w.hub_trunk();
    assert_eq!(w.promotion(&red, "SUCCESS").0, 0);
    assert_eq!(w.hub_trunk(), trunk);
}

#[path = "stop_the_line/reconciliation.rs"]
mod reconciliation;
