#![cfg(unix)]
//! The event log against the real coordinator (issue #91, ADR 0043
//! "Determinism and replay"): the `langspan daemon` binary, its socket and
//! its store file. The state `replay` rebuilds from the log alone at a
//! sequence is the state the running coordinator answered with when its log
//! ended there, and `doctor` shows the chain's head digest, or where the
//! chain breaks.

use langspan::cli::replay::Told;
use langspan::client::{self, ClientError};
use langspan::protocol::Request;
use langspan::store::chain::verify;
use langspan::store::rebuild::state_at;
use langspan_core::{Command, Outcome, State, status_records};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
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
        fs::create_dir(base.join("state")).unwrap();
        fs::set_permissions(base.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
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
        // Only the code: an error's message can quote what was refused.
        if let Outcome::Error { code, .. } = &outcome {
            panic!("{id}: refused with {code}");
        }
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
            let state = client::read_all(|command| {
                Ok::<_, ClientError>(
                    client::call(&self.state_dir(), &Request::new("read", command))?.outcome,
                )
            })
            .unwrap();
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
