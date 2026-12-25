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

fn rename(state: &mut State, name: &str) -> Vec<Event> {
    run(
        state,
        "rename",
        Command::ObserveInterface {
            workspace_id: "main".into(),
            path: "orders.rs".into(),
            unwatched: false,
            changes: vec![
                Change {
                    before: Some(format!("fn {name}()")),
                    after: Some("fn read_order()".into()),
                    after_name: Some("read_order".into()),
                    ..Change::default()
                }
                .of(name, "function", "renamed"),
            ],
        },
        2000,
    )
    .1
}

fn prompt(session: &str, summary: &str) -> Command {
    Command::SessionPrompt {
        session_id: session.into(),
        summary: summary.into(),
        line_digests: vec![],
    }
}

#[test]
fn task_rename_reaches_a_reader_once_after_confirmation_and_replays() {
    let mut state = ready();
    edited(&mut state, "bob", "orders.rs", 900);
    let mut replay = state.clone();
    let mut events = run(
        &mut state,
        "p",
        prompt("alice", "extend parse_order for refunds"),
        1000,
    )
    .1;
    events.extend(rename(&mut state, "parse_order"));
    let ask = BriefPrepared {
        max_peers: 8,
        deliver: true,
        mid_turn: true,
        changes_only: true,
        confirm: true,
        ..Default::default()
    }
    .of("alice");
    let (Outcome::Briefing { briefing }, delivery) = run(&mut state, "tool", ask, 3000) else {
        panic!()
    };
    assert_eq!(briefing.interface_notice_ids, ["rename"]);
    assert!(briefing.changed);
    let impact = &briefing.interface_changes[0];
    assert!(impact.affected.is_empty());
    assert_eq!(impact.changes[0].after_name.as_deref(), Some("read_order"));
    events.extend(delivery);
    events.extend(
        run(
            &mut state,
            "shown",
            Command::ConfirmTold {
                session_id: "alice".into(),
                keys: langspan_core::briefing_keys(&briefing),
                notice_ids: briefing.interface_notice_ids,
                names: ["parse_order".into()].into(),
            },
            3100,
        )
        .1,
    );
    for event in events {
        apply(&mut replay, &event).unwrap();
    }
    assert_eq!(state, replay);
    assert!(
        brief(&mut replay, "again", 4000)
            .interface_changes
            .is_empty()
    );
}

#[test]
fn task_rename_needs_a_whole_code_name_even_in_a_later_prompt() {
    for (name, text, expected) in [
        (
            "parse_order",
            "parse_orders pre_parse_order parse_order2 éparse_order",
            false,
        ),
        ("order", "change order", false),
        ("get", "get refunds", false),
        ("a_B", "use a_B", false),
        ("Update", "Update the README", false),
        ("order", "change `order`", true),
        ("get", "get(x)", true),
        ("parse_order", "parse_orders or api.parse_order?", true),
        ("parseOrder", "use parseOrder", true),
        ("ParseOrder", "ParseOrder drops refunds", true),
    ] {
        let mut state = ready();
        rename(&mut state, name);
        run(&mut state, "p", prompt("alice", text), 2100);
        assert_eq!(
            brief(&mut state, "b", 2200).interface_changes.len(),
            usize::from(expected),
            "{text}"
        );
        assert!(
            brief(&mut state, "late", 2001 + langspan_core::BRIEF_HORIZON_MS)
                .interface_changes
                .is_empty()
        );
    }
}

#[test]
fn task_rename_only_reaches_live_peers_with_a_recorded_task() {
    let mut state = ready();
    run(
        &mut state,
        "w2",
        records::workspace("other", "/repos/other"),
        1,
    );
    run(&mut state, "s", records::session("outside", "other"), 2);
    run(
        &mut state,
        "child",
        records::SessionRegister {
            parent: Some("bob".into()),
            ..Default::default()
        }
        .of("helper", "main"),
        3,
    );
    for id in ["bob", "helper", "outside", "alice"] {
        run(
            &mut state,
            &format!("p-{id}"),
            prompt(id, "parse_order"),
            100,
        );
    }
    edited(&mut state, "bob", "orders.rs", 1000);
    rename(&mut state, "parse_order");
    let mut ended = state.clone();
    run(
        &mut ended,
        "end",
        Command::SessionEnd {
            session_id: "alice".into(),
        },
        2100,
    );
    let sees = |state: &State, id: &str, now| {
        let ask = BriefPrepared {
            max_peers: 8,
            ..Default::default()
        }
        .of(id);
        let Outcome::Briefing { briefing } = decide(state, &ask, "peek", now).outcome else {
            panic!()
        };
        !briefing.interface_changes.is_empty()
    };
    assert!(!sees(&ended, "alice", 3000));
    for id in ["bob", "helper", "outside"] {
        assert!(!sees(&state, id, 3000), "{id}");
    }
    run(&mut state, "changed", prompt("alice", "unrelated"), 2200);
    assert!(!sees(&state, "alice", 3000));
    run(
        &mut state,
        "no-summary",
        records::session("quiet", "main"),
        2300,
    );
    assert!(!sees(&state, "quiet", 3000));
    run(
        &mut state,
        "intent",
        Command::IntentSet {
            session_id: "quiet".into(),
            paths: vec!["refund.rs".into()],
            ttl_ms: Some(1000),
            summary: "extend parse_order".into(),
        },
        2400,
    );
    assert!(sees(&state, "quiet", 3000));
    assert!(!sees(&state, "quiet", 3500));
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
