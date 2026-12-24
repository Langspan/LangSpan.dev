//! The dashboard view: every session, what is
//! held and what overlaps, bounded to one transport frame, and read-only.
use crate::records;

use langspan_core::{
    AgentState, Applicability, CheckResult, Command, DASHBOARD_AGENTS, DASHBOARD_ITEMS, Dashboard,
    Event, Message, Outcome, Recipient, SessionActivity, State, ToolResult, TouchedPath, apply,
    decide,
};

use std::collections::{BTreeMap, BTreeSet};

#[path = "dashboard/reply_age.rs"]
mod reply_age;

fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    records::run_ok(state, id, command, now)
}

fn view(state: &State, now: u64) -> Dashboard {
    let before = state.clone();
    let decision = decide(state, &Command::Dashboard, "read", now);
    assert!(
        decision.events.is_empty(),
        "a dashboard read records nothing"
    );
    assert_eq!(*state, before, "a dashboard read changes nothing");
    match decision.outcome {
        Outcome::Dashboard { dashboard } => dashboard,
        other => panic!("{other:?}"),
    }
}

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
        0,
    );
    for session in ["claude-code.alice-1234567890", "codex.bob-0987654321"] {
        run(
            &mut state,
            &format!("s-{session}"),
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
            0,
        );
    }
    state
}

fn edited(state: &mut State, session: &str, path: &str, now: u64) {
    run(
        state,
        &format!("o-{session}-{}-{now}", path.replace('/', "_")),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{}-{now}", path.replace('/', "_")),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec![path.into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        now,
    );
}

#[test]
fn every_session_is_listed_with_current_work_first() {
    let mut state = ready();
    let alice = "claude-code.alice-1234567890";
    let bob = "codex.bob-0987654321";
    run(
        &mut state,
        "task",
        Command::SessionPrompt {
            session_id: alice.into(),
            summary: "Add retry to the upload client".into(),
            line_digests: Vec::new(),
        },
        1_000,
    );
    edited(&mut state, alice, "src/upload.rs", 2_000);
    run(
        &mut state,
        "hold",
        Command::Admit {
            session_id: bob.into(),
            paths: vec!["src/gate.rs".into()],
            ttl_ms: 30_000,
        },
        5_000,
    );
    edited(&mut state, bob, "src/upload.rs", 5_500);

    let now = 6_000;
    let d = view(&state, now);
    assert_eq!(d.generation, 1);
    assert_eq!(d.uptime_ms, None, "the daemon fills uptime");
    assert_eq!(d.denials, None, "the store fills denials");
    let order: Vec<_> = d
        .agents
        .iter()
        .map(|row| {
            (
                row.state,
                row.host.as_str(),
                row.session.as_str(),
                row.local,
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            (AgentState::Editing, "codex", "bob-0987", true),
            (AgentState::Active, "claude-code", "alice-12", true),
        ]
    );
    assert_eq!(d.active_agents, 2);
    let alice_row = &d.agents[1];
    assert_eq!(
        alice_row.task.as_deref(),
        Some("Add retry to the upload client")
    );
    assert_eq!(alice_row.recent[0].path, "src/upload.rs");
    assert_eq!(alice_row.recent[0].age_ms, Some(4_000));
    assert_eq!(alice_row.session_id.as_deref(), Some(alice));

    assert_eq!(d.editing.len(), 1);
    assert_eq!(d.editing[0].path, "src/gate.rs");
    assert_eq!(d.editing[0].expires_in_ms, 29_000);

    assert_eq!(d.overlaps.len(), 1);
    assert_eq!(d.overlaps[0].path, "src/upload.rs");
    assert_eq!(
        d.overlaps[0].agents,
        ["claude-code alice-12", "codex bob-0987"]
    );

    let workspace = &d.workspaces[0];
    assert_eq!(workspace.sessions, 2);
    assert_eq!(workspace.coverage, None, "the daemon fills coverage");

    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    let restarted = view(&state, 10);
    assert!(
        restarted
            .agents
            .iter()
            .all(|row| row.state == AgentState::EarlierRun)
    );
    assert!(
        restarted
            .agents
            .iter()
            .all(|row| row.active_age_ms.is_none()
                && row.recent.iter().all(|file| file.age_ms.is_none()))
    );
    assert_eq!(restarted.active_agents, 0);
    assert!(restarted.editing.is_empty());
}

#[test]
fn an_agent_row_drops_an_intent_once_its_ttl_passes() {
    let mut state = ready();
    let alice = "claude-code.alice-1234567890";
    run(
        &mut state,
        "plan",
        Command::IntentSet {
            ttl_ms: Some(1_000),
            session_id: alice.into(),
            paths: vec!["src/a.rs".into()],
            summary: "update parser".into(),
        },
        100,
    );
    let intent = |now| {
        view(&state, now)
            .agents
            .into_iter()
            .find(|row| row.session_id.as_deref() == Some(alice))
            .and_then(|row| row.intent)
    };
    assert_eq!(intent(1_099).as_deref(), Some("update parser"));
    assert_eq!(intent(1_100), None);
}

#[test]
fn a_withdrawn_message_is_shown_as_withdrawn() {
    let mut state = ready();
    let alice = "claude-code.alice-1234567890";
    for id in ["h1", "h2"] {
        run(
            &mut state,
            id,
            Command::Handoff {
                session_id: alice.into(),
                text: id.into(),
                paths: vec![],
            },
            100,
        );
    }
    run(
        &mut state,
        "r1",
        Command::RetractMessage {
            workspace_id: "work".into(),
            from: Some(alice.into()),
            message_id: Some("h1".into()),
            sender_source: None,
        },
        100,
    );
    let d = view(&state, 200);
    let shown: Vec<(&str, bool)> = d
        .messages
        .iter()
        .map(|row| (row.text.as_str(), row.retracted))
        .collect();
    assert_eq!(shown, [("h2", false), ("h1", true)]);
}

#[test]
fn evidence_and_risks_are_carried_with_their_applicability() {
    let mut state = ready();
    let alice = "claude-code.alice-1234567890";
    run(
        &mut state,
        "check",
        Command::RecordCheck {
            workspace_id: "work".into(),
            name: "test".into(),
            command: "cargo test".into(),
            tree_oid: "a".repeat(40),
            head_oid: None,
            inputs: vec![],
            result: CheckResult::Failed { exit_code: 101 },
            duration_ms: 50,
            symbol_findings: None,
            report: None,
            tests: None,
            rerun: None,
            writes_before: None,
            command_id: None,
        },
        100,
    );
    run(
        &mut state,
        "note",
        Command::Remember {
            workspace_id: "work".into(),
            author: None,
            text: "Release freeze until Friday".into(),
            paths: vec![],
            symbol: None,
            tags: Vec::new(),
        },
        100,
    );
    run(
        &mut state,
        "handoff",
        Command::Handoff {
            session_id: alice.into(),
            text: "Finish the retry tests".into(),
            paths: vec!["src/upload.rs".into()],
        },
        100,
    );
    run(
        &mut state,
        "notice",
        Command::ObserveInterface {
            workspace_id: "work".into(),
            path: "src/api.rs".into(),
            changes: vec![
                records::Change {
                    before: Some("pub fn upload()".into()),
                    after: Some("pub fn upload(retries: u8)".into()),
                    ..records::Change::default()
                }
                .of("upload", "function", "signature_changed"),
            ],
            dependents: vec!["src/main.rs".into()],
        },
        200,
    );
    run(
        &mut state,
        "scan",
        Command::ObserveScan {
            workspace_id: "work".into(),
            failure: Some("git status timed out".into()),
            coverage: None,
        },
        300,
    );
    let d = view(&state, 1_000);
    assert_eq!(d.checks.len(), 1);
    assert_eq!(d.checks[0].result, CheckResult::Failed { exit_code: 101 });
    assert_eq!(d.checks[0].applies, Applicability::Unknown);
    assert_eq!(d.checks[0].age_ms, Some(900));
    assert_eq!(d.notes[0].text, "Release freeze until Friday");
    assert_eq!(
        d.messages[0].to,
        Recipient::NextSession { reserved_for: None }
    );
    assert_eq!(d.messages[0].from.as_deref(), Some(alice));
    assert_eq!(d.interface_changes[0].path, "src/api.rs");
    assert_eq!(d.interface_changes[0].dependents, ["src/main.rs"]);
    assert_eq!(
        d.workspaces[0].scan_failure.as_ref().unwrap().detail,
        "git status timed out"
    );
}

/// The largest state the core accepts in every listed respect still fits
/// one 64 KiB frame, with room for the daemon's additions.
#[test]
fn a_crowded_state_is_bounded_with_counts_of_what_was_left_out() {
    let mut state = ready();
    let quote_path = |n: usize| format!("dir\"{n}/{}", "\"\\x".repeat(160));
    for n in 0..120 {
        let session_id = format!("claude-code.{n:04}-{}", "s".repeat(100));
        langspan_core::StatusRecord::Session {
            key: session_id.clone(),
            session: records::Session::default().of(session_id.clone(), "work"),
        }
        .apply(&mut state)
        .unwrap();
        langspan_core::StatusRecord::Activity {
            key: session_id.clone(),
            activity: SessionActivity {
                session_id: session_id.clone(),
                generation: 1,
                last_ms: 10,
                summary: Some("\"<task>\" ".repeat(50)),
                touched: (0..32)
                    .map(|i| TouchedPath {
                        path: quote_path(i),
                        at_ms: 5,
                    })
                    .collect(),
                ..SessionActivity::default()
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    for n in 0..64 {
        langspan_core::StatusRecord::Note {
            key: "work".into(),
            note: records::Note {
                paths: (0..8).map(quote_path).collect(),
                ..records::Note::default()
            }
            .of(format!("note-{n}"), "work", "\"".repeat(400)),
        }
        .apply(&mut state)
        .unwrap();
    }
    for message in (0..64).map(|n| Message {
        message_id: format!("message-{n}"),
        workspace_id: "work".into(),
        from: None,
        to: Recipient::Everyone {},
        text: "\\".repeat(400),
        paths: (0..8).map(quote_path).collect(),
        acknowledged: vec![],
        retracted: false,
        remote: Default::default(),
        sender_source: None,
    }) {
        langspan_core::StatusRecord::Message {
            key: "work".into(),
            message,
        }
        .apply(&mut state)
        .unwrap();
    }
    let d = view(&state, 20);
    assert!(d.agents.len() <= DASHBOARD_AGENTS);
    assert_eq!(
        d.agents.len() as u32 + d.more_agents,
        2 + 120,
        "every agent is either shown or counted"
    );
    assert!(d.more_agents > 0);
    assert!(d.notes.len() <= DASHBOARD_ITEMS && d.more_notes > 0);
    assert!(d.messages.len() <= DASHBOARD_ITEMS && d.more_messages > 0);
    assert!(d.overlaps.len() <= DASHBOARD_ITEMS && d.more_overlaps > 0);
    let bytes = serde_json::to_vec(&Outcome::Dashboard { dashboard: d }).unwrap();
    assert!(bytes.len() < 48 * 1024, "{} bytes", bytes.len());
}

/// A session whose last tool call is a long command sends nothing while it
/// runs (issue #714). In a reply, from its prompt to its stop, it counts as
/// active past the 30 minutes after its last step; once the reply stops,
/// it is idle, as is a session with no reply under way.
#[test]
fn a_session_in_a_long_command_stays_active_until_its_reply_stops() {
    let mut state = ready();
    let (alice, bob) = ("claude-code.alice-1234567890", "codex.bob-0987654321");
    let prompt = |session: &str| Command::SessionPrompt {
        session_id: session.into(),
        summary: "build it".into(),
        line_digests: Vec::new(),
    };
    run(&mut state, "p-alice", prompt(alice), 1_000);
    run(&mut state, "p-bob", prompt(bob), 1_000);
    run(
        &mut state,
        "stop-bob",
        Command::SessionStop {
            session_id: bob.into(),
            failure: None,
            prompt_id: None,
        },
        1_500,
    );
    edited(&mut state, alice, "src/a.rs", 2_000);
    let later = 2_000 + 30 * 60_000 + 60 * 60_000;
    let state_of = |state: &State, id: &str| {
        let d = view(state, later);
        let found = row_of(&d, &format!("local:{id}"))
            .first()
            .map(|row| row.state);
        (found, d.active_agents)
    };
    assert_eq!(state_of(&state, alice), (Some(AgentState::Active), 1));
    assert_eq!(state_of(&state, bob).0, Some(AgentState::Idle));
    run(
        &mut state,
        "stop-alice",
        Command::SessionStop {
            session_id: alice.into(),
            failure: None,
            prompt_id: None,
        },
        later - 1,
    );
    assert_eq!(state_of(&state, alice), (Some(AgentState::Idle), 0));
}

fn register(state: &mut State, session: &str, workspace: &str) {
    run(
        state,
        &format!("s-{session}"),
        Command::SessionRegister {
            session_id: session.into(),
            workspace_id: workspace.into(),
            parent: None,
            headless: false,
        },
        0,
    );
}

fn workspace(state: &mut State, workspace: &str, repository: &str) {
    run(
        state,
        &format!("w-{workspace}"),
        Command::WorkspaceRegister {
            workspace_id: workspace.into(),
            root: format!("/repos/{workspace}"),
        },
        0,
    );
    run(
        state,
        &format!("g-{workspace}"),
        Command::ObserveWorkspaceGit {
            workspace_id: workspace.into(),
            repository_id: repository.into(),
            branch_ref: Some(format!("refs/heads/{workspace}")),
        },
        0,
    );
}

/// The agent row an overlap member names, by its stable ID.
fn row_of<'a>(d: &'a Dashboard, id: &str) -> Vec<&'a langspan_core::AgentRow> {
    d.agents
        .iter()
        .filter(|row| row.id.as_deref() == Some(id))
        .collect()
}

/// Two sessions share a label (the same host and first eight characters): each
/// overlap member still names exactly one row, by an ID a label cannot fake.
#[test]
fn overlap_members_name_their_sessions_by_stable_id_when_labels_collide() {
    let mut state = ready();
    let first = "claude-code.alice-12-first";
    let second = "claude-code.alice-12-second";
    register(&mut state, first, "work");
    register(&mut state, second, "work");
    edited(&mut state, first, "src/upload.rs", 1_000);
    edited(&mut state, second, "src/upload.rs", 1_000);
    let d = view(&state, 2_000);
    let overlap = &d.overlaps[0];
    assert_eq!(overlap.path, "src/upload.rs");
    assert_eq!(
        overlap.agents,
        ["claude-code alice-12", "claude-code alice-12",],
        "the labels collide"
    );
    assert_eq!(overlap.members.len(), overlap.agents.len());
    assert_eq!(overlap.more_agents, Some(0));
    let distinct: BTreeSet<&String> = overlap.members.iter().collect();
    assert_eq!(distinct.len(), 2, "{:?}", overlap.members);
    for (member, label) in overlap.members.iter().zip(&overlap.agents) {
        let rows = row_of(&d, member);
        assert_eq!(rows.len(), 1, "{member} names one row");
        let row = rows[0];
        let shown = format!("{} {}", row.host, row.session);
        assert_eq!(&shown, label, "member {member} is aligned with its label");
        assert_eq!(row.group, overlap.group, "{member}");
    }
    let locals: Vec<_> = d
        .agents
        .iter()
        .filter(|row| row.session_id.as_deref() == Some(first))
        .collect();
    assert_eq!(
        locals[0].id.as_deref(),
        Some("local:claude-code.alice-12-first")
    );
    assert!(
        d.agents
            .iter()
            .all(|row| row.id.is_some() && row.group.is_some()),
        "every row has an identity and a group"
    );
}

/// The page scopes a path's messages and notes to the path's overlap group
/// through each record's workspace. Notes on one relative path in a linked
/// worktree and in an unrelated repository resolve to the right groups.
#[test]
fn notes_on_one_path_in_unrelated_repositories_resolve_to_different_groups() {
    let mut state = ready();
    workspace(&mut state, "work", "repo-one");
    workspace(&mut state, "work-linked", "repo-one");
    workspace(&mut state, "other", "repo-two");
    for workspace in ["work", "work-linked", "other"] {
        run(
            &mut state,
            &format!("note-{workspace}"),
            Command::Remember {
                workspace_id: workspace.into(),
                author: None,
                text: format!("about src/api.rs in {workspace}"),
                paths: vec!["src/api.rs".into()],
                symbol: None,
                tags: Vec::new(),
            },
            100,
        );
    }
    let d = view(&state, 2_000);
    let group_of_note = |workspace: &str| {
        let note = d
            .notes
            .iter()
            .find(|n| n.workspace_id == workspace)
            .unwrap_or_else(|| panic!("a note in {workspace}: {:?}", d.notes));
        d.workspaces
            .iter()
            .find(|w| w.workspace_id == note.workspace_id)
            .and_then(|w| w.group.clone())
            .unwrap_or_else(|| panic!("a group for {workspace}"))
    };
    assert_eq!(group_of_note("work"), group_of_note("work-linked"));
    assert_ne!(group_of_note("work"), group_of_note("other"));
}

/// Linked worktrees of one repository share relative paths, so their work
/// on one file is one overlap; an unrelated repository's file with the same
/// name is not. Holds stay in the physical checkout that admitted them.
#[test]
fn linked_worktrees_share_an_overlap_group_and_other_repositories_do_not() {
    let mut state = ready();
    workspace(&mut state, "work", "repo-one");
    workspace(&mut state, "work-linked", "repo-one");
    workspace(&mut state, "other", "repo-two");
    let here = "claude-code.alice-1234567890";
    let linked = "codex.dana-1234567890";
    let elsewhere = "codex.erin-1234567890";
    register(&mut state, linked, "work-linked");
    register(&mut state, elsewhere, "other");
    edited(&mut state, here, "src/lib.rs", 1_000);
    run(
        &mut state,
        "hold-linked",
        Command::Admit {
            session_id: linked.into(),
            paths: vec!["src/lib.rs".into()],
            ttl_ms: 30_000,
        },
        1_000,
    );
    edited(&mut state, elsewhere, "src/lib.rs", 1_000);
    let d = view(&state, 2_000);
    let group = |session: &str| {
        d.agents
            .iter()
            .find(|row| row.session_id.as_deref() == Some(session))
            .unwrap()
            .group
            .clone()
            .unwrap()
    };
    assert_eq!(group(here), group(linked));
    assert_ne!(group(here), group(elsewhere));
    assert_eq!(d.overlaps.len(), 1, "{:?}", d.overlaps);
    let overlap = &d.overlaps[0];
    assert_eq!(overlap.group.as_deref(), Some(group(here).as_str()));
    let mut members = overlap.members.clone();
    members.sort();
    assert_eq!(
        members,
        [format!("local:{here}"), format!("local:{linked}")],
        "the unrelated repository's session is not a member"
    );
    assert!(overlap.editing);
    assert_eq!(d.editing.len(), 1);
    assert_eq!(
        d.editing[0].workspace_id, "work-linked",
        "the hold stays in its checkout"
    );
    let groups: BTreeMap<&str, Option<&str>> = d
        .workspaces
        .iter()
        .map(|row| (row.workspace_id.as_str(), row.group.as_deref()))
        .collect();
    assert_eq!(groups["work"], groups["work-linked"]);
    assert_ne!(groups["work"], groups["other"]);
    assert_eq!(groups["work"], Some(group(here).as_str()));
}

/// An overlap lists at most eight labels; the rest are counted, so a long
/// list is never read as a complete one.
#[test]
fn overlap_participants_beyond_the_label_limit_are_counted() {
    let mut state = ready();
    for n in 0..11 {
        let session = format!("codex.many-{n:02}-session");
        register(&mut state, &session, "work");
        edited(&mut state, &session, "src/crowded.rs", 1_000);
    }
    let d = view(&state, 2_000);
    let overlap = &d.overlaps[0];
    assert_eq!(overlap.agents.len(), 8);
    assert_eq!(overlap.members.len(), 8);
    assert_eq!(overlap.more_agents, Some(3));
}

/// A view from a coordinator that predates the identity fields still
/// decodes, with each field absent rather than invented.
#[test]
fn a_view_without_identity_fields_from_an_older_coordinator_still_decodes() {
    let mut state = ready();
    let alice = "claude-code.alice-1234567890";
    let bob = "codex.bob-0987654321";
    edited(&mut state, alice, "src/upload.rs", 1_000);
    edited(&mut state, bob, "src/upload.rs", 1_000);
    let mut value = serde_json::to_value(view(&state, 2_000)).unwrap();
    for row in value["agents"].as_array_mut().unwrap() {
        let row = row.as_object_mut().unwrap();
        assert!(row.remove("id").is_some() && row.remove("group").is_some());
    }
    for row in value["overlaps"].as_array_mut().unwrap() {
        let row = row.as_object_mut().unwrap();
        for field in ["group", "members", "more_agents"] {
            assert!(row.remove(field).is_some(), "{field}");
        }
    }
    for row in value["workspaces"].as_array_mut().unwrap() {
        assert!(row.as_object_mut().unwrap().remove("group").is_some());
    }
    let old: Dashboard = serde_json::from_value(value).unwrap();
    assert!(
        old.agents
            .iter()
            .all(|row| row.id.is_none() && row.group.is_none())
    );
    assert!(old.overlaps[0].members.is_empty());
    assert_eq!(old.overlaps[0].more_agents, None, "unknown, not zero");
    assert_eq!(old.overlaps[0].agents.len(), 2);
}

/// The Live view reads only the log's tail, so the view carries the clock
/// anchor recorded at boot (issue #491); a view from before it, or before
/// one is recorded, has none.
#[test]
fn the_view_carries_the_newest_clock_anchor_and_decodes_without_one() {
    let mut state = ready();
    assert_eq!(view(&state, 0).clock_anchor, None);
    let value = serde_json::to_value(view(&state, 0)).unwrap();
    assert!(value.get("clock_anchor").is_none(), "absent, not null");
    for (clock_ms, wall_ms) in [(500, 1_800_000_000_000), (900, 1_800_000_000_400)] {
        let anchor = langspan_core::ClockAnchor {
            generation: 1,
            clock_ms,
            wall_ms,
        };
        apply(&mut state, &Event::ClockAnchored { anchor }).unwrap();
        assert_eq!(view(&state, 1_000).clock_anchor, Some(anchor));
    }
    let mut value = serde_json::to_value(view(&state, 1_000)).unwrap();
    assert_eq!(
        value["clock_anchor"],
        serde_json::json!({"generation": 1, "clock_ms": 900, "wall_ms": 1_800_000_000_400u64})
    );
    value.as_object_mut().unwrap().remove("clock_anchor");
    let old: Dashboard = serde_json::from_value(value).unwrap();
    assert_eq!(old.clock_anchor, None);
}

#[test]
fn a_parent_and_its_subagents_on_one_file_are_an_overlap_with_distinct_labels() {
    let mut state = ready();
    let parent = "claude-code.alice-1234567890";
    let first = "claude-code.alice-1234567890.agent-one";
    let second = "claude-code.alice-1234567890.agent-two";
    for child in [first, second] {
        run(
            &mut state,
            &format!("s-{child}"),
            Command::SessionRegister {
                session_id: child.into(),
                workspace_id: "work".into(),
                parent: Some(parent.into()),
                headless: false,
            },
            0,
        );
    }
    edited(&mut state, parent, "src/upload.rs", 1_000);
    edited(&mut state, first, "src/upload.rs", 1_000);
    edited(&mut state, first, "src/gate.rs", 1_000);
    edited(&mut state, second, "src/gate.rs", 1_000);
    let d = view(&state, 2_000);
    let mut overlaps: Vec<_> = d
        .overlaps
        .iter()
        .map(|row| (row.path.as_str(), row.agents.clone()))
        .collect();
    overlaps.sort();
    assert_eq!(
        overlaps,
        [
            (
                "src/gate.rs",
                vec![
                    "claude-code alice-12 subagent agent-on".to_owned(),
                    "claude-code alice-12 subagent agent-tw".to_owned(),
                ]
            ),
            (
                "src/upload.rs",
                vec![
                    "claude-code alice-12".to_owned(),
                    "claude-code alice-12 subagent agent-on".to_owned(),
                ]
            ),
        ]
    );
    let gate = d
        .overlaps
        .iter()
        .find(|row| row.path == "src/gate.rs")
        .unwrap();
    assert_eq!(
        gate.members,
        [format!("local:{first}"), format!("local:{second}")]
    );
    for id in [parent, first, second] {
        assert_eq!(row_of(&d, &format!("local:{id}")).len(), 1, "{id}");
    }
}
