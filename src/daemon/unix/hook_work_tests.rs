use super::*;
use crate::store::work::{Work, counted, take};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

fn work_of_hooks_over(files: usize, next_door: usize, read: usize) -> [Work; 2] {
    let name = format!("ls-hw-{}-{files}-{next_door}-{read}", std::process::id());
    let base = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("app")).unwrap();
    let root = fs::canonicalize(base.join("app")).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (events, names) = (base.join("state.sqlite3"), base.join("graph.sqlite3"));
    let mut store = Store::open(&events).unwrap();
    let mut scan = crate::graph::ScanView::default();
    let add = |scan: &mut crate::graph::ScanView, folder: &Path, path: String, text: String| {
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        fs::write(folder.join(&path), text).unwrap();
        scan.files.insert(path, digest);
    };
    for n in 0..files {
        let (path, next) = (format!("f{n}.rs"), n + 1);
        let helper = if n == 2 { "pub fn helper() {}\n" } else { "" };
        let text = format!(
            "pub fn fun{n}(n: u8) {{ fun{next}(); helper(); new(); }}\npub fn new() {{}}\n{helper}"
        );
        add(&mut scan, &root, path, text);
    }
    let until = Instant::now() + Duration::from_secs(60);
    let mut index = crate::graph::Index::open(&names).unwrap();
    index.update("app", &root, 0, &scan, until).unwrap();
    while index.unfinished() {
        index.update("app", &root, 0, &scan, until).unwrap();
    }
    let other = base.join("other");
    fs::create_dir(&other).unwrap();
    let mut scan = crate::graph::ScanView {
        common_dir: "other".into(),
        ..crate::graph::ScanView::default()
    };
    for n in 0..next_door {
        let text = format!("pub fn theirs() {{ fun1({n}); helper(); }}\n");
        add(&mut scan, &other, format!("o{n}.rs"), text);
    }
    index.update("other", &other, 0, &scan, until).unwrap();
    while index.unfinished() {
        index.update("other", &other, 0, &scan, until).unwrap();
    }
    crate::store::work::lengthen(&events, files * 20);
    let index = crate::graph::Index::open_reader(&names)
        .unwrap()
        .read_through(|connection| counted(connection, &names));
    let mut asked = 0;
    let mut ask = |command: Value| {
        asked += 1;
        let request = json!({"version": PROTOCOL_VERSION, "request_id": format!("r{asked}"), "command": command});
        let request = serde_json::from_value(request).unwrap();
        let reply = handle(&mut store, Some(&index), &base, request, Inputs::None);
        assert!(!matches!(reply.outcome, Outcome::Error { .. }), "{reply:?}");
        reply.outcome
    };
    ask(json!({"op": "workspace_register", "workspace_id": "app", "root": root}));
    let edit = |id: &str| json!({"operation_id": id, "source": "claude-code", "tool": "Edit", "input_digest": "0".repeat(64)});
    for (session, paths) in [("bob", &["f1.rs", "f98.rs"][..]), ("alice", &["f0.rs"])] {
        ask(json!({"op": "session_register", "session_id": session, "workspace_id": "app"}));
        ask(
            json!({"op": "observe_tool", "session_id": session, "operation": edit(session), "paths": paths, "result": "succeeded"}),
        );
    }
    let arity = |most: u32| json!({"min": most, "max": most, "receiver": false});
    for (path, name, before, after, most) in [
        ("f1.rs", "fun1", "pub fn fun1()", "pub fn fun1(n: u8)", 1),
        ("f98.rs", "new", "pub fn new(n: u8)", "pub fn new()", 0),
    ] {
        ask(
            json!({"op": "observe_interface", "workspace_id": "app", "path": path, "changes": [{
            "name": name, "kind": "function", "change": "signature_changed", "before": before,
            "after": after, "before_arity": arity(1 - most), "after_arity": arity(most)}]}),
        );
    }
    for first in (0..read).step_by(64) {
        let read = first..read.min(first + 64);
        let read =
            read.map(|n| json!({"path": format!("docs/{n}.md"), "state": {"type": "missing"}}));
        let read: Vec<_> = read.collect();
        ask(
            json!({"op": "observe_source", "session_id": "alice", "files": read, "origin": "read"}),
        );
    }
    take(&events);
    take(&names);
    let call = |name: &str, args: u32| json!({"path": "f0.rs", "line": 1, "name": name, "args": args, "member": false});
    let calls = [call("fun1", 0), call("new", 1)];
    let found = ask(json!({"op": "check_calls", "session_id": "alice", "calls": calls}));
    assert!(
        matches!(&found, Outcome::CallBreaks { breaks, .. } if breaks.len() == 2),
        "{found:?}"
    );
    let prompt = json!({"op": "graph_context", "workspace_id": "app", "names": ["new", "helper"], "limit": 1, "session_id": "alice"});
    let Outcome::GraphContext { matches, .. } = ask(prompt) else {
        panic!("no names")
    };
    let [helper] = &matches[..] else {
        panic!("{matches:?}")
    };
    assert_eq!((&*helper.name, helper.truncated), ("helper", true));
    let used_by = helper.definitions[0].dependents.iter().flatten();
    let used_by: Vec<&str> = used_by.map(|file| file.path.as_str()).collect();
    assert_eq!(
        used_by,
        ["f0.rs", "f1.rs", "f98.rs"],
        "the session's and its peer's"
    );
    for hook in [
        json!({"op": "admit_tool", "paths": ["f0.rs"], "called": ["fun1", "new"], "ttl_ms": 5000, "operation": edit("write")}),
        json!({"op": "observe_tool", "operation": edit("write"), "paths": ["f0.rs"], "result": "succeeded"}),
        json!({"op": "observe_source", "files": [{"path": "f0.rs", "state": {"type": "missing"}}], "origin": "read"}),
        json!({"op": "observe_tool_batch", "operation_ids": ["write"], "calls": 1}),
        json!({"op": "holders", "paths": ["f0.rs"]}),
        json!({"op": "session_prompt", "summary": "Rework f1"}),
        json!({"op": "graph_context", "workspace_id": "app", "names": ["fun1"], "limit": 1}),
        json!({"op": "brief", "max_peers": 8, "deliver": true}),
        json!({"op": "session_stop"}),
    ] {
        let mut hook = hook;
        hook["session_id"] = "alice".into();
        ask(hook);
    }
    assert!(!index.name_in_more_than("app", "theirs", 3).unwrap());
    let asked = [("theirs".to_owned(), "f0.rs".to_owned())].into();
    assert!(index.definitions_left("app", &asked).unwrap().is_empty());
    let work = [&events, &names].map(|store| {
        let work = take(store);
        work.reads_no_table_in_one_step(store);
        work
    });
    fs::remove_dir_all(base).unwrap();
    work
}

#[test]
fn hooks_do_the_same_work_in_a_repository_ten_times_larger() {
    let [events, names] = work_of_hooks_over(260, 10, 0);
    let [more_events, more_names] = work_of_hooks_over(2_600, 10, 0);
    assert!(names.steps.len() > 4, "{:?}", names.steps);
    assert_eq!(names.steps, more_names.steps);
    assert_eq!(events.steps, more_events.steps);
    let [_, beside_more] = work_of_hooks_over(260, 2_600, 0);
    assert_eq!(names.steps, beside_more.steps, "another project grew");
}

#[test]
fn hooks_do_the_same_work_for_a_session_that_read_ten_times_as_much() {
    let [events, names] = work_of_hooks_over(260, 10, 2_000);
    let [more_events, more_names] = work_of_hooks_over(260, 10, 20_000);
    assert_eq!(names.steps, more_names.steps);
    assert_eq!(events.steps, more_events.steps);
}
