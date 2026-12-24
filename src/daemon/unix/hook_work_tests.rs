use super::*;
use crate::store::work::{Work, counted, take};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

fn work_of_hooks_over(files: usize) -> [Work; 2] {
    let base = std::env::temp_dir().join(format!("ls-hw-{}-{files}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("app")).unwrap();
    let root = fs::canonicalize(base.join("app")).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (events, names) = (base.join("state.sqlite3"), base.join("graph.sqlite3"));
    let mut store = Store::open(&events).unwrap();
    let mut scan = crate::graph::ScanView::default();
    for n in 0..files {
        let (path, text) = (
            format!("f{n}.rs"),
            format!("pub fn fun{n}(n: u8) {{ fun{}(); }}\n", n + 1),
        );
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        fs::write(root.join(&path), text).unwrap();
        scan.files.insert(path, digest);
    }
    let until = Instant::now() + Duration::from_secs(60);
    let mut index = crate::graph::Index::open(&names).unwrap();
    index.update("app", &root, 0, &scan, until).unwrap();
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
    for (session, path) in [("bob", "f1.rs"), ("alice", "f0.rs")] {
        ask(json!({"op": "session_register", "session_id": session, "workspace_id": "app"}));
        ask(
            json!({"op": "observe_tool", "session_id": session, "operation": edit(session), "paths": [path], "result": "succeeded"}),
        );
    }
    let arity = |most: u32| json!({"min": most, "max": most, "receiver": false});
    ask(
        json!({"op": "observe_interface", "workspace_id": "app", "path": "f1.rs", "changes": [{
        "name": "fun1", "kind": "function", "change": "signature_changed", "before": "pub fn fun1()",
        "after": "pub fn fun1(n: u8)", "before_arity": arity(0), "after_arity": arity(1)}]}),
    );
    take(&events);
    take(&names);
    let calls = json!([{"path": "f0.rs", "line": 1, "name": "fun1", "args": 0, "member": false}]);
    let found = ask(json!({"op": "check_calls", "session_id": "alice", "calls": calls}));
    assert!(
        matches!(&found, Outcome::CallBreaks { breaks, .. } if breaks.len() == 1),
        "{found:?}"
    );
    for hook in [
        json!({"op": "admit_tool", "paths": ["f0.rs"], "called": ["fun1"], "ttl_ms": 5000, "operation": edit("write")}),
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
    let [events, names] = work_of_hooks_over(100);
    let [more_events, more_names] = work_of_hooks_over(1_000);
    assert!(names.steps.len() > 4, "{:?}", names.steps);
    assert_eq!(names.steps, more_names.steps);
    assert_eq!(events.steps, more_events.steps);
}
