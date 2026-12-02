//! Recording, listing and forgetting standing decisions (roadmap B11): the
//! stored half of issue #30. The rules a write is checked against are in
//! `decisions.rs`; these are the commands and events around them.
#[path = "support/records.rs"]
mod records;

use langspan_core::{Command, Outcome, State};

/// What a workspace holds at most.
const MAX_DECISIONS: usize = 64;

fn run(state: &mut State, id: &str, now_ms: u64, command: Command) -> Result<Outcome, String> {
    match records::run(state, id, command, now_ms) {
        outcome @ Outcome::Error { .. } => Err(format!("{outcome:?}")),
        outcome => Ok(outcome),
    }
}

fn ready() -> State {
    records::ready_with("demo", "/repos/demo", &["alice"])
}

fn decide_command(avoid: &[&str], keep: &[&str]) -> Command {
    Command::Decide {
        workspace_id: "demo".into(),
        author: Some("alice".into()),
        text: "The field is upload_id, not uploadId.".into(),
        paths: vec!["src/types.ts".into()],
        keep: keep.iter().map(|line| (*line).into()).collect(),
        avoid: avoid.iter().map(|line| (*line).into()).collect(),
    }
}

fn listed(state: &mut State) -> Vec<langspan_core::RecordedDecision> {
    match run(
        state,
        "list",
        9,
        Command::Decisions {
            workspace_id: "demo".into(),
        },
    ) {
        Ok(Outcome::Decisions { decisions }) => decisions,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_decision_is_listed_with_its_author_and_time_and_forgotten_by_id() {
    let mut state = ready();
    run(
        &mut state,
        "dec-1",
        42,
        decide_command(&["  uploadId: string,"], &["  upload_id: string,"]),
    )
    .unwrap();
    let held = listed(&mut state);
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].decision.decision_id, "dec-1");
    assert_eq!(held[0].decision.author.as_deref(), Some("alice"));
    assert_eq!(held[0].recorded_ms, 42);
    assert_eq!(held[0].decision.avoid, ["  uploadId: string,"]);

    // A replay of the same request does not hold it twice.
    run(
        &mut state,
        "dec-1",
        43,
        decide_command(&["  uploadId: string,"], &["  upload_id: string,"]),
    )
    .unwrap();
    assert_eq!(listed(&mut state).len(), 1);

    let forgotten = run(
        &mut state,
        "f1",
        50,
        Command::Forget {
            workspace_id: "demo".into(),
            note_id: "dec-1".into(),
        },
    );
    assert!(matches!(
        forgotten,
        Ok(Outcome::Forgotten { removed: true, .. })
    ));
    assert!(listed(&mut state).is_empty());
}

#[test]
fn a_decision_that_holds_nothing_or_too_much_is_refused() {
    let mut state = ready();
    assert!(run(&mut state, "d0", 2, decide_command(&[], &[])).is_err());
    let many: Vec<String> = (0..5).map(|n| format!("line {n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(run(&mut state, "d1", 2, decide_command(&many, &[])).is_err());
    let unknown = Command::Decide {
        workspace_id: "demo".into(),
        author: Some("nobody".into()),
        text: "x".into(),
        paths: vec!["a.rs".into()],
        keep: Vec::new(),
        avoid: vec!["x".into()],
    };
    assert!(run(&mut state, "d2", 2, unknown).is_err());
    assert!(listed(&mut state).is_empty());
}

#[test]
fn the_oldest_decision_is_dropped_past_the_limit() {
    let mut state = ready();
    for n in 0..=MAX_DECISIONS {
        run(
            &mut state,
            &format!("dec-{n}"),
            2,
            decide_command(&[&format!("line {n}")], &[]),
        )
        .unwrap();
    }
    let held = listed(&mut state);
    assert_eq!(held.len(), MAX_DECISIONS);
    assert_eq!(held[0].decision.decision_id, format!("dec-{MAX_DECISIONS}"));
    assert!(held.iter().all(|kept| kept.decision.decision_id != "dec-0"));
}
