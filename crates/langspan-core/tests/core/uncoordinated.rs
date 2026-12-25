//! A change on disk no session reported, in a checkout with a registered
//! Codex session: a Codex session resumed under another path for the same
//! directory runs none of LangSpan's hooks (issue #129). The scan reports the
//! changed files; the core keeps those no session explains and tells each
//! session of that checkout once, naming the Codex session.
use crate::records;

use langspan_core::{
    BRIEF_HORIZON_MS, Briefing, Command, Event, FileState, ObservedFile, Outcome, SourceOrigin,
    State, apply, decide,
};
use records::{Brief, ok, run};
use serde_json::json;

const CODEX: &str = "codex.0198c0de-0000-7000-8000-000000000001";
const CLAUDE: &str = "claude-code.00000000-0000-4000-8000-00000000000a";
const ELSEWHERE: &str = "claude-code.00000000-0000-4000-8000-00000000000b";

fn register(state: &mut State, session: &str, workspace: &str) {
    ok(run(
        state,
        &format!("s-{}", session.len() + workspace.len()),
        records::session(session, workspace),
        0,
    ));
}

/// One checkout with a Codex and a Claude session, another with a Claude one.
fn ready(codex: bool) -> State {
    let mut state = records::booted();
    for (id, root) in [("work", "/repos/work"), ("other", "/repos/other")] {
        ok(run(
            &mut state,
            &format!("w-{id}"),
            records::workspace(id, root),
            0,
        ));
    }
    if codex {
        register(&mut state, CODEX, "work");
    }
    register(&mut state, CLAUDE, "work");
    register(&mut state, ELSEWHERE, "other");
    state
}

fn version(digit: &str) -> FileState {
    serde_json::from_value(json!({"type": "present", "digest": digit.repeat(64)})).unwrap()
}

fn file(path: &str, digit: &str) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state: version(digit),
    }
}

fn observe(state: &mut State, id: &str, files: Vec<ObservedFile>, now: u64) -> Outcome {
    run(
        state,
        id,
        Command::ObserveUncoordinated {
            workspace_id: "work".into(),
            files,
            scanned_from_ms: None,
        },
        now,
    )
}

/// A scan reads the checkout off the state owner's thread, so a session can
/// report a newer version of a file between the scan's read and its result.
/// The version the scan saw is then the one before the session's own edit:
/// not a change no session reported (the macOS failure on pull request #242).
#[test]
fn a_file_a_session_reported_after_the_scan_read_it_is_not_recorded() {
    let mut state = ready(true);
    let write = |state: &mut State, id: &str, digit: &str, at: u64| {
        ok(run(
            state,
            id,
            Command::ObserveSource {
                session_id: CLAUDE.into(),
                files: vec![file("src/a.rs", digit)],
                origin: SourceOrigin::Write,
            },
            at,
        ));
    };
    write(&mut state, "w1", "1", 100);
    write(&mut state, "w2", "2", 600);
    let stale = |from: Option<u64>| Command::ObserveUncoordinated {
        workspace_id: "work".into(),
        files: vec![file("src/a.rs", "1")],
        scanned_from_ms: from,
    };
    let outcome = run(&mut state, "scan-1", stale(Some(500)), 1_000);
    assert_eq!(recorded(outcome), (vec![], vec![]));
    assert!(
        brief(&mut state, CLAUDE, "b1", 2_000)
            .uncoordinated
            .is_empty()
    );

    let outcome = run(&mut state, "scan-2", stale(Some(700)), 1_000);
    assert_eq!(
        recorded(outcome),
        (vec![CODEX.into()], vec!["src/a.rs".into()])
    );
}

fn recorded(outcome: Outcome) -> (Vec<String>, Vec<String>) {
    match ok(outcome) {
        Outcome::UncoordinatedObserved { sessions, paths } => (sessions, paths),
        other => panic!("{other:?}"),
    }
}

fn brief(state: &mut State, session: &str, id: &str, now: u64) -> Briefing {
    match ok(run(
        state,
        id,
        Brief {
            max_peers: 8,
            deliver: true,
            ..Brief::default()
        }
        .of(session),
        now,
    )) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unreported_change_is_told_once_to_each_session_of_the_checkout_naming_the_codex_session() {
    let mut state = ready(true);
    let (sessions, paths) = recorded(observe(
        &mut state,
        "scan-1",
        vec![file("src/b.rs", "b"), file("src/a.rs", "a")],
        1_000,
    ));
    assert_eq!(sessions, [CODEX]);
    assert_eq!(paths, ["src/a.rs", "src/b.rs"]);

    let first = brief(&mut state, CLAUDE, "b1", 2_000);
    assert!(first.changed, "a notice is news");
    assert_eq!(first.uncoordinated.len(), 1, "{first:?}");
    let notice = &first.uncoordinated[0];
    assert_eq!(notice.sessions, [CODEX]);
    assert_eq!(notice.paths, ["src/a.rs", "src/b.rs"]);
    assert_eq!(notice.age_ms, 1_000);

    let again = brief(&mut state, CLAUDE, "b2", 3_000);
    assert!(again.uncoordinated.is_empty(), "told once");
    assert!(!again.changed);

    assert_eq!(brief(&mut state, CODEX, "b3", 4_000).uncoordinated.len(), 1);
    assert!(
        brief(&mut state, CODEX, "b4", 5_000)
            .uncoordinated
            .is_empty()
    );
    assert!(
        brief(&mut state, ELSEWHERE, "b5", 5_000)
            .uncoordinated
            .is_empty(),
        "another checkout's sessions are not told"
    );
}

#[test]
fn a_change_a_session_reported_or_is_editing_or_with_no_codex_session_is_not_recorded() {
    let mut state = ready(true);
    ok(run(
        &mut state,
        "read",
        Command::ObserveSource {
            session_id: CLAUDE.into(),
            files: vec![file("src/a.rs", "a")],
            origin: SourceOrigin::Read,
        },
        100,
    ));
    ok(run(
        &mut state,
        "admit",
        Command::Admit {
            session_id: CODEX.into(),
            paths: vec!["src/b.rs".into()],
            ttl_ms: 60_000,
        },
        100,
    ));
    let outcome = observe(
        &mut state,
        "scan-1",
        vec![file("src/a.rs", "a"), file("src/b.rs", "b")],
        1_000,
    );
    assert_eq!(recorded(outcome), (vec![], vec![]));
    assert!(
        brief(&mut state, CLAUDE, "b1", 2_000)
            .uncoordinated
            .is_empty()
    );

    let mut state = ready(false);
    let outcome = observe(&mut state, "scan-2", vec![file("src/c.rs", "c")], 1_000);
    assert_eq!(recorded(outcome), (vec![], vec![]));
    assert!(
        brief(&mut state, CLAUDE, "b2", 2_000)
            .uncoordinated
            .is_empty()
    );
}

#[test]
fn a_hold_from_before_a_restart_is_no_proof_of_who_wrote_meanwhile() {
    let written_by = |restarted: bool| {
        let mut state = ready(true);
        let admit = Command::Admit {
            session_id: CODEX.into(),
            paths: vec!["src/b.rs".into()],
            ttl_ms: 60_000,
        };
        ok(run(&mut state, "admit", admit, 100));
        if restarted {
            let lease_id = "admit".into();
            for event in [
                Event::Booted { generation: 2 },
                Event::LeaseKept { lease_id },
            ] {
                apply(&mut state, &event).unwrap();
            }
            register(&mut state, CODEX, "work");
        }
        let change = records::Change::default().of("save", "function", "removed");
        let interface = Command::ObserveInterface {
            workspace_id: "work".into(),
            path: "src/b.rs".into(),
            changes: vec![change],
            unwatched: false,
        };
        let Outcome::InterfaceObserved { notice } = run(&mut state, "interface", interface, 200)
        else {
            panic!("the change is kept");
        };
        let files = vec![file("src/b.rs", "b")];
        let (_, unexplained) = recorded(observe(&mut state, "scan", files, 300));
        (notice.by_session, unexplained)
    };
    assert_eq!(written_by(false), (Some(CODEX.into()), vec![]));
    assert_eq!(written_by(true), (None, vec!["src/b.rs".into()]));
}

#[test]
fn a_report_arriving_after_the_scan_explains_the_change() {
    let mut state = ready(true);
    recorded(observe(
        &mut state,
        "scan-1",
        vec![file("src/a.rs", "a"), file("src/b.rs", "b")],
        1_000,
    ));
    ok(run(
        &mut state,
        "late",
        Command::ObserveSource {
            session_id: CODEX.into(),
            files: vec![file("src/a.rs", "a")],
            origin: SourceOrigin::Write,
        },
        1_500,
    ));
    let briefing = brief(&mut state, CLAUDE, "b1", 2_000);
    assert_eq!(briefing.uncoordinated[0].paths, ["src/b.rs"]);
    ok(run(
        &mut state,
        "late-b",
        Command::ObserveSource {
            session_id: CODEX.into(),
            files: vec![file("src/b.rs", "b")],
            origin: SourceOrigin::Write,
        },
        2_500,
    ));
    assert!(
        brief(&mut state, CODEX, "b2", 3_000)
            .uncoordinated
            .is_empty()
    );
}

#[test]
fn a_codex_session_is_named_once_while_its_notice_is_held_and_again_after_the_horizon() {
    let mut state = ready(true);
    recorded(observe(
        &mut state,
        "scan-1",
        vec![file("src/a.rs", "a")],
        1_000,
    ));
    let outcome = observe(&mut state, "scan-2", vec![file("src/b.rs", "b")], 2_000);
    assert_eq!(recorded(outcome), (vec![], vec![]), "already named");
    let briefing = brief(&mut state, CLAUDE, "b1", 3_000);
    assert_eq!(briefing.uncoordinated.len(), 1);
    assert_eq!(briefing.uncoordinated[0].paths, ["src/a.rs"]);

    let later = 1_000 + BRIEF_HORIZON_MS + 1;
    let (sessions, _) = recorded(observe(
        &mut state,
        "scan-3",
        vec![file("src/c.rs", "c")],
        later,
    ));
    assert_eq!(sessions, [CODEX]);
    assert_eq!(
        brief(&mut state, CLAUDE, "b2", later + 1).uncoordinated[0].paths,
        ["src/c.rs"]
    );
}

#[test]
fn invalid_observations_are_rejected_without_events_and_events_replay() {
    let state = ready(true);
    for files in [
        vec![],
        vec![file("../escape", "a")],
        vec![file("src/a.rs", "a"), file("src/a.rs", "b")],
    ] {
        let command = Command::ObserveUncoordinated {
            workspace_id: "work".into(),
            files,
            scanned_from_ms: None,
        };
        let decision = decide(&state, &command, "bad", 10);
        assert!(matches!(decision.outcome, Outcome::Error { .. }));
        assert!(decision.events.is_empty());
    }
    let missing = Command::ObserveUncoordinated {
        workspace_id: "missing".into(),
        files: vec![file("src/a.rs", "a")],
        scanned_from_ms: None,
    };
    assert!(matches!(
        decide(&state, &missing, "bad", 10).outcome,
        Outcome::Error { .. }
    ));

    let command = Command::ObserveUncoordinated {
        workspace_id: "work".into(),
        files: vec![file("src/a.rs", "a")],
        scanned_from_ms: None,
    };
    let decision = decide(&state, &command, "scan-1", 10);
    let wire = serde_json::to_string(&decision.events[0]).unwrap();
    assert!(wire.contains(r#""uncoordinated_changed""#), "{wire}");
    let mut replay = state.clone();
    apply(&mut replay, &serde_json::from_str(&wire).unwrap()).unwrap();
    assert_eq!(replay.uncoordinated()["work"].len(), 1);
    let mut invalid = serde_json::to_value(&decision.events[0]).unwrap();
    invalid["change"]["generation"] = json!(2);
    let mut other = state.clone();
    assert!(apply(&mut other, &serde_json::from_value(invalid).unwrap()).is_err());
    assert_eq!(other, state);
}

/// The texts of the messages a briefing carried.
fn texts(briefing: &Briefing) -> Vec<String> {
    briefing
        .messages
        .iter()
        .map(|message| message.text.clone())
        .collect()
}

#[test]
fn a_briefing_with_an_uncoordinated_change_reserves_its_line_before_choosing_messages() {
    let mut state = ready(true);
    for (id, letter) in [("m1", "x"), ("m2", "y")] {
        ok(run(
            &mut state,
            id,
            Command::SendMessage {
                workspace_id: "work".into(),
                from: None,
                to: None,
                text: letter.repeat(langspan_core::MESSAGE_BYTES),
                paths: Vec::new(),
                to_paths: Vec::new(),
                sender_source: None,
            },
            500,
        ));
    }
    recorded(observe(
        &mut state,
        "scan-1",
        vec![file("src/a.rs", "a")],
        1_000,
    ));
    let first = brief(&mut state, CLAUDE, "b1", 2_000);
    assert_eq!(first.uncoordinated.len(), 1);
    assert_eq!(first.messages.len(), 1, "{:?}", texts(&first));
    let second = brief(&mut state, CLAUDE, "b2", 3_000);
    assert!(second.uncoordinated.is_empty(), "told once");
    assert_eq!(second.messages.len(), 1, "the waiting message comes next");
    assert_ne!(texts(&first), texts(&second));
}

#[test]
fn the_command_has_a_stable_strict_wire_vector() {
    let wire = r#"{"op":"observe_uncoordinated","workspace_id":"work","files":[{"path":"src/a.rs","state":{"type":"present","digest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}]}"#;
    let parsed: Command = serde_json::from_str(wire).unwrap();
    assert_eq!(serde_json::to_string(&parsed).unwrap(), wire);
    let extra = r#"{"op":"observe_uncoordinated","workspace_id":"work","files":[],"sessions":[]}"#;
    assert!(serde_json::from_str::<Command>(extra).is_err());
}

#[test]
fn a_report_that_comes_late_leaves_the_newer_one_explained() {
    for late in [SourceOrigin::Read, SourceOrigin::Write] {
        let mut state = ready(true);
        register(&mut state, "claude-code.late", "work");
        for (at, session, digit, origin) in [
            (100, CLAUDE, "2", SourceOrigin::Write),
            (200, "claude-code.late", "1", late),
        ] {
            let saw = Command::ObserveSource {
                session_id: session.into(),
                files: vec![file("src/a.rs", digit)],
                origin,
            };
            ok(run(&mut state, session, saw, at));
        }
        let scanned = observe(&mut state, "scan", vec![file("src/a.rs", "2")], 300);
        assert_eq!(recorded(scanned).1, [""; 0], "{late:?}");
    }
}
