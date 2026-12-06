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
//! - S11: no command commits an event whose shown JSON exceeds the 48 KiB
//!   event-page budget (`2 * json.len() + 256 <= 48 * 1024`), and both
//!   `events` and `chained_events` cursors always advance cleanly.
//! - S12: exhaustive check that versions 3 to 10 map to their capability sets.
//! - S13: one coordinator holds `daemon.lock` for its lifetime, rejecting
//!   concurrent/repeated writers without mutating the lock/socket/store, while
//!   read-only readers write zero bytes or rows and enforce `SQLITE_OPEN_READ_ONLY`.
//! - S14: coordinator-generated internal request and wake IDs use a shared
//!   monotonic sequence so same-millisecond calls never collide.
//! - S15: owner-only `0700` state directory, `0600` state files, symbolic-link
//!   refusal for directory and state files, and coordinator exit when opened to
//!   others or replaced.

#[cfg(unix)]
use langspan::daemon::issue_token;
use langspan::daemon::{coordinator_wire_id, internal_request_id, wake_step_request_id};
use langspan::protocol::{
    CAPABILITIES, Capabilities, MAX_FRAME_BYTES, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION,
    Request, Response, answers, encode, read_frame,
};
use langspan::store::chain::{GENESIS, link, verify};
use langspan::store::rebuild::state_at;
use langspan::store::{PAGE_BUDGET_BYTES, ReportReader, Store, event_fits_page};
#[cfg(unix)]
use langspan::{client, ipc::autostart};
use langspan_core::{
    AutoCheck, CheckResult, Command, ErrorCode, Event, FileKind, FileState, LeaseStatus,
    LivenessStatus, ObservedFile, Outcome, ProcessIdentity, SnapshotRecord, SourceOrigin, State,
    SymbolFinding, SymbolFindingKind, SymbolFindings, ToolIdentity, TurnQueueing, WakeResult,
    WakeSetting, WakeStep, validate_request_id,
};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestCaseError};
use rusqlite::{Connection, OpenFlags};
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
    retained_digests: BTreeMap<u64, String>,
}

impl StoreHarness {
    fn new(path: PathBuf) -> Self {
        let wall = Wall::at(START_WALL_MS);
        let mut store = wall.open(&path);
        setup_workspace(&mut store);
        Self {
            path,
            wall,
            store: Some(store),
            mono_ms: 100,
            next_id: 0,
            granted_leases: Vec::new(),
            highest_seq_seen: 0,
            retained_digests: BTreeMap::new(),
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

    fn verify_sequences_and_chain(&mut self, compacted: bool) -> Result<(), TestCaseError> {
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
        let mut retained = BTreeMap::new();
        for (seq, json, digest) in &rows {
            prop_assert!(*seq > prev_seq, "non-increasing seq {seq} after {prev_seq}");
            if let Some(previous) = self.retained_digests.remove(seq) {
                prop_assert_eq!(digest.as_ref(), Some(&previous), "event {} changed", seq);
            } else {
                prop_assert!(!compacted, "compaction introduced event {seq}");
                prop_assert!(
                    *seq > self.highest_seq_seen,
                    "new event {seq} did not exceed prior high {}",
                    self.highest_seq_seen
                );
            }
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
            retained.insert(*seq, expected.clone());
            head = expected;
            prev_seq = *seq;
        }
        prop_assert!(
            compacted || self.retained_digests.is_empty(),
            "events disappeared without compaction"
        );
        self.retained_digests = retained;
        self.highest_seq_seen = self.highest_seq_seen.max(prev_seq);
        let last_gap = gaps.last_key_value().map_or(0, |(&seq, _)| seq);
        prop_assert_eq!(
            prev_seq.max(last_gap),
            self.highest_seq_seen,
            "the last retained event or recorded gap must account for the highest sequence"
        );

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
        harness.verify_sequences_and_chain(false)?;
        for step in &steps {
            let before_max = harness.highest_seq_seen;
            harness.apply_step(step, true);
            let compacted = matches!(step, HistoryStep::Compact);
            harness.verify_sequences_and_chain(compacted)?;
            if compacted {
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
                harness.verify_sequences_and_chain(false)?;
            }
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
        harness.verify_sequences_and_chain(false)?;
        for step in &steps {
            harness.apply_step(step, true);
            harness.verify_sequences_and_chain(matches!(step, HistoryStep::Compact))?;
        }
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
// S11: every committed event fits one event page (48 KiB less envelope).
// ---------------------------------------------------------------------------

fn s11_boundary_auto_check(last_arg_len: usize) -> Command {
    let mut argv: Vec<String> = (0..24)
        .map(|i| format!("{i:02}-{}", "a".repeat(997)))
        .collect();
    argv.push("x".repeat(last_arg_len));
    Command::AutoCheckEnable {
        workspace_id: "w1".into(),
        name: "boundary-check".into(),
        argv,
        timeout_s: 60,
        on_interface_change: None,
    }
}

fn s11_drain_event_pages(store: &mut Store, after_seq: u64) -> Vec<u64> {
    let mut unchained_seqs = Vec::new();
    let mut cursor = after_seq;
    loop {
        let cmd = Command::Events {
            after: cursor,
            limit: 1,
        };
        let outcome = store
            .execute(&format!("read-u-{cursor}"), &cmd, &cmd, 9_999)
            .expect("unchained event page must succeed")
            .outcome;
        let Outcome::Events { events } = outcome else {
            panic!("expected Events outcome, got {outcome:?}");
        };
        if events.is_empty() {
            break;
        }
        assert_eq!(events.len(), 1);
        cursor = events[0].seq;
        unchained_seqs.push(cursor);
    }

    let mut chained_seqs = Vec::new();
    let mut cursor = after_seq;
    loop {
        let outcome = store
            .chained_events(cursor, 1)
            .expect("chained event page must succeed");
        let Outcome::Events { events } = outcome else {
            panic!("expected Events outcome, got {outcome:?}");
        };
        if events.is_empty() {
            break;
        }
        assert_eq!(events.len(), 1);
        cursor = events[0].seq;
        chained_seqs.push(cursor);
    }
    assert_eq!(unchained_seqs, chained_seqs);
    chained_seqs
}

/// Verifies S11: oversized commands (including the historical `AutoCheckEnable`
/// counterexample of 49 args of 1,004 bytes, plus `ObserveSource` and
/// `RecordCheck` with `symbol_findings`) are refused cleanly with `event_too_large`
/// before committing any event or receipt; events up to the exact `chained_events`
/// boundary (`2 * json.len() + 256 <= 48 * 1024`, i.e., 24,448 bytes) commit
/// and advance both `events` and `chained_events` cursors cleanly.
#[test]
fn s11_oversized_events_are_refused_and_event_pages_always_advance() {
    let scratch = Scratch::new("s11");
    let path = scratch.db("state.sqlite");
    let mut store = Store::open(&path).expect("open");
    setup_workspace(&mut store);
    let before_seq = StoreHarness::max_seq(&path);

    // 1. Exact historical counterexample: 49 args of 1,004 bytes fits a 64 KiB
    //    wire frame, yet exceeds the event-page budget and must be refused
    //    without writing any event or receipt or mutating state.
    let big_check = Command::AutoCheckEnable {
        workspace_id: "w1".into(),
        name: "big-check".into(),
        argv: (0..49)
            .map(|i| format!("{i:04}-{}", "a".repeat(999)))
            .collect(),
        timeout_s: 60,
        on_interface_change: None,
    };
    let wire = encode(&Request::new("enable-big", big_check.clone()))
        .expect("request fits within 64 KiB wire frame");
    assert!(wire.len() <= MAX_FRAME_BYTES);

    let events_before = event_count(&path);
    let state_before = store.state().clone();
    let refused = store
        .execute("enable-big", &big_check, &big_check, 1)
        .expect("refusal returns Outcome::Error");
    assert!(!refused.replayed);
    assert!(
        matches!(&refused.outcome, Outcome::Error { code, .. } if code == ErrorCode::EventTooLarge.as_str()),
        "expected event_too_large, got {:?}",
        refused.outcome
    );
    assert_eq!(event_count(&path), events_before);
    assert_eq!(receipt_count(&path, "enable-big"), 0);
    assert_eq!(store.state(), &state_before);

    // Because no receipt was committed, the same request ID remains available
    // for a valid smaller request.
    let small_check = Command::AutoCheckEnable {
        workspace_id: "w1".into(),
        name: "small-check".into(),
        argv: vec!["cargo".into(), "test".into()],
        timeout_s: 60,
        on_interface_change: None,
    };
    let ok = store
        .execute("enable-big", &small_check, &small_check, 2)
        .expect("valid smaller command succeeds with unused request ID");
    assert!(matches!(ok.outcome, Outcome::AutoCheck { .. }));

    // 2. Other oversized event-producing commands that fit a 64 KiB wire frame
    //    are likewise refused cleanly without committing events or receipts.
    let large_files: Vec<ObservedFile> = (0..60)
        .map(|i| ObservedFile {
            path: format!("src/pkg_{i:02}/{}.rs", "d".repeat(450)),
            state: FileState::Present {
                digest: format!("{i:064x}"),
                kind: FileKind::Regular,
            },
        })
        .collect();
    let large_findings: Vec<SymbolFinding> = (0..28)
        .map(|i| SymbolFinding {
            finding: SymbolFindingKind::BothChanged,
            name: format!("sym_{i:02}"),
            branch: format!("branch_{i:02}"),
            path: format!("src/f_{i:02}.rs"),
            line: 10,
            before: "x".repeat(250),
            after: Some("y".repeat(250)),
            renamed_to: None,
            other_branch: format!("other_{i:02}"),
            other_path: format!("src/g_{i:02}.rs"),
            other_line: 20,
            other_after: Some("z".repeat(250)),
            args: None,
            takes: None,
        })
        .collect();
    let other_oversized = [
        (
            "big-source",
            Command::ObserveSource {
                session_id: "alice".into(),
                files: large_files,
                origin: SourceOrigin::Read,
            },
        ),
        (
            "big-record-check",
            Command::RecordCheck {
                workspace_id: "w1".into(),
                name: "big-combined".into(),
                command: "cargo test".into(),
                tree_oid: "a".repeat(40),
                head_oid: None,
                inputs: vec!["b".repeat(40)],
                result: CheckResult::Passed {},
                duration_ms: 10,
                report: None,
                tests: None,
                rerun: None,
                writes_before: None,
                command_id: None,
                symbol_findings: Some(Box::new(SymbolFindings {
                    findings: large_findings,
                    more: 0,
                    files_indexed: 1,
                    files_skipped: 0,
                    note: None,
                })),
            },
        ),
    ];
    for (req_id, cmd) in other_oversized {
        let frame = encode(&Request::new(req_id, cmd.clone())).expect("fits wire frame");
        assert!(frame.len() <= MAX_FRAME_BYTES);
        let events_before = event_count(&path);
        let state_before = store.state().clone();
        let exec = store.execute(req_id, &cmd, &cmd, 3).expect("refusal");
        assert!(
            matches!(&exec.outcome, Outcome::Error { code, .. } if code == ErrorCode::EventTooLarge.as_str()),
            "{req_id}: expected event_too_large, got {:?}",
            exec.outcome
        );
        assert_eq!(event_count(&path), events_before);
        assert_eq!(receipt_count(&path, req_id), 0);
        assert_eq!(store.state(), &state_before);
    }

    // 3. Exact boundary sweep around `2 * json.len() + 256 == PAGE_BUDGET_BYTES`
    //    (max shown JSON = 24,448 bytes).
    let max_json_bytes = (PAGE_BUDGET_BYTES - 256) / 2;
    assert!(event_fits_page(max_json_bytes));
    assert!(!event_fits_page(max_json_bytes + 1));

    let sample_cmd = s11_boundary_auto_check(1);
    let Command::AutoCheckEnable {
        workspace_id,
        name,
        argv,
        timeout_s,
        ..
    } = sample_cmd
    else {
        unreachable!();
    };
    let sample_len = serde_json::to_string(&Event::AutoCheckEnabled {
        check: AutoCheck {
            workspace_id,
            name,
            argv,
            timeout_s,
            on_interface_change: None,
        },
    })
    .expect("json")
    .len();
    let exact_arg_len = 1 + (max_json_bytes - sample_len);

    for (idx, last_len) in (exact_arg_len - 4..=exact_arg_len + 4).enumerate() {
        let req_id = format!("boundary-{idx}");
        let cmd = s11_boundary_auto_check(last_len);
        let Command::AutoCheckEnable {
            workspace_id,
            name,
            argv,
            timeout_s,
            ..
        } = cmd.clone()
        else {
            unreachable!();
        };
        let json_len = serde_json::to_string(&Event::AutoCheckEnabled {
            check: AutoCheck {
                workspace_id,
                name,
                argv,
                timeout_s,
                on_interface_change: None,
            },
        })
        .expect("json")
        .len();
        let should_fit = json_len <= max_json_bytes;
        assert_eq!(event_fits_page(json_len), should_fit);

        let events_before = event_count(&path);
        let state_before = store.state().clone();
        let exec = store
            .execute(&req_id, &cmd, &cmd, 10 + idx as u64)
            .expect("boundary execute");
        if should_fit {
            assert!(
                matches!(exec.outcome, Outcome::AutoCheck { .. }),
                "len {json_len} should commit, got {:?}",
                exec.outcome
            );
            assert_eq!(event_count(&path), events_before + 1);
            assert_eq!(receipt_count(&path, &req_id), 1);
        } else {
            assert!(
                matches!(&exec.outcome, Outcome::Error { code, .. } if code == ErrorCode::EventTooLarge.as_str()),
                "len {json_len} should refuse, got {:?}",
                exec.outcome
            );
            assert_eq!(event_count(&path), events_before);
            assert_eq!(receipt_count(&path, &req_id), 0);
            assert_eq!(store.state(), &state_before);
        }
    }

    // 4. Both `events` and `chained_events` advance past every committed event
    //    (including exact 24,448-byte rows) with zero errors.
    let seqs = s11_drain_event_pages(&mut store, before_seq);
    assert_eq!(seqs.len(), 6);
}

#[derive(Debug, Clone)]
enum S11Op {
    AutoCheck { args: usize, arg_len: usize },
    Source { count: usize, path_pad: usize },
    RecordCheck { findings: usize, sig_len: usize },
}

fn s11_op() -> impl Strategy<Value = S11Op> {
    prop_oneof![
        (1_usize..=52, 950_usize..=1010)
            .prop_map(|(args, arg_len)| S11Op::AutoCheck { args, arg_len }),
        (1_usize..=64, 10_usize..=460)
            .prop_map(|(count, path_pad)| S11Op::Source { count, path_pad }),
        (1_usize..=30, 10_usize..=250)
            .prop_map(|(findings, sig_len)| S11Op::RecordCheck { findings, sig_len }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 16,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/store_invariants.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// S11 property: across sequences of valid commands straddling the event
    /// page budget, every committed event fits `event_fits_page`, oversized
    /// commands leave state/events/receipts untouched, and both unchained and
    /// chained event-page cursors always advance to the end of the log.
    #[test]
    fn s11_events_within_page_budget_commit_and_oversized_refuse_cleanly(
        ops in prop::collection::vec(s11_op(), 4..10),
    ) {
        let scratch = Scratch::new("s11-prop");
        let path = scratch.db("state.sqlite");
        let mut store = Store::open(&path).expect("open");
        setup_workspace(&mut store);

        for (step, op) in ops.iter().enumerate() {
            let req_id = format!("s11p-{step}");
            let cmd = match *op {
                S11Op::AutoCheck { args, arg_len } => Command::AutoCheckEnable {
                    workspace_id: "w1".into(),
                    name: format!("c-{step}"),
                    argv: (0..args)
                        .map(|i| format!("{i:02}-{}", "a".repeat(arg_len.saturating_sub(3))))
                        .collect(),
                    timeout_s: 60,
                    on_interface_change: None,
                },
                S11Op::Source { count, path_pad } => Command::ObserveSource {
                    session_id: "alice".into(),
                    files: (0..count)
                        .map(|i| ObservedFile {
                            path: format!("src/p_{step}_{i:02}/{}.rs", "d".repeat(path_pad)),
                            state: FileState::Present {
                                digest: format!("{i:064x}"),
                                kind: FileKind::Regular,
                            },
                        })
                        .collect(),
                    origin: SourceOrigin::Read,
                },
                S11Op::RecordCheck { findings, sig_len } => Command::RecordCheck {
                    workspace_id: "w1".into(),
                    name: format!("r-{step}"),
                    command: "cargo test".into(),
                    tree_oid: format!("{step:040x}"),
                    head_oid: None,
                    inputs: vec![format!("{:040x}", step + 1)],
                    result: CheckResult::Passed {},
                    duration_ms: 10,
                    report: None,
                    tests: None,
                    rerun: None,
                    writes_before: None,
                    command_id: None,
                    symbol_findings: Some(Box::new(SymbolFindings {
                        findings: (0..findings)
                            .map(|i| SymbolFinding {
                                finding: SymbolFindingKind::BothChanged,
                                name: format!("sym_{step}_{i:02}"),
                                branch: format!("branch_{i:02}"),
                                path: format!("src/f_{step}_{i:02}.rs"),
                                line: 10,
                                before: "x".repeat(sig_len),
                                after: Some("y".repeat(sig_len)),
                                renamed_to: None,
                                other_branch: format!("other_{i:02}"),
                                other_path: format!("src/g_{step}_{i:02}.rs"),
                                other_line: 20,
                                other_after: Some("z".repeat(sig_len)),
                                args: None,
                                takes: None,
                            })
                            .collect(),
                        more: 0,
                        files_indexed: 1,
                        files_skipped: 0,
                        note: None,
                    })),
                },
            };

            let events_before = event_count(&path);
            let state_before = store.state().clone();
            let decision = langspan_core::decide(store.state(), &cmd, &req_id, 10 + step as u64);
            let all_fit = decision.events.iter().all(|event| {
                serde_json::to_string(event)
                    .map(|json| event_fits_page(json.len()))
                    .unwrap_or(false)
            });

            let exec = store
                .execute(&req_id, &cmd, &cmd, 10 + step as u64)
                .expect("execute");
            if !all_fit {
                prop_assert!(
                    matches!(&exec.outcome, Outcome::Error { code, .. } if code == ErrorCode::EventTooLarge.as_str()),
                    "oversized event committed or returned wrong error: {:?}",
                    exec.outcome
                );
                prop_assert_eq!(event_count(&path), events_before);
                prop_assert_eq!(receipt_count(&path, &req_id), 0);
                prop_assert_eq!(store.state(), &state_before);
            }
        }

        let _ = s11_drain_event_pages(&mut store, 0);
    }
}

/// Verifies S11 on `Store::record_scan` -> `Store::commit_with_snapshot`: a
/// valid Git scan delta whose single derived `Event::UncoordinatedChanged`
/// would exceed `event_fits_page` splits into page-fitting events committed
/// atomically with `git_snapshots` (preserving every observed disk and
/// uncoordinated fact), keeps both event-page cursors and `verify` clean,
/// replays identically, and rescans cleanly without stalling or re-emitting
/// already-recorded changes; oversized `ScanCoverage` sample paths are likewise
/// bounded while preserving exact counts.
#[test]
fn s11_oversized_scan_delta_splits_atomically_and_rescans_cleanly() {
    use langspan::git::observer::{BranchRecord, FileKind as ObsFileKind, FileVersion, Snapshot};
    use langspan_core::{ScanCoverage, ScanSummary};

    let scratch = Scratch::new("s11-scan");
    let path = scratch.db("state.sqlite");
    let mut store = Store::open(&path).expect("open");
    setup_workspace(&mut store);

    let codex_reg = Command::SessionRegister {
        session_id: "codex.s1".into(),
        workspace_id: "w1".into(),
        parent: None,
        headless: false,
    };
    assert!(matches!(
        store
            .execute("reg-codex", &codex_reg, &codex_reg, 0)
            .expect("register codex session")
            .outcome,
        Outcome::Session { .. }
    ));

    // Eight 512-byte valid relative paths with `\x01` JSON-escape to 6 bytes
    // per byte (~3,057 bytes each), making a single `Event::UncoordinatedChanged`
    // exceed the 24,448-byte `event_fits_page` budget while passing
    // `validate_scan` and `decide`.
    let make_files = |digest_ch: char, dirty: bool| -> BTreeMap<String, FileVersion> {
        (0..8)
            .map(|i| {
                let file_path = format!("f{i}-{}", "\x01".repeat(509));
                assert_eq!(file_path.len(), 512);
                (
                    file_path,
                    FileVersion {
                        digest: Some(digest_ch.to_string().repeat(64)),
                        kind: ObsFileKind::Regular,
                        dirty,
                        conflicted: false,
                    },
                )
            })
            .collect()
    };
    let make_snapshot = |files: BTreeMap<String, FileVersion>, coverage: ScanCoverage| Snapshot {
        root: "/inv-workspace".into(),
        common_dir: "/inv-workspace/.git".into(),
        head: Some("1".repeat(40)),
        head_tree: Some("2".repeat(40)),
        branch: Some("main".into()),
        files,
        branches: vec![BranchRecord {
            name: "main".into(),
            commit: "1".repeat(40),
            tree: "2".repeat(40),
        }],
        coverage,
        ..Snapshot::default()
    };

    // Baseline scan has no prior snapshot, so it emits no `UncoordinatedChanged`
    // and commits cleanly.
    let baseline = make_snapshot(make_files('a', false), ScanCoverage::default());
    assert!(
        store
            .record_scan("w1", &baseline, 1)
            .expect("baseline scan commits")
            >= 2
    );

    // Direct client `Command::ObserveUncoordinated` with the same 8 oversized
    // files is still refused by `Store::execute` with `event_too_large`.
    let direct_uncoord = Command::ObserveUncoordinated {
        workspace_id: "w1".into(),
        files: make_files('b', true)
            .into_iter()
            .map(|(file_path, version)| ObservedFile {
                path: file_path,
                state: FileState::Present {
                    digest: version.digest.expect("digest"),
                    kind: FileKind::Regular,
                },
            })
            .collect(),
        scanned_from_ms: None,
    };
    let direct_events_before = event_count(&path);
    let direct_state_before = store.state().clone();
    let direct_exec = store
        .execute("direct-big-uncoord", &direct_uncoord, &direct_uncoord, 1)
        .expect("direct refusal");
    assert!(matches!(
        &direct_exec.outcome,
        Outcome::Error { code, .. } if code == ErrorCode::EventTooLarge.as_str()
    ));
    assert_eq!(event_count(&path), direct_events_before);
    assert_eq!(receipt_count(&path, "direct-big-uncoord"), 0);
    assert_eq!(store.state(), &direct_state_before);

    let read_git_snapshot = |db: &Path| -> (Snapshot, ScanSummary) {
        let conn = Connection::open(db).expect("open sqlite");
        let (snap_json, sum_json): (String, String) = conn
            .query_row(
                "SELECT snapshot_json, summary_json FROM git_snapshots WHERE workspace_id = 'w1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("git_snapshots row");
        (
            serde_json::from_str(&snap_json).expect("decode snapshot"),
            serde_json::from_str(&sum_json).expect("decode summary"),
        )
    };

    // Second scan changes all 8 files AND carries oversized coverage sample
    // paths (8 too-large + 8 submodule 512-byte `\x01` paths). `record_scan`
    // must split `UncoordinatedChanged` into page-fitting events, bound
    // `summary.coverage`, and commit all facts + snapshot atomically.
    let huge_coverage = ScanCoverage {
        omitted: 2,
        too_large: 8,
        too_large_paths: (0..8)
            .map(|i| format!("l{i}-{}", "\x01".repeat(509)))
            .collect(),
        submodules: 8,
        submodule_paths: (0..8)
            .map(|i| format!("s{i}-{}", "\x01".repeat(509)))
            .collect(),
        skip_worktree: 1,
    };
    let raw_coverage_len = serde_json::to_string(&Event::ScanCoverageObserved {
        workspace_id: "w1".into(),
        coverage: Some(huge_coverage.clone()),
    })
    .expect("json")
    .len();
    assert!(!event_fits_page(raw_coverage_len));

    let changed_files = make_files('b', true);
    let expected_paths: BTreeSet<String> = changed_files.keys().cloned().collect();
    let changed = make_snapshot(changed_files, huge_coverage);
    let seq_before_delta = StoreHarness::max_seq(&path);

    let observed = store
        .record_scan("w1", &changed, 2)
        .expect("oversized scan delta must split and commit atomically");
    assert_eq!(observed, 8, "all 8 disk changes must be observed");

    // Snapshot updated atomically to `changed` with bounded coverage preserving counts.
    let (saved_snapshot, saved_summary) = read_git_snapshot(&path);
    assert_eq!(saved_snapshot.files, changed.files);
    assert_eq!(saved_summary.observed_at_ms, 2);
    let bounded_coverage = saved_summary
        .coverage
        .expect("summary retains bounded coverage");
    assert_eq!(bounded_coverage.omitted, 2);
    assert_eq!(bounded_coverage.too_large, 8);
    assert_eq!(bounded_coverage.submodules, 8);
    assert_eq!(bounded_coverage.skip_worktree, 1);
    assert!(event_fits_page(
        serde_json::to_string(&Event::ScanCoverageObserved {
            workspace_id: "w1".into(),
            coverage: Some(bounded_coverage.clone()),
        })
        .expect("json")
        .len()
    ));

    // Inspect committed delta events: every event fits `event_fits_page`, all 8
    // `DiskObserved` facts exist, and `UncoordinatedChanged` split across >= 2
    // events preserving every `(path, FileState)` and `codex.s1` attribution.
    let mut disk_paths = BTreeSet::new();
    let mut uncoord_events = 0usize;
    let mut uncoord_files = BTreeMap::new();
    {
        let conn = Connection::open(&path).expect("open sqlite");
        let mut stmt = conn
            .prepare("SELECT event_json FROM events WHERE seq > ?1 ORDER BY seq")
            .expect("prepare");
        let rows = stmt
            .query_map([seq_before_delta as i64], |row| row.get::<_, String>(0))
            .expect("query");
        for row in rows {
            let json = row.expect("event_json");
            assert!(
                event_fits_page(json.len()),
                "committed scan event exceeded page budget: {} bytes",
                json.len()
            );
            let event: Event = serde_json::from_str(&json).expect("decode event");
            match event {
                Event::DiskObserved { observation } => {
                    assert_eq!(
                        observation.before,
                        Some(FileState::Present {
                            digest: "a".repeat(64),
                            kind: FileKind::Regular,
                        })
                    );
                    assert_eq!(
                        observation.after,
                        FileState::Present {
                            digest: "b".repeat(64),
                            kind: FileKind::Regular,
                        }
                    );
                    disk_paths.insert(observation.path);
                }
                Event::UncoordinatedChanged { change } => {
                    uncoord_events += 1;
                    assert_eq!(change.sessions, vec!["codex.s1".to_string()]);
                    for file in change.files {
                        uncoord_files.insert(file.path, file.state);
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(disk_paths, expected_paths);
    assert!(
        uncoord_events >= 2,
        "expected oversized UncoordinatedChanged to split, got {uncoord_events}"
    );
    assert_eq!(
        uncoord_files.keys().cloned().collect::<BTreeSet<_>>(),
        expected_paths
    );
    assert!(uncoord_files.values().all(|state| {
        *state
            == FileState::Present {
                digest: "b".repeat(64),
                kind: FileKind::Regular,
            }
    }));

    // In-memory state preserves all 8 files across the split notices, and peer
    // briefings deliver every one of them across consecutive turns.
    let state_uncoord = store
        .state()
        .uncoordinated()
        .get("w1")
        .expect("workspace uncoordinated changes");
    assert_eq!(state_uncoord.len(), uncoord_events);
    let mut delivered_paths = BTreeSet::new();
    for turn in 0..uncoord_events {
        let brief = Command::Brief {
            session_id: "alice".into(),
            max_peers: 8,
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
            remote_messages: false,
        };
        let exec = store
            .execute(&format!("brief-{turn}"), &brief, &brief, 2)
            .expect("brief");
        let Outcome::Briefing { briefing } = exec.outcome else {
            panic!("expected Briefing, got {:?}", exec.outcome);
        };
        assert_eq!(briefing.uncoordinated.len(), 1);
        delivered_paths.extend(briefing.uncoordinated[0].paths.iter().cloned());
    }
    assert_eq!(delivered_paths, expected_paths);

    // Recording the bounded scan coverage via `ObserveScan` (as the coordinator
    // does) succeeds cleanly and rescans idempotently with zero new events.
    let observe_cov = Command::ObserveScan {
        workspace_id: "w1".into(),
        failure: None,
        coverage: Some(bounded_coverage.clone()),
    };
    let cov_exec = store
        .execute("scan-cov-1", &observe_cov, &observe_cov, 2)
        .expect("record bounded coverage");
    assert!(matches!(
        cov_exec.outcome,
        Outcome::ScanObserved { failed: false, .. }
    ));

    // Rescan of the unchanged tree succeeds cleanly with 0 observed facts,
    // writes 0 duplicate events, and advances `summary.observed_at_ms`.
    let events_before_rescan = event_count(&path);
    let rescan_observed = store
        .record_scan("w1", &changed, 3)
        .expect("rescan of unchanged state must succeed cleanly");
    assert_eq!(rescan_observed, 0);
    assert_eq!(
        event_count(&path),
        events_before_rescan,
        "rescan must not re-emit already-recorded changes"
    );
    let (_, rescan_summary) = read_git_snapshot(&path);
    assert_eq!(rescan_summary.observed_at_ms, 3);
    let cov_rescan = store
        .execute("scan-cov-2", &observe_cov, &observe_cov, 3)
        .expect("rescan coverage");
    assert!(matches!(
        cov_rescan.outcome,
        Outcome::ScanObserved { failed: false, .. }
    ));
    assert_eq!(event_count(&path), events_before_rescan);

    // Subsequent real delta after rescan records only the newly changed file.
    let mut next_files = changed.files.clone();
    let target_path = expected_paths.iter().next().expect("first path").clone();
    next_files.get_mut(&target_path).expect("target").digest = Some("c".repeat(64));
    let next_snapshot = make_snapshot(next_files, bounded_coverage);
    let followup_observed = store
        .record_scan("w1", &next_snapshot, 4)
        .expect("follow-up delta scan must succeed");
    assert_eq!(followup_observed, 1);

    // Hash chain verifies, both event-page cursors drain cleanly, and reopening
    // the store replays all split uncoordinated facts intact.
    let verdict = verify(&path).expect("verify");
    assert!(verdict.ok, "chain broken after split scan: {verdict:?}");
    let _ = s11_drain_event_pages(&mut store, 0);
    drop(store);

    let reopened = Store::open(&path).expect("reopen after split scan");
    let replayed_paths: BTreeSet<String> = reopened
        .state()
        .uncoordinated()
        .get("w1")
        .expect("replayed uncoordinated")
        .iter()
        .flat_map(|change| change.files.iter().map(|file| file.path.clone()))
        .collect();
    assert_eq!(replayed_paths, expected_paths);
}

/// Verifies legacy oversized rows (written by a pre-fix build) recovery path:
/// `Store::open` replays them intact, `events` / `chained_events` report the
/// transport page budget error at the oversized cursor without silently
/// dropping rows or breaking the chain, and `compact` past the retention cutoff
/// removes them into a verified snapshot with a legitimate `chain_gaps` entry
/// so paging and `verify` recover cleanly.
#[test]
fn s11_legacy_oversized_rows_open_report_budget_error_and_recover_via_compaction() {
    let scratch = Scratch::new("s11-legacy");
    let path = scratch.db("state.sqlite");
    let wall = Wall::at(START_WALL_MS);

    {
        let mut store = wall.open(&path);
        setup_workspace(&mut store);
        let reg_w2 = Command::WorkspaceRegister {
            workspace_id: "w2".into(),
            root: "/repo/w2".into(),
        };
        store
            .execute("reg-w2", &reg_w2, &reg_w2, 0)
            .expect("reg w2");
    }

    // Insert two properly chained legacy oversized rows directly via SQLite
    // (as a pre-fix store fixture), followed by a normal row:
    // 1. ~26.2 KiB event: exceeds `chained_events` (24,448 B) but fits unchained `events` (49,088 B).
    // 2. ~49.7 KiB event (historical 49 x 1,004 B counterexample): exceeds both.
    let legacy_chained_only = Event::AutoCheckEnabled {
        check: AutoCheck {
            workspace_id: "w2".into(),
            name: "legacy-chained-only".into(),
            argv: (0..26)
                .map(|i| format!("{i:04}-{}", "c".repeat(999)))
                .collect(),
            timeout_s: 60,
            on_interface_change: None,
        },
    };
    let legacy_both_oversized = Event::AutoCheckEnabled {
        check: AutoCheck {
            workspace_id: "w1".into(),
            name: "legacy-both-oversized".into(),
            argv: (0..49)
                .map(|i| format!("{i:04}-{}", "a".repeat(999)))
                .collect(),
            timeout_s: 60,
            on_interface_change: None,
        },
    };
    let chained_only_json = serde_json::to_string(&legacy_chained_only).expect("json");
    let both_oversized_json = serde_json::to_string(&legacy_both_oversized).expect("json");
    assert!(!event_fits_page(chained_only_json.len()));
    assert!(chained_only_json.len() + 64 <= PAGE_BUDGET_BYTES);
    assert!(!event_fits_page(both_oversized_json.len()));
    assert!(both_oversized_json.len() + 64 > PAGE_BUDGET_BYTES);

    let (chained_only_seq, both_oversized_seq) = {
        let conn = Connection::open(&path).expect("open sqlite");
        let mut head: String = conn
            .query_row(
                "SELECT digest FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("head digest");
        let recorded_at = i64::try_from(START_WALL_MS).expect("wall ms");

        head = link(&head, &chained_only_json);
        conn.execute(
            "INSERT INTO events(event_json, recorded_at_ms, digest) VALUES (?1, ?2, ?3)",
            rusqlite::params![chained_only_json, recorded_at, head],
        )
        .expect("insert chained-only legacy row");
        let seq1 = u64::try_from(conn.last_insert_rowid()).expect("seq1");

        head = link(&head, &both_oversized_json);
        conn.execute(
            "INSERT INTO events(event_json, recorded_at_ms, digest) VALUES (?1, ?2, ?3)",
            rusqlite::params![both_oversized_json, recorded_at, head],
        )
        .expect("insert both-oversized legacy row");
        let seq2 = u64::try_from(conn.last_insert_rowid()).expect("seq2");
        (seq1, seq2)
    };

    // Pre-open chain is valid.
    let pre_open_verdict = verify(&path).expect("verify pre-open");
    assert!(
        pre_open_verdict.ok,
        "pre-open verify failed: {pre_open_verdict:?}"
    );

    // 1. Opening the legacy store succeeds and replays both oversized events into state.
    let mut store = wall.open(&path);
    assert_eq!(
        store
            .state()
            .auto_checks()
            .get("w2")
            .map(|c| c.name.as_str()),
        Some("legacy-chained-only")
    );
    assert_eq!(
        store
            .state()
            .auto_checks()
            .get("w1")
            .map(|c| c.name.as_str()),
        Some("legacy-both-oversized")
    );

    // 2. Before compaction, event paging returns the transport-page-budget error
    //    at each oversized row rather than dropping rows or breaking the chain.
    let chained_err = store
        .chained_events(chained_only_seq - 1, 1)
        .expect_err("chained_events must fail at 26 KiB legacy row");
    assert!(
        chained_err
            .to_string()
            .contains("one event exceeds the transport page budget"),
        "unexpected error: {chained_err}"
    );
    let read_chained_only = Command::Events {
        after: chained_only_seq - 1,
        limit: 1,
    };
    let unchained_ok = store
        .execute("read-u-1", &read_chained_only, &read_chained_only, 10)
        .expect("unchained events fits 26 KiB row");
    assert!(matches!(
        unchained_ok.outcome,
        Outcome::Events { ref events } if events.len() == 1 && events[0].seq == chained_only_seq
    ));

    let read_both = Command::Events {
        after: both_oversized_seq - 1,
        limit: 1,
    };
    let unchained_err = store
        .execute("read-u-2", &read_both, &read_both, 11)
        .expect_err("unchained events must fail at 49.7 KiB legacy row");
    assert!(
        unchained_err
            .to_string()
            .contains("one event exceeds the transport page budget"),
        "unexpected error: {unchained_err}"
    );
    let chained_err_2 = store
        .chained_events(both_oversized_seq - 1, 1)
        .expect_err("chained_events must fail at 49.7 KiB legacy row");
    assert!(
        chained_err_2
            .to_string()
            .contains("one event exceeds the transport page budget"),
        "unexpected error: {chained_err_2}"
    );

    // 3. Once past the retention window (with no open items), compaction
    //    snapshots past the legacy rows, deletes them, records `chain_gaps`,
    //    preserves the verified chain head, and unblocks paging.
    wall.advance(10 * DAY_MS);
    let post_note = Command::Remember {
        workspace_id: "w1".into(),
        author: None,
        text: "after-retention-window".into(),
        paths: vec!["src/a.rs".into()],
        symbol: None,
        tags: Vec::new(),
    };
    assert!(matches!(
        store
            .execute("post-note", &post_note, &post_note, 100)
            .expect("post note")
            .outcome,
        Outcome::Remembered { .. }
    ));

    let verdict_before_compact = verify(&path).expect("verify before compact");
    assert!(verdict_before_compact.ok);

    let compacted = store.compact(7, true).expect("compact legacy store");
    let Outcome::Compaction { report } = compacted else {
        panic!("expected Compaction outcome, got {compacted:?}");
    };
    assert!(report.applied);
    assert!(
        report.events >= 2,
        "expected legacy rows deleted: {report:?}"
    );

    {
        let conn = Connection::open(&path).expect("open sqlite");
        let surviving: i64 = conn
            .query_row(
                "SELECT count(*) FROM events WHERE seq IN (?1, ?2)",
                rusqlite::params![
                    i64::try_from(chained_only_seq).expect("seq1"),
                    i64::try_from(both_oversized_seq).expect("seq2")
                ],
                |row| row.get(0),
            )
            .expect("count surviving legacy rows");
        assert_eq!(surviving, 0, "legacy oversized rows must be compacted away");
        let gap_count: i64 = conn
            .query_row("SELECT count(*) FROM chain_gaps", [], |row| row.get(0))
            .expect("count chain_gaps");
        assert!(
            gap_count >= 1,
            "compaction must record legitimate chain_gaps"
        );
    }

    let verdict_after_compact = verify(&path).expect("verify after compact");
    assert!(
        verdict_after_compact.ok,
        "verify failed after compacting legacy rows: {verdict_after_compact:?}"
    );
    assert_eq!(verdict_after_compact.unchained, 0);
    assert_eq!(verdict_after_compact.broken_at, None);
    assert_eq!(verdict_after_compact.head, verdict_before_compact.head);

    // Both `events` and `chained_events` now drain cleanly from seq 0 to head.
    let seqs = s11_drain_event_pages(&mut store, 0);
    assert!(!seqs.is_empty());
    assert!(!seqs.contains(&chained_only_seq));
    assert!(!seqs.contains(&both_oversized_seq));

    // Reopening from the snapshot preserves the exact state, including both
    // auto-checks from the compacted legacy rows.
    let expected_state = store.state().clone();
    drop(store);
    let (_, rebuilt_state) = state_at(&path, None).expect("state_at after compact");
    assert_eq!(rebuilt_state, expected_state);
    let reopened = wall.open(&path);
    assert_eq!(
        reopened
            .state()
            .auto_checks()
            .get("w2")
            .map(|c| c.name.as_str()),
        Some("legacy-chained-only")
    );
    assert_eq!(
        reopened
            .state()
            .auto_checks()
            .get("w1")
            .map(|c| c.name.as_str()),
        Some("legacy-both-oversized")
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
// S14: coordinator-generated request IDs never collide, even in the same ms.
// ---------------------------------------------------------------------------

/// Verifies S14 using the production coordinator ID helpers
/// (`internal_request_id`, `wake_step_request_id`, `coordinator_wire_id`):
/// same-millisecond multi-workspace scan outcomes, same-millisecond wake
/// `Started` + `Finished`, same-millisecond workspace register/remove/re-register
/// (`register-git`), and same-millisecond liveness/seen/wire IDs all produce
/// distinct, valid `request_id`s and commit without `request_id_conflict`.
#[test]
fn s14_coordinator_request_ids_never_collide_in_same_millisecond() {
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

    let now = 1_000_u64;
    let generation = store.state().generation();

    // 1. Same-millisecond multi-workspace scan outcomes.
    let id_w1 = internal_request_id("scan-outcome", generation, now);
    let id_w2 = internal_request_id("scan-outcome", generation, now);
    assert_ne!(id_w1, id_w2);
    assert!(validate_request_id(&id_w1).is_ok());
    assert!(validate_request_id(&id_w2).is_ok());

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
        matches!(second.outcome, Outcome::ScanObserved { .. }),
        "expected ScanObserved on same-ms second workspace, got {:?}",
        second.outcome
    );

    // 2. Same-millisecond wake IDs and wake `Started` + `Finished` steps.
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

    let wake_id = internal_request_id("wake", generation, now);
    let other_wake_id = internal_request_id("wake", generation, now);
    assert_ne!(wake_id, other_wake_id);
    assert!(validate_request_id(&wake_id).is_ok());

    let step_start_id = wake_step_request_id(&wake_id, now);
    let step_finish_id = wake_step_request_id(&wake_id, now);
    assert_ne!(step_start_id, step_finish_id);
    assert!(validate_request_id(&step_start_id).is_ok());
    assert!(validate_request_id(&step_finish_id).is_ok());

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
        .execute(&step_start_id, &started, &started, now)
        .expect("wake started");
    assert!(matches!(wake_start.outcome, Outcome::Wake { .. }));
    let wake_finish = store
        .execute(&step_finish_id, &finished, &finished, now)
        .expect("wake finished");
    assert!(
        matches!(wake_finish.outcome, Outcome::Wake { .. }),
        "expected Wake on same-ms finish step, got {:?}",
        wake_finish.outcome
    );

    // 3. Same-millisecond workspace register / remove / re-register (`register-git`).
    let reg_cycle = Command::WorkspaceRegister {
        workspace_id: "w-cycle".into(),
        root: "/repo/cycle-one".into(),
    };
    assert!(matches!(
        store
            .execute("reg-cycle-1", &reg_cycle, &reg_cycle, now)
            .expect("reg cycle 1")
            .outcome,
        Outcome::Workspace { .. }
    ));
    let git_id_1 = internal_request_id("register-git", generation, now);
    let obs_git_1 = Command::ObserveWorkspaceGit {
        workspace_id: "w-cycle".into(),
        repository_id: "repo-one".into(),
        branch_ref: Some("refs/heads/main".into()),
    };
    assert!(matches!(
        store
            .execute(&git_id_1, &obs_git_1, &obs_git_1, now)
            .expect("obs git 1")
            .outcome,
        Outcome::WorkspaceGit { .. }
    ));
    let rm_cycle = Command::WorkspaceRemove {
        workspace_id: "w-cycle".into(),
        apply: true,
    };
    assert!(matches!(
        store
            .execute("rm-cycle", &rm_cycle, &rm_cycle, now)
            .expect("rm cycle")
            .outcome,
        Outcome::WorkspaceRemoval { .. }
    ));
    let reg_cycle_2 = Command::WorkspaceRegister {
        workspace_id: "w-cycle".into(),
        root: "/repo/cycle-two".into(),
    };
    assert!(matches!(
        store
            .execute("reg-cycle-2", &reg_cycle_2, &reg_cycle_2, now)
            .expect("reg cycle 2")
            .outcome,
        Outcome::Workspace { .. }
    ));
    let git_id_2 = internal_request_id("register-git", generation, now);
    assert_ne!(git_id_1, git_id_2);
    let obs_git_2 = Command::ObserveWorkspaceGit {
        workspace_id: "w-cycle".into(),
        repository_id: "repo-two".into(),
        branch_ref: Some("refs/heads/other".into()),
    };
    let git_2_outcome = store
        .execute(&git_id_2, &obs_git_2, &obs_git_2, now)
        .expect("obs git 2")
        .outcome;
    assert!(
        matches!(git_2_outcome, Outcome::WorkspaceGit { .. }),
        "expected WorkspaceGit on same-ms re-register, got {git_2_outcome:?}"
    );
    assert_eq!(
        store.state().workspace_git()["w-cycle"].repository_id,
        "repo-two"
    );

    // 4. Same-millisecond liveness, seen, hosts, wake-interrupted, and wire IDs.
    let s1 = Command::SessionRegister {
        session_id: "alice".into(),
        workspace_id: "w1".into(),
        parent: None,
        headless: false,
    };
    assert!(matches!(
        store
            .execute("reg-alice", &s1, &s1, now)
            .expect("reg s1")
            .outcome,
        Outcome::Session { .. }
    ));
    let live_1 = internal_request_id("liveness", generation, now);
    let live_2 = internal_request_id("liveness", generation, now);
    assert_ne!(live_1, live_2);
    let process = ProcessIdentity {
        pid: 1234,
        start_token: "boot-1".into(),
    };
    let obs_live_1 = Command::ObserveSessionLiveness {
        session_id: "alice".into(),
        process: process.clone(),
        status: LivenessStatus::Alive,
    };
    let obs_live_2 = Command::ObserveSessionLiveness {
        session_id: "alice".into(),
        process,
        status: LivenessStatus::Exited,
    };
    assert!(matches!(
        store
            .execute(&live_1, &obs_live_1, &obs_live_1, now)
            .expect("live 1")
            .outcome,
        Outcome::SessionLiveness { .. }
    ));
    assert!(matches!(
        store
            .execute(&live_2, &obs_live_2, &obs_live_2, now)
            .expect("live 2")
            .outcome,
        Outcome::SessionLiveness { .. }
    ));

    let wire_a = coordinator_wire_id("interface", &["w1", "/repo/w1", "1", "a.rs"]);
    let wire_b = coordinator_wire_id("interface", &["w1", "/repo/w1", "1", "a.rs"]);
    assert_ne!(wire_a, wire_b);
    assert!(validate_request_id(&wire_a).is_ok());
    assert!(validate_request_id(&wire_b).is_ok());
}

#[derive(Debug, Clone)]
enum S14IdKind {
    ScanOutcome,
    Liveness,
    Seen,
    RegisterGit,
    Hosts,
    WakeInterrupted,
    WakeStep,
    WireInterface,
    WireAlert,
}

fn s14_id_kind() -> impl Strategy<Value = S14IdKind> {
    prop_oneof![
        Just(S14IdKind::ScanOutcome),
        Just(S14IdKind::Liveness),
        Just(S14IdKind::Seen),
        Just(S14IdKind::RegisterGit),
        Just(S14IdKind::Hosts),
        Just(S14IdKind::WakeInterrupted),
        Just(S14IdKind::WakeStep),
        Just(S14IdKind::WireInterface),
        Just(S14IdKind::WireAlert),
    ]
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

    /// S14 property: every coordinator-generated request/wake ID across all
    /// internal kinds, even at repeated `(generation, now_ms)` pairs, is valid
    /// under `validate_request_id` and pairwise distinct.
    #[test]
    fn s14_generated_coordinator_request_ids_are_unique_and_valid(
        steps in prop::collection::vec((s14_id_kind(), 1_u64..=3, 1_000_u64..=1_002), 1..64),
    ) {
        let mut seen = BTreeSet::new();
        for (kind, generation, now) in steps {
            let id = match kind {
                S14IdKind::ScanOutcome => internal_request_id("scan-outcome", generation, now),
                S14IdKind::Liveness => internal_request_id("liveness", generation, now),
                S14IdKind::Seen => internal_request_id("seen", generation, now),
                S14IdKind::RegisterGit => internal_request_id("register-git", generation, now),
                S14IdKind::Hosts => internal_request_id("hosts", generation, now),
                S14IdKind::WakeInterrupted => {
                    internal_request_id("wake-interrupted", generation, now)
                }
                S14IdKind::WakeStep => {
                    let wake_id = internal_request_id("wake", generation, now);
                    prop_assert!(
                        validate_request_id(&wake_id).is_ok(),
                        "invalid wake_id: {wake_id}"
                    );
                    prop_assert!(seen.insert(wake_id.clone()), "duplicate wake_id: {wake_id}");
                    wake_step_request_id(&wake_id, now)
                }
                S14IdKind::WireInterface => {
                    let g = generation.to_string();
                    coordinator_wire_id("interface", &["w1", "/repo/w1", "0", "src/a.rs", &g])
                }
                S14IdKind::WireAlert => {
                    let g = generation.to_string();
                    coordinator_wire_id("interface-alert", &["req-1", &g])
                }
            };
            prop_assert!(validate_request_id(&id).is_ok(), "invalid request_id: {id}");
            prop_assert!(seen.insert(id.clone()), "duplicate request_id: {id}");
        }
    }
}

// ---------------------------------------------------------------------------
// S13: single-writer daemon.lock and read-only store readers.
// ---------------------------------------------------------------------------

#[cfg(unix)]
struct ShortScratch {
    root: PathBuf,
}

#[cfg(unix)]
impl ShortScratch {
    fn new(label: &str) -> Self {
        use std::os::unix::fs::DirBuilderExt;
        // Short `/tmp` path so `daemon.sock` always fits within the 100-byte
        // Unix socket path limit on macOS.
        let root = PathBuf::from("/tmp").join(format!(
            "ls-{label}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("create short scratch dir");
        Self { root }
    }
}

#[cfg(unix)]
impl Drop for ShortScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
struct DaemonGuard {
    child: Option<std::process::Child>,
    log_path: PathBuf,
}

#[cfg(unix)]
impl DaemonGuard {
    fn start(root: &Path, state_dir: &Path) -> Self {
        use std::process::{Command as Process, Stdio};
        use std::time::{Duration, Instant};

        let log_path = root.join(format!(
            "daemon-{}.log",
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let log = fs::File::create(&log_path).expect("create daemon log");
        let child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env_remove("LANGSPAN_TEST_IDLE_EXIT_MS")
            .args(["daemon", "--state-dir"])
            .arg(state_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .expect("spawn daemon");
        let mut guard = Self {
            child: Some(child),
            log_path,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if client::call(state_dir, &Request::new("ready", Command::Status)).is_ok() {
                break;
            }
            if let Some(status) = guard
                .child
                .as_mut()
                .expect("child")
                .try_wait()
                .expect("try_wait")
            {
                let text = fs::read_to_string(&guard.log_path).unwrap_or_default();
                panic!("daemon exited before readiness: {status}: {text}");
            }
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        guard
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn wait_exit(&mut self, limit: std::time::Duration) -> (std::process::ExitStatus, String) {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + limit;
        let child = self.child.as_mut().expect("child");
        let status = loop {
            if let Some(status) = child.try_wait().expect("try_wait") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "daemon still running after {limit:?}: {}",
                fs::read_to_string(&self.log_path).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        self.child = None;
        let log = fs::read_to_string(&self.log_path).unwrap_or_default();
        (status, log)
    }
}

#[cfg(unix)]
impl Drop for DaemonGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

fn store_table_counts(path: &Path) -> (i64, i64, i64, i64) {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open read-only sqlite");
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count table")
    };
    (
        count("events"),
        count("receipts"),
        count("snapshots"),
        count("chain_gaps"),
    )
}

fn store_bytes_snapshot(db_path: &Path) -> BTreeMap<String, (usize, String)> {
    let Some(dir) = db_path.parent() else {
        return BTreeMap::new();
    };
    let Some(base) = db_path.file_name().and_then(|n| n.to_str()) else {
        return BTreeMap::new();
    };
    [base.to_owned(), format!("{base}-wal")]
        .into_iter()
        .filter_map(|name| {
            let bytes = fs::read(dir.join(&name)).ok()?;
            let digest = link("", &String::from_utf8_lossy(&bytes));
            Some((name, (bytes.len(), digest)))
        })
        .collect()
}

fn assert_read_only_connection_blocks_writes(path: &Path) -> Result<(), TestCaseError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
    for sql in [
        "INSERT INTO events(event_json) VALUES ('{\"type\":\"booted\",\"generation\":999}')",
        "UPDATE events SET event_json = '{}'",
        "DELETE FROM events",
        "CREATE TABLE s13_rogue (id INTEGER)",
    ] {
        let err = conn.execute(sql, []).expect_err("read-only must fail");
        prop_assert_eq!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::ReadOnly),
            "expected SQLITE_READONLY for {}, got {}",
            sql,
            err
        );
    }
    Ok(())
}

/// S13: while one coordinator holds `daemon.lock`, concurrent and repeated
/// second-daemon starts fail cleanly without replacing `daemon.lock` or
/// `daemon.sock` or mutating any store rows; stopping the owner lets the next
/// coordinator acquire the lock and advance the generation by one.
#[cfg(unix)]
#[test]
fn s13_single_writer_lock_blocks_concurrent_and_repeated_second_daemons() {
    use std::os::unix::fs::MetadataExt;
    use std::process::{Command as Process, Stdio};
    use std::sync::Barrier;

    let scratch = ShortScratch::new("s13-lock");
    let state_dir = scratch.root.join("state");
    let workspace = scratch.root.join("ws");
    fs::create_dir(&workspace).expect("create workspace");

    let mut primary = DaemonGuard::start(&scratch.root, &state_dir);

    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "w1".into(),
        root: workspace.to_str().expect("utf8").into(),
    };
    assert!(matches!(
        client::call(&state_dir, &Request::new("s13-ws", ws_cmd))
            .expect("register ws")
            .outcome,
        Outcome::Workspace { .. }
    ));
    let sess_cmd = Command::SessionRegister {
        session_id: "alice".into(),
        workspace_id: "w1".into(),
        parent: None,
        headless: false,
    };
    assert!(matches!(
        client::call(&state_dir, &Request::new("s13-alice", sess_cmd))
            .expect("register alice")
            .outcome,
        Outcome::Session { .. }
    ));
    let note_cmd = Command::Remember {
        workspace_id: "w1".into(),
        author: Some("alice".into()),
        text: "single writer note".into(),
        paths: vec!["src/a.rs".into()],
        symbol: None,
        tags: Vec::new(),
    };
    let note_reply = client::call(&state_dir, &Request::new("s13-note", note_cmd)).expect("note");
    assert!(matches!(note_reply.outcome, Outcome::Remembered { .. }));
    let gen_before = note_reply.generation;

    let lock_meta_before = fs::symlink_metadata(state_dir.join("daemon.lock")).expect("lock meta");
    let sock_meta_before = fs::symlink_metadata(state_dir.join("daemon.sock")).expect("sock meta");
    let db_path = state_dir.join("state.sqlite3");
    let boot_count = |path: &Path| -> i64 {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open read-only sqlite")
            .query_row(
                "SELECT count(*) FROM events WHERE json_extract(event_json, '$.type') = 'booted'",
                [],
                |row| row.get(0),
            )
            .expect("count booted events")
    };
    let boots_before = boot_count(&db_path);
    assert_eq!(boots_before, 1);

    // 4 concurrent second-daemon attempts.
    let contenders = 4;
    let barrier = Arc::new(Barrier::new(contenders));
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..contenders {
            let state_dir = state_dir.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(scope.spawn(move || {
                barrier.wait();
                Process::new(env!("CARGO_BIN_EXE_langspan"))
                    .env("LANGSPAN_AUTOSTART", "off")
                    .args(["daemon", "--state-dir"])
                    .arg(&state_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .expect("run second daemon")
            }));
        }
        for handle in handles {
            let output = handle.join().expect("join contender");
            assert!(
                !output.status.success(),
                "concurrent second daemon must fail"
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("another daemon"),
                "expected lock refusal, got: {stderr}"
            );
        }
    });

    // 2 repeated sequential second-daemon attempts.
    for _ in 0..2 {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(&state_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .expect("run repeated second daemon");
        assert!(!output.status.success(), "repeated second daemon must fail");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("another daemon"), "{stderr}");
    }

    // Lock, socket, and boot count remain untouched by all refused contenders.
    let lock_meta_after = fs::symlink_metadata(state_dir.join("daemon.lock")).expect("lock meta");
    let sock_meta_after = fs::symlink_metadata(state_dir.join("daemon.sock")).expect("sock meta");
    assert_eq!(
        (lock_meta_before.dev(), lock_meta_before.ino()),
        (lock_meta_after.dev(), lock_meta_after.ino()),
        "daemon.lock was replaced"
    );
    assert_eq!(
        (sock_meta_before.dev(), sock_meta_before.ino()),
        (sock_meta_after.dev(), sock_meta_after.ino()),
        "daemon.sock was replaced"
    );
    assert_eq!(
        boot_count(&db_path),
        boots_before,
        "a refused second daemon must never write a Booted event"
    );
    assert!(verify(&db_path).expect("verify after").ok);

    // Primary coordinator still serves on the same generation.
    let status = client::call(&state_dir, &Request::new("s13-status", Command::Status))
        .expect("primary still answers");
    assert_eq!(status.generation, gen_before);
    assert!(matches!(status.outcome, Outcome::Status { .. }));

    // Stopping primary releases daemon.lock so the next coordinator starts cleanly.
    primary.stop();
    let _replacement = DaemonGuard::start(&scratch.root, &state_dir);
    let after_restart = client::call(&state_dir, &Request::new("s13-after", Command::Status))
        .expect("replacement answers");
    assert_eq!(after_restart.generation, gen_before + 1);
    assert_eq!(boot_count(&db_path), boots_before + 1);
}

/// S13: against a live coordinator, exercising `ReportReader`, `rebuild::state_at`,
/// `chain::verify`, and `Command::Events` with `chained_events` (which reads
/// through `EventReader`) records no receipt and, once quiescent, writes zero
/// bytes or rows to the coordinator's SQLite store.
#[cfg(unix)]
#[test]
fn s13_live_coordinator_readers_and_chained_events_write_nothing() {
    let scratch = ShortScratch::new("s13-live-ro");
    let state_dir = scratch.root.join("state");
    let workspace = scratch.root.join("ws");
    fs::create_dir(&workspace).expect("create workspace");

    let mut daemon = DaemonGuard::start(&scratch.root, &state_dir);
    let ws_cmd = Command::WorkspaceRegister {
        workspace_id: "w1".into(),
        root: workspace.to_str().expect("utf8").into(),
    };
    client::call(&state_dir, &Request::new("ro-ws", ws_cmd)).expect("ws");
    let sess_cmd = Command::SessionRegister {
        session_id: "alice".into(),
        workspace_id: "w1".into(),
        parent: None,
        headless: false,
    };
    client::call(&state_dir, &Request::new("ro-alice", sess_cmd)).expect("session");
    let note_cmd = Command::Remember {
        workspace_id: "w1".into(),
        author: Some("alice".into()),
        text: "read-only observation".into(),
        paths: vec!["src/lib.rs".into()],
        symbol: None,
        tags: Vec::new(),
    };
    client::call(&state_dir, &Request::new("ro-note", note_cmd)).expect("note");

    let db_path = state_dir.join("state.sqlite3");

    // 1. Live coordinator reads: state_at, verify, ReportReader, and EventReader via chained_events.
    let (head, _) = state_at(&db_path, None).expect("state_at head");
    assert!(head >= 3);
    state_at(&db_path, Some(1)).expect("state_at 1");
    assert!(verify(&db_path).expect("verify").ok);
    let mut reporter = ReportReader::open(&db_path).expect("ReportReader::open");
    let report = reporter
        .report("w1", 0, u64::MAX / 2)
        .expect("ReportReader::report");
    assert!(matches!(report, Outcome::Report { .. }));
    drop(reporter);

    {
        use std::io::Write;
        let mut stream = std::os::unix::net::UnixStream::connect(state_dir.join("daemon.sock"))
            .expect("connect daemon.sock");
        let frame = serde_json::json!({
            "version": PROTOCOL_VERSION,
            "request_id": "ro-events",
            "capabilities": ["chained_events"],
            "command": {"op": "events", "after": 0, "limit": 100}
        });
        writeln!(stream, "{frame}").expect("write chained_events request");
        let reply_bytes = read_frame(stream).expect("read chained_events reply");
        let reply: serde_json::Value =
            serde_json::from_slice(&reply_bytes).expect("parse chained_events reply");
        let events = reply["outcome"]["events"].as_array().expect("events array");
        assert!(!events.is_empty());
        assert!(
            events
                .iter()
                .all(|e| e["digest"].as_str().is_some_and(|d| d.len() == 64)),
            "chained_events must attach 64-hex digest links from EventReader: {reply}"
        );
    }
    assert_eq!(
        receipt_count(&db_path, "ro-events"),
        0,
        "read-only Events must write no receipt"
    );

    // 2. Stop the coordinator (eliminating background scan/host writes) and verify
    //    every read-only reader leaves bytes, mtime, data_version, and rows identical.
    daemon.stop();
    let observer = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("observer conn");
    let data_version_before: i64 = observer
        .pragma_query_value(None, "data_version", |r| r.get(0))
        .expect("data_version");
    let counts_before = store_table_counts(&db_path);
    let bytes_before = store_bytes_snapshot(&db_path);
    let mtime_before = fs::metadata(&db_path)
        .expect("mtime")
        .modified()
        .expect("modified");

    state_at(&db_path, None).expect("state_at head (stopped)");
    state_at(&db_path, Some(1)).expect("state_at 1 (stopped)");
    assert!(verify(&db_path).expect("verify (stopped)").ok);
    let mut reporter = ReportReader::open(&db_path).expect("ReportReader (stopped)");
    assert!(matches!(
        reporter
            .report("w1", 0, u64::MAX / 2)
            .expect("report (stopped)"),
        Outcome::Report { .. }
    ));
    drop(reporter);

    let data_version_after: i64 = observer
        .pragma_query_value(None, "data_version", |r| r.get(0))
        .expect("data_version");
    assert_eq!(data_version_after, data_version_before);
    assert_eq!(store_table_counts(&db_path), counts_before);
    assert_eq!(
        store_bytes_snapshot(&db_path).get("state.sqlite3"),
        bytes_before.get("state.sqlite3")
    );
    assert_eq!(
        fs::metadata(&db_path)
            .expect("mtime")
            .modified()
            .expect("modified"),
        mtime_before
    );
    assert_read_only_connection_blocks_writes(&db_path).expect("read-only enforcement");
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

    /// S13 property: across generated histories (both while the writer holds
    /// the store open and after it closes), read-only readers (`state_at`,
    /// `verify`, `ReportReader`) write zero bytes or rows, leave `data_version`
    /// and file contents unchanged, and enforce `SQLITE_OPEN_READ_ONLY`.
    #[test]
    fn s13_read_only_readers_write_zero_rows_across_generated_histories(
        steps in prop::collection::vec(history_step(), 6..14),
    ) {
        let scratch = Scratch::new("s13-ro");
        let path = scratch.db("state.sqlite3");
        let mut harness = StoreHarness::new(path.clone());
        for step in &steps {
            harness.apply_step(step, true);
        }

        // Phase 1: writer is still open (active WAL).
        let observer = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("observer");
        let dv_open: i64 = observer
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .expect("data_version");
        let counts_open = store_table_counts(&path);
        let bytes_open = store_bytes_snapshot(&path);

        let (head, _) = state_at(&path, None).expect("state_at head (open)");
        let verdict = verify(&path).expect("verify (open)");
        prop_assert!(verdict.ok, "verify failed while open: {verdict:?}");
        let mut reporter = ReportReader::open(&path).expect("ReportReader (open)");
        let report = reporter
            .report("w1", 0, START_WALL_MS + 365 * DAY_MS)
            .expect("report (open)");
        prop_assert!(
            matches!(report, Outcome::Report { .. }),
            "expected Report while open, got {:?}",
            report
        );
        drop(reporter);

        let dv_open_after: i64 = observer
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .expect("data_version");
        prop_assert_eq!(dv_open_after, dv_open);
        prop_assert_eq!(store_table_counts(&path), counts_open);
        prop_assert_eq!(store_bytes_snapshot(&path), bytes_open);
        assert_read_only_connection_blocks_writes(&path)?;

        // Phase 2: writer closed (checkpointed store).
        drop(observer);
        drop(harness);

        let observer = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("observer closed");
        let dv_closed: i64 = observer
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .expect("data_version");
        let counts_closed = store_table_counts(&path);
        let bytes_closed = store_bytes_snapshot(&path);
        let mtime_closed = fs::metadata(&path).expect("mtime").modified().expect("modified");

        let (head_closed, _) = state_at(&path, None).expect("state_at head (closed)");
        prop_assert_eq!(head_closed, head);
        let verdict_closed = verify(&path).expect("verify (closed)");
        prop_assert!(verdict_closed.ok);
        let mut reporter = ReportReader::open(&path).expect("ReportReader (closed)");
        let report_closed = reporter
            .report("w1", 0, START_WALL_MS + 365 * DAY_MS)
            .expect("report (closed)");
        prop_assert!(
            matches!(report_closed, Outcome::Report { .. }),
            "expected Report while closed, got {:?}",
            report_closed
        );
        drop(reporter);

        let dv_closed_after: i64 = observer
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .expect("data_version");
        prop_assert_eq!(dv_closed_after, dv_closed);
        prop_assert_eq!(store_table_counts(&path), counts_closed);
        let bytes_closed_after = store_bytes_snapshot(&path);
        prop_assert_eq!(
            bytes_closed_after.get("state.sqlite3"),
            bytes_closed.get("state.sqlite3"),
            "closed store db bytes changed"
        );
        prop_assert!(
            bytes_closed_after
                .get("state.sqlite3-wal")
                .is_none_or(|(len, _)| *len == 0),
            "read-only reader wrote WAL frames: {bytes_closed_after:?}"
        );
        prop_assert_eq!(
            fs::metadata(&path).expect("mtime").modified().expect("modified"),
            mtime_closed,
            "closed store db mtime changed"
        );
        assert_read_only_connection_blocks_writes(&path)?;
    }
}

// ---------------------------------------------------------------------------
// S15: owner-only 0700 state dir, 0600 state files, no symlinks, exit on widen.
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn run_daemon_expect_refused(state_dir: &Path) -> String {
    use std::process::{Command as Process, Stdio};
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(state_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("run daemon");
    assert!(
        !output.status.success(),
        "daemon must refuse state dir {}",
        state_dir.display()
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// S15: verifies exhaustive `0o700..=0o777` state-directory masks, exact `0700`
/// / `0600` creation of every coordinator state file, refusal of widened and
/// executable (`0o700`) modes and symbolic links for state directory, lock,
/// store + WAL/SHM sidecars, graph + WAL/SHM sidecars, socket, config, tokens,
/// log, and read-only store openers.
#[cfg(unix)]
#[test]
fn s15_all_state_dir_and_file_permission_masks_and_symlinks_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = ShortScratch::new("s15-all");

    // 1. Exhaustive over all 64 group/other masks for state directory (0o700..=0o777).
    let mask_dir = scratch.root.join("mask-dir");
    autostart::prepare_state_dir(&mask_dir).expect("create 0700 state dir");
    for bits in 0_u32..=0o077 {
        let mode = 0o700 | bits;
        fs::set_permissions(&mask_dir, fs::Permissions::from_mode(mode)).expect("chmod dir");
        let res = autostart::prepare_state_dir(&mask_dir);
        if bits == 0 {
            assert!(res.is_ok(), "0700 state dir must be accepted");
        } else {
            assert!(
                res.is_err(),
                "prepare_state_dir must refuse state dir with mode {mode:04o}"
            );
        }
    }
    fs::set_permissions(&mask_dir, fs::Permissions::from_mode(0o700)).expect("restore 0700");

    // 2. Real coordinator refuses every single-bit and combined widened state-dir mode
    //    as well as a symlinked state directory pointing to a valid 0700 dir.
    for mode in [0o701_u32, 0o702, 0o704, 0o710, 0o720, 0o740, 0o755, 0o777] {
        fs::set_permissions(&mask_dir, fs::Permissions::from_mode(mode)).expect("chmod dir");
        let stderr = run_daemon_expect_refused(&mask_dir);
        assert!(
            stderr.contains("owner-only"),
            "expected owner-only refusal for mode {mode:04o}, got: {stderr}"
        );
    }
    fs::set_permissions(&mask_dir, fs::Permissions::from_mode(0o700)).expect("restore 0700");
    let link_dir = scratch.root.join("link-state");
    symlink(&mask_dir, &link_dir).expect("symlink state dir");
    run_daemon_expect_refused(&link_dir);
    assert!(autostart::prepare_state_dir(&link_dir).is_err());

    // 3. A live coordinator creates 0700 state dir and exact 0600 on every state file.
    let live_dir = scratch.root.join("live");
    let workspace = scratch.root.join("ws");
    fs::create_dir(&workspace).expect("ws dir");
    let mut daemon = DaemonGuard::start(&scratch.root, &live_dir);
    let reg = Command::WorkspaceRegister {
        workspace_id: "w1".into(),
        root: workspace.to_str().expect("utf8").into(),
    };
    assert!(matches!(
        client::call(&live_dir, &Request::new("s15-ws", reg))
            .expect("ws")
            .outcome,
        Outcome::Workspace { .. }
    ));
    assert_eq!(
        fs::symlink_metadata(&live_dir)
            .expect("live dir meta")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let mut seen_files = BTreeSet::new();
    for entry in fs::read_dir(&live_dir).expect("read live state dir") {
        let entry = entry.expect("entry");
        let meta = fs::symlink_metadata(entry.path()).expect("meta");
        assert!(!meta.file_type().is_symlink());
        assert_eq!(
            meta.permissions().mode() & 0o777,
            0o600,
            "state file {} must be 0600",
            entry.path().display()
        );
        seen_files.insert(entry.file_name().to_string_lossy().into_owned());
    }
    for required in [
        "daemon.lock",
        "daemon.sock",
        "state.sqlite3",
        "graph.sqlite3",
    ] {
        assert!(
            seen_files.contains(required),
            "expected {required} in live state dir: {seen_files:?}"
        );
    }

    // Client refuses daemon.sock widened to 0644 or 0700 or replaced with a symlink.
    let sock_path = live_dir.join("daemon.sock");
    for bad_mode in [0o644_u32, 0o700] {
        fs::set_permissions(&sock_path, fs::Permissions::from_mode(bad_mode)).expect("chmod sock");
        assert!(
            client::call(&live_dir, &Request::new("bad-sock", Command::Status)).is_err(),
            "client must refuse daemon.sock with mode {bad_mode:04o}"
        );
    }
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600)).expect("restore sock");
    assert!(client::call(&live_dir, &Request::new("good-sock", Command::Status)).is_ok());

    daemon.stop();

    // 4. Every coordinator state file refuses symlinks, widened modes (0644),
    //    and executable mode (0700), leaving no orphaned daemon.sock.
    let outside = scratch.root.join("outside.txt");
    fs::write(&outside, b"untouched").expect("write outside");
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).expect("chmod outside");

    for (idx, file_name) in [
        "daemon.lock",
        "config.json",
        "state.sqlite3",
        "state.sqlite3-wal",
        "state.sqlite3-shm",
        "graph.sqlite3",
        "graph.sqlite3-wal",
        "graph.sqlite3-shm",
    ]
    .iter()
    .enumerate()
    {
        // Symlink test.
        let dir = scratch.root.join(format!("sym-{idx}"));
        autostart::prepare_state_dir(&dir).expect("prepare dir");
        symlink(&outside, dir.join(file_name)).expect("symlink state file");
        run_daemon_expect_refused(&dir);
        assert_eq!(fs::read(&outside).expect("read outside"), b"untouched");
        assert!(
            !dir.join("daemon.sock").exists(),
            "refused startup for symlink {file_name} must not leave daemon.sock"
        );

        // Widened (0644) and executable (0700) mode tests.
        for bad_mode in [0o644_u32, 0o700] {
            let dir = scratch.root.join(format!("mode-{idx}-{bad_mode:o}"));
            autostart::prepare_state_dir(&dir).expect("prepare dir");
            let target = dir.join(file_name);
            let content: &[u8] = if *file_name == "config.json" {
                b"{}"
            } else {
                b""
            };
            fs::write(&target, content).expect("write target");
            fs::set_permissions(&target, fs::Permissions::from_mode(bad_mode)).expect("chmod");
            let stderr = run_daemon_expect_refused(&dir);
            assert!(
                stderr.contains("owner-only"),
                "expected owner-only refusal for {file_name} mode {bad_mode:04o}, got: {stderr}"
            );
            assert!(
                !dir.join("daemon.sock").exists(),
                "refused startup for {file_name} mode {bad_mode:04o} must not leave daemon.sock"
            );
        }
    }

    // Symlink at daemon.sock and daemon.bind is refused without touching target.
    for sock_name in ["daemon.sock", "daemon.bind"] {
        let dir = scratch.root.join(format!("sym-{sock_name}"));
        autostart::prepare_state_dir(&dir).expect("prepare dir");
        symlink(&outside, dir.join(sock_name)).expect("symlink socket");
        run_daemon_expect_refused(&dir);
        assert_eq!(fs::read(&outside).expect("read outside"), b"untouched");
        assert!(
            fs::symlink_metadata(dir.join(sock_name))
                .expect("link kept")
                .file_type()
                .is_symlink()
        );
    }

    // 5. Tokens file (`websocket-clients.json`) and daemon.log refuse symlinks, 0644, 0700.
    let tok_dir = scratch.root.join("tokens");
    autostart::prepare_state_dir(&tok_dir).expect("prepare tok dir");
    let tok_file = tok_dir.join("websocket-clients.json");
    symlink(&outside, &tok_file).expect("symlink tokens");
    assert!(issue_token(&tok_dir, "web").is_err());
    assert_eq!(fs::read(&outside).expect("outside"), b"untouched");
    fs::remove_file(&tok_file).expect("rm link");
    issue_token(&tok_dir, "web").expect("issue token");
    assert_eq!(
        fs::symlink_metadata(&tok_file)
            .expect("tok meta")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    for bad_mode in [0o644_u32, 0o700] {
        fs::set_permissions(&tok_file, fs::Permissions::from_mode(bad_mode)).expect("chmod tok");
        assert!(
            issue_token(&tok_dir, "web2").is_err(),
            "issue_token must refuse mode {bad_mode:04o}"
        );
    }

    let log_dir = scratch.root.join("logs");
    autostart::prepare_state_dir(&log_dir).expect("prepare log dir");
    let log_path = log_dir.join("daemon.log");
    symlink(&outside, &log_path).expect("symlink log");
    assert!(autostart::open_log(&log_dir).is_err());
    fs::remove_file(&log_path).expect("rm log link");
    fs::write(&log_path, b"").expect("write log");
    for bad_mode in [0o644_u32, 0o700] {
        fs::set_permissions(&log_path, fs::Permissions::from_mode(bad_mode)).expect("chmod log");
        assert!(
            autostart::open_log(&log_dir).is_err(),
            "open_log must refuse mode {bad_mode:04o}"
        );
    }

    // 6. Read-only store openers (`verify`, `state_at`, `ReportReader::open`) refuse symlinks.
    let real_db = live_dir.join("state.sqlite3");
    let sym_db = scratch.root.join("sym-state.sqlite3");
    symlink(&real_db, &sym_db).expect("symlink db");
    assert!(verify(&sym_db).is_err());
    assert!(state_at(&sym_db, None).is_err());
    assert!(ReportReader::open(&sym_db).is_err());
}

/// S15: a running coordinator exits with status 1 and logs `daemon_stopping`
/// when its state directory is opened to others (across distinct group/other
/// bits) or replaced with a symbolic link to the same directory.
#[cfg(unix)]
#[test]
fn s15_coordinator_exits_when_state_dir_opened_to_others_or_symlinked() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::Duration;

    let cases: [(&str, Option<u32>, &str); 4] = [
        ("other-exec", Some(0o701), "state_directory_not_private"),
        ("group-read", Some(0o740), "state_directory_not_private"),
        ("world-rx", Some(0o755), "state_directory_not_private"),
        ("symlink-replace", None, "state_directory_replaced"),
    ];

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (label, widened_mode, expected_reason) in cases {
            handles.push(scope.spawn(move || {
                let scratch = ShortScratch::new(&format!("s15-exit-{label}"));
                let state_dir = scratch.root.join("state");
                let mut daemon = DaemonGuard::start(&scratch.root, &state_dir);

                if let Some(mode) = widened_mode {
                    fs::set_permissions(&state_dir, fs::Permissions::from_mode(mode))
                        .expect("widen state dir");
                } else {
                    let moved = scratch.root.join("moved");
                    fs::rename(&state_dir, &moved).expect("rename state dir");
                    symlink(&moved, &state_dir).expect("replace with symlink");
                }

                let (status, log) = daemon.wait_exit(Duration::from_secs(10));
                assert!(
                    !status.success(),
                    "{label}: expected non-zero exit, got {status}: {log}"
                );
                let line = log
                    .lines()
                    .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                    .find(|v| v["event"] == "daemon_stopping")
                    .unwrap_or_else(|| panic!("{label}: missing daemon_stopping line in {log}"));
                assert_eq!(line["reason"], expected_reason, "{label}: {log}");
            }));
        }
        for handle in handles {
            handle.join().expect("join exit case");
        }
    });
}
