use super::*;
use crate::time::clock::UnixMs;
use serde_json::{Value, json};

fn held() -> Result<Promotion, crate::Error> {
    Err(promote::admission::Held("open trunk-red issue 7".into()).into())
}

fn write_run(dir: &Path, record: &Value) {
    let bytes = serde_json::to_vec(record).unwrap();
    local::private_directory(dir).unwrap();
    local::replace_private(dir, "state.json", &bytes).unwrap();
    local::private_directory(&dir.join("runs")).unwrap();
    local::replace_private(&dir.join("runs"), "1.json", &bytes).unwrap();
}

#[test]
fn restart_retains_the_outstanding_holds_deadline() {
    let dir = tests::dir("restart-obligation");
    local::private_directory(&dir).unwrap();
    let past = UnixMs::now().as_millis() - 1;
    let decision = json!({"run_id":"1", "state":"holding", "admission":"held", "deadline_ms":past,
        "hold_attempts":0, "terminal":false, "reason":"open trunk-red issue 7", "decisions":[]});
    let state = dir.join("state.json");
    write_run(&dir, &decision);
    let mut sleeps = 0;
    let result = follow_with(
        &dir,
        || panic!("expired admission was probed"),
        |_| sleeps += 1,
    )
    .unwrap();
    let end: Value = serde_json::from_slice(&std::fs::read(state).unwrap()).unwrap();
    assert!(result.failed);
    assert_eq!(end["deadline_ms"], past);
    assert_eq!(sleeps, 0);
    let recovered = follow_with(
        &dir,
        || Ok(promote::tests::promotion(Promoted::NothingToPromote)),
        |_| unreachable!(),
    )
    .unwrap();
    assert!(!recovered.failed);
    assert!(!dir.join("last-hold").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_hold_from_before_0_52_is_refused_in_one_line() {
    let dir = tests::dir("hold-before-0-52");
    let state = json!({"run_id":"1","state":"holding","deadline_ms":UnixMs::now().as_millis()+60_000,
        "reason":"issue 7","decisions":vec![json!({"state":"holding"}); RUNS - 1]});
    write_run(&dir, &state);
    let before = std::fs::read(dir.join("state.json")).unwrap();
    let refusal = format!(
        "follower state from LangSpan < 0.52.0; move {} aside",
        dir.join("state.json").display()
    );
    assert!(!refusal.contains("state directory"));
    let error = journal::expire_orphan(&dir).err().unwrap().to_string();
    assert_eq!(error, refusal);
    let error = follow_with(&dir, || panic!("an unread hold was probed"), |_| {})
        .err()
        .unwrap()
        .to_string();
    assert_eq!(error, refusal);
    assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.join("runs")).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn elapsed_failure_names_the_owner_in_the_visible_result() {
    let dir = tests::dir("visible-owner");
    let clock = std::cell::Cell::new(Instant::now());
    let result = follow_until(
        &dir,
        held,
        |_| clock.set(clock.get() + LIMIT),
        || clock.get(),
        || Ok(false),
    )
    .unwrap();
    assert!(result.failed);
    let reason = result.stopped.unwrap();
    assert!(
        reason.contains("deadline") && reason.contains("repository owner"),
        "{reason}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_git_probe_timeout_keeps_the_outstanding_hold_until_its_deadline() {
    let dir = tests::dir("held-probe-timeout");
    let clock = std::cell::Cell::new(Instant::now());
    let mut attempts = 0;
    let mut sleeps = 0;
    let result = follow_until(
        &dir,
        || {
            attempts += 1;
            if attempts == 1 {
                held()
            } else {
                Err(crate::git::GitError::TimedOut.into())
            }
        },
        |_| {
            sleeps += 1;
            if sleeps == 2 {
                clock.set(clock.get() + LIMIT);
            }
        },
        || clock.get(),
        || Err(crate::git::GitError::TimedOut.into()),
    )
    .unwrap();
    assert_eq!(sleeps, 2);
    assert_eq!(attempts, 2);
    let end: Value =
        serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(end["terminal"], true);
    assert_eq!(end["hold_attempts"], 2);
    assert_eq!(end["decisions"][0]["deadline_ms"], end["deadline_ms"]);
    assert!(result.stopped.unwrap().contains("repository owner"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restart_counts_a_timed_out_probe_once_and_preserves_terminal_failure() {
    let dir = tests::dir("restart-probe-timeout");
    let deadline = UnixMs::now().as_millis() + 60_000;
    let previous = json!({"run_id":"1","state":"holding","deadline_ms":deadline,"hold_attempts":RUNS-1,
        "terminal":false,"reason":"waiting for the push proof","decisions":[]});
    write_run(&dir, &previous);
    for attempt in 0..3 {
        let result = follow_until(
            &dir,
            || Err("could not fetch the tip".into()),
            |_| panic!("slept after the last permitted probe"),
            Instant::now,
            || Err(crate::git::GitError::TimedOut.into()),
        )
        .unwrap();
        let end: Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(end["deadline_ms"], deadline);
        assert_eq!(end["hold_attempts"], RUNS);
        assert_eq!(end["terminal"], true);
        assert!(result.failed);
        if attempt == 0 {
            assert!(end["reason"].as_str().unwrap().contains("repository owner"));
        } else {
            assert_eq!(end["reason"], "could not fetch the tip");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timeout_without_a_hold_or_with_known_absent_enrollment_still_stops() {
    let primary: crate::Error = crate::git::GitError::TimedOut.into();
    for (outstanding, probe) in [
        (false, Err(crate::git::GitError::TimedOut.into())),
        (true, Ok(false)),
        (
            true,
            Err(crate::git::GitError::Corrupt("unreadable history".into()).into()),
        ),
    ] {
        let (step, state, reason) = error_decision(&primary, outstanding, || probe);
        assert_eq!((step, state), (Step::Stop, "failed"));
        assert_eq!(reason, primary.to_string());
    }
}
