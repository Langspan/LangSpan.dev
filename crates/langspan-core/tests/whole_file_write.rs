//! A whole-file write over a file on disk that the session has no version
//! of is refused once as `stale_base` (ADR 0022), whoever else wrote it.
#[path = "support/records.rs"]
mod records;

use langspan_core::{
    Command, FileState, LINE_HORIZON_MS, LineRange, ObservedFile, Outcome, SourceOrigin, State,
    WrittenLines,
};
use records::{AdmitTool, run};

fn version(n: u32) -> FileState {
    FileState::Present {
        digest: format!("{n:064x}"),
        kind: Default::default(),
    }
}

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob"])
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
    let admit = AdmitTool {
        base: vec![ObservedFile {
            path: "a.txt".into(),
            state: on_disk,
        }],
        overwrites,
        whole_file: vec!["a.txt".into()],
        ..AdmitTool::default()
    }
    .of(
        "bob",
        vec!["a.txt".into()],
        1_000,
        records::tool(format!("op-{id}"), "test", "Write", "a".repeat(64)),
    );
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
    let edit = AdmitTool {
        base: vec![ObservedFile {
            path: "a.txt".into(),
            state: version(2),
        }],
        ..AdmitTool::default()
    }
    .of(
        "bob",
        vec!["a.txt".into()],
        1_000,
        records::tool("op-e", "test", "Edit", "a".repeat(64)),
    );
    let outcome = run(&mut state, "e1", edit, 10);
    assert!(admitted(&outcome), "{outcome:?}");
}
