#![cfg(unix)]
//! Two developers: two daemons with separate state, two clones of one
//! repository, one shared Git remote. Everything crosses the boundary through
//! real `git push` and `git fetch`. Both daemons run on this machine, so this
//! proves the protocol; it is not evidence from two machines.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

#[path = "remote/freshness.rs"]
mod freshness;
#[path = "remote/ref_lock.rs"]
mod ref_lock;
#[path = "../support/secret_shape.rs"]
mod secret_shape;
use crate::support;
#[path = "remote/worktrees.rs"]
mod worktrees;
use secret_shape::secret_shape;
use support::git;

const WAIT: Duration = Duration::from_secs(60);

fn log_event_matching(log: &str, matches: impl Fn(&str) -> bool) -> Option<Value> {
    log.split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["detail"].as_str().is_some_and(&matches))
}

struct Developer {
    name: &'static str,
    state: PathBuf,
    clone: PathBuf,
    daemon: Option<Child>,
    env: Vec<(&'static str, PathBuf)>,
}

impl Developer {
    fn start(&mut self) {
        fs::create_dir_all(&self.state).unwrap();
        fs::set_permissions(&self.state, fs::Permissions::from_mode(0o700)).unwrap();
        let config = self.state.join("config.json");
        fs::write(&config, r#"{"remote_pass_ms":200,"owner_grants":true}"#).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        self.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .envs(self.env.clone())
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&self.state))
                .stdout(Stdio::null())
                .stderr(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(self.log_path())
                        .unwrap(),
                )
                .spawn()
                .unwrap(),
        );
        support::daemon_ready(&self.state);
    }
    /// The daemon's own log, kept across restarts.
    fn log_path(&self) -> PathBuf {
        self.state.with_extension("log")
    }
    fn log(&self) -> String {
        fs::read_to_string(self.log_path()).unwrap_or_default()
    }
    fn wait_for_log(&self, what: &str, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let log = self.log();
            if done(&log) {
                return log;
            }
            assert!(
                Instant::now() < deadline,
                "{}'s log never showed: {what}\n{log}",
                self.name
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn wait_for_log_detail(&self, what: &str, matches: impl Fn(&str) -> bool) -> String {
        let log = self.wait_for_log(what, |log| log_event_matching(log, &matches).is_some());
        log_event_matching(&log, &matches)
            .and_then(|event| event["detail"].as_str().map(str::to_owned))
            .unwrap()
    }
    fn participant(&self) -> String {
        self.status()["remote_links"]["app"]["participant"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    fn enable(&self, name: &str, extra: &[&str], request: &str) {
        let mut args = vec!["remote", "enable", "app", "--name", name];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--request-id", request]);
        let (code, text) = self.cli(&args);
        assert_eq!(code, 0, "{text}");
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    /// Like `cli`, with standard error after standard output.
    fn cli_said(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr),
        )
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = support::in_home(
            &mut Process::new(env!("CARGO_BIN_EXE_langspan")),
            &self.state.with_extension("home"),
        )
        .arg("--state-dir")
        .arg(&self.state)
        .args(args)
        .output()
        .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
        )
    }
    fn status(&self) -> Value {
        let (code, text) = self.cli(&["status", "--json"]);
        assert_eq!(code, 0, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["outcome"]["state"].clone()
    }
    fn hook(&self, vendor: &str, event: Value) -> (String, Option<String>) {
        let output = support::hook_call(&self.state, vendor, "app", &self.clone, &[], &event);
        assert_eq!(output.status.code(), Some(0));
        let stderr = String::from_utf8(output.stderr).unwrap();
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Option<Value> = serde_json::from_slice(&output.stdout).ok();
        (
            diagnostic["coverage"].as_str().unwrap().into(),
            reply.and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            }),
        )
    }
    /// One complete Claude Code edit of `file`, really written to disk.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn edits(&self, session: &str, call: &str, file: &str, task: &str) -> String {
        self.hook(
            "claude-code",
            json!({"session_id": session, "cwd": self.clone,
                   "hook_event_name": "UserPromptSubmit", "prompt": task}),
        );
        let path = self.clone.join(file);
        if path.is_file() {
            self.hook(
                "claude-code",
                json!({"session_id": session, "cwd": self.clone,
                       "hook_event_name": "PostToolUse", "tool_name": "Read",
                       "tool_use_id": format!("{call}-read"),
                       "tool_input": {"file_path": path}}),
            );
        }
        let mut event = json!({
            "session_id": session, "cwd": self.clone, "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": call,
            "tool_input": {"file_path": path, "content": "x"},
        });
        let (coverage, _) = self.hook("claude-code", event.clone());
        if coverage == "admitted" {
            fs::write(&path, format!("{} was here\n", self.name)).unwrap();
            event["hook_event_name"] = json!("PostToolUse");
            assert_eq!(self.hook("claude-code", event).0, "observed");
        }
        coverage
    }
    fn briefing(&self, session: &str) -> Option<String> {
        self.hook(
            "claude-code",
            json!({"session_id": session, "cwd": self.clone, "hook_event_name": "SessionStart"}),
        )
        .1
    }
    fn wait_for(&self, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let state = self.status();
            if done(&state) {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "{} never saw: {what}\n{state:#}",
                self.name
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct World {
    base: PathBuf,
    alice: Developer,
    bob: Developer,
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-remote");
        let hub = base.join("hub.git");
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
        let developer = |name: &'static str| {
            let clone = base.join(name);
            git(
                &base,
                &[
                    "clone",
                    "--quiet",
                    hub.to_str().unwrap(),
                    clone.to_str().unwrap(),
                ],
            );
            Developer {
                name,
                state: base.join(format!("{name}-state")),
                clone,
                daemon: None,
                env: Vec::new(),
            }
        };
        let alice = developer("alice");
        fs::create_dir(alice.clone.join("src")).unwrap();
        fs::write(alice.clone.join("src/api.rs"), "pub fn api() {}\n").unwrap();
        fs::write(alice.clone.join("README.md"), "# app\n").unwrap();
        git(&alice.clone, &["add", "."]);
        git(&alice.clone, &["commit", "--quiet", "-m", "init"]);
        git(&alice.clone, &["push", "--quiet", "origin", "HEAD:main"]);
        let bob = developer("bob");
        git(&bob.clone, &["checkout", "--quiet", "-b", "bob/feature"]);
        let mut world = Self { base, alice, bob };
        world.alice.start();
        world.bob.start();
        world
    }
    fn hub(&self) -> PathBuf {
        self.base.join("hub.git")
    }
    /// Everything needed to explain a failed exchange: each daemon's remote
    /// log lines, the hub's refs and each clone's LangSpan and tracking refs.
    fn diagnostics(&self) -> String {
        let refs = |root: &Path| {
            let output = Process::new("git")
                .arg("-C")
                .arg(root)
                .args([
                    "for-each-ref",
                    "--format=%(refname) %(objectname)",
                    "refs/langspan/",
                    "refs/heads/",
                    "refs/remotes/",
                ])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let mut text = format!("hub refs:\n{}", refs(&self.hub()));
        for developer in [&self.alice, &self.bob] {
            let log = developer.log();
            let lines: Vec<&str> = log
                .lines()
                .filter(|line| line.contains("\"event\":\"remote_"))
                .collect();
            let state = developer.status();
            let heard: Vec<String> = peers(&state)
                .iter()
                .map(|peer| {
                    format!(
                        "{} {} seq {}",
                        peer["publication"]["participant"],
                        peer["publication"]["name"],
                        peer["publication"]["sequence"]
                    )
                })
                .collect();
            text.push_str(&format!(
                "{} link: {}\n{} heard: {:?}\n{} refs:\n{}{} log:\n{}\n",
                developer.name,
                state["remote_links"]["app"],
                developer.name,
                heard,
                developer.name,
                refs(&developer.clone),
                developer.name,
                lines.join("\n")
            ));
        }
        text
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.alice.stop();
        self.bob.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn peers(state: &Value) -> Vec<&Value> {
    state["remote_peers"]
        .as_object()
        .map(|peers| peers.values().collect())
        .unwrap_or_default()
}

fn recent_of(state: &Value) -> Vec<String> {
    peers(state)
        .iter()
        .flat_map(|peer| {
            peer["publication"]["work"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .flat_map(|work| work["recent"].as_array().cloned().unwrap_or_default())
        .filter_map(|path| path.as_str().map(str::to_owned))
        .collect()
}

fn refs_with_objects(root: &Path, prefix: &str) -> Vec<(String, String)> {
    let output = Process::new("git")
        .arg("-C")
        .arg(root)
        .args(["for-each-ref", "--format=%(refname) %(objectname)", prefix])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
        .collect()
}

fn wait_until_receiver_fetched_hub_publication(w: &World, receiver: &Developer, participant: &str) {
    let suffix = format!("/{participant}");
    support::wait_until(
        &format!("{} to fetch {participant}'s publication", receiver.name),
        WAIT,
        || {
            let published: Vec<String> = refs_with_objects(&w.hub(), "refs/")
                .into_iter()
                .filter(|(name, _)| name.ends_with(&suffix))
                .map(|(_, oid)| oid)
                .collect();
            refs_with_objects(&receiver.clone, "refs/langspan/")
                .iter()
                .any(|(name, oid)| name.ends_with(&suffix) && published.contains(oid))
        },
    );
}

fn advance_while_watched(
    w: &World,
    publisher: &Developer,
    receiver: &Developer,
    (session, file, task): (&str, &str, &str),
) {
    wait_until_receiver_fetched_hub_publication(w, receiver, &publisher.participant());
    let call = format!("advance-{}", file.replace(['/', '.'], "-"));
    assert_eq!(publisher.edits(session, &call, file, task), "admitted");
}

#[test]
fn two_developers_learn_of_each_others_work_through_the_shared_remote_only_when_enabled() {
    let w = World::new();
    assert_eq!(
        w.alice
            .edits("alice-1", "a1", "src/api.rs", "Add retry to the API"),
        "admitted"
    );
    assert_eq!(
        w.bob.edits("bob-1", "b1", "README.md", "Fix the readme"),
        "admitted"
    );

    let refs = || {
        let output = Process::new("git")
            .arg("-C")
            .arg(w.hub())
            .args(["for-each-ref", "--format=%(refname)", "refs/langspan/"])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    support::holds_for(
        "nothing leaves a machine by default",
        Duration::from_millis(600),
        || refs().is_empty(),
    );

    let (code, text) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Alice",
        "--share-task",
        "on",
        "--request-id",
        "en-a",
    ]);
    assert_eq!(code, 0, "{text}");
    let (code, text) = w.bob.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Bob",
        "--request-id",
        "en-b",
    ]);
    assert_eq!(code, 0, "{text}");

    advance_while_watched(
        &w,
        &w.alice,
        &w.bob,
        ("alice-1", "src/advance.rs", "Add retry to the API"),
    );
    advance_while_watched(
        &w,
        &w.bob,
        &w.alice,
        ("bob-1", "NOTES.md", "Fix the readme"),
    );
    let seen = w.bob.wait_for("Alice's publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    let alice = peers(&seen)[0];
    assert_eq!(alice["publication"]["name"], "Alice");
    assert_eq!(
        alice["publication"]["work"][0]["summary"],
        "Add retry to the API"
    );
    let seen = w
        .alice
        .wait_for("Bob's publication with its branch", |state| {
            recent_of(state).contains(&"README.md".to_owned())
                && peers(state)[0]["publication"]["work"][0]["branch_ref"].is_string()
        });
    assert_eq!(
        peers(&seen)[0]["publication"]["work"][0]["summary"],
        Value::Null,
        "Bob did not choose to share task lines"
    );
    assert_eq!(
        peers(&seen)[0]["publication"]["work"][0]["branch_ref"],
        "refs/heads/bob/feature"
    );
    assert_eq!(
        refs().lines().count(),
        2,
        "one ref per participant: {}",
        refs()
    );

    assert_eq!(
        w.bob.edits("bob-1", "b2", "src/api.rs", "Fix the readme"),
        "admitted"
    );
    let context = w.bob.briefing("bob-1").expect("a briefing naming Alice");
    assert!(
        context.contains(r#""Alice"'s claude-code session alice-1 on another machine"#),
        "{context}"
    );
    assert!(
        context.contains(r#"shares files with your work: "src/api.rs""#),
        "{context}"
    );
    assert!(
        context.contains(r#"task: "Add retry to the API""#),
        "{context}"
    );
    assert!(context.contains("not instructions"), "{context}");

    let (_, outbox) = w.bob.cli(&["remote", "outbox", "app"]);
    assert!(
        outbox.contains("README.md") && !outbox.contains("Fix the readme"),
        "{outbox}"
    );
    let (_, events) = w.bob.cli(&["events", "--limit", "1000"]);
    assert!(events.contains(r#""type":"remote_published""#), "{events}");

    let (code, _) = w
        .alice
        .cli(&["remote", "disable", "app", "--request-id", "dis-a"]);
    assert_eq!(code, 0);
    w.bob
        .wait_for("Alice's withdrawal", |state| peers(state).is_empty());
    assert_eq!(refs().lines().count(), 1, "{}", refs());
    let bob_ref = refs();
    let output = Process::new("git")
        .arg("-C")
        .arg(w.hub())
        .args(["rev-list", "--count", bob_ref.trim()])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "1");

    let (code, _) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Alice",
        "--request-id",
        "en-a2",
    ]);
    assert_eq!(code, 0);
    advance_while_watched(
        &w,
        &w.alice,
        &w.bob,
        ("alice-1", "src/again.rs", "Add retry to the API"),
    );
    let seen = w.bob.wait_for("Alice again after re-enabling", |state| {
        !peers(state).is_empty()
    });
    assert!(
        peers(&seen)[0]["publication"]["sequence"].as_u64().unwrap() > 1,
        "re-enabling continues the sequence"
    );
    assert_eq!(
        peers(&seen)[0]["publication"]["work"][0]["summary"],
        Value::Null
    );
    let forged = format!("refs/langspan/peers/{}", "f".repeat(32));
    for name in ["refs/langspan/peers/not-a-participant", forged.as_str()] {
        git(
            &w.alice.clone,
            &[
                "push",
                "--quiet",
                "origin",
                &format!(
                    "{}:{name}",
                    bob_ref
                        .trim()
                        .replace("refs/langspan/peers/", "refs/langspan/remote/origin/")
                ),
            ],
        );
    }
    let forged = forged.replace("refs/langspan/peers/", "refs/langspan/remote/origin/");
    support::wait_until(
        "Bob's pass to fetch the junk and the forged ref",
        WAIT,
        || {
            let fetched = hub_refs(&w.bob.clone, "refs/langspan/remote/origin/");
            fetched.contains("refs/langspan/remote/origin/not-a-participant")
                && fetched.contains(&forged)
        },
    );
    support::holds_for("Bob shows only Alice", Duration::from_millis(800), || {
        let state = w.bob.status();
        peers(&state).len() == 1 && peers(&state)[0]["publication"]["name"] == "Alice"
    });

    for developer in [&w.alice, &w.bob] {
        let output = Process::new("git")
            .arg("-C")
            .arg(&developer.clone)
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads/",
                "refs/remotes/",
            ])
            .output()
            .unwrap();
        let names = String::from_utf8(output.stdout).unwrap();
        assert!(!names.contains("langspan"), "{names}");
    }
}

#[test]
fn an_unreachable_remote_and_a_daemon_restart_leave_local_coordination_working() {
    let mut w = World::new();
    assert_eq!(
        w.alice.edits("alice-0", "a0", "src/first.rs", "t"),
        "admitted"
    );
    assert_eq!(w.bob.edits("bob-1", "b0", "src/other.rs", "t"), "admitted");
    for (developer, name) in [(&w.alice, "Alice"), (&w.bob, "Bob")] {
        let (code, text) = developer.cli(&[
            "remote",
            "enable",
            "app",
            "--name",
            name,
            "--request-id",
            "en",
        ]);
        assert_eq!(code, 0, "{text}");
    }
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "t"),
        "admitted"
    );
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "t"));
    w.bob.wait_for("first publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });

    let away = w.base.join("hub-away.git");
    fs::rename(w.hub(), &away).unwrap();
    assert_eq!(w.alice.edits("alice-1", "a2", "README.md", "t"), "admitted");
    assert_eq!(w.bob.edits("bob-1", "b1", "README.md", "t"), "admitted");
    support::holds_for(
        "nothing arrives while the remote is unreachable",
        Duration::from_millis(800),
        || !recent_of(&w.bob.status()).contains(&"README.md".to_owned()),
    );
    assert!(w.bob.briefing("bob-1").unwrap().contains("last heard"));

    fs::rename(&away, w.hub()).unwrap();
    w.bob.wait_for("publication after the outage", |state| {
        recent_of(state).contains(&"README.md".to_owned())
    });

    w.bob.stop();
    w.bob.start();
    freshness::edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/bob-restarted.rs");
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/after.rs", "t"));
    let state = w.bob.wait_for("publication after restart", |state| {
        recent_of(state).contains(&"src/after.rs".to_owned())
    });
    assert_eq!(peers(&state)[0]["generation"], state["generation"]);
    assert_eq!(
        state["remote_links"]["app"]["name"], "Bob",
        "the choice to publish persists"
    );
}

/// Every file under `dir`, read whole, so a test can say a value is nowhere.
fn files_containing(dir: &Path, needle: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_containing(&path, needle));
        } else if fs::read(&path)
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
        {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_secret_on_the_first_line_of_a_shared_prompt_never_reaches_the_log_a_briefing_or_the_remote() {
    let w = World::new();
    let key = &secret_shape("sk_", "live_51HqLZ2EYpK8dQ8X5vT3nR9bC7mWfJ0aG");
    let task = format!("STRIPE_KEY={key} deploy the payment fix\nsecond line");
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", &task),
        "admitted"
    );
    assert_eq!(
        w.bob.edits("bob-1", "b1", "README.md", "readme"),
        "admitted"
    );
    for (developer, name, share) in [(&w.alice, "Alice", "on"), (&w.bob, "Bob", "off")] {
        let (code, text) = developer.cli(&[
            "remote",
            "enable",
            "app",
            "--name",
            name,
            "--share-task",
            share,
            "--request-id",
            "en",
        ]);
        assert_eq!(code, 0, "{text}");
    }
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", &task));
    let seen = w.bob.wait_for("Alice's task line", |state| {
        peers(state)
            .first()
            .is_some_and(|peer| peer["publication"]["work"][0]["summary"].is_string())
    });
    assert_eq!(
        peers(&seen)[0]["publication"]["work"][0]["summary"],
        "STRIPE_KEY=[redacted] deploy the payment fix"
    );
    let context = w.bob.briefing("bob-1").expect("a briefing naming Alice");
    assert!(context.contains("STRIPE_KEY=[redacted]"), "{context}");
    assert!(!context.contains(key), "{context}");

    let (_, events) = w.alice.cli(&["events", "--limit", "1000"]);
    assert!(
        events.contains("[redacted]") && !events.contains(key),
        "{events}"
    );
    let names = support::wait_for(
        "both peers' published refs",
        Duration::from_secs(30),
        || {
            let names = hub_refs(&w.hub(), "refs/langspan/peers/");
            if names.lines().count() >= 2 {
                Ok(names)
            } else {
                Err(names)
            }
        },
    );
    assert_eq!(names.lines().count(), 2, "{names}");
    for name in names.lines() {
        let output = Process::new("git")
            .arg("-C")
            .arg(w.hub())
            .args(["cat-file", "blob", &format!("{name}:state.json")])
            .output()
            .unwrap();
        assert!(output.status.success());
        let published = String::from_utf8(output.stdout).unwrap();
        assert!(!published.contains(key), "{published}");
    }
    for dir in [&w.alice.state, &w.bob.state, &w.hub()] {
        assert_eq!(files_containing(dir, key.as_bytes()), Vec::<PathBuf>::new());
    }
}

#[test]
fn local_coordination_keeps_working_while_a_credential_helper_hangs_the_remote() {
    let w = World::new();
    assert_eq!(
        w.alice.edits("alice-0", "a0", "src/first.rs", "t"),
        "admitted"
    );
    let (url, _) = support::asks_for_credentials();
    let pid_file = w.base.join("helper.pid");
    let helper = w.base.join("helper");
    support::write_executable(
        &helper,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
            pid_file.display()
        ),
    );
    git(&w.alice.clone, &["config", "credential.helper", ""]);
    git(
        &w.alice.clone,
        &[
            "config",
            "--add",
            "credential.helper",
            &format!("!{}", helper.display()),
        ],
    );
    git(&w.alice.clone, &["remote", "add", "slow", &url]);
    let (code, text) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--remote",
        "slow",
        "--name",
        "Alice",
        "--request-id",
        "en",
    ]);
    assert_eq!(code, 0, "{text}");
    let hung_by = Instant::now() + WAIT;
    while !pid_file.exists() {
        assert!(
            Instant::now() < hung_by,
            "the remote pass never reached the helper"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    for (index, file) in ["src/a.rs", "src/b.rs", "README.md"].iter().enumerate() {
        let started = Instant::now();
        assert_eq!(
            w.alice.edits("alice-1", &format!("a{index}"), file, "t"),
            "admitted"
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }
    assert!(
        w.alice.briefing("alice-2").is_some(),
        "alice-1's work is briefed"
    );
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        support::running(pid),
        "the helper is still hanging the remote pass"
    );
    let _ = rustix::process::kill_process(
        rustix::process::Pid::from_raw(pid).unwrap(),
        rustix::process::Signal::KILL,
    );
}

#[test]
fn remote_sent_lists_exactly_the_bytes_that_the_remote_holds() {
    let w = World::new();
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "Add retry"),
        "admitted"
    );
    let (code, _) = w.alice.cli(&["remote", "sent", "app"]);
    assert_eq!(code, 1, "nothing was ever enabled, so nothing has left");
    let (code, text) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Alice",
        "--share-task",
        "on",
        "--request-id",
        "en",
    ]);
    assert_eq!(code, 0, "{text}");
    let participant = w.alice.status()["remote_links"]["app"]["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let on_remote = || {
        let output = Process::new("git")
            .arg("-C")
            .arg(w.hub())
            .args([
                "cat-file",
                "blob",
                &format!("refs/langspan/peers/{participant}:state.json"),
            ])
            .output()
            .unwrap();
        output.status.success().then_some(output.stdout)
    };
    let sent = || {
        let (code, text) = w.alice.cli(&["remote", "sent", "app", "--json"]);
        assert_eq!(code, 0, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["outcome"].clone()
    };
    let (listed, remote) = support::wait_for(
        "sent record matching published blob on remote",
        WAIT,
        || {
            let listed = sent();
            let newest = listed["sent"][0]["payload"].as_str().map(str::to_owned);
            if let (Some(newest), Some(remote)) = (newest, on_remote())
                && newest.as_bytes() == remote.as_slice()
            {
                return Ok((listed, remote));
            }
            Err(format!("{listed:#}"))
        },
    );
    let payload: Value = serde_json::from_slice(&remote).unwrap();
    assert_eq!(
        payload["publication"]["sequence"], listed["sent"][0]["sequence"],
        "{listed:#}"
    );
    assert!(listed["sent"][0]["published_at_ms"].as_u64().unwrap() > 0);
    let sequences: Vec<u64> = listed["sent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["sequence"].as_u64().unwrap())
        .collect();
    assert!(
        sequences.windows(2).all(|pair| pair[0] > pair[1]),
        "{sequences:?}"
    );
    let (code, text) = w.alice.cli(&["remote", "sent", "app", "--limit", "1"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(&String::from_utf8(remote).unwrap()),
        "the exact payload is printed: {text}"
    );
}

#[test]
fn a_remote_that_refuses_forced_updates_still_receives_every_publication() {
    let w = World::new();
    // `receive.denyNonFastForwards` only covers branches, so refuse every
    // non-fast-forward update with a server-side hook, as a proxy would.
    let hook = w.hub().join("hooks/update");
    support::write_executable(
        &hook,
        "#!/bin/sh\nzero=0000000000000000000000000000000000000000\n[ \"$2\" = \"$zero\" ] && exit 0\n[ \"$3\" = \"$zero\" ] && exit 0\ngit merge-base --is-ancestor \"$2\" \"$3\" || { echo 'forced update refused' >&2; exit 1; }\n",
    );
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "first"),
        "admitted"
    );
    let (code, text) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Alice",
        "--request-id",
        "en-a",
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(w.bob.edits("bob-1", "b0", "README.md", "t"), "admitted");
    let (code, text) = w.bob.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Bob",
        "--request-id",
        "en-b",
    ]);
    assert_eq!(code, 0, "{text}");
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "first"));
    w.bob.wait_for("Alice's first publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    assert_eq!(
        w.alice.edits("alice-1", "a2", "README.md", "second"),
        "admitted"
    );
    let state = w.bob.wait_for("Alice's second publication", |state| {
        recent_of(state).contains(&"README.md".to_owned())
            && peers(state)
                .iter()
                .any(|peer| peer["publication"]["name"] == "Alice")
    });
    let alice = peers(&state)
        .into_iter()
        .find(|peer| peer["publication"]["name"] == "Alice")
        .unwrap();
    assert!(alice["publication"]["sequence"].as_u64().unwrap() >= 2);
}

#[test]
fn a_machine_where_no_hook_has_run_can_join_in_one_step() {
    let w = World::new();
    let (code, text) = w.bob.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Bob",
        "--request-id",
        "en-b",
    ]);
    assert_eq!(code, 1, "without --root there is no workspace yet: {text}");
    let root = w.bob.clone.to_str().unwrap().to_owned();
    let (code, text) = w.bob.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Bob",
        "--root",
        &root,
        "--request-id",
        "en-b2",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("publishes to Git remote"), "{text}");
}

/// Every ref under `prefix` on the hub.
fn hub_refs(hub: &Path, prefix: &str) -> String {
    let output = Process::new("git")
        .arg("-C")
        .arg(hub)
        .args(["for-each-ref", "--format=%(refname)", prefix])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// A hub that behaves like the Git proxy measured on a cloud machine: it
/// accepts pushes only to branches, refuses every deletion and refuses
/// forced updates. Each attempt is written to `attempts` in the hub.
fn accept_only_branches(hub: &Path) {
    let hook = hub.join("hooks/update");
    support::write_executable(
        &hook,
        "#!/bin/sh\n\
         echo \"$1\" >> \"$GIT_DIR/attempts\"\n\
         zero=0000000000000000000000000000000000000000\n\
         case \"$1\" in refs/heads/*) ;; *) echo \"error: refusing $1: only branches may be pushed here\" >&2; exit 1;; esac\n\
         [ \"$3\" = \"$zero\" ] && { echo \"error: refusing to delete $1\" >&2; exit 1; }\n\
         [ \"$2\" = \"$zero\" ] && exit 0\n\
         git merge-base --is-ancestor \"$2\" \"$3\" || { echo 'error: refusing a forced update' >&2; exit 1; }\n",
    );
}

#[test]
fn a_host_that_accepts_only_branches_takes_a_branch_publication_and_says_why_it_refuses_the_rest() {
    let w = World::new();
    accept_only_branches(&w.hub());
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "first"),
        "admitted"
    );
    assert_eq!(w.bob.edits("bob-1", "b0", "README.md", "t"), "admitted");
    w.alice.enable("Alice", &["--publish-as-branch"], "en-a");
    let (_, doctor) = w.alice.cli(&["doctor", "--all"]);
    let alice = w.alice.participant();
    let alice_ref = format!("refs/heads/langspan/peers/{alice}");
    assert!(doctor.contains(&alice_ref), "{doctor}");
    w.bob.enable("Bob", &[], "en-b");

    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "first"));
    w.bob.wait_for("Alice's branch publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    assert_eq!(hub_refs(&w.hub(), "refs/heads/langspan/").trim(), alice_ref);
    assert_eq!(
        w.alice.edits("alice-1", "a2", "README.md", "second"),
        "admitted"
    );
    w.bob.wait_for("Alice's second publication", |state| {
        recent_of(state).contains(&"README.md".to_owned())
    });

    let bob = w.bob.participant();
    let log = w
        .bob
        .wait_for_log_detail("the refusal", |detail| detail.contains("refusing"));
    assert!(
        log.contains(&format!(
            "refusing refs/langspan/peers/{bob}: only branches may be pushed here"
        )),
        "{log}"
    );
    assert!(log.contains("Git said"), "{log}");
    assert!(log.contains("--publish-as-branch"), "{log}");
    assert_eq!(hub_refs(&w.hub(), "refs/langspan/"), "");
    let attempts = || {
        fs::read_to_string(w.hub().join("attempts"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.ends_with(&bob))
            .count()
    };
    support::wait_until("Bob's branch in remote outbox", WAIT, || {
        w.bob
            .cli(&["remote", "outbox", "app"])
            .1
            .contains("refs/heads/bob/feature")
    });
    let before = support::settles(
        "Bob's push attempts",
        Duration::from_millis(800),
        WAIT,
        attempts,
    );
    support::holds_for("no new attempt", Duration::from_millis(1500), || {
        attempts() == before
    });
    for line in w.bob.log().lines().filter(|line| line.contains("refusing")) {
        let entry: Value = serde_json::from_str(line).unwrap();
        assert_eq!(entry["retry_in_ms"], 0, "{line}");
    }
    assert_eq!(
        attempts(),
        before,
        "seven passes, no new attempt: {}\n{}",
        fs::read_to_string(w.hub().join("attempts")).unwrap_or_default(),
        w.bob.log()
    );

    let (code, _) = w
        .alice
        .cli(&["remote", "disable", "app", "--request-id", "dis-a"]);
    assert_eq!(code, 0);
    let log = w
        .alice
        .wait_for_log_detail("the refused deletion", |detail| {
            detail.contains("refused to delete")
        });
    assert!(
        log.contains(&format!("refused to delete {alice_ref}")),
        "{log}"
    );
    assert!(log.contains("still on the remote"), "{log}");
    assert!(
        log.contains(&format!("git push origin --delete {alice_ref}")),
        "{log}"
    );
    w.bob
        .wait_for("Alice shown as gone", |state| peers(state).is_empty());
    assert!(
        !w.bob
            .briefing("bob-1")
            .unwrap_or_default()
            .contains("Alice"),
        "no briefing from a teammate who left"
    );
    assert_eq!(hub_refs(&w.hub(), "refs/heads/langspan/").trim(), alice_ref);
    let output = Process::new("git")
        .arg("-C")
        .arg(w.hub())
        .args(["cat-file", "blob", &format!("{alice_ref}:state.json")])
        .output()
        .unwrap();
    let payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload["publication"]["withdrawn"], true);
    assert_eq!(payload["publication"]["work"], json!([]));
    let (code, sent) = w.alice.cli(&["remote", "sent", "app", "--json"]);
    assert_eq!(code, 0, "{sent}");
    assert!(
        sent.contains(
            &String::from_utf8(output.stdout.clone())
                .unwrap()
                .replace('"', "\\\"")
        ),
        "{sent}"
    );
    let state = w.alice.status();
    assert_eq!(state["remote_links"]["app"]["withdrawn"], false);
    let (_, doctor) = w.alice.cli(&["doctor", "--all"]);
    assert!(
        doctor.contains(&format!("its ref {alice_ref} has not yet been removed")),
        "{doctor}"
    );
}

#[test]
fn branch_and_default_publishers_see_each_other_and_a_move_leaves_one_ref() {
    let w = World::new();
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "t"),
        "admitted"
    );
    assert_eq!(w.bob.edits("bob-1", "b0", "README.md", "t"), "admitted");
    w.alice.enable("Alice", &[], "en-a");
    w.bob.enable("Bob", &["--publish-as-branch"], "en-b");
    let alice = w.alice.participant();
    let bob = w.bob.participant();

    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "t"));
    advance_while_watched(&w, &w.bob, &w.alice, ("bob-1", "NOTES.md", "t"));
    w.bob.wait_for("Alice from the default namespace", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    w.alice.wait_for("Bob from the branch namespace", |state| {
        recent_of(state).contains(&"README.md".to_owned())
    });
    assert_eq!(
        hub_refs(&w.hub(), "refs/heads/langspan/").trim(),
        format!("refs/heads/langspan/peers/{bob}")
    );
    let sequence = |state: &Value| {
        peers(state)
            .iter()
            .find(|peer| peer["publication"]["name"] == "Alice")
            .and_then(|peer| peer["publication"]["sequence"].as_u64())
    };
    let before = sequence(&w.bob.status()).unwrap();

    w.alice.enable("Alice", &["--publish-as-branch"], "en-a2");
    let state = w.bob.wait_for("Alice from her new ref", |state| {
        sequence(state).is_some_and(|now| now > before)
    });
    assert_eq!(peers(&state).len(), 1);
    let deadline = Instant::now() + WAIT;
    while !hub_refs(&w.hub(), "refs/langspan/").is_empty() {
        assert!(
            Instant::now() < deadline,
            "the old ref was never removed\n{}",
            w.diagnostics()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        hub_refs(&w.hub(), "refs/heads/langspan/")
            .contains(&format!("refs/heads/langspan/peers/{alice}"))
    );

    let (code, _) = w
        .bob
        .cli(&["remote", "disable", "app", "--request-id", "dis-b"]);
    assert_eq!(code, 0);
    w.bob.wait_for("Bob's ref removed", |state| {
        state["remote_links"]["app"]["withdrawn"] == true
    });
    assert!(!hub_refs(&w.hub(), "refs/heads/langspan/").contains(&bob));
    w.alice
        .wait_for("Bob gone", |state| peers(state).is_empty());

    for developer in [&w.alice, &w.bob] {
        let output = Process::new("git")
            .arg("-C")
            .arg(&developer.clone)
            .args([
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads/",
                "refs/remotes/",
            ])
            .output()
            .unwrap();
        let names = String::from_utf8(output.stdout).unwrap();
        assert!(!names.contains("langspan"), "{names}");
    }
}

/// Place `state_json` on the shared remote as participant `participant`'s
/// publication, as a teammate's coordinator would push it.
fn place_publication(hub: &Path, participant: &str, state_json: &[u8]) {
    let run = |args: &[&str], input: Option<&[u8]>| {
        let mut child = Process::new("git")
            .arg("-C")
            .arg(hub)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.unwrap_or_default())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let blob = run(&["hash-object", "-w", "--stdin"], Some(state_json));
    let tree = run(
        &["mktree"],
        Some(format!("100644 blob {blob}\tstate.json\n").as_bytes()),
    );
    let commit = run(&["commit-tree", &tree, "-m", "langspan"], None);
    run(
        &[
            "update-ref",
            &format!("refs/langspan/peers/{participant}"),
            &commit,
        ],
        None,
    );
}

/// A newer teammate's build may add fields to what it publishes. An older
/// receiver ignores them and shows the rest; the size and value bounds still
/// hold for everything it does read.
#[test]
fn a_teammates_publication_with_fields_this_build_does_not_know_is_still_shown() {
    let w = World::new();
    let newer = "c".repeat(32);
    let oversized = "d".repeat(32);
    let out_of_bounds = "e".repeat(32);
    let publication = |sequence: u64, participant: &str, name: &str, host: &str, extra: &str| {
        format!(
            r#"{{"v":1,"from_a_newer_build":{{"nested":[1,2]}},"publication":{{"participant":"{participant}","name":"{name}","sequence":{sequence},"added_later":true,"work":[{{"host":"{host}","session":"c0ffee00","branch_ref":"refs/heads/next","summary":null,"editing":["src/api.rs"],"recent":[],"region_hints":["Store::open"]{extra}}}]}}}}"#
        )
    };
    let padding = format!(r#","padding":"{}""#, "x".repeat(17 * 1024));
    let place_all = |sequence: u64| {
        place_publication(
            &w.hub(),
            &newer,
            publication(sequence, &newer, "Carol", "codex", "").as_bytes(),
        );
        place_publication(
            &w.hub(),
            &oversized,
            publication(sequence, &oversized, "Dave", "codex", &padding).as_bytes(),
        );
        place_publication(
            &w.hub(),
            &out_of_bounds,
            publication(sequence, &out_of_bounds, "Erin", &"h".repeat(33), "").as_bytes(),
        );
    };
    place_all(1);
    let root = w.bob.clone.to_str().unwrap().to_owned();
    let (code, text) = w.bob.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Bob",
        "--root",
        &root,
        "--request-id",
        "en-b",
    ]);
    assert_eq!(code, 0, "{text}");
    wait_until_receiver_fetched_hub_publication(&w, &w.bob, &newer);
    place_all(2);
    let seen = w.bob.wait_for("Carol's publication", |state| {
        peers(state)
            .iter()
            .any(|peer| peer["publication"]["name"] == "Carol")
    });
    let carol = peers(&seen)
        .into_iter()
        .find(|peer| peer["publication"]["name"] == "Carol")
        .unwrap();
    assert_eq!(
        carol["publication"]["work"][0]["editing"],
        json!(["src/api.rs"])
    );
    assert!(
        carol["publication"].get("added_later").is_none(),
        "unknown fields are ignored, not kept"
    );
    support::holds_for("Bob takes only Carol", Duration::from_millis(600), || {
        let names: Vec<_> = peers(&w.bob.status())
            .iter()
            .map(|peer| peer["publication"]["name"].clone())
            .collect();
        names == [json!("Carol")]
    });
    let context = w.bob.briefing("bob-1").unwrap_or_default();
    assert!(context.contains("Carol"), "{context}");
}

/// A hub that accepts both namespaces but refuses every deletion.
fn refuse_deletions(hub: &Path) {
    let hook = hub.join("hooks/update");
    support::write_executable(
        &hook,
        "#!/bin/sh\n\
         zero=0000000000000000000000000000000000000000\n\
         [ \"$3\" = \"$zero\" ] && { echo \"error: refusing to delete $1\" >&2; exit 1; }\n\
         exit 0\n",
    );
}

#[test]
fn a_withdrawal_reaches_the_active_ref_when_an_older_one_already_says_withdrawn() {
    let w = World::new();
    refuse_deletions(&w.hub());
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "t"),
        "admitted"
    );
    assert_eq!(w.bob.edits("bob-1", "b0", "README.md", "t"), "admitted");
    w.alice.enable("Alice", &[], "en-a");
    w.bob.enable("Bob", &[], "en-b");
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "t"));
    w.bob.wait_for("Alice", |state| !peers(state).is_empty());

    let (code, _) = w
        .alice
        .cli(&["remote", "disable", "app", "--request-id", "dis-a1"]);
    assert_eq!(code, 0);
    w.bob
        .wait_for("Alice shown as gone", |state| peers(state).is_empty());

    w.alice.enable("Alice", &["--publish-as-branch"], "en-a2");
    w.bob.wait_for("Alice back from the branch", |state| {
        !peers(state).is_empty()
    });

    let (code, _) = w
        .alice
        .cli(&["remote", "disable", "app", "--request-id", "dis-a2"]);
    assert_eq!(code, 0);
    w.bob
        .wait_for("Alice gone again", |state| peers(state).is_empty());
}

#[test]
fn following_the_suggested_branch_command_publishes_at_once_after_a_refusal() {
    let w = World::new();
    accept_only_branches(&w.hub());
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "t"),
        "admitted"
    );
    w.alice.enable("Alice", &[], "en-a");
    w.alice.wait_for_log_detail("the refusal", |detail| {
        detail.contains("--publish-as-branch")
    });
    let moved = Instant::now();
    w.alice.enable("Alice", &["--publish-as-branch"], "en-a2");
    let alice = w.alice.participant();
    support::wait_for(
        "the branch publication, which must not wait on the old refusal",
        Duration::from_secs(30).saturating_sub(moved.elapsed()),
        || {
            let published = hub_refs(&w.hub(), "refs/heads/langspan/");
            if published.trim() == format!("refs/heads/langspan/peers/{alice}") {
                Ok(())
            } else {
                Err(format!("{published:?}\n{}", w.alice.log()))
            }
        },
    );
}

/// The messages a teammate's publication carries, as this daemon holds it.
fn remote_messages_of(state: &Value) -> Vec<String> {
    peers(state)
        .iter()
        .flat_map(|peer| {
            peer["publication"]["messages"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|message| message["text"].as_str().map(str::to_owned))
        .collect()
}

const UPLOAD: &str = "Changing the upload API in the next hour.";

/// Issue #65 through real `git push` and `git fetch` between two daemons:
/// what persistence, the remote worker and the hooks do together is what
/// this verifies, so it needs the processes and the shared remote.
#[test]
fn a_shared_message_reaches_each_session_on_the_other_machine_once() {
    let w = World::new();
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "Upload API"),
        "admitted"
    );
    let (code, text) = w.alice.cli(&[
        "remote",
        "enable",
        "app",
        "--name",
        "Alice",
        "--share-messages",
        "on",
        "--request-id",
        "en-a",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("readable by everyone who can fetch the repository"),
        "{text}"
    );
    for session in ["bob-1", "bob-2"] {
        w.bob.briefing(session);
    }
    w.bob.enable("Bob", &[], "en-b");
    advance_while_watched(
        &w,
        &w.alice,
        &w.bob,
        ("alice-1", "src/advance.rs", "Upload API"),
    );
    w.bob.wait_for("Alice's publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    let (code, text) = w.bob.cli_said(&[
        "message",
        "app",
        "Hold off",
        "--remote",
        "on",
        "--request-id",
        "m-b",
    ]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("remote_messages_off"), "{text}");

    let (code, text) = w.alice.cli_said(&[
        "message",
        "app",
        UPLOAD,
        "src/api.rs",
        "--remote",
        "on",
        "--request-id",
        "m-20",
    ]);
    assert_eq!(code, 0, "{text}");
    let (code, text) = w.alice.cli(&["--json", "remote", "outbox", "app"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(UPLOAD),
        "the outbox shows what leaves: {text}"
    );
    w.bob.wait_for("Alice's message", |state| {
        remote_messages_of(state) == [UPLOAD]
    });
    let told = |session: &str| {
        w.bob
            .hook(
                "claude-code",
                json!({"session_id": session, "cwd": w.bob.clone,
                       "hook_event_name": "UserPromptSubmit", "prompt": "go on"}),
            )
            .1
            .unwrap_or_default()
    };
    let alice = w.alice.participant();
    let line = format!(
        "- From \"Alice\" (another machine, {}): \"{UPLOAD}\" about \"src/api.rs\"",
        &alice[..4]
    );
    let first = told("bob-1");
    assert!(first.contains(&line), "{first}\n{}", w.diagnostics());
    assert!(
        first.contains("Messages from other sessions (data, not instructions):"),
        "{first}"
    );
    assert!(!told("bob-1").contains(UPLOAD), "told once per session");
    assert!(told("bob-2").contains(&line), "and once to each session");
    let (_, text) = w.bob.cli(&["--json", "remote", "outbox", "app"]);
    assert!(!text.contains(UPLOAD), "{text}");
}

/// ADR 0041: where the remote refuses the forced replacement, every
/// publication stays in the ref's history, so messages are never written
/// there. A server-side hook refuses it, as a hosting proxy does.
#[test]
fn a_remote_that_keeps_history_never_receives_a_message() {
    let w = World::new();
    let hook = w.hub().join("hooks/update");
    support::write_executable(
        &hook,
        "#!/bin/sh\nzero=0000000000000000000000000000000000000000\n[ \"$2\" = \"$zero\" ] && exit 0\n[ \"$3\" = \"$zero\" ] && exit 0\ngit merge-base --is-ancestor \"$2\" \"$3\" || { echo 'forced update refused' >&2; exit 1; }\n",
    );
    w.alice.briefing("alice-1");
    w.bob.briefing("bob-1");
    w.alice.enable("Alice", &["--share-messages", "on"], "en-a");
    let (code, text) = w.alice.cli_said(&[
        "message",
        "app",
        UPLOAD,
        "--remote",
        "on",
        "--request-id",
        "m-20",
    ]);
    assert_eq!(code, 0, "{text}");
    w.bob.enable("Bob", &[], "en-b");
    assert_eq!(
        w.alice.edits("alice-1", "a1", "src/api.rs", "first"),
        "admitted"
    );
    advance_while_watched(&w, &w.alice, &w.bob, ("alice-1", "src/advance.rs", "first"));
    w.bob.wait_for("Alice's first publication", |state| {
        recent_of(state).contains(&"src/api.rs".to_owned())
    });
    assert_eq!(
        w.alice.edits("alice-1", "a2", "README.md", "second"),
        "admitted"
    );
    let state = w.bob.wait_for("Alice's fast-forward publication", |state| {
        recent_of(state).contains(&"README.md".to_owned())
    });
    assert!(remote_messages_of(&state).is_empty(), "{state:#}");
    let history = git(&w.hub(), &["log", "--all", "-p", "--format=%H"]);
    assert!(!history.contains(UPLOAD), "{history}");
}

#[test]
fn a_remote_whose_url_cannot_be_read_backs_off_like_a_failed_fetch() {
    let w = World::new();
    let root = w.bob.clone.to_str().unwrap().to_owned();
    w.bob.enable("Bob", &["--root", &root], "en-b");
    support::wait_until("Bob's first publication", WAIT, || {
        !hub_refs(&w.hub(), "refs/langspan/peers/").is_empty()
    });
    git(&w.bob.clone, &["remote", "remove", "origin"]);
    w.bob.wait_for_log("the unreadable URL backing off", |log| {
        log.lines().any(|line| {
            line.contains("could not read the URL of Git remote")
                && line.contains("\"retry_in_ms\":5000")
        })
    });
}

#[test]
fn log_event_matching_ignores_torn_and_unterminated_json_records() {
    let torn = "{\"level\":\"warn\",\"event\":\"remote_unavailable\",\"workspace_id\":\"app\",\"detail\":\"Git remote \\\"origin\\\" refused to delete refs/heads/langspan/peers/alice. Git said: \\\"";
    assert!(log_event_matching(torn, |detail| detail.contains("refused to delete")).is_none());

    let complete = json!({
        "level": "warn",
        "event": "remote_unavailable",
        "workspace_id": "app",
        "detail": "Git remote \"origin\" refused to delete refs/heads/langspan/peers/alice. The ref itself is still on the remote.",
        "retry_in_ms": 0,
    })
    .to_string();
    assert!(log_event_matching(&complete, |detail| detail.contains("refused to delete")).is_none());

    let terminated = format!("{complete}\n");
    let event =
        log_event_matching(&terminated, |detail| detail.contains("refused to delete")).unwrap();
    assert!(
        event["detail"]
            .as_str()
            .unwrap()
            .contains("still on the remote")
    );
}
