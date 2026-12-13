//! Taking over an ended session's uncommitted work (issue #161): who may
//! adopt whom, the recorded transfer, its reason, the recap, replay, and the
//! briefing that names an ended session's work left in the checkout.
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    AdoptReason, Command, Event, LeftWork, LivenessStatus, Outcome, ProcessIdentity, State, apply,
    decide,
};
use records::{Brief, SessionEnd, SessionPrompt, run};

fn events(state: &State, command: Command) -> Vec<Event> {
    decide(state, &command, "probe", 50).events
}

fn register(state: &mut State, session: &str, workspace: &str) {
    run(
        state,
        &format!("s-{session}"),
        records::session(session, workspace),
        0,
    );
}

fn prompt(state: &mut State, session: &str, summary: &str) {
    run(
        state,
        &format!("p-{session}"),
        SessionPrompt::default().of(session, summary),
        1,
    );
}

fn end(state: &mut State, session: &str) {
    run(
        state,
        &format!("e-{session}"),
        SessionEnd::default().of(session),
        2,
    );
}

/// Alice (ended), Bob and Carol in `work`; Dave (ended) in `other`.
fn ready() -> State {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob", "carol"]);
    run(
        &mut state,
        "w-other",
        records::workspace("other", "/repos/other"),
        0,
    );
    register(&mut state, "dave", "other");
    prompt(&mut state, "alice", "Fix the upload handler");
    end(&mut state, "alice");
    end(&mut state, "dave");
    state
}

fn adopt(state: &mut State, session: &str, from: &str) -> Outcome {
    run(
        state,
        &format!("a-{session}-{from}"),
        Command::Adopt {
            session_id: session.into(),
            from: from.into(),
            same_task: false,
        },
        10,
    )
}

fn refused(outcome: Outcome) -> String {
    match outcome {
        Outcome::Error { code, .. } => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_live_session_another_workspaces_and_ones_own_work_are_refused_and_nothing_is_recorded() {
    let mut state = ready();
    let before = state.clone();
    assert_eq!(refused(adopt(&mut state, "bob", "carol")), "session_live");
    assert_eq!(refused(adopt(&mut state, "bob", "dave")), "other_workspace");
    assert_eq!(refused(adopt(&mut state, "bob", "bob")), "invalid_adoption");
    assert_eq!(refused(adopt(&mut state, "alice", "bob")), "session_ended");
    assert_eq!(
        refused(adopt(&mut state, "bob", "nobody")),
        "session_not_found"
    );
    assert_eq!(state, before);
}

#[test]
fn a_session_whose_process_exited_can_be_adopted_without_an_end_report() {
    let mut state = ready();
    let liveness = |status| Command::ObserveSessionLiveness {
        session_id: "carol".into(),
        process: ProcessIdentity {
            pid: 4242,
            start_token: "boot-1".into(),
        },
        status,
    };
    run(&mut state, "l1", liveness(LivenessStatus::Alive), 3);
    assert_eq!(refused(adopt(&mut state, "bob", "carol")), "session_live");
    run(&mut state, "l2", liveness(LivenessStatus::Exited), 4);
    match adopt(&mut state, "bob", "carol") {
        Outcome::Adopted { recorded, .. } => assert!(recorded),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_observed_exit_ends_the_session_and_releases_its_leases_before_their_ttl() {
    let mut state = ready();
    let observe = |pid: u32, status| Command::ObserveSessionLiveness {
        session_id: "carol".into(),
        process: ProcessIdentity {
            pid,
            start_token: format!("boot-{pid}"),
        },
        status,
    };
    let admit = |session: &str| Command::Admit {
        session_id: session.into(),
        paths: vec!["a.txt".into()],
        ttl_ms: 60_000,
    };
    let ends = |events: &[Event]| {
        events
            .iter()
            .filter(|event| {
                matches!(event, Event::SessionEnded { session_id } if session_id == "carol")
                    || matches!(event, Event::LeaseCompleted { .. })
            })
            .count()
    };
    run(&mut state, "l1", observe(4242, LivenessStatus::Alive), 3);
    let held = run(&mut state, "carol-lease", admit("carol"), 3);
    assert!(matches!(held, Outcome::Admitted { .. }), "{held:?}");
    let early = run(&mut state.clone(), "bob-early", admit("bob"), 4);
    assert!(!matches!(early, Outcome::Admitted { .. }), "{early:?}");
    assert_eq!(
        ends(&events(&state, observe(4242, LivenessStatus::Unknown))),
        0
    );
    assert_eq!(
        ends(&events(&state, observe(4242, LivenessStatus::Exited))),
        2
    );
    run(&mut state, "l2", observe(4242, LivenessStatus::Exited), 5);
    assert_eq!(
        state.leases()["carol-lease"].status,
        langspan_core::LeaseStatus::Completed
    );
    assert_eq!(
        ends(&events(&state, observe(4242, LivenessStatus::Exited))),
        0
    );
    let late = run(&mut state, "bob-lease", admit("bob"), 6);
    assert!(matches!(late, Outcome::Admitted { .. }), "{late:?}");
    match adopt(&mut state, "bob", "carol") {
        Outcome::Adopted { recorded, .. } => assert!(recorded),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_stale_exit_of_the_process_a_resume_replaced_ends_nothing() {
    let mut state = ready();
    let process = |pid: u32| ProcessIdentity {
        pid,
        start_token: format!("boot-{pid}"),
    };
    let observe = |pid: u32, status| Command::ObserveSessionLiveness {
        session_id: "carol".into(),
        process: process(pid),
        status,
    };
    run(&mut state, "l1", observe(4242, LivenessStatus::Alive), 3);
    let resume = Command::SessionResume {
        session_id: "carol".into(),
        process: process(5151),
        exited: Some(process(4242)),
    };
    run(&mut state, "resume", resume, 4);
    let lease = Command::Admit {
        session_id: "carol".into(),
        paths: vec!["a.txt".into()],
        ttl_ms: 60_000,
    };
    run(&mut state, "carol-lease", lease, 4);
    let before = state.clone();
    let stale = run(
        &mut state,
        "stale",
        observe(4242, LivenessStatus::Exited),
        5,
    );
    assert!(
        matches!(&stale, Outcome::Error { code, .. } if code == "process_identity_mismatch"),
        "{stale:?}"
    );
    assert_eq!(state, before);
    assert_eq!(refused(adopt(&mut state, "bob", "carol")), "session_live");
}

#[test]
fn an_adoption_is_one_event_naming_both_sessions_and_a_retry_records_nothing_more() {
    let mut state = ready();
    let command = Command::Adopt {
        session_id: "bob".into(),
        from: "alice".into(),
        same_task: false,
    };
    let recorded = events(&state, command.clone());
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let Event::SessionAdopted { adoption } = &recorded[0] else {
        panic!("{recorded:?}");
    };
    assert_eq!(
        (adoption.from.as_str(), adoption.session_id.as_str()),
        ("alice", "bob")
    );
    assert_eq!(adoption.workspace_id, "work");
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted { root, recorded, .. } => {
            assert!(recorded);
            assert_eq!(root, "/repos/work");
        }
        other => panic!("{other:?}"),
    }
    assert!(events(&state, command).is_empty());
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted { recorded, .. } => assert!(!recorded),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        refused(adopt(&mut state, "carol", "alice")),
        "already_adopted"
    );
}

#[test]
fn the_reason_is_a_handoff_to_the_adopter_or_a_shared_task_line_and_neither_is_required() {
    let mut state = ready();
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted { adoption, .. } => assert_eq!(adoption.reason, None),
        other => panic!("{other:?}"),
    }

    let mut state = ready();
    prompt(&mut state, "bob", "Fix the upload handler");
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted { adoption, .. } => {
            assert_eq!(adoption.reason, Some(AdoptReason::SameTask {}));
        }
        other => panic!("{other:?}"),
    }

    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
        0,
    );
    register(&mut state, "alice", "work");
    register(&mut state, "bob", "work");
    run(
        &mut state,
        "m-1",
        Command::SendMessage {
            workspace_id: "work".into(),
            from: Some("alice".into()),
            to: Some("bob".into()),
            text: "Disk is nearly full; carry on with the upload handler".into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
        1,
    );
    end(&mut state, "alice");
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted { adoption, .. } => assert_eq!(
            adoption.reason,
            Some(AdoptReason::Handoff {
                message_id: "m-1".into()
            })
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_recap_names_the_transfer_and_replay_gives_the_same_state() {
    let mut state = ready();
    let mut log = Vec::new();
    for (id, command) in [(
        "a-1",
        Command::Adopt {
            session_id: "bob".into(),
            from: "alice".into(),
            same_task: false,
        },
    )] {
        let decision = decide(&state, &command, id, 10);
        for event in decision.events {
            apply(&mut state, &event).unwrap();
            log.push(event);
        }
    }
    let recap = match run(
        &mut state,
        "read",
        Command::Recap {
            workspace_id: "work".into(),
            tag: None,
            since: None,
        },
        20,
    ) {
        Outcome::Recap { recap } => recap,
        other => panic!("{other:?}"),
    };
    let session = |id: &str| {
        recap
            .sessions
            .iter()
            .find(|session| session.session_id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(session("alice").adopted_by.as_deref(), Some("bob"));
    assert_eq!(session("bob").adopted, vec!["alice".to_owned()]);
    assert!(session("carol").adopted_by.is_none() && session("carol").adopted.is_empty());

    let mut replayed = ready();
    for event in &log {
        let json = serde_json::to_string(event).unwrap();
        assert!(json.contains("\"type\":\"session_adopted\""), "{json}");
        apply(&mut replayed, &serde_json::from_str(&json).unwrap()).unwrap();
    }
    assert_eq!(replayed.adoptions(), state.adoptions());
}

fn left_work(state: &mut State, session: &str, left: &[&str]) -> Vec<LeftWork> {
    match run(
        state,
        &format!("b-{session}-{}", left.join("-")),
        Brief {
            max_peers: 4,
            deliver: true,
            left: left.iter().map(|id| (*id).to_owned()).collect(),
            ..Brief::default()
        }
        .of(session),
        30,
    ) {
        Outcome::Briefing { briefing } => {
            if !briefing.left_work.is_empty() {
                assert!(briefing.changed, "left work is news");
            }
            briefing.left_work
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_briefing_names_only_ended_unadopted_sessions_of_its_workspace_with_their_task_line() {
    let mut state = ready();
    let named = left_work(
        &mut state,
        "bob",
        &["alice", "carol", "dave", "bob", "ghost"],
    );
    assert_eq!(
        named,
        vec![LeftWork {
            session_id: "alice".into(),
            summary: Some("Fix the upload handler".into()),
        }]
    );
    assert!(left_work(&mut state, "bob", &[]).is_empty());
    adopt(&mut state, "bob", "alice");
    assert!(left_work(&mut state, "carol", &["alice"]).is_empty());
}

#[test]
fn a_briefing_request_naming_too_many_sessions_is_refused() {
    let state = ready();
    let left: Vec<String> = (0..=langspan_core::MAX_LEFT)
        .map(|n| format!("s{n}"))
        .collect();
    let decision = decide(
        &state,
        &Brief {
            max_peers: 4,
            deliver: true,
            left,
            ..Brief::default()
        }
        .of("bob"),
        "b",
        30,
    );
    assert!(
        matches!(&decision.outcome, Outcome::Error { code, .. } if code == "invalid_left"),
        "{:?}",
        decision.outcome
    );
}

#[test]
fn removing_the_workspace_drops_its_adoptions() {
    let mut state = ready();
    adopt(&mut state, "bob", "alice");
    assert!(state.adoptions().contains_key("alice"));
    apply(
        &mut state,
        &Event::WorkspaceRemoved {
            workspace_id: "work".into(),
        },
    )
    .unwrap();
    assert!(state.adoptions().is_empty());
}

fn adopt_same_task(state: &mut State, session: &str, from: &str) -> Outcome {
    run(
        state,
        &format!("t-{session}-{from}"),
        Command::Adopt {
            session_id: session.into(),
            from: from.into(),
            same_task: true,
        },
        10,
    )
}

/// Issue #729: `commit --mine --same-task` adopts only an ended session
/// whose task line is the adopter's; a live one keeps its lines even then.
#[test]
fn a_same_task_adoption_is_refused_for_another_task_and_for_a_live_session() {
    let mut state = ready();
    assert_eq!(
        refused(adopt_same_task(&mut state, "bob", "alice")),
        "different_task"
    );
    retask(&mut state, "bob", "Write the release notes", 1);
    assert_eq!(
        refused(adopt_same_task(&mut state, "bob", "alice")),
        "different_task"
    );
    retask(&mut state, "carol", "Fix the upload handler", 2);
    assert_eq!(
        refused(adopt_same_task(&mut state, "bob", "carol")),
        "session_live"
    );
    assert!(
        state.adoptions().is_empty(),
        "no refusal records an adoption"
    );
    retask(&mut state, "bob", "Fix the upload handler", 3);
    match adopt_same_task(&mut state, "bob", "alice") {
        Outcome::Adopted {
            adoption, recorded, ..
        } => {
            assert!(recorded);
            assert_eq!(adoption.reason, Some(AdoptReason::SameTask {}));
        }
        other => panic!("{other:?}"),
    }
}

/// A task line under a request ID of its own, so a session can change it.
fn retask(state: &mut State, session: &str, summary: &str, n: u64) {
    run(
        state,
        &format!("task-{session}-{n}"),
        Command::SessionPrompt {
            session_id: session.into(),
            summary: summary.into(),
            line_digests: Vec::new(),
        },
        3 + n,
    );
}

#[test]
fn session_ended_refusal_names_the_ended_adopter_and_registration_command() {
    let mut state = ready();
    match adopt(&mut state, "alice", "bob") {
        Outcome::Error { code, message } => {
            assert_eq!(code, "session_ended");
            assert!(
                message.contains("alice"),
                "expected refusal to name ended adopter alice: {message}"
            );
            assert!(
                message.contains("langspan session start") && message.contains("work"),
                "expected refusal to name registration command and workspace: {message}"
            );
        }
        other => panic!("expected session_ended refusal, got {other:?}"),
    }

    run(
        &mut state,
        "carol-exited",
        Command::ObserveSessionLiveness {
            session_id: "carol".into(),
            process: ProcessIdentity {
                pid: 4242,
                start_token: "boot-1".into(),
            },
            status: LivenessStatus::Exited,
        },
        5,
    );
    match adopt(&mut state, "carol", "alice") {
        Outcome::Error { code, message } => {
            assert_eq!(code, "session_ended");
            assert!(
                message.contains("carol"),
                "expected refusal to name exited adopter carol: {message}"
            );
            assert!(
                message.contains("langspan session start") && message.contains("work"),
                "expected refusal to name registration command and workspace: {message}"
            );
        }
        other => panic!("expected session_ended refusal, got {other:?}"),
    }
}

#[test]
fn session_seen_is_due_immediately_after_session_end_within_seen_interval() {
    let mut state = ready();
    run(
        &mut state,
        "seen-bob-1",
        Command::SessionSeen {
            session_id: "bob".into(),
        },
        100,
    );
    run(&mut state, "end-bob", SessionEnd::default().of("bob"), 105);
    assert!(
        langspan_core::session_seen_due(&state, "bob", 110),
        "an ended session acting within SESSION_SEEN_INTERVAL_MS must record SessionSeen to clear ended"
    );
    let decision = decide(
        &state,
        &Command::SessionSeen {
            session_id: "bob".into(),
        },
        "seen-bob-2",
        110,
    );
    assert!(
        decision.events.iter().any(
            |event| matches!(event, Event::SessionSeen { session_id, .. } if session_id == "bob")
        ),
        "expected SessionSeen event to revive ended session: {decision:?}"
    );
    for event in &decision.events {
        apply(&mut state, event).unwrap();
    }
    match adopt(&mut state, "bob", "alice") {
        Outcome::Adopted {
            adoption, recorded, ..
        } => {
            assert!(recorded);
            assert_eq!(adoption.session_id, "bob");
            assert_eq!(adoption.from, "alice");
        }
        other => panic!("expected revived bob to adopt alice, got {other:?}"),
    }
}
