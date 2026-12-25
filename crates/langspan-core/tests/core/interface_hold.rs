//! The interface hold (issues #881 and #917): no host write that uses a name
//! an interface notice changed is admitted from a session not yet told of
//! that notice. The refusal tells it, so the retry is admitted.
//!
//! The property runs generated sequences of interface changes to two names,
//! writes calling some of them by three sessions over
//! four files. It checks the invariant against the event stream alone: each
//! admitted write using a name another session's notice changed comes after an `interface_notices_told` or
//! `interface_alerted` of that notice to the writer. It also checks that a
//! hold names only such notices, not told before. A failing case is saved under
//! `proptest-regressions/interface_hold.txt`.

use crate::records;

use langspan_core::{
    Command, Event, NoticeVia, Outcome, State, ToolIdentity, ToolResult, apply, decide,
};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestCaseError};
use records::{BriefPrepared, Change};
use std::collections::BTreeSet;

const SESSIONS: [&str; 3] = ["s0", "s1", "s2"];
const FILES: [&str; 4] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"];
const NAMES: [&str; 2] = ["save", "load"];

fn decided(state: &mut State, id: &str, command: Command, now: u64) -> (Outcome, Vec<Event>) {
    let decision = decide(state, &command, id, now);
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    (decision.outcome, decision.events)
}

fn ready() -> State {
    records::ready_with("main", "/repos/app", &SESSIONS)
}

/// `by` edits `path`, changing `name`.
fn change(state: &mut State, id: &str, (by, path, name): (&str, &str, &str), now: u64) {
    observed(state, &format!("e-{id}"), by, vec![path.into()], None, now);
    let (outcome, _) = decided(
        state,
        id,
        Command::ObserveInterface {
            workspace_id: "main".into(),
            path: path.into(),
            changes: vec![
                Change {
                    before: Some(format!("fn {name}(x: &Item)")),
                    after: Some(format!("fn {name}(x: &Item, sync: bool)")),
                    ..Change::default()
                }
                .of(name, "function", "signature_changed"),
            ],
            unwatched: false,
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

/// A host's edit of `paths` by `by`, whose text calls `called`, asking
/// admission.
fn write(
    state: &mut State,
    id: &str,
    (by, paths, called): (&str, &[String], &[String]),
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
            whole_file: Vec::new(),
            called: called.to_vec(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        },
        now,
    )
}

#[test]
fn a_write_using_a_changed_name_is_held_once_and_its_retry_is_admitted() {
    let mut state = ready();
    change(&mut state, "n1", ("s0", "src/a.rs", "save"), 10);
    let paths = ["src/c.rs".to_owned()];
    let calls = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let (outcome, _) = write(&mut state, "load", ("s1", &paths, &calls(&["load"])), 20);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    let (outcome, _) = write(&mut state, "own", ("s0", &paths, &calls(&["save"])), 30);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");

    let (held, events) = write(
        &mut state,
        "held",
        ("s1", &paths, &calls(&["load", "save"])),
        40,
    );
    let Outcome::InterfaceHeld { changes } = held else {
        panic!("{held:?}");
    };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].changes[0].name, "save");
    assert_eq!(changes[0].path, "src/a.rs");
    assert_eq!(changes[0].by_session.as_deref(), Some("s0"));
    assert_eq!(changes[0].affected, ["src/c.rs"]);
    assert!(
        matches!(
            events.as_slice(),
            [Event::InterfaceNoticesTold { notice_ids, via: NoticeVia::Admission, .. }]
                if notice_ids == &["n1"]
        ),
        "{events:?}"
    );
    assert!(!state.leases().contains_key("held"));
    let (outcome, _) = write(&mut state, "retry", ("s1", &paths, &calls(&["save"])), 50);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    let (outcome, _) = write(&mut state, "third", ("s2", &paths, &calls(&["save"])), 55);
    assert!(
        matches!(outcome, Outcome::InterfaceHeld { .. }),
        "{outcome:?}"
    );

    for called in [vec![String::new()], vec!["a\nb".to_owned()]] {
        let (outcome, _) = write(&mut state, "bad", ("s2", &paths, &called), 60);
        assert!(
            matches!(&outcome, Outcome::Error { code, .. } if code == "invalid_called"),
            "{outcome:?}"
        );
    }
}

/// Issue #917: a session whose briefing showed another worktree's change in
/// flight, by its new signature, was told of that change. Its write calling
/// the name is admitted; a session never briefed is held.
#[test]
fn a_change_told_in_flight_holds_no_write() {
    let mut state = ready();
    decided(
        &mut state,
        "w-tree",
        Command::WorkspaceRegister {
            workspace_id: "tree".into(),
            root: "/repos/app-tree".into(),
        },
        0,
    );
    for id in ["main", "tree"] {
        decided(
            &mut state,
            &format!("g-{id}"),
            Command::ObserveWorkspaceGit {
                workspace_id: id.into(),
                repository_id: "repo-app".into(),
                branch_ref: Some(format!("refs/heads/{id}")),
            },
            0,
        );
    }
    decided(&mut state, "r-t0", records::session("t0", "tree"), 0);
    observed(&mut state, "e-t0", "t0", vec!["src/a.rs".into()], None, 10);
    let signature = "fn save(x: &Item, sync: bool)";
    let (outcome, _) = decided(
        &mut state,
        "n1",
        Command::ObserveInterface {
            workspace_id: "tree".into(),
            path: "src/a.rs".into(),
            changes: vec![
                Change {
                    before: Some("fn save(x: &Item)".into()),
                    after: Some(signature.into()),
                    ..Change::default()
                }
                .of("save", "function", "signature_changed"),
            ],
            unwatched: false,
        },
        20,
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    observed(&mut state, "e-s1", "s1", vec!["src/c.rs".into()], None, 30);
    let (outcome, events) = decided(
        &mut state,
        "b1",
        BriefPrepared {
            max_peers: 8,
            deliver: true,
            inflight: vec![langspan_core::InflightSymbol {
                workspace_id: "tree".into(),
                path: "src/a.rs".into(),
                name: "save".into(),
                kind: "function".into(),
                signature: signature.into(),
                mentioned_in: vec!["src/c.rs".into()],
                renamed_from: None,
            }],
            ..BriefPrepared::default()
        }
        .of("s1"),
        40,
    );
    assert!(
        matches!(&outcome, Outcome::Briefing { briefing } if briefing.inflight.len() == 1),
        "{outcome:?}"
    );
    assert!(
        events.iter().any(|event| matches!(event,
            Event::InterfaceNoticesTold { session_id, notice_ids, via: NoticeVia::Briefing, .. }
                if session_id == "s1" && notice_ids == &["n1"])),
        "{events:?}"
    );
    let paths = ["src/d.rs".to_owned()];
    let called = ["save".to_owned()];
    let (outcome, _) = write(&mut state, "w1", ("s1", &paths, &called), 50);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    let (outcome, _) = write(&mut state, "w2", ("s2", &paths, &called), 60);
    assert!(
        matches!(&outcome, Outcome::InterfaceHeld { changes }
            if changes.iter().any(|c| c.path == "src/a.rs" && c.by_session.as_deref() == Some("t0"))),
        "{outcome:?}"
    );
}

/// A briefing can carry more notices than its hook's capped text shows. Only
/// the ones the hook reports as shown are told: the other holds a write.
#[test]
fn a_notice_the_briefings_text_left_out_still_holds_a_write() {
    let mut state = ready();
    let files = vec!["src/b.rs".to_owned(), "src/c.rs".to_owned()];
    observed(&mut state, "e-s1", "s1", files, None, 10);
    change(&mut state, "n1", ("s0", "src/a.rs", "save"), 20);
    change(&mut state, "n2", ("s0", "src/d.rs", "load"), 20);
    let brief = BriefPrepared {
        max_peers: 8,
        deliver: true,
        mentioned: records::BriefPrepared::mentioned(&[
            ("save", &["src/b.rs"]),
            ("load", &["src/c.rs"]),
        ]),
        ..BriefPrepared::default()
    };
    let (outcome, events) = decided(&mut state, "b1", brief.of("s1"), 30);
    assert!(
        matches!(&outcome, Outcome::Briefing { briefing } if briefing.interface_notice_ids.len() == 2),
        "{outcome:?}"
    );
    let told = |event: &Event| matches!(event, Event::InterfaceNoticesTold { .. });
    assert!(!events.iter().any(told), "{events:?}");
    let shown = Command::ConfirmTold {
        session_id: "s1".into(),
        keys: Vec::new(),
        notice_ids: vec!["n1".into()],
        names: ["save".into()].into(),
    };
    decided(&mut state, "shown", shown, 40);
    let mut admitted = |id: &str, path: &str, called: &str, now: u64| {
        let write = write(
            &mut state,
            id,
            ("s1", &[path.into()], &[called.into()]),
            now,
        );
        matches!(write.0, Outcome::Admitted { .. })
    };
    assert!(admitted("w1", "src/b.rs", "save", 50));
    assert!(!admitted("w2", "src/c.rs", "load", 60));
}

fn many(state: &mut State, id: &str, path: &str, names: std::ops::Range<usize>, now: u64) {
    observed(
        state,
        &format!("e-{id}"),
        "s0",
        vec![path.into()],
        None,
        now,
    );
    let changes = names.map(|n| {
        Change {
            before: Some(format!("fn step{n}()")),
            after: Some(format!("fn step{n}(n: u8)")),
            ..Change::default()
        }
        .of(format!("step{n}"), "function", "signature_changed")
    });
    let command = Command::ObserveInterface {
        workspace_id: "main".into(),
        path: path.into(),
        changes: changes.collect(),
        unwatched: false,
    };
    let (outcome, _) = decided(state, id, command, now);
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
}

#[test]
fn a_write_using_two_hundred_changed_names_of_a_file_is_refused_once() {
    let mut state = ready();
    many(&mut state, "p0", "src/a.rs", 0..150, 10);
    many(&mut state, "p1", "src/a.rs", 150..300, 11);
    let called: Vec<String> = (0..200).map(|n| format!("step{n}")).collect();
    let paths = ["src/c.rs".to_owned()];
    let (held, _) = write(&mut state, "w0", ("s1", &paths, &called), 20);
    let Outcome::InterfaceHeld { changes } = held else {
        panic!("{held:?}");
    };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].changes.len() + changes[0].more as usize, 300);
    assert!((changes[0].changes.iter()).all(|change| called.contains(&change.name)));
    let (outcome, _) = write(&mut state, "w1", ("s1", &paths, &called), 21);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    let (outcome, _) = write(&mut state, "w2", ("s1", &paths, &["step299".into()]), 22);
    assert!(
        matches!(outcome, Outcome::InterfaceHeld { .. }),
        "nobody told it of step299: {outcome:?}"
    );
}

#[test]
fn a_change_that_a_briefing_had_no_room_for_is_still_owed() {
    let mut state = ready();
    many(&mut state, "p0", "src/a.rs", 0..20, 10);
    let shown = Command::ConfirmTold {
        session_id: "s1".into(),
        keys: Vec::new(),
        notice_ids: vec!["p0".into()],
        names: (0..5).map(|n| format!("step{n}")).collect(),
    };
    decided(&mut state, "shown", shown, 11);
    let paths = ["src/c.rs".to_owned()];
    let (outcome, _) = write(&mut state, "w0", ("s1", &paths, &["step2".into()]), 12);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    let (outcome, _) = write(&mut state, "w1", ("s1", &paths, &["step19".into()]), 13);
    assert!(
        matches!(outcome, Outcome::InterfaceHeld { .. }),
        "the briefing only counted step19: {outcome:?}"
    );
}

#[test]
fn a_file_with_many_changes_takes_one_place_and_leaves_an_older_notice_its_own() {
    const HOUR: u64 = 60 * 60 * 1000;
    let mut state = ready();
    change(&mut state, "old", ("s0", "src/b.rs", "save"), 10);
    for page in 0..40 {
        let id = format!("p{page}");
        many(
            &mut state,
            &id,
            "src/a.rs",
            page * 16..(page + 1) * 16,
            HOUR,
        );
    }
    let held: Vec<(&str, usize)> = (state.interface_notices()["main"].iter())
        .map(|notice| (notice.path.as_str(), notice.changes.len()))
        .collect();
    assert_eq!(held, [("src/a.rs", 640), ("src/b.rs", 1)]);
}

#[test]
fn a_function_and_a_type_of_one_name_are_two_changes() {
    let mut state = ready();
    observed(&mut state, "e", "s0", vec!["src/a.rs".into()], None, 10);
    for (id, kind) in [("n1", "function"), ("n2", "type")] {
        let removed = Change::default().of("open", kind, "removed");
        let command = Command::ObserveInterface {
            workspace_id: "main".into(),
            path: "src/a.rs".into(),
            changes: vec![removed],
            unwatched: false,
        };
        decided(&mut state, id, command, 11);
    }
    let kinds: Vec<&str> = (state.interface_notices()["main"].iter())
        .flat_map(|notice| notice.changes.iter().map(|change| change.kind.as_str()))
        .collect();
    assert_eq!(kinds, ["type", "function"]);
}

#[derive(Debug, Clone)]
enum Step {
    /// `by` changes `NAMES[name]` in `path`.
    Change { by: usize, path: usize, name: usize },
    /// `by` writes the files in `mask` (at least one), using the names in
    /// `calls`, then reports the edit.
    Write { by: usize, mask: u8, calls: u8 },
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
        1 => (0..3usize, 0..4usize, 0..2usize)
            .prop_map(|(by, path, name)| Step::Change { by, path, name }),
        3 => (0..3usize, 1..16u8, 0..4u8).prop_map(|(by, mask, calls)| Step::Write { by, mask, calls }),
    ];
    prop::collection::vec(step, 1..40)
}

fn check(steps: &[Step]) -> Result<(), TestCaseError> {
    let mut state = ready();
    let mut told: BTreeSet<(String, String, String)> = BTreeSet::new();
    for (i, step) in steps.iter().enumerate() {
        let now = 100 + 10 * i as u64;
        let id = format!("c{i}");
        let events = match step {
            Step::Change { by, path, name } => {
                change(
                    &mut state,
                    &id,
                    (SESSIONS[*by], FILES[*path], NAMES[*name]),
                    now,
                );
                Vec::new()
            }
            Step::Write { by, mask, calls } => {
                let me = SESSIONS[*by];
                let paths = files(*mask);
                let called: Vec<String> = NAMES
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| calls & (1 << i) != 0)
                    .map(|(_, name)| (*name).to_owned())
                    .collect();
                let listing: Vec<(String, String)> = state
                    .interface_notices()
                    .values()
                    .flatten()
                    .filter(|n| n.by_session.as_deref() != Some(me))
                    .flat_map(|n| {
                        n.changes
                            .iter()
                            .map(|c| (n.notice_id.clone(), c.name.clone()))
                    })
                    .filter(|(_, name)| called.contains(name))
                    .collect();
                let was_told = |(notice, name): &(String, String)| {
                    told.contains(&(me.to_owned(), notice.clone(), name.clone()))
                };
                let (outcome, events) = write(&mut state, &id, (me, &paths, &called), now);
                match outcome {
                    Outcome::Admitted { lease } => {
                        if let Some(untold) = listing.iter().find(|n| !was_told(n)) {
                            return Err(TestCaseError::fail(format!(
                                "step {i}: {me} wrote {paths:?} using {called:?}, untold of {untold:?}"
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
                                listing.iter().any(|of| of.0 == *notice && !was_told(of)),
                                "held for {notice}, which has nothing untold of {called:?}"
                            );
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
                names,
                ..
            }
            | Event::InterfaceAlerted {
                session_id,
                notice_ids,
                names,
            } = event
            {
                for id in notice_ids {
                    let of = |name: &String| (session_id.clone(), id.clone(), name.clone());
                    told.extend(names.iter().map(of));
                }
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
    fn no_write_using_a_changed_name_is_admitted_untold(steps in steps()) {
        check(&steps)?;
    }
}
