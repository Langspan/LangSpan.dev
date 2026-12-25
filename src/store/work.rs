use rusqlite::{Connection, StatementStatus::VmStep, trace::TraceEvent, trace::TraceEventCodes};
use std::{collections::BTreeMap, path::Path, path::PathBuf, sync::Mutex};

#[derive(Default)]
pub(crate) struct Work {
    pub(crate) steps: BTreeMap<String, u64>,
}

impl Work {
    pub(crate) fn reads_no_table_in_one_step(&self, store: &Path) {
        let db = Connection::open(store).unwrap();
        for sql in self.steps.keys() {
            let mut program = db.prepare(&format!("EXPLAIN {sql}")).unwrap();
            let mut rows = program.raw_query();
            while let Some(row) = rows.next().unwrap() {
                let step = row.get_ref(1).unwrap().as_str().unwrap();
                assert!(!["Count", "IntegrityCk"].contains(&step), "{sql}");
            }
        }
    }
}

pub(crate) fn lengthen(store: &Path, events: usize) {
    let mut db = Connection::open(store).unwrap();
    let tx = db.transaction().unwrap();
    let latest = "SELECT digest, event_json FROM events ORDER BY seq DESC LIMIT 1";
    let (mut head, event): (String, String) = tx
        .query_row(latest, [], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    for _ in 0..events {
        head = super::chain::link(&head, &event);
        let row = "INSERT INTO events(event_json, digest) VALUES (?1, ?2)";
        tx.execute(row, [&event, &head]).unwrap();
    }
    tx.commit().unwrap();
}

static DONE: Mutex<BTreeMap<PathBuf, Work>> = Mutex::new(BTreeMap::new());

pub(crate) fn counted(mut connection: Connection, path: &Path) -> Connection {
    count(&mut connection, path);
    connection
}

pub(crate) fn count(connection: &mut Connection, path: &Path) {
    let store = path.to_owned();
    let over_all_uses = Mutex::new(BTreeMap::<String, u64>::new());
    let add = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event {
            let mut done = DONE.lock().unwrap();
            let work = done.entry(store.clone()).or_default();
            let sum = u64::try_from(statement.get_status(VmStep)).unwrap();
            let before = (over_all_uses.lock().unwrap()).insert(statement.sql().into_owned(), sum);
            *work.steps.entry(statement.sql().into_owned()).or_default() +=
                sum - before.filter(|before| *before <= sum).unwrap_or_default();
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(add))
        .unwrap();
}

pub(crate) fn take(store: &Path) -> Work {
    DONE.lock().unwrap().remove(store).unwrap_or_default()
}

fn work_to_open_after(events: usize) -> Work {
    let directory = std::env::temp_dir().join(format!("ls-open-{}-{events}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("state.sqlite3");
    drop(super::Store::open(&path).unwrap());
    lengthen(&path, events);
    let mut store = super::Store::open(&path).unwrap();
    store.snapshot_hook(Some(1));
    let register = langspan_core::Command::WorkspaceRegister {
        workspace_id: "app".into(),
        root: directory.to_str().unwrap().into(),
    };
    store.execute("app", &register, &register, 1).unwrap();
    drop(store);
    take(&path);
    drop(super::Store::open(&path).unwrap());
    let work = take(&path);
    work.reads_no_table_in_one_step(&path);
    std::fs::remove_dir_all(directory).unwrap();
    work
}

#[test]
fn opening_a_store_does_the_same_work_over_a_log_ten_times_longer() {
    let short = work_to_open_after(2_000);
    assert!(
        short
            .steps
            .keys()
            .any(|sql| sql.contains("FROM events WHERE seq > ?1"))
    );
    assert_eq!(short.steps, work_to_open_after(20_000).steps);
}
