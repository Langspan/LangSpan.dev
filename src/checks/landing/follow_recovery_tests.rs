use super::{recovery::*, *};
use crate::time::clock::UnixMs;
use serde_json::{Value, json};

fn fixture(name: &str, attempts: usize, remaining: u64) -> PathBuf {
    let dir = tests::dir(name);
    local::private_directory(&dir).unwrap();
    let record = json!({
        "state":"waiting", "reason":"awaiting queue entry",
        "recovery":{"root":dir.canonicalize().unwrap(), "deadline_ms":UnixMs::now().as_millis()+60_000,
        "destination":["acme/shop","trunk","main"], "attempts":attempts, "candidate":"a", "tree":"b",
        "pr":"https://github.com/acme/shop/pull/7","workflow_attempts":[[42,1]],
        "remaining_hosted_runs":remaining,"costs":{"enqueue":4}}
    });
    local::replace_private(&dir, "state.json", &serde_json::to_vec(&record).unwrap()).unwrap();
    dir
}

#[test]
fn lost_confirmation_keeps_the_reservation_and_original_deadline() {
    let dir = fixture("recovery-reservation", RUNS - 2, 4);
    let deadline = latest(&dir).unwrap()["recovery"]["deadline_ms"].clone();
    {
        let checkpoint = Checkpoint::open(&dir, &dir, false, "1").unwrap();
        checkpoint.begin().unwrap();
        checkpoint.reserve("enqueue").unwrap();
    }
    let resumed = Checkpoint::open(&dir, &dir, true, "2").unwrap();
    assert_eq!(resumed.remaining().0, 1);
    resumed.begin().unwrap();
    assert!(resumed.reserve("enqueue").is_err());
    assert!(resumed.reserve("open").is_err());
    assert!(resumed.bind("acme/different", "trunk", "main").is_err());
    resumed.observed(42, 1).unwrap();
    resumed.observed(42, 2).unwrap();
    let state = latest(&dir).unwrap();
    assert_eq!(state["actor"], "supervisor");
    assert_eq!(state["remaining_retries"], 0);
    assert_eq!(state["deadline_ms"], deadline);
    assert_eq!(state["recovery"]["remaining_hosted_runs"], 0);
    assert_eq!(
        state["recovery"]["workflow_attempts"],
        json!([[42, 1], [42, 2]])
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_and_legacy_receipts_cannot_authorize_a_supervisor() {
    let dir = fixture("recovery-terminal", 1, 10);
    let mut record = latest(&dir).unwrap();
    assert_eq!(pending(&dir).unwrap(), Some(dir.canonicalize().unwrap()));
    for state in ["failed", "synchronised", "stopping"] {
        record["state"] = json!(state);
        local::replace_private(&dir, "state.json", &serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(pending(&dir).unwrap().is_none());
    }
    record["state"] = json!("holding");
    record["recovery"] = Value::Null;
    local::replace_private(&dir, "state.json", &serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(pending(&dir).unwrap().is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
