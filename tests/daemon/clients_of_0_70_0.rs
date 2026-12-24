use super::*;
use serde_json::{Value, json};
use std::io::Write;

const NAMES_ONLY_0_70_0_SENDS: [&str; 3] =
    ["composition_table", "semantic_status", "versioned_keys"];

fn ask_as_0_70_0(f: &Fixture, id: &str, command: Value) -> Value {
    let mut names = langspan::protocol::Capabilities::ALL.names();
    names.extend(NAMES_ONLY_0_70_0_SENDS.map(str::to_owned));
    let names = json!(names);
    let frame = format!(
        r#"{{"version":10,"request_id":"{id}","command":{command},"capabilities":{names}}}"#
    );
    let mut stream =
        std::os::unix::net::UnixStream::connect(f.state_dir().join("daemon.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(stream, "{frame}").unwrap();
    serde_json::from_slice(&langspan::protocol::read_frame(stream).unwrap()).unwrap()
}

fn write_of_a_new_file(session: &str) -> Value {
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
fn a_hook_that_outlives_the_update_is_admitted_and_refused_as_before() {
    let f = running();
    let first = ask_as_0_70_0(&f, "first", write_of_a_new_file("alice"));
    assert_eq!(first["outcome"]["type"], "admitted", "{first}");
    assert_eq!(first["lease_valid"], true, "{first}");
    let second = ask_as_0_70_0(&f, "second", write_of_a_new_file("bob"));
    assert_eq!(second["outcome"]["type"], "conflict", "{second}");
    assert_eq!(second["outcome"]["holders"][0]["session_id"], "alice");
    for (answer, id) in [(&first, "first"), (&second, "second")] {
        assert_eq!(answer["version"], 10);
        assert_eq!(answer["request_id"], id);
        let granted = answer["capabilities"].as_array().unwrap();
        assert!(
            NAMES_ONLY_0_70_0_SENDS
                .iter()
                .all(|name| !granted.contains(&json!(name)))
        );
    }
}

#[test]
fn a_removed_request_is_an_error_an_earlier_client_reads_and_loosens_nothing() {
    let f = running();
    let held = ask_as_0_70_0(&f, "held", write_of_a_new_file("alice"));
    assert_eq!(held["outcome"]["type"], "admitted", "{held}");
    let key = json!({"type": "file", "path": "new.rs"});
    let hash = "4".repeat(64);
    let mut keyed = write_of_a_new_file("bob");
    keyed["keys"] = json!([{"key": key, "kind": "body_edit", "observed_hash": hash}]);
    let report = json!({"op": "report_keys", "session_id": "bob",
        "keys": [{"key": key, "kind": "body_edit", "hash": hash}]});
    let watcher =
        json!({"op": "between_steps", "session_id": "bob", "stops": 3, "prompt_id": "p1"});
    for (id, command) in [("keyed", keyed), ("report", report), ("watcher", watcher)] {
        let answer = ask_as_0_70_0(&f, id, command);
        assert_eq!(answer["version"], 10, "{answer}");
        assert_eq!(answer["request_id"], "", "{answer}");
        assert_eq!(answer["outcome"]["type"], "error", "{answer}");
        assert_eq!(answer["outcome"]["code"], "invalid_request", "{answer}");
    }
    let after = ask_as_0_70_0(&f, "after", write_of_a_new_file("bob"));
    assert_eq!(after["outcome"]["type"], "conflict", "{after}");
}

#[test]
fn a_commit_check_that_outlives_the_update_learns_every_live_session() {
    let mut f = running();
    let end = json!({"op": "session_end", "session_id": "bob", "trail": {"uncommitted": ["a.rs"]}});
    let ended = ask_as_0_70_0(&f, "end", end);
    assert_eq!(ended["outcome"]["type"], "session_ended", "{ended}");
    for n in 0..20 {
        let id = format!("s{n}");
        let more = json!({"op": "session_register", "session_id": id, "workspace_id": "w"});
        ask_as_0_70_0(&f, &id, more);
    }
    f.stop();
    f.start();

    let answer = ask_as_0_70_0(&f, "read", json!({"op": "recap", "workspace_id": "w"}));
    let recap = &answer["outcome"]["recap"];
    let sessions = recap["sessions"].as_array().expect("sessions");
    let has = |id: &str| sessions.iter().any(|s| s["session_id"] == id);
    assert_eq!(
        (sessions.len(), has("alice"), has("bob")),
        (21, true, false)
    );
    let needed =
        "workspace_id root omitted_sessions interface_changes checks landings notes teammates";
    for field in needed.split(' ') {
        assert!(!recap[field].is_null(), "0.70.0 needs {field}");
    }
    for field in ["current", "ended", "editing", "recent"] {
        assert!(!sessions[0][field].is_null(), "0.70.0 needs {field}");
    }
}

#[test]
fn a_status_line_that_outlives_the_update_still_reads_the_summary() {
    let f = running();
    let answer = ask_as_0_70_0(&f, "read", json!({"op": "state_summary", "from_ms": 0}));
    for count in [
        "collisions_avoided_today",
        "shipped_today",
        "broken_builds_today",
    ] {
        assert_eq!(answer["outcome"]["summary"][count], 0, "{answer}");
    }
}
