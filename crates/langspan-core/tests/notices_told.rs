//! Which interface notices a session was told, as its hooks report it
//! (issue #214).
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    Briefing, Command, Event, NoticeVia, Outcome, State, ToolResult, apply, decide,
};
use records::{Brief, Change};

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

/// Bob changes `save` in `src/store.rs`, which `dependents` mention.
fn notice(state: &mut State, id: &str, dependents: &[&str], now: u64) {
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
            dependents: dependents.iter().map(|path| (*path).into()).collect(),
        },
        now,
    );
}

/// A hook's briefing, delivered: it records no notice itself.
fn brief(state: &mut State, id: &str, now: u64) -> Briefing {
    let (outcome, events) = run(
        state,
        id,
        Brief {
            max_peers: 8,
            deliver: true,
            mid_turn: true,
            ..Brief::default()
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
        Command::InterfaceShown {
            session_id: "alice".into(),
            notice_ids: notice_ids.iter().map(|id| (*id).into()).collect(),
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

/// By a hold, or by the watcher of an earlier build that wrote the log.
#[test]
fn a_notice_told_outside_a_briefing_is_left_out_of_the_next_one() {
    for via in [NoticeVia::Admission, NoticeVia::BetweenSteps] {
        let mut state = ready();
        edited(&mut state, "alice", "src/api.rs", 1_000);
        notice(&mut state, "n1", &["src/api.rs"], 2_000);
        let mut untold = state.clone();
        let event = Event::InterfaceNoticesTold {
            session_id: "alice".into(),
            notice_ids: vec!["n1".into()],
            via,
        };
        apply(&mut state, &event).unwrap();
        let briefing = brief(&mut state, "b1", 4_000);
        assert!(briefing.interface_changes.is_empty(), "{briefing:?}");
        assert_eq!(brief(&mut untold, "b1", 4_000).interface_changes.len(), 1);
    }
}

#[test]
fn a_shown_report_names_one_to_four_valid_notices_of_a_current_session() {
    let mut state = ready();
    let ask = |session: &str, ids: Vec<String>| Command::InterfaceShown {
        session_id: session.into(),
        notice_ids: ids,
    };
    for (command, code) in [
        (ask("alice", Vec::new()), "invalid_told"),
        (
            ask("alice", (0..5).map(|n| format!("n{n}")).collect()),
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
    notice(&mut state, "n1", &["src/api.rs"], 2_000);
    let decision = decide(
        &state,
        &Brief {
            max_peers: 8,
            deliver: true,
            mcp: true,
            ..Brief::default()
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
/// recorded as told once, however often the hook reports it, and the recap
/// names it as the notice's recipient.
#[test]
fn a_prompt_after_claiming_a_dependent_file_records_one_delivery_and_names_the_recipient() {
    let mut state = ready();
    edited(&mut state, "alice", "src/api.rs", 1_000);
    notice(&mut state, "n1", &["src/api.rs"], 2_000);
    let briefing = brief(&mut state, "b1", 3_000);
    let ids = briefing.interface_notice_ids.clone();
    assert_eq!(ids.len(), 1, "{briefing:?}");
    let first = shown(&mut state, "s1", &[&ids[0]], 3_100);
    assert_eq!(told(&first).len(), 1, "{first:?}");
    let again = shown(&mut state, "s2", &[&ids[0]], 3_200);
    assert!(told(&again).is_empty(), "{again:?}");
    let (outcome, _) = run(
        &mut state,
        "r1",
        Command::Recap {
            workspace_id: "main".into(),
            tag: None,
            since: None,
        },
        4_000,
    );
    let Outcome::Recap { recap } = outcome else {
        panic!("not a recap")
    };
    assert_eq!(
        recap.notice_recipients,
        vec![langspan_core::NoticeRecipient {
            notice_id: ids[0].clone(),
            session_id: "alice".into(),
            via: NoticeVia::Briefing,
        }]
    );
}
