//! Generated, bounded, and counterexample checks for the store, protocol, and
//! coordinator invariants listed in `docs/invariants.md` (issue #765):
//!
//! - S1: a command's events and its request receipt commit in one transaction,
//!   and the in-memory state changes only after commit.
//! - S2: event sequence numbers strictly increase and are never reused; every
//!   compaction gap is recorded in `chain_gaps`.
//! - S3: each event's digest is `chain::link(previous, event_json)` from
//!   `GENESIS`, and editing or deleting any surviving row breaks `verify`.
//! - S4: a stored snapshot plus the events after it gives the same state as
//!   the whole log across generated histories.
//! - S5: compaction never cuts inside an open item (active lease, push turn,
//!   waiting landing, or unread message).
//! - S6: compaction is all or nothing: snapshot, gap records, and deletions
//!   commit or roll back together in one transaction.
//! - S7: a repeated request ID with the same command replays its receipt, and
//!   a different command under the same ID is refused with `request_id_conflict`.
//! - S8: a store opens only at a supported schema version in WAL mode with
//!   synchronous FULL, and refuses a store from a newer build naming it.
//! - S9: every open increments the generation by one and never revives a grant.
//! - S10: wire frames are one newline-terminated line of at most 64 KiB,
//!   checked before parsing, and `read_frame` reads back whatever `encode` writes.
//! - S11: counterexample showing a valid stored event (that fits a 64 KiB wire
//!   request) exceeds the 48 KiB event-page budget so a cursor cannot pass it.
//! - S12: exhaustive check that versions 3 to 10 map to their capability sets.
//! - S14: counterexamples showing coordinator-generated request IDs collide
//!   within the same millisecond (`scan-outcome-{gen}-{now}` and `{wake_id}-{now}`).

use langspan::protocol::{
    CAPABILITIES, Capabilities, MAX_FRAME_BYTES, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION,
    Request, Response, answers, encode, read_frame,
};
use langspan::store::Store;
use langspan::store::chain::{GENESIS, link, verify};
use langspan::store::rebuild::state_at;
use langspan_core::{
    CheckResult, Command, Event, LeaseStatus, Outcome, SnapshotRecord, State, ToolIdentity,
    TurnQueueing, WakeResult, WakeSetting, WakeStep,
};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestCaseError};
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const DAY_MS: u64 = 86_400_000;
const START_WALL_MS: u64 = 1_767_225_600_000;
const SESSIONS: [&str; 2] = ["alice", "bob"];
const PATHS: [&str; 3] = ["src/a.rs", "src/b.rs", "src/c.rs"];
const ONTO: [&str; 2] = ["main", "trunk"];

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ls-inv-{label}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).expect("create temp dir");
        Self { dir }
    }

    fn db(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[derive(Clone)]
struct Wall(Arc<AtomicU64>);

impl Wall {
    fn at(ms: u64) -> Self {
        Self(Arc::new(AtomicU64::new(ms)))
    }

    fn advance(&self, delta: u64) {
        self.0.fetch_add(delta, Ordering::Relaxed);
    }

    fn open(&self, path: &Path) -> Store {
        let clock = self.0.clone();
        Store::open_with_wall_clock(path, Box::new(move || clock.load(Ordering::Relaxed)))
            .expect("open store with controllable wall clock")
    }
}

fn setup_workspace(store: &mut Store) {
    let ws = Command::WorkspaceRegister {
        workspace_id: "w1".into(),
        root: "/inv-workspace".into(),
    };
    let out = store.execute("setup-w1", &ws, &ws, 0).expect("register w1");
    assert!(matches!(out.outcome, Outcome::Workspace { .. }));
    for session in SESSIONS {
        let cmd = Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "w1".into(),
            parent: None,
            headless: false,
        };
        let id = format!("setup-{session}");
        let out = store.execute(&id, &cmd, &cmd, 0).expect("register session");
        assert!(matches!(out.outcome, Outcome::Session { .. }));
    }
}

fn event_count(path: &Path) -> i64 {
    Connection::open(path)
        .expect("open sqlite")
        .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
        .expect("count events")
}

fn receipt_count(path: &Path, request_id: &str) -> i64 {
    Connection::open(path)
        .expect("open sqlite")
        .query_row(
            "SELECT count(*) FROM receipts WHERE request_id = ?1",
            [request_id],
            |row| row.get(0),
        )
        .expect("count receipts")
}

fn assert_same_state_modulo_anchor(left: &State, right: &State) -> Result<(), TestCaseError> {
    let gen_of = |s: &State| s.clock_anchor().map(|a| a.generation);
    prop_assert_eq!(
        gen_of(left),
        gen_of(right),
        "clock_anchor generation differs"
    );
    let mut normalized = serde_json::to_value(SnapshotRecord::of(right))
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
    normalized["clock_anchor"] = serde_json::to_value(left.clock_anchor())
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
    let normalized = serde_json::from_value::<SnapshotRecord>(normalized)
        .map_err(|e| TestCaseError::fail(e.to_string()))?
        .into_state();
    prop_assert_eq!(left, &normalized, "replayed state differs");
    Ok(())
}

// ---------------------------------------------------------------------------
// S1: atomic event + receipt commit and rollback without publishing state.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum S1Op {
    Admit {
        session: usize,
        path: usize,
        ttl: u64,
        fail_receipt: bool,
    },
    Intent {
        session: usize,
        path: usize,
        fail_receipt: bool,
    },
    Remember {
        fail_receipt: bool,
    },
    SendMessage {
        session: usize,
        fail_receipt: bool,
    },
    Reserve {
        session: usize,
        fail_receipt: bool,
    },
    TakeTurn {
        session: usize,
        onto: usize,
        fail_receipt: bool,
    },
}

fn s1_op() -> impl Strategy<Value = S1Op> {
    let s = 0..SESSIONS.len();
    let p = 0..PATHS.len();
    prop_oneof![
        (s.clone(), p.clone(), 50_u64..500, any::<bool>()).prop_map(
            |(session, path, ttl, fail_receipt)| S1Op::Admit {
                session,
                path,
                ttl,
                fail_receipt,
            }
        ),
        (s.clone(), p, any::<bool>()).prop_map(|(session, path, fail_receipt)| S1Op::Intent {
            session,
            path,
            fail_receipt,
        }),
        any::<bool>().prop_map(|fail_receipt| S1Op::Remember { fail_receipt }),
        (s.clone(), any::<bool>()).prop_map(|(session, fail_receipt)| S1Op::SendMessage {
            session,
            fail_receipt,
        }),
        (s.clone(), any::<bool>()).prop_map(|(session, fail_receipt)| S1Op::Reserve {
            session,
            fail_receipt,
        }),
        (s, 0..ONTO.len(), any::<bool>()).prop_map(|(session, onto, fail_receipt)| {
            S1Op::TakeTurn {
                session,
                onto,
                fail_receipt,
            }
        }),
    ]
}

fn build_s1_command(op: &S1Op, seq: usize) -> (Command, bool) {
    match *op {
        S1Op::Admit {
            session,
            path,
            ttl,
            fail_receipt,
        } => (
            Command::Admit {
                session_id: SESSIONS[session].into(),
                paths: vec![PATHS[path].into()],
                ttl_ms: ttl,
            },
            fail_receipt,
        ),
        S1Op::Intent {
            session,
            path,
            fail_receipt,
        } => (
            Command::IntentSet {
                session_id: SESSIONS[session].into(),
                paths: vec![PATHS[path].into()],
                summary: format!("work {seq}"),
            },
            fail_receipt,
        ),
        S1Op::Remember { fail_receipt } => (
            Command::Remember {
                workspace_id: "w1".into(),
                author: None,
                text: format!("note {seq}"),
                paths: vec!["src/a.rs".into()],
                symbol: None,
                tags: Vec::new(),
            },
            fail_receipt,
        ),
        S1Op::SendMessage {
            session,
            fail_receipt,
        } => (
            Command::SendMessage {
                workspace_id: "w1".into(),
                from: Some(SESSIONS[session].into()),
                to: None,
                text: format!("msg {seq}"),
                paths: Vec::new(),
                to_paths: Vec::new(),
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
            fail_receipt,
        ),
        S1Op::Reserve {
            session,
            fail_receipt,
        } => (
            Command::Reserve {
                session_id: SESSIONS[session].into(),
                key: "adr".into(),
                after: 0,
            },
            fail_receipt,
        ),
        S1Op::TakeTurn {
            session,
            onto,
            fail_receipt,
        } => (
            Command::TakeTurn {
                workspace_id: "w1".into(),
                onto: ONTO[onto].into(),
                session_id: Some(SESSIONS[session].into()),
                ttl_ms: 500,
                turn_id: None,
                queue: None,
            },
            fail_receipt,
        ),
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 10,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S1: injecting a receipt-insert failure on any generated command rolls
    /// back both events and receipt and leaves `store.state()` unchanged; once
    /// cleared, committing writes events and receipt together and matches replay.
    #[test]
    fn s1_command_events_and_receipt_commit_or_roll_back_atomically(
        ops in prop::collection::vec(s1_op(), 4..10),
    ) {
        let scratch = Scratch::new("s1");
        let path = scratch.db("state.sqlite");
        let mut store = Store::open(&path).expect("open store");
        setup_workspace(&mut store);

        for (index, op) in ops.iter().enumerate() {
            let id = format!("s1-op-{index}");
            let now = (index as u64 + 1) * 10;
            let (command, fail_receipt) = build_s1_command(op, index);
            if fail_receipt {
                let conn = Connection::open(&path).expect("open sqlite");
                conn.execute_batch(&format!(
                    "CREATE TRIGGER reject_s1 BEFORE INSERT ON receipts \
                     WHEN NEW.request_id = '{id}' \
                     BEGIN SELECT RAISE(ABORT, 'injected receipt failure'); END;"
                ))
                .expect("install trigger");
                // Leases due by `now` expire in a commit of their own before
                // any command, so a failed command leaves that expiry in place.
                store.refresh(now).expect("expire due leases");
                let state_before = store.state().clone();
                let events_before = event_count(&path);

                let result = store.execute(&id, &command, &command, now);
                prop_assert!(result.is_err(), "injected receipt failure must return Err");
                prop_assert_eq!(store.state(), &state_before, "in-memory state changed on rollback");
                prop_assert_eq!(event_count(&path), events_before, "events leaked on rollback");
                prop_assert_eq!(receipt_count(&path, &id), 0, "receipt leaked on rollback");

                let (_, replayed) = state_at(&path, None).expect("replay after rollback");
                assert_same_state_modulo_anchor(store.state(), &replayed)?;
                conn.execute_batch("DROP TRIGGER reject_s1").expect("drop trigger");
            }

            let exec = store
                .execute(&id, &command, &command, now)
                .expect("commit succeeds");
            prop_assert!(!exec.replayed);
            prop_assert_eq!(receipt_count(&path, &id), 1, "receipt committed");
            let (_, replayed) = state_at(&path, None).expect("replay after commit");
            assert_same_state_modulo_anchor(store.state(), &replayed)?;
        }
    }
}

// ---------------------------------------------------------------------------
// S2, S3, S4, S5: sequence monotonicity, hash chain, gaps, compaction, open items.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum HistoryStep {
    Admit {
        session: usize,
        path: usize,
        ttl_ms: u64,
        tool: bool,
    },
    Complete {
        lease_idx: usize,
    },
    Intent {
        session: usize,
        path: usize,
    },
    SendMessage {
        session: usize,
    },
    AckMessage {
        session: usize,
        msg_idx: usize,
    },
    Remember,
    TakeTurn {
        session: usize,
        onto: usize,
        queue: bool,
    },
    ReleaseTurn {
        onto: usize,
    },
    RecordCheck,
    Reserve {
        session: usize,
    },
    AdvanceClock {
        mono_ms: u64,
        wall_hours: u64,
    },
    Restart,
    Compact,
}

fn history_step() -> impl Strategy<Value = HistoryStep> {
    let s = 0..SESSIONS.len();
    let p = 0..PATHS.len();
    prop_oneof![
        4 => (s.clone(), p.clone(), 500_u64..10_000, any::<bool>()).prop_map(
            |(session, path, ttl_ms, tool)| HistoryStep::Admit { session, path, ttl_ms, tool }
        ),
        2 => (0_usize..8).prop_map(|lease_idx| HistoryStep::Complete { lease_idx }),
        2 => (s.clone(), p).prop_map(|(session, path)| HistoryStep::Intent { session, path }),
        3 => s.clone().prop_map(|session| HistoryStep::SendMessage { session }),
        2 => (s.clone(), 0_usize..8)
            .prop_map(|(session, msg_idx)| HistoryStep::AckMessage { session, msg_idx }),
        2 => Just(HistoryStep::Remember),
        3 => (s.clone(), 0..ONTO.len(), any::<bool>())
            .prop_map(|(session, onto, queue)| HistoryStep::TakeTurn { session, onto, queue }),
        1 => (0..ONTO.len()).prop_map(|onto| HistoryStep::ReleaseTurn { onto }),
        2 => Just(HistoryStep::RecordCheck),
        1 => s.prop_map(|session| HistoryStep::Reserve { session }),
        3 => (100_u64..6_000, 0_u64..=240)
            .prop_map(|(mono_ms, wall_hours)| HistoryStep::AdvanceClock { mono_ms, wall_hours }),
        2 => Just(HistoryStep::Restart),
        2 => Just(HistoryStep::Compact),
    ]
}

struct StoreHarness {
    path: PathBuf,
    wall: Wall,
    store: Option<Store>,
    mono_ms: u64,
    next_id: u64,
    granted_leases: Vec<String>,
    highest_seq_seen: u64,
}

impl StoreHarness {
    fn new(path: PathBuf) -> Self {
        let wall = Wall::at(START_WALL_MS);
        let mut store = wall.open(&path);
        setup_workspace(&mut store);
        let highest_seq_seen = Self::max_seq(&path);
        Self {
            path,
            wall,
            store: Some(store),
            mono_ms: 100,
            next_id: 0,
            granted_leases: Vec::new(),
            highest_seq_seen,
        }
    }

    fn store(&self) -> &Store {
        self.store.as_ref().expect("store open")
    }

    fn store_mut(&mut self) -> &mut Store {
        self.store.as_mut().expect("store open")
    }

    fn max_seq(path: &Path) -> u64 {
        let conn = Connection::open(path).expect("open sqlite");
        let max: Option<i64> = conn
            .query_row("SELECT max(seq) FROM events", [], |row| row.get(0))
            .expect("query max seq");
        max.map_or(0, |v| u64::try_from(v).expect("positive seq"))
    }

    fn exec(&mut self, command: Command) -> Outcome {
        self.next_id += 1;
        let id = format!("h-{}", self.next_id);
        let now = self.mono_ms;
        let out = self
            .store_mut()
            .execute(&id, &command, &command, now)
            .expect("execute history command")
            .outcome;
        if let Outcome::Admitted { lease } = &out {
            self.granted_leases.push(lease.lease_id.clone());
        }
        out
    }

    fn apply_step(&mut self, step: &HistoryStep, allow_compact: bool) {
        match *step {
            HistoryStep::Admit {
                session,
                path,
                ttl_ms,
                tool,
            } => {
                let cmd = if tool {
                    Command::AdmitTool {
                        session_id: SESSIONS[session].into(),
                        paths: vec![PATHS[path].into()],
                        ttl_ms,
                        operation: ToolIdentity {
                            operation_id: format!("op-{}", self.next_id + 1),
                            source: "test".into(),
                            tool: "Edit".into(),
                            input_digest: "c".repeat(64),
                        },
                        base: Vec::new(),
                        regions: Vec::new(),
                        overwrites: Vec::new(),
                        whole_file: Vec::new(),
                        keys: Vec::new(),
                        called: Vec::new(),
                    }
                } else {
                    Command::Admit {
                        session_id: SESSIONS[session].into(),
                        paths: vec![PATHS[path].into()],
                        ttl_ms,
                    }
                };
                self.exec(cmd);
            }
            HistoryStep::Complete { lease_idx } => {
                if !self.granted_leases.is_empty() {
                    let lease_id =
                        self.granted_leases[lease_idx % self.granted_leases.len()].clone();
                    if let Some(lease) = self.store().state().leases().get(&lease_id) {
                        let holder = lease.session_id.clone();
                        self.exec(Command::Complete {
                            session_id: holder,
                            lease_id,
                        });
                    }
                }
            }
            HistoryStep::Intent { session, path } => {
                self.exec(Command::IntentSet {
                    session_id: SESSIONS[session].into(),
                    paths: vec![PATHS[path].into()],
                    summary: format!("intent {}", self.next_id + 1),
                });
            }
            HistoryStep::SendMessage { session } => {
                self.exec(Command::SendMessage {
                    workspace_id: "w1".into(),
                    from: Some(SESSIONS[session].into()),
                    to: None,
                    text: format!("hello {}", self.next_id + 1),
                    paths: Vec::new(),
                    to_paths: Vec::new(),
                    to_symbol: None,
                    remote: false,
                    sender_source: None,
                    now: false,
                });
            }
            HistoryStep::AckMessage { session, msg_idx } => {
                if let Some(id) = self
                    .store()
                    .state()
                    .messages()
                    .get("w1")
                    .and_then(|list| list.get(msg_idx % list.len().max(1)))
                    .map(|m| m.message_id.clone())
                {
                    self.exec(Command::AckMessage {
                        session_id: SESSIONS[session].into(),
                        message_id: id,
                        pushed: false,
                    });
                }
            }
            HistoryStep::Remember => {
                self.exec(Command::Remember {
                    workspace_id: "w1".into(),
                    author: None,
                    text: format!("note {}", self.next_id + 1),
                    paths: vec!["src/a.rs".into()],
                    symbol: None,
                    tags: Vec::new(),
                });
            }
            HistoryStep::TakeTurn {
                session,
                onto,
                queue,
            } => {
                let ticket = format!("turn-{}", self.next_id + 1);
                self.exec(Command::TakeTurn {
                    workspace_id: "w1".into(),
                    onto: ONTO[onto].into(),
                    session_id: Some(SESSIONS[session].into()),
                    ttl_ms: 5_000,
                    turn_id: None,
                    queue: queue.then_some(TurnQueueing {
                        ticket,
                        wait_ms: 5_000,
                        joined: false,
                    }),
                });
            }
            HistoryStep::ReleaseTurn { onto } => {
                if let Some(turn_id) = self
                    .store()
                    .state()
                    .turns()
                    .values()
                    .find(|t| t.workspace_id == "w1" && t.onto == ONTO[onto])
                    .map(|t| t.turn_id.clone())
                {
                    self.exec(Command::ReleaseTurn {
                        workspace_id: "w1".into(),
                        onto: ONTO[onto].into(),
                        turn_id,
                        attempts: Vec::new(),
                    });
                }
            }
            HistoryStep::RecordCheck => {
                let n = self.next_id + 1;
                self.exec(Command::RecordCheck {
                    workspace_id: "w1".into(),
                    name: "test".into(),
                    command: "cargo test".into(),
                    tree_oid: format!("{n:040x}"),
                    head_oid: None,
                    inputs: Vec::new(),
                    result: CheckResult::Passed {},
                    duration_ms: 5,
                    report: None,
                    tests: None,
                    rerun: None,
                    writes_before: None,
                    command_id: None,
                    symbol_findings: None,
                });
            }
            HistoryStep::Reserve { session } => {
                self.exec(Command::Reserve {
                    session_id: SESSIONS[session].into(),
                    key: "adr".into(),
                    after: 0,
                });
            }
            HistoryStep::AdvanceClock {
                mono_ms,
                wall_hours,
            } => {
                self.mono_ms += mono_ms;
                self.wall.advance(wall_hours * 3_600_000);
            }
            HistoryStep::Restart => {
                drop(self.store.take());
                self.store = Some(self.wall.open(&self.path));
                for session in SESSIONS {
                    self.exec(Command::SessionRegister {
                        session_id: session.into(),
                        workspace_id: "w1".into(),
                        parent: None,
                        headless: false,
                    });
                }
            }
            HistoryStep::Compact => {
                if allow_compact {
                    let out = self.store_mut().compact(7, true).expect("compact");
                    assert!(matches!(out, Outcome::Compaction { .. }), "got {out:?}");
                }
            }
        }
    }

    fn verify_sequences_and_chain(&mut self) -> Result<(), TestCaseError> {
        let conn = Connection::open(&self.path).expect("open sqlite");
        let mut stmt = conn
            .prepare("SELECT seq, event_json, digest FROM events ORDER BY seq")
            .expect("prepare events");
        let rows: Vec<(u64, String, Option<String>)> = stmt
            .query_map([], |row| {
                Ok((
                    u64::try_from(row.get::<_, i64>(0)?).expect("positive seq"),
                    row.get(1)?,
                    row.get(2)?,
                ))
            })
            .expect("query events")
            .collect::<Result<_, _>>()
            .expect("collect events");

        let mut gap_stmt = conn
            .prepare("SELECT seq, from_digest, digest FROM chain_gaps ORDER BY seq")
            .expect("prepare gaps");
        let gaps: BTreeMap<u64, (String, String)> = gap_stmt
            .query_map([], |row| {
                Ok((
                    u64::try_from(row.get::<_, i64>(0)?).expect("positive gap seq"),
                    (row.get::<_, String>(1)?, row.get::<_, String>(2)?),
                ))
            })
            .expect("query gaps")
            .collect::<Result<_, _>>()
            .expect("collect gaps");

        // S2: sequences strictly increase and never drop below or reuse prior highs.
        let mut prev_seq = 0_u64;
        let mut head = GENESIS.to_owned();
        for (seq, json, digest) in &rows {
            prop_assert!(*seq > prev_seq, "non-increasing seq {seq} after {prev_seq}");
            if *seq > prev_seq + 1 {
                let bridge = gaps
                    .range(prev_seq.saturating_add(1)..*seq)
                    .next_back()
                    .map(|(_, pair)| pair);
                let Some((from_digest, to_digest)) = bridge else {
                    return Err(TestCaseError::fail(format!(
                        "unrecorded gap between {prev_seq} and {seq}"
                    )));
                };
                prop_assert_eq!(
                    from_digest,
                    &head,
                    "gap before {} starts from wrong digest",
                    seq
                );
                head = to_digest.clone();
            }
            // S3: each event's digest is SHA-256(previous, stored JSON).
            let expected = link(&head, json);
            prop_assert_eq!(
                digest.as_deref(),
                Some(expected.as_str()),
                "event {} digest mismatch",
                seq
            );
            head = expected;
            prev_seq = *seq;
        }
        if let Some((last_seq, _, _)) = rows.last() {
            prop_assert!(
                *last_seq >= self.highest_seq_seen,
                "sequence regressed from {} to {last_seq}",
                self.highest_seq_seen
            );
            self.highest_seq_seen = *last_seq;
        }

        let verdict = verify(&self.path).expect("verify chain");
        prop_assert!(verdict.ok, "chain::verify failed: {verdict:?}");
        prop_assert_eq!(verdict.unchained, 0);
        prop_assert_eq!(verdict.broken_at, None);
        Ok(())
    }
}

fn surviving_openings(path: &Path) -> BTreeSet<(&'static str, String)> {
    let conn = Connection::open(path).expect("open sqlite");
    let mut stmt = conn
        .prepare("SELECT event_json FROM events ORDER BY seq")
        .expect("prepare");
    let mut found = BTreeSet::new();
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query");
    for row in rows {
        let json = row.expect("json");
        let event: Event = serde_json::from_str(&json).expect("parse event");
        match event {
            Event::LeaseGranted { lease } => {
                found.insert(("lease", lease.lease_id));
            }
            Event::TurnTaken { turn } => {
                found.insert(("turn", turn.turn_id));
            }
            Event::TurnQueueJoined { waiter } => {
                found.insert(("waiter", waiter.ticket));
            }
            Event::MessageSent { message, .. } => {
                found.insert(("message", message.message_id));
            }
            _ => {}
        }
    }
    found
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 8,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S2 & S3: sequence numbers strictly increase without reuse, every gap
    /// is recorded in `chain_gaps`, and every event digest matches `link(prev, json)`
    /// across arbitrary commands, restarts, and compactions.
    #[test]
    fn s2_s3_sequences_and_chain_hold_across_compaction_and_restarts(
        steps in prop::collection::vec(history_step(), 8..18),
    ) {
        let scratch = Scratch::new("s2s3");
        let path = scratch.db("state.sqlite");
        let mut harness = StoreHarness::new(path);
        for step in &steps {
            let before_max = harness.highest_seq_seen;
            harness.apply_step(step, true);
            if matches!(step, HistoryStep::Compact) {
                harness.exec(Command::Remember {
                    workspace_id: "w1".into(),
                    author: None,
                    text: "post-compact".into(),
                    paths: vec!["src/a.rs".into()],
                    symbol: None,
                    tags: Vec::new(),
                });
                let after_max = StoreHarness::max_seq(&harness.path);
                prop_assert!(
                    after_max > before_max,
                    "post-compaction seq {after_max} did not exceed prior high {before_max}"
                );
            }
            harness.verify_sequences_and_chain()?;
        }
    }

    /// S3 tamper detection: mutating any surviving event's JSON or deleting
    /// any surviving row is caught by `chain::verify` at the exact sequence.
    #[test]
    fn s3_tampering_or_deleting_any_event_breaks_verify(
        steps in prop::collection::vec(history_step(), 6..12),
        target in any::<prop::sample::Index>(),
        delete_instead in any::<bool>(),
    ) {
        let scratch = Scratch::new("s3-tamper");
        let path = scratch.db("state.sqlite");
        let mut harness = StoreHarness::new(path.clone());
        for step in &steps {
            harness.apply_step(step, true);
        }
        harness.verify_sequences_and_chain()?;
        drop(harness);

        let conn = Connection::open(&path).expect("open sqlite");
        let mut stmt = conn
            .prepare("SELECT seq, event_json FROM events ORDER BY seq")
            .expect("prepare");
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("collect");
        prop_assume!(rows.len() >= 2);
        let idx = target.index(rows.len());
        let (seq, json) = &rows[idx];
        if delete_instead && idx + 1 < rows.len() {
            let next_seq = rows[idx + 1].0 as u64;
            conn.execute("DELETE FROM events WHERE seq = ?1", [seq])
                .expect("delete row");
            let verdict = verify(&path).expect("verify");
            prop_assert!(!verdict.ok, "deleting row {seq} must fail verify");
            prop_assert_eq!(verdict.broken_at, Some(next_seq));
        } else {
            let mutated = format!("{json} ");
            conn.execute(
                "UPDATE events SET event_json = ?1 WHERE seq = ?2",
                rusqlite::params![mutated, seq],
            )
            .expect("mutate row");
            let verdict = verify(&path).expect("verify");
            prop_assert!(!verdict.ok, "editing row {seq} must fail verify");
            prop_assert_eq!(verdict.broken_at, Some(*seq as u64));
        }
    }

    /// S4 & S5: across generated histories with open leases, turns, turn
    /// waiters, and unread messages, compaction produces a snapshot + tail
    /// equal to full replay (S4) and retains every open item's opening event (S5).
    #[test]
    fn s4_s5_compaction_preserves_state_and_never_cuts_open_items(
        steps in prop::collection::vec(history_step(), 12..24),
    ) {
        let scratch = Scratch::new("s4s5");
        let path = scratch.db("compacted.sqlite");
        let backup = scratch.db("uncompacted.sqlite");
        let mut harness = StoreHarness::new(path.clone());
        for step in &steps {
            harness.apply_step(step, false);
        }
        // Push the wall clock past the 7-day retention window so compaction
        // tries to delete as much history as possible.
        harness.wall.advance(10 * DAY_MS);

        Connection::open(&path)
            .expect("open source")
            .execute("VACUUM INTO ?1", [backup.to_str().expect("utf8 path")])
            .expect("vacuum copy");

        let out = harness.store_mut().compact(7, true).expect("compact");
        let is_compaction = matches!(out, Outcome::Compaction { .. });
        prop_assert!(is_compaction, "expected Outcome::Compaction, got {:?}", out);

        // S5: every open item in `harness.store().state()` still has its opening
        // event in `events`.
        let kept = surviving_openings(&path);
        let state = harness.store().state();
        for lease in state.leases().values().filter(|l| l.status == LeaseStatus::Active) {
            prop_assert!(
                kept.contains(&("lease", lease.lease_id.clone())),
                "compaction cut active lease {}",
                lease.lease_id
            );
        }
        for turn in state.turns().values() {
            prop_assert!(
                kept.contains(&("turn", turn.turn_id.clone())),
                "compaction cut held push turn {}",
                turn.turn_id
            );
        }
        for waiter in state.turn_queues().values().flatten() {
            prop_assert!(
                kept.contains(&("waiter", waiter.ticket.clone())),
                "compaction cut waiting landing {}",
                waiter.ticket
            );
        }
        for message in state.messages().values().flatten() {
            prop_assert!(
                kept.contains(&("message", message.message_id.clone())),
                "compaction cut unread message {}",
                message.message_id
            );
        }

        // S4: full replay of uncompacted DB equals snapshot+tail replay of compacted DB.
        let wall = harness.wall.clone();
        drop(harness);
        let (_, full_state) = state_at(&backup, None).expect("full replay");
        let (_, compacted_state) = state_at(&path, None).expect("compacted replay");
        assert_same_state_modulo_anchor(&full_state, &compacted_state)?;

        let reopened_full = wall.open(&backup);
        let reopened_compacted = wall.open(&path);
        assert_same_state_modulo_anchor(reopened_full.state(), reopened_compacted.state())?;
    }

    /// S6: injecting a failure on the final statement inside compaction's
    /// transaction (`DELETE FROM receipts`, after `snapshots`, `chain_gaps`,
    /// and `DELETE FROM events`) rolls back all four tables together and leaves
    /// the prior state and hash chain intact.
    #[test]
    fn s6_compaction_rolls_back_all_or_nothing_on_mid_transaction_failure(
        steps in prop::collection::vec(history_step(), 8..18),
    ) {
        let scratch = Scratch::new("s6");
        let path = scratch.db("state.sqlite");
        let mut harness = StoreHarness::new(path.clone());
        for step in &steps {
            harness.apply_step(step, false);
        }
        harness.wall.advance(10 * DAY_MS);

        let table_counts = |db: &Path| -> (i64, i64, i64, i64) {
            let conn = Connection::open(db).expect("open sqlite");
            let count = |table: &str| -> i64 {
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                    .expect("count")
            };
            (
                count("snapshots"),
                count("chain_gaps"),
                count("events"),
                count("receipts"),
            )
        };
        let counts_before = table_counts(&path);
        let (_, state_before) = state_at(&path, None).expect("state before");

        let conn = Connection::open(&path).expect("open sqlite");
        conn.execute_batch(
            "CREATE TRIGGER abort_compaction BEFORE DELETE ON receipts \
             BEGIN SELECT RAISE(ABORT, 'injected mid-compaction failure'); END;",
        )
        .expect("install trigger");

        let failed = harness.store_mut().compact(7, true);
        prop_assert!(failed.is_err(), "injected mid-compaction failure must return Err");
        prop_assert_eq!(table_counts(&path), counts_before, "partial compaction leaked");
        let (_, state_after_abort) = state_at(&path, None).expect("state after abort");
        assert_same_state_modulo_anchor(&state_before, &state_after_abort)?;
        let verdict_after_abort = verify(&path).expect("verify after abort");
        prop_assert!(verdict_after_abort.ok, "chain broken after rollback: {verdict_after_abort:?}");

        // Once the fault clears, compaction commits cleanly and chain verifies.
        conn.execute_batch("DROP TRIGGER abort_compaction")
            .expect("drop trigger");
        let ok_out = harness.store_mut().compact(7, true).expect("compact after clear");
        let is_compaction = matches!(ok_out, Outcome::Compaction { .. });
        prop_assert!(is_compaction, "expected Outcome::Compaction, got {:?}", ok_out);
        let verdict_after_commit = verify(&path).expect("verify after commit");
        prop_assert!(verdict_after_commit.ok, "chain broken after commit: {verdict_after_commit:?}");
    }
}

// ---------------------------------------------------------------------------
// S7: retry receipt replay vs request_id_conflict over generated command pairs.
// ---------------------------------------------------------------------------

fn gen_command() -> impl Strategy<Value = Command> {
    let s = 0..SESSIONS.len();
    let p = 0..PATHS.len();
    prop_oneof![
        (s.clone(), p.clone(), 100_u64..1_000).prop_map(|(session, path, ttl_ms)| Command::Admit {
            session_id: SESSIONS[session].into(),
            paths: vec![PATHS[path].into()],
            ttl_ms,
        }),
        (s.clone(), p.clone(), 100_u64..1_000, 0_u8..4).prop_map(
            |(session, path, ttl_ms, digest_byte)| Command::AdmitTool {
                session_id: SESSIONS[session].into(),
                paths: vec![PATHS[path].into()],
                ttl_ms,
                operation: ToolIdentity {
                    operation_id: "op-fixed".into(),
                    source: "codex".into(),
                    tool: "Edit".into(),
                    input_digest: format!("{digest_byte:064x}"),
                },
                base: Vec::new(),
                regions: Vec::new(),
                overwrites: Vec::new(),
                whole_file: Vec::new(),
                keys: Vec::new(),
                called: Vec::new(),
            }
        ),
        (s.clone(), p.clone(), 0_u8..4).prop_map(|(session, path, tag)| Command::IntentSet {
            session_id: SESSIONS[session].into(),
            paths: vec![PATHS[path].into()],
            summary: format!("task-{tag}"),
        }),
        (0_u8..4).prop_map(|tag| Command::Remember {
            workspace_id: "w1".into(),
            author: None,
            text: format!("note-{tag}"),
            paths: vec!["src/a.rs".into()],
            symbol: None,
            tags: Vec::new(),
        }),
        (s.clone(), 0_u8..4).prop_map(|(session, tag)| Command::SendMessage {
            workspace_id: "w1".into(),
            from: Some(SESSIONS[session].into()),
            to: None,
            text: format!("msg-{tag}"),
            paths: Vec::new(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        }),
        s.prop_map(|session| Command::Reserve {
            session_id: SESSIONS[session].into(),
            key: "adr".into(),
            after: 0,
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 8,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S7: retrying the same command under the same request ID replays its
    /// receipt before and after restart; a different command under the same ID
    /// is refused with `request_id_conflict` without mutating state or log.
    #[test]
    fn s7_retry_answers_from_receipt_and_different_command_conflicts(
        pairs in prop::collection::vec((gen_command(), gen_command()), 4..9),
    ) {
        let scratch = Scratch::new("s7");
        let path = scratch.db("state.sqlite");
        let mut store = Store::open(&path).expect("open");
        setup_workspace(&mut store);

        let mut recorded = Vec::new();
        for (idx, (cmd1, cmd2)) in pairs.iter().enumerate() {
            let id = format!("req-{idx}");
            let first = store.execute(&id, cmd1, cmd1, 50).expect("first execute");
            prop_assert!(!first.replayed);
            let events_after_first = event_count(&path);
            let state_after_first = store.state().clone();

            // Same command, same ID -> replayed receipt, no new events.
            let retry = store.execute(&id, cmd1, cmd1, 50).expect("retry execute");
            prop_assert!(retry.replayed);
            prop_assert_eq!(&retry.outcome, &first.outcome);
            prop_assert_eq!(event_count(&path), events_after_first);
            prop_assert_eq!(store.state(), &state_after_first);

            // Different command, same ID -> request_id_conflict, no mutation.
            if cmd2 != cmd1 {
                let conflict = store
                    .execute(&id, cmd2, cmd2, 50)
                    .expect("conflict execute");
                prop_assert!(!conflict.replayed);
                prop_assert!(
                    matches!(&conflict.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
                    "expected request_id_conflict, got {:?}",
                    conflict.outcome
                );
                prop_assert_eq!(event_count(&path), events_after_first);
                prop_assert_eq!(store.state(), &state_after_first);
            }
            recorded.push((id, cmd1.clone(), cmd2.clone(), first.outcome));
        }

        // Same checks hold after reopening from disk.
        drop(store);
        let mut reopened = Store::open(&path).expect("reopen");
        let events_after_reopen = event_count(&path);
        for (id, cmd1, cmd2, first_outcome) in &recorded {
            let retry_after = reopened
                .execute(id, cmd1, cmd1, 50)
                .expect("retry after reopen");
            prop_assert!(retry_after.replayed);
            prop_assert_eq!(&retry_after.outcome, first_outcome);
            prop_assert_eq!(event_count(&path), events_after_reopen);
            if cmd2 != cmd1 {
                let conflict_after = reopened
                    .execute(id, cmd2, cmd2, 50)
                    .expect("conflict after reopen");
                prop_assert!(
                    matches!(&conflict_after.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
                    "expected request_id_conflict after reopen, got {:?}",
                    conflict_after.outcome
                );
                prop_assert_eq!(event_count(&path), events_after_reopen);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// S8: schema versions, WAL + synchronous FULL, and newer-build refusal.
// ---------------------------------------------------------------------------

#[test]
fn s8_schema_versions_wal_synchronous_and_newer_build_refusal() {
    // 1. Fresh DB opens at schema version 4, in WAL mode with synchronous = FULL.
    let scratch = Scratch::new("s8");
    let path = scratch.db("fresh.sqlite");
    {
        let mut store = Store::open(&path).expect("open fresh store");
        let conn = Connection::open(&path).expect("open sqlite");
        let user_version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("user_version");
        assert_eq!(user_version, 4);
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal_mode");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        // Verify synchronous = FULL (2) on the live Store writer connection.
        conn.execute_batch(
            "CREATE TRIGGER assert_sync_full BEFORE INSERT ON receipts \
             WHEN (SELECT synchronous FROM pragma_synchronous) != 2 \
             BEGIN SELECT RAISE(ABORT, 'not synchronous FULL'); END;",
        )
        .expect("install sync trigger");
        setup_workspace(&mut store);
    }

    // 2. Unversioned (user_version = 0) database with pre-existing tables is refused.
    let unversioned = scratch.db("unversioned.sqlite");
    {
        let conn = Connection::open(&unversioned).expect("create unversioned");
        conn.execute_batch("CREATE TABLE stray (id INTEGER PRIMARY KEY); PRAGMA user_version = 0;")
            .expect("create stray table");
    }
    assert!(
        Store::open(&unversioned).is_err(),
        "unversioned DB with tables must be refused"
    );

    // 3. Exhaustive check over unsupported SQLite 32-bit `user_version` values:
    //    i32::MIN, -2..-1, 5..=20, and i32::MAX — reusing one seeded DB so no
    //    extra fsyncs are spent per version.
    let bad_db = scratch.db("bad-versions.sqlite");
    Connection::open(&path)
        .expect("open source")
        .execute("VACUUM INTO ?1", [bad_db.to_str().expect("utf8")])
        .expect("copy seeded db");
    let events_before = event_count(&bad_db);
    let bad_versions = [i32::MIN, -2, -1]
        .into_iter()
        .chain(5..=20_i32)
        .chain(std::iter::once(i32::MAX));
    for bad_version in bad_versions {
        Connection::open(&bad_db)
            .expect("open")
            .pragma_update(None, "user_version", bad_version)
            .expect("set bad user_version");
        let err = Store::open(&bad_db)
            .err()
            .expect("unsupported schema version must be refused");
        assert!(
            err.to_string()
                .contains("unsupported SQLite schema version"),
            "version {bad_version}: unexpected error {err}"
        );
        assert_eq!(
            event_count(&bad_db),
            events_before,
            "refused open for version {bad_version} appended events"
        );
    }

    // 4. Newer-build records recorded in `newest_writer` are refused naming the
    //    build needed, without appending any events.
    let future_db = scratch.db("future.sqlite");
    Connection::open(&path)
        .expect("open source")
        .execute("VACUUM INTO ?1", [future_db.to_str().expect("utf8")])
        .expect("copy seeded db");
    {
        let conn = Connection::open(&future_db).expect("open");
        conn.execute(
            "INSERT INTO events (event_json, recorded_at_ms) VALUES (?1, ?2)",
            rusqlite::params![r#"{"type":"future_event_not_in_this_build"}"#, 1_i64],
        )
        .expect("insert future event");
    }
    let future_events = event_count(&future_db);
    let this: Vec<u64> = env!("CARGO_PKG_VERSION")
        .split('.')
        .map(|part| part.parse().unwrap())
        .collect();
    let [major, minor, patch] = <[u64; 3]>::try_from(this).unwrap();
    let next_patch = format!("{major}.{minor}.{}", patch + 1);
    let next_minor = format!("{major}.{}.0", minor + 1);
    let next_major = format!("{}.0.0", major + 1);
    for future_version in [&*next_patch, &*next_minor, &*next_major, "99.0.0"] {
        Connection::open(&future_db)
            .expect("open")
            .execute(
                "UPDATE newest_writer SET version = ?1 WHERE id = 1",
                [future_version],
            )
            .expect("set future newest_writer");
        let err = Store::open(&future_db)
            .err()
            .expect("store from newer build must be refused");
        let message = err.to_string();
        assert!(
            message.contains(&format!("start LangSpan {future_version} or later")),
            "expected error naming {future_version}, got: {message}"
        );
        assert_eq!(
            event_count(&future_db),
            future_events,
            "refused newer-build open appended events"
        );
    }
}

// ---------------------------------------------------------------------------
// S9: every open advances generation by 1 and never revives a lease.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum S9Step {
    Admit {
        session: usize,
        path: usize,
        ttl_ms: u64,
    },
    Complete {
        idx: usize,
    },
    Advance {
        ms: u64,
    },
    Reopen,
}

fn s9_step() -> impl Strategy<Value = S9Step> {
    prop_oneof![
        4 => (0..SESSIONS.len(), 0..PATHS.len(), 50_u64..400).prop_map(
            |(session, path, ttl_ms)| S9Step::Admit { session, path, ttl_ms }
        ),
        2 => (0_usize..6).prop_map(|idx| S9Step::Complete { idx }),
        2 => (50_u64..500).prop_map(|ms| S9Step::Advance { ms }),
        3 => Just(S9Step::Reopen),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 8,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S9: every `Store::open` starts generation `previous + 1`, invalidates
    /// all prior grants, and `lease_valid` matches active && current generation
    /// && before deadline.
    #[test]
    fn s9_every_open_increments_generation_and_never_revives_a_grant(
        steps in prop::collection::vec(s9_step(), 6..14),
    ) {
        let scratch = Scratch::new("s9");
        let path = scratch.db("state.sqlite");
        let mut store = Store::open(&path).expect("open 1");
        let mut expected_gen = 1_u64;
        prop_assert_eq!(store.state().generation(), expected_gen);
        setup_workspace(&mut store);

        let mut now_ms = 10_u64;
        let mut next_id = 0_u64;
        let mut grants: Vec<(String, Command, String, u64)> = Vec::new();

        for step in &steps {
            match *step {
                S9Step::Admit { session, path, ttl_ms } => {
                    next_id += 1;
                    let id = format!("g-{next_id}");
                    let cmd = Command::Admit {
                        session_id: SESSIONS[session].into(),
                        paths: vec![PATHS[path].into()],
                        ttl_ms,
                    };
                    let exec = store.execute(&id, &cmd, &cmd, now_ms).expect("admit");
                    if let Outcome::Admitted { lease } = exec.outcome {
                        prop_assert_eq!(lease.generation, expected_gen);
                        grants.push((id, cmd, lease.lease_id, expected_gen));
                    }
                }
                S9Step::Complete { idx } => {
                    if !grants.is_empty() {
                        let (_, _, lease_id, _) = &grants[idx % grants.len()];
                        if let Some(lease) = store.state().leases().get(lease_id) {
                            let holder = lease.session_id.clone();
                            next_id += 1;
                            let id = format!("c-{next_id}");
                            let cmd = Command::Complete {
                                session_id: holder,
                                lease_id: lease_id.clone(),
                            };
                            store.execute(&id, &cmd, &cmd, now_ms).expect("complete");
                        }
                    }
                }
                S9Step::Advance { ms } => {
                    now_ms += ms;
                }
                S9Step::Reopen => {
                    drop(store);
                    store = Store::open(&path).expect("reopen");
                    expected_gen += 1;
                    prop_assert_eq!(store.state().generation(), expected_gen);
                    for session in SESSIONS {
                        next_id += 1;
                        let id = format!("reg-{next_id}");
                        let cmd = Command::SessionRegister {
                            session_id: session.into(),
                            workspace_id: "w1".into(),
                            parent: None,
                            headless: false,
                        };
                        store.execute(&id, &cmd, &cmd, now_ms).expect("reregister");
                    }
                    for (req_id, cmd, lease_id, granted_gen) in &grants {
                        let lease = &store.state().leases()[lease_id];
                        prop_assert_ne!(
                            &lease.status,
                            &LeaseStatus::Active,
                            "lease {} from gen {} survived restart into gen {}",
                            lease_id,
                            granted_gen,
                            expected_gen
                        );
                        let retry = store.execute(req_id, cmd, cmd, now_ms).expect("retry");
                        prop_assert!(retry.replayed);
                        prop_assert_eq!(retry.lease_valid, Some(false));
                    }
                }
            }

            // Check `lease_valid` contract on every recorded grant at `now_ms`.
            for (req_id, cmd, lease_id, _) in &grants {
                let retry = store.execute(req_id, cmd, cmd, now_ms).expect("check retry");
                let lease = &store.state().leases()[lease_id];
                let expected_valid = lease.status == LeaseStatus::Active
                    && lease.generation == store.state().generation()
                    && lease.expires_at_ms > now_ms;
                prop_assert_eq!(retry.lease_valid, Some(expected_valid));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// S10: frame framing, 64 KiB bound, single newline, and encode/read_frame round-trip.
// ---------------------------------------------------------------------------

struct CountingReader<R> {
    inner: R,
    bytes_read: usize,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.bytes_read += n;
        Ok(n)
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S10: whatever `encode` writes is at most 64 KiB, ends with one newline,
    /// contains no interior newline, and `read_frame` reads back the exact bytes
    /// even when trailing bytes follow on the stream.
    #[test]
    fn s10_encode_and_read_frame_round_trip(
        req_id in "[a-zA-Z0-9._-]{1,64}",
        text in ".*",
        trailing in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let request = Request::new(
            req_id.clone(),
            Command::Remember {
                workspace_id: "w1".into(),
                author: None,
                text: text.clone(),
                paths: vec!["src/a.rs".into()],
                symbol: None,
                tags: Vec::new(),
            },
        );
        if let Ok(frame) = encode(&request) {
            prop_assert!(frame.len() <= MAX_FRAME_BYTES);
            prop_assert_eq!(frame.last(), Some(&b'\n'));
            prop_assert!(!frame[..frame.len() - 1].contains(&b'\n'));
            let mut wire = frame.clone();
            wire.extend_from_slice(&trailing);
            let read = read_frame(&wire[..]).expect("read_frame");
            prop_assert_eq!(&read, &frame);
            let parsed: Request = serde_json::from_slice(&read).expect("decode Request");
            prop_assert_eq!(parsed, request);
        }

        let response = Response {
            version: PROTOCOL_VERSION,
            request_id: req_id,
            generation: 1,
            replayed: false,
            lease_valid: None,
            outcome: Outcome::Error {
                code: "test".into(),
                message: text,
            },
        };
        if let Ok(frame) = encode(&response) {
            prop_assert!(frame.len() <= MAX_FRAME_BYTES);
            prop_assert_eq!(frame.last(), Some(&b'\n'));
            prop_assert!(!frame[..frame.len() - 1].contains(&b'\n'));
            let mut wire = frame.clone();
            wire.extend_from_slice(&trailing);
            let read = read_frame(&wire[..]).expect("read_frame");
            prop_assert_eq!(&read, &frame);
            let parsed: Response = serde_json::from_slice(&read).expect("decode Response");
            prop_assert_eq!(parsed, response);
        }
    }
}

#[test]
fn s10_frame_boundaries_around_64_kib() {
    assert!(read_frame(&b""[..]).is_err());
    assert!(read_frame(&b"{}"[..]).is_err());

    for total_len in [1_usize, 65_534, 65_535, 65_536, 65_537, 65_540] {
        let mut with_nl = vec![b'a'; total_len - 1];
        with_nl.push(b'\n');
        let result = read_frame(&with_nl[..]);
        if total_len <= MAX_FRAME_BYTES {
            assert_eq!(result.expect("fits"), with_nl, "len {total_len}");
        } else {
            assert!(result.is_err(), "len {total_len} must fail");
        }

        let no_nl = vec![b'a'; total_len];
        assert!(
            read_frame(&no_nl[..]).is_err(),
            "no newline len {total_len}"
        );
    }

    let huge = vec![b'x'; MAX_FRAME_BYTES * 4];
    let mut reader = CountingReader {
        inner: &huge[..],
        bytes_read: 0,
    };
    assert!(read_frame(&mut reader).is_err());
    assert!(
        reader.bytes_read <= MAX_FRAME_BYTES + 1,
        "read_frame read {} bytes before rejecting",
        reader.bytes_read
    );

    let oversized = Request::new(
        "big",
        Command::Remember {
            workspace_id: "w1".into(),
            author: None,
            text: "x".repeat(MAX_FRAME_BYTES),
            paths: Vec::new(),
            symbol: None,
            tags: Vec::new(),
        },
    );
    assert!(encode(&oversized).is_err());
}

// ---------------------------------------------------------------------------
// S11 counterexample: valid stored event exceeds the 48 KiB event-page budget.
// ---------------------------------------------------------------------------

/// Refutes S11: `Command::AutoCheckEnable` with 49 arguments of 1,004 bytes
/// fits inside a 64 KiB wire request (`encode` succeeds), is accepted by
/// `decide` and committed by `Store::execute`, yet its stored JSON exceeds the
/// 48 KiB event-page budget (`48 * 1024 - 64 = 49,088` bytes) so `Command::Events`
/// fails with `"one event exceeds the transport page budget"` and an event-page
/// cursor can never pass it.
#[test]
fn s11_counterexample_valid_stored_event_exceeds_event_page_budget() {
    let scratch = Scratch::new("s11");
    let path = scratch.db("state.sqlite");
    let mut store = Store::open(&path).expect("open");
    setup_workspace(&mut store);

    let command = Command::AutoCheckEnable {
        workspace_id: "w1".into(),
        name: "big-check".into(),
        argv: (0..49)
            .map(|i| format!("{i:04}-{}", "a".repeat(999)))
            .collect(),
        timeout_s: 60,
        on_interface_change: None,
    };
    let wire = encode(&Request::new("enable-big", command.clone()))
        .expect("request fits within 64 KiB wire frame");
    assert!(wire.len() <= MAX_FRAME_BYTES);

    let before_seq = StoreHarness::max_seq(&path);
    let outcome = store
        .execute("enable-big", &command, &command, 1)
        .expect("store commits valid AutoCheckEnabled event")
        .outcome;
    assert!(
        matches!(outcome, Outcome::AutoCheck { .. }),
        "expected AutoCheck, got {outcome:?}"
    );

    let read_events = Command::Events {
        after: before_seq,
        limit: 100,
    };
    let err = store
        .execute("read-events", &read_events, &read_events, 2)
        .expect_err("S11 counterexample: event page fails on valid oversized event");
    assert!(
        err.to_string()
            .contains("one event exceeds the transport page budget"),
        "unexpected error: {err}"
    );
}

// ---------------------------------------------------------------------------
// S12: exhaustive protocol version and capability set verification.
// ---------------------------------------------------------------------------

#[test]
fn s12_protocol_versions_and_capability_sets_exhaustive() {
    for version in (0..=255_u16).chain(std::iter::once(u16::MAX)) {
        let expected = (OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&version);
        assert_eq!(answers(version), expected, "answers({version})");
    }
    assert_eq!(OLDEST_PROTOCOL_VERSION, 3);
    assert_eq!(PROTOCOL_VERSION, 10);

    let mut previous = Capabilities::negotiate(OLDEST_PROTOCOL_VERSION, None);
    for version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION {
        let granted = Capabilities::negotiate(version, None);
        for &(name, since) in CAPABILITIES {
            let expected = since.is_some_and(|intro| intro <= version);
            assert_eq!(
                granted.has(name),
                expected,
                "version {version} capability {name} (since {since:?})"
            );
            if previous.has(name) {
                assert!(
                    granted.has(name),
                    "version {version} dropped capability {name} present in earlier version"
                );
            }
        }
        previous = granted;
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S12 named negotiation: naming any subset of capabilities plus unknown
    /// names grants exactly the known named capabilities in table order.
    #[test]
    fn s12_named_capabilities_grant_exact_known_subset(
        version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION,
        mask in any::<u64>(),
        unknown in prop::collection::vec("unknown_[a-z]{1,8}", 0..4),
    ) {
        let mut asked: Vec<String> = CAPABILITIES
            .iter()
            .enumerate()
            .filter(|(bit, _)| (mask >> bit) & 1 == 1)
            .map(|(_, (name, _))| (*name).to_owned())
            .collect();
        let expected = asked.clone();
        asked.extend(unknown);
        let granted = Capabilities::negotiate(version, Some(&asked));
        prop_assert_eq!(granted.names(), expected);
    }
}

// ---------------------------------------------------------------------------
// S14 counterexamples: coordinator-generated request IDs collide in same ms.
// ---------------------------------------------------------------------------

/// Refutes S14: `src/daemon.rs` formats scan-outcome request IDs as
/// `format!("scan-outcome-{}-{now}", store.state().generation)` without a
/// workspace or monotonic sequence component, so two workspaces finishing a
/// scan in the same millisecond collide with `request_id_conflict`. Likewise,
/// `src/daemon/wake_worker.rs` formats wake step IDs as
/// `format!("{wake_id}-{now}")`, so two steps in the same millisecond collide.
#[test]
fn s14_counterexample_coordinator_request_ids_collide_in_same_millisecond() {
    let scratch = Scratch::new("s14");
    let path = scratch.db("state.sqlite");
    let mut store = Store::open(&path).expect("open");
    for (id, root) in [("w1", "/repo/w1"), ("w2", "/repo/w2")] {
        let cmd = Command::WorkspaceRegister {
            workspace_id: id.into(),
            root: root.into(),
        };
        store
            .execute(&format!("reg-{id}"), &cmd, &cmd, 0)
            .expect("reg");
    }

    // 1. `src/daemon.rs` scan-outcome-{generation}-{now} collision.
    let now = 1_000_u64;
    let id_w1 = format!("scan-outcome-{}-{now}", store.state().generation());
    let id_w2 = format!("scan-outcome-{}-{now}", store.state().generation());
    assert_eq!(id_w1, id_w2);

    let scan_w1 = Command::ObserveScan {
        workspace_id: "w1".into(),
        failure: None,
        coverage: None,
    };
    let scan_w2 = Command::ObserveScan {
        workspace_id: "w2".into(),
        failure: None,
        coverage: None,
    };
    let first = store
        .execute(&id_w1, &scan_w1, &scan_w1, now)
        .expect("first scan outcome");
    assert!(matches!(first.outcome, Outcome::ScanObserved { .. }));

    let second = store
        .execute(&id_w2, &scan_w2, &scan_w2, now)
        .expect("second scan outcome");
    assert!(
        matches!(&second.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
        "expected request_id_conflict on same-ms scan outcome, got {:?}",
        second.outcome
    );

    // 2. `src/daemon/wake_worker.rs` `{wake_id}-{now}` collision on Started + Finished.
    let enable = Command::WakeEnable {
        workspace_id: "w1".into(),
        setting: WakeSetting {
            host: "claude-code".into(),
            path: "/usr/bin/true".into(),
            after_s: 60,
            max_per_day: 4,
            run_limit_s: 60,
        },
    };
    let enabled = store
        .execute("wake-enable", &enable, &enable, now)
        .expect("enable wake");
    assert!(matches!(enabled.outcome, Outcome::Wake { .. }));
    let send = Command::SendMessage {
        workspace_id: "w1".into(),
        from: None,
        to: None,
        text: "please check".into(),
        paths: Vec::new(),
        to_paths: Vec::new(),
        to_symbol: None,
        remote: false,
        sender_source: None,
        now: false,
    };
    let msg_id = match store
        .execute("owner-msg", &send, &send, now)
        .expect("send")
        .outcome
    {
        Outcome::MessageSent { message, .. } => message.message_id,
        other => panic!("expected MessageSent, got {other:?}"),
    };

    let wake_id = format!("wake-{}-{now}", store.state().generation());
    let step_id = format!("{wake_id}-{now}");
    let started = Command::ObserveWake {
        workspace_id: "w1".into(),
        wake_id: wake_id.clone(),
        step: WakeStep::Started {
            message_id: msg_id,
            pid: 42,
        },
    };
    let finished = Command::ObserveWake {
        workspace_id: "w1".into(),
        wake_id,
        step: WakeStep::Finished {
            result: WakeResult::Exited,
            exit_code: Some(1),
            signal: None,
        },
    };
    let wake_start = store
        .execute(&step_id, &started, &started, now)
        .expect("wake started");
    assert!(matches!(wake_start.outcome, Outcome::Wake { .. }));
    let wake_finish = store
        .execute(&step_id, &finished, &finished, now)
        .expect("wake finished");
    assert!(
        matches!(&wake_finish.outcome, Outcome::Error { code, .. } if code == "request_id_conflict"),
        "expected request_id_conflict on same-ms wake step, got {:?}",
        wake_finish.outcome
    );
}
