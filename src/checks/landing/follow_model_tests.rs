use super::*;
use crate::time::clock::UnixMs;
use serde_json::{Value, json};
use std::cell::Cell;
use std::fs;

struct Obligation {
    dir: PathBuf,
    root: PathBuf,
    deadline: u64,
}

fn write(dir: &Path, file: &str, value: &Value) {
    local::replace_private(dir, file, &serde_json::to_vec(value).unwrap()).unwrap();
}

impl Obligation {
    fn new(name: &str, state: &str, attempts: usize, deadline: u64) -> Self {
        let dir = tests::dir(name);
        let root = dir.join("checkout");
        local::private_directory(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let record = json!({
            "run_id":"1", "at_ms":12, "state":state, "reason":"candidate awaiting checks",
            "deadline_ms":deadline, "hold_attempts":if state == "holding" { attempts } else { 0 },
            "terminal":state == "failed", "decisions":[], "next_check_at_ms":null,
            "recovery":{
                "root":root, "attempts":attempts, "deadline_ms":deadline,
                "destination":["acme/shop","trunk","main"],
                "candidate":"a", "tree":"b", "pr":"https://github.com/acme/shop/pull/7",
                "workflow_attempts":[[42,1]], "remaining_hosted_runs":4, "costs":{"enqueue":4}
            }
        });
        write(&dir, "state.json", &record);
        write(&dir.join("runs"), "1.json", &record);
        Self {
            dir,
            root,
            deadline,
        }
    }

    fn record(&self) -> Value {
        serde_json::from_slice(&fs::read(self.dir.join("state.json")).unwrap()).unwrap()
    }

    fn resume(
        &self,
        run: impl FnMut(Option<&recovery::Checkpoint<'_>>) -> Result<Promotion, crate::Error>,
    ) -> Result<Followed, crate::Error> {
        drive(
            &self.dir,
            Some((&self.root, Mode::Supervisor)),
            run,
            |_| panic!("the supervisor must yield after each probe"),
            Instant::now,
            || Ok(false),
        )
    }

    fn make_due(&self) {
        let mut record = self.record();
        record["next_check_at_ms"] = json!(0);
        write(&self.dir, "state.json", &record);
    }

    fn assert_bounds(&self, attempts: usize) {
        let state = self.record();
        assert_eq!(state["deadline_ms"], self.deadline);
        assert_eq!(state["recovery"]["deadline_ms"], self.deadline);
        assert_eq!(state["recovery"]["attempts"], attempts);
        assert_eq!(state["remaining_retries"], RUNS - attempts);
        assert_eq!(state["recovery"]["remaining_hosted_runs"], 4);
    }
}

impl Drop for Obligation {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn future() -> u64 {
    UnixMs::now().as_millis() + 60_000
}

fn queued() -> Promotion {
    promote::tests::promotion(Promoted::Queued {
        url: "https://github.com/acme/shop/pull/7".into(),
    })
}

#[test]
fn restart_from_waiting_charges_probe_101_against_the_original_deadline() {
    let fixture = Obligation::new("waiting-101", "waiting", 100, future());
    fixture.resume(|_| Ok(queued())).unwrap();
    assert_eq!(fixture.record()["state"], "waiting");
    fixture.assert_bounds(101);
}

#[test]
fn upgrading_a_waiting_follower_retains_its_first_hundred_decisions() {
    let fixture = Obligation::new("legacy-waiting-101", "waiting", 100, future());
    let prior = json!({"run_id":"1","state":"waiting","deadline_ms":fixture.deadline,
        "reason":"checks pending","decisions":vec![json!({"state":"waiting"});100]});
    write(&fixture.dir, "state.json", &prior);
    write(&fixture.dir.join("runs"), "1.json", &prior);
    drive(
        &fixture.dir,
        Some((&fixture.root, Mode::Manual)),
        |_| Ok(promote::tests::promotion(Promoted::NothingToPromote)),
        |_| unreachable!(),
        Instant::now,
        || Ok(false),
    )
    .unwrap();
    let record = fixture.record();
    assert_eq!(record["recovery"]["deadline_ms"], fixture.deadline);
    assert_eq!(record["recovery"]["attempts"], 101);
}

#[test]
fn holding_then_waiting_then_holding_preserves_one_budget_across_restarts() {
    let fixture = Obligation::new("alternating-hold", "holding", 50, future());
    fixture.resume(|_| Ok(queued())).unwrap();
    assert_eq!(fixture.record()["state"], "waiting");
    fixture.assert_bounds(51);
    fixture.make_due();
    fixture
        .resume(|_| Err(promote::admission::Held("open trunk-red issue".into()).into()))
        .unwrap();
    assert_eq!(fixture.record()["state"], "holding");
    fixture.assert_bounds(52);
    fixture.make_due();
    fixture.resume(|_| Ok(queued())).unwrap();
    fixture.assert_bounds(53);
}

#[test]
fn supervisor_restart_never_probes_the_same_failed_obligation() {
    let fixture = Obligation::new("terminal-no-probe", "failed", 51, future());
    let original = fixture.record();
    fixture
        .resume(|_| panic!("terminal candidate was probed"))
        .unwrap();
    assert_eq!(fixture.record(), original);
}

#[test]
fn waiting_and_reconciling_past_deadline_stop_before_a_probe() {
    for state in ["waiting", "reconciling"] {
        let fixture = Obligation::new(state, state, 100, UnixMs::now().as_millis() - 1);
        fixture.resume(|_| panic!("late promotion probe")).unwrap();
        let record = fixture.record();
        assert_eq!(record["state"], "failed");
        assert_eq!(record["terminal"], true);
        assert!(
            record["reason"]
                .as_str()
                .unwrap()
                .contains("repository owner")
        );
        fixture.assert_bounds(100);
    }
}

#[test]
fn the_final_permitted_enqueue_is_recorded_as_waiting() {
    let fixture = Obligation::new("last-probe-enqueued", "waiting", RUNS - 1, future());
    let end = fixture.resume(|_| Ok(queued())).unwrap();
    let record = fixture.record();
    assert!(!end.failed, "{record}");
    assert_eq!(record["state"], "waiting");
    assert!(record["reason"].as_str().unwrap().contains("queued"));
    assert_ne!(record["terminal"], true);
    fixture.assert_bounds(RUNS);
}

#[test]
fn terminal_run_receipt_survives_a_crash_before_the_latest_state_replacement() {
    let fixture = Obligation::new("interrupted-receipt", "holding", RUNS - 1, future());
    let mut prior = fixture.record();
    let prior_fields = prior.as_object_mut().unwrap();
    for key in ["recovery", "run_id", "decisions"] {
        prior_fields.remove(key);
    }
    let mut newer = prior.clone();
    newer["at_ms"] = json!(13);
    newer["state"] = json!("failed");
    newer["terminal"] = json!(true);
    newer["reason"] = json!("repository owner must recover promotion; attempt limit reached");
    newer["hold_attempts"] = json!(RUNS);
    newer["decisions"] = json!([prior, newer]);
    prior["decisions"] = json!([prior]);
    prior["run_id"] = json!("1");
    newer["run_id"] = json!("1");
    write(&fixture.dir, "state.json", &prior);
    write(&fixture.dir.join("runs"), "1.json", &newer);
    fixture
        .resume(|_| panic!("the completed obligation ran again"))
        .unwrap();
    let latest = recovery::latest(&fixture.dir).unwrap();
    assert_eq!(latest["state"], "failed");
    assert_eq!(latest["terminal"], true);
    assert_eq!(latest["hold_attempts"], RUNS);
}

#[test]
fn a_landing_submitted_during_a_failing_probe_gets_a_fresh_obligation() {
    let fixture = Obligation::new("failed-handoff", "waiting", 53, future());
    let fresh_attempts = Cell::new(0);
    let synchronised = || Ok(promote::tests::promotion(Promoted::NothingToPromote));
    let mut handoff = true;
    fixture
        .resume(|_| {
            if handoff {
                handoff = false;
                let key = crate::ids::wire_id("push", &["second"]);
                let push = recovery::Recovery::for_push(
                    &fixture.root,
                    key,
                    "second",
                    "tree",
                    UnixMs::now().as_millis(),
                )?;
                assert!(push::submit(&fixture.dir, &push)?);
                return Err("first candidate failed".into());
            }
            fresh_attempts.set(fresh_attempts.get() + 1);
            synchronised()
        })
        .unwrap();
    if fresh_attempts.get() == 0 {
        fixture
            .resume(|_| {
                fresh_attempts.set(fresh_attempts.get() + 1);
                synchronised()
            })
            .unwrap();
    }
    let record = fixture.record();
    assert_eq!(fresh_attempts.get(), 1, "{record}");
    assert_eq!(record["state"], "synchronised");
    assert_eq!(record["terminal"], true);
    assert_eq!(record["recovery"]["attempts"], 1);
    assert_ne!(record["deadline_ms"], fixture.deadline);
    assert!(!fixture.dir.join("again").exists());
}

#[test]
fn binding_mismatch_prevents_external_writes() {
    for mismatch in ["root", "destination"] {
        let fixture = Obligation::new(mismatch, "waiting", 20, future());
        let mut record = fixture.record();
        record["recovery"][mismatch] = match mismatch {
            "root" => json!(fixture.root.join("other")),
            _ => json!(["acme/other", "trunk", "main"]),
        };
        write(&fixture.dir, "state.json", &record);
        let writes = Cell::new(0);
        let result = fixture.resume(|checkpoint| {
            checkpoint.unwrap().bind("acme/shop", "trunk", "main")?;
            writes.set(writes.get() + 1);
            Ok(queued())
        });
        assert!(
            result.is_err() || result.unwrap().failed,
            "recovered with a changed {mismatch}"
        );
        assert_eq!(writes.get(), 0);
    }
}

#[test]
fn deleted_worktree_leaves_a_terminal_reason_and_no_pending_probe() {
    let fixture = Obligation::new(
        "deleted-worktree",
        "waiting",
        100,
        UnixMs::now().as_millis() - 1,
    );
    fs::remove_dir(&fixture.root).unwrap();
    let _ = fixture.resume(|_| panic!("probed absent worktree"));
    let record = fixture.record();
    assert_eq!(record["state"], "failed", "{record}");
    assert_eq!(record["terminal"], true);
    let reason = record["reason"].as_str().unwrap();
    assert!(
        reason.contains(&*fixture.root.to_string_lossy()) && reason.contains("repository owner"),
        "{reason}"
    );
    assert!(recovery::pending(&fixture.dir).unwrap().is_none());
    fixture.assert_bounds(100);
}
