//! Waking an agent for a message nobody has taken (ADR 0049): the rule that
//! says which owner message is due, decided in process with an injected
//! clock. Every rule that fails starts nothing.

use langspan_core::{
    ClockAnchor, Command, Event, Outcome, State, WakeSetting, WakeStep, apply, decide, due_wake,
};
use serde_json::json;

#[path = "support/records.rs"]
mod records;
use records::Brief;

const MINUTE: u64 = 60_000;

fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, now);
    assert_eq!(*state, before, "decisions stay pure");
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    decision.outcome
}

fn boot(state: &mut State, generation: u64, clock_ms: u64) {
    apply(state, &Event::Booted { generation }).unwrap();
    let anchor = ClockAnchor {
        generation,
        clock_ms,
        wall_ms: 1_700_000_000_000,
    };
    apply(state, &Event::ClockAnchored { anchor }).unwrap();
}

fn setting(max_per_day: u32) -> WakeSetting {
    WakeSetting {
        host: "claude-code".into(),
        path: "/usr/local/bin/claude".into(),
        after_s: 600,
        max_per_day,
        run_limit_s: 1800,
    }
}

/// A booted coordinator with workspace `work`, wake on, and session alice,
/// which has ended.
fn ready(max_per_day: u32) -> State {
    let mut state = State::default();
    boot(&mut state, 1, 0);
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
        0,
    );
    register(&mut state, "alice", 0);
    end(&mut state, "alice", 0);
    let outcome = run(
        &mut state,
        "wake-on",
        Command::WakeEnable {
            workspace_id: "work".into(),
            setting: setting(max_per_day),
        },
        0,
    );
    assert!(matches!(outcome, Outcome::Wake { .. }), "{outcome:?}");
    state
}

fn register(state: &mut State, session: &str, now: u64) {
    run(
        state,
        &format!("s-{session}"),
        Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
        now,
    );
}

/// A wire command, so the test follows fields added to it later.
fn wire(command: serde_json::Value) -> Command {
    serde_json::from_value(command).unwrap()
}

fn end(state: &mut State, session: &str, now: u64) {
    let command = wire(json!({"op": "session_end", "session_id": session}));
    run(state, &format!("end-{session}"), command, now);
}

fn send(state: &mut State, id: &str, from: Option<&str>, now: u64) {
    let command = wire(json!({
        "op": "send_message", "workspace_id": "work", "from": from, "to": null,
        "text": "Finish the retry test", "paths": [],
    }));
    let outcome = run(state, id, command, now);
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
}

fn due(state: &State, now: u64) -> Option<String> {
    due_wake(state, now, 1000).map(|due| due.message_id)
}

fn observe(state: &mut State, wake: &str, step: WakeStep, now: u64) -> Outcome {
    run(
        state,
        &format!("{wake}-{now}"),
        Command::ObserveWake {
            workspace_id: "work".into(),
            wake_id: wake.into(),
            step,
        },
        now,
    )
}

fn start(state: &mut State, wake: &str, message: &str, now: u64) -> Outcome {
    let step = WakeStep::Started {
        message_id: message.into(),
        pid: 4242,
    };
    observe(state, wake, step, now)
}

fn finish(state: &mut State, wake: &str, now: u64) -> Outcome {
    let step = WakeStep::Finished {
        result: langspan_core::WakeResult::Exited,
        exit_code: Some(0),
        signal: None,
    };
    observe(state, wake, step, now)
}

#[test]
fn an_owner_message_is_due_only_once_it_has_waited_the_set_time() {
    let mut state = ready(4);
    send(&mut state, "m1", None, MINUTE);
    assert_eq!(due(&state, MINUTE + 9 * MINUTE), None);
    assert_eq!(due(&state, MINUTE + 10 * MINUTE).as_deref(), Some("m1"));
}

#[test]
fn wake_is_off_by_default_and_after_disable() {
    let mut state = ready(4);
    run(
        &mut state,
        "wake-off",
        Command::WakeDisable {
            workspace_id: "work".into(),
        },
        0,
    );
    send(&mut state, "m1", None, 0);
    assert_eq!(due(&state, 60 * MINUTE), None);
    // Sent while wake was off: turning it on later does not wake for it.
    let on = Command::WakeEnable {
        workspace_id: "work".into(),
        setting: setting(4),
    };
    run(&mut state, "wake-on-again", on, 60 * MINUTE);
    assert_eq!(due(&state, 120 * MINUTE), None);
    let mut fresh = State::default();
    boot(&mut fresh, 1, 0);
    assert_eq!(due(&fresh, 60 * MINUTE), None);
    assert!(
        fresh.wakes().is_empty(),
        "an owner message alone records no wake"
    );
}

#[test]
fn the_woken_session_is_bound_once_and_given_the_message() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    start(&mut state, "k1", "m1", 20 * MINUTE);
    register(&mut state, "woken", 20 * MINUTE);
    let attach = |session: &str| Command::WakeAttach {
        session_id: session.into(),
        wake_id: "k1".into(),
    };
    let bound = run(&mut state, "attach", attach("woken"), 20 * MINUTE);
    assert!(matches!(bound, Outcome::Wake { .. }), "{bound:?}");
    let run_ = state.wakes()["work"].running.clone().unwrap();
    assert_eq!(run_.session_id.as_deref(), Some("woken"));
    register(&mut state, "other", 20 * MINUTE);
    let refused = run(&mut state, "attach-2", attach("other"), 20 * MINUTE);
    assert!(matches!(refused, Outcome::Error { .. }), "{refused:?}");
    let again = run(&mut state, "attach-3", attach("woken"), 20 * MINUTE);
    assert!(matches!(again, Outcome::Wake { .. }), "{again:?}");
}

#[test]
fn the_woken_session_in_its_own_worktree_takes_the_message_at_its_start() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    start(&mut state, "k1", "m1", 20 * MINUTE);
    // The wake's worktree is a workspace of its own.
    let worktree = wire(
        json!({"op": "workspace_register", "workspace_id": "work-k1",
        "root": "/state/wake-worktrees/k1"}),
    );
    run(&mut state, "w-k1", worktree, 20 * MINUTE);
    let woken = wire(json!({"op": "session_register", "session_id": "woken",
        "workspace_id": "work-k1", "headless": true}));
    run(&mut state, "s-woken", woken, 20 * MINUTE);
    let brief = || {
        Brief {
            max_peers: 6,
            deliver: true,
            ..Brief::default()
        }
        .of("woken")
    };
    // Not yet bound: another workspace's message is not its own.
    match run(&mut state, "b0", brief(), 20 * MINUTE) {
        Outcome::Briefing { briefing } => assert!(briefing.messages.is_empty()),
        other => panic!("not a briefing: {other:?}"),
    }
    let attach = Command::WakeAttach {
        session_id: "woken".into(),
        wake_id: "k1".into(),
    };
    run(&mut state, "attach", attach, 20 * MINUTE);
    let decision = decide(&state, &brief(), "b1", 20 * MINUTE);
    let Outcome::Briefing { briefing } = &decision.outcome else {
        panic!("not a briefing: {:?}", decision.outcome);
    };
    let ids: Vec<&str> = briefing
        .messages
        .iter()
        .map(|m| m.message_id.as_str())
        .collect();
    assert_eq!(ids, ["m1"]);
    assert!(decision.events.iter().any(|event| matches!(event,
        Event::MessageAcknowledged { workspace_id, message_id, session_id, .. }
            if workspace_id == "work" && message_id == "m1" && session_id == "woken")));
    for event in &decision.events {
        apply(&mut state, event).unwrap();
    }
    // Taken: no longer due, and not given again.
    finish(&mut state, "k1", 30 * MINUTE);
    assert_eq!(due(&state, 60 * MINUTE), None);
}

#[test]
fn a_message_from_a_session_never_starts_a_wake() {
    let mut state = ready(4);
    register(&mut state, "bob", 0);
    send(&mut state, "m1", Some("bob"), 0);
    end(&mut state, "bob", 0);
    assert_eq!(due(&state, 60 * MINUTE), None);
    let refused = start(&mut state, "k1", "m1", 60 * MINUTE);
    assert!(matches!(refused, Outcome::Error { .. }), "{refused:?}");
    assert!(state.wakes()["work"].running.is_none());
}

#[test]
fn a_live_session_in_the_workspace_holds_the_wake() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    register(&mut state, "bob", MINUTE);
    assert_eq!(due(&state, 60 * MINUTE), None);
    end(&mut state, "bob", 61 * MINUTE);
    assert_eq!(due(&state, 61 * MINUTE).as_deref(), Some("m1"));
}

#[test]
fn an_acknowledged_message_is_not_due() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    register(&mut state, "bob", MINUTE);
    let ack = wire(json!({"op": "ack_message", "session_id": "bob", "message_id": "m1"}));
    run(&mut state, "ack", ack, MINUTE);
    end(&mut state, "bob", MINUTE);
    assert_eq!(due(&state, 60 * MINUTE), None);
}

#[test]
fn a_second_message_waits_while_a_wake_runs_and_none_is_woken_for_twice() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    send(&mut state, "m2", None, MINUTE);
    assert_eq!(
        due(&state, 20 * MINUTE).as_deref(),
        Some("m1"),
        "oldest first"
    );
    start(&mut state, "k1", "m1", 20 * MINUTE);
    assert_eq!(due(&state, 21 * MINUTE), None, "one wake at a time");
    let twice = start(&mut state, "k2", "m2", 21 * MINUTE);
    assert!(matches!(twice, Outcome::Error { .. }), "{twice:?}");
    finish(&mut state, "k1", 30 * MINUTE);
    let ended = state.wakes()["work"].last.as_ref().unwrap();
    assert_eq!(ended.duration_ms, Some(10 * MINUTE));
    assert_eq!(
        due(&state, 31 * MINUTE).as_deref(),
        Some("m2"),
        "m1 is not retried"
    );
}

#[test]
fn a_failed_wake_is_not_retried_and_does_not_use_the_day() {
    let mut state = ready(1);
    send(&mut state, "m1", None, 0);
    send(&mut state, "m2", None, 0);
    let step = WakeStep::Failed {
        message_id: "m1".into(),
        reason: langspan_core::WakeFailure::HostMissing,
        os_error: None,
        exit_code: None,
    };
    observe(&mut state, "k1", step, 20 * MINUTE);
    assert_eq!(due(&state, 20 * MINUTE).as_deref(), Some("m2"));
}

#[test]
fn the_day_limit_counts_starts_in_the_last_24_hours() {
    let mut state = ready(1);
    send(&mut state, "m1", None, 0);
    send(&mut state, "m2", None, 0);
    start(&mut state, "k1", "m1", 20 * MINUTE);
    finish(&mut state, "k1", 21 * MINUTE);
    assert_eq!(due(&state, 22 * MINUTE), None, "the day's one wake is used");
    assert_eq!(
        due(&state, 20 * MINUTE + 24 * 60 * MINUTE).as_deref(),
        Some("m2")
    );
}

#[test]
fn a_restart_delays_a_wake_but_never_brings_one_forward() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    // The coordinator stops after 9 minutes and starts again 1 minute later:
    // the message waits 10 minutes from the new run's start.
    boot(&mut state, 2, 10 * MINUTE);
    assert_eq!(due(&state, 11 * MINUTE), None);
    assert_eq!(due(&state, 19 * MINUTE), None);
    assert_eq!(due(&state, 20 * MINUTE).as_deref(), Some("m1"));
}

#[test]
fn a_wake_outside_its_bounds_with_a_relative_path_or_another_host_is_refused() {
    let mut state = ready(4);
    for (host, after_s, max_per_day, run_limit_s, path) in [
        ("claude-code", 59, 4, 1800, "/bin/claude"),
        ("claude-code", 600, 25, 1800, "/bin/claude"),
        ("claude-code", 600, 4, 14_401, "/bin/claude"),
        ("claude-code", 600, 4, 1800, "claude"),
        ("codex", 600, 4, 1800, "/bin/codex"),
    ] {
        let outcome = run(
            &mut state,
            "bad",
            Command::WakeEnable {
                workspace_id: "work".into(),
                setting: WakeSetting {
                    host: host.into(),
                    path: path.into(),
                    after_s,
                    max_per_day,
                    run_limit_s,
                },
            },
            0,
        );
        assert!(matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    }
    assert_eq!(state.wakes()["work"].setting, Some(setting(4)));
}

#[test]
fn a_bound_wake_leaves_its_answer_for_the_next_session_and_wakes_nothing_more() {
    let mut state = ready(4);
    send(&mut state, "m1", None, 0);
    start(&mut state, "k1", "m1", 20 * MINUTE);
    register(&mut state, "woken", 20 * MINUTE);
    let attach = Command::WakeAttach {
        session_id: "woken".into(),
        wake_id: "k1".into(),
    };
    run(&mut state, "attach", attach, 20 * MINUTE);
    end(&mut state, "woken", 20 * MINUTE);
    // Only the bound session answers; a too-long or empty answer is refused.
    let answer = |session: &str, text: &str| Command::WakeAnswer {
        session_id: session.into(),
        text: text.into(),
    };
    register(&mut state, "other", 20 * MINUTE);
    let refused = run(&mut state, "a0", answer("other", "I did it"), 20 * MINUTE);
    assert!(matches!(refused, Outcome::Error { .. }), "{refused:?}");
    end(&mut state, "other", 20 * MINUTE);
    for text in ["", &"x".repeat(401)] {
        let refused = run(&mut state, "a1", answer("woken", text), 20 * MINUTE);
        assert!(matches!(refused, Outcome::Error { .. }), "{refused:?}");
    }
    // At most 400 bytes; the handoff cuts it to fit its own 400.
    let long = "Added the test. ".repeat(24);
    let taken = run(&mut state, "a2", answer("woken", long.trim()), 25 * MINUTE);
    assert!(matches!(taken, Outcome::Wake { .. }), "{taken:?}");
    let decision = decide(
        &state,
        &Command::ObserveWake {
            workspace_id: "work".into(),
            wake_id: "k1".into(),
            step: WakeStep::Finished {
                result: langspan_core::WakeResult::Exited,
                exit_code: Some(0),
                signal: None,
            },
        },
        "k1-end",
        32 * MINUTE,
    );
    let handoff = decision.events.iter().find_map(|event| match event {
        Event::MessageSent { message, .. } => Some(message.clone()),
        _ => None,
    });
    let handoff = handoff.expect("the wake leaves a handoff");
    assert_eq!(handoff.workspace_id, "work");
    assert_eq!(handoff.from.as_deref(), Some("woken"));
    assert!(matches!(
        handoff.to,
        langspan_core::Recipient::NextSession {}
    ));
    assert!(handoff.text.len() <= 400, "{}", handoff.text.len());
    assert!(
        handoff
            .text
            .starts_with("Woken for message m1: it finished after 12 min")
    );
    assert!(
        handoff.text.contains("Its answer: \"Added the test."),
        "{}",
        handoff.text
    );
    for event in &decision.events {
        apply(&mut state, event).unwrap();
    }
    // A session's handoff never starts a wake.
    assert_eq!(due(&state, 600 * MINUTE), None);
}
