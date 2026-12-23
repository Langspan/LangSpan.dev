use super::*;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

/// SQLite steps doctor and the coordinator answering it take while the index
/// is behind, over a log of `events`, with doctor's own chain check cut short.
fn steps_over(events: usize) -> u64 {
    let base = std::path::PathBuf::from(format!("/tmp/ls-dw-{}-{events}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (state, root) = (base.join("state"), base.join("app"));
    fs::create_dir_all(&state).unwrap();
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let path = state.join("state.sqlite3");
    let mut store = Store::open(&path).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "app".into(),
        root: root.to_str().unwrap().into(),
    };
    store.execute("app", &register, &register, 1).unwrap();
    let mut db = rusqlite::Connection::open(&path).unwrap();
    let tx = db.transaction().unwrap();
    let latest = "SELECT digest, event_json FROM events ORDER BY seq DESC LIMIT 1";
    let (mut head, event): (String, String) = tx
        .query_row(latest, [], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    for _ in 0..events {
        head = crate::store::chain::link(&head, &event);
        let row = "INSERT INTO events(event_json, digest) VALUES (?1, ?2)";
        tx.execute(row, [&event, &head]).unwrap();
    }
    tx.commit().unwrap();
    drop(db);
    let index = crate::graph::Index::open(&state.join("graph.sqlite3")).unwrap();
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let _ = crate::store::work::take(&path);
    let directory = state.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let Ok(frame) = protocol::read_frame(&stream) else {
                continue;
            };
            let request = serde_json::from_slice(&frame).unwrap();
            let reply = handle(&mut store, Some(&index), &directory, request, Inputs::None);
            let _ = writeln!(stream, "{}", serde_json::to_string(&reply).unwrap());
        }
    });
    let home = crate::install::user_install::detect::UserHome::new(Some(base.clone())).unwrap();
    let found = crate::cli::doctor::findings(&state, Some(&root), &home, Duration::ZERO).unwrap();
    let work = crate::store::work::take(&path);
    let db = rusqlite::Connection::open(&path).unwrap();
    for sql in &work.statements {
        assert!(!reads_a_table_in_one_step(&db, sql), "{sql}");
    }
    drop(db);
    fs::remove_dir_all(base).unwrap();
    for text in [
        "Coordinator reachable",
        "Workspace app: index holds",
        "Event log: source indexing is incomplete",
        "Store writers:",
    ] {
        assert!(found.iter().any(|(_, t)| t.starts_with(text)), "{found:#?}");
    }
    work.steps
}

fn reads_a_table_in_one_step(db: &rusqlite::Connection, sql: &str) -> bool {
    let mut program = db.prepare(&format!("EXPLAIN {sql}")).unwrap();
    let mut rows = program.raw_query();
    while let Some(row) = rows.next().unwrap() {
        if ["Count", "IntegrityCk"].contains(&row.get_ref(1).unwrap().as_str().unwrap()) {
            return true;
        }
    }
    false
}

#[test]
fn doctor_does_the_same_work_over_a_log_ten_times_longer() {
    let short = steps_over(2_000);
    assert!(short > 1_000, "{short} steps counted");
    assert_eq!(short, steps_over(20_000));
}
