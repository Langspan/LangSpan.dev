use crate::records;

use langspan_core::{
    ClockAnchor, Command, Event, FileState, HeldRename, ObservedFile, Outcome, RefusalKind,
    SourceOrigin, State, ToolIdentity, ToolResult, apply, decide, state_summary,
};
use records::{SessionPrompt, SessionRegister, run_events as run};

fn ok(state: &mut State, id: &str, command: Command, now: u64) -> Vec<Event> {
    let (outcome, events) = run(state, id, command, now);
    records::ok(outcome);
    events
}

const WALL_AT_ZERO: u64 = 1_800_000_000_000;

fn boot(state: &mut State, generation: u64) {
    apply(state, &Event::Booted { generation }).unwrap();
    apply(
        state,
        &Event::ClockAnchored {
            anchor: ClockAnchor {
                generation,
                clock_ms: 0,
                wall_ms: WALL_AT_ZERO,
            },
        },
    )
    .unwrap();
}

fn ready() -> State {
    let mut state = State::default();
    boot(&mut state, 1);
    for (id, root, repository) in [
        ("main", "/repos/app", "repo-app"),
        ("tree", "/repos/app-tree", "repo-app"),
        ("other", "/repos/other", "repo-other"),
    ] {
        ok(
            &mut state,
            &format!("w-{id}"),
            records::workspace(id, root),
            0,
        );
        ok(
            &mut state,
            &format!("g-{id}"),
            Command::ObserveWorkspaceGit {
                workspace_id: id.into(),
                repository_id: repository.into(),
                branch_ref: Some("refs/heads/main".into()),
            },
            0,
        );
    }
    state
}

fn register(state: &mut State, session: &str, workspace: &str, parent: Option<&str>) {
    ok(
        state,
        &format!("s-{session}"),
        SessionRegister {
            parent: parent.map(str::to_owned),
            ..SessionRegister::default()
        }
        .of(session, workspace),
        0,
    );
}

fn prompt(state: &mut State, session: &str, now: u64) {
    ok(
        state,
        &format!("p-{session}-{now}"),
        SessionPrompt::default().of(session, "work"),
        now,
    );
}

fn today(state: &State, root: &str, from_ms: u64) -> u32 {
    state_summary(state, Some(root), from_ms, 0).refusals_today
}

fn admit(state: &mut State, id: &str, session: &str, path: &str, now: u64) -> Outcome {
    admit_with(state, id, session, path, Vec::new(), now)
}

fn admit_with(
    state: &mut State,
    id: &str,
    session: &str,
    path: &str,
    base: Vec<ObservedFile>,
    now: u64,
) -> Outcome {
    run(
        state,
        id,
        Command::AdmitTool {
            session_id: session.into(),
            operation: tool(format!("op-{id}")),
            paths: vec![path.into()],
            base,
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            ttl_ms: 30_000,
            called: Vec::new(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        },
        now,
    )
    .0
}

fn tool(operation_id: impl Into<String>) -> ToolIdentity {
    ToolIdentity {
        operation_id: operation_id.into(),
        source: "test".into(),
        tool: "Edit".into(),
        input_digest: "f".repeat(64),
    }
}

fn refusals(state: &State) -> usize {
    state.refusals().len()
}

#[test]
fn a_folder_belongs_to_the_deepest_workspace_that_holds_it() {
    let mut state = ready();
    ok(
        &mut state,
        "w-inner",
        Command::WorkspaceRegisterVerified {
            workspace_id: "inner".into(),
            root: "/repos/app/vendor".into(),
            verified_overlaps: vec!["main".into()],
        },
        0,
    );
    for (root, at) in [
        ("/repos/app", Some("main")),
        ("/repos/app/src/deep", Some("main")),
        ("/repos/app/vendor/lib", Some("inner")),
        ("/repos/app-tree", Some("tree")),
        ("/elsewhere", None),
    ] {
        let decision = decide(
            &state,
            &Command::WorkspaceAt { root: root.into() },
            "read",
            0,
        );
        assert!(decision.events.is_empty(), "it is a read");
        assert!(
            matches!(&decision.outcome, Outcome::WorkspaceAt { workspace }
                if workspace.as_ref().map(|found| found.workspace_id.as_str()) == at),
            "{root}: {:?}",
            decision.outcome
        );
    }
}

#[test]
fn a_refused_admission_appends_one_write_refused_event_and_the_retry_none() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    register(&mut state, "bob", "main", None);
    let now = 1_000;
    assert!(matches!(
        admit(&mut state, "a-bob", "bob", "src/api.rs", now),
        Outcome::Admitted { .. }
    ));
    let decision = decide(
        &state,
        &Command::AdmitTool {
            session_id: "alice".into(),
            operation: tool("op-a-alice"),
            paths: vec!["src/api.rs".into()],
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            ttl_ms: 30_000,
            called: Vec::new(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        },
        "a-alice",
        now + 1,
    );
    assert!(matches!(decision.outcome, Outcome::Conflict { .. }));
    let refused: Vec<&Event> = decision
        .events
        .iter()
        .filter(|event| matches!(event, Event::WriteRefused { .. }))
        .collect();
    assert_eq!(refused.len(), 1, "{:?}", decision.events);
    assert_eq!(
        refused[0],
        &Event::WriteRefused {
            session_id: "alice".into(),
            workspace_id: "main".into(),
            kind: RefusalKind::Conflict,
            paths: vec!["src/api.rs".into()],
            peer_session_id: Some("bob".into()),
            input_digest: Some("f".repeat(64)),
            renamed: Vec::new(),
            at_ms: now + 1,
            generation: 1,
        }
    );
    for event in &decision.events {
        apply(&mut state, event).unwrap();
    }
    assert_eq!(refusals(&state), 1);
    assert_eq!(today(&state, "/repos/app", WALL_AT_ZERO), 1);
    ok(
        &mut state,
        "c-bob",
        Command::Complete {
            session_id: "bob".into(),
            lease_id: "a-bob".into(),
        },
        now + 3,
    );
    let events = match run(
        &mut state,
        "a-alice-2",
        Command::AdmitTool {
            session_id: "alice".into(),
            operation: tool("op-a-alice-2"),
            paths: vec!["src/api.rs".into()],
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            ttl_ms: 30_000,
            called: Vec::new(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        },
        now + 4,
    ) {
        (Outcome::Admitted { .. }, events) => events,
        other => panic!("{other:?}"),
    };
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::WriteRefused { .. }))
    );
    assert_eq!(refusals(&state), 1);
}

#[test]
fn a_stale_refusal_is_recorded_once_and_its_retry_is_admitted_without_one() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    register(&mut state, "bob", "main", None);
    let version = |digest: &str| FileState::Present {
        digest: digest.into(),
        kind: Default::default(),
    };
    let file = |digest: &str| ObservedFile {
        path: "src/api.rs".into(),
        state: version(digest),
    };
    ok(
        &mut state,
        "read",
        Command::ObserveSource {
            session_id: "alice".into(),
            files: vec![file(&"a".repeat(64))],
            origin: SourceOrigin::Read,
        },
        10,
    );
    ok(
        &mut state,
        "bob-edit",
        Command::Observe {
            session_id: "bob".into(),
            operation_id: "op-bob".into(),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec!["src/api.rs".into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        20,
    );
    let newer = vec![file(&"b".repeat(64))];
    let (outcome, events) = {
        let decision = decide(
            &state,
            &Command::AdmitTool {
                session_id: "alice".into(),
                operation: tool("op-stale"),
                paths: vec!["src/api.rs".into()],
                base: newer.clone(),
                regions: Vec::new(),
                overwrites: Vec::new(),
                whole_file: Vec::new(),
                ttl_ms: 30_000,
                called: Vec::new(),
                exclusive_files: false,
                revalidated_from: Vec::new(),
            },
            "stale",
            30,
        );
        for event in &decision.events {
            apply(&mut state, event).unwrap();
        }
        (decision.outcome, decision.events)
    };
    assert!(matches!(outcome, Outcome::StaleBase { .. }), "{outcome:?}");
    let kinds: Vec<(RefusalKind, Option<String>)> = events
        .iter()
        .filter_map(|event| match event {
            Event::WriteRefused {
                kind,
                peer_session_id,
                ..
            } => Some((*kind, peer_session_id.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, vec![(RefusalKind::StaleBase, Some("bob".into()))]);
    assert!(matches!(
        admit_with(&mut state, "retry", "alice", "src/api.rs", newer, 40),
        Outcome::Admitted { .. }
    ));
    assert_eq!(refusals(&state), 1);
}

#[test]
fn a_held_commit_is_recorded_from_the_hook_once_per_request() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    register(&mut state, "bob", "main", None);
    let command = Command::RecordRefusal {
        session_id: "alice".into(),
        kind: RefusalKind::CommitHeld,
        paths: (0..12).map(|n| format!("src/f{n:02}.rs")).collect(),
        peer_session_id: Some("bob".into()),
        renamed: Vec::new(),
    };
    let events = ok(&mut state, "held-1", command.clone(), 50);
    match events.as_slice() {
        [
            Event::WriteRefused {
                kind: RefusalKind::CommitHeld,
                paths,
                workspace_id,
                ..
            },
        ] => {
            assert_eq!(paths.len(), 8, "at most 8 paths are kept");
            assert_eq!(workspace_id, "main");
        }
        other => panic!("{other:?}"),
    }
    let (outcome, events) = run(
        &mut state,
        "held-2",
        Command::RecordRefusal {
            session_id: "alice".into(),
            kind: RefusalKind::Conflict,
            paths: vec!["src/a.rs".into()],
            peer_session_id: None,
            renamed: Vec::new(),
        },
        51,
    );
    assert!(matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    assert!(events.is_empty());
    let (outcome, _) = run(
        &mut state,
        "held-3",
        Command::RecordRefusal {
            session_id: "nobody".into(),
            kind: RefusalKind::CommitHeld,
            paths: vec!["src/a.rs".into()],
            peer_session_id: None,
            renamed: Vec::new(),
        },
        52,
    );
    assert!(matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    assert_eq!(refusals(&state), 1);
}

#[test]
fn a_held_rename_is_recorded_with_its_names_and_only_with_them() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    register(&mut state, "bob", "main", None);
    let renamed = vec![
        HeldRename {
            path: "src/config.rs".into(),
            name: "parse_config".into(),
            to: Some("load_config".into()),
        },
        HeldRename {
            path: "src/config.rs".into(),
            name: "old_helper".into(),
            to: None,
        },
    ];
    let held = |kind, renamed: Vec<HeldRename>| Command::RecordRefusal {
        session_id: "alice".into(),
        kind,
        paths: vec!["src/config.rs".into()],
        peer_session_id: Some("bob".into()),
        renamed,
    };
    let events = ok(
        &mut state,
        "rename-1",
        held(RefusalKind::RenameHeld, renamed.clone()),
        50,
    );
    match events.as_slice() {
        [
            Event::WriteRefused {
                kind: RefusalKind::RenameHeld,
                renamed: kept,
                peer_session_id,
                ..
            },
        ] => {
            assert_eq!(kept, &renamed);
            assert_eq!(peer_session_id.as_deref(), Some("bob"));
        }
        other => panic!("{other:?}"),
    }
    let control = HeldRename {
        name: "bad\nname".into(),
        ..renamed[0].clone()
    };
    let outside = HeldRename {
        path: "../outside.rs".into(),
        ..renamed[0].clone()
    };
    for (id, command) in [
        ("none", held(RefusalKind::RenameHeld, Vec::new())),
        ("other-kind", held(RefusalKind::CommitHeld, renamed.clone())),
        (
            "too-many",
            held(RefusalKind::RenameHeld, vec![renamed[0].clone(); 9]),
        ),
        ("control", held(RefusalKind::RenameHeld, vec![control])),
        ("outside", held(RefusalKind::RenameHeld, vec![outside])),
    ] {
        let (outcome, events) = run(&mut state, id, command, 51);
        assert!(
            matches!(&outcome, Outcome::Error { code, .. } if code == "invalid_refusal"),
            "{id}: {outcome:?}"
        );
        assert!(events.is_empty(), "{id}");
    }
    assert_eq!(refusals(&state), 1);
}

#[test]
fn refusals_today_start_at_the_given_midnight_and_reset_after_it() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    register(&mut state, "dave", "other", None);
    let held = |state: &mut State, id: &str, session: &str, at: u64| {
        ok(
            state,
            id,
            Command::RecordRefusal {
                session_id: session.into(),
                kind: RefusalKind::CommitHeld,
                paths: vec!["src/a.rs".into()],
                peer_session_id: None,
                renamed: Vec::new(),
            },
            at,
        );
    };
    let hour = 3_600_000;
    let midnight = WALL_AT_ZERO + 10 * hour;
    held(&mut state, "before", "alice", 10 * hour - 1);
    held(&mut state, "after-1", "alice", 10 * hour);
    held(&mut state, "after-2", "alice", 12 * hour);
    held(&mut state, "elsewhere", "dave", 12 * hour);
    assert_eq!(today(&state, "/repos/app", midnight), 2);
    assert_eq!(today(&state, "/repos/app", midnight + 24 * hour), 0);
    boot(&mut state, 2);
    assert_eq!(today(&state, "/repos/other", midnight), 1);
}

#[test]
fn refusals_without_a_clock_anchor_are_not_placed_on_a_day() {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    ok(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "main".into(),
            root: "/repos/app".into(),
        },
        0,
    );
    register(&mut state, "alice", "main", None);
    apply(
        &mut state,
        &Event::WriteRefused {
            session_id: "alice".into(),
            workspace_id: "main".into(),
            kind: RefusalKind::UnreadLines,
            paths: vec!["src/a.rs".into()],
            peer_session_id: None,
            input_digest: None,
            renamed: Vec::new(),
            at_ms: 5,
            generation: 1,
        },
    )
    .unwrap();
    assert_eq!(today(&state, "/repos/app", 0), 0);
    let wrong = apply(
        &mut state,
        &Event::ClockAnchored {
            anchor: ClockAnchor {
                generation: 7,
                clock_ms: 0,
                wall_ms: 0,
            },
        },
    );
    assert!(wrong.is_err());
}

#[test]
fn every_refusal_of_a_day_is_counted_in_few_records() {
    let mut state = ready();
    register(&mut state, "alice", "main", None);
    for n in 0..1_100 {
        ok(
            &mut state,
            &format!("held-{n}"),
            Command::RecordRefusal {
                session_id: "alice".into(),
                kind: RefusalKind::CommitHeld,
                paths: vec!["src/a.rs".into()],
                peer_session_id: None,
                renamed: Vec::new(),
            },
            100 + n,
        );
    }
    assert_eq!(today(&state, "/repos/app", WALL_AT_ZERO), 1_100);
    assert_eq!(refusals(&state), 1);
    ok(
        &mut state,
        "late",
        Command::RecordRefusal {
            session_id: "alice".into(),
            kind: RefusalKind::CommitHeld,
            paths: vec!["src/a.rs".into()],
            peer_session_id: None,
            renamed: Vec::new(),
        },
        49 * 3_600_000,
    );
    assert_eq!(refusals(&state), 1);
}

#[test]
fn summary_scopes_sessions_and_refusals_to_linked_worktrees() {
    let mut state = ready();
    for (i, workspace) in ["main", "tree", "other"].into_iter().enumerate() {
        let session = format!("agent{i}");
        register(&mut state, &session, workspace, None);
        prompt(&mut state, &session, 10);
        let event = Event::WriteRefused {
            session_id: session,
            workspace_id: workspace.into(),
            kind: RefusalKind::Conflict,
            paths: vec!["file".into()],
            peer_session_id: None,
            input_digest: None,
            renamed: Vec::new(),
            at_ms: 10,
            generation: 1,
        };
        apply(&mut state, &event).unwrap();
    }
    for (root, count) in [
        (None, 3),
        (Some("/repos/app/src"), 2),
        (Some("/repos/app-tree"), 2),
        (Some("/repos/other"), 1),
        (Some("/outside"), 0),
    ] {
        let summary = state_summary(&state, root, WALL_AT_ZERO, 10);
        assert_eq!(
            (summary.total, summary.refusals_today),
            (count, count),
            "{root:?}"
        );
        let later = state_summary(&state, root, WALL_AT_ZERO + 11, 10);
        assert_eq!(later.refusals_today, 0, "{root:?}");
    }
}

#[test]
fn an_agent_in_its_own_folder_counts_once() {
    let mut state = ready();
    for (session, workspace) in [
        ("claude-code.a", "main"),
        ("claude-code.a.w0123abcd", "tree"),
        ("claude-code.a.helper", "tree"),
        ("claude-code.b", "main"),
    ] {
        register(&mut state, session, workspace, None);
        prompt(&mut state, session, 10);
    }
    let summary = state_summary(&state, Some("/repos/app"), WALL_AT_ZERO, 10);
    assert_eq!((summary.active, summary.total), (3, 3));
}
