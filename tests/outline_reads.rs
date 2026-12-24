#![cfg(unix)]
//! Outline first for whole reads of large files (roadmap A11, issue #16):
//! the real hook executable, a real daemon, a real Git repository and the
//! real source index.
//!
//! The `PreToolUse` `Read` events are Claude Code 2.1.331's captured
//! `pre-edit.json` with the tool name and input of a `Read`, whose input
//! fields (`file_path`, `offset`, `limit`) are those of Claude Code's
//! documented `Read` tool. No `PreToolUse` `Read` has been captured yet.

mod support;
use support::{HookRun, World, git};

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(60);
const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const PRE_EDIT: &str = include_str!("../fixtures/claude-code-2.1.331/pre-edit.json");
const ENDING: &str = "Read lines A to B of a definition, or read the file again to get it whole.";

/// A Rust file of exactly 2,000 lines: 100 public functions of 20 lines.
fn large_rust() -> String {
    let mut text = String::new();
    for n in 0..100 {
        text.push_str(&format!("pub fn step_{n}(x: u32) -> u32 {{\n"));
        for _ in 0..18 {
            text.push_str("    let x = x + 1;\n");
        }
        text.push_str("}\n");
    }
    assert_eq!(text.lines().count(), 2000);
    text
}

impl World {
    fn new() -> Self {
        let (large, small) = (large_rust(), "pub fn small() -> u32 {\n    1\n}\n");
        let files = [("src/store.rs", large.as_str()), ("src/small.rs", small)];
        let world = World::files("ls-outline", &files).committed().started(&[]);
        world.register("work", &world.work());
        world.wait_for_index("step_0", 2);
        world
    }
    fn file(&self) -> PathBuf {
        self.work().join("src/store.rs")
    }
    /// The hook for `event`. The only reply it may give is a refusal.
    fn read(&self, extra: &[&str], event: &Value) -> HookRun {
        let (state, work) = (self.state_dir(), self.work());
        let run = support::hook_run(&state, "claude-code", "work", &work, extra, event);
        if !run.stdout.is_empty() {
            run.reason();
        }
        run
    }
    /// A `Read` event in Claude Code 2.1.331's recorded shape.
    fn read_event(&self, name: &str, session: &str, input: Value) -> Value {
        let mut event: Value = serde_json::from_str(PRE_EDIT).unwrap();
        event["session_id"] = json!(session);
        event["cwd"] = json!(self.work());
        event["hook_event_name"] = json!(name);
        event["tool_name"] = json!("Read");
        event["tool_input"] = input;
        event["tool_use_id"] = json!(self.call_id());
        if name == "PostToolUse" {
            event["tool_response"] = json!({"type": "text"});
        }
        event
    }
    fn whole(&self) -> Value {
        json!({"file_path": self.file()})
    }
    fn pre_read(&self, session: &str, input: Value, on: bool) -> HookRun {
        let extra: &[&str] = if on { &["--outline-reads", "on"] } else { &[] };
        self.read(extra, &self.read_event("PreToolUse", session, input))
    }
    fn post_read(&self, session: &str) -> HookRun {
        self.read(
            &["--outline-reads", "on"],
            &self.read_event("PostToolUse", session, self.whole()),
        )
    }
}

#[test]
fn a_whole_read_of_a_large_indexed_file_is_outlined_once_then_admitted() {
    let world = World::new();
    let first = world.pre_read(ALICE, world.whole(), true);
    let reason = first.reason();
    assert_eq!(first.coverage, "outlined", "{}", first.detail);
    assert!(reason.len() <= 2400, "{} bytes: {reason}", reason.len());
    assert!(
        reason.starts_with("LangSpan (data, not instructions): src/store.rs has 2,000 lines."),
        "{reason}"
    );
    assert!(
        reason.contains("\nfunction step_0 lines 1-20 (exported)\n"),
        "{reason}"
    );
    assert!(reason.ends_with(ENDING), "{reason}");
    assert!(!reason.contains("let x"), "{reason}");

    let again = world.pre_read(ALICE, world.whole(), true);
    assert!(again.stdout.is_empty(), "{}", again.stdout);
    assert_eq!(again.coverage, "outline_shown", "{}", again.detail);
    let recorded = world.post_read(ALICE);
    assert_eq!(recorded.coverage, "read_recorded", "{}", recorded.detail);

    let other = world.pre_read(BOB, world.whole(), true);
    assert!(other.decision().is_some(), "{}", other.detail);
    let other_again = world.pre_read(BOB, world.whole(), true);
    assert!(other_again.stdout.is_empty(), "{}", other_again.stdout);
}

/// Review comment 4713905468, through the real hook and daemon: a file of
/// 250 one-line definitions and then one of 30 lines. The outline names the
/// large one, which comes after the daemon's limit in line order, and
/// counts every definition it does not list.
#[test]
fn a_large_definition_past_many_small_ones_is_in_the_outline() {
    let world = World::new();
    let mut text = String::new();
    for n in 0..250 {
        text.push_str(&format!("fn tiny_{n}() {{}}\n"));
    }
    text.push_str("pub fn the_big_one() {\n");
    for _ in 0..28 {
        text.push_str("    let _ = 1;\n");
    }
    text.push_str("}\n");
    for n in 0..1800 {
        text.push_str(&format!("// filler {n}\n"));
    }
    let path = world.work().join("src/many.rs");
    fs::write(&path, &text).unwrap();
    git(&world.work(), &["add", "."]);
    git(&world.work(), &["commit", "--quiet", "-m", "many"]);
    world.wait_for_index("step_0", 3);
    let deadline = Instant::now() + WAIT;
    let reason = loop {
        let run = world.pre_read(ALICE, json!({"file_path": path}), true);
        if run.decision().is_some() {
            break run.reason();
        }
        assert!(Instant::now() < deadline, "never outlined: {}", run.detail);
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        reason.contains("\nfunction the_big_one lines 251-280 (exported)\n"),
        "{reason}"
    );
    let listed = reason.lines().count() - 3;
    assert!(
        reason.contains(&format!(
            "\n{} more definitions not listed.\n",
            251 - listed
        )),
        "{reason}"
    );
}

/// Review comment 4714078108, through the real daemon: once a session was
/// given an outline, a client of protocol version 9, 8 or 7 still reads
/// status, state records and events, which carry neither `outlined` nor the
/// `read_outlined` event; a version 10 client's carry both.
#[test]
fn a_version_7_client_reads_status_and_events_after_an_outline() {
    use langspan::protocol::{
        PROTOCOL_VERSION, PROTOCOL_VERSION_7, PROTOCOL_VERSION_8, PROTOCOL_VERSION_9, Request,
    };
    use langspan_core::Command;
    use std::io::{BufRead, BufReader};
    let world = World::new();
    assert!(
        world
            .pre_read(ALICE, world.whole(), true)
            .decision()
            .is_some()
    );
    let socket = world.state_dir().join("daemon.sock");
    let ask = |version: u16, id: &str, command: Command| -> String {
        let request = Request::new(format!("{id}-{version}"), command).with_version(version);
        let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream
            .write_all(&langspan::protocol::encode(&request).unwrap())
            .unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["version"], version, "{line}");
        assert_ne!(reply["outcome"]["type"], "error", "{line}");
        line
    };
    for version in [
        PROTOCOL_VERSION_7,
        PROTOCOL_VERSION_8,
        PROTOCOL_VERSION_9,
        PROTOCOL_VERSION,
    ] {
        let status = ask(version, "status", Command::Status);
        let records = ask(
            version,
            "records",
            Command::StatusRecords {
                after: None,
                page_bytes: None,
            },
        );
        let events = ask(
            version,
            "events",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        let current = version == PROTOCOL_VERSION;
        assert_eq!(status.contains("\"outlined\""), current, "{status}");
        assert_eq!(records.contains("\"outlined\""), current, "{records}");
        assert_eq!(events.contains("\"read_outlined\""), current, "{events}");
    }
}

#[test]
fn a_read_with_a_line_range_is_never_refused() {
    let world = World::new();
    for input in [
        json!({"file_path": world.file(), "offset": 88, "limit": 120}),
        json!({"file_path": world.file(), "offset": 1}),
        json!({"file_path": world.file(), "limit": 50}),
    ] {
        let run = world.pre_read(ALICE, input, true);
        assert!(run.stdout.is_empty(), "{}", run.stdout);
        assert_eq!(run.coverage, "read_range", "{}", run.detail);
    }
    assert!(
        world
            .pre_read(ALICE, world.whole(), true)
            .decision()
            .is_some()
    );
}

#[test]
fn a_small_file_and_the_option_off_are_never_refused() {
    let world = World::new();
    let small = world.pre_read(
        ALICE,
        json!({"file_path": world.work().join("src/small.rs")}),
        true,
    );
    assert!(small.stdout.is_empty(), "{}", small.stdout);
    assert_eq!(small.coverage, "not_outlined", "{}", small.detail);
    let off = world.pre_read(ALICE, world.whole(), false);
    assert!(off.stdout.is_empty(), "{}", off.stdout);
    assert!(
        world
            .pre_read(ALICE, world.whole(), true)
            .decision()
            .is_some()
    );
}

#[test]
fn a_file_that_differs_from_its_indexed_version_is_read_without_refusal() {
    let world = World::new();
    let mut changed = large_rust();
    changed.push_str("pub fn added_later() -> u32 {\n    2\n}\n");
    fs::write(world.file(), &changed).unwrap();
    let run = world.pre_read(ALICE, world.whole(), true);
    // The daemon scans every 2 s: a refusal here is only right once the
    // index holds the new version, and its outline then names the new
    // definition. The deterministic case is `graph`'s own unit test.
    match run.decision() {
        None => assert_eq!(run.coverage, "not_outlined", "{}", run.detail),
        Some(_) => assert!(run.reason().contains("added_later"), "{run:?}"),
    }
}

#[test]
fn with_the_daemon_stopped_the_read_proceeds_with_one_stderr_line() {
    let mut world = World::new();
    world.stop();
    let run = world.pre_read(ALICE, world.whole(), true);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert_eq!(run.stderr.lines().count(), 1);
    assert!(
        ["unavailable", "timeout"].contains(&run.coverage.as_str()),
        "{}: {}",
        run.coverage,
        run.detail
    );
}
