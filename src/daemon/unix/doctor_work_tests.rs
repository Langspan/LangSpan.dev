use super::*;
use crate::store::work::Work;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

fn work_with_the_index_behind_over(events: usize) -> Work {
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
    crate::store::work::lengthen(&path, events);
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
    let found =
        crate::cli::doctor::findings(&state, Some(&root), &home, false, Duration::ZERO).unwrap();
    let work = crate::store::work::take(&path);
    work.reads_no_table_in_one_step(&path);
    fs::remove_dir_all(base).unwrap();
    for text in [
        "Coordinator reachable",
        "Workspace app: index holds",
        "Event log: source indexing is incomplete",
        "Store writers:",
    ] {
        assert!(found.iter().any(|(_, t)| t.starts_with(text)), "{found:#?}");
    }
    work
}

#[test]
fn doctor_does_the_same_work_beside_the_chain_check_over_a_log_ten_times_longer() {
    let short = work_with_the_index_behind_over(2_000);
    assert!(
        short
            .steps
            .contains_key("SELECT version FROM oldest_writer")
    );
    assert_eq!(short.steps, work_with_the_index_behind_over(20_000).steps);
}
