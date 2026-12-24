use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

const START_MS: u64 = 1_800_000_000_000;

struct Log {
    directory: std::path::PathBuf,
    wall: Arc<AtomicU64>,
}

impl Log {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("langspan-slices-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir(&directory).unwrap();
        Self {
            directory,
            wall: Arc::new(AtomicU64::new(START_MS)),
        }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.directory.join(name)
    }

    fn open(&self, name: &str) -> Store {
        let wall = self.wall.clone();
        Store::open_with_wall_clock(
            &self.path(name),
            Box::new(move || wall.load(Ordering::Relaxed)),
        )
        .unwrap()
    }

    /// Twenty days of registrations, enough for several slices, with a start
    /// every fifth day, whose marker a compaction may keep.
    fn fill(&self, name: &str) {
        for day in 0..20u64 {
            let mut store = self.open(name);
            for step in 0..40u64 {
                let id = format!("w-{day}-{step}");
                let command = Command::WorkspaceRegister {
                    workspace_id: id.as_str().into(),
                    root: format!("/{id}"),
                };
                let done = store.execute(&id, &command, &command, day * 1000 + step);
                assert!(!matches!(done.unwrap().outcome, Outcome::Error { .. }));
            }
            self.wall.fetch_add(DAY_MS, Ordering::Relaxed);
        }
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn rows(path: &Path, sql: &str) -> Vec<String> {
    let connection = read_only(path).unwrap();
    let mut statement = connection.prepare(sql).unwrap();
    let rows = statement.query_map([], |row| row.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// What is stored, with the events up to `through`: each start after a copy
/// stamps its own clock on the events it adds.
fn kept(path: &Path, through: i64) -> [Vec<String>; 4] {
    let events = format!(
        "SELECT seq || digest || event_json FROM events WHERE seq <= {through} ORDER BY seq"
    );
    [
        rows(path, &events),
        rows(path, "SELECT request_id FROM receipts ORDER BY request_id"),
        rows(
            path,
            "SELECT seq || '-' || cutoff_ms || state_json FROM snapshots ORDER BY seq",
        ),
        rows(
            path,
            "SELECT seq || from_digest || digest FROM chain_gaps ORDER BY seq",
        ),
    ]
}

fn begin(store: &mut Store, path: &Path) -> CompactionReport {
    let plan = store
        .compaction_basis(7)
        .unwrap()
        .plan_beside(path)
        .unwrap();
    let Ok(plan) = plan else {
        panic!("the compaction was refused")
    };
    let report = plan.report.clone();
    store.begin_compaction(plan).unwrap();
    report
}

fn finish(store: &mut Store) -> (usize, CompactionReport) {
    for slices in 1..10_000 {
        if let Some(report) = store.compaction_step().unwrap() {
            return (slices, report);
        }
    }
    panic!("the compaction never ended")
}

#[test]
fn a_compaction_in_slices_leaves_what_one_at_once_leaves() {
    let log = Log::new("equal");
    log.fill("sliced");
    std::fs::copy(log.path("sliced"), log.path("whole")).unwrap();
    let copied = "SELECT CAST(max(seq) AS TEXT) FROM events";
    let copied: i64 = rows(&log.path("whole"), copied)[0].parse().unwrap();
    let (mut sliced, mut whole) = (log.open("sliced"), log.open("whole"));
    let Outcome::Compaction { report } = whole.compact(7, true).unwrap() else {
        panic!("the compaction was refused")
    };
    assert!(report.events > 2 * SLICE_EVENTS as u64, "{report:?}");
    begin(&mut sliced, &log.path("sliced"));
    let (slices, in_slices) = finish(&mut sliced);
    assert!(slices > 3, "{slices} slices");
    assert_eq!(in_slices, report);
    let kept = |name| kept(&log.path(name), copied);
    assert_eq!(kept("sliced"), kept("whole"));
    assert!(super::super::chain::verify(&log.path("sliced")).unwrap().ok);
}

/// Requests answered between slices, and a coordinator stopped part way,
/// lose nothing: the log checks at every slice, a start gives the same
/// state, and the next compaction deletes the rest.
#[test]
fn a_compaction_stopped_part_way_is_whole_and_the_next_one_finishes_it() {
    let log = Log::new("stopped");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let planned = begin(&mut store, &path);
    for step in 0..2u64 {
        assert!(store.compaction_step().unwrap().is_none());
        let id = format!("between-{step}");
        let command = Command::WorkspaceRegister {
            workspace_id: id.as_str().into(),
            root: format!("/{id}"),
        };
        store
            .execute(&id, &command, &command, 90_000 + step)
            .unwrap();
        assert!(super::super::chain::verify(&path).unwrap().ok);
    }
    let workspaces = store.state().workspaces().clone();
    drop(store);
    let mut store = log.open("store");
    assert_eq!(store.state().workspaces(), &workspaces);
    let rest = begin(&mut store, &path);
    assert!(rest.events > 0 && rest.events < planned.events, "{rest:?}");
    finish(&mut store);
    assert!(super::super::chain::verify(&path).unwrap().ok);
    let [_, receipts, snapshots, _] = kept(&path, i64::MAX);
    assert_eq!(snapshots.len(), 1);
    assert!(receipts.contains(&"between-1".to_owned()));
    assert!(!receipts.contains(&"w-0-0".to_owned()));
    drop(store);
    assert_eq!(log.open("store").state().workspaces(), &workspaces);
}

/// A reader that comes part way through a compaction reads the events it will
/// leave, and those only, also where the clock once stood back, which puts
/// the snapshot after events that stay.
#[test]
fn a_reader_part_way_through_a_compaction_reads_what_it_leaves() {
    let log = Log::new("reader");
    let path = log.path("store");
    log.fill("store");
    let now = log.wall.swap(START_MS, Ordering::Relaxed);
    let mut store = log.open("store");
    let command = Command::WorkspaceRegister {
        workspace_id: "late".into(),
        root: "/late".into(),
    };
    store.execute("late", &command, &command, 90_000).unwrap();
    log.wall.store(now, Ordering::Relaxed);
    let read = || -> Vec<u64> {
        let connection = read_only(&path).unwrap();
        let (events, _, _) = Store::newest_events(&connection, 10_000).unwrap();
        let marker =
            |event: &Event| matches!(event, Event::Booted { .. } | Event::ClockAnchored { .. });
        let dated = events.into_iter().filter(|read| !marker(&read.event));
        dated.map(|read| read.seq).collect()
    };
    let before = read();
    begin(&mut store, &path);
    assert!(store.compaction_step().unwrap().is_none());
    let part_way = read();
    finish(&mut store);
    assert_eq!(part_way, read());
    assert!(part_way.len() > 200 && part_way.len() < before.len());
}

/// Events that a compaction has still to delete are not earlier events that
/// an answer leaves out.
#[test]
fn events_waiting_for_deletion_are_not_called_earlier_ones() {
    let log = Log::new("earlier");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let read = |limit: usize| {
        let connection = read_only(&path).unwrap();
        let (events, _, earlier) = Store::newest_events(&connection, limit).unwrap();
        (events.len(), earlier)
    };
    begin(&mut store, &path);
    let (left, earlier) = read(10_000);
    assert!(!earlier);
    assert_eq!(read(left - 1), (left - 1, true));
    finish(&mut store);
    assert!(!read(10_000).1);
}

/// A slice deletes nothing at or below the sequence where the last one ended.
#[test]
fn a_slice_deletes_only_after_the_one_before() {
    let log = Log::new("bound");
    log.fill("store");
    let mut store = log.open("store");
    let basis = store.compaction_basis(7).unwrap();
    let Ok(plan) = basis.plan_beside(&log.path("store")).unwrap() else {
        panic!("the compaction was refused")
    };
    let count = |transaction: &Transaction<'_>, through: i64| -> i64 {
        let through = params![through, plan.cutoff, plan.anchor];
        let sql = format!("SELECT count(*) FROM events WHERE {REMOVED}");
        let rows = transaction.query_row(&sql, through, |row| row.get(0));
        rows.unwrap()
    };
    let transaction = store.connection.transaction().unwrap();
    let after = 100;
    let (below, all) = (count(&transaction, after), count(&transaction, plan.target));
    assert!(0 < below && below < all);
    plan.delete_events(&transaction, after, plan.target)
        .unwrap();
    assert_eq!(count(&transaction, plan.target), below);
}

/// An owner's compaction that comes between two slices deletes more than they
/// would have; the slices still to come then find nothing left to do.
#[test]
fn a_compaction_overtaken_by_a_manual_one_leaves_what_that_one_leaves() {
    let log = Log::new("overtaken");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let basis = store.compaction_basis(12).unwrap();
    let Ok(plan) = basis.plan_beside(&path).unwrap() else {
        panic!("the compaction was refused")
    };
    store.begin_compaction(plan).unwrap();
    assert!(store.compaction_step().unwrap().is_none());
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("the manual compaction was refused")
    };
    assert!(report.applied && report.events > 0);
    let manual = kept(&path, i64::MAX);
    let workspaces = store.state().workspaces().clone();
    finish(&mut store);
    assert_eq!(kept(&path, i64::MAX), manual);
    assert!(super::super::chain::verify(&path).unwrap().ok);
    drop(store);
    assert_eq!(log.open("store").state().workspaces(), &workspaces);
}

#[test]
fn the_newest_events_kept_are_those_in_the_log() {
    for limit in [5, 150, 10_000] {
        let log = Log::new("newest");
        let path = log.path("store");
        log.fill("store");
        let mut store = log.open("store");
        let same = |store: &Store| {
            let (events, _, _) = Store::newest_events(&store.connection, limit).unwrap();
            let mut newest = store.newest.borrow_mut();
            assert_eq!(newest.read(&store.connection, limit).unwrap(), events);
        };
        same(&store);
        for id in 0..9 {
            let command = Command::WorkspaceRegister {
                workspace_id: format!("late-{id}"),
                root: format!("/late-{id}"),
            };
            store
                .execute(&format!("late-{id}"), &command, &command, 90_000)
                .unwrap();
            same(&store);
        }
        begin(&mut store, &path);
        same(&store);
        while store.compaction_step().unwrap().is_none() {
            same(&store);
        }
        same(&store);
        store.compact(1, true).unwrap();
        same(&store);
    }
}

/// A plan worked out before another compaction ran describes a log that is
/// no longer there.
#[test]
fn a_plan_older_than_another_compaction_is_refused() {
    let log = Log::new("stale");
    log.fill("store");
    let mut store = log.open("store");
    let basis = store.compaction_basis(7).unwrap();
    let Ok(plan) = basis.plan_beside(&log.path("store")).unwrap() else {
        panic!("the compaction was refused")
    };
    store.compact(7, true).unwrap();
    let before = kept(&log.path("store"), i64::MAX);
    assert!(store.begin_compaction(plan).is_err());
    assert!(store.compaction_step().unwrap().is_none());
    assert_eq!(kept(&log.path("store"), i64::MAX), before);
}

#[test]
fn receipts_this_build_cannot_read_are_counted_beside_the_coordinator() {
    let log = Log::new("receipts");
    log.fill("store");
    let store = log.open("store");
    assert_eq!(unreadable_receipts(&log.path("store")).unwrap(), 0);
    let damage = "UPDATE receipts SET outcome_json = '{broken' WHERE request_id LIKE 'w-3-%'";
    store.connection.execute(damage, []).unwrap();
    assert_eq!(unreadable_receipts(&log.path("store")).unwrap(), 40);
}
