//! A session's edit is refused when the file is no longer the version that
//! session last read or wrote. A file it has no recorded version of is
//! admitted and reported as an unknown base, never as verified.
use crate::records;

use langspan_core::{
    Command, Event, FileState, LeaseStatus, ObservedFile, Outcome, SourceOrigin, State,
    ToolIdentity, ToolResult, apply, decide,
};
use records::{AdmitTool, Brief, run};

fn version(text: &str) -> FileState {
    FileState::Present {
        digest: format!(
            "{:0>64}",
            text.bytes().map(|b| format!("{b:02x}")).collect::<String>()
        ),
        kind: Default::default(),
    }
}

fn file(path: &str, state: FileState) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state,
    }
}

fn ready() -> State {
    records::ready_with("work", "/repos/work", &["alice", "bob"])
}

fn saw(
    state: &mut State,
    session: &str,
    path: &str,
    state_now: FileState,
    origin: SourceOrigin,
    now: u64,
) {
    let outcome = run(
        state,
        &format!("saw-{session}-{now}"),
        Command::ObserveSource {
            session_id: session.into(),
            files: vec![file(path, state_now)],
            origin,
        },
        now,
    );
    assert!(
        matches!(outcome, Outcome::SourceObserved { files: 1, .. }),
        "{outcome:?}"
    );
}

fn admit(state: &mut State, session: &str, id: &str, base: Vec<ObservedFile>, now: u64) -> Outcome {
    let paths = if base.is_empty() {
        vec!["src/api.rs".into()]
    } else {
        base.iter().map(|file| file.path.clone()).collect()
    };
    run(
        state,
        id,
        AdmitTool {
            base,
            ..AdmitTool::default()
        }
        .of(
            session,
            paths,
            1_000,
            records::tool(format!("op-{id}"), "test", "Write", "a".repeat(64)),
        ),
        now,
    )
}

/// Bob's reported, successful edit: releases his admission and records it.
fn bob_edits(state: &mut State, id: &str, now: u64) {
    let outcome = admit(state, "bob", id, vec![], now);
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
    run(
        state,
        &format!("obs-{id}"),
        Command::Observe {
            session_id: "bob".into(),
            operation_id: format!("op-{id}"),
            source: "test".into(),
            tool: "Write".into(),
            paths: vec!["src/api.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        now,
    );
    run(
        state,
        &format!("done-{id}"),
        Command::Complete {
            session_id: "bob".into(),
            lease_id: id.into(),
        },
        now,
    );
}

#[test]
fn a_whole_file_replacement_based_on_an_old_read_is_refused_after_the_holder_finished() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    bob_edits(&mut state, "bob-1", 20);
    let outcome = admit(
        &mut state,
        "alice",
        "alice-1",
        vec![file("src/api.rs", version("v2"))],
        30,
    );
    let Outcome::StaleBase { stale, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].read, version("v1"));
    assert_eq!(stale[0].current, version("v2"));
    assert_eq!(stale[0].changed_by.as_deref(), Some("bob"));
    assert!(
        !state.leases().contains_key("alice-1"),
        "nothing was admitted"
    );

    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v2"),
        SourceOrigin::Read,
        40,
    );
    let outcome = admit(
        &mut state,
        "alice",
        "alice-2",
        vec![file("src/api.rs", version("v2"))],
        50,
    );
    let Outcome::Admitted { lease } = outcome else {
        panic!("{outcome:?}");
    };
    assert!(
        lease.base_unknown.is_empty(),
        "the base was compared and matched"
    );
}

#[test]
fn a_change_made_outside_any_hook_is_still_caught_by_the_version_comparison() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    let outcome = admit(
        &mut state,
        "alice",
        "a1",
        vec![file("src/api.rs", version("vX"))],
        20,
    );
    let Outcome::StaleBase { stale, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(stale[0].changed_by, None, "no reported edit explains it");
    let outcome = admit(
        &mut state,
        "alice",
        "a2",
        vec![file("src/api.rs", FileState::Missing)],
        30,
    );
    assert!(matches!(outcome, Outcome::StaleBase { .. }), "{outcome:?}");
}

#[test]
fn an_unread_file_is_admitted_as_an_unknown_base_and_a_new_file_as_verified() {
    let mut state = ready();
    let outcome = admit(
        &mut state,
        "alice",
        "a1",
        vec![file("src/api.rs", version("v1"))],
        10,
    );
    let Outcome::Admitted { lease } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(lease.base_unknown, ["src/api.rs"], "no read was recorded");
    let outcome = admit(
        &mut state,
        "alice",
        "a2",
        vec![file("src/new.rs", FileState::Missing)],
        20,
    );
    let Outcome::Admitted { lease } = outcome else {
        panic!("{outcome:?}");
    };
    assert!(
        lease.base_unknown.is_empty(),
        "creating a file has no earlier version"
    );
    let mut other = ready();
    saw(
        &mut other,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        5,
    );
    let Outcome::Admitted { lease } = admit(&mut other, "alice", "a3", vec![], 10) else {
        panic!();
    };
    assert_eq!(lease.base_unknown, ["src/api.rs"]);
}

#[test]
fn a_sessions_own_write_becomes_its_known_version() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v2"),
        SourceOrigin::Write,
        20,
    );
    assert!(matches!(
        admit(
            &mut state,
            "alice",
            "a1",
            vec![file("src/api.rs", version("v2"))],
            30
        ),
        Outcome::Admitted { .. }
    ));
    assert!(
        matches!(
            admit(
                &mut state,
                "bob",
                "b1",
                vec![file("src/api.rs", version("v2"))],
                30
            ),
            Outcome::Conflict { .. }
        ),
        "a current holder is reported before any version comparison"
    );
}

#[test]
fn stale_is_all_or_none_and_a_conflict_is_reported_first() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/a.rs",
        version("a1"),
        SourceOrigin::Read,
        10,
    );
    saw(
        &mut state,
        "alice",
        "src/b.rs",
        version("b1"),
        SourceOrigin::Read,
        11,
    );
    let outcome = admit(
        &mut state,
        "alice",
        "a1",
        vec![
            file("src/a.rs", version("a1")),
            file("src/b.rs", version("b2")),
        ],
        20,
    );
    let Outcome::StaleBase { stale, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].path, "src/b.rs");
    assert!(
        state
            .leases()
            .values()
            .all(|lease| lease.status != LeaseStatus::Active)
    );
}

#[test]
fn a_read_version_survives_a_daemon_restart() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    run(
        &mut state,
        "s-alice-2",
        Command::SessionRegister {
            session_id: "alice".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
        0,
    );
    assert!(matches!(
        admit(
            &mut state,
            "alice",
            "a1",
            vec![file("src/api.rs", version("v2"))],
            5
        ),
        Outcome::StaleBase { .. }
    ));
    let Outcome::Admitted { lease } = admit(
        &mut state,
        "alice",
        "a2",
        vec![file("src/api.rs", version("v2"))],
        6,
    ) else {
        panic!();
    };
    assert!(lease.base_unknown.is_empty());
}

#[test]
fn a_change_is_refused_once_so_no_session_is_locked_out_of_a_file() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Write,
        10,
    );
    for (id, current) in [("a1", version("v2")), ("a3", FileState::Missing)] {
        let first = admit(
            &mut state,
            "alice",
            id,
            vec![file("src/api.rs", current.clone())],
            20,
        );
        assert!(matches!(first, Outcome::StaleBase { .. }), "{first:?}");
        assert!(
            state
                .leases()
                .values()
                .all(|lease| lease.status != LeaseStatus::Active)
        );
        let again = admit(
            &mut state,
            "alice",
            &format!("{id}-retry"),
            vec![file("src/api.rs", current)],
            30,
        );
        let Outcome::Admitted { lease } = again else {
            panic!("{again:?}");
        };
        run(
            &mut state,
            &format!("{id}-done"),
            Command::Complete {
                session_id: "alice".into(),
                lease_id: lease.lease_id,
            },
            31,
        );
    }
    let outcome = admit(
        &mut state,
        "alice",
        "a5",
        vec![file("src/api.rs", version("v9"))],
        40,
    );
    assert!(matches!(outcome, Outcome::StaleBase { .. }), "{outcome:?}");
}

#[test]
fn a_reported_edit_without_its_new_version_leaves_the_base_unknown_not_stale() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    run(
        &mut state,
        "obs",
        Command::Observe {
            session_id: "alice".into(),
            operation_id: "op".into(),
            source: "test".into(),
            tool: "Write".into(),
            paths: vec!["src/api.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        20,
    );
    let Outcome::Admitted { lease } = admit(
        &mut state,
        "alice",
        "a1",
        vec![file("src/api.rs", version("v2"))],
        30,
    ) else {
        panic!("the session's own unrecorded write must not refuse its next edit");
    };
    assert_eq!(lease.base_unknown, ["src/api.rs"]);
}

#[test]
fn after_a_restart_a_peer_edit_is_still_after_an_earlier_read() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        3_600_000,
    );
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    for session in ["alice", "bob"] {
        run(
            &mut state,
            &format!("s2-{session}"),
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
            0,
        );
    }
    bob_edits(&mut state, "bob-1", 5_000);
    let outcome = run(
        &mut state,
        "b",
        Brief {
            max_peers: 4,
            deliver: true,
            ..Brief::default()
        }
        .of("alice"),
        6_000,
    );
    let Outcome::Briefing { briefing } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        briefing.stale_reads.len(),
        1,
        "the restart must not hide it"
    );
}

#[test]
fn a_briefing_reports_files_read_before_a_peer_edited_them() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    bob_edits(&mut state, "bob-1", 20);
    let brief = |state: &mut State, id: &str, now| match run(
        state,
        id,
        Brief {
            max_peers: 4,
            deliver: true,
            ..Brief::default()
        }
        .of("alice"),
        now,
    ) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    };
    let briefing = brief(&mut state, "b1", 1_020);
    assert_eq!(briefing.stale_reads.len(), 1);
    assert_eq!(briefing.stale_reads[0].path, "src/api.rs");
    assert_eq!(briefing.stale_reads[0].session_id, "bob");
    assert_eq!(briefing.stale_reads[0].age_ms, 1_000);
    assert!(briefing.changed);
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v2"),
        SourceOrigin::Read,
        2_000,
    );
    let briefing = brief(&mut state, "b2", 2_100);
    assert!(briefing.stale_reads.is_empty());
    assert!(!briefing.changed, "reading it again is no news");
}

#[test]
fn invalid_source_observations_and_bases_are_rejected_without_events() {
    let state = ready();
    let bad = [
        Command::ObserveSource {
            session_id: "alice".into(),
            files: vec![],
            origin: SourceOrigin::Read,
        },
        Command::ObserveSource {
            session_id: "alice".into(),
            files: vec![file("../escape", version("v"))],
            origin: SourceOrigin::Read,
        },
        Command::ObserveSource {
            session_id: "alice".into(),
            files: vec![file("a.rs", version("v")), file("a.rs", version("w"))],
            origin: SourceOrigin::Read,
        },
        Command::ObserveSource {
            session_id: "nobody".into(),
            files: vec![file("a.rs", version("v"))],
            origin: SourceOrigin::Write,
        },
        Command::AdmitTool {
            session_id: "alice".into(),
            paths: vec!["a.rs".into()],
            ttl_ms: 1_000,
            operation: ToolIdentity {
                operation_id: "op".into(),
                source: "test".into(),
                tool: "Write".into(),
                input_digest: "a".repeat(64),
            },
            base: vec![file("b.rs", version("v"))],
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            called: Vec::new(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        },
    ];
    for command in bad {
        let decision = decide(&state, &command, "bad", 1);
        assert!(
            matches!(decision.outcome, Outcome::Error { .. }),
            "{command:?}"
        );
        assert!(decision.events.is_empty());
    }
}

/// A peer edited the file, then the
/// checkout changed it again (`git checkout`, `reset --hard`, `stash`). The
/// refusal names nobody, and comes once.
#[test]
fn a_file_changed_after_a_peers_edit_is_refused_once_without_naming_the_peer() {
    let mut state = ready();
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("v1"),
        SourceOrigin::Read,
        10,
    );
    bob_edits(&mut state, "bob-1", 20);
    saw(
        &mut state,
        "bob",
        "src/api.rs",
        version("v2"),
        SourceOrigin::Write,
        21,
    );
    let outcome = admit(
        &mut state,
        "alice",
        "alice-1",
        vec![file("src/api.rs", version("v3"))],
        30,
    );
    let Outcome::StaleBase { stale, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(stale[0].current, version("v3"));
    assert_eq!(stale[0].changed_by, None, "Bob did not write v3");
    let again = admit(
        &mut state,
        "alice",
        "alice-2",
        vec![file("src/api.rs", version("v3"))],
        31,
    );
    assert!(matches!(again, Outcome::Admitted { .. }), "{again:?}");
}

fn admit_expected(
    state: &mut State,
    id: &str,
    expected: FileState,
    current: FileState,
    now: u64,
) -> Outcome {
    run(
        state,
        id,
        Command::AdmitExpected {
            session_id: "alice".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 1_000,
            expected: vec![file("src/api.rs", expected)],
            base: vec![file("src/api.rs", current)],
        },
        now,
    )
}

#[test]
fn an_expected_version_is_refused_once_when_the_file_differs_and_a_written_one_passes() {
    let mut state = ready();
    let (old, new) = (version("old"), version("new"));
    let outcome = admit_expected(&mut state, "a1", old.clone(), old.clone(), 10_000);
    assert!(matches!(outcome, Outcome::Admitted { ref lease } if lease.base_unknown.is_empty()));
    let Outcome::StaleBase { stale, .. } =
        admit_expected(&mut state, "a2", old.clone(), new.clone(), 20_000)
    else {
        panic!("a changed file is stale_base");
    };
    assert_eq!((&stale[0].read, &stale[0].current), (&old, &new));
    let retry = admit_expected(&mut state, "a3", old.clone(), new.clone(), 30_000);
    assert!(matches!(retry, Outcome::Admitted { .. }), "{retry:?}");
    saw(
        &mut state,
        "alice",
        "src/api.rs",
        version("mine"),
        SourceOrigin::Write,
        40,
    );
    let mine = admit_expected(&mut state, "a4", version("mine"), version("mine"), 50_000);
    assert!(matches!(mine, Outcome::Admitted { .. }), "{mine:?}");
    let Outcome::StaleBase { stale, .. } = admit_expected(
        &mut state,
        "a5",
        version("other"),
        FileState::Missing,
        60_000,
    ) else {
        panic!("a missing file is stale_base");
    };
    assert_eq!(stale[0].current, FileState::Missing);
    let decision = decide(
        &state,
        &Command::AdmitExpected {
            session_id: "alice".into(),
            paths: vec!["src/api.rs".into()],
            ttl_ms: 1_000,
            expected: vec![file("src/other.rs", old)],
            base: Vec::new(),
        },
        "a6",
        70_000,
    );
    assert!(
        matches!(decision.outcome, Outcome::Error { ref code, .. } if code == "invalid_expected"),
        "{:?}",
        decision.outcome
    );
}

#[test]
fn a_session_that_can_be_resumed_keeps_what_it_read_and_one_that_cannot_only_its_edits() {
    let mut state = ready();
    let sub = Command::SessionRegister {
        session_id: "alice.sub".into(),
        workspace_id: "work".into(),
        parent: Some("alice".into()),
        headless: false,
    };
    records::ok(run(&mut state, "sub", sub, 1));
    let edit = Command::Observe {
        session_id: "alice.sub".into(),
        operation_id: "op".into(),
        source: "test".into(),
        tool: "Edit".into(),
        paths: vec!["src/edited.rs".into()],
        result: ToolResult::Succeeded,
        lease_id: None,
    };
    records::ok(run(&mut state, "edit", edit, 2));
    for (now, session) in [(10, "alice"), (20, "alice.sub")] {
        for (n, path) in ["src/edited.rs", "src/read.rs"].into_iter().enumerate() {
            let now = now + n as u64;
            saw(
                &mut state,
                session,
                path,
                version("v1"),
                SourceOrigin::Read,
                now,
            );
        }
        let session_id = session.into();
        let end = Command::SessionEnd { session_id };
        records::ok(run(&mut state, &format!("end-{session}"), end, 30));
    }
    let known = |session: &str| {
        let known = state.activity()[session].known.iter();
        known.map(|v| v.path.clone()).collect::<Vec<_>>()
    };
    assert_eq!(known("alice"), ["src/edited.rs", "src/read.rs"]);
    assert_eq!(known("alice.sub"), ["src/edited.rs"]);

    records::ok(run(
        &mut state,
        "back",
        records::session("alice", "work"),
        40,
    ));
    let changed = vec![file("src/read.rs", version("v2"))];
    let held = admit(&mut state, "alice", "a1", changed, 50);
    assert!(matches!(held, Outcome::StaleBase { .. }), "{held:?}");

    let base = |path: &str, text: &str| vec![file(path, version(text))];
    let edited = base("src/edited.rs", "v1");
    let first = admit(&mut state, "alice.sub", "s1", edited, 60);
    assert!(matches!(first, Outcome::Admitted { .. }), "{first:?}");
    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    for id in ["alice", "alice.sub"] {
        let session = Command::SessionRegister {
            session_id: id.into(),
            workspace_id: "work".into(),
            parent: (id != "alice").then(|| "alice".into()),
            headless: false,
        };
        records::ok(run(&mut state, &format!("on-{id}"), session, 61));
    }
    let again = admit(&mut state, "alice.sub", "s2", base("src/read.rs", "v2"), 62);
    assert!(matches!(again, Outcome::StaleBase { .. }), "{again:?}");
    let told = admit(&mut state, "alice.sub", "s3", base("src/read.rs", "v2"), 63);
    assert!(matches!(told, Outcome::Admitted { .. }), "{told:?}");
}
