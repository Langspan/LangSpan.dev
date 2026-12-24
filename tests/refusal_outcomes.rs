#![cfg(unix)]
//! What a session did after a refusal (roadmap H9), through the real hook
//! executable, a real daemon and real SQLite, with the files really changing
//! on disk. Hook input is constructed in the shapes the recorded Claude Code
//! and Codex events use; this does not stand in for a run of the real hosts.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

mod support;
use support::World;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

impl World {
    /// A coordinator started with `env`, for the test-only overrides.
    fn new(env: &[(&str, &str)]) -> Self {
        World::files("ls-outcome", &[("a.txt", "hello\n"), ("b.txt", "hello\n")]).started(env)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.work().join(name)
    }
    /// One hook run: its diagnostic's `coverage`.
    fn sends(&self, vendor: &str, event: Value) -> String {
        self.hook(vendor, event).coverage
    }
    /// Alice's Claude Code `Write` of `file` with `content`, as tool call `call`.
    fn alice_hook(&self, phase: &str, call: &str, file: &str, content: &str) -> String {
        let input = json!({"file_path": self.file(file), "content": content});
        self.sends(
            "claude-code",
            self.tool_event(ALICE, phase, call, "Write", input),
        )
    }
    /// A whole Claude Code write: admitted, written to disk, reported.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn alice_writes(&self, call: &str, file: &str, content: &str) -> String {
        if self.file(file).is_file() {
            self.alice_reads(file);
        }
        let pre = self.alice_hook("PreToolUse", call, file, content);
        if pre == "admitted" {
            fs::write(self.file(file), content).unwrap();
            self.alice_hook("PostToolUse", call, file, content);
        }
        pre
    }
    fn alice_reads(&self, file: &str) {
        self.claude_reads(ALICE, &self.call_id(), file);
    }
    fn claude_prompt(&self) {
        self.claude_prompts(ALICE, "carry on");
    }
    fn claude_ends(&self) {
        self.sends(
            "claude-code",
            json!({"session_id": ALICE, "cwd": self.work(),
                   "hook_event_name": "SessionEnd", "reason": "prompt_input_exit"}),
        );
    }
    fn codex_patch(&self, session: &str, phase: &str, call: &str, to: &str) -> String {
        let mut event = json!({
            "session_id": session, "turn_id": "turn", "cwd": self.work(),
            "hook_event_name": phase, "tool_name": "apply_patch", "tool_use_id": call,
            "tool_input": {"command": format!(
                "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+{to}\n*** End Patch")},
        });
        if phase == "PostToolUse" {
            event["tool_response"] = json!("Success. Updated the following files:\nM a.txt\n");
        }
        self.sends("codex", event)
    }
    /// A whole Codex patch of `a.txt`: admitted, written to disk, reported.
    fn codex_writes(&self, session: &str, call: &str, to: &str) -> String {
        let pre = self.codex_patch(session, "PreToolUse", call, to);
        if pre == "admitted" {
            fs::write(self.file("a.txt"), format!("{to}\n")).unwrap();
            assert_eq!(
                self.codex_patch(session, "PostToolUse", call, to),
                "observed"
            );
        }
        pre
    }
    /// The coordination report's counts for `session` (a host-prefixed ID).
    fn counts(&self, session: &str) -> Value {
        let report = self.json(&["report", "work"]);
        let mut rows = report["report"]["sessions"].as_array().unwrap().iter();
        let row = rows.find(|row| row["session_id"] == session);
        row.unwrap_or_else(|| panic!("no row for {session}: {report}"))["counts"].clone()
    }
}

fn alice() -> String {
    format!("claude-code.{ALICE}")
}

fn outcomes(counts: &Value) -> &Value {
    &counts["refusal_outcomes"]
}

/// Alice reads `a.txt`, Bob changes it, and Alice's write is refused stale.
fn stale_refusal(f: &World) {
    f.alice_reads("a.txt");
    assert_eq!(f.codex_writes(BOB, "bob-1", "hi"), "admitted");
    assert_eq!(
        f.alice_hook("PreToolUse", "a-1", "a.txt", "mine\n"),
        "denied_stale"
    );
}

/// Bob (Codex) holds `a.txt`, and Alice's write of it is refused.
fn conflict_refusal(f: &World, call: &str, content: &str) {
    assert_eq!(f.alice_hook("PreToolUse", call, "a.txt", content), "denied");
}

#[test]
fn a_stale_refusal_followed_by_a_read_and_an_edit_is_adapted() {
    let f = World::new(&[]);
    stale_refusal(&f);
    assert_eq!(
        outcomes(&f.counts(&alice())),
        &json!({"pending": 1}),
        "nothing has settled it yet"
    );
    f.alice_reads("a.txt");
    assert_eq!(f.alice_writes("a-2", "a.txt", "mine, on hi\n"), "admitted");
    let counts = f.counts(&alice());
    assert_eq!(outcomes(&counts), &json!({"adapted": 1}), "{counts:#}");
    assert_eq!(counts["refusals"], json!({"stale_base": 1}));
    let (code, text, _) = f.cli(&["report", "work"]);
    assert_eq!(code, 0);
    assert!(
        text.contains("Refusal outcomes: claude-code 1 adapted"),
        "{text}"
    );
}

#[test]
fn a_refusal_followed_by_the_identical_retry_is_retried_unchanged() {
    let f = World::new(&[]);
    stale_refusal(&f);
    assert_eq!(
        f.alice_hook("PreToolUse", "a-2", "a.txt", "mine\n"),
        "admitted"
    );
    fs::write(f.file("a.txt"), "mine\n").unwrap();
    f.alice_hook("PostToolUse", "a-2", "a.txt", "mine\n");
    let counts = f.counts(&alice());
    assert_eq!(
        outcomes(&counts),
        &json!({"retried_unchanged": 1}),
        "{counts:#}"
    );
}

#[test]
fn a_conflict_refusal_then_the_holders_completion_then_a_write_is_waited() {
    let f = World::new(&[]);
    assert_eq!(f.codex_patch(BOB, "PreToolUse", "bob-1", "hi"), "admitted");
    conflict_refusal(&f, "a-1", "mine\n");
    fs::write(f.file("a.txt"), "hi\n").unwrap();
    assert_eq!(f.codex_patch(BOB, "PostToolUse", "bob-1", "hi"), "observed");
    f.alice_reads("a.txt");
    assert_eq!(f.alice_writes("a-2", "a.txt", "mine, on hi\n"), "admitted");
    let counts = f.counts(&alice());
    assert_eq!(outcomes(&counts), &json!({"waited": 1}), "{counts:#}");
}

#[test]
fn no_write_within_the_window_settles_abandoned() {
    let window = Duration::from_millis(3000);
    let f = World::new(&[(
        "LANGSPAN_TEST_REFUSAL_WINDOW_MS",
        &window.as_millis().to_string(),
    )]);
    let refused = Instant::now();
    stale_refusal(&f);
    // A write of another file settles nothing: the refusal is still
    // pending, or, on a machine slow enough that the window has passed
    // since the refusal, abandoned, never adapted or waited.
    assert_eq!(f.alice_writes("b-1", "b.txt", "other\n"), "admitted");
    let seen = f.counts(&alice());
    if refused.elapsed() < window {
        assert_eq!(outcomes(&seen), &json!({"pending": 1}));
    } else {
        let settled = [json!({"pending": 1}), json!({"abandoned": 1})];
        assert!(settled.contains(outcomes(&seen)), "{seen:#}");
    }
    support::wait_for(
        "the refusal to settle abandoned",
        Duration::from_secs(30),
        || {
            let counts = f.counts(&alice());
            let seen = outcomes(&counts);
            if seen == &json!({"abandoned": 1}) {
                Ok(())
            } else {
                Err(seen.to_string())
            }
        },
    );
    f.claude_prompt();
    assert_eq!(f.alice_writes("a-2", "a.txt", "mine\n"), "admitted");
    assert_eq!(outcomes(&f.counts(&alice())), &json!({"abandoned": 1}));
}

#[test]
fn ending_the_session_settles_abandoned_at_once() {
    let f = World::new(&[]);
    stale_refusal(&f);
    f.claude_ends();
    let counts = f.counts(&alice());
    assert_eq!(outcomes(&counts), &json!({"abandoned": 1}), "{counts:#}");
}

#[test]
fn three_refusals_of_one_session_and_path_set_are_one_outcome_settled_once() {
    let f = World::new(&[]);
    assert_eq!(f.codex_patch(BOB, "PreToolUse", "bob-1", "hi"), "admitted");
    conflict_refusal(&f, "a-1", "one\n");
    conflict_refusal(&f, "a-2", "two\n");
    conflict_refusal(&f, "a-3", "three\n");
    assert_eq!(outcomes(&f.counts(&alice())), &json!({"pending": 1}));
    fs::write(f.file("a.txt"), "hi\n").unwrap();
    assert_eq!(f.codex_patch(BOB, "PostToolUse", "bob-1", "hi"), "observed");
    assert_eq!(f.alice_writes("a-4", "a.txt", "one\n"), "admitted");
    let counts = f.counts(&alice());
    assert_eq!(counts["refusals"], json!({"conflict": 3}), "{counts:#}");
    assert_eq!(outcomes(&counts), &json!({"waited": 1}), "{counts:#}");
    assert_eq!(f.alice_writes("a-5", "a.txt", "four\n"), "admitted");
    f.claude_ends();
    assert_eq!(outcomes(&f.counts(&alice())), &json!({"waited": 1}));
}

#[test]
fn a_codex_identical_retry_is_unknown_read_and_a_changed_one_adapted() {
    let f = World::new(&[]);
    let bob = format!("codex.{BOB}");
    assert_eq!(f.codex_writes(BOB, "bob-1", "hi"), "admitted");
    f.alice_reads("a.txt");
    assert_eq!(f.alice_writes("a-1", "a.txt", "hello\n"), "admitted");
    assert_eq!(
        f.codex_patch(BOB, "PreToolUse", "bob-2", "yo"),
        "denied_stale"
    );
    assert_eq!(f.codex_writes(BOB, "bob-3", "yo"), "admitted");
    assert_eq!(outcomes(&f.counts(&bob)), &json!({"unknown_read": 1}));

    f.alice_reads("a.txt");
    assert_eq!(f.alice_writes("a-2", "a.txt", "hello\n"), "admitted");
    assert_eq!(
        f.codex_patch(BOB, "PreToolUse", "bob-4", "hey"),
        "denied_stale"
    );
    assert_eq!(f.codex_writes(BOB, "bob-5", "hey there"), "admitted");
    assert_eq!(
        outcomes(&f.counts(&bob)),
        &json!({"adapted": 1, "unknown_read": 1})
    );
}

impl World {
    /// One request written to the daemon's socket as it is, as a client of
    /// any build would send it.
    fn raw(&self, request: &Value) -> Value {
        use std::io::{BufRead, BufReader};
        let mut stream =
            std::os::unix::net::UnixStream::connect(self.state_dir().join("daemon.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        writeln!(stream, "{request}").unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    /// The report of `work`, asked for in protocol `version`.
    fn report_in(&self, version: u16) -> Value {
        self.raw(&json!({
            "version": version, "request_id": format!("report-{version}"),
            "command": {"op": "report", "workspace_id": "work", "from_ms": 0},
        }))
    }
}

/// The fields of a report's counts before protocol version 5: a client of
/// version 3 or 4 reads them with `deny_unknown_fields`.
const COUNTS_BEFORE_5: [&str; 10] = [
    "edits_admitted",
    "edits_base_unknown",
    "shell_writes_after",
    "reads_reported",
    "intents_set",
    "intents_ended",
    "intents_left_open",
    "refusals",
    "retried_unchanged",
    "briefings_delivered",
];

/// Every `counts` object of a report answer: each session's and each host's.
fn every_counts(reply: &Value) -> Vec<&Value> {
    let report = &reply["outcome"]["report"];
    ["sessions", "hosts"]
        .iter()
        .flat_map(|list| report[*list].as_array().unwrap())
        .map(|row| &row["counts"])
        .collect()
}

/// Review comment 4711096877: a CLI or MCP adapter of an earlier build reads
/// a report's counts with `deny_unknown_fields`, so an answer carrying
/// `refusal_outcomes` would fail to read as a whole. Protocol version 5 adds
/// the field; clients of versions 4 and 3 get the report without it, in
/// their own version, with every other figure the same.
#[test]
fn clients_of_protocol_4_and_3_get_reports_without_refusal_outcomes() {
    let f = World::new(&[]);
    stale_refusal(&f);
    for version in [
        langspan::protocol::PROTOCOL_VERSION,
        langspan::protocol::PROTOCOL_VERSION_9,
        langspan::protocol::PROTOCOL_VERSION_8,
        langspan::protocol::PROTOCOL_VERSION_7,
        langspan::protocol::PROTOCOL_VERSION_6,
        langspan::protocol::PROTOCOL_VERSION_5,
    ] {
        let reply = f.report_in(version);
        assert_eq!(reply["version"], version, "{reply:#}");
        assert!(
            every_counts(&reply)
                .iter()
                .any(|counts| counts["refusal_outcomes"] == json!({"pending": 1})),
            "{reply:#}"
        );
    }
    let current = f.report_in(langspan::protocol::PROTOCOL_VERSION);
    let with = every_counts(&current);
    for version in [4, 3] {
        let reply = f.report_in(version);
        assert_eq!(reply["version"], version, "{reply:#}");
        assert_eq!(reply["outcome"]["type"], "report", "{reply:#}");
        let counts = every_counts(&reply);
        assert_eq!(counts.len(), with.len(), "{reply:#}");
        for (old, new) in counts.iter().zip(&with) {
            let keys: Vec<&str> = old
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, COUNTS_BEFORE_5, "version {version}: {reply:#}");
            let mut stripped = (*new).clone();
            stripped.as_object_mut().unwrap().remove("refusal_outcomes");
            assert_eq!(*old, &stripped, "version {version}");
        }
    }
}
