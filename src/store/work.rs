use rusqlite::{Connection, StatementStatus::VmStep, trace::TraceEvent, trace::TraceEventCodes};
use std::{collections::BTreeMap, collections::BTreeSet, path::Path, path::PathBuf, sync::Mutex};

#[derive(Default)]
pub(crate) struct Work {
    pub(crate) steps: u64,
    pub(crate) statements: BTreeSet<String>,
}

static DONE: Mutex<BTreeMap<PathBuf, Work>> = Mutex::new(BTreeMap::new());

pub(super) fn counted(mut connection: Connection, path: &Path) -> Connection {
    count(&mut connection, path);
    connection
}

pub(super) fn count(connection: &mut Connection, path: &Path) {
    let store = path.to_owned();
    let add = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event {
            let mut done = DONE.lock().unwrap();
            let work = done.entry(store.clone()).or_default();
            work.steps += u64::try_from(statement.get_status(VmStep)).unwrap();
            work.statements.insert(statement.sql().into_owned());
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(add))
        .unwrap();
}

pub(crate) fn take(store: &Path) -> Work {
    DONE.lock().unwrap().remove(store).unwrap_or_default()
}
