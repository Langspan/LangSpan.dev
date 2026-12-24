//! The end of a host's reply (Stop, StopFailure, SubagentStop) and the end
//! of a batch of tool calls (PostToolBatch). A stop releases what the
//! session's own tool calls still hold; a batch is recorded as a boundary.
#[path = "support/records.rs"]
mod records;

use langspan_core::{Command, Event, LeaseStatus, Outcome, State, expiry_events};
use records::{AdmitTool, SessionStop, run_events as run};

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob"])
}

fn tool_admission(state: &mut State, session: &str, id: &str, path: &str, now: u64) {
    let (outcome, _) = run(
        state,
        id,
        AdmitTool::default().of(
            session,
            vec![path.into()],
            30_000,
            records::tool(format!("op-{id}"), "test", "Write", "a".repeat(64)),
        ),
        now,
    );
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
}

fn stop(state: &mut State, id: &str, session: &str, failure: Option<&str>, now: u64) -> Outcome {
    run(
        state,
        id,
        SessionStop {
            failure: failure.map(str::to_owned),
            ..SessionStop::default()
        }
        .of(session),
        now,
    )
    .0
}

#[test]
fn a_stop_releases_only_the_sessions_own_open_tool_admissions() {
    let mut state = ready();
    tool_admission(&mut state, "alice", "alice-open", "a.txt", 10);
    tool_admission(&mut state, "alice", "alice-done", "b.txt", 11);
    run(
        &mut state,
        "c",
        Command::Complete {
            session_id: "alice".into(),
            lease_id: "alice-done".into(),
        },
        12,
    );
    let (manual, _) = run(
        &mut state,
        "alice-manual",
        Command::Admit {
            session_id: "alice".into(),
            paths: vec!["c.txt".into()],
            ttl_ms: 30_000,
        },
        13,
    );
    assert!(matches!(manual, Outcome::Admitted { .. }), "{manual:?}");
    tool_admission(&mut state, "bob", "bob-open", "d.txt", 14);

    let (outcome, events) = run(
        &mut state,
        "stop-1",
        Command::SessionStop {
            session_id: "alice".into(),
            failure: None,
            prompt_id: None,
        },
        20,
    );
    let Outcome::SessionStopped {
        session_id,
        released,
        wrote: false,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(session_id, "alice");
    assert_eq!(released, ["alice-open"]);
    assert_eq!(
        events,
        [
            Event::LeaseCompleted {
                lease_id: "alice-open".into()
            },
            Event::SessionStopped {
                session_id: "alice".into(),
                released: vec!["alice-open".into()],
                failure: None,
                at_ms: 20,
                generation: 1,
                prompt_id: None,
            },
        ]
    );
    let status = |id: &str| state.leases()[id].status.clone();
    assert_eq!(status("alice-open"), LeaseStatus::Completed);
    assert_eq!(status("alice-manual"), LeaseStatus::Active);
    assert_eq!(status("bob-open"), LeaseStatus::Active);

    let Outcome::SessionStopped { released, .. } = stop(&mut state, "stop-2", "alice", None, 30)
    else {
        panic!();
    };
    assert!(released.is_empty());
}

#[test]
fn an_admission_already_past_its_deadline_is_left_to_expire() {
    let mut state = ready();
    tool_admission(&mut state, "alice", "late", "a.txt", 0);
    let Outcome::SessionStopped { released, .. } = stop(&mut state, "stop", "alice", None, 40_000)
    else {
        panic!();
    };
    assert!(released.is_empty(), "an expired lease is not completed");
    assert_eq!(
        expiry_events(&state, 40_000),
        [Event::LeaseExpired {
            lease_id: "late".into()
        }]
    );
}

#[test]
fn a_failed_stop_records_its_error_type_and_refuses_free_text() {
    let mut state = ready();
    tool_admission(&mut state, "alice", "open", "a.txt", 1);
    let (_, events) = run(
        &mut state,
        "stop",
        Command::SessionStop {
            session_id: "alice".into(),
            failure: Some("rate_limit".into()),
            prompt_id: None,
        },
        2,
    );
    assert!(
        events.iter().any(
            |event| matches!(event, Event::SessionStopped { failure: Some(f), released, .. }
            if f == "rate_limit" && released == &["open".to_owned()])
        ),
        "{events:?}"
    );
    for bad in [
        "",
        "API Error: Rate limit reached",
        "Rate_Limit",
        &"a".repeat(41),
    ] {
        let outcome = stop(
            &mut state,
            &format!("bad-{}", bad.len()),
            "alice",
            Some(bad),
            3,
        );
        assert!(
            matches!(&outcome, Outcome::Error { code, .. } if code == "invalid_failure"),
            "{bad:?}: {outcome:?}"
        );
    }
}

#[test]
fn a_stop_from_a_session_never_registered_changes_nothing() {
    let mut state = ready();
    let before = state.clone();
    let outcome = stop(&mut state, "stop", "nobody", None, 1);
    assert!(
        matches!(&outcome, Outcome::Error { code, .. } if code == "session_not_found"),
        "{outcome:?}"
    );
    assert_eq!(state, before);
}

#[test]
fn a_tool_batch_is_recorded_with_the_operations_it_contained() {
    let mut state = ready();
    let batch = |ops: Vec<String>, calls: u32| Command::ObserveToolBatch {
        session_id: "alice".into(),
        operation_ids: ops,
        calls,
    };
    let (outcome, events) = run(
        &mut state,
        "batch-1",
        batch(vec!["op-a".into(), "op-b".into()], 2),
        5,
    );
    assert_eq!(
        outcome,
        Outcome::ToolBatchObserved {
            session_id: "alice".into(),
            calls: 2,
            wrote: false,
        }
    );
    assert_eq!(
        events,
        [Event::ToolBatchObserved {
            session_id: "alice".into(),
            operation_ids: vec!["op-a".into(), "op-b".into()],
            calls: 2,
            at_ms: 5,
            generation: 1,
        }]
    );
    let (outcome, _) = run(&mut state, "batch-2", batch(vec!["op-c".into()], 200), 6);
    assert!(matches!(
        outcome,
        Outcome::ToolBatchObserved { calls: 200, .. }
    ));
    let many: Vec<String> = (0..65).map(|n| format!("op-{n}")).collect();
    for (id, command) in [
        ("bad-1", batch(vec!["op-a".into(), "op-b".into()], 1)),
        ("bad-2", batch(vec!["op-a".into(), "op-a".into()], 2)),
        ("bad-3", batch(many, 65)),
        ("bad-4", batch(vec!["bad id".into()], 1)),
        ("bad-5", batch(Vec::new(), 0)),
    ] {
        let (outcome, events) = run(&mut state, id, command, 7);
        assert!(
            matches!(&outcome, Outcome::Error { code, .. } if code == "invalid_batch"),
            "{id}: {outcome:?}"
        );
        assert!(events.is_empty());
    }
}

fn limited(state: &State, session: &str) -> Option<langspan_core::Limited> {
    state
        .activity()
        .get(session)
        .and_then(|activity| activity.limited.clone())
}

fn set_intent(state: &mut State, session: &str) {
    run(
        state,
        &format!("intent-{session}"),
        Command::IntentSet {
            ttl_ms: None,
            session_id: session.into(),
            paths: vec!["src/api.rs".into()],
            summary: "Rename upload fields".into(),
        },
        10,
    );
}

#[test]
fn a_stop_on_a_rate_limit_marks_the_session_limited_and_keeps_its_intent() {
    let mut state = ready();
    set_intent(&mut state, "alice");
    let (_, events) = run(
        &mut state,
        "stop-1",
        Command::SessionStop {
            session_id: "alice".into(),
            failure: Some("rate_limit".into()),
            prompt_id: None,
        },
        50,
    );
    let marks: Vec<_> = events
        .iter()
        .filter(|event| matches!(event, Event::SessionLimited { .. }))
        .collect();
    assert_eq!(marks.len(), 1, "{events:?}");
    let mark = limited(&state, "alice").expect("limited");
    assert_eq!(mark.kind, langspan_core::LimitKind::RateLimit);
    assert_eq!(mark.at_ms, 50);
    assert!(
        state.intents().contains_key("alice"),
        "the intent stays set"
    );
    assert_eq!(limited(&state, "bob"), None);
}

#[test]
fn a_stop_on_another_error_or_none_marks_nothing() {
    let mut state = ready();
    for (id, failure) in [
        ("a", Some("server_error")),
        ("b", Some("authentication_failed")),
        ("c", Some("unknown")),
        ("d", None),
    ] {
        let (_, events) = run(
            &mut state,
            id,
            Command::SessionStop {
                session_id: "alice".into(),
                failure: failure.map(str::to_owned),
                prompt_id: None,
            },
            50,
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::SessionLimited { .. })),
            "{failure:?}"
        );
    }
    assert_eq!(limited(&state, "alice"), None);
}

#[test]
fn the_next_prompt_clears_the_limited_mark() {
    let mut state = ready();
    stop(&mut state, "stop-1", "alice", Some("rate_limit"), 50);
    assert!(limited(&state, "alice").is_some());
    run(
        &mut state,
        "prompt-1",
        Command::SessionPrompt {
            session_id: "alice".into(),
            summary: "carry on".into(),
            line_digests: Vec::new(),
        },
        60,
    );
    assert_eq!(limited(&state, "alice"), None);
}

fn brief(state: &mut State, id: &str, now: u64) -> langspan_core::Briefing {
    let (outcome, _) = run(
        state,
        id,
        Command::BriefPrepared {
            session_id: "bob".into(),
            max_peers: 8,
            deliver: true,
            mid_turn: false,
            recent: false,
            recent_window_ms: None,
            mcp: false,
            changes_only: false,
            confirm: false,
            confirm_messages: false,
            confirm_inflight: false,
            defer_messages: false,
            remote_messages: false,
            left: Vec::new(),
            inflight: Vec::new(),
            inflight_partial: false,
            mentioned: Default::default(),
            typed: Default::default(),
        },
        now,
    );
    match outcome {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_peers_briefing_names_the_limited_session_once_until_it_prompts_again() {
    let mut state = ready();
    set_intent(&mut state, "alice");
    stop(&mut state, "stop-1", "alice", Some("rate_limit"), 50);
    let first = brief(&mut state, "b1", 60);
    let alice = first
        .peers
        .iter()
        .find(|p| p.session_id == "alice")
        .expect("alice");
    assert_eq!(alice.limited.as_ref().map(|l| l.at_ms), Some(50));
    assert_eq!(alice.intent.as_deref(), Some("Rename upload fields"));
    assert!(first.changed);
    let again = brief(&mut state, "b2", 70);
    assert!(!again.changed, "told once");
    run(
        &mut state,
        "prompt-1",
        Command::SessionPrompt {
            session_id: "alice".into(),
            summary: "carry on".into(),
            line_digests: Vec::new(),
        },
        80,
    );
    let after = brief(&mut state, "b3", 90);
    assert!(after.peers.iter().all(|p| p.limited.is_none()));
}

#[test]
fn recap_and_today_list_the_limited_session_until_it_prompts_again() {
    use langspan_core::{TodayQuery, TodayWindow, today};
    let mut state = ready();
    set_intent(&mut state, "alice");
    stop(&mut state, "stop-1", "alice", Some("rate_limit"), 50);
    let read = |state: &mut State, id: &str| match run(
        state,
        id,
        Command::Recap {
            workspace_id: "work".into(),
            tag: None,
            since: None,
        },
        100,
    )
    .0
    {
        Outcome::Recap { recap } => recap,
        other => panic!("{other:?}"),
    };
    let open = |state: &State| {
        today(
            state,
            &TodayQuery {
                workspace_id: Some("work"),
                window: TodayWindow {
                    from_ms: 0,
                    to_ms: 1,
                },
                events: &[],
                anchor: None,
                earlier: false,
                retained_from_ms: None,
                now_ms: 100,
            },
        )
        .open
    };
    let recap = read(&mut state, "r1");
    let alice = recap.sessions.iter().find(|s| s.session_id == "alice");
    let alice = alice.expect("alice");
    assert_eq!(alice.limited.as_ref().map(|l| l.at_ms), Some(50));
    assert!(alice.intent.is_some(), "the intent stays set");
    assert!(
        recap
            .sessions
            .iter()
            .filter(|s| s.session_id != "alice")
            .all(|s| s.limited.is_none())
    );
    let open_now = open(&state);
    assert_eq!(open_now.limited.len(), 1);
    assert_eq!(open_now.limited[0].session_id, "alice");

    run(
        &mut state,
        "prompt-1",
        Command::SessionPrompt {
            session_id: "alice".into(),
            summary: "carry on".into(),
            line_digests: Vec::new(),
        },
        120,
    );
    assert!(
        read(&mut state, "r2")
            .sessions
            .iter()
            .all(|s| s.limited.is_none())
    );
    assert!(open(&state).limited.is_empty());
}

/// A stop names the prompt whose reply ended, when the host gave one: an
/// older record without it still reads, and an unusable ID is refused.
#[test]
fn a_stop_records_the_prompt_it_ended_and_older_records_read_without_one() {
    let mut state = ready();
    let stop = |prompt: &str| Command::SessionStop {
        session_id: "alice".into(),
        failure: None,
        prompt_id: Some(prompt.into()),
    };
    let (refused, events) = run(&mut state, "s1", stop("bad id"), 10);
    assert!(
        matches!(&refused, Outcome::Error { code, .. } if code == "invalid_request_id"),
        "{refused:?}"
    );
    assert!(events.is_empty());
    let (_, events) = run(&mut state, "s2", stop("prompt-1"), 20);
    let line = serde_json::to_string(&events[0]).unwrap();
    assert!(line.ends_with(r#""prompt_id":"prompt-1"}"#), "{line}");
    let older = line.replace(r#","prompt_id":"prompt-1""#, "");
    let older: Event = serde_json::from_str(&older).unwrap();
    assert!(
        matches!(
            older,
            Event::SessionStopped {
                prompt_id: None,
                ..
            }
        ),
        "{older:?}"
    );
    langspan_core::apply(&mut state, &older).unwrap();
}
