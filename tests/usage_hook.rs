#![cfg(unix)]
//! `--usage on` (issue #92) through the real hook executable and a real
//! coordinator: a Claude Code stop reads only the transcript lines added
//! since the session's last stop and records their counts as
//! `usage_recorded`. These run processes, a socket and real files because
//! the hook's file access, its offset across separate runs and what the
//! coordinator stores are what they verify. The transcript is the one
//! recorded from a real Claude Code run in `tests/fixtures/usage`, its text
//! replaced by the markers `PRIVATE-PROMPT-TEXT` and `PRIVATE-MODEL-TEXT`.

mod support;

use langspan_core::{Command, Event, Outcome, TokenCounts};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const SESSION: &str = "00000000-0000-4000-8000-0000000000a1";
const MARKERS: [&str; 2] = ["PRIVATE-PROMPT-TEXT", "PRIVATE-MODEL-TEXT"];

/// The first message's counts (fixture lines 1 to 5) and the second's
/// (lines 6 and 7), as Claude Code recorded them.
const FIRST: TokenCounts = TokenCounts {
    input: 2,
    output: 539,
    cache_write: 28162,
    cache_read: 28303,
};
const SECOND: TokenCounts = TokenCounts {
    input: 2,
    output: 375,
    cache_write: 1728,
    cache_read: 56465,
};

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    fn new() -> Self {
        let name = format!(
            "ls-usage-hook-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let base = fs::canonicalize(std::env::temp_dir()).unwrap().join(name);
        fs::create_dir_all(base.join("work")).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let daemon = support::coordinator(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
        }
    }

    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }

    fn transcript(&self) -> PathBuf {
        self.base.join(format!("{SESSION}.jsonl"))
    }

    /// Run one Claude Code event through the hook, with `--usage on` when
    /// `usage`; returns the log line's detail.
    fn event(&self, usage: bool, event: Value) -> String {
        let extra: &[&str] = if usage { &["--usage", "on"] } else { &[] };
        let output = support::hook_call(
            &self.state_dir(),
            "claude-code",
            "work",
            &self.base.join("work"),
            extra,
            &event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        // A stop prints nothing, with usage on or off.
        if event["hook_event_name"] != "SessionStart" {
            assert_eq!(String::from_utf8(output.stdout).unwrap(), "");
        }
        for marker in MARKERS {
            assert!(!stderr.contains(marker), "{stderr}");
        }
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        line["detail"].as_str().unwrap_or_default().to_owned()
    }

    fn start(&self) {
        self.event(
            true,
            json!({"session_id": SESSION, "cwd": self.base.join("work"),
                "hook_event_name": "SessionStart", "source": "startup"}),
        );
    }

    fn stop(&self, usage: bool, transcript: &Path) -> String {
        self.event(
            usage,
            json!({"session_id": SESSION, "cwd": self.base.join("work"),
                "hook_event_name": "Stop", "stop_hook_active": false,
                "transcript_path": transcript}),
        )
    }

    fn usage(&self) -> Vec<Event> {
        let request = langspan::protocol::Request::new(
            "read",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        match langspan::client::call(&self.state_dir(), &request)
            .unwrap()
            .outcome
        {
            Outcome::Events { events } => events
                .into_iter()
                .map(|recorded| recorded.event)
                .filter(|event| matches!(event, Event::UsageRecorded { .. }))
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    /// Write the fixture's lines `from..to` (from 0) to the end of the
    /// transcript, with `tail` after them.
    fn append(&self, lines: std::ops::Range<usize>, tail: &str) {
        let fixture = include_str!("fixtures/usage/claude-code-transcript.jsonl");
        let mut text: String = fixture
            .lines()
            .skip(lines.start)
            .take(lines.len())
            .map(|line| format!("{line}\n"))
            .collect();
        text.push_str(tail);
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.transcript())
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// Whether a stop's log detail says it recorded `messages` messages.
#[track_caller]
fn says_recorded(detail: &str, messages: u64) {
    let said = format!("tokens of {messages} message(s) recorded");
    assert!(detail.contains(&said), "{detail}");
}

fn recorded(event: &Event) -> (&str, Option<&str>, TokenCounts) {
    match event {
        Event::UsageRecorded {
            session_id,
            model,
            tokens,
            ..
        } => (session_id, model.as_deref(), *tokens),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_stop_records_the_new_lines_counts_and_the_next_reads_only_what_was_added() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..5, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    fixture.append(5..7, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    // A third stop with nothing new records nothing.
    let detail = fixture.stop(true, &fixture.transcript());
    assert!(detail.contains("no new assistant message"), "{detail}");

    let events = fixture.usage();
    let session = format!("claude-code.{SESSION}");
    let model = Some("claude-fable-5-2");
    assert_eq!(
        events.iter().map(recorded).collect::<Vec<_>>(),
        [
            (session.as_str(), model, FIRST),
            (session.as_str(), model, SECOND),
        ]
    );
    // The two stops together are the whole transcript's sum.
    let whole = langspan::usage::read_new(&fixture.transcript(), 0, 1 << 20).unwrap();
    assert_eq!(
        FIRST.plus(SECOND),
        TokenCounts {
            input: whole.input_tokens,
            output: whole.output_tokens,
            cache_write: whole.cache_write_tokens,
            cache_read: whole.cache_read_tokens,
        }
    );
}

#[test]
fn with_usage_off_the_transcript_is_never_opened() {
    let fixture = Fixture::new();
    fixture.start();
    // A pipe in the transcript's place: a writer's open returns only once
    // a reader opens it, so the writer below sees any open by the hook.
    let pipe = fixture.base.join("pipe.jsonl");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let (opened, seen) = std::sync::mpsc::channel();
    let writer = {
        let pipe = pipe.clone();
        std::thread::spawn(move || {
            let file = fs::OpenOptions::new().write(true).open(&pipe);
            let _ = opened.send(());
            file
        })
    };
    let detail = fixture.stop(false, &pipe);
    assert!(
        seen.recv_timeout(std::time::Duration::from_millis(500))
            .is_err(),
        "the hook opened the transcript with usage off: {detail}"
    );
    assert!(!detail.contains("usage"), "{detail}");
    assert!(!fixture.state_dir().join("usage").exists());
    // On, the hook opens it (without waiting) and refuses it as no file.
    let detail = fixture.stop(true, &pipe);
    assert!(detail.contains("is not a regular file"), "{detail}");
    // Free the writer: open the reading end ourselves.
    let _reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(&pipe)
        .unwrap();
    writer.join().unwrap().unwrap();
    assert!(fixture.usage().is_empty());
}

#[test]
fn no_stored_event_or_file_holds_the_transcripts_text() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..7, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 2);
    let events = serde_json::to_string(&fixture.usage()).unwrap();
    // Every file the coordinator and the hook keep: the event log, its
    // journal and the offsets.
    let mut stored = Vec::new();
    let mut pending = vec![fixture.state_dir()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.is_file() {
                stored.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    let offset = format!("usage/claude-code.{SESSION}");
    assert!(stored.iter().any(|(path, _)| path.ends_with(&offset)));
    for marker in MARKERS {
        assert!(!events.contains(marker), "{events}");
        for (path, bytes) in &stored {
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                "{marker} in {}",
                path.display()
            );
        }
    }
}

#[test]
fn a_truncated_last_line_is_left_for_the_next_stop() {
    let fixture = Fixture::new();
    fixture.start();
    let fixture_text = include_str!("fixtures/usage/claude-code-transcript.jsonl");
    let sixth = fixture_text.lines().nth(5).unwrap();
    let (head, rest) = sixth.split_at(sixth.len() / 2);
    fixture.append(0..5, head);
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    fixture.append(0..0, &format!("{rest}\n"));
    fixture.append(6..7, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    let events = fixture.usage();
    assert_eq!(
        events.iter().map(|e| recorded(e).2).collect::<Vec<_>>(),
        [FIRST, SECOND]
    );
}

#[test]
fn a_subagent_stop_reads_the_subagents_own_transcript() {
    let fixture = Fixture::new();
    fixture.start();
    let agent = fixture.base.join("agent-a1.jsonl");
    fs::copy(
        format!(
            "{}/tests/fixtures/usage/claude-code-transcript.jsonl",
            env!("CARGO_MANIFEST_DIR")
        ),
        &agent,
    )
    .unwrap();
    // A subagent's session begins at its first tool call.
    let file = fixture.base.join("work/a.txt");
    fs::write(&file, "hello\n").unwrap();
    // A present file is read first so this is the write itself, not the
    // one-time refusal of a file the session has never seen.
    fixture.event(
        true,
        json!({"session_id": SESSION, "cwd": fixture.base.join("work"),
            "hook_event_name": "PostToolUse", "agent_id": "a1", "agent_type": "Explore",
            "tool_name": "Read", "tool_use_id": "toolu_1-read",
            "tool_input": {"file_path": file}}),
    );
    fixture.event(
        true,
        json!({"session_id": SESSION, "cwd": fixture.base.join("work"),
            "hook_event_name": "PreToolUse", "agent_id": "a1", "agent_type": "Explore",
            "tool_name": "Write", "tool_use_id": "toolu_1",
            "tool_input": {"file_path": file, "content": "x\n"}}),
    );
    let detail = fixture.event(
        true,
        json!({"session_id": SESSION, "cwd": fixture.base.join("work"),
            "hook_event_name": "SubagentStop", "agent_id": "a1", "agent_type": "Explore",
            "stop_hook_active": false, "transcript_path": fixture.transcript(),
            "agent_transcript_path": agent}),
    );
    says_recorded(&detail, 2);
    let events = fixture.usage();
    let (session, _, tokens) = recorded(&events[0]);
    assert_eq!(session, format!("claude-code.{SESSION}.a1"));
    assert_eq!(tokens, FIRST.plus(SECOND));
}

#[test]
fn a_stop_while_another_holds_the_offset_records_nothing_until_it_is_free() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..5, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    fixture.append(5..7, "");
    // Another hook of the session, reading now: its lock on the offset.
    let offset = fixture
        .state_dir()
        .join(format!("usage/claude-code.{SESSION}"));
    let held = fs::OpenOptions::new().read(true).open(&offset).unwrap();
    held.lock().unwrap();
    let detail = fixture.stop(true, &fixture.transcript());
    assert!(detail.contains("another hook of this session"), "{detail}");
    assert_eq!(fixture.usage().len(), 1);
    drop(held);
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    let counts: Vec<_> = fixture.usage().iter().map(|e| recorded(e).2).collect();
    assert_eq!(counts, [FIRST, SECOND]);
}

#[test]
fn a_transcript_replaced_by_another_file_is_read_from_its_start() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..5, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 1);
    // A new file in its place, longer than the offset kept for the old one.
    let replacement = fixture.base.join("replacement.jsonl");
    let lines = include_str!("fixtures/usage/claude-code-transcript.jsonl");
    fs::write(&replacement, lines).unwrap();
    fs::rename(&replacement, fixture.transcript()).unwrap();
    says_recorded(&fixture.stop(true, &fixture.transcript()), 2);
    let counts: Vec<_> = fixture.usage().iter().map(|e| recorded(e).2).collect();
    assert_eq!(counts, [FIRST, FIRST.plus(SECOND)]);
}

/// `langspan usage ARGS` against the fixture's coordinator: exit code and
/// stdout, or stderr when it failed.
fn usage_command(fixture: &Fixture, args: &[&str]) -> (Option<i32>, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(fixture.state_dir())
        .arg("usage")
        .args(args)
        .output()
        .unwrap();
    let text = if output.status.success() {
        output.stdout
    } else {
        output.stderr
    };
    (output.status.code(), String::from_utf8(text).unwrap())
}

#[test]
fn usage_shows_tokens_and_a_cost_only_from_the_owners_price_file() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..7, "");
    says_recorded(&fixture.stop(true, &fixture.transcript()), 2);

    let (code, plain) = usage_command(&fixture, &["work", "--since", "2026-01-01T00:00:00Z"]);
    assert_eq!(code, Some(0), "{plain}");
    let row = "claude-code.0000…  claude-code  claude-fable-5-2  4      914     29.9k    84.8k";
    assert!(plain.contains(row), "{plain}");
    for currency in ["cost", "USD", "$", "€", "£"] {
        assert!(!plain.contains(currency), "{plain}");
    }
    let (_, json) = usage_command(&fixture, &["--json"]);
    let answer: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(answer["outcome"]["usage"]["tokens"]["output"], 914);
    assert!(!json.contains("cost"), "{json}");

    // Per million tokens: 4 input, 914 output, 29,890 written and 84,768
    // read cost 4 + 1,828 + 89,670 + 339,072 millionths.
    let prices = fixture.state_dir().join("prices.json");
    fs::write(
        &prices,
        r#"{"currency": "USD", "per_million_tokens": {"claude-fable-5-2":
            {"input": 1, "output": 2, "cache_write": 3, "cache_read": 4}}}"#,
    )
    .unwrap();
    fs::set_permissions(&prices, fs::Permissions::from_mode(0o600)).unwrap();
    let (code, priced) = usage_command(&fixture, &[]);
    assert_eq!(code, Some(0), "{priced}");
    assert!(priced.contains("cost (USD, from prices.json)"), "{priced}");
    let row = priced.lines().nth(1).unwrap();
    assert!(row.ends_with("  0.43"), "{priced}");

    let unusable = r#"{"currency": "dollars", "per_million_tokens": {}}"#;
    fs::write(&prices, unusable).unwrap();
    let (code, refused) = usage_command(&fixture, &[]);
    assert_ne!(code, Some(0));
    let why = "prices.json is not a price file";
    assert!(refused.contains(why), "{refused}");
    assert!(refused.contains("fix it or remove it"), "{refused}");
}

#[test]
fn an_unreadable_transcript_records_nothing_and_the_stop_still_ends() {
    let fixture = Fixture::new();
    fixture.start();
    for (path, why) in [
        (fixture.base.join("missing.jsonl"), "cannot open transcript"),
        (fixture.base.join("notes.txt"), "not an absolute .jsonl"),
    ] {
        let detail = fixture.stop(true, &path);
        assert!(detail.starts_with("reply ended"), "{detail}");
        assert!(detail.contains(why), "{detail}");
    }
    assert!(fixture.usage().is_empty());
}

/// `langspan recap work --json` against the fixture's coordinator, answered
/// by the real daemon from its stored events.
fn recap_json(fixture: &Fixture) -> Value {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(fixture.state_dir())
        .args(["recap", "work", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn the_recap_shows_the_recorded_tokens_of_the_session_and_none_while_usage_is_off() {
    let fixture = Fixture::new();
    fixture.start();
    fixture.append(0..7, "");
    let sessions = |recap: &Value| recap["outcome"]["recap"]["sessions"].clone();

    let off = fixture.stop(false, &fixture.transcript());
    assert!(!off.contains("tokens of"), "{off}");
    assert!(sessions(&recap_json(&fixture))[0].get("usage").is_none());

    says_recorded(&fixture.stop(true, &fixture.transcript()), 2);
    let usage = sessions(&recap_json(&fixture))[0]["usage"].clone();
    assert_eq!(usage["tokens"]["output"], 914, "{usage}");
    assert_eq!(usage["model"], "claude-fable-5-2", "{usage}");
}
