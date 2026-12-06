use super::*;
use serde_json::{Value, json};

fn held() -> Result<Promotion, crate::Error> {
    Err(promote::admission::Held("open trunk-red issue 7".into()).into())
}

#[test]
fn restart_retains_the_outstanding_holds_deadline() {
    let dir = tests::dir("restart-obligation");
    local::private_directory(&dir).unwrap();
    let past = crate::shell::now_ms() - 1;
    let decision = json!({"state":"holding", "admission":"held", "deadline_ms":past,
        "reason":"open trunk-red issue 7", "decisions":[]});
    let state = dir.join("state.json");
    local::replace_private(&dir, "state.json", &serde_json::to_vec(&decision).unwrap()).unwrap();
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
fn a_legacy_holds_last_attempt_survives_restart() {
    let dir = tests::dir("legacy-last-attempt");
    let state = json!({"state":"holding","deadline_ms":crate::shell::now_ms()+60_000,
        "reason":"issue 7","decisions":vec![json!({"state":"holding"}); RUNS - 1]});
    local::replace_private(&dir, "state.json", &serde_json::to_vec(&state).unwrap()).unwrap();
    let mut attempts = 0;
    let end = follow_with(
        &dir,
        || {
            attempts += 1;
            held()
        },
        |_| panic!("slept past attempt bound"),
    )
    .unwrap();
    assert!(end.failed);
    assert_eq!(attempts, 1);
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
    let deadline = crate::shell::now_ms() + 60_000;
    let previous = json!({"state":"holding","deadline_ms":deadline,"hold_attempts":RUNS-1,
        "reason":"waiting for the push proof","decisions":[]});
    local::replace_private(&dir, "state.json", &serde_json::to_vec(&previous).unwrap()).unwrap();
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
