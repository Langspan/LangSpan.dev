//! The event log's hash chain (issue #91): every row written carries the
//! digest of the previous digest and its JSON, and `verify` names the first
//! row that does not. These tests use a real SQLite file and edit it
//! directly to stand in for tampering: persistence is what they verify.

use crate::support;

use langspan::store::Store;
use langspan::store::chain::{GENESIS, Verdict, link, verify};
use langspan_core::{Command, Outcome};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const DAY_MS: u64 = 86_400_000;

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = support::scratch_dir("langspan-chain");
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

fn open(path: &Path, wall: &Arc<AtomicU64>) -> Store {
    let wall = wall.clone();
    Store::open_with_wall_clock(path, Box::new(move || wall.load(Ordering::Relaxed))).unwrap()
}

/// A store with a workspace, a session and two boots: at least six events.
fn populated(path: &Path, wall: &Arc<AtomicU64>) {
    let mut store = open(path, wall);
    for (id, command) in [
        (
            "w",
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/test-workspace".into(),
            },
        ),
        (
            "s",
            Command::SessionRegister {
                session_id: "alice".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        ),
    ] {
        let outcome = store.execute(id, &command, &command, 0).unwrap().outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{id} failed");
    }
    drop(store);
    drop(open(path, wall));
}

fn rows(path: &Path) -> Vec<(i64, String, Option<String>)> {
    let connection = Connection::open(path).unwrap();
    let mut statement = connection
        .prepare("SELECT seq, event_json, digest FROM events ORDER BY seq")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn ok(path: &Path) -> Verdict {
    let verdict = verify(path).unwrap();
    assert!(verdict.ok, "{verdict:?}");
    verdict
}

#[test]
fn every_event_written_links_the_previous_digest_and_its_json() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    let rows = rows(&directory.store());
    assert!(rows.len() >= 6, "{rows:?}");
    let mut previous = GENESIS.to_string();
    for (seq, json, digest) in &rows {
        let expected = link(&previous, json);
        assert_eq!(digest.as_deref(), Some(expected.as_str()), "event {seq}");
        previous = expected;
    }
    let verdict = ok(&directory.store());
    assert_eq!(verdict.events, rows.len() as u64);
    assert_eq!(verdict.head, Some(previous.clone()));
    assert_eq!(
        verdict.text(),
        format!("ok: {} events, head {previous}", rows.len())
    );
}

#[test]
fn changing_one_byte_of_an_old_event_names_that_event() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    let (seq, json, _) = rows(&directory.store())[3].clone();
    let edited = json.replacen("work", "wark", 1);
    assert_ne!(edited, json);
    Connection::open(directory.store())
        .unwrap()
        .execute(
            "UPDATE events SET event_json = ?1 WHERE seq = ?2",
            rusqlite::params![edited, seq],
        )
        .unwrap();
    let verdict = verify(&directory.store()).unwrap();
    assert_eq!((verdict.ok, verdict.broken_at), (false, Some(seq as u64)));
    assert_eq!(verdict.events, 3, "the three events before it checked");
    assert_eq!(verdict.head, None);
}

#[test]
fn deleting_a_row_in_the_middle_names_the_next_event() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    let all = rows(&directory.store());
    let (gone, next) = (all[2].0, all[3].0);
    Connection::open(directory.store())
        .unwrap()
        .execute("DELETE FROM events WHERE seq = ?1", [gone])
        .unwrap();
    let verdict = verify(&directory.store()).unwrap();
    assert_eq!(verdict.broken_at, Some(next as u64));
}

/// A row without a digest is a break like a wrong one.
#[test]
fn a_row_without_a_digest_is_a_break() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    let seq = rows(&directory.store())[1].0;
    let connection = Connection::open(directory.store()).unwrap();
    let null = connection.execute("UPDATE events SET digest = NULL WHERE seq = ?1", [seq]);
    assert!(
        null.is_err(),
        "the store itself refuses an event without a digest"
    );
    connection
        .execute("UPDATE events SET digest = '' WHERE seq = ?1", [seq])
        .unwrap();
    assert_eq!(
        verify(&directory.store()).unwrap().broken_at,
        Some(seq as u64)
    );
}

/// Compaction deletes old rows; the chain of the rows it keeps, and of the
/// rows written after, still checks, across two compactions.
#[test]
fn the_chain_still_checks_after_compaction() {
    let directory = Directory::new();
    let wall = Arc::new(AtomicU64::new(1_700_000_000_000));
    populated(&directory.store(), &wall);
    for round in 1..=2u64 {
        wall.store(1_700_000_000_000 + round * 30 * DAY_MS, Ordering::Relaxed);
        let mut store = open(&directory.store(), &wall);
        let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
            panic!("expected a compaction report");
        };
        assert!(report.events > 0, "{report:?}");
        ok(&directory.store());
        drop(store);
        drop(open(&directory.store(), &wall));
        assert_eq!(
            ok(&directory.store()).events,
            event_count(&directory.store())
        );
    }
}

fn session(store: &mut Store, id: &str) {
    let command = Command::SessionRegister {
        session_id: id.into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };
    let outcome = store.execute(id, &command, &command, 0).unwrap().outcome;
    assert!(!matches!(outcome, Outcome::Error { .. }), "{id} failed");
}

/// Retention keeps a generation's markers and deletes the old work after
/// them: the gap that work leaves records the marker it followed, so
/// deleting that kept marker later breaks the chain at the next kept row
/// instead of the gap absorbing it.
#[test]
fn deleting_the_kept_row_before_a_compaction_gap_breaks_the_chain() {
    let directory = Directory::new();
    let start = 1_700_000_000_000;
    let wall = Arc::new(AtomicU64::new(start));
    populated(&directory.store(), &wall);
    let mut store = open(&directory.store(), &wall);
    session(&mut store, "old");
    wall.store(start + 30 * DAY_MS, Ordering::Relaxed);
    session(&mut store, "new");
    let before = rows(&directory.store());
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("expected a compaction report");
    };
    assert!(report.events > 0, "{report:?}");
    drop(store);
    ok(&directory.store());

    let kept = rows(&directory.store());
    let seqs: Vec<i64> = kept.iter().map(|(seq, _, _)| *seq).collect();
    let (marker, next) = seqs
        .windows(2)
        .find_map(|pair| {
            let deleted_between = before
                .iter()
                .any(|(seq, _, _)| (pair[0] + 1..pair[1]).contains(seq));
            deleted_between.then_some((pair[0], pair[1]))
        })
        .expect("a deleted run after a kept row");
    Connection::open(directory.store())
        .unwrap()
        .execute("DELETE FROM events WHERE seq = ?1", [marker])
        .unwrap();
    let verdict = verify(&directory.store()).unwrap();
    assert_eq!(verdict.broken_at, Some(next as u64), "{verdict:?}");
}

fn event_count(path: &Path) -> u64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM events", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap() as u64
}

#[test]
fn events_verify_and_replay_refuse_a_store_from_a_newer_version_by_its_version() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    Connection::open(directory.store())
        .unwrap()
        .execute_batch("PRAGMA user_version = 99")
        .unwrap();
    for words in [["events", "verify"].as_slice(), &["replay"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(words)
            .arg("--state-dir")
            .arg(&directory.0)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{words:?}: {output:?}");
        assert!(said.contains("schema version 99"), "{words:?}: {said}");
    }
}

/// The command a person runs, as a process: its exit code is the interface.
#[test]
fn events_verify_prints_the_verdict_and_exits_1_when_broken() {
    let directory = Directory::new();
    populated(&directory.store(), &Arc::new(AtomicU64::new(1)));
    let run = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["events", "verify", "--json", "--state-dir"])
            .arg(&directory.0)
            .output()
            .unwrap()
    };
    let output = run();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["head"].as_str().map(str::len), Some(64));

    Connection::open(directory.store())
        .unwrap()
        .execute(
            "UPDATE events SET event_json = event_json || ' ' WHERE seq = 1",
            [],
        )
        .unwrap();
    let output = run();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        (answer["ok"].clone(), answer["broken_at"].clone()),
        (false.into(), 1.into())
    );
}
