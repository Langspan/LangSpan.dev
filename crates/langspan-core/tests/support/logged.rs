//! A state driven through `decide` and `apply` with every event logged, so a
//! test can replay the log as a restart would.
#![allow(dead_code)]

use langspan_core::{Command, Event, Outcome, State, TestResults, apply, decide};

thread_local! {
    /// Every event this test's state took, in order.
    static LOG: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Decide `command`, check the decision left the state alone, apply its events.
pub fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, now);
    assert_eq!(*state, before, "decisions stay pure");
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    LOG.with(|log| log.borrow_mut().extend(decision.events.iter().cloned()));
    decision.outcome
}

/// Every event logged so far, oldest first.
pub fn events() -> Vec<Event> {
    LOG.with(|log| log.borrow().clone())
}

/// The state rebuilt from this test's events alone, as on a restart.
pub fn replayed() -> State {
    let mut state = State::default();
    LOG.with(|log| {
        for event in log.borrow().iter() {
            apply(&mut state, event).unwrap();
        }
    });
    state
}

/// A booted state with workspace `work` and one registered session per name.
pub fn ready_with(sessions: &[&str]) -> State {
    let mut state = State::default();
    let booted = Event::Booted { generation: 1 };
    apply(&mut state, &booted).unwrap();
    LOG.with(|log| log.borrow_mut().push(booted));
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
        0,
    );
    for session in sessions {
        run(
            &mut state,
            &format!("s-{session}"),
            Command::SessionRegister {
                session_id: (*session).into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
            0,
        );
    }
    state
}

pub fn tree(c: char) -> String {
    c.to_string().repeat(40)
}

pub fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

pub fn failing(failed: &[&str], passed: &[&str]) -> TestResults {
    TestResults {
        failed: names(failed),
        passed: names(passed),
        ..TestResults::default()
    }
}
