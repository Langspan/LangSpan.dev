//! Retention for the event log (ADR 0025, J7): compaction into a snapshot,
//! with real SQLite files, real daemons and the real CLI.

use langspan::store::Store;
use langspan_core::{
    Command, CompactionReport, LivenessStatus, Outcome, ProcessIdentity, SnapshotRecord, State,
};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::support;

const DAY_MS: u64 = 86_400_000;
/// 1 January 2026, as the wall clock the generated history starts at.
const START_MS: u64 = 1_767_225_600_000;

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = support::scratch_dir("ls-retention");
        Self(path)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A wall clock a test moves by hand.
#[derive(Clone)]
struct Wall(Arc<AtomicU64>);

impl Wall {
    fn at(ms: u64) -> Self {
        Self(Arc::new(AtomicU64::new(ms)))
    }
    fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::Relaxed);
    }
    fn now(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
    fn open(&self, path: &Path) -> Store {
        let wall = self.0.clone();
        Store::open_with_wall_clock(path, Box::new(move || wall.load(Ordering::Relaxed))).unwrap()
    }
}

fn run(store: &mut Store, id: &str, command: Command, now: u64) -> langspan::store::Execution {
    store.execute(id, &command, &command, now).unwrap()
}

fn report(outcome: Outcome) -> CompactionReport {
    match outcome {
        Outcome::Compaction { report } => report,
        other => panic!("expected a compaction report, got {other:?}"),
    }
}

fn count(path: &Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// A byte-for-byte copy of the database, taken through SQLite.
fn copy(from: &Path, to: &Path) {
    Connection::open(from)
        .unwrap()
        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
}

/// Compare two states field by field, naming the first field that differs.
fn assert_same_state(left: &State, right: &State) {
    let generation = |state: &State| state.clock_anchor().map(|anchor| anchor.generation);
    assert_eq!(
        generation(left),
        generation(right),
        "state field clock_anchor differs"
    );
    assert_eq!(
        left.refusals(),
        right.refusals(),
        "state field refusals differs"
    );
    assert_eq!(
        left.path_refusals(),
        right.path_refusals(),
        "state field path_refusals differs"
    );
    let mut unanchored = serde_json::to_value(SnapshotRecord::of(right)).unwrap();
    unanchored["clock_anchor"] = serde_json::to_value(left.clock_anchor()).unwrap();
    let unanchored = serde_json::from_value::<SnapshotRecord>(unanchored)
        .unwrap()
        .into_state();
    assert!(
        *left == unanchored,
        "the states differ in a field that is not serialised"
    );
    let (serde_json::Value::Object(left), serde_json::Value::Object(right)) = (
        serde_json::to_value(left).unwrap(),
        serde_json::to_value(right).unwrap(),
    ) else {
        panic!("a state is not a JSON object");
    };
    let keys: std::collections::BTreeSet<_> = left.keys().chain(right.keys()).collect();
    for key in keys {
        assert_eq!(left.get(key), right.get(key), "state field {key} differs");
    }
}

/// A small deterministic generator, so a failing seed can be run again.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// Generates coordination history: sessions admitting and completing
/// files, intents, notes, messages and their acknowledgements, and
/// branch changes, with the wall clock advancing between them.
struct History {
    random: Random,
    step: u64,
    leases: Vec<(String, String)>,
    messages: Vec<(String, String)>,
}

const SESSIONS: [&str; 3] = ["alice", "bob", "carol"];

impl History {
    fn new(seed: u64) -> Self {
        Self {
            random: Random(seed | 1),
            step: 0,
            leases: Vec::new(),
            messages: Vec::new(),
        }
    }

    fn setup(store: &mut Store) {
        run(
            store,
            "workspace",
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: "/retention-workspace".into(),
            },
            0,
        );
        for session in SESSIONS {
            run(
                store,
                &format!("register-{session}"),
                Command::SessionRegister {
                    session_id: session.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false,
                },
                0,
            );
        }
    }

    /// One more operation, at monotonic time `step` seconds.
    fn step(&mut self, store: &mut Store) {
        self.step += 1;
        let now = self.step * 1000;
        let id = format!("op-{}", self.step);
        let session = SESSIONS[self.random.below(3) as usize].to_owned();
        let path = format!("src/file{}.rs", self.random.below(8));
        match self.random.below(8) {
            0 | 1 => {
                let execution = run(
                    store,
                    &id,
                    Command::Admit {
                        session_id: session,
                        paths: vec![path],
                        ttl_ms: 60_000,
                    },
                    now,
                );
                if let Outcome::Admitted { lease } = execution.outcome {
                    self.leases.push((lease.lease_id, lease.session_id));
                }
            }
            2 if !self.leases.is_empty() => {
                let (lease, holder) = self
                    .leases
                    .remove(self.random.below(self.leases.len() as u64) as usize);
                run(
                    store,
                    &id,
                    Command::Complete {
                        session_id: holder,
                        lease_id: lease,
                    },
                    now,
                );
            }
            3 => {
                run(
                    store,
                    &id,
                    Command::IntentSet {
                        ttl_ms: None,
                        session_id: session,
                        paths: vec![path],
                        summary: format!("work item {}", self.step),
                    },
                    now,
                );
            }
            4 => {
                run(
                    store,
                    &id,
                    Command::Remember {
                        workspace_id: "w".into(),
                        author: Some(session),
                        text: format!("note {}", self.step),
                        paths: vec![path],
                        symbol: None,
                        tags: Vec::new(),
                    },
                    now,
                );
            }
            5 => {
                let to = SESSIONS[self.random.below(3) as usize];
                if to != session
                    && let Outcome::MessageSent { message, .. } = run(
                        store,
                        &id,
                        Command::SendMessage {
                            workspace_id: "w".into(),
                            from: Some(session),
                            to: Some(to.into()),
                            text: format!("message {}", self.step),
                            paths: Vec::new(),
                            to_paths: Vec::new(),
                            to_symbol: None,
                            sender_source: None,
                            now: false,
                        },
                        now,
                    )
                    .outcome
                {
                    self.messages.push((to.into(), message.message_id));
                }
            }
            6 if !self.messages.is_empty() => {
                let (to, message) = self.messages.remove(0);
                run(
                    store,
                    &id,
                    Command::AckMessage {
                        session_id: to,
                        message_id: message,
                        pushed: false,
                    },
                    now,
                );
            }
            _ => {
                run(
                    store,
                    &id,
                    Command::ObserveWorkspaceGit {
                        workspace_id: "w".into(),
                        repository_id: "repo".into(),
                        branch_ref: Some(format!("refs/heads/topic-{}", self.step)),
                    },
                    now,
                );
            }
        }
        store.refresh(now).unwrap();
    }

    /// `days` days of history, `per_day` operations a day.
    fn days(&mut self, store: &mut Store, wall: &Wall, days: u64, per_day: u64) {
        for _ in 0..days {
            for _ in 0..per_day {
                self.step(store);
                wall.set(wall.now() + DAY_MS / per_day);
            }
        }
    }
}

#[test]
fn a_dry_run_deletes_nothing_and_an_applied_one_deletes_what_it_reported() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    History::new(7).days(&mut store, &wall, 120, 10);
    let (events, receipts) = (count(&path, "events"), count(&path, "receipts"));

    let dry = report(store.compact(90, false).unwrap());
    assert!(!dry.applied);
    assert!(dry.events > 0 && dry.receipts > 0, "{dry:?}");
    assert!(dry.bytes > 0);
    assert_eq!(dry.cutoff_ms, wall.now() - 90 * DAY_MS);
    assert_eq!(count(&path, "events"), events, "a dry run deleted events");
    assert_eq!(
        count(&path, "receipts"),
        receipts,
        "a dry run deleted receipts"
    );
    assert_eq!(count(&path, "snapshots"), 0, "a dry run wrote a snapshot");

    let applied = report(store.compact(90, true).unwrap());
    assert!(applied.applied);
    assert_eq!(
        (applied.events, applied.receipts, applied.snapshot_seq),
        (dry.events, dry.receipts, dry.snapshot_seq)
    );
    assert_eq!(count(&path, "events"), events - dry.events as i64);
    assert_eq!(count(&path, "receipts"), receipts - dry.receipts as i64);
    assert_eq!(count(&path, "snapshots"), 1);
    let oldest: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT min(recorded_at_ms) FROM receipts", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(oldest as u64 >= dry.cutoff_ms);

    let again = report(store.compact(90, true).unwrap());
    assert_eq!((again.events, again.receipts), (0, 0), "{again:?}");
}

#[test]
fn state_after_restart_equals_the_state_before_compaction_field_by_field() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let untouched = directory.file("untouched.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    let mut history = History::new(11);
    history.days(&mut store, &wall, 100, 12);
    let before = store.state().clone();
    drop(store);
    copy(&path, &untouched);

    let mut store = wall.open(&path);
    let applied = report(store.compact(30, true).unwrap());
    assert!(applied.events > 0, "{applied:?}");
    drop(store);

    drop(wall.open(&untouched));
    let compacted = wall.open(&path);
    let full = wall.open(&untouched);
    assert_same_state(compacted.state(), full.state());
    assert_eq!(compacted.state().generation(), before.generation() + 2);
    assert_eq!(compacted.state().notes(), before.notes());
    assert_eq!(compacted.state().messages(), before.messages());

    let (mut compacted, mut full) = (compacted, full);
    let (mut twin, mut other) = (History::new(13), History::new(13));
    twin.step = history.step;
    other.step = history.step;
    for _ in 0..200 {
        twin.step(&mut compacted);
        other.step(&mut full);
        wall.set(wall.now() + DAY_MS / 4);
    }
    assert!(report(compacted.compact(7, true).unwrap()).events > 0);
    drop(compacted);
    drop(full);
    assert_same_state(wall.open(&path).state(), wall.open(&untouched).state());
}

#[test]
fn a_snapshot_with_versioned_keys_compacts_to_the_same_state_without_them() {
    let directory = Directory::new();
    let paths = [
        directory.file("keys.sqlite3"),
        directory.file("plain.sqlite3"),
    ];
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&paths[0]);
    History::setup(&mut store);
    History::new(11).days(&mut store, &wall, 40, 12);
    assert!(report(store.compact(30, true).unwrap()).events > 0);
    drop(store);
    copy(&paths[0], &paths[1]);
    let units = serde_json::json!({"clock": 1, "bases": {}, "records": {"w": [{
        "author": "bob", "hash": "1".repeat(64), "kind": "body_edit", "version": 1,
        "key": {"type": "symbol", "path": "src/file1.rs", "symbol": ["parse"]}}]}});
    let held = |path: &Path| {
        let sql = "SELECT count(*) FROM snapshots WHERE json_type(state_json, '$.units') NOT NULL";
        let connection = Connection::open(path).unwrap();
        let count: i64 = connection.query_row(sql, [], |row| row.get(0)).unwrap();
        count
    };
    let add = "UPDATE snapshots SET state_json = json_set(state_json, '$.units', json(?1))";
    let connection = Connection::open(&paths[0]).unwrap();
    connection.execute(add, [units.to_string()]).unwrap();
    drop(connection);
    assert!(held(&paths[0]) > 0);

    let mut stores = paths.each_ref().map(|path| wall.open(path));
    assert_same_state(stores[0].state(), stores[1].state());
    for store in &mut stores {
        assert!(report(store.compact(7, true).unwrap()).events > 0);
    }
    drop(stores);
    assert_eq!(held(&paths[0]), 0);
    let [keys, plain] = paths.each_ref().map(|path| wall.open(path));
    assert_same_state(keys.state(), plain.state());
}

#[test]
fn an_unread_message_outlives_the_log_and_does_not_hold_it_back() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    for (n, session) in SESSIONS.iter().enumerate() {
        let alive = Command::ObserveSessionLiveness {
            session_id: (*session).into(),
            process: ProcessIdentity {
                pid: 100 + n as u32,
                start_token: "start".into(),
            },
            status: LivenessStatus::Alive,
        };
        run(&mut store, &format!("alive-{n}"), alive, 0);
    }
    let send = |to: Option<&str>| Command::SendMessage {
        workspace_id: "w".into(),
        from: Some(SESSIONS[0].into()),
        to: to.map(str::to_owned),
        text: "read me".into(),
        paths: Vec::new(),
        to_paths: Vec::new(),
        to_symbol: None,
        sender_source: None,
        now: false,
    };
    run(&mut store, "one", send(Some(SESSIONS[1])), 0);
    run(&mut store, "all", send(None), 0);
    let sent = count(&path, "events");
    wall.set(wall.now() + 20 * DAY_MS);
    History::new(3).days(&mut store, &wall, 20, 4);
    let done = report(store.compact(7, true).unwrap());
    assert!(
        done.events as i64 >= sent,
        "held back by a message: {done:?}"
    );
    drop(store);
    let mut store = wall.open(&path);
    let now = 1_000_000;
    for (n, session) in SESSIONS.iter().enumerate().skip(1) {
        let register = Command::SessionRegister {
            session_id: (*session).into(),
            workspace_id: "w".into(),
            parent: None,
            headless: false,
        };
        run(&mut store, &format!("r{n}"), register, now);
        let mut heard = Vec::new();
        for round in 0.. {
            let brief = Command::Brief {
                session_id: (*session).into(),
                max_peers: 4,
                deliver: true,
                mid_turn: false,
                recent: false,
                recent_window_ms: None,
                mcp: false,
                left: Vec::new(),
                changes_only: false,
                confirm: false,
                confirm_messages: false,
                confirm_inflight: false,
            };
            let id = format!("b{n}-{round}");
            let outcome = run(&mut store, &id, brief, now).outcome;
            let Outcome::Briefing { briefing } = outcome else {
                panic!("{session} has no briefing");
            };
            if briefing.messages.is_empty() {
                break;
            }
            heard.extend(briefing.messages.into_iter().map(|m| m.message_id));
        }
        heard.retain(|id| ["one", "all"].contains(&id.as_str()));
        let owed: &[&str] = if n == 1 { &["one", "all"] } else { &["all"] };
        assert_eq!(heard, owed, "{session}");
        if n == 1 {
            let withdrawn = directory.file("withdrawn.sqlite3");
            copy(&path, &withdrawn);
            let command = Command::RetractMessage {
                workspace_id: "w".into(),
                from: None,
                message_id: Some("all".into()),
                sender_source: Some("terminal".into()),
            };
            let told = run(&mut wall.open(&withdrawn), "withdraw", command, now).outcome;
            let Outcome::MessageRetracted {
                told_to_disregard, ..
            } = told
            else {
                panic!("{told:?}")
            };
            assert_eq!(told_to_disregard, [*session]);
        }
    }
}

/// The property: for random histories and random retention windows,
/// repeated compactions never change the state a start recovers.
#[test]
fn snapshot_plus_tail_replay_equals_full_replay_for_random_histories() {
    for seed in [1u64, 2, 3, 5, 8, 13, 21, 34] {
        let directory = Directory::new();
        let path = directory.file("compacted.sqlite3");
        let full = directory.file("full.sqlite3");
        let wall = Wall::at(START_MS);
        let mut compacted = wall.open(&path);
        let mut uncompacted = wall.open(&full);
        History::setup(&mut compacted);
        History::setup(&mut uncompacted);
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (mut left, mut right) = (History::new(seed), History::new(seed));
        for round in 0..6 {
            let steps = 20 + random.below(60);
            for _ in 0..steps {
                left.step(&mut compacted);
                right.step(&mut uncompacted);
                wall.set(wall.now() + random.below(2 * DAY_MS));
            }
            let keep = 7 + random.below(30) as u32;
            let outcome = compacted.compact(keep, true).unwrap();
            assert!(
                matches!(outcome, Outcome::Compaction { .. }),
                "seed {seed} round {round}: {outcome:?}"
            );
            drop(compacted);
            drop(uncompacted);
            compacted = wall.open(&path);
            uncompacted = wall.open(&full);
            assert_same_state(compacted.state(), uncompacted.state());
        }
    }
}

#[test]
fn an_admission_open_at_compaction_is_never_cut_and_stays_valid_within_its_ttl() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    let mut history = History::new(3);
    history.days(&mut store, &wall, 20, 5);
    let now = history.step * 1000 + 1000;
    let lease = match run(
        &mut store,
        "long-admission",
        Command::Admit {
            session_id: "alice".into(),
            paths: vec!["src/held.rs".into()],
            ttl_ms: 60_000,
        },
        now,
    )
    .outcome
    {
        Outcome::Admitted { lease } => lease,
        other => panic!("admission refused: {other:?}"),
    };
    let granted_at: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT max(seq) FROM events WHERE json_extract(event_json, '$.type') = 'lease_granted'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    wall.set(wall.now() + 120 * DAY_MS);
    for _ in 0..20 {
        history.step(&mut store);
    }
    assert!(
        store.state().leases()[&lease.lease_id].status == langspan_core::LeaseStatus::Active,
        "the admission closed before the compaction"
    );

    let compaction = report(store.compact(30, true).unwrap());
    assert_eq!(compaction.snapshot_seq, Some(granted_at as u64 - 1));
    let held = compaction
        .held_by
        .expect("the compaction says what held it");
    assert!(held.contains(&lease.lease_id), "{held}");
    assert_eq!(
        count_where(&path, "seq = ?1", granted_at),
        1,
        "the admission's grant was deleted"
    );

    let at = history.step * 1000 + 500;
    let held = &store.state().leases()[&lease.lease_id];
    assert_eq!(held.status, langspan_core::LeaseStatus::Active);
    assert_eq!(held.generation, store.state().generation());
    assert!(held.expires_at_ms > at);
    let peer = run(
        &mut store,
        "peer-admission",
        Command::Admit {
            session_id: "bob".into(),
            paths: vec!["src/held.rs".into()],
            ttl_ms: 60_000,
        },
        at,
    );
    assert!(
        matches!(peer.outcome, Outcome::Conflict { .. }),
        "{:?}",
        peer.outcome
    );
    let completed = store
        .execute(
            "complete-long-admission",
            &Command::Complete {
                session_id: "alice".into(),
                lease_id: lease.lease_id.clone(),
            },
            &Command::Complete {
                session_id: "alice".into(),
                lease_id: lease.lease_id.clone(),
            },
            at,
        )
        .unwrap();
    assert!(
        matches!(completed.outcome, Outcome::Completed { .. }),
        "{:?}",
        completed.outcome
    );
    assert_eq!(completed.lease_valid, Some(false), "completed, so released");

    let next = report(store.compact(30, true).unwrap());
    assert!(next.held_by.is_none() || !next.held_by.unwrap().contains(&lease.lease_id));
    assert_eq!(count_where(&path, "seq = ?1", granted_at), 0);
}

fn count_where(path: &Path, condition: &str, value: i64) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(
            &format!("SELECT count(*) FROM events WHERE {condition}"),
            [value],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn an_open_admission_is_valid_after_compaction_within_its_ttl() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    let mut history = History::new(4);
    history.days(&mut store, &wall, 60, 5);
    let now = history.step * 1000 + 1000;
    let Outcome::Admitted { lease } = run(
        &mut store,
        "fresh-admission",
        Command::Admit {
            session_id: "bob".into(),
            paths: vec!["src/fresh.rs".into()],
            ttl_ms: 60_000,
        },
        now,
    )
    .outcome
    else {
        panic!("admission refused");
    };
    assert!(report(store.compact(7, true).unwrap()).events > 0);
    let refused = run(
        &mut store,
        "conflicting",
        Command::Admit {
            session_id: "carol".into(),
            paths: vec!["src/fresh.rs".into()],
            ttl_ms: 60_000,
        },
        now + 1000,
    );
    assert!(
        matches!(refused.outcome, Outcome::Conflict { .. }),
        "{:?}",
        refused.outcome
    );
    let retry = run(
        &mut store,
        "fresh-admission",
        Command::Admit {
            session_id: "bob".into(),
            paths: vec!["src/fresh.rs".into()],
            ttl_ms: 60_000,
        },
        now + 2000,
    );
    assert!(retry.replayed);
    assert_eq!(
        retry.lease_valid,
        Some(true),
        "the admission is still valid"
    );
    let _ = lease;
}

#[test]
fn a_retry_within_the_window_is_answered_and_one_after_it_is_a_new_request() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    let note = |text: &str| Command::Remember {
        workspace_id: "w".into(),
        author: None,
        text: text.into(),
        paths: Vec::new(),
        symbol: None,
        tags: Vec::new(),
    };
    let old = run(&mut store, "old-note", note("old"), 1000);
    wall.set(START_MS + 80 * DAY_MS);
    let recent = run(&mut store, "recent-note", note("recent"), 2000);
    wall.set(START_MS + 100 * DAY_MS);
    report(store.compact(30, true).unwrap());

    let again = run(&mut store, "recent-note", note("recent"), 3000);
    assert!(again.replayed, "a retry within the window was not answered");
    assert_eq!(again.outcome, recent.outcome);

    let reused = run(&mut store, "recent-note", note("something else"), 3500);
    assert!(
        matches!(reused.outcome, Outcome::Error { ref code, .. } if code == "request_id_conflict"),
        "{:?}",
        reused.outcome
    );

    let after = run(&mut store, "old-note", note("old"), 4000);
    assert!(!after.replayed, "a retry after the window was answered");
    let _ = old;
    let free = run(&mut store, "older-note", note("first"), 4500);
    wall.set(wall.now() + 40 * DAY_MS);
    report(store.compact(30, true).unwrap());
    let renewed = run(&mut store, "older-note", note("second"), 5000);
    assert!(!renewed.replayed);
    assert!(
        matches!(renewed.outcome, Outcome::Remembered { .. }),
        "{:?} after {:?}",
        renewed.outcome,
        free.outcome
    );
}

#[test]
fn a_snapshot_that_differs_from_full_replay_aborts_with_nothing_deleted() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    History::new(9).days(&mut store, &wall, 60, 5);
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO events(event_json, recorded_at_ms) VALUES (?1, ?2)",
            [
                r#"{"type":"intent_ended","session_id":"alice"}"#.to_string(),
                wall.now().to_string(),
            ],
        )
        .unwrap();
    let (events, receipts) = (count(&path, "events"), count(&path, "receipts"));
    match store.compact(7, true).unwrap() {
        Outcome::Error { code, message } => {
            assert_eq!(code, "snapshot_mismatch");
            assert!(message.contains("intents"), "{message}");
            assert!(message.contains("nothing was deleted"), "{message}");
        }
        other => panic!("a differing snapshot was accepted: {other:?}"),
    }
    assert_eq!(count(&path, "events"), events);
    assert_eq!(count(&path, "receipts"), receipts);
    assert_eq!(count(&path, "snapshots"), 0);
}

#[test]
fn a_window_outside_its_bounds_is_refused() {
    let directory = Directory::new();
    let mut store = Wall::at(START_MS).open(&directory.file("state.sqlite3"));
    for days in [0, 6, 3651] {
        assert!(
            matches!(
                store.compact(days, false).unwrap(),
                Outcome::Error { ref code, .. } if code == "invalid_retention"
            ),
            "{days} days accepted"
        );
    }
    assert!(matches!(
        store.compact(7, false).unwrap(),
        Outcome::Compaction { .. }
    ));
}

#[cfg(unix)]
mod daemon {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command as Process, Output, Stdio};
    use std::time::{Duration, Instant};

    struct Daemon {
        directory: Directory,
        child: Option<Child>,
    }

    impl Daemon {
        /// A state directory holding `days` of generated history that ends
        /// now on the real wall clock.
        fn with_history(days: u64, per_day: u64) -> Self {
            let directory = Directory::new();
            let state = directory.file("state");
            support::private_dir(&state);
            let path = state.join("state.sqlite3");
            let wall = Wall::at(langspan::store::wall_now_ms() - days * DAY_MS);
            let mut store = wall.open(&path);
            History::setup(&mut store);
            History::new(17).days(&mut store, &wall, days, per_day);
            drop(store);
            Connection::open(&path)
                .unwrap()
                .execute("DELETE FROM receipts WHERE request_id NOT LIKE 'op-%'", [])
                .unwrap();
            let daemon = Self {
                directory,
                child: None,
            };
            daemon.configure(r#"{"retention_days":3650}"#);
            for name in ["state.sqlite3", "state.sqlite3-wal", "state.sqlite3-shm"] {
                let file = state.join(name);
                if file.exists() {
                    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
                }
            }
            daemon
        }
        fn state(&self) -> PathBuf {
            self.directory.file("state")
        }
        fn database(&self) -> PathBuf {
            self.state().join("state.sqlite3")
        }
        fn configure(&self, json: &str) {
            let path = self.state().join("config.json");
            fs::write(&path, json).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fn start(&mut self, environment: &[(&str, &str)]) {
            self.start_with_stderr(environment, Stdio::null());
        }
        fn start_logged(&mut self, environment: &[(&str, &str)], log: &Path) {
            let file = fs::File::create(log).unwrap();
            self.start_with_stderr(environment, Stdio::from(file));
        }
        fn start_with_stderr(&mut self, environment: &[(&str, &str)], stderr: Stdio) {
            let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
            command
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state()))
                .stdout(Stdio::null())
                .stderr(stderr);
            for (key, value) in environment {
                command.env(key, value);
            }
            self.child = Some(command.spawn().unwrap());
            let deadline = Instant::now() + Duration::from_secs(20);
            while !self.cli(&["status", "--json"]).status.success() {
                assert!(Instant::now() < deadline, "daemon did not become ready");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        fn stop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        fn cli(&self, args: &[&str]) -> Output {
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .args(args)
                .arg("--state-dir")
                .arg(self.state())
                .env("LANGSPAN_AUTOSTART", "off")
                .output()
                .unwrap()
        }
        fn events(&self) -> i64 {
            count(&self.database(), "events")
        }
    }

    impl Drop for Daemon {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[test]
    fn the_cli_dry_run_reports_and_apply_compacts_months_of_history_in_a_real_daemon() {
        let mut daemon = Daemon::with_history(100, 10);
        daemon.start(&[]);
        daemon.configure(r#"{"owner_grants":true,"retention_days":3650}"#);
        let before = daemon.events();
        let before_dry = daemon.directory.file("before-dry.sqlite3");
        copy(&daemon.database(), &before_dry);

        let dry = daemon.cli(&["compact", "--keep-days", "90"]);
        let text = String::from_utf8_lossy(&dry.stdout);
        assert!(dry.status.success(), "{text}");
        assert!(text.contains("would delete"), "{text}");
        assert!(text.contains("dry run: add --apply to compact"), "{text}");
        assert!(text.contains("snapshot at seq"), "{text}");
        let database = daemon.database();
        assert_eq!(missing(&before_dry, &database, "events", "seq"), 0);
        assert_eq!(missing(&before_dry, &database, "receipts", "request_id"), 0);
        assert_eq!(count(&database, "snapshots"), 0);

        daemon.stop();
        let untouched = daemon.directory.file("untouched.sqlite3");
        copy(&daemon.database(), &untouched);
        let log = daemon.directory.file("daemon.log");
        daemon.start_logged(&[], &log);
        let applied = daemon.cli(&["compact", "--keep-days", "90", "--apply", "--json"]);
        assert!(
            applied.status.success(),
            "{}{}",
            String::from_utf8_lossy(&applied.stdout),
            String::from_utf8_lossy(&applied.stderr)
        );
        let reply: serde_json::Value = serde_json::from_slice(&applied.stdout).unwrap();
        let report: CompactionReport =
            serde_json::from_value(reply["outcome"]["report"].clone()).unwrap();
        assert!(report.applied && report.events > 0, "{report:?}");
        support::wait_until("the coordinator deleted", Duration::from_secs(20), || {
            let log = fs::read_to_string(&log).unwrap();
            log.contains("\"event\":\"compacted\"")
        });
        assert!(daemon.events() < before);

        daemon.stop();
        daemon.start(&[]);
        let status = daemon.cli(&["status", "--all", "--json"]);
        assert!(status.status.success());
        daemon.stop();

        let full = daemon.directory.file("full.sqlite3");
        copy(&daemon.database(), &full);
        let connection = Connection::open(&full).unwrap();
        connection
            .execute("ATTACH ?1 AS before", [untouched.to_str().unwrap()])
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO events(seq, event_json, recorded_at_ms)
                   SELECT seq, event_json, recorded_at_ms FROM before.events
                   WHERE seq NOT IN (SELECT seq FROM events);
                 DELETE FROM snapshots;
                 DETACH before;",
            )
            .unwrap();
        drop(connection);
        let wall = Wall::at(langspan::store::wall_now_ms());
        let compacted = wall.open(&daemon.database());
        let replayed = wall.open(&full);
        assert_same_state(compacted.state(), replayed.state());
    }

    /// Rows of `table` in `before` that `after` no longer holds.
    fn missing(before: &Path, after: &Path, table: &str, key: &str) -> i64 {
        let connection = Connection::open(after).unwrap();
        connection
            .execute("ATTACH ?1 AS before", [before.to_str().unwrap()])
            .unwrap();
        connection
            .query_row(
                &format!(
                    "SELECT count(*) FROM before.{table} WHERE {key} NOT IN (SELECT {key} FROM main.{table})"
                ),
                [],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[test]
    fn the_daemon_keeps_seven_days_unless_the_configuration_says_more() {
        for (configured, days) in [("{}", 7), (r#"{"retention_days":30}"#, 30)] {
            let mut daemon = Daemon::with_history(60, 10);
            daemon.configure(configured);
            daemon.start(&[]);
            let kept = |sql: &str| -> i64 {
                Connection::open(daemon.database())
                    .unwrap()
                    .query_row(sql, [], |row| row.get(0))
                    .unwrap()
            };
            let deadline = Instant::now() + Duration::from_secs(10);
            while count(&daemon.database(), "snapshots") == 0 {
                assert!(Instant::now() < deadline, "the daemon did not compact");
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(
                kept("SELECT (created_at_ms - cutoff_ms) / 86400000 FROM snapshots"),
                days
            );
            daemon.stop();
        }
    }

    #[test]
    fn a_running_daemon_makes_a_mostly_free_file_small() {
        let mut daemon = Daemon::with_history(5, 10);
        let database = daemon.database();
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "CREATE TABLE filler(b); INSERT INTO filler VALUES (zeroblob(4000000));
                 DROP TABLE filler; PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        let pages = || -> (i64, i64) {
            let connection = Connection::open(&database).unwrap();
            let number = |pragma| {
                connection
                    .pragma_query_value(None, pragma, |row| row.get(0))
                    .unwrap()
            };
            (number("freelist_count"), number("page_count"))
        };
        let (free, all) = pages();
        assert!(free * 2 > all, "{free} of {all} pages are free");
        daemon.start(&[]);
        support::wait_until("the file is small", Duration::from_secs(20), || {
            let (free, all) = pages();
            free * 5 <= all
        });
        daemon.stop();
        assert!(langspan::store::chain::verify(&database).unwrap().ok);
    }

    #[test]
    fn a_retention_window_under_a_week_is_refused() {
        let daemon = Daemon::with_history(1, 1);
        daemon.configure(r#"{"retention_days":6}"#);
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = command
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(daemon.state()))
            .output()
            .unwrap();
        assert!(!output.status.success(), "a 6-day window was accepted");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("retention_days 7..3650"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_daemon_killed_before_a_compaction_commits_leaves_the_previous_state() {
        let mut daemon = Daemon::with_history(120, 10);
        let untouched = daemon.directory.file("untouched.sqlite3");
        copy(&daemon.database(), &untouched);
        daemon.start(&[("LANGSPAN_TEST_COMPACT_GATE", "1")]);
        daemon.configure(r#"{"owner_grants":true,"retention_days":3650}"#);
        let mut compaction = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["compact", "--keep-days", "30", "--apply", "--state-dir"])
            .arg(daemon.state())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        support::fixture_entered(&daemon.state(), "compacting");
        let probe = Connection::open(daemon.database()).unwrap();
        probe.busy_timeout(Duration::ZERO).unwrap();
        let error = probe
            .execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
            .unwrap_err();
        assert_eq!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        drop(probe);
        daemon.stop();
        let _ = compaction.wait();

        let database = daemon.database();
        assert_eq!(count(&database, "snapshots"), 0);
        assert_eq!(missing(&untouched, &database, "events", "seq"), 0);
        assert_eq!(missing(&untouched, &database, "receipts", "request_id"), 0);
        drop(Wall::at(langspan::store::wall_now_ms()).open(&database));

        daemon.start(&[]);
        let applied = daemon.cli(&["compact", "--keep-days", "30", "--apply"]);
        assert!(applied.status.success());
        assert!(String::from_utf8_lossy(&applied.stdout).starts_with("deleting "));
        assert_eq!(count(&daemon.database(), "snapshots"), 1);
    }

    #[test]
    fn busy_owner_answers_with_coordination_unavailable_before_client_deadline() {
        let mut daemon = Daemon::with_history(120, 10);
        let log = daemon.directory.file("daemon.log");
        daemon
            .configure(r#"{"owner_grants":true,"request_timeout_ms":1500,"retention_days":3650}"#);
        daemon.start_logged(&[("LANGSPAN_TEST_COMPACT_GATE", "1")], &log);
        let mut compaction = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["compact", "--keep-days", "30", "--apply", "--state-dir"])
            .arg(daemon.state())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        support::fixture_entered(&daemon.state(), "compacting");
        let answer = langspan::ipc::client::call(
            &daemon.state(),
            &langspan::protocol::Request::new("busy-status", Command::Status),
        );
        daemon.stop();
        let _ = compaction.wait();
        let response = answer
            .unwrap_or_else(|error| panic!("client timed out before the daemon answered: {error}"));
        assert!(
            matches!(
                &response.outcome,
                Outcome::Error { code, .. } if code == "coordination_unavailable"
            ),
            "{:?}",
            response.outcome
        );
        let stderr = fs::read_to_string(&log).unwrap();
        assert!(
            stderr.contains("\"event\":\"owner_reply_late\""),
            "{stderr}"
        );
        assert!(stderr.contains("\"queue_age_ms\":"), "{stderr}");
    }
}

/// The events of a session whose generation has no clock anchor left, which
/// nothing can place on a day.
fn undated(path: &std::path::Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM events WHERE json_extract(event_json, '$.type') LIKE 'session%'
               AND json_extract(event_json, '$.generation') NOT IN
                 (SELECT json_extract(event_json, '$.anchor.generation') FROM events
                  WHERE json_extract(event_json, '$.type') = 'clock_anchored')",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// A definition's history dates events by their generation's clock anchor, the
/// `booted` and `clock_anchored` events of that daemon start. A compaction
/// must keep the anchor of the oldest event it leaves, even when the start
/// itself is older than the window, as it is for a daemon running for
/// longer than the window or one whose last start was before it.
#[test]
fn a_compaction_keeps_the_clock_anchor_of_the_events_it_leaves() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    History::new(11).days(&mut store, &wall, 40, 10);
    assert_eq!(undated(&path), 0, "every event is anchored before");

    let applied = report(store.compact(7, true).unwrap());
    assert!(applied.applied && applied.events > 0, "{applied:?}");
    assert_eq!(
        undated(&path),
        0,
        "the compaction removed the anchor of the events it left"
    );
    drop(store);
    let mut store = wall.open(&path);
    assert_eq!(undated(&path), 0);
    History::new(12).days(&mut store, &wall, 10, 10);
    let again = report(store.compact(7, true).unwrap());
    assert!(again.events > 0, "{again:?}");
    assert_eq!(undated(&path), 0);
    let older_starts: i64 = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM events WHERE json_extract(event_json, '$.type') = 'booted'
               AND seq < (SELECT max(seq) FROM events WHERE seq < (SELECT min(seq) FROM events
                 WHERE json_extract(event_json, '$.type') NOT IN ('booted', 'clock_anchored'))
               AND json_extract(event_json, '$.type') = 'booted')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(older_starts, 0, "an older start than needed was kept");
}

#[test]
fn a_retried_admission_whose_receipt_was_removed_is_answered_not_a_store_error() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    History::setup(&mut store);
    let admit = Command::Admit {
        session_id: "bob".into(),
        paths: vec!["src/old.rs".into()],
        ttl_ms: 60_000,
    };
    assert!(matches!(
        run(&mut store, "old-admission", admit.clone(), 1000).outcome,
        Outcome::Admitted { .. }
    ));
    run(
        &mut store,
        "old-complete",
        Command::Complete {
            session_id: "bob".into(),
            lease_id: "old-admission".into(),
        },
        2000,
    );
    wall.set(START_MS + 100 * DAY_MS);
    assert!(report(store.compact(30, true).unwrap()).receipts > 0);
    let retry = store
        .execute("old-admission", &admit, &admit, 3000)
        .expect("a retry after the window is answered, not a store error");
    assert!(!retry.replayed);
    for store in [&mut store, &mut wall.open(&path)] {
        let retry = store
            .execute("old-admission", &admit, &admit, 3000)
            .expect("a retry after the window is answered, not a store error");
        assert!(
            matches!(retry.outcome, Outcome::Error { ref code, .. } if code == "lease_id_reused"),
            "{:?}",
            retry.outcome
        );
    }
}

/// A workspace's registration revision (how many times it was moved or
/// removed) is derived outside the status reply. A compaction must keep it,
/// so that what was derived during an earlier registration is still started
/// again or refused after a restart from the snapshot.
#[test]
fn a_compaction_keeps_the_registration_revision_of_a_moved_workspace() {
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    run(
        &mut store,
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: "w".into(),
            root: "/retention-workspace".into(),
        },
        0,
    );
    let moved = store
        .execute(
            "move",
            &Command::WorkspaceMove {
                workspace_id: "w".into(),
                root: "/retention-workspace-moved".into(),
                switch: false,
            },
            &Command::WorkspaceMoveVerified {
                workspace_id: "w".into(),
                root: "/retention-workspace-moved".into(),
                verified_overlaps: Vec::new(),
            },
            1000,
        )
        .unwrap();
    assert!(
        !matches!(moved.outcome, Outcome::Error { .. }),
        "{:?}",
        moved.outcome
    );
    let revisions = store.state().workspace_revisions().clone();
    assert_eq!(revisions.get("w"), Some(&1), "{revisions:?}");

    wall.set(START_MS + 100 * DAY_MS);
    let applied = report(store.compact(30, true).unwrap());
    assert!(applied.applied && applied.events > 0, "{applied:?}");
    assert_eq!(store.state().workspace_revisions(), &revisions);
    drop(store);
    let store = wall.open(&path);
    assert_eq!(
        store.state().workspace_revisions(),
        &revisions,
        "a start from the snapshot lost the registration revision"
    );
}

/// What the classification of failing tests keeps per workspace and session
/// (issue #69, ADR 0030) is derived outside the status reply: the retained
/// test results, each session's first write and the runs of writes. A
/// compaction past a recorded write and a check with test results must keep
/// all three, or its snapshot check refuses it and history is never removed.
#[test]
fn a_compaction_keeps_the_retained_tests_and_write_history() {
    use langspan_core::{CheckResult, TestResults, ToolIdentity, ToolResult};
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    run(
        &mut store,
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: "w".into(),
            root: "/retention-workspace".into(),
        },
        0,
    );
    run(
        &mut store,
        "register-alice",
        Command::SessionRegister {
            session_id: "alice".into(),
            workspace_id: "w".into(),
            parent: None,
            headless: false,
        },
        0,
    );
    let recorded = run(
        &mut store,
        "check",
        Command::RecordCheck {
            workspace_id: "w".into(),
            name: "tests".into(),
            command: "cargo test".into(),
            tree_oid: "a".repeat(40),
            head_oid: None,
            inputs: Vec::new(),
            result: CheckResult::Failed { exit_code: 101 },
            duration_ms: 900,
            symbol_findings: None,
            report: None,
            writes_before: Some(0),
            command_id: Some("c".repeat(64)),
            tests: Some(TestResults {
                failed: vec!["old::broken".into()],
                passed: vec!["parser::keeps_order".into()],
                ..TestResults::default()
            }),
            rerun: None,
        },
        100,
    );
    assert!(
        !matches!(recorded.outcome, Outcome::Error { .. }),
        "{:?}",
        recorded.outcome
    );
    let observed = run(
        &mut store,
        "write",
        Command::ObserveTool {
            session_id: "alice".into(),
            operation: ToolIdentity {
                operation_id: "op-write".into(),
                source: "test".into(),
                tool: "Write".into(),
                input_digest: "a".repeat(64),
            },
            paths: vec!["src/alice.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        200,
    );
    assert!(
        matches!(observed.outcome, Outcome::Observed { .. }),
        "{:?}",
        observed.outcome
    );
    let before = store.state().clone();
    assert!(!before.kept_tests().is_empty(), "no test results were kept");
    assert!(!before.first_writes().is_empty(), "no first write was kept");
    assert!(!before.write_runs().is_empty(), "no write run was kept");

    wall.set(START_MS + 100 * DAY_MS);
    let applied = report(store.compact(30, true).unwrap());
    assert!(applied.applied && applied.events > 0, "{applied:?}");
    drop(store);
    let store = wall.open(&path);
    let after = store.state();
    assert_eq!(
        after.kept_tests(),
        before.kept_tests(),
        "kept_tests was lost"
    );
    assert_eq!(
        after.first_writes(),
        before.first_writes(),
        "first_writes was lost"
    );
    assert_eq!(
        after.write_runs(),
        before.write_runs(),
        "write_runs was lost"
    );
}

/// A rename remembered for `graph symbol --renamed` (roadmap D7) is derived
/// outside the status reply. A compaction past the rename's notice must keep
/// it, or its snapshot check refuses the compaction and a workspace with an
/// older rename never compacts its log.
#[test]
fn a_compaction_keeps_the_remembered_renames() {
    use langspan_core::InterfaceChange;
    let directory = Directory::new();
    let path = directory.file("state.sqlite3");
    let wall = Wall::at(START_MS);
    let mut store = wall.open(&path);
    run(
        &mut store,
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: "w".into(),
            root: "/retention-workspace".into(),
        },
        0,
    );
    let observed = run(
        &mut store,
        "rename",
        Command::ObserveInterface {
            workspace_id: "w".into(),
            path: "src/users.py".into(),
            changes: vec![InterfaceChange {
                name: "fetch_user".into(),
                kind: "function".into(),
                change: "renamed".into(),
                before: Some("def fetch_user(id)".into()),
                after: Some("def load_user(id)".into()),
                after_name: Some("load_user".into()),
                before_name: Some("fetch_user".into()),
                evidence: Some("same_body".into()),
                before_path: None,
                private: false,
                before_arity: None,
                after_arity: None,
                before_count: None,
                after_count: None,
            }],
            dependents: Vec::new(),
        },
        100,
    );
    assert!(
        !matches!(observed.outcome, Outcome::Error { .. }),
        "{:?}",
        observed.outcome
    );
    let before = store.state().clone();
    assert!(!before.renames().is_empty(), "no rename was remembered");

    wall.set(START_MS + 100 * DAY_MS);
    let applied = report(store.compact(30, true).unwrap());
    assert!(applied.applied && applied.events > 0, "{applied:?}");
    drop(store);
    let store = wall.open(&path);
    assert_eq!(
        store.state().renames(),
        before.renames(),
        "renames was lost"
    );
}
