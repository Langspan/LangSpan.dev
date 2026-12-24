#![cfg(unix)]
//! The wider check after an interface change (issue #71, ADR 0030), through
//! the real hook executable, the real daemon, a real Git checkout of a
//! two-crate Rust workspace, the real source index and real child
//! processes. The checks are shell commands that log how they were run, so
//! that the order of runs and their arguments can be read back.

use crate::support;
use support::World;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{CheckRecord, CheckResult, Command, Outcome, State};
use serde_json::json;
use std::{
    fs,
    ops::Deref,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

const ALICE: &str = "00000000-0000-4000-8000-0000000000a1";
const BOB: &str = "00000000-0000-4000-8000-0000000000b2";
const WAIT: Duration = Duration::from_secs(40);
/// Ten scans at the daemon's `LANGSPAN_TEST_SCAN_EVERY_MS` of 200 ms, and
/// four urgent rescans: what a check that should not start is watched for.
const SCAN_ROUNDS: Duration = Duration::from_secs(2);

const LIB: &str = "core/src/lib.rs";
const MAIN: &str = "cli/src/main.rs";
const BEFORE: &str = "pub fn parse_upload(a: u32, b: u32) -> u32 {\n    a + b\n}\n";
const FILES: &[(&str, &str)] = &[
    ("Cargo.toml", "[workspace]\nmembers = [\"core\", \"cli\"]\n"),
    (
        "core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    ),
    (LIB, BEFORE),
    (
        "cli/Cargo.toml",
        "[package]\nname = \"cli\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ncore = { path = \"../core\" }\n",
    ),
    (
        MAIN,
        "fn main() {\n    println!(\"{}\", core::parse_upload(1, 2));\n}\n",
    ),
];
/// The Rust files of `FILES`: what the index covers.
const INDEXABLE: usize = 2;

/// Logs `fast` and its argument count, passes.
const FAST: &str = r#"echo "fast $#" >> "$0"; exit 0"#;
/// Logs `all` and its argument count, fails as `cargo test` does.
const ALL_FAILS: &str = r#"echo "all $#" >> "$0"; echo "error[E0061]: this function takes 1 argument but 2 arguments were supplied"; exit 101"#;

struct Fixture(World);

impl Deref for Fixture {
    type Target = World;
    fn deref(&self) -> &World {
        &self.0
    }
}

impl Fixture {
    /// The workspace committed, a daemon with a short debounce, `alice`
    /// registered and `bob` working on the file that calls `parse_upload`,
    /// and the index current at that content.
    fn new() -> Self {
        let world = World::files("ls-wider", FILES).committed();
        support::private_dir(&world.state_dir());
        let config = world.state_dir().join("config.json");
        let config_json = json!({"auto_check_debounce_ms": 100, "owner_grants": true});
        fs::write(&config, config_json.to_string()).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        let fixture = Self(world.started(&[("LANGSPAN_TEST_SCAN_EVERY_MS", "200")]));
        for session in [ALICE, BOB] {
            let start = fixture.hook(
                "claude-code",
                json!({"session_id": session, "cwd": fixture.work(), "hook_event_name": "SessionStart",
                       "source": "startup", "transcript_path": "/dev/null"}),
            );
            assert!(!start.coverage.is_empty(), "{}", start.detail);
        }
        fixture.claude_writes(
            BOB,
            "bob-1",
            MAIN,
            "// The command line.\nfn main() {\n    println!(\"{}\", core::parse_upload(1, 2));\n}\n",
        );
        fixture.wait_for_index();
        fixture
    }
    fn log(&self) -> PathBuf {
        self.base.join("runs.log")
    }
    fn log_lines(&self) -> Vec<String> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
    fn state(&self) -> State {
        match client::call(&self.state_dir(), &Request::new("read", Command::Status))
            .unwrap()
            .outcome
        {
            Outcome::Status { state, .. } => state,
            other => panic!("{other:?}"),
        }
    }
    /// The workspace's check records, oldest first.
    fn checks(&self) -> Vec<CheckRecord> {
        let mut checks = self
            .state()
            .checks()
            .get("work")
            .cloned()
            .unwrap_or_default();
        checks.reverse();
        checks
    }
    fn wait_for_checks(&self, count: usize) -> Vec<CheckRecord> {
        let deadline = Instant::now() + WAIT;
        loop {
            let checks = self.checks();
            if checks.len() >= count {
                return checks;
            }
            assert!(
                Instant::now() < deadline,
                "{} of {count} checks recorded; runs: {:?}",
                checks.len(),
                self.log_lines()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn wait_for_log(&self, lines: usize) {
        let deadline = Instant::now() + WAIT;
        while self.log_lines().len() < lines {
            assert!(Instant::now() < deadline, "runs: {:?}", self.log_lines());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn tree(&self) -> String {
        langspan::checks::integrate::working_tree(
            &self.work(),
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap()
        .1
    }
    /// `fast` after every batch of writes, and `wide` when they changed an
    /// interface other files mention.
    fn enable(&self, fast: &str, wide: &str) {
        let log = self.log();
        let log = log.to_str().unwrap();
        let (code, stdout, stderr) = self.cli(&[
            "check",
            "auto",
            "work",
            "--name",
            "fast",
            "--",
            "sh",
            "-c",
            fast,
            log,
            "--on-interface-change",
            "all",
            "--timeout-s",
            "60",
            "--",
            "sh",
            "-c",
            wide,
            log,
        ]);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(stdout.contains("Automatic check fast is on"), "{stdout}");
        assert!(stdout.contains("all"), "{stdout}");
    }
    /// Until the index holds every Rust file at its current content.
    fn wait_for_index(&self) {
        self.0.wait_for_index("parse_upload", INDEXABLE);
    }
    /// Alice writes `path`, then the batch that ends with it.
    fn write_batch(&self, call: &str, path: &str, content: &str) {
        self.claude_writes(ALICE, call, path, content);
        let file = self.work().join(path);
        let response = format!("File created successfully at: {}", file.display());
        let input = json!({"file_path": file, "content": content});
        let batch = self.hook(
            "claude-code",
            json!({"session_id": ALICE, "cwd": self.work(), "hook_event_name": "PostToolBatch",
                   "prompt_id": "p0", "permission_mode": "acceptEdits",
                   "tool_calls": [{"tool_name": "Write", "tool_input": input, "tool_use_id": call,
                                   "tool_response": response}]}),
        );
        assert!(batch.coverage.starts_with("batch_"), "{}", batch.detail);
    }
    fn prompt(&self, session: &str, id: &str) -> Option<String> {
        self.hook(
            "claude-code",
            json!({"session_id": session, "cwd": self.work(), "hook_event_name": "UserPromptSubmit",
                   "prompt": "carry on", "prompt_id": id, "permission_mode": "default"}),
        )
        .context()
    }
    /// Every briefing `session` is given over a few prompts, joined.
    fn briefings(&self, session: &str) -> String {
        (0..4)
            .filter_map(|n| self.prompt(session, &format!("{session}-p{n}")))
            .collect::<Vec<_>>()
            .join("\n---\n")
    }
    /// The interface notice for `parse_upload` that the index reported.
    fn wait_for_notice(&self) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (_, events, _) = self.cli(&["events", "--limit", "1000", "--json"]);
            if events.contains("interface_changed") && events.contains("\"name\":\"parse_upload\"")
            {
                return;
            }
            assert!(Instant::now() < deadline, "no interface notice");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The checks stop before the coordinator that runs them does.
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.cli(&["check", "auto", "work", "--off"]);
    }
}

#[test]
fn a_body_only_change_runs_only_the_regular_check() {
    let f = Fixture::new();
    f.enable(FAST, ALL_FAILS);
    f.write_batch(
        "a-1",
        LIB,
        "pub fn parse_upload(a: u32, b: u32) -> u32 {\n    a * b\n}\n",
    );
    let checks = f.wait_for_checks(1);
    assert_eq!(checks[0].name, "fast");
    f.wait_for_index();
    support::holds_for("only the regular check ran", SCAN_ROUNDS, || {
        f.log_lines() == ["fast 0"]
    });
    assert_eq!(f.checks().len(), 1);
    let context = f.briefings(ALICE);
    assert!(context.contains("fast passed"), "{context}");
    assert!(!context.contains("Interface change"), "{context}");
}

#[test]
fn a_signature_change_runs_the_whole_wider_command_after_the_regular_one_and_grades_it() {
    let f = Fixture::new();
    f.enable(FAST, ALL_FAILS);
    f.write_batch(
        "a-1",
        LIB,
        "pub fn parse_upload(a: u32) -> u32 {\n    a\n}\n",
    );
    let tree = f.tree();
    let checks = f.wait_for_checks(2);
    assert_eq!(checks.len(), 2, "{checks:?}");
    let (fast, all) = (&checks[0], &checks[1]);
    assert_eq!(fast.name, "fast");
    assert_eq!(fast.result, CheckResult::Passed {});
    assert_eq!(all.name, "all");
    assert_eq!(all.result, CheckResult::Failed { exit_code: 101 });
    assert_eq!(fast.tree_oid, tree);
    assert_eq!(all.tree_oid, tree, "the wider check ran on the same tree");
    assert_eq!(f.log_lines(), ["fast 0", "all 0"]);
    let (_, events, _) = f.cli(&["events", "--limit", "1000", "--json"]);
    assert!(events.contains("\"interface_grade\":\"broke\""), "{events}");

    let alice = f.briefings(ALICE);
    assert!(
        alice.contains(&format!(
            r#"Interface change to parse_upload in {LIB}: "pub fn parse_upload(a: u32, b: u32) -> u32" -> "pub fn parse_upload(a: u32) -> u32""#
        )),
        "{alice}"
    );
    assert!(
        alice.contains("the wider check all failed (exit 101)"),
        "{alice}"
    );
    assert!(alice.contains(MAIN), "{alice}");
    assert!(
        alice.contains("a name lookup, not resolved uses"),
        "{alice}"
    );
    assert!(alice.contains("fast passed"), "{alice}");
    let bob = f.briefings(BOB);
    assert!(
        bob.contains("the wider check all failed (exit 101)"),
        "{bob}"
    );
    assert!(bob.contains(MAIN), "{bob}");
    support::holds_for("nothing more ran", SCAN_ROUNDS, || {
        f.log_lines() == ["fast 0", "all 0"]
    });
}

#[test]
fn a_passing_wider_check_grades_the_change_kept() {
    let f = Fixture::new();
    f.enable(FAST, r#"echo "all $#" >> "$0"; exit 0"#);
    f.write_batch(
        "a-1",
        LIB,
        "pub fn parse_upload(a: u32) -> u32 {\n    a\n}\n",
    );
    let checks = f.wait_for_checks(2);
    assert_eq!(checks[1].result, CheckResult::Passed {});
    let (_, events, _) = f.cli(&["events", "--limit", "1000", "--json"]);
    assert!(events.contains("\"interface_grade\":\"kept\""), "{events}");
    let alice = f.briefings(ALICE);
    assert!(alice.contains("the wider check all passed"), "{alice}");
}

#[test]
fn a_write_during_the_wider_run_cancels_it_and_restarts_both_on_the_new_tree() {
    let f = Fixture::new();
    f.enable(
        FAST,
        r#"echo "all start" >> "$0"; sleep 4; echo "all end" >> "$0"; exit 0"#,
    );
    f.write_batch(
        "a-1",
        LIB,
        "pub fn parse_upload(a: u32) -> u32 {\n    a\n}\n",
    );
    f.wait_for_notice();
    f.wait_for_log(2);
    assert_eq!(f.log_lines(), ["fast 0", "all start"]);
    f.write_batch("a-2", "notes.txt", "a note\n");
    let tree = f.tree();
    let checks = f.wait_for_checks(3);
    assert_eq!(
        f.log_lines(),
        ["fast 0", "all start", "fast 0", "all start", "all end"]
    );
    let names: Vec<_> = checks.iter().map(|check| check.name.as_str()).collect();
    assert_eq!(
        names,
        ["fast", "fast", "all"],
        "the stopped run recorded nothing"
    );
    assert_eq!(checks[1].tree_oid, tree);
    assert_eq!(checks[2].tree_oid, tree, "the wider check of the new tree");
    assert_eq!(checks[2].result, CheckResult::Passed {});
}

#[test]
fn the_wider_command_is_shown_and_refused_with_a_secret_or_without_a_command() {
    let f = Fixture::new();
    f.enable(FAST, ALL_FAILS);
    let (code, shown, _) = f.cli(&["check", "auto", "work"]);
    assert_eq!(code, 0);
    assert!(shown.contains("Automatic check fast is on"), "{shown}");
    assert!(shown.contains("On an interface change: all"), "{shown}");
    let (code, _, stderr) = f.cli(&[
        "check",
        "auto",
        "work",
        "--name",
        "fast",
        "--",
        "true",
        "--on-interface-change",
        "all",
        "--",
        "deploy",
        "--token",
        "abc123",
    ]);
    assert_ne!(code, 0);
    assert!(stderr.contains("secret"), "{stderr}");
    let (code, _, stderr) = f.cli(&[
        "check",
        "auto",
        "work",
        "--name",
        "fast",
        "--",
        "true",
        "--on-interface-change",
        "all",
    ]);
    assert_ne!(code, 0);
    assert!(stderr.contains("--on-interface-change"), "{stderr}");
    let (code, _, stderr) = f.cli(&[
        "check",
        "auto",
        "work",
        "--name",
        "fast",
        "--",
        "true",
        "--on-interface-change",
        "fast",
        "--",
        "true",
    ]);
    assert_ne!(code, 0);
    assert!(stderr.contains("name"), "{stderr}");
}
