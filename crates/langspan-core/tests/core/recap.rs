//! Remembered notes, scan outcomes and the history of a definition.
use crate::records;

use langspan_core::{Command, Event, Outcome, State, ToolResult, apply, decide};
use records::{Brief, Remember, run};

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob"])
}

fn edited(state: &mut State, session: &str, path: &str, now: u64) {
    run(
        state,
        &format!("o-{session}-{now}"),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{now}"),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec![path.into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        now,
    );
}

fn remember(
    state: &mut State,
    id: &str,
    author: Option<&str>,
    text: &str,
    paths: &[&str],
) -> Outcome {
    run(
        state,
        id,
        Remember {
            author: author.map(str::to_owned),
            paths: paths.iter().map(|path| (*path).into()).collect(),
            ..Remember::default()
        }
        .of("work", text),
        5,
    )
}

fn notes_for(state: &mut State, session: &str, id: &str) -> Vec<String> {
    match run(
        state,
        id,
        Brief {
            max_peers: 4,
            deliver: true,
            ..Brief::default()
        }
        .of(session),
        50,
    ) {
        Outcome::Briefing { briefing } => {
            briefing.notes.into_iter().map(|note| note.text).collect()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_note_reaches_sessions_it_concerns_and_survives_a_restart_until_forgotten() {
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 10);
    edited(&mut state, "bob", "docs/guide.md", 10);
    remember(
        &mut state,
        "n-file",
        Some("bob"),
        "api.rs is generated; edit api.tmpl",
        &["src/api.rs"],
    );
    remember(
        &mut state,
        "n-all",
        None,
        "Release freeze until Friday",
        &[],
    );
    assert_eq!(
        notes_for(&mut state, "alice", "b1"),
        [
            "Release freeze until Friday",
            "api.rs is generated; edit api.tmpl"
        ]
    );
    assert_eq!(
        notes_for(&mut state, "bob", "b2"),
        ["Release freeze until Friday"]
    );

    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    assert_eq!(
        state.notes()["work"].len(),
        2,
        "remembered across a restart"
    );
    let forgotten = run(
        &mut state,
        "f1",
        Command::Forget {
            workspace_id: "work".into(),
            note_id: "n-all".into(),
        },
        1,
    );
    assert!(matches!(
        forgotten,
        Outcome::Forgotten { removed: true, .. }
    ));
    let again = decide(
        &state,
        &Command::Forget {
            workspace_id: "work".into(),
            note_id: "n-all".into(),
        },
        "f2",
        2,
    );
    assert!(again.events.is_empty());
    assert!(matches!(
        again.outcome,
        Outcome::Forgotten { removed: false, .. }
    ));
    assert_eq!(state.notes()["work"][0].note_id, "n-file");
}

#[test]
fn notes_are_bounded_single_line_and_validated() {
    let mut state = ready();
    for (text, paths) in [
        ("", vec![]),
        ("two\nlines", vec![]),
        (&"x".repeat(401)[..], vec![]),
        ("ok", vec!["../escape"]),
        ("ok", vec!["a", "b", "c", "d", "e", "f", "g", "h", "i"]),
    ] {
        let outcome = remember(&mut state, "bad", None, text, &paths);
        assert!(
            matches!(outcome, Outcome::Error { .. }),
            "{text:?} {paths:?}"
        );
    }
    assert!(matches!(
        remember(&mut state, "bad", Some("nobody"), "ok", &[]),
        Outcome::Error { .. }
    ));
    for index in 0..70 {
        remember(
            &mut state,
            &format!("n{index}"),
            None,
            &format!("note {index}"),
            &[],
        );
    }
    assert_eq!(state.notes()["work"].len(), 64);
    assert_eq!(state.notes()["work"][0].text, "note 69", "newest kept");
}

#[test]
fn a_failed_scan_is_recorded_once_and_cleared_by_a_complete_one() {
    let mut state = ready();
    let scan = |failure: Option<&str>| Command::ObserveScan {
        workspace_id: "work".into(),
        failure: failure.map(str::to_owned),
        coverage: None,
    };
    assert!(
        decide(&state, &scan(None), "s0", 1).events.is_empty(),
        "nothing to clear"
    );
    assert_eq!(
        decide(&state, &scan(Some("file-count bound exceeded")), "s1", 2)
            .events
            .len(),
        1
    );
    run(&mut state, "s1", scan(Some("file-count bound exceeded")), 2);
    assert!(
        decide(&state, &scan(Some("file-count bound exceeded")), "s2", 3)
            .events
            .is_empty(),
        "the same failure again is the same fact"
    );
    assert_eq!(
        decide(&state, &scan(Some("a different reason")), "s3", 4)
            .events
            .len(),
        1
    );
    assert_eq!(
        state.scan_failures()["work"].detail,
        "file-count bound exceeded"
    );
    run(&mut state, "s4", scan(None), 5);
    assert!(!state.scan_failures().contains_key("work"));
    let long = "x\n".repeat(400);
    run(&mut state, "s5", scan(Some(&long)), 6);
    let detail = &state.scan_failures()["work"].detail;
    assert!(detail.len() <= 200 && !detail.contains('\n'));
}

#[test]
fn a_partial_scan_shows_its_coverage_until_a_scan_versions_everything() {
    let mut state = ready();
    let partial = langspan_core::ScanCoverage {
        omitted: 900,
        too_large: 1,
        too_large_paths: vec!["assets/video.bin".into()],
        ..Default::default()
    };
    let scan = |failure: Option<&str>, coverage: Option<langspan_core::ScanCoverage>| {
        Command::ObserveScan {
            workspace_id: "work".into(),
            failure: failure.map(str::to_owned),
            coverage,
        }
    };
    run(&mut state, "c1", scan(None, Some(partial.clone())), 1);
    assert_eq!(state.scan_coverage().get("work"), Some(&partial));
    assert!(
        decide(&state, &scan(None, Some(partial.clone())), "c2", 2)
            .events
            .is_empty(),
        "the same coverage again is the same fact"
    );
    run(&mut state, "c3", scan(Some("deadline elapsed"), None), 3);
    assert_eq!(state.scan_coverage().get("work"), Some(&partial));
    run(&mut state, "c4", scan(None, Some(Default::default())), 4);
    assert_eq!(state.scan_coverage().get("work"), None);
    let too_many = langspan_core::ScanCoverage {
        too_large: 20,
        too_large_paths: (0..9).map(|i| format!("f{i}")).collect(),
        ..Default::default()
    };
    assert!(matches!(
        decide(&state, &scan(None, Some(too_many)), "c5", 5).outcome,
        Outcome::Error { .. }
    ));
}

use langspan_core::{InterfaceChange, InterfaceNotice, Message, Recipient, Stamp};

const MINUTE: u64 = 60_000;

fn change(change: &str, before: Option<&str>, after: Option<&str>) -> InterfaceChange {
    records::Change {
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
        ..records::Change::default()
    }
    .of("save", "function", change)
}

fn notice(
    id: &str,
    path: &str,
    by: Option<&str>,
    at_ms: u64,
    generation: u64,
    changes: Vec<InterfaceChange>,
) -> Event {
    Event::InterfaceChanged {
        notice: InterfaceNotice {
            notice_id: id.into(),
            workspace_id: "work".into(),
            path: path.into(),
            changes,
            dependents: Vec::new(),
            elsewhere: Vec::new(),
            by_session: by.map(str::to_owned),
            at_ms,
            generation,
        },
    }
}

fn stamp(at_ms: Option<u64>) -> Option<Stamp> {
    at_ms.map(|at_ms| Stamp {
        at_ms,
        generation: 1,
    })
}

fn note(id: &str, text: &str, paths: &[&str], at_ms: Option<u64>) -> Event {
    Event::Remembered {
        note: records::Note {
            author: Some("alice".into()),
            paths: paths.iter().map(|path| (*path).into()).collect(),
            ..records::Note::default()
        }
        .of(id, "work", text),
        at: stamp(at_ms),
    }
}

fn message(id: &str, text: &str, paths: &[&str], at_ms: Option<u64>) -> Event {
    Event::MessageSent {
        message: Message {
            message_id: id.into(),
            workspace_id: "work".into(),
            from: Some("bob".into()),
            to: Recipient::Everyone {},
            text: text.into(),
            paths: paths.iter().map(|path| (*path).into()).collect(),
            acknowledged: Vec::new(),
            retracted: false,
            remote: Default::default(),
            sender_source: None,
        },
        at_ms,
        generation: at_ms.map(|_| 1),
    }
}

#[test]
fn an_added_export_is_recorded_for_history_but_never_held_for_briefings() {
    let mut state = ready();
    let held = |state: &State| -> Vec<String> {
        state
            .interface_notices()
            .get("work")
            .into_iter()
            .flatten()
            .map(|notice| notice.notice_id.clone())
            .collect()
    };
    let changed = notice(
        "n1",
        "src/store.rs",
        Some("alice"),
        MINUTE,
        1,
        vec![change(
            "signature_changed",
            Some("fn save()"),
            Some("fn save(a: u8)"),
        )],
    );
    apply(&mut state, &changed).unwrap();
    let added = notice(
        "n2",
        "src/store.rs",
        Some("alice"),
        2 * MINUTE,
        1,
        vec![change("added", None, Some("fn save2()"))],
    );
    apply(&mut state, &added).unwrap();
    assert_eq!(held(&state), ["n1"]);
    let mixed = notice(
        "n3",
        "src/store.rs",
        Some("alice"),
        3 * MINUTE,
        1,
        vec![
            change("removed", Some("fn save(a: u8)"), None),
            change("added", None, Some("fn store(a: u8)")),
        ],
    );
    apply(&mut state, &mixed).unwrap();
    assert_eq!(held(&state), ["n3"]);
    let kept = &state.interface_notices()["work"][0].changes;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].change, "removed");
    for bad in [
        change("added", None, None),
        change("added", Some("fn a()"), Some("fn b()")),
    ] {
        let event = notice("n4", "src/store.rs", None, 4 * MINUTE, 1, vec![bad]);
        assert!(apply(&mut state.clone(), &event).is_err());
    }
}

#[test]
fn notes_and_messages_are_recorded_with_the_time_they_were_made() {
    let mut state = ready();
    let now = |at_ms| {
        Some(Stamp {
            at_ms,
            generation: 1,
        })
    };
    let decision = decide(
        &state,
        &Command::Remember {
            workspace_id: "work".into(),
            author: None,
            text: "keep save synchronous".into(),
            paths: vec!["src/store.rs".into()],
            symbol: None,
            tags: Vec::new(),
        },
        "r1",
        42,
    );
    match decision.events.as_slice() {
        [Event::Remembered { at, .. }] => assert_eq!(*at, now(42)),
        other => panic!("{other:?}"),
    }
    for event in &decision.events {
        apply(&mut state, event).unwrap();
    }
    let decision = decide(
        &state,
        &Command::SendMessage {
            workspace_id: "work".into(),
            from: Some("alice".into()),
            to: None,
            text: "save changed".into(),
            paths: vec!["src/store.rs".into()],
            to_paths: Vec::new(),
            to_symbol: None,
            sender_source: None,
            now: false,
        },
        "m1",
        43,
    );
    match decision.events.as_slice() {
        [
            Event::MessageSent {
                at_ms, generation, ..
            },
        ] => assert_eq!((*at_ms, *generation), (Some(43), Some(1))),
        other => panic!("{other:?}"),
    }
    apply(&mut state, &note("old", "no time", &[], None)).unwrap();
    apply(&mut state, &message("m0", "no time", &[], None)).unwrap();
}
