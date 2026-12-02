//! A tripwire note (roadmap B12): a note tagged `tripwire` is told to a
//! session when it has written a file the note names, not before, once per
//! session, and never to the session that recorded it.
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    Briefing, Command, Event, FileState, Lease, LeaseStatus, NoteAnchor, ObservedFile, Outcome,
    PathRegions, Region, SourceOrigin, State, ToolResult, apply, decide,
};
use records::Brief;

fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    let decision = decide(state, &command, id, now);
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    assert!(
        !matches!(decision.outcome, Outcome::Error { .. }),
        "{:?}",
        decision.outcome
    );
    decision.outcome
}

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "main".into(),
            root: "/repos/app".into(),
        },
        0,
    );
    for session in ["alice", "bob", "carol"] {
        run(
            &mut state,
            &format!("s-{session}"),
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

fn remember(state: &mut State, tags: &[&str]) {
    run(
        state,
        "note-7",
        Command::Remember {
            workspace_id: "main".into(),
            author: Some("alice".into()),
            text: "Token checks must stay constant-time.".into(),
            paths: vec!["src/auth.rs".into()],
            symbol: None,
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
        },
        10,
    );
}

fn edit(state: &mut State, session: &str, path: &str, now: u64) {
    run(
        state,
        &format!("o-{session}-{now}"),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{session}-{now}"),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec![path.into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        now,
    );
}

fn read(state: &mut State, session: &str, path: &str, now: u64) {
    run(
        state,
        &format!("r-{session}-{now}"),
        Command::ObserveSource {
            session_id: session.into(),
            files: vec![ObservedFile {
                path: path.into(),
                state: FileState::Present {
                    digest: "1".repeat(64),
                    kind: Default::default(),
                },
            }],
            origin: SourceOrigin::Read,
        },
        now,
    );
}

fn mid_turn(state: &mut State, session: &str, now: u64) -> Briefing {
    match run(
        state,
        &format!("b-{session}-{now}"),
        Brief {
            max_peers: 8,
            deliver: true,
            mid_turn: true,
            changes_only: true,
            ..Brief::default()
        }
        .of(session),
        now,
    ) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_tripwire_fires_on_the_first_write_of_each_other_session_only() {
    let mut state = ready();
    remember(&mut state, &["tripwire"]);
    // Not told before a write, not even to a session that reads the file.
    read(&mut state, "bob", "src/auth.rs", 20);
    assert!(mid_turn(&mut state, "bob", 21).notes.is_empty());
    edit(&mut state, "bob", "src/auth.rs", 30);
    let fired = mid_turn(&mut state, "bob", 31);
    assert_eq!(fired.notes.len(), 1, "{fired:?}");
    assert_eq!(fired.notes[0].note_id, "note-7");
    // Once per session per note.
    edit(&mut state, "bob", "src/auth.rs", 40);
    assert!(mid_turn(&mut state, "bob", 41).notes.is_empty());
    // Every other session gets its own first time.
    edit(&mut state, "carol", "src/auth.rs", 50);
    assert_eq!(mid_turn(&mut state, "carol", 51).notes.len(), 1);
    // The session that recorded it is never told, even on its own write.
    edit(&mut state, "alice", "src/auth.rs", 60);
    assert!(mid_turn(&mut state, "alice", 61).notes.is_empty());
}

#[test]
fn a_tripwire_for_another_file_does_not_fire_and_a_plain_note_is_unchanged() {
    let mut state = ready();
    remember(&mut state, &["tripwire"]);
    edit(&mut state, "bob", "src/other.rs", 30);
    assert!(mid_turn(&mut state, "bob", 31).notes.is_empty());
    // A note without the tag is told to a session that only read the file.
    let mut plain = ready();
    remember(&mut plain, &[]);
    read(&mut plain, "bob", "src/auth.rs", 20);
    assert_eq!(mid_turn(&mut plain, "bob", 21).notes.len(), 1);
}

/// A lease holding the regions an edit of `path` was placed in.
fn lease(state: &mut State, id: &str, session: &str, path: &str, regions: Vec<Region>) {
    langspan_core::StatusRecord::Lease {
        key: id.into(),
        lease: Lease {
            lease_id: id.into(),
            session_id: session.into(),
            workspace_id: "main".into(),
            paths: vec![path.into()],
            generation: state.generation(),
            expires_at_ms: 1_000_000,
            status: LeaseStatus::Active,
            operation: None,
            base_unknown: Vec::new(),
            regions: vec![PathRegions {
                path: path.into(),
                digest: "0".repeat(64),
                regions,
            }],
            renamed_to: Vec::new(),
            rebased: Vec::new(),
        },
    }
    .apply(state)
    .unwrap();
}

fn symbol(name: &str) -> Region {
    Region::Symbol {
        key: vec![name.into()],
        digest: "0".repeat(64),
        start_line: 1,
        end_line: 5,
    }
}

fn edit_in(state: &mut State, session: &str, lease_id: &str, now: u64) {
    run(
        state,
        &format!("o-{session}-{now}"),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{session}-{now}"),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec!["src/auth.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: Some(lease_id.into()),
        },
        now,
    );
}

/// A tripwire on a definition fires on an edit placed in it, or one that
/// could not be placed, and not on an edit placed in another definition.
#[test]
fn a_symbol_tripwire_fires_only_on_an_edit_inside_that_definition() {
    let mut state = ready();
    let mut note = {
        remember(&mut state, &["tripwire"]);
        state.notes()["main"][0].clone()
    };
    note.anchor = Some(NoteAnchor {
        name: "verify_token".into(),
        path: Some("src/auth.rs".into()),
        kind: Some("function".into()),
        line: Some(1),
        body_digest: Some("a".repeat(64)),
    });
    let mut state = ready();
    langspan_core::StatusRecord::Note {
        key: "main".into(),
        note,
    }
    .apply(&mut state)
    .unwrap();
    lease(
        &mut state,
        "l1",
        "bob",
        "src/auth.rs",
        vec![symbol("login")],
    );
    edit_in(&mut state, "bob", "l1", 30);
    assert!(mid_turn(&mut state, "bob", 31).notes.is_empty());
    lease(
        &mut state,
        "l2",
        "bob",
        "src/auth.rs",
        vec![symbol("verify_token")],
    );
    edit_in(&mut state, "bob", "l2", 40);
    assert_eq!(mid_turn(&mut state, "bob", 41).notes.len(), 1);
    // An edit that was not placed in a definition may have changed it.
    lease(
        &mut state,
        "l3",
        "carol",
        "src/auth.rs",
        vec![Region::Lines {
            start_line: 1,
            end_line: 2,
        }],
    );
    edit_in(&mut state, "carol", "l3", 50);
    assert_eq!(mid_turn(&mut state, "carol", 51).notes.len(), 1);
}
