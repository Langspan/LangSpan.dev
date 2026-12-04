#![cfg(unix)]
//! The event log against the real coordinator (issue #91, ADR 0043
//! "Determinism and replay"): the `langspan daemon` binary, its socket and
//! its store file. The state `replay` rebuilds from the log alone at a
//! sequence is the state the running coordinator answered with when its log
//! ended there, and `doctor` shows the chain's head digest, or where the
//! chain breaks.

use langspan::cli::replay::Told;
use langspan::client;
use langspan::protocol::Request;
use langspan::store::chain::{GENESIS, link, verify};
use langspan::store::rebuild::state_at;
use langspan_core::{Command, Outcome, State, status_records};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

mod support;

static NEXT: AtomicU64 = AtomicU64::new(0);

struct World(PathBuf);

impl World {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!(
            "ls-log-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(base.join("work")).unwrap();
        support::private_dir(&base.join("state"));
        Self(base)
    }
    fn state_dir(&self) -> PathBuf {
        self.0.join("state")
    }
    fn store(&self) -> PathBuf {
        self.state_dir().join("state.sqlite3")
    }
    fn call(&self, id: &str, command: Command) {
        let outcome = client::call(&self.state_dir(), &Request::new(id, command))
            .unwrap()
            .outcome;
        // Nothing of the outcome: an error can quote what was refused.
        assert!(
            !matches!(outcome, Outcome::Error { .. }),
            "{id} was refused"
        );
    }
    /// `langspan ARGS --state-dir STATE` with a home of the test's own.
    fn langspan(&self, args: &[&str]) -> std::process::Output {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
        command.env("LANGSPAN_AUTOSTART", "off");
        support::in_home(&mut command, &self.0.join("home"));
        command
            .args(args)
            .arg("--state-dir")
            .arg(self.state_dir())
            .output()
            .unwrap()
    }
    /// The newest sequence in the store, read beside the coordinator.
    fn head(&self) -> u64 {
        let connection =
            Connection::open_with_flags(self.store(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let head: i64 = connection
            .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))
            .unwrap();
        u64::try_from(head).unwrap()
    }
    /// Every record the running coordinator answers `status --all` with,
    /// and the sequence its log ended at when it answered. The coordinator
    /// can write events of its own (a scan, an expiry), so the read is taken
    /// again until the log did not move while it was read.
    fn live(&self) -> (u64, State) {
        loop {
            let before = self.head();
            // With the generation the reply was answered in, which a
            // briefing compares each peer and intent with.
            let state = client::full_state(&self.state_dir()).unwrap();
            if self.head() == before {
                return (before, state);
            }
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The records `status --all` gives for `state`, as JSON, in their fixed
/// order: everything of the state the protocol answers with.
fn records(state: &State) -> Vec<Value> {
    let (_, records) = status_records(state, None).unwrap();
    records
        .map(|(_, record)| serde_json::to_value(record).unwrap())
        .collect()
}

fn session(id: &str) -> Command {
    Command::SessionRegister {
        session_id: id.into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    }
}

#[test]
fn replay_at_each_sequence_is_the_state_the_running_coordinator_answered_with() {
    let world = World::new();
    let mut seen: Vec<(u64, State)> = Vec::new();
    let mut coordinator = support::coordinator(&world.state_dir());
    seen.push(world.live());
    let root = world.0.join("work");
    let steps = [
        (
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: root.to_str().unwrap().into(),
            },
        ),
        ("a", session("claude-code.alice")),
        ("b", session("codex.bob")),
        (
            "i",
            Command::IntentSet {
                session_id: "claude-code.alice".into(),
                paths: vec!["src/api.rs".into()],
                summary: "change the session handler".into(),
            },
        ),
        (
            "l",
            Command::Admit {
                session_id: "claude-code.alice".into(),
                paths: vec!["src/api.rs".into()],
                ttl_ms: 60_000,
            },
        ),
        (
            "n",
            Command::Remember {
                workspace_id: "work".into(),
                author: Some("codex.bob".into()),
                text: "login tests expect the old refresh".into(),
                paths: vec!["src/login.rs".into()],
                symbol: None,
                tags: vec![],
            },
        ),
        (
            "m",
            Command::SendMessage {
                workspace_id: "work".into(),
                from: Some("claude-code.alice".into()),
                to: Some("codex.bob".into()),
                text: "refresh now returns a new token".into(),
                paths: vec!["src/api.rs".into()],
                to_paths: Vec::new(),
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
        ),
    ];
    for (id, command) in steps {
        world.call(id, command);
        seen.push(world.live());
    }
    // A new generation: the coordinator stops, starts from its log, and the
    // sessions register again.
    coordinator.stop();
    let _coordinator = support::coordinator(&world.state_dir());
    seen.push(world.live());
    world.call("a2", session("claude-code.alice"));
    seen.push(world.live());
    world.call(
        "e",
        Command::IntentEnd {
            session_id: "claude-code.alice".into(),
        },
    );
    seen.push(world.live());

    // Replayed beside the running coordinator, from the store file alone.
    assert!(seen.len() >= 10, "{} reads", seen.len());
    for (seq, live) in &seen {
        let (at, replayed) = state_at(&world.store(), Some(*seq)).unwrap();
        assert_eq!(at, *seq);
        assert_eq!(
            records(&replayed),
            records(live),
            "the replay at {seq} differs"
        );
    }
    // And as a person runs it: what bob was told, at each sequence he was
    // registered at, is what the coordinator held for him.
    let mut told = 0;
    for (seq, live) in &seen {
        let output = world.langspan(&[
            "replay",
            "--at",
            &seq.to_string(),
            "--session",
            "codex.bob",
            "--json",
        ]);
        match Told::of(live, *seq, Some("codex.bob")) {
            Ok(expected) => {
                assert!(output.status.success(), "at {seq}: {output:?}");
                let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(answer, serde_json::to_value(expected).unwrap(), "at {seq}");
                told += 1;
            }
            Err(error) => {
                assert_eq!(output.status.code(), Some(1), "at {seq}: {output:?}");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains(&error.to_string()), "at {seq}: {stderr}");
            }
        }
    }
    assert!(told >= 5, "bob was registered at {told} reads");
}

/// The finding `doctor --json` gives about the event log.
fn event_log_finding(world: &World) -> (bool, String) {
    let output = world.langspan(&["doctor", "--json"]);
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    let findings = answer["findings"].as_array().unwrap();
    let found: Vec<&Value> = findings
        .iter()
        .filter(|finding| finding["detail"].as_str().unwrap().starts_with("Event log"))
        .collect();
    assert_eq!(found.len(), 1, "{answer}");
    (
        found[0]["ok"].as_bool().unwrap(),
        found[0]["detail"].as_str().unwrap().to_owned(),
    )
}

#[test]
fn doctor_shows_the_chains_head_digest_and_where_it_breaks() {
    let world = World::new();
    // No coordinator has run: no store, so nothing to say about its log.
    let output = world.langspan(&["doctor", "--json"]);
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(!answer.to_string().contains("Event log"), "{answer}");

    let mut coordinator = support::coordinator(&world.state_dir());
    world.call(
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: world.0.join("work").to_str().unwrap().into(),
        },
    );
    world.call("a", session("claude-code.alice"));
    // Beside the running coordinator.
    let (ok, text) = event_log_finding(&world);
    assert!(ok, "{text}");
    assert!(text.contains(" events chained, head "), "{text}");
    coordinator.stop();

    let verdict = verify(&world.store()).unwrap();
    let head = verdict.head.clone().unwrap();
    let (ok, text) = event_log_finding(&world);
    assert!(ok, "{text}");
    assert_eq!(
        text,
        format!(
            "Event log: {} events chained, head {head}. LangSpan sends this digest nowhere; write it down to check the log against later with `langspan events verify`.",
            verdict.events
        )
    );

    // One byte of an old event changed: named, and the problem counted.
    Connection::open(world.store())
        .unwrap()
        .execute(
            "UPDATE events SET event_json = event_json || ' ' WHERE seq = 2",
            [],
        )
        .unwrap();
    let (ok, text) = event_log_finding(&world);
    assert!(!ok, "{text}");
    assert_eq!(
        text,
        "Event log: broken at event 2: its digest does not match the events before it (1 events before it checked). The log changed after it was written; `langspan events verify` checks it again. The coordinator keeps running: the chain shows a change, it does not prevent one."
    );
}

/// Issue #700, against the coordinator process, because what is verified is
/// its loop: on a log whose newer events carry no digest, as an earlier
/// build or an upgrade leaves it, the coordinator answers, chains them a
/// batch at a time between requests, logs its progress, and leaves a log
/// that checks. Until then `doctor` says they are being chained.
#[test]
fn the_coordinator_chains_waiting_events_in_the_background_and_logs_progress() {
    let world = World::new();
    let mut coordinator = support::coordinator(&world.state_dir());
    world.call(
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: world.0.join("work").to_str().unwrap().into(),
        },
    );
    coordinator.stop();
    // Three batches of 512, written without the socket round trips.
    let mut store = langspan::store::Store::open(&world.store()).unwrap();
    for n in 0..1_100 {
        let command = session(&format!("codex.s{n}"));
        let outcome = store.execute(&format!("s{n}"), &command, &command, 0);
        assert!(!matches!(outcome.unwrap().outcome, Outcome::Error { .. }));
    }
    drop(store);
    let waiting = Connection::open(world.store())
        .unwrap()
        .execute("UPDATE events SET digest = NULL WHERE seq > 5", [])
        .unwrap();
    assert!(waiting > 1_100, "{waiting}");
    let verdict = verify(&world.store()).unwrap();
    let (ok, text) = event_log_finding(&world);
    assert!(ok, "{text}");
    assert_eq!(
        text,
        format!(
            "Event log: 5 events chained, head {}; the coordinator is chaining {waiting} newer events in the background.",
            verdict.head.unwrap()
        )
    );

    let log = world.0.join("daemon.log");
    let mut coordinator = support::Owned::spawn(
        std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(world.state_dir())
            .stdout(std::process::Stdio::null())
            .stderr(fs::File::create(&log).unwrap()),
    );
    support::daemon_ready(&world.state_dir());
    world.call("after", session("codex.after"));
    support::wait_until(
        "the coordinator to chain the log",
        std::time::Duration::from_secs(60),
        || verify(&world.store()).is_ok_and(|verdict| verdict.ok && verdict.unchained == 0),
    );
    // The database commit becomes visible before the worker emits its final log line.
    // Let the running child finish both observable parts of the operation.
    support::wait_until(
        "the coordinator to report the completed chain",
        std::time::Duration::from_secs(60),
        || {
            fs::read_to_string(&log).is_ok_and(|text| {
                text.lines().any(|line| {
                    serde_json::from_str::<Value>(line)
                        .is_ok_and(|entry| entry["event"] == "event_log_chained")
                })
            })
        },
    );
    coordinator.stop();
    let verdict = verify(&world.store()).unwrap();
    let rows: i64 = Connection::open(world.store())
        .unwrap()
        .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
        .unwrap();
    assert_eq!(verdict.events, u64::try_from(rows).unwrap());

    let lines: Vec<Value> = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let at = |event: &str| {
        lines
            .iter()
            .position(|line| line["event"] == event)
            .unwrap_or_else(|| panic!("no {event} line in {lines:?}"))
    };
    let (chaining, chained) = (at("event_log_chaining"), at("event_log_chained"));
    assert!(chaining < chained, "{lines:?}");
    assert_eq!(lines[chaining]["chained"], 0, "{lines:?}");
    let total = lines[chained]["chained"].as_u64().unwrap();
    assert!(total >= u64::try_from(waiting).unwrap(), "{lines:?}");
}

/// One raw request line over the coordinator's socket, and its answer.
fn ask_raw(world: &World, line: &Value) -> Value {
    use std::io::{BufRead, BufReader, Write};
    let mut stream =
        std::os::unix::net::UnixStream::connect(world.state_dir().join("daemon.sock")).unwrap();
    stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap()
}

/// ADR 0043, "The audit log", over the real socket, since what is verified
/// is the frame a client of another implementation reads: a page asked
/// with `chained_events` and `opaque_events` holds every event with its
/// `digest`, the `prev_digest` it chains from and the `stored` JSON hashed,
/// so the client checks each link and the run between them without
/// parsing an event. A client without `chained_events` is sent none of it.
#[test]
fn an_event_page_carries_each_events_link_in_the_chain() {
    let world = World::new();
    let mut coordinator = support::coordinator(&world.state_dir());
    world.call(
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: world.0.join("work").to_str().unwrap().into(),
        },
    );
    world.call("a", session("claude-code.alice"));
    let page = |id: &str, after: u64, names: &[&str]| {
        ask_raw(
            &world,
            &serde_json::json!({"version": 10, "request_id": id, "capabilities": names,
                "command": {"op": "events", "after": after, "limit": 1000}}),
        )["outcome"]["events"]
            .as_array()
            .unwrap()
            .clone()
    };
    let events = page("chained", 0, &["chained_events", "opaque_events"]);
    let stored =
        Connection::open_with_flags(world.store(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut previous: Option<&Value> = None;
    for entry in &events {
        let (digest, prev) = (
            entry["digest"].as_str().unwrap(),
            entry["prev_digest"].as_str().unwrap(),
        );
        let json = entry["stored"].as_str().unwrap();
        assert_eq!(link(prev, json), digest, "{entry}");
        let row: String = stored
            .query_row(
                "SELECT digest FROM events WHERE seq = ?1",
                [entry["seq"].as_i64().unwrap()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(row, digest, "{entry}");
        assert_eq!(
            serde_json::from_str::<Value>(json).unwrap(),
            entry["event"],
            "{entry}"
        );
        match previous {
            None => assert_eq!(prev, GENESIS, "the first event chains from the start"),
            Some(before) => {
                assert_eq!(entry["seq"], before["seq"].as_u64().unwrap() + 1);
                assert_eq!(prev, before["digest"].as_str().unwrap(), "{entry}");
            }
        }
        previous = Some(entry);
    }
    assert!(
        events.len() >= 4,
        "booted, clock_anchored and two registrations"
    );
    // A page that starts after the first event chains from the row before it.
    let later = page("later", 1, &["chained_events", "opaque_events"]);
    assert_eq!(later[0]["prev_digest"], events[0]["digest"]);
    // Without the capability, as every earlier client reads the page.
    for entry in page("plain", 0, &["opaque_events"]) {
        let fields: Vec<&String> = entry.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["seq", "event"], "{entry}");
    }
    coordinator.stop();
}
