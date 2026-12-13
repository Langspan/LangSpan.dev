use super::{Transcript, Value, json};

fn output(t: &Transcript, args: &[&str], expected: i32) -> String {
    let (code, stdout, stderr) = t.run(args);
    assert_eq!(code, Some(expected), "{args:?}: {stdout}{stderr}");
    format!("{stdout}{stderr}")
}

fn answer(t: &Transcript, args: &[&str]) -> Value {
    let args: Vec<_> = args.iter().copied().chain(["--json"]).collect();
    serde_json::from_str(&output(t, &args, 0)).unwrap()
}

fn setup() -> Transcript {
    let t = Transcript::new("wcp");
    output(
        &t,
        &[
            "workspace",
            "add",
            "w",
            t.work().to_str().unwrap(),
            "--request-id",
            "ws",
        ],
        0,
    );
    for id in ["claude-code.a", "codex.b"] {
        output(&t, &["session", "start", id, "w", "--request-id", id], 0);
    }
    t
}

#[test]
fn session_lists_and_shows_intent_and_live_leases() {
    let t = setup();
    let id = "claude-code.a";
    output(
        &t,
        &[
            "intent",
            "set",
            id,
            "src/lib.rs",
            "--summary",
            "editing",
            "--request-id",
            "intent",
        ],
        0,
    );
    let lease = answer(&t, &["admit", id, "src/lib.rs", "--request-id", "lease"]);
    let list = answer(&t, &["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let row = &rows[0];
    assert_eq!(
        row,
        &json!({"session_id": id, "workspace_id":"w", "harness":"claude-code", "generation":"current", "live_lease_count":1})
    );
    let show = answer(&t, &["session", "show", id]);
    assert_eq!(
        show["leases"][0]["lease_id"],
        lease["outcome"]["lease"]["lease_id"]
    );
    assert_eq!(show["leases"][0]["paths"], json!(["src/lib.rs"]));
    assert!(show["leases"][0]["expires_at_ms"].is_u64());
    assert_eq!(show["intent_summary"], "editing");
    assert!(output(&t, &["session", "show", "missing"], 1).contains("missing"));
}
