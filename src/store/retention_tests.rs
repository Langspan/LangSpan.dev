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

fn at_once(store: &mut Store) -> CompactionReport {
    let basis = store.compaction_basis(7).unwrap();
    let Ok(plan) = basis.plan(&store.connection).unwrap() else {
        panic!("the compaction was refused")
    };
    let created = (store.wall_ms)();
    let transaction = store.connection.transaction().unwrap();
    plan.write(&transaction, created).unwrap();
    plan.delete_events(&transaction, 0, plan.target).unwrap();
    let removed = format!("DELETE FROM receipts WHERE {RECEIPTS_REMOVED}");
    let before = [plan.receipts_before, plan.cutoff];
    transaction.execute(&removed, before).unwrap();
    transaction.commit().unwrap();
    plan.report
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
fn a_compaction_in_slices_leaves_what_one_transaction_leaves() {
    let log = Log::new("equal");
    log.fill("sliced");
    std::fs::copy(log.path("sliced"), log.path("whole")).unwrap();
    let copied = "SELECT CAST(max(seq) AS TEXT) FROM events";
    let copied: i64 = rows(&log.path("whole"), copied)[0].parse().unwrap();
    let (mut sliced, mut whole) = (log.open("sliced"), log.open("whole"));
    let report = at_once(&mut whole);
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

#[test]
fn a_compaction_under_way_refuses_a_second_one_and_ends_as_planned() {
    let log = Log::new("overtaken");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let basis = store.compaction_basis(12).unwrap();
    let Ok(plan) = basis.plan_beside(&path).unwrap() else {
        panic!("the compaction was refused")
    };
    let planned = plan.report(true);
    store.begin_compaction(plan).unwrap();
    assert!(store.compaction_step().unwrap().is_none());
    let under_way = kept(&path, i64::MAX);
    assert!(store.compact(7, true).is_err());
    assert_eq!(kept(&path, i64::MAX), under_way);
    let workspaces = store.state().workspaces().clone();
    assert_eq!(finish(&mut store).1, planned);
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("the compaction after it was refused")
    };
    assert!(report.applied && report.events > 0);
    assert!(super::super::chain::verify(&path).unwrap().ok);
    drop(store);
    assert_eq!(log.open("store").state().workspaces(), &workspaces);
}

#[test]
fn a_day_old_receipt_of_a_registration_goes_and_one_of_a_message_stays() {
    let log = Log::new("day-old");
    let mut store = log.open("store");
    let mut run = |id: &str, command: Command| {
        let done = store.execute(id, &command, &command, 1000).unwrap();
        assert!(!matches!(done.outcome, Outcome::Error { .. }), "{done:?}");
    };
    let register = |id: &str| Command::WorkspaceRegister {
        workspace_id: id.into(),
        root: format!("/{id}"),
    };
    run("old", register("w"));
    run("old-again", register("w"));
    let message = serde_json::json!({
        "op": "send_message", "workspace_id": "w", "from": null, "to": null, "text": "x", "paths": []
    });
    let session = serde_json::json!({
        "op": "session_register", "session_id": "s", "workspace_id": "w"
    });
    run("session", serde_json::from_value(session).unwrap());
    run("message", serde_json::from_value(message).unwrap());
    let brief = serde_json::json!({"op": "brief", "session_id": "s", "max_peers": 4,
        "deliver": true, "confirm_messages": true});
    run("offer", serde_json::from_value(brief).unwrap());
    let confirm = serde_json::json!({"op": "confirm_message_output", "session_id": "s",
        "brief_id": "offer", "message_ids": ["message"]});
    run("confirm", serde_json::from_value(confirm).unwrap());
    log.wall.fetch_add(DAY_MS + 1, Ordering::Relaxed);
    run("new", register("w-2"));
    let receipts = |path: &Path| rows(path, "SELECT request_id FROM receipts ORDER BY rowid");
    let path = log.path("store");
    let all = ["old", "old-again", "session", "message", "confirm", "new"];
    assert_eq!(receipts(&path), all);
    assert_eq!(begin(&mut store, &path).receipts, 4);
    finish(&mut store);
    assert_eq!(receipts(&path), ["message", "new"]);
}

#[test]
fn a_compaction_by_hand_commits_slice_after_slice() {
    let log = Log::new("by-hand");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let count = |table: &str| {
        rows(
            &path,
            &format!("SELECT CAST(count(*) AS TEXT) FROM {table}"),
        )
    };
    let (events, receipts) = (count("events"), count("receipts"));
    let refuse = "CREATE TRIGGER refuse BEFORE DELETE ON receipts
                  BEGIN SELECT RAISE(ABORT, 'refused'); END;";
    store.connection.execute_batch(refuse).unwrap();
    assert!(store.compact(7, true).is_err());
    assert_eq!(count("receipts"), receipts);
    assert_ne!(count("events"), events);
    assert!(super::super::chain::verify(&path).unwrap().ok);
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

#[test]
fn a_log_grown_during_a_long_read_is_cut_back_after_it() {
    let log = Log::new("wal");
    let path = log.path("store");
    let store = log.open("store");
    let size = || std::fs::metadata(log.path("store-wal")).unwrap().len() as i64;
    let write = |sql: &str| store.connection.execute_batch(sql).unwrap();
    let reader = read_only(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM events;")
        .unwrap();
    write("CREATE TABLE filler(b); INSERT INTO filler VALUES (zeroblob(70000000));");
    assert!(size() > super::super::LOG_BYTES, "{}", size());
    drop(reader);
    write("DELETE FROM filler;");
    write("DROP TABLE filler;");
    assert!(size() <= super::super::LOG_BYTES, "{}", size());
}

#[test]
fn a_resume_inside_the_deleted_range_is_not_followed() {
    let log = Log::new("resume");
    let path = log.path("store");
    log.fill("store");
    let mut store = log.open("store");
    let reader = super::super::EventReader::open(&path).unwrap();
    let head = store.compaction_basis(7).unwrap().head.unsigned_abs();
    assert_eq!(reader.kept().unwrap(), (1, head));
    begin(&mut store, &path);
    let followed = (store.compacted_seq + 1, head);
    assert_eq!(reader.kept().unwrap(), followed, "before the first slice");
    finish(&mut store);
    let marker = rows(&path, "SELECT CAST(min(seq) AS TEXT) FROM events")[0].clone();
    assert!(marker.parse::<u64>().unwrap() < followed.0);
    assert_eq!(reader.kept().unwrap(), followed);
}

#[test]
fn a_new_file_gives_its_free_pages_back_in_small_steps() {
    let log = Log::new("give-back");
    log.fill("store");
    let mut store = log.open("store");
    store.compact(7, true).unwrap();
    let pages = |store: &Store, pragma: &str| -> i64 {
        let read = store
            .connection
            .pragma_query_value(None, pragma, |row| row.get(0));
        read.unwrap()
    };
    let mut before = pages(&store, "page_count");
    let (first, mut steps) = (before, 0);
    while store.give_space_back().unwrap() {
        let now = pages(&store, "page_count");
        assert!(
            (1..=18).contains(&(before - now)),
            "{before} to {now} pages"
        );
        (before, steps) = (now, steps + 1);
    }
    assert!(
        steps > 3 && before < first * 2 / 3,
        "{first} to {before} pages"
    );
    assert!(first - before > (steps - 1) * 16, "{steps} steps");
    assert!(pages(&store, "freelist_count") * 5 <= before);
    assert!(super::super::chain::verify(&log.path("store")).unwrap().ok);
}

#[test]
fn an_older_file_keeps_its_size() {
    let log = Log::new("older");
    log.fill("store");
    let old = Connection::open(log.path("store")).unwrap();
    old.execute_batch("PRAGMA auto_vacuum = NONE; VACUUM;")
        .unwrap();
    drop(old);
    let mut store = log.open("store");
    store.compact(7, true).unwrap();
    assert!(!store.give_space_back().unwrap());
}

/// A store as a build before schema marker 5 left it: a snapshot that deleted
/// nothing, in which a session that ended has the newest 64 of 70 messages.
/// Returns the state it holds once this build has opened it.
fn updated(log: &Log) -> (Store, i64) {
    use serde_json::json;
    let run = |store: &mut Store, id: &str, command: serde_json::Value| {
        let command: Command = serde_json::from_value(command).unwrap();
        let done = store.execute(id, &command, &command, 1000).unwrap();
        assert!(!matches!(done.outcome, Outcome::Error { .. }), "{done:?}");
    };
    let mut store = log.open("store");
    run(
        &mut store,
        "w",
        json!({"op": "workspace_register", "workspace_id": "w", "root": "/w"}),
    );
    for id in ["alice", "bob"] {
        let register = json!({"op": "session_register", "session_id": id, "workspace_id": "w"});
        run(&mut store, id, register);
    }
    for n in 0..70 {
        let id = format!("m{n}");
        let message = json!({"op": "send_message", "workspace_id": "w", "from": "alice",
            "to": "bob", "text": id, "paths": []});
        run(&mut store, &id, message);
    }
    run(
        &mut store,
        "end",
        json!({"op": "session_end", "session_id": "bob"}),
    );
    log.wall.fetch_add(8 * DAY_MS, Ordering::Relaxed);
    let carol = json!({"op": "session_register", "session_id": "carol", "workspace_id": "w"});
    run(&mut store, "carol", carol);
    store.write_snapshot().unwrap();
    let base = "SELECT CAST(seq AS TEXT) FROM snapshots";
    let base = rows(&log.path("store"), base)[0].parse().unwrap();
    let dropped = "UPDATE snapshots SET state_json = json_set(state_json,
            '$.state.messages.w', json((SELECT json_group_array(json(value)) FROM
                (SELECT value FROM json_each(state_json, '$.state.messages.w') LIMIT 64))),
            '$.state.dropped_messages', json('{\"w\":[\"m0\"]}'));
         PRAGMA user_version = 4;";
    store.connection.execute_batch(dropped).unwrap();
    drop(store);
    (log.open("store"), base)
}

fn owed(store: &Store) -> usize {
    store.state().messages()["w"].len()
}

#[test]
fn after_an_update_a_compaction_waits_for_the_window_and_then_works_as_always() {
    let log = Log::new("update");
    let path = log.path("store");
    let (mut store, base) = updated(&log);
    assert_eq!(owed(&store), 64);
    for _ in 0..3 {
        log.wall.fetch_add(2 * DAY_MS, Ordering::Relaxed);
        store.write_snapshot().unwrap();
        store = log.open("store");
        let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
            panic!("refused")
        };
        assert_eq!((report.events, report.snapshot_seq), (0, None));
        let held = report.held_by.unwrap();
        let from = crate::time::clock::utc(START_MS + 15 * DAY_MS);
        let said = [format!("event {base}"), "the update".into(), from];
        assert!(said.iter().all(|part| held.contains(part)), "{held}");
    }
    log.wall.fetch_add(DAY_MS + 1, Ordering::Relaxed);
    let mut store = log.open("store");
    let Outcome::Compaction { report } = store.compact(7, true).unwrap() else {
        panic!("refused")
    };
    assert!(report.held_by.is_none() && report.events > 70, "{report:?}");
    let snapshots = "SELECT CAST(cutoff_ms > 0 AS TEXT) FROM snapshots WHERE seq <= ";
    let through = report.snapshot_seq.unwrap();
    assert_eq!(rows(&path, &format!("{snapshots}{through}")), ["1"]);
    assert_eq!(owed(&log.open("store")), 64);
    log.wall.fetch_add(8 * DAY_MS, Ordering::Relaxed);
    let next = log.open("store").compact(7, true).unwrap();
    assert!(matches!(next, Outcome::Compaction { report } if report.events > 0));
    assert!(super::super::chain::verify(&path).unwrap().ok);
}

#[test]
fn a_kill_during_the_first_start_after_an_update_loses_nothing() {
    use super::super::faults::{FaultPoint, Faults, Injected, StoreEnv};
    struct KilledAt(FaultPoint);
    impl Faults for KilledAt {
        fn at(&self, point: FaultPoint) -> Result<(), Injected> {
            if point == self.0 {
                return Err(Injected(point));
            }
            Ok(())
        }
    }
    let log = Log::new("killed");
    let (store, _) = updated(&log);
    let marked = |version: u32| format!("PRAGMA user_version = {version};");
    for point in [
        FaultPoint::AfterWal,
        FaultPoint::BetweenWriters,
        FaultPoint::BeforeBoot,
    ] {
        let older = "UPDATE snapshots SET cutoff_ms = 0;".to_owned() + &marked(4);
        store.connection.execute_batch(&older).unwrap();
        let env = StoreEnv {
            wall_ms: Box::new(|| START_MS),
            faults: &KilledAt(point),
            build_version: env!("CARGO_PKG_VERSION"),
        };
        let killed = Store::open_with(&log.path("store"), env).err().unwrap();
        assert!(killed.is::<Injected>(), "{killed}");
        let mut store = log.open("store");
        assert_eq!(owed(&store), 64, "{point:?}");
        let report = store.compact(7, false).unwrap();
        assert!(matches!(report, Outcome::Compaction { .. }), "{point:?}");
        let bases = "SELECT CAST(count(*) AS TEXT) FROM snapshots WHERE cutoff_ms < 0";
        assert_eq!(rows(&log.path("store"), bases), ["1"], "{point:?}");
    }
}
