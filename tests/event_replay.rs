#![cfg(unix)]

//! Replaying the event log (issue #91, ADR 0043 "Determinism and replay"):
//! the state rebuilt from the log alone at a sequence is the state the
//! coordinator held when its log ended there, and rebuilding it writes
//! nothing. These tests use a real SQLite file, because what they verify is
//! the fold of what was persisted, and that a read-only open leaves the
//! store's files as they were.

use langspan::cli::replay::Told;
use langspan::store::Store;
use langspan::store::rebuild::state_at;
use langspan_core::{Command, Outcome, State, apply};
use proptest::prelude::*;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

static NEXT: AtomicU64 = AtomicU64::new(0);
const DAY_MS: u64 = 86_400_000;
const START_MS: u64 = 1_700_000_000_000;

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "langspan-replay-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> PathBuf {
        self.0.join("state.sqlite3")
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The store at `path`, created owner-only first as the daemon creates it,
/// so SQLite gives its log and index the same mode.
fn open(path: &Path, wall: &Arc<AtomicU64>) -> Store {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    let wall = wall.clone();
    let mut store =
        Store::open_with_wall_clock(path, Box::new(move || wall.load(Ordering::Relaxed))).unwrap();
    store.tap(|_| true);
    store
}

fn head(path: &Path) -> u64 {
    let connection = Connection::open(path).unwrap();
    connection
        .query_row("SELECT max(seq) FROM events", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap() as u64
}

/// The live state after every event of a run, by sequence.
#[derive(Default)]
struct Run(BTreeMap<u64, State>);

impl Run {
    /// The state `store` holds now, at the log's head.
    fn opened(&mut self, path: &Path, store: &Store) {
        self.0.insert(head(path), store.state().clone());
    }

    fn execute(&mut self, path: &Path, store: &mut Store, id: &str, command: Command) {
        let outcome = store
            .execute(id, &command, &command, 1_000)
            .unwrap()
            .outcome;
        // Nothing of the outcome: an error can quote what was refused.
        assert!(
            !matches!(outcome, Outcome::Error { .. }),
            "{id} was refused"
        );
        // Each event the coordinator committed, folded onto the state it held
        // before: the state at every sequence, not only after each command.
        let (&last, before) = self.0.last_key_value().unwrap();
        let mut state = before.clone();
        let events = store.take_tapped();
        for (offset, event) in events.iter().enumerate() {
            apply(&mut state, event).unwrap();
            self.0.insert(last + 1 + offset as u64, state.clone());
        }
        assert_eq!(&state, store.state(), "{id}: the fold is the live state");
        assert_eq!(head(path), last + events.len() as u64, "{id}");
    }
}

/// Two sessions in one workspace, and the coordinator restarted halfway:
/// registrations, an intent, an admission, a note, a message, then in the
/// second generation both registered again, an intent ended and an admission.
fn two_sessions(path: &Path, wall: &Arc<AtomicU64>) -> Run {
    let mut run = Run::default();
    let mut store = open(path, wall);
    run.opened(path, &store);
    let session = |id: &str| Command::SessionRegister {
        session_id: id.into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };
    let steps = [
        (
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/test-workspace".into(),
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
        run.execute(path, &mut store, id, command);
    }
    drop(store);
    let mut store = open(path, wall);
    run.opened(path, &store);
    run.execute(path, &mut store, "a2", session("claude-code.alice"));
    run.execute(
        path,
        &mut store,
        "e",
        Command::IntentEnd {
            session_id: "claude-code.alice".into(),
        },
    );
    run.execute(path, &mut store, "b2", session("codex.bob"));
    run.execute(
        path,
        &mut store,
        "l2",
        Command::Admit {
            session_id: "codex.bob".into(),
            paths: vec!["src/login.rs".into()],
            ttl_ms: 60_000,
        },
    );
    run
}

/// The store's database file and its write-ahead log, by name, with each
/// one's size and the SHA-256 of its bytes: what holds the store's content.
/// The `-shm` file is SQLite's index of the log, which any reader, even a
/// read-only one, creates or updates to take its read lock.
fn content(directory: &Path) -> BTreeMap<String, (usize, String)> {
    ["state.sqlite3", "state.sqlite3-wal"]
        .into_iter()
        .filter_map(|name| {
            let bytes = fs::read(directory.join(name)).ok()?;
            let digest = langspan::store::chain::link("", &String::from_utf8_lossy(&bytes));
            Some((name.to_string(), (bytes.len(), digest)))
        })
        .collect()
}

/// Every file the store left in `directory` is owner-only, whichever
/// process created it.
fn owner_only(directory: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let modes: BTreeMap<String, String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, format!("{mode:o}"))
        })
        .collect();
    assert!(modes.values().all(|mode| mode == "600"), "{modes:?}");
}

#[test]
fn replay_at_every_sequence_of_a_two_session_run_gives_the_state_the_coordinator_held() {
    let directory = Directory::new();
    let run = two_sessions(&directory.store(), &Arc::new(AtomicU64::new(START_MS)));
    assert!(run.0.len() > 12, "{} states", run.0.len());
    for (&seq, state) in &run.0 {
        let (at, replayed) = state_at(&directory.store(), Some(seq)).unwrap();
        assert_eq!(at, seq);
        assert!(replayed == *state, "the replay at {seq} differs");
    }
    let (&last, state) = run.0.last_key_value().unwrap();
    assert_eq!(
        state_at(&directory.store(), None).unwrap(),
        (last, state.clone())
    );
}

#[test]
fn replay_writes_nothing_to_the_store_closed_or_open() {
    let directory = Directory::new();
    let wall = Arc::new(AtomicU64::new(START_MS));
    let run = two_sessions(&directory.store(), &wall);
    let middle = *run.0.keys().nth(run.0.len() / 2).unwrap();
    let before = content(&directory.0);
    assert!(!before.contains_key("state.sqlite3-wal"), "{before:?}");
    state_at(&directory.store(), Some(middle)).unwrap();
    state_at(&directory.store(), None).unwrap();
    // A read-only reader may leave an empty log behind, never a frame.
    let after = content(&directory.0);
    assert_eq!(
        after["state.sqlite3"], before["state.sqlite3"],
        "replay changed a closed store"
    );
    assert!(
        after
            .get("state.sqlite3-wal")
            .is_none_or(|(size, _)| *size == 0),
        "{after:?}"
    );
    owner_only(&directory.0);
    // While the coordinator holds the store open, with its WAL file present.
    let store = open(&directory.store(), &wall);
    let before = content(&directory.0);
    state_at(&directory.store(), Some(middle)).unwrap();
    assert_eq!(
        content(&directory.0),
        before,
        "replay changed an open store"
    );
    drop(store);
    owner_only(&directory.0);
    // And the log still checks to its head.
    assert!(
        langspan::store::chain::verify(&directory.store())
            .unwrap()
            .ok
    );
}

#[test]
fn replay_names_the_range_it_can_rebuild() {
    let directory = Directory::new();
    let path = directory.store();
    let error = state_at(&path, None).unwrap_err().to_string();
    assert!(error.contains("no coordination store"), "{error}");
    let wall = Arc::new(AtomicU64::new(START_MS));
    let run = two_sessions(&path, &wall);
    let last = *run.0.keys().last().unwrap();
    let error = state_at(&path, Some(last + 1)).unwrap_err().to_string();
    assert_eq!(
        error,
        format!("the event log ends at event {last}; ask for --at {last} or less")
    );
    // After a compaction the log starts at its snapshot: the state from
    // there on is still the one the coordinator held, and before it is
    // refused, not guessed.
    wall.store(START_MS + 30 * DAY_MS, Ordering::Relaxed);
    let mut store = open(&path, &wall);
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("expected a compaction report");
    };
    let snapshot = report.snapshot_seq.unwrap();
    assert!(report.events > 0 && snapshot > 2, "{report:?}");
    drop(store);
    for (&seq, state) in run.0.range(snapshot..) {
        assert!(state_at(&path, Some(seq)).unwrap().1 == *state, "at {seq}");
    }
    let error = state_at(&path, Some(snapshot - 1)).unwrap_err().to_string();
    assert_eq!(
        error,
        format!(
            "the events up to {snapshot} were removed by compaction; replay can rebuild event {snapshot} and later"
        )
    );
}

fn session(id: &str) -> Command {
    Command::SessionRegister {
        session_id: id.into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    }
}

fn workspace() -> Command {
    Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: "/test-workspace".into(),
    }
}

fn intent(session_id: &str) -> Command {
    Command::IntentSet {
        session_id: session_id.into(),
        paths: vec!["src/api.rs".into()],
        summary: "change the session handler".into(),
    }
}

#[test]
fn replay_of_a_log_compacted_to_its_snapshot_rebuilds_the_snapshot() {
    let directory = Directory::new();
    let path = directory.store();
    let wall = Arc::new(AtomicU64::new(START_MS));
    let mut run = Run::default();
    let mut store = open(&path, &wall);
    run.opened(&path, &store);
    run.execute(&path, &mut store, "w", workspace());
    run.execute(&path, &mut store, "a", session("claude-code.alice"));
    run.execute(&path, &mut store, "i", intent("claude-code.alice"));
    // Compacted without a restart, so no later event is written: only the
    // snapshot and the generation's start, before it, are left.
    wall.store(START_MS + 30 * DAY_MS, Ordering::Relaxed);
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("expected a compaction report");
    };
    drop(store);
    let (&last, state) = run.0.last_key_value().unwrap();
    assert_eq!(report.snapshot_seq, Some(last), "{report:?}");
    assert!(head(&path) < last, "an event after the snapshot was left");
    let (at, replayed) = state_at(&path, None).unwrap();
    assert_eq!(at, last);
    assert!(replayed == *state, "the default replay differs");
    let (at, replayed) = state_at(&path, Some(last)).unwrap();
    assert_eq!(at, last);
    assert!(replayed == *state, "the replay at the snapshot differs");
    let error = state_at(&path, Some(last + 1)).unwrap_err().to_string();
    assert_eq!(
        error,
        format!("the event log ends at event {last}; ask for --at {last} or less")
    );
}

#[test]
fn a_named_session_is_not_told_of_work_from_before_a_restart() {
    let directory = Directory::new();
    let path = directory.store();
    let wall = Arc::new(AtomicU64::new(START_MS));
    let mut run = Run::default();
    let mut store = open(&path, &wall);
    run.opened(&path, &store);
    run.execute(&path, &mut store, "w", workspace());
    run.execute(&path, &mut store, "a", session("claude-code.alice"));
    run.execute(&path, &mut store, "i", intent("claude-code.alice"));
    drop(store);
    // After the restart only bob registers again: alice's session and
    // intent are still in the state, from the generation before.
    let mut store = open(&path, &wall);
    run.opened(&path, &store);
    run.execute(&path, &mut store, "b", session("codex.bob"));
    drop(store);
    let (at, state) = state_at(&path, None).unwrap();
    assert!(state.sessions().contains_key("claude-code.alice"));
    assert!(!state.intents().is_empty());
    let told = Told::of(&state, at, Some("codex.bob")).unwrap();
    assert_eq!(
        told.text(),
        format!(
            "at event {at}, as told to codex session bob in workspace work\n\
             peers: none\n\
             admissions: none\n\
             intents: none\n\
             notes: none\n\
             messages pending: none"
        )
    );
    // With no session named, everything the state holds is listed.
    let all = Told::of(&state, at, None).unwrap().text();
    assert!(all.contains("claude-code session alice: \""), "{all}");
}

#[test]
fn what_a_session_was_told_is_its_peers_admissions_intents_notes_and_messages() {
    let directory = Directory::new();
    let run = two_sessions(&directory.store(), &Arc::new(AtomicU64::new(START_MS)));
    // Just after the message, before the restart: alice holds src/api.rs
    // with an intent, and bob has not yet read her message.
    let (&at, _) = run
        .0
        .iter()
        .find(|(_, state)| state.messages().values().any(|held| !held.is_empty()))
        .unwrap();
    let (at, state) = state_at(&directory.store(), Some(at)).unwrap();
    let told = Told::of(&state, at, Some("codex.bob")).unwrap();
    let json = serde_json::to_value(&told).unwrap();
    assert_eq!(json["at"], at);
    assert_eq!(json["session"], "codex.bob");
    assert_eq!(json["admissions"][0]["paths"][0], "src/api.rs");
    assert_eq!(
        json["messages"][0]["text"],
        "refresh now returns a new token"
    );
    assert_eq!(
        told.text(),
        format!(
            "at event {at}, as told to codex session bob in workspace work\n\
             peers: claude-code session alice\n\
             admissions: claude-code session alice editing src/api.rs\n\
             intents: claude-code session alice: \"change the session handler\" (src/api.rs)\n\
             notes: \"login tests expect the old refresh\" (src/login.rs)\n\
             messages pending: from claude-code session alice: \"refresh now returns a new token\" (src/api.rs)"
        )
    );
    // Alice is not owed her own message, and sees bob as her peer.
    let told = Told::of(&state, at, Some("claude-code.alice")).unwrap();
    assert!(
        told.text().ends_with("messages pending: none"),
        "{}",
        told.text()
    );
    assert!(
        told.text().contains("peers: codex session bob\n"),
        "{}",
        told.text()
    );
    assert!(
        told.text().contains("admissions: none\n"),
        "{}",
        told.text()
    );
    let error = Told::of(&state, at, Some("gemini.nobody"))
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        format!(
            "no session gemini.nobody was registered at event {at}; leave out --session to list them all"
        )
    );
}

/// One run, shared by the property cases: building it is what costs.
fn shared_run() -> &'static (Directory, Run) {
    static RUN: OnceLock<(Directory, Run)> = OnceLock::new();
    RUN.get_or_init(|| {
        let directory = Directory::new();
        let run = two_sessions(&directory.store(), &Arc::new(AtomicU64::new(START_MS)));
        (directory, run)
    })
}

proptest! {
    // A failure prints its input; no regressions file is written.
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

    /// At a random sequence, replaying the whole log there, and replaying
    /// a copy of the log truncated there to its end, both give the state
    /// the coordinator held at that sequence.
    #[test]
    fn replay_at_a_random_sequence_is_the_truncated_log_replayed(pick in any::<prop::sample::Index>()) {
        let (directory, run) = shared_run();
        let (&seq, state) = run.0.iter().nth(pick.index(run.0.len())).unwrap();
        prop_assert!(state_at(&directory.store(), Some(seq)).unwrap().1 == *state);
        let copy = Directory::new();
        fs::copy(directory.store(), copy.store()).unwrap();
        Connection::open(copy.store())
            .unwrap()
            .execute("DELETE FROM events WHERE seq > ?1", [seq as i64])
            .unwrap();
        let (at, truncated) = state_at(&copy.store(), None).unwrap();
        prop_assert_eq!(at, seq);
        prop_assert!(truncated == *state);
    }
}

/// The command as a person runs it: the exit code and the line printed on
/// a refusal are its interface, so this runs the binary.
#[test]
fn the_replay_command_prints_what_a_session_was_told_and_refuses_a_sequence_past_the_end() {
    let directory = Directory::new();
    let run = two_sessions(&directory.store(), &Arc::new(AtomicU64::new(START_MS)));
    let last = *run.0.keys().last().unwrap();
    let langspan = |arguments: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(arguments)
            .arg("--state-dir")
            .arg(&directory.0)
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap()
    };
    let output = langspan(&[
        "replay",
        "--at",
        &last.to_string(),
        "--session",
        "codex.bob",
    ]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.starts_with(&format!("at event {last}, as told to codex session bob")),
        "{text}"
    );
    let output = langspan(&["replay", "--json"]);
    assert!(output.status.success(), "{output:?}");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["at"], last);
    let output = langspan(&["replay", "--at", &(last + 1).to_string()]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains(&format!("the event log ends at event {last}")),
        "{error}"
    );
}
