//! A whole-file write over a file on disk that the session has no version
//! of is refused once as `stale_base` (ADR 0022), whoever else wrote it.
use langspan_core::{
    Command, Event, FileState, LINE_HORIZON_MS, LineRange, ObservedFile, Outcome, SourceOrigin,
    State, ToolIdentity, WrittenLines, apply, decide,
};

fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    let decision = decide(state, &command, id, now);
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

fn version(n: u32) -> FileState {
    FileState::Present {
        digest: format!("{n:064x}"),
        kind: Default::default(),
    }
}

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    let workspace = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: "/repos/work".into(),
    };
    run(&mut state, "w", workspace, 0);
    for session in ["alice", "bob"] {
        let register = Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        };
        run(&mut state, session, register, 0);
    }
    state
}

fn read(state: &mut State, n: u32) {
    let observe = Command::ObserveSource {
        session_id: "bob".into(),
        files: vec![ObservedFile {
            path: "a.txt".into(),
            state: version(n),
        }],
        origin: SourceOrigin::Read,
    };
    run(state, &format!("read{n}"), observe, 5);
}

fn write_whole(
    state: &mut State,
    id: &str,
    on_disk: FileState,
    overwrites: Vec<WrittenLines>,
) -> Outcome {
    let admit = Command::AdmitTool {
        session_id: "bob".into(),
        paths: vec!["a.txt".into()],
        ttl_ms: 1_000,
        operation: ToolIdentity {
            operation_id: format!("op-{id}"),
            source: "test".into(),
            tool: "Write".into(),
            input_digest: "a".repeat(64),
        },
        base: vec![ObservedFile {
            path: "a.txt".into(),
            state: on_disk,
        }],
        regions: Vec::new(),
        overwrites,
        whole_file: vec!["a.txt".into()],
        keys: Vec::new(),
        called: Vec::new(),
    };
    run(state, id, admit, 10)
}

fn admitted(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Admitted { .. })
}

#[test]
fn an_unseen_file_is_refused_once_naming_its_version() {
    let mut state = ready();
    let first = write_whole(&mut state, "w1", version(2), Vec::new());
    let Outcome::StaleBase { stale, .. } = &first else {
        panic!("{first:?}");
    };
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].current, version(2));
    let retry = write_whole(&mut state, "w2", version(2), Vec::new());
    assert!(admitted(&retry), "{retry:?}");
}

#[test]
fn a_file_the_session_read_at_the_current_version_is_admitted() {
    let mut state = ready();
    read(&mut state, 2);
    let outcome = write_whole(&mut state, "w1", version(2), Vec::new());
    assert!(admitted(&outcome), "{outcome:?}");
}

#[test]
fn a_missing_file_is_admitted() {
    let mut state = ready();
    let outcome = write_whole(&mut state, "w1", FileState::Missing, Vec::new());
    assert!(admitted(&outcome), "{outcome:?}");
}

#[test]
fn a_file_read_at_an_old_version_stays_stale() {
    let mut state = ready();
    read(&mut state, 1);
    let first = write_whole(&mut state, "w1", version(2), Vec::new());
    let Outcome::StaleBase { stale, .. } = &first else {
        panic!("{first:?}");
    };
    assert_eq!(stale[0].read, version(1));
}

#[test]
fn an_old_peer_write_does_not_let_it_through() {
    let mut state = ready();
    let old = WrittenLines {
        path: "a.txt".into(),
        session_id: "alice".into(),
        lines: vec![LineRange {
            start_line: 1,
            end_line: 1,
        }],
        age_ms: LINE_HORIZON_MS + 1,
    };
    let outcome = write_whole(&mut state, "w1", version(2), vec![old]);
    assert!(matches!(outcome, Outcome::StaleBase { .. }), "{outcome:?}");
}

#[test]
fn a_write_not_marked_whole_file_is_unchanged() {
    let mut state = ready();
    let edit = Command::AdmitTool {
        session_id: "bob".into(),
        paths: vec!["a.txt".into()],
        ttl_ms: 1_000,
        operation: ToolIdentity {
            operation_id: "op-e".into(),
            source: "test".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        },
        base: vec![ObservedFile {
            path: "a.txt".into(),
            state: version(2),
        }],
        regions: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        keys: Vec::new(),
        called: Vec::new(),
    };
    let outcome = run(&mut state, "e1", edit, 10);
    assert!(admitted(&outcome), "{outcome:?}");
}
