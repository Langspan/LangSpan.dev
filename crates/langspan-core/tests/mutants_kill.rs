#[path = "support/records.rs"]
mod records;

use langspan_core::{
    ChangeKind, Command, FileState, KeyedWrite, LineRange, ObservedFile, Outcome, PathRegions,
    Region, State, SwarmReservation, UnitKey, WrittenLines,
};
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

fn admit(
    state: &mut State,
    session: &str,
    overwrites: Vec<WrittenLines>,
    regions: Vec<PathRegions>,
) -> Outcome {
    run(
        state,
        &format!("{session}-1"),
        AdmitTool {
            base: vec![ObservedFile {
                path: "a.txt".into(),
                state: version(2),
            }],
            overwrites,
            regions,
            ..AdmitTool::default()
        }
        .of(
            session,
            vec!["a.txt".into()],
            1_000,
            records::tool(
                format!("op-{session}"),
                "test",
                "apply_patch",
                "a".repeat(64),
            ),
        ),
        10,
    )
}

fn lines(start_line: u32, end_line: u32) -> Vec<PathRegions> {
    vec![PathRegions {
        path: "a.txt".into(),
        digest: format!("{:064x}", 2),
        regions: vec![Region::Lines {
            start_line,
            end_line,
        }],
    }]
}

#[test]
fn a_peers_lines_written_29_minutes_ago_still_refuse_an_unread_edit() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let outcome = admit(
        &mut state,
        "bob",
        vec![written_by_alice(29 * 60 * 1000)],
        Vec::new(),
    );
    assert!(
        matches!(outcome, Outcome::UnreadLines { .. }),
        "{outcome:?}"
    );
}

fn symbol_at(path: &str, names: &[&str]) -> PathRegions {
    PathRegions {
        path: path.into(),
        digest: format!("{:064x}", 2),
        regions: vec![Region::Symbol {
            key: names.iter().map(|name| (*name).into()).collect(),
            digest: format!("{:064x}", 3),
            start_line: 1,
            end_line: 9,
        }],
    }
}

fn admit_symbols(
    state: &mut State,
    session: &str,
    regions: Vec<PathRegions>,
    keys: Vec<KeyedWrite>,
) -> Outcome {
    let paths: Vec<String> = regions.iter().map(|r| r.path.clone()).collect();
    run(
        state,
        &format!("{session}-s"),
        AdmitTool {
            base: paths
                .iter()
                .map(|path| ObservedFile {
                    path: path.clone(),
                    state: version(2),
                })
                .collect(),
            regions,
            keys,
            ..AdmitTool::default()
        }
        .of(
            session,
            paths,
            1_000,
            records::tool(format!("op-{session}-s"), "test", "Edit", "a".repeat(64)),
        ),
        10,
    )
}

#[test]
fn a_rename_in_one_file_does_not_hold_its_new_name_in_another() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let held = admit_symbols(
        &mut state,
        "alice",
        vec![symbol_at("a.rs", &["open"]), symbol_at("b.rs", &["close"])],
        vec![KeyedWrite {
            key: UnitKey::Symbol {
                path: "a.rs".into(),
                symbol: vec!["open".into()],
            },
            kind: ChangeKind::Rename,
            base_version: 0,
            base_hash: format!("{:064x}", 3),
            observed_hash: format!("{:064x}", 3),
            renamed_to: Some(vec!["start".into()]),
        }],
    );
    assert!(matches!(held, Outcome::Admitted { .. }), "{held:?}");
    let outcome = admit_symbols(
        &mut state,
        "bob",
        vec![symbol_at("b.rs", &["start"])],
        Vec::new(),
    );
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
}

#[test]
fn lines_above_a_peers_held_lines_are_admitted_alongside_them() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let held = admit(&mut state, "alice", Vec::new(), lines(6, 9));
    assert!(matches!(held, Outcome::Admitted { .. }), "{held:?}");
    let outcome = admit(&mut state, "bob", Vec::new(), lines(1, 5));
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
}

#[test]
fn lines_sharing_one_line_with_a_peers_held_lines_are_refused() {
    let mut state = records::ready_with("work", "/repos/work", &["alice", "bob"]);
    let held = admit(&mut state, "alice", Vec::new(), lines(6, 9));
    assert!(matches!(held, Outcome::Admitted { .. }), "{held:?}");
    let outcome = admit(&mut state, "bob", Vec::new(), lines(1, 6));
    assert!(matches!(outcome, Outcome::Conflict { .. }), "{outcome:?}");
}

#[test]
fn a_leads_admitted_write_to_a_tracked_file_is_handed_to_its_swarm() {
    let mut state = records::booted();
    records::run_ok(
        &mut state,
        "w",
        records::workspace("work", "/repos/work"),
        0,
    );
    let reserve = |name: &str, lead: bool| SwarmReservation {
        name: name.into(),
        host: "claude-code".into(),
        session_id: format!("claude-code.{name}"),
        lead,
    };
    records::run_ok(
        &mut state,
        "swarm",
        Command::SwarmStart {
            swarm_id: "s1".into(),
            workspace_id: "work".into(),
            members: vec![reserve("lead", true), reserve("w", false)],
        },
        1,
    );
    records::run_ok(
        &mut state,
        "s-lead",
        records::session("claude-code.lead", "work"),
        2,
    );
    let mut command = AdmitTool {
        base: ["a.rs", "notes.md"]
            .into_iter()
            .map(|path| ObservedFile {
                path: path.into(),
                state: version(2),
            })
            .collect(),
        ..AdmitTool::default()
    }
    .of(
        "claude-code.lead",
        vec!["a.rs".into(), "notes.md".into()],
        1_000,
        records::tool("op-lead", "test", "Edit", "a".repeat(64)),
    );
    if let Command::AdmitTool { git_ignored, .. } = &mut command {
        *git_ignored = Some(vec!["notes.md".into()]);
    }
    match run(&mut state, "lead-1", command, 10) {
        Outcome::LeadWrite { paths, .. } => assert_eq!(paths, ["a.rs"]),
        other => panic!("expected a lead write, got {other:?}"),
    }
}
