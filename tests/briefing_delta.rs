#![cfg(unix)]
//! A session's briefings after its first carry only what changed since it was
//! last told (issue #222), through real hook processes, a real daemon and a
//! real Git repository: no repeats while peers keep to the same work, a
//! peer's change named alone, a hold repeated when the session acts on the
//! held file again, the full view on request, and the context each turn adds
//! measured in `langspan status` and held to its budget.

use langspan::{
    ipc::client,
    protocol::{PROTOCOL_VERSION, Request},
};
use langspan_core::{Command, Outcome};
mod support;
use support::{HookRun, World};

use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
/// How the briefing labels each session: its host and the first eight
/// characters of its ID, which the three share; the rest tells them apart.
const BOB_LINE: &str = "codex session 00000000";
const CAROL_LINE: &str = "claude-code session 00000000";

impl World {
    fn new() -> Self {
        let files = [
            "a.txt", "b.txt", "d.txt", "e.txt", "f0.txt", "f1.txt", "f2.txt", "src/c.rs",
        ];
        World::files("ls-delta", &files.map(|file| (file, "hello\n")))
            .committed()
            .started(&[])
    }
    /// The peer's branch is part of what a briefing says: learn it before the
    /// first briefing, so that a scan finishing mid-test is not news.
    fn wait_for_repository(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.state().workspace_git().is_empty() {
            assert!(Instant::now() < deadline, "the repository was not observed");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn start_session(&self, session: &str) -> HookRun {
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": "SessionStart", "source": "startup",
        });
        self.hook("claude-code", event)
    }
    /// A Codex `apply_patch` of `file`, admitted and left open: Bob holds it.
    fn codex_hold(&self, session: &str, call: &str, file: &str) {
        let event = json!({
            "session_id": session, "turn_id": "turn", "transcript_path": null,
            "cwd": self.work(), "hook_event_name": "PreToolUse", "model": "example",
            "permission_mode": "default", "tool_name": "apply_patch", "tool_use_id": call,
            "tool_input": {"command": format!(
                "*** Begin Patch\n*** Update File: {file}\n@@\n-hello\n+hi\n*** End Patch"
            )},
        });
        assert_eq!(self.hook("codex", &event).coverage, "admitted");
    }
    /// A Claude Code `Write` of `file` admitted after a read and not yet
    /// finished: the session holds the file.
    fn claude_hold(&self, session: &str, call: &str, file: &str) {
        self.claude_reads(session, &format!("{call}-read"), file);
        let input = json!({"file_path": self.work().join(file), "content": "theirs\n"});
        let event = self.tool_event(session, "PreToolUse", call, "Write", input);
        let pre = self.hook("claude-code", event);
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
    }
}

/// Two peers at work before Alice starts: Bob holds `a.txt`, Carol edited
/// `b.txt` and then `src/c.rs`.
fn two_peers_at_work(f: &World) {
    f.codex_hold(BOB, "bob-1", "a.txt");
    f.claude_writes(CAROL, "carol-1", "b.txt", "one\n");
    f.claude_writes(CAROL, "carol-2", "src/c.rs", "fn one() {}\n");
    f.wait_for_repository();
}

#[test]
fn many_turns_while_peers_keep_to_the_same_files_repeat_nothing_after_the_first() {
    let f = World::new();
    two_peers_at_work(&f);
    let first = f.start_session(ALICE);
    let context = first
        .context()
        .expect("the first turn carries the full view");
    assert!(context.contains(BOB_LINE), "{context}");
    assert!(context.contains(r#"editing now: "a.txt""#), "{context}");
    assert!(context.contains(r#""b.txt""#), "{context}");
    assert!(context.contains(r#""src/c.rs""#), "{context}");

    for turn in 0..6 {
        let file = if turn % 2 == 0 { "b.txt" } else { "src/c.rs" };
        f.claude_writes(
            CAROL,
            &format!("carol-again-{turn}"),
            file,
            &format!("{turn}\n"),
        );
        let prompt = f.claude_prompts(ALICE, "carry on");
        assert_eq!(
            (prompt.coverage.as_str(), prompt.told()),
            ("no_briefing", String::new()),
            "turn {turn} repeated what Alice was already told"
        );
        let post = f.claude_writes(
            ALICE,
            &format!("alice-{turn}"),
            "d.txt",
            &format!("{turn}\n"),
        );
        assert_eq!(post.told(), "", "turn {turn}: a tool call repeated it");
    }
}

/// Review comment 4711375989: a briefing whose lines do not all fit its
/// budget leaves some peers out ("more session(s) not shown"). Those were
/// never placed in the model's context, so they are not told: the next
/// prompt names them, though nothing about them changed, and the peers that
/// were shown are not repeated.
#[test]
fn peers_a_full_briefing_could_not_show_are_named_at_the_next_prompt() {
    let f = World::new();
    let peers: Vec<String> = (1..=5)
        .map(|n| format!("{n}{n}{n}{n}{n}{n}{n}{n}-0000-4000-8000-00000000000{n}"))
        .collect();
    let line = |peer: &str| format!("claude-code session {}", &peer[..8]);
    for (n, peer) in peers.iter().enumerate() {
        for file in 0..4 {
            let name = format!("peer{n}_{file}_{}.txt", "x".repeat(90));
            fs::write(f.work().join(&name), "hello\n").unwrap();
            f.claude_writes(peer, &format!("w-{n}-{file}"), &name, "changed\n");
        }
    }
    f.wait_for_repository();
    let first = f.start_session(ALICE);
    let context = first.context().expect("the start carries a briefing");
    assert!(context.contains("more session(s) not shown"), "{context}");
    let unshown: Vec<&String> = peers
        .iter()
        .filter(|peer| !context.contains(&line(peer)))
        .collect();
    assert!(!unshown.is_empty(), "{context}");

    let next = f.claude_prompts(ALICE, "carry on");
    let context = next.context().expect("the peers left out are news");
    for peer in &unshown {
        assert!(
            context.contains(&line(peer)),
            "{} not named: {context}",
            line(peer)
        );
    }
    for peer in peers.iter().filter(|peer| !unshown.contains(peer)) {
        assert!(
            !context.contains(&line(peer)),
            "{} repeated: {context}",
            line(peer)
        );
    }
}

#[test]
fn when_a_peer_changes_something_the_next_turn_names_only_that_change() {
    let f = World::new();
    two_peers_at_work(&f);
    assert!(f.start_session(ALICE).context().is_some());
    assert_eq!(f.claude_prompts(ALICE, "carry on").told(), "");

    f.claude_writes(CAROL, "carol-3", "e.txt", "new\n");
    let changed = f.claude_prompts(ALICE, "carry on");
    let context = changed.context().expect("the change reaches the next turn");
    assert!(context.contains(r#""e.txt""#), "{context}");
    assert!(context.contains(CAROL_LINE), "{context}");
    for told in [r#""a.txt""#, r#""b.txt""#, r#""src/c.rs""#, BOB_LINE] {
        assert!(!context.contains(told), "{told} repeated: {context}");
    }
    assert!(!context.contains("langspan_brief"), "{context}");

    let session = format!("claude-code.{ALICE}");
    let (_, full, _) = f.cli(&["brief", &session, "--request-id", "full-view"]);
    for part in [BOB_LINE, r#""a.txt""#, r#""b.txt""#, r#""e.txt""#] {
        assert!(
            full.contains(part),
            "{part} missing from the full view: {full}"
        );
    }
    assert_eq!(f.claude_prompts(ALICE, "carry on").told(), "");
}

#[test]
fn a_hold_on_a_file_the_session_works_on_repeats_when_it_acts_on_that_file_again() {
    let f = World::new();
    f.claude_writes(ALICE, "alice-1", "a.txt", "mine\n");
    f.claude_hold(CAROL, "carol-1", "a.txt");
    f.wait_for_repository();
    let told = f
        .claude_prompts(ALICE, "carry on")
        .context()
        .expect("Carol's hold on Alice's file");
    assert!(told.contains("shares files with your work"), "{told}");
    assert!(told.contains(r#"editing now: "a.txt""#), "{told}");

    let elsewhere = f.claude_writes(ALICE, "alice-2", "d.txt", "x\n");
    assert_eq!(elsewhere.told(), "");
    assert_eq!(f.claude_prompts(ALICE, "carry on").told(), "");

    let again = f.claude_reads(ALICE, "alice-3", "a.txt");
    let context = again
        .context()
        .expect("the hold is repeated once she acts on a.txt");
    assert!(context.contains(CAROL_LINE), "{context}");
    assert!(context.contains(r#"editing now: "a.txt""#), "{context}");
    assert!(context.contains("shares files with your work"), "{context}");
    assert_eq!(f.claude_prompts(ALICE, "carry on").told(), "");
}

/// The most context LangSpan may add to a typical session per turn, on
/// average over its turns, briefings and the mid-turn notes together: about
/// 64 tokens. The session below measured 158 bytes per turn with briefings
/// of changes only, and 338 when every change repeated the full view.
const BUDGET_BYTES_PER_TURN: u64 = langspan::hook::CONTEXT_BUDGET_BYTES_PER_TURN;

#[test]
fn a_typical_session_stays_within_the_context_budget_per_turn_and_status_shows_it() {
    let f = World::new();
    two_peers_at_work(&f);
    f.start_session(ALICE);
    let turns = 12;
    for turn in 0..turns {
        let file = match turn % 4 {
            3 => format!("f{}.txt", turn / 4),
            _ => "b.txt".to_owned(),
        };
        f.claude_writes(
            CAROL,
            &format!("carol-turn-{turn}"),
            &file,
            &format!("{turn}\n"),
        );
        f.claude_prompts(ALICE, "carry on");
        for call in 0..3 {
            f.claude_writes(
                ALICE,
                &format!("alice-{turn}-{call}"),
                "d.txt",
                &format!("{call}\n"),
            );
        }
    }
    let status: Value = f.json(&["status"]);
    let context = &status["state"]["activity"][format!("claude-code.{ALICE}")]["context"];
    let bytes = context["bytes"]
        .as_u64()
        .unwrap_or_else(|| panic!("{status}"));
    let measured_turns = context["turns"].as_u64().unwrap();
    assert_eq!(
        measured_turns,
        turns + 1,
        "the start and every prompt: {context}"
    );
    assert!(bytes > 0, "{context}");
    let per_turn = bytes / measured_turns;
    assert!(
        per_turn <= BUDGET_BYTES_PER_TURN,
        "{per_turn} bytes per turn, over the budget of {BUDGET_BYTES_PER_TURN}: {context}"
    );
    let (_, text, _) = f.cli(&["status"]);
    let line = text
        .lines()
        .find(|line| line.contains("Added context"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains(&format!("{per_turn} bytes")), "{line}");
    assert!(line.contains("tokens"), "{line}");
}

/// Issue #753: a start or prompt hook counts its turn before it asks for
/// the briefing, so a hook that runs out of its budget once the briefing is
/// delivered has still counted the turn. Before, the turn was counted last,
/// and a loaded machine's dry run measured sessions with no turn at all. A
/// process test: the order of the daemon's events from real hook calls is
/// what it checks.
#[test]
fn a_turn_is_counted_before_its_briefing_is_asked_for() {
    let f = World::new();
    two_peers_at_work(&f);
    let start = f.start_session(ALICE);
    let told = start
        .context()
        .expect("the first turn carries the full view");
    f.claude_prompts(ALICE, "carry on");
    let page: Value = f.json(&["events", "--limit", "1000"]);
    let session = format!("claude-code.{ALICE}");
    let order: Vec<&str> = page["events"]
        .as_array()
        .unwrap_or_else(|| panic!("{page}"))
        .iter()
        .map(|record| &record["event"])
        .filter(|event| event["session_id"] == session.as_str())
        .filter_map(
            |event| match (event["type"].as_str(), event["turn"].as_bool()) {
                (Some("context_added"), Some(true)) => Some("turn"),
                (Some("context_added"), Some(false)) => Some("bytes"),
                (Some("briefing_delivered"), _) => Some("briefing"),
                _ => None,
            },
        )
        .collect();
    assert_eq!(order.first(), Some(&"turn"), "{order:?}");
    let briefed = order.iter().position(|kind| *kind == "briefing");
    assert_eq!(
        briefed,
        Some(1),
        "the start's turn, then its briefing: {order:?}"
    );
    assert_eq!(
        order.iter().filter(|kind| **kind == "turn").count(),
        2,
        "{order:?}"
    );
    let status: Value = f.json(&["status"]);
    let context = &status["state"]["activity"][&session]["context"];
    assert_eq!(context["turns"], 2, "{context}");
    let bytes = context["bytes"]
        .as_u64()
        .unwrap_or_else(|| panic!("{status}"));
    assert!(
        bytes >= told.len() as u64,
        "{bytes} bytes counted, {} placed: {context}",
        told.len()
    );
    assert!(
        context["largest_turn_bytes"].as_u64() >= Some(told.len() as u64),
        "{context}"
    );
}

/// Review comment 4712860167: a client of an earlier build reads state
/// records with `deny_unknown_fields`, including a record too large for its
/// page, which comes as parts of its JSON. The daemon encodes those parts
/// in the client's version too: joined, the activity a version 6, 5, 4 or 3
/// client reads has none of the briefing memory or context version 7 added,
/// while a client of version 7 or later (8, 10) has them.
#[test]
fn an_earlier_client_reads_activity_given_in_parts_without_the_fields_version_7_added() {
    let f = World::new();
    two_peers_at_work(&f);
    for n in 0..8 {
        let file = format!("{}{n}.txt", "long-name-".repeat(20));
        fs::write(f.work().join(&file), "hello\n").unwrap();
        f.claude_reads(ALICE, &format!("alice-read-{n}"), &file);
    }
    f.start_session(ALICE);
    f.claude_prompts(ALICE, "carry on");
    let alice = format!("claude-code.{ALICE}");
    for version in [
        langspan::protocol::PROTOCOL_VERSION_7,
        langspan::protocol::PROTOCOL_VERSION_6,
        langspan::protocol::PROTOCOL_VERSION_5,
        langspan::protocol::PROTOCOL_VERSION_4,
        langspan::protocol::OLDEST_PROTOCOL_VERSION,
        langspan::protocol::PROTOCOL_VERSION_8,
        langspan::protocol::PROTOCOL_VERSION_9,
        PROTOCOL_VERSION,
    ] {
        let joined = joined_parts(&f, version);
        let record = joined
            .iter()
            .find(|record| record["kind"] == "activity" && record["key"] == alice.as_str())
            .unwrap_or_else(|| panic!("version {version}: Alice's activity in parts: {joined:?}"));
        let fields = record["activity"].as_object().unwrap();
        for field in ["told", "told_at_ms", "context"] {
            assert_eq!(
                fields.contains_key(field),
                version >= langspan::protocol::PROTOCOL_VERSION_7,
                "version {version}, {field}: {record}"
            );
        }
    }
}

/// Every record a client of `version` reads in parts, with the smallest
/// page, joined as its JSON.
fn joined_parts(f: &World, version: u16) -> Vec<Value> {
    let mut joined = Vec::new();
    let mut part = String::new();
    let mut after = None;
    for page in 0..10_000 {
        let request = Request::new(
            format!("parts-{version}-{page}"),
            Command::StatusRecords {
                after: after.clone(),
                page_bytes: Some(langspan::store::MIN_PAGE_BYTES as u32),
            },
        )
        .with_version(version);
        let response = client::call(&f.state_dir(), &request).unwrap();
        assert_eq!(response.version, version);
        let Outcome::StatusRecords { records, next } = response.outcome else {
            panic!("{:?}", response.outcome);
        };
        for record in records {
            if let langspan_core::StatusRecord::Part { text, offset, last } = record {
                if offset == 0 {
                    part.clear();
                }
                part.push_str(&text);
                if last {
                    joined.push(serde_json::from_str(&std::mem::take(&mut part)).unwrap());
                }
            }
        }
        match next {
            Some(cursor) => after = Some(cursor),
            None => return joined,
        }
    }
    panic!("status pages did not end");
}
