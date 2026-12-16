#[path = "support/records.rs"]
mod records;

use langspan_core::{FileState, LineRange, ObservedFile, Outcome, State, WrittenLines};
use records::{AdmitTool, run};

fn version(n: u32) -> FileState {
    FileState::Present {
        digest: format!("{n:064x}"),
        kind: Default::default(),
    }
}

fn written_by_alice(age_ms: u64) -> WrittenLines {
    WrittenLines {
        path: "a.txt".into(),
        session_id: "alice".into(),
        lines: vec![LineRange {
            start_line: 3,
            end_line: 3,
        }],
        age_ms,
    }
}

fn admit_over(state: &mut State, overwrites: Vec<WrittenLines>) -> Outcome {
    run(
        state,
        "b1",
        AdmitTool {
            base: vec![ObservedFile {
                path: "a.txt".into(),
                state: version(2),
            }],
            overwrites,
            ..AdmitTool::default()
        }
        .of(
            "bob",
            vec!["a.txt".into()],
            1_000,
            records::tool("op-b1", "test", "apply_patch", "a".repeat(64)),
        ),
        10,
    )
}

#[test]
fn a_peers_lines_written_29_minutes_ago_still_refuse_an_unread_edit() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let outcome = admit_over(&mut state, vec![written_by_alice(29 * 60 * 1000)]);
    assert!(
        matches!(outcome, Outcome::UnreadLines { .. }),
        "{outcome:?}"
    );
}
