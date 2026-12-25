//! Which interface notices a session was told, as its hooks report it
//! (issue #214).
use crate::records;

use langspan_core::{
    Briefing, Command, Event, FileKind, FileState, NoticeVia, ObservedFile, Outcome, SourceOrigin,
    State, ToolResult, apply, decide,
};
use records::{BriefPrepared, Change};

fn run(state: &mut State, id: &str, command: Command, now: u64) -> (Outcome, Vec<Event>) {
    let (outcome, events) = records::run_events(state, id, command, now);
    records::ok(outcome.clone());
    (outcome, events)
}

fn ready() -> State {
    records::ready_with("main", "/repos/app", &["alice", "bob"])
}

fn edited(state: &mut State, session: &str, path: &str, now: u64) {
    run(
        state,
        &format!("o-{session}-{now}-{}", path.replace('/', "_")),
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

/// Bob changes `save` in `src/store.rs`, which Alice's `src/api.rs` uses.
fn notice(state: &mut State, id: &str, now: u64) {
    let path = "src/store.rs";
    edited(state, "bob", path, now - 1);
    run(
        state,
        id,
        Command::ObserveInterface {
            workspace_id: "main".into(),
            path: path.into(),
            changes: vec![
                Change {
                    before: Some("fn save(x: &Item)".into()),
                    after: Some("fn save(x: &Item, sync: bool)".into()),
                    ..Change::default()
                }
                .of("save", "function", "signature_changed"),
            ],
            unwatched: false,
        },
        now,
    );
}

/// A hook's briefing, delivered: it records no notice itself.
fn brief(state: &mut State, id: &str, now: u64) -> Briefing {
    let (outcome, events) = run(
        state,
        id,
        BriefPrepared {
            max_peers: 8,
            deliver: true,
            mid_turn: true,
            mentioned: records::BriefPrepared::mentioned(&[("save", &["src/api.rs"])]),
            ..BriefPrepared::default()
        }
        .of("alice"),
        now,
    );
    assert!(
        told(&events).is_empty(),
        "a hook reports what it showed: {events:?}"
    );
    match outcome {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

/// The hook reports the notices its rendered briefing showed.
fn shown(state: &mut State, id: &str, notice_ids: &[&str], now: u64) -> Vec<Event> {
    run(
        state,
        id,
        Command::ConfirmTold {
            session_id: "alice".into(),
            keys: Vec::new(),
            notice_ids: notice_ids.iter().map(|id| (*id).into()).collect(),
            names: ["save".into()].into(),
        },
        now,
    )
    .1
}

fn told(events: &[Event]) -> Vec<(Vec<String>, NoticeVia)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::InterfaceNoticesTold {
                notice_ids, via, ..
            } => Some((notice_ids.clone(), *via)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_notice_told_outside_a_briefing_is_left_out_of_the_next_one() {
    let via = NoticeVia::Admission;
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 1_000);
    notice(&mut state, "n1", 2_000);
    let mut untold = state.clone();
    let event = Event::InterfaceNoticesTold {
        session_id: "alice".into(),
        notice_ids: vec!["n1".into()],
        names: Default::default(),
        via,
    };
    apply(&mut state, &event).unwrap();
    let briefing = brief(&mut state, "b1", 4_000);
    assert!(briefing.interface_changes.is_empty(), "{briefing:?}");
    assert_eq!(brief(&mut untold, "b1", 4_000).interface_changes.len(), 1);
}

#[test]
fn a_file_read_long_ago_and_two_hundred_files_later_still_hears_of_a_change() {
    let mut state = ready();
    let read = |state: &mut State, path: String, now: u64| {
        let state_read = FileState::Present {
            digest: "a".repeat(64),
            kind: FileKind::Regular,
        };
        let command = Command::ObserveSource {
            session_id: "alice".into(),
            files: vec![ObservedFile {
                path: path.clone(),
                state: state_read,
            }],
            origin: SourceOrigin::Read,
        };
        run(
            state,
            &format!("read-{}", path.replace('/', "_")),
            command,
            now,
        );
    };
    read(&mut state, "src/api.rs".into(), 1_000);
    let later = 1_000 + 31 * 60_000;
    for n in 0..200 {
        read(&mut state, format!("src/other{n}.rs"), later + n);
    }
    notice(&mut state, "n1", later + 1_000);
    let briefing = brief(&mut state, "b1", later + 2_000);
    assert_eq!(briefing.interface_changes.len(), 1, "{briefing:?}");
}

#[test]
fn a_shown_report_names_one_to_four_valid_notices_of_a_current_session() {
    let mut state = ready();
    let ask = |session: &str, ids: Vec<String>| Command::ConfirmTold {
        session_id: session.into(),
        keys: Vec::new(),
        notice_ids: ids,
        names: Default::default(),
    };
    for (command, code) in [
        (
            ask("alice", (0..5).map(|n| format!("n{n}")).collect()),
            "invalid_told",
        ),
        (
            Command::AcknowledgeInterface {
                session_id: "alice".into(),
                notice_ids: Vec::new(),
                names: Default::default(),
            },
            "invalid_told",
        ),
        (ask("alice", vec!["bad id".into()]), "invalid_request_id"),
        (ask("nobody", vec!["n1".into()]), "session_not_found"),
    ] {
        let decision = decide(&state, &command, "x", 1_000);
        assert!(decision.events.is_empty());
        assert!(
            matches!(&decision.outcome, Outcome::Error { code: got, .. } if got == code),
            "{command:?}: {:?}",
            decision.outcome
        );
    }
    let four: Vec<String> = (0..4).map(|n| format!("n{n}")).collect();
    let (_, events) = run(&mut state, "ok", ask("alice", four), 1_000);
    assert_eq!(told(&events).len(), 1);
}

#[test]
fn a_briefing_asked_for_through_mcp_records_the_notices_it_told() {
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 1_000);
    notice(&mut state, "n1", 2_000);
    let decision = decide(
        &state,
        &BriefPrepared {
            max_peers: 8,
            deliver: true,
            mcp: true,
            mentioned: records::BriefPrepared::mentioned(&[("save", &["src/api.rs"])]),
            ..BriefPrepared::default()
        }
        .of("alice"),
        "b1",
        3_000,
    );
    let told = told(&decision.events);
    assert_eq!(told.len(), 1, "{:?}", decision.events);
    assert_eq!(told[0].1, NoticeVia::Briefing);
}

/// Issue #489: a session that claims a dependent file and then prompts is
/// recorded as told once, however often the hook reports it.
#[test]
fn a_prompt_after_claiming_a_dependent_file_records_one_delivery() {
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 1_000);
    notice(&mut state, "n1", 2_000);
    let briefing = brief(&mut state, "b1", 3_000);
    let ids = briefing.interface_notice_ids.clone();
    assert_eq!(ids.len(), 1, "{briefing:?}");
    let first = shown(&mut state, "s1", &[&ids[0]], 3_100);
    assert_eq!(told(&first).len(), 1, "{first:?}");
    let again = shown(&mut state, "s2", &[&ids[0]], 3_200);
    assert!(told(&again).is_empty(), "{again:?}");
}

#[test]
fn a_start_drops_the_notices_that_no_session_can_be_told_any_more() {
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 1_000);
    notice(&mut state, "n1", 2_000);
    assert_eq!(state.interface_notices()["main"].len(), 1);
    let generation = state.generation() + 1;
    apply(&mut state, &Event::Booted { generation }).unwrap();
    assert!(state.interface_notices().is_empty());
}
