//! The interface hold (issue #881): no host write to a file that an
//! interface notice lists is admitted from a session not yet told of that
//! notice. The refusal tells it, so the retry is admitted.
//!
//! The property runs generated sequences of interface changes, writes and
//! between-step asks by three sessions over four files. It checks the
//! invariant against the event stream alone: each admitted write to a file
//! that another session's notice lists comes after an `interface_notices_told`
//! or `interface_alerted` of that notice to the writer. It also checks that a
//! hold names only notices that list a written file and were not told
//! before. A failing case is saved under
//! `proptest-regressions/interface_hold.txt`.

use langspan_core::{
    Command, Event, InterfaceChange, NoticeVia, Outcome, State, ToolIdentity, ToolResult, apply,
    decide,
};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestCaseError};
use std::collections::BTreeSet;

const SESSIONS: [&str; 3] = ["s0", "s1", "s2"];
const FILES: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"];

fn decided(state: &mut State, id: &str, command: Command, now: u64) -> (Outcome, Vec<Event>) {
    let decision = decide(state, &command, id, now);
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    (decision.outcome, decision.events)
}

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    decided(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "main".into(),
            root: "/repos/app".into(),
        },
        0,
    );
    for session in SESSIONS {
        decided(
            &mut state,
            &format!("r-{session}"),
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "main".into(),
                parent: None,
                headless: false,
            },
            0,
        );
    }
    state
}

/// `by` edits `path`, changing `save`, which `dependents` mention.
fn change(state: &mut State, id: &str, by: &str, path: &str, dependents: Vec<String>, now: u64) {
    observed(state, &format!("e-{id}"), by, vec![path.into()], None, now);
    let (outcome, _) = decided(
        state,
        id,
        Command::ObserveInterface {
            workspace_id: "main".into(),
            path: path.into(),
            changes: vec![InterfaceChange {
                name: "save".into(),
                kind: "function".into(),
                change: "signature_changed".into(),
                before: Some("fn save(x: &Item)".into()),
                after: Some("fn save(x: &Item, sync: bool)".into()),
                after_name: None,
                before_name: None,
                evidence: None,
                before_path: None,
                private: false,
                before_arity: None,
                after_arity: None,
                before_count: None,
                after_count: None,
            }],
            dependents,
        },
        now,
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
}

/// `by`'s successful edit of `paths`, ending `lease` if it was admitted.
fn observed(
    state: &mut State,
    id: &str,
    by: &str,
    paths: Vec<String>,
    lease: Option<String>,
    now: u64,
) {
    let (outcome, _) = decided(
        state,
        id,
        Command::Observe {
            session_id: by.into(),
            operation_id: format!("op-{id}"),
            source: "test".into(),
            tool: "Edit".into(),
            paths,
            result: ToolResult::Succeeded,
            lease_id: lease,
        },
        now,
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
}

/// A host's edit of `paths` by `by`, asking admission.
fn write(
    state: &mut State,
    id: &str,
    by: &str,
    paths: &[String],
    now: u64,
) -> (Outcome, Vec<Event>) {
    decided(
        state,
        id,
        Command::AdmitTool {
            session_id: by.into(),
            paths: paths.to_vec(),
            ttl_ms: 1,
            operation: ToolIdentity {
                operation_id: format!("op-{id}"),
                source: "test".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            },
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            keys: Vec::new(),
        },
        now,
    )
}

fn admitted(state: &mut State, id: &str, by: &str, path: &str, now: u64) -> bool {
    matches!(
        write(state, id, by, &[path.into()], now).0,
        Outcome::Admitted { .. }
    )
}

#[test]
fn a_dependent_write_is_held_once_with_the_change_and_its_retry_is_admitted() {
    let mut state = ready();
    // Before the change exists there is nothing to tell.
    assert!(admitted(&mut state, "early", "s1", "src/b.rs", 10));
    change(
        &mut state,
        "n1",
        "s0",
        "src/a.rs",
        vec!["src/b.rs".into()],
        20,
    );
    // A file the notice does not list, and the changer's own dependent.
    assert!(admitted(&mut state, "other", "s1", "src/c.rs", 30));
    assert!(admitted(&mut state, "own", "s0", "src/b.rs", 40));

    let paths = ["src/b.rs".to_owned(), "src/c.rs".to_owned()];
    let (held, events) = write(&mut state, "held", "s1", &paths, 50);
    let Outcome::InterfaceHeld { changes } = held else {
        panic!("{held:?}");
    };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "src/a.rs");
    assert_eq!(changes[0].changes[0].name, "save");
    assert_eq!(changes[0].affected, ["src/b.rs"]);
    assert_eq!(changes[0].by_session.as_deref(), Some("s0"));
    assert!(
        matches!(
            events.as_slice(),
            [Event::InterfaceNoticesTold { session_id, notice_ids, via: NoticeVia::Admission }]
                if session_id == "s1" && notice_ids == &["n1"]
        ),
        "{events:?}"
    );
    assert!(!state.leases.contains_key("held"));

    assert!(admitted(&mut state, "retry", "s1", "src/b.rs", 60));
    // A third session is told on its own write.
    assert!(!admitted(&mut state, "third", "s2", "src/b.rs", 70));
}

#[derive(Debug, Clone)]
enum Step {
    /// `by` changes `save` in `path`; the notice lists the files in `mask`.
    Change { by: usize, path: usize, mask: u8 },
    /// `by` writes the files in `mask` (at least one), then reports the edit.
    Write { by: usize, mask: u8 },
    /// A between-step ask for `by`.
    Between { by: usize },
}

fn files(mask: u8) -> Vec<String> {
    FILES
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, file)| (*file).to_owned())
        .collect()
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let step = prop_oneof![
        1 => (0..3usize, 0..4usize, 0..16u8)
            .prop_map(|(by, path, mask)| Step::Change { by, path, mask }),
        3 => (0..3usize, 1..16u8).prop_map(|(by, mask)| Step::Write { by, mask }),
        1 => (0..3usize).prop_map(|by| Step::Between { by }),
    ];
    prop::collection::vec(step, 1..40)
}

fn check(steps: &[Step]) -> Result<(), TestCaseError> {
    let mut state = ready();
    // (session, notice) pairs the event stream shows as told.
    let mut told: BTreeSet<(String, String)> = BTreeSet::new();
    for (i, step) in steps.iter().enumerate() {
        let now = 100 + 10 * i as u64;
        let id = format!("c{i}");
        let events = match step {
            Step::Change { by, path, mask } => {
                change(
                    &mut state,
                    &id,
                    SESSIONS[*by],
                    FILES[*path],
                    files(*mask),
                    now,
                );
                Vec::new()
            }
            Step::Between { by } => {
                let between = Command::BetweenSteps {
                    session_id: SESSIONS[*by].into(),
                    stops: None,
                    prompt_id: None,
                };
                decided(&mut state, &id, between, now).1
            }
            Step::Write { by, mask } => {
                let me = SESSIONS[*by];
                let paths = files(*mask);
                // Other sessions' notices that list a written file, as
                // stored: the invariant's input, not its answer.
                let listing: Vec<String> = state
                    .interface_notices()
                    .values()
                    .flatten()
                    .filter(|n| n.by_session.as_deref() != Some(me))
                    .filter(|n| n.dependents.iter().any(|d| paths.contains(d)))
                    .map(|n| n.notice_id.clone())
                    .collect();
                let was_told = |notice: &String| told.contains(&(me.to_owned(), notice.clone()));
                let (outcome, events) = write(&mut state, &id, me, &paths, now);
                match outcome {
                    Outcome::Admitted { lease } => {
                        if let Some(untold) = listing.iter().find(|n| !was_told(n)) {
                            return Err(TestCaseError::fail(format!(
                                "step {i}: {me} wrote {paths:?}, listed by {untold}, untold"
                            )));
                        }
                        observed(
                            &mut state,
                            &format!("{id}-done"),
                            me,
                            paths,
                            Some(lease.lease_id),
                            now,
                        );
                    }
                    Outcome::InterfaceHeld { changes } => {
                        let Some(Event::InterfaceNoticesTold { notice_ids, .. }) = events.first()
                        else {
                            return Err(TestCaseError::fail(format!(
                                "held, nothing told: {events:?}"
                            )));
                        };
                        prop_assert!(!changes.is_empty());
                        for notice in notice_ids {
                            prop_assert!(
                                listing.contains(notice),
                                "held for {notice}, listing none of {paths:?}"
                            );
                            prop_assert!(!was_told(notice), "held again for {notice}, told before");
                        }
                        for change in &changes {
                            prop_assert!(change.affected.iter().all(|path| paths.contains(path)));
                        }
                    }
                    other => return Err(TestCaseError::fail(format!("step {i}: {other:?}"))),
                }
                events
            }
        };
        for event in &events {
            if let Event::InterfaceNoticesTold {
                session_id,
                notice_ids,
                ..
            }
            | Event::InterfaceAlerted {
                session_id,
                notice_ids,
            } = event
            {
                told.extend(notice_ids.iter().map(|id| (session_id.clone(), id.clone())));
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/interface_hold.txt"
        )))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn no_write_to_a_listed_file_is_admitted_before_its_session_is_told(steps in steps()) {
        check(&steps)?;
    }
}
