//! The event log's hash chain (issue #91): every row written carries the
//! digest of the previous digest and its JSON, and `verify` names the first
//! row that does not. These tests use a real SQLite file and edit it
//! directly to stand in for tampering: persistence is what they verify.

mod support;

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

/// Chain every row of the store at `path` that waits, as the coordinator
/// does: a batch each time it maintains the store between requests.
fn chain_rest(store: &mut Store, path: &Path) {
    for _ in 0..100 {
        if verify(path).unwrap().unchained == 0 {
            return;
        }
        store.maintain(1).unwrap();
    }
    panic!("rows still wait after 100 batches");
}

fn chain_all(path: &Path, wall: &Arc<AtomicU64>) {
    chain_rest(&mut open(path, wall), path);
}

/// A row an earlier build wrote has no digest. After the newest chained row
/// it waits to be chained, which `verify` says, and the coordinator chains
/// it; before a chained row it stays a break, and a start does not hide it.
#[test]
fn rows_without_a_digest_are_chained_at_the_end_and_reported_in_the_middle() {
    let directory = Directory::new();
    let wall = Arc::new(AtomicU64::new(1));
    populated(&directory.store(), &wall);
    let head = ok(&directory.store()).head;
    let connection = Connection::open(directory.store()).unwrap();
    connection
        .execute(
            "INSERT INTO events(event_json) VALUES ('{\"type\":\"booted\",\"generation\":9}')",
            [],
        )
        .unwrap();
    let waiting = ok(&directory.store());
    assert_eq!(
        (waiting.head.clone(), waiting.unchained),
        (head, 1),
        "{waiting:?}"
    );
    assert!(
        waiting
            .text()
            .ends_with("; 1 newer events are not chained yet (the coordinator chains them in the background; verify again once it has run)"),
        "{}",
        waiting.text()
    );
    chain_all(&directory.store(), &wall);
    assert_eq!(ok(&directory.store()).unchained, 0);

    let middle = rows(&directory.store())[1].0;
    connection
        .execute("UPDATE events SET digest = NULL WHERE seq = ?1", [middle])
        .unwrap();
    chain_all(&directory.store(), &wall);
    assert_eq!(
        verify(&directory.store()).unwrap().broken_at,
        Some(middle as u64)
    );
}

fn unchained_log(path: &Path, wall: &Arc<AtomicU64>) {
    populated(path, wall);
    let mut store = open(path, wall);
    for n in 0..1_100 {
        session(&mut store, &format!("s{n}"));
    }
    drop(store);
    Connection::open(path)
        .unwrap()
        .execute("UPDATE events SET digest = NULL", [])
        .unwrap();
}

fn unchained_rows(path: &Path) -> usize {
    rows(path).iter().filter(|row| row.2.is_none()).count()
}

/// Issue #700: opening a store from before the chain reads only its newest
/// row and chains nothing, so the coordinator listens at once however long
/// the log is. Each step chains one batch of 512 rows in its own
/// transaction; rows written meanwhile wait after the old ones; a restart
/// part way resumes after the last batch; the whole log then checks, and
/// the schema marker is still 4, so a build that reads marker 4 still
/// opens the store (ADR 0038). A real file, because what is verified is
/// what each step leaves on disk.
#[test]
fn an_upgrade_chains_old_events_a_batch_at_a_time_after_the_store_opens() {
    let directory = Directory::new();
    let wall = Arc::new(AtomicU64::new(1));
    unchained_log(&directory.store(), &wall);
    let mut store = open(&directory.store(), &wall);
    let count = event_count(&directory.store());
    assert!(count > 1_100, "{count}");
    assert_eq!(unchained_rows(&directory.store()) as u64, count);
    let waiting = ok(&directory.store());
    assert_eq!((waiting.events, waiting.unchained), (0, count));

    session(&mut store, "while-chaining");
    let count = event_count(&directory.store());
    assert_eq!(unchained_rows(&directory.store()) as u64, count);
    for _ in 0..10 {
        store.maintain(1).unwrap();
        if (unchained_rows(&directory.store()) as u64) < count {
            break;
        }
    }
    assert_eq!(
        unchained_rows(&directory.store()) as u64,
        count - 512,
        "one batch"
    );
    drop(store);

    let mut store = open(&directory.store(), &wall);
    assert_eq!(
        unchained_rows(&directory.store()) as u64,
        count - 512 + 3,
        "the new boot waits too"
    );
    chain_rest(&mut store, &directory.store());
    session(&mut store, "after");
    drop(store);
    let verdict = ok(&directory.store());
    assert_eq!(
        (verdict.events, verdict.unchained),
        (event_count(&directory.store()), 0)
    );
    let version: i64 = Connection::open(directory.store())
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 4);
}

/// A compaction records the digest of each run it deletes, so one asked for
/// while old rows wait chains them first. Otherwise a run from the chained
/// rows into the waiting ones would leave no gap, and the rows it keeps
/// would not check.
#[test]
fn a_compaction_while_rows_wait_chains_them_first() {
    let directory = Directory::new();
    let start = 1_700_000_000_000;
    let wall = Arc::new(AtomicU64::new(start));
    unchained_log(&directory.store(), &wall);
    wall.store(start + 30 * DAY_MS, Ordering::Relaxed);
    let mut store = open(&directory.store(), &wall);
    session(&mut store, "new");
    let total = event_count(&directory.store());
    for _ in 0..10 {
        store.maintain(start + 30 * DAY_MS).unwrap();
        if (unchained_rows(&directory.store()) as u64) < total {
            break;
        }
    }
    assert!(
        unchained_rows(&directory.store()) > 512,
        "one batch of three"
    );
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("expected a compaction report");
    };
    assert!(report.events > 512, "{report:?}");
    chain_rest(&mut store, &directory.store());
    drop(store);
    let verdict = ok(&directory.store());
    assert_eq!(
        (verdict.events, verdict.unchained),
        (event_count(&directory.store()), 0)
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

/// The first release whose stores are written hash-chained.
const FIRST_CHAINED: (u64, u64, u64) = (0, 12, 0);
const MIN_OPEN_RELEASE: (u64, u64, u64) = (0, 53, 0);

/// A golden store's release, from its directory name `store-X.Y.Z`.
fn release_of(fixture: &Path) -> (u64, u64, u64) {
    let name = fixture
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let parts: Vec<u64> = name
        .strip_prefix("store-")
        .unwrap()
        .split('.')
        .map(|part| part.parse().unwrap())
        .collect();
    (parts[0], parts[1], parts[2])
}

/// Every golden store (`tests/fixtures/store-<release>/`): `verify` refuses
/// one from before the chain and accepts one from a chained release, without
/// writing either, and once this build opens it, every old event and the new
/// boot check are chained.
#[test]
fn every_golden_store_is_chained_when_this_build_opens_it() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut stores = Vec::new();
    for release in fs::read_dir(&fixtures).unwrap() {
        let release = release.unwrap().path();
        if release.is_dir() {
            for file in fs::read_dir(&release).unwrap() {
                let file = file.unwrap().path();
                if file.extension().is_some_and(|e| e == "sqlite3") {
                    stores.push(file);
                }
            }
        }
    }
    assert!(
        stores.len() >= 20,
        "the golden stores are missing: {stores:?}"
    );
    for fixture in stores {
        let directory = Directory::new();
        fs::copy(&fixture, directory.store()).unwrap();
        let before = event_count(&directory.store());
        if release_of(&fixture) >= FIRST_CHAINED {
            let verdict = ok(&directory.store());
            assert_eq!(verdict.events, before, "{}", fixture.display());
        } else {
            let error = verify(&directory.store()).unwrap_err().to_string();
            assert!(
                error.contains("this store's events carry no digests"),
                "{}: {error}",
                fixture.display()
            );
        }
        assert_eq!(
            fs::read(&fixture).unwrap(),
            fs::read(directory.store()).unwrap(),
            "{}: verify wrote to the store",
            fixture.display()
        );
        if release_of(&fixture) >= MIN_OPEN_RELEASE {
            chain_rest(
                &mut Store::open(&directory.store()).unwrap(),
                &directory.store(),
            );
            let verdict = ok(&directory.store());
            assert_eq!(verdict.events, before + 3, "{}", fixture.display());
        } else {
            let error = Store::open(&directory.store())
                .err()
                .unwrap_or_else(|| panic!("{}: expected pre-0.53 refusal", fixture.display()))
                .to_string();
            assert!(
                error.contains("LangSpan >= 0.53.0"),
                "{}: {error}",
                fixture.display()
            );
            assert_eq!(
                fs::read(&fixture).unwrap(),
                fs::read(directory.store()).unwrap(),
                "{}: refused open wrote to the store",
                fixture.display()
            );
        }
    }
}

fn event_count(path: &Path) -> u64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM events", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap() as u64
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
    assert_eq!(answer["unchained"], 0);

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
