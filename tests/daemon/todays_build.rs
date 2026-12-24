//! Hooks and MCP servers of version 0.70.0 keep running while the coordinator
//! is replaced. These are the frames they write, removed names included.

use super::*;
use serde_json::{Value, json};
use std::io::Write;

const REMOVED: [&str; 3] = ["composition_table", "semantic_status", "versioned_keys"];

/// One frame as that version writes it, and the answer's bytes read back.
fn ask(f: &Fixture, id: &str, command: Value) -> Value {
    let mut names = langspan::protocol::Capabilities::ALL.names();
    names.extend(REMOVED.map(str::to_owned));
    let frame = json!({"version": 10, "request_id": id, "command": command, "capabilities": names});
    let mut stream =
        std::os::unix::net::UnixStream::connect(f.state_dir().join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(stream, "{frame}").unwrap();
    serde_json::from_slice(&langspan::protocol::read_frame(stream).unwrap()).unwrap()
}

/// The admission of a write to `new.rs`, a file no session has yet.
fn write(session: &str) -> Value {
    json!({"op": "admit_tool", "session_id": session, "paths": ["new.rs"], "ttl_ms": 60_000,
        "exclusive_files": true, "base": [{"path": "new.rs", "state": {"type": "missing"}}],
        "operation": {"operation_id": format!("write-{session}"), "source": "claude-code",
            "tool": "Write", "input_digest": "3".repeat(64)}})
}

fn running() -> Fixture {
    let mut f = Fixture::new();
    f.start();
    f.setup();
    f
}

#[test]
fn a_hook_of_todays_build_is_admitted_and_refused_as_before() {
    let f = running();
    let first = ask(&f, "first", write("alice"));
    assert_eq!(first["outcome"]["type"], "admitted", "{first}");
    assert_eq!(first["lease_valid"], true, "{first}");
    let second = ask(&f, "second", write("bob"));
    assert_eq!(second["outcome"]["type"], "conflict", "{second}");
    assert_eq!(second["outcome"]["holders"][0]["session_id"], "alice");
    for (answer, id) in [(&first, "first"), (&second, "second")] {
        assert_eq!(answer["version"], 10);
        assert_eq!(answer["request_id"], id);
        let granted = answer["capabilities"].as_array().unwrap();
        assert!(REMOVED.iter().all(|name| !granted.contains(&json!(name))));
    }
}

#[test]
fn a_removed_request_is_an_error_todays_build_reads_and_loosens_nothing() {
    let f = running();
    let held = ask(&f, "held", write("alice"));
    assert_eq!(held["outcome"]["type"], "admitted", "{held}");
    let key = json!({"type": "file", "path": "new.rs"});
    let hash = "4".repeat(64);
    let mut keyed = write("bob");
    keyed["keys"] = json!([{"key": key, "kind": "body_edit", "observed_hash": hash}]);
    let report = json!({"op": "report_keys", "session_id": "bob",
        "keys": [{"key": key, "kind": "body_edit", "hash": hash}]});
    for (id, command) in [("keyed", keyed), ("report", report)] {
        let answer = ask(&f, id, command);
        assert_eq!(answer["version"], 10, "{answer}");
        assert_eq!(answer["request_id"], "", "{answer}");
        assert_eq!(answer["outcome"]["type"], "error", "{answer}");
        assert_eq!(answer["outcome"]["code"], "invalid_request", "{answer}");
    }
    let after = ask(&f, "after", write("bob"));
    assert_eq!(after["outcome"]["type"], "conflict", "{after}");
}
