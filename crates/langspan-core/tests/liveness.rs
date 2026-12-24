#[path = "support/records.rs"]
mod records;

use langspan_core::{Command, Event, LeaseStatus, Outcome, State, apply, decide};
use records::run;
use serde_json::{Value, json};

fn ready() -> State {
    let mut state = records::ready_with("work", "/repos/work", &["alice"]);
    run(
        &mut state,
        "lease",
        Command::Admit {
            session_id: "alice".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 1000,
        },
        10,
    );
    state
}

fn probe(status: &str, pid: u32, start: &str) -> Command {
    serde_json::from_value(json!({
        "op": "observe_session_liveness", "session_id": "alice",
        "process": {"pid": pid, "start_token": start}, "status": status,
    }))
    .expect("the liveness observation command must be supported")
}

#[test]
fn idle_pidless_session_expires_and_releases_intent() {
    let mut state = ready();
    let intent = Command::IntentSet {
        ttl_ms: None,
        session_id: "alice".into(),
        paths: vec!["src/api.rs".into()],
        summary: "update api".into(),
    };
    records::run_ok(&mut state, "intent", intent, 20);
    let seen = Command::SessionSeen {
        session_id: "alice".into(),
    };
    records::run_ok(&mut state, "seen", seen, 100_000);
    let deadline = 100_000 + 24 * 60 * 60 * 1000;
    for event in langspan_core::expiry_events(&state, deadline - 1) {
        apply(&mut state, &event).unwrap();
    }
    assert!(state.intents().contains_key("alice"));
    for event in langspan_core::expiry_events(&state, deadline) {
        apply(&mut state, &event).unwrap();
    }
    assert!(!state.intents().contains_key("alice"));
    assert!(state.activity()["alice"].ended);
    assert!(langspan_core::expiry_events(&state, deadline + 1).is_empty());
    records::run_ok(
        &mut state,
        "peer",
        records::session("bob", "work"),
        deadline,
    );
    records::run_ok(
        &mut state,
        "adopt",
        Command::Adopt {
            session_id: "bob".into(),
            from: "alice".into(),
            same_task: false,
        },
        deadline + 1,
    );
}

#[test]
fn operator_end_checks_liveness_and_records_the_caller() {
    let mut state = ready();
    records::run_ok(
        &mut state,
        "initial",
        Command::SessionSeen {
            session_id: "alice".into(),
        },
        1,
    );
    let end = serde_json::from_value(json!({
        "op": "end_dead_session", "session_id": "alice", "ended_by": "operator"
    }))
    .expect("coordinator supports ending a dead session");
    let now = 2 * 24 * 60 * 60 * 1000;
    let mut active = state.clone();
    records::run_ok(
        &mut active,
        "heartbeat",
        Command::SessionSeen {
            session_id: "alice".into(),
        },
        now,
    );
    let fresh = decide(&active, &end, "early", now + 1);
    assert!(matches!(fresh.outcome, Outcome::Error { code, .. } if code == "session_live"));
    let ended = decide(&state, &end, "end", now);
    assert!(matches!(ended.outcome, Outcome::SessionEnded { .. }));
    assert!(
        ended
            .events
            .iter()
            .any(|event| { serde_json::to_value(event).unwrap()["ended_by"] == "operator" })
    );
    run(&mut state, "alive", probe("alive", 42, "host"), now);
    let live = decide(&state, &end, "late", now + 1);
    assert!(matches!(live.outcome, Outcome::Error { code, .. } if code == "session_live"));
}

fn record(state: &State) -> Value {
    serde_json::to_value(state).unwrap()["session_liveness"]["alice"].clone()
}

#[test]
fn process_observations_never_renew_and_only_verified_exit_completes() {
    let mut state = ready();
    let before = state.clone();
    for (status, at) in [("alive", 20), ("unknown", 30), ("exited", 40)] {
        let outcome = run(&mut state, status, probe(status, 42, "boot-start-1"), at);
        assert_eq!(
            serde_json::to_value(outcome).unwrap()["type"],
            "session_liveness"
        );
        assert_eq!(record(&state)["status"], status);
        assert_eq!(record(&state)["observed_at_ms"], at);
        assert_eq!(record(&state)["generation"], 1);
        if status == "exited" {
            let mut completed = before.leases().clone();
            completed.get_mut("lease").unwrap().status = LeaseStatus::Completed;
            assert_eq!(state.leases(), &completed);
        } else {
            assert_eq!(state.leases(), before.leases());
        }
        assert_eq!(state.sessions(), before.sessions());
        assert_eq!(state.intents(), before.intents());
        assert_eq!(state.workspaces(), before.workspaces());
    }
    assert_eq!(state.leases()["lease"].status, LeaseStatus::Completed);
    assert_eq!(state.leases()["lease"].expires_at_ms, 1010);
}

#[test]
fn only_a_witnessed_incarnation_ends_once_including_across_restart() {
    for first in ["alive", "unknown", "exited"] {
        for restart in [false, true] {
            let mut state = ready();
            run(&mut state, "first", probe(first, 42, "host"), 20);
            if restart {
                apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
                let snapshot = langspan_core::SnapshotRecord::of(&state);
                let bytes = serde_json::to_vec(&snapshot).unwrap();
                state = serde_json::from_slice::<langspan_core::SnapshotRecord>(&bytes)
                    .unwrap()
                    .into_state();
                for (pid, token) in [(42, "another-start"), (43, "host")] {
                    let stale = decide(&state, &probe("exited", pid, token), "other", 29);
                    assert!(matches!(
                        stale.events.as_slice(),
                        [Event::SessionLivenessObserved { .. }]
                    ));
                }
            }
            for at in [30, 31] {
                let result = decide(&state, &probe("exited", 42, "host"), "absent", at);
                assert!(matches!(result.outcome, Outcome::SessionLiveness { .. }));
                let ends = result
                    .events
                    .iter()
                    .filter(|event| {
                        matches!(event, Event::SessionEnded { session_id, .. } if session_id == "alice")
                    })
                    .count();
                assert_eq!(
                    ends,
                    usize::from(first == "alive" && at == 30),
                    "{first}, restart={restart}, probe={at}"
                );
                for event in result.events {
                    apply(&mut state, &event).unwrap();
                }
            }
        }
    }
}

#[test]
fn restart_marks_liveness_unknown_and_old_times_remain_generation_scoped() {
    let mut state = ready();
    run(&mut state, "alive", probe("alive", 42, "boot-start-1"), 100);
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    assert_eq!(record(&state)["status"], "unknown");
    assert_eq!(record(&state)["observed_at_ms"], 100);
    assert_eq!(record(&state)["generation"], 1);
    assert_eq!(record(&state)["process"]["start_token"], "boot-start-1");
    run(
        &mut state,
        "new-probe",
        probe("alive", 42, "boot-start-1"),
        5,
    );
    assert_eq!(record(&state)["status"], "alive");
    assert_eq!(record(&state)["generation"], 2);
    assert_eq!(record(&state)["observed_at_ms"], 5);
    assert_eq!(
        state.sessions()["alice"].generation,
        1,
        "a probe is not re-registration"
    );
    assert_eq!(state.leases()["lease"].status, LeaseStatus::Invalidated);
    let admission = decide(
        &state,
        &Command::Admit {
            session_id: "alice".into(),
            paths: vec!["src/other.rs".into()],
            ttl_ms: 1000,
        },
        "after-probe",
        5,
    );
    assert!(matches!(admission.outcome, Outcome::Error { code, .. } if code == "stale_session"));
}

#[test]
fn same_generation_process_replacement_is_an_explicit_mismatch() {
    let mut state = ready();
    run(&mut state, "alive", probe("alive", 42, "boot-start-1"), 20);
    let before = state.clone();
    for (pid, start) in [(42, "boot-start-2"), (43, "boot-start-1")] {
        let decision = decide(&state, &probe("alive", pid, start), "replacement", 30);
        assert!(
            matches!(decision.outcome, Outcome::Error { code, .. } if code == "process_identity_mismatch")
        );
        assert!(decision.events.is_empty());
        assert_eq!(state, before);
    }
}

#[test]
fn a_live_process_replaces_an_exited_one_and_late_word_of_the_old_does_not_end_it() {
    let mut state = ready();
    run(&mut state, "alive", probe("alive", 42, "first"), 20);
    run(&mut state, "exited", probe("exited", 42, "first"), 21);
    let refused = |state: &State, command: Command| {
        let decision = decide(state, &command, "refused", 30);
        assert!(decision.events.is_empty(), "{decision:?}");
        assert!(
            matches!(decision.outcome, Outcome::Error { code, .. } if code == "process_identity_mismatch")
        );
    };
    for status in ["exited", "unknown"] {
        refused(&state, probe(status, 43, "second"));
    }
    records::run_ok(&mut state, "resumed", probe("alive", 43, "second"), 22);
    assert_eq!(record(&state)["process"]["start_token"], "second");
    assert_eq!(record(&state)["status"], "alive");
    for status in ["alive", "exited", "unknown"] {
        refused(&state, probe(status, 42, "first"));
    }
    records::run_ok(&mut state, "ended", probe("exited", 43, "second"), 31);
    assert_eq!(record(&state)["status"], "exited");
}

#[test]
fn a_delayed_resume_or_probe_cannot_reclaim_a_reused_pid() {
    let mut state = ready();
    run(&mut state, "alive", probe("alive", 42, "first"), 20);
    let old = state.session_liveness()["alice"].process.clone();
    let mut new = old.clone();
    new.start_token = "second".into();
    let resume = Command::SessionResume {
        session_id: "alice".into(),
        process: new,
        exited: Some(old.clone()),
    };
    let mut forged = serde_json::to_value(&resume).unwrap();
    forged["exited"] = json!(old);
    assert!(serde_json::from_value::<Command>(forged).is_err());
    let transition = decide(&state, &resume, "resume", 21);
    let [event @ Event::SessionResumed { .. }] = transition.events.as_slice() else {
        panic!("expected one resume event: {transition:?}");
    };
    apply(&mut state, event).unwrap();
    let resumed = state.clone();
    assert!(apply(&mut state, event).is_err());
    assert_eq!(state, resumed);
    let stale = decide(&state, &probe("exited", 42, "first"), "late-probe", 22);
    assert!(
        matches!(stale.outcome, Outcome::Error { ref code, .. } if code == "process_identity_mismatch")
    );
    assert!(stale.events.is_empty());
    assert_eq!(record(&state)["process"]["start_token"], "second");
    assert_eq!(state.leases()["lease"].status, LeaseStatus::Invalidated);
}

#[test]
fn out_of_order_same_generation_probe_cannot_replace_newer_evidence() {
    let mut state = ready();
    run(&mut state, "alive", probe("alive", 42, "boot-start-1"), 20);
    let decision = decide(
        &state,
        &probe("exited", 42, "boot-start-1"),
        "old-probe",
        19,
    );
    assert!(
        matches!(decision.outcome, Outcome::Error { code, .. } if code == "stale_liveness_observation")
    );
    assert!(decision.events.is_empty());
    assert_eq!(record(&state)["status"], "alive");
}

#[test]
fn malformed_process_identity_is_rejected_without_events() {
    let state = ready();
    for (pid, start) in [
        (0, "boot-start".into()),
        (42, String::new()),
        (42, "bad/start".into()),
        (42, "x".repeat(129)),
    ] {
        let decision = decide(&state, &probe("alive", pid, &start), "invalid", 20);
        assert!(matches!(decision.outcome, Outcome::Error { .. }));
        assert!(decision.events.is_empty());
    }
    let mut unknown = serde_json::to_value(probe("alive", 42, "boot-start")).unwrap();
    unknown["session_id"] = json!("missing");
    let decision = decide(
        &state,
        &serde_json::from_value(unknown).unwrap(),
        "unknown-session",
        20,
    );
    assert!(matches!(decision.outcome, Outcome::Error { code, .. } if code == "session_not_found"));
}

#[test]
fn liveness_events_replay_and_reject_wrong_generations() {
    let state = ready();
    let decision = decide(&state, &probe("alive", 42, "boot-start-1"), "alive", 20);
    let event = &decision.events[0];
    let mut replayed = state.clone();
    let encoded = serde_json::to_string(event).unwrap();
    apply(&mut replayed, &serde_json::from_str(&encoded).unwrap()).unwrap();
    assert_eq!(record(&replayed)["status"], "alive");
    let mut invalid = serde_json::to_value(event).unwrap();
    invalid["liveness"]["generation"] = json!(2);
    let mut unchanged = state.clone();
    assert!(apply(&mut unchanged, &serde_json::from_value(invalid).unwrap()).is_err());
    assert_eq!(unchanged, state);
}

#[test]
fn registration_and_legacy_state_json_make_no_liveness_claim() {
    let state = ready();
    let encoded = serde_json::to_string(&state).unwrap();
    assert!(!encoded.contains("session_liveness"));
    let decoded: State = serde_json::from_str(&encoded).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), encoded);
}

#[test]
fn liveness_command_has_a_stable_strict_wire_shape() {
    let wire = r#"{"op":"observe_session_liveness","session_id":"alice","process":{"pid":42,"start_token":"boot-start-1"},"status":"alive"}"#;
    let parsed: Command = serde_json::from_str(wire).unwrap();
    assert_eq!(serde_json::to_string(&parsed).unwrap(), wire);
    let extra = wire.replace("\"pid\":42", "\"pid\":42,\"allow\":true");
    assert!(serde_json::from_str::<Command>(&extra).is_err());
}

/// The same process seen alive again later is no event: one store grew to
/// 9.9 million liveness events, a heartbeat per session every 15 s, all
/// replayed at each start. A change of status still is one.
#[test]
fn an_unchanged_reading_later_in_time_records_nothing() {
    let mut state = ready();
    run(&mut state, "first", probe("alive", 42, "host"), 20);
    for at in [21, 15_020, 86_400_020] {
        let again = decide(
            &state,
            &probe("alive", 42, "host"),
            &format!("again-{at}"),
            at,
        );
        assert!(again.events.is_empty(), "{at}: {:?}", again.events);
        assert!(matches!(again.outcome, Outcome::SessionLiveness { .. }));
    }
    let unknown = decide(&state, &probe("unknown", 42, "host"), "unknown", 30);
    assert!(matches!(
        unknown.events.as_slice(),
        [Event::SessionLivenessObserved { .. }]
    ));
}
