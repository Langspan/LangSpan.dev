//! What the suite compares, and what the reference host answers, without a
//! process: both are functions of the lines they are given.

use super::{Answer, MAX_VECTOR_BYTES, Step, adapter, differs, read_vector};
use serde_json::{Value, json};

fn step(reply: Value, log: Value) -> Step {
    serde_json::from_value(json!({
        "now_ms": 1000,
        "request": {"version": 10, "request_id": "r-1", "command": {"op": "admit"}},
        "reply": reply,
        "log": log,
    }))
    .unwrap()
}

fn answer(outcome: Value, lease_valid: Value, log: Value) -> Answer {
    serde_json::from_value(json!({
        "response": {
            "version": 10,
            "request_id": "r-1",
            "replayed": false,
            "generation": 1,
            "lease_valid": lease_valid,
            "outcome": outcome,
        },
        "log": log,
    }))
    .unwrap()
}

fn lease(expires_at_ms: u64) -> Value {
    json!({"type": "admitted", "lease": {"lease_id": "r-1", "generation": 1, "status": "active", "expires_at_ms": expires_at_ms}})
}

fn entry() -> Value {
    json!([{"seq": 2, "event": {"type": "lease_granted"}}])
}

#[test]
fn an_answer_that_matches_its_step_does_not_differ() {
    let difference = differs(
        &step(lease(31_000), entry()),
        &answer(lease(31_000), json!(true), entry()),
        1,
        false,
    );
    assert_eq!(difference, None);
}

#[test]
fn each_part_of_an_answer_is_compared() {
    let want = step(lease(31_000), entry());
    let cases = [
        ("the outcome", answer(lease(31_001), json!(true), entry())),
        ("lease_valid", answer(lease(31_000), json!(false), entry())),
        ("lease_valid", answer(lease(31_000), Value::Null, entry())),
        (
            "the entries appended to the log",
            answer(lease(31_000), json!(true), json!([])),
        ),
    ];
    for (what, got) in &cases {
        let difference = differs(&want, got, 1, false).unwrap();
        assert!(difference.starts_with(what), "{difference}");
    }
    let matching = answer(lease(31_000), json!(true), entry());
    for (generation, replayed, what) in [(2, false, "generation"), (1, true, "replayed")] {
        let difference = differs(&want, &matching, generation, replayed).unwrap();
        assert!(difference.starts_with(what), "{difference}");
    }
    let mut other = answer(lease(31_000), json!(true), entry());
    other.response["request_id"] = json!("r-2");
    assert!(
        differs(&want, &other, 1, false)
            .unwrap()
            .starts_with("request_id")
    );
    other = answer(lease(31_000), json!(true), entry());
    other.response["version"] = json!(9);
    assert!(
        differs(&want, &other, 1, false)
            .unwrap()
            .starts_with("version")
    );
}

/// A lease that has ended by the answer's time is not valid, and an outcome
/// that names no lease carries `null`.
#[test]
fn lease_valid_follows_the_outcome() {
    let ended = step(lease(1000), entry());
    assert_eq!(
        differs(
            &ended,
            &answer(lease(1000), json!(false), entry()),
            1,
            false
        ),
        None
    );
    let completed = json!({"type": "completed", "lease_id": "r-1"});
    let want = step(completed.clone(), json!([]));
    let got = |valid| answer(completed.clone(), valid, json!([]));
    assert_eq!(differs(&want, &got(json!(false)), 1, false), None);
    assert!(differs(&want, &got(json!(true)), 1, false).is_some());
    let session = json!({"type": "session"});
    let want = step(session.clone(), json!([]));
    assert!(differs(&want, &answer(session, json!(true), json!([])), 1, false).is_some());
}

/// An error is compared by its code, and may come from a coordinator that
/// had not read its state: generation 0, its own version.
#[test]
fn an_error_is_compared_by_code_and_not_by_message() {
    let refused =
        |code: &str, message: &str| json!({"type": "error", "code": code, "message": message});
    let want = step(refused("lease_not_found", "ours"), json!([]));
    let mut reworded = answer(refused("lease_not_found", "theirs"), Value::Null, json!([]));
    reworded.response["generation"] = json!(0);
    reworded.response["version"] = json!(11);
    assert_eq!(differs(&want, &reworded, 1, false), None);
    let other = answer(refused("invalid_request", "ours"), Value::Null, json!([]));
    assert!(
        differs(&want, &other, 1, false)
            .unwrap()
            .starts_with("the outcome")
    );
}

/// A step's `frame` is what its client is sent: it replaces `reply`, and
/// says whether the response carries `capabilities`.
#[test]
fn a_frame_replaces_the_reply_and_pins_the_capabilities() {
    let mut want = step(json!({"type": "session", "new": 1}), json!([]));
    want.frame = Some(
        serde_json::from_value(json!({"outcome": {"type": "session"}, "capabilities": ["a"]}))
            .unwrap(),
    );
    let mut got = answer(json!({"type": "session"}), Value::Null, json!([]));
    assert!(
        differs(&want, &got, 1, false)
            .unwrap()
            .starts_with("capabilities")
    );
    got.response["capabilities"] = json!(["a"]);
    assert_eq!(differs(&want, &got, 1, false), None);
}

/// The reference adapter's answers to `lines`, one for each after the first.
fn answers(lines: &[Value]) -> Vec<Value> {
    let input: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let mut output = Vec::new();
    adapter(input.as_bytes(), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn request(id: &str, command: Value) -> Value {
    json!({"version": 10, "request_id": id, "command": command})
}

/// The host keeps the embedding rules the core leaves to it: a recorded
/// request is answered again without a second decision, its ID refuses
/// another command, and a lease's expiry is logged before the next
/// decision.
#[test]
fn the_reference_host_replays_refuses_a_reused_id_and_expires_first() {
    let workspace = json!({"op": "workspace_register", "workspace_id": "app", "root": "/work/app"});
    let session =
        |id: &str| json!({"op": "session_register", "session_id": id, "workspace_id": "app"});
    let admit =
        |id: &str| json!({"op": "admit", "session_id": id, "paths": ["a.rs"], "ttl_ms": 1000});
    let got = answers(&[
        json!({"log": [{"seq": 1, "event": {"type": "booted", "generation": 1}}]}),
        json!({"now_ms": 10, "request": request("r-1", workspace.clone())}),
        json!({"now_ms": 10, "request": request("r-1", workspace)}),
        json!({"now_ms": 10, "request": request("r-1", session("claude-code.a"))}),
        json!({"now_ms": 10, "request": request("r-2", session("claude-code.a"))}),
        json!({"now_ms": 10, "request": request("r-3", session("claude-code.b"))}),
        json!({"now_ms": 20, "request": request("r-4", admit("claude-code.a"))}),
        json!({"now_ms": 1020, "request": request("r-5", admit("claude-code.b"))}),
    ]);
    let types = |answer: &Value| -> Vec<String> {
        (answer["log"].as_array().unwrap().iter())
            .map(|entry| entry["event"]["type"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(types(&got[0]), ["workspace_registered"]);
    assert_eq!(got[0]["log"][0]["seq"], 2);
    assert_eq!(got[1]["response"]["replayed"], true);
    assert_eq!(got[1]["response"]["outcome"], got[0]["response"]["outcome"]);
    assert_eq!(got[1]["log"], json!([]));
    assert_eq!(got[2]["response"]["outcome"]["code"], "request_id_conflict");
    assert_eq!(got[2]["log"], json!([]));
    assert_eq!(got[5]["response"]["lease_valid"], true);
    assert_eq!(types(&got[6]), ["lease_expired", "lease_granted"]);
    assert_eq!(got[6]["response"]["outcome"]["type"], "admitted");
}

#[test]
fn the_reference_adapter_refuses_a_log_with_a_gap_and_a_line_that_is_not_one() {
    let run = |text: &str| {
        adapter(text.as_bytes(), Vec::new())
            .unwrap_err()
            .to_string()
    };
    let gap =
        run("{\"log\": [{\"seq\": 2, \"event\": {\"type\": \"booted\", \"generation\": 1}}]}\n");
    assert!(gap.contains("number its entries from 1"), "{gap}");
    assert!(run("{\"lag\": []}\n").contains("the first line must be the starting log"));
    let step = run("{\"log\": []}\n{\"now_ms\": 1}\n");
    assert!(step.contains("each later line must be"), "{step}");
    let long = format!("{{\"log\": [], \"pad\": \"{}\"}}\n", "x".repeat(1 << 20));
    assert!(run(&long).contains("longer than"));
}

/// A real file, since the bound is checked on its size before it is read.
#[test]
fn a_vector_file_over_the_bound_is_refused() {
    let path =
        std::env::temp_dir().join(format!("langspan-vector-bound-{}.json", std::process::id()));
    let size = usize::try_from(MAX_VECTOR_BYTES + 1).unwrap();
    std::fs::write(&path, vec![b' '; size]).unwrap();
    let error = read_vector(&path).err().map(|error| error.to_string());
    let _ = std::fs::remove_file(&path);
    let error = error.unwrap();
    assert!(error.contains("a vector has at most"), "{error}");
}
