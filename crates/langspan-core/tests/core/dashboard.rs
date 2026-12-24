//! The answer `swarm view` and `swarm wait` read: every session of this
//! machine and its state, bounded to one transport frame, and read-only.
use crate::records;

use langspan_core::{
    AgentRow, AgentState, BRIEF_HORIZON_MS, Command, DASHBOARD_AGENTS, Dashboard, Event, Outcome,
    SessionActivity, State, ToolResult, apply, decide,
};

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

    let d = view(&state, 6_000);
    let order: Vec<_> = (d.agents.iter())
        .map(|row| (row.state, row.host.as_str(), row.session.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            (AgentState::Editing, "codex", "bob-0987"),
            (AgentState::Active, "claude-code", "alice-12"),
        ]
    );
    assert_eq!(d.agents[0].editing, ["src/gate.rs"]);
    let alice_row = &d.agents[1];
    assert_eq!(
        alice_row.task.as_deref(),
        Some("Add retry to the upload client")
    );
    assert_eq!(alice_row.session_id.as_deref(), Some(alice));
    assert_eq!(alice_row.active_age_ms, Some(4_000));
    assert_eq!(d.denials, None, "the store fills denials");

    apply(&mut state, &Event::Booted { generation: 2 }).unwrap();
    let restarted = view(&state, 10);
    assert_eq!(restarted.agents.len(), 2);
    for row in &restarted.agents {
        assert_eq!(row.state, AgentState::EarlierRun);
        assert_eq!((row.active_age_ms, row.editing.len()), (None, 0));
    }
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

/// More sessions than the answer lists still fit one 64 KiB frame, with room
/// for the store's additions.
#[test]
fn a_crowded_state_is_bounded_to_one_frame() {
    let mut state = ready();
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
                ..SessionActivity::default()
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    let d = view(&state, 20);
    assert!((10..=DASHBOARD_AGENTS).contains(&d.agents.len()));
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
        (row_of(&d, id).state, active(&d))
    };
    assert_eq!(state_of(&state, alice), (AgentState::Active, 1));
    assert_eq!(state_of(&state, bob).0, AgentState::Idle);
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
    assert_eq!(state_of(&state, alice), (AgentState::Idle, 0));
}

/// Issue #714: Claude Code stops a foreground command after ten minutes, so a
/// session last heard at the start of one is still active then.
#[test]
fn a_session_is_active_for_the_briefing_horizon_after_its_last_hook() {
    let mut state = ready();
    let bob = "codex.bob-0987654321";
    let seen = Command::SessionSeen {
        session_id: bob.into(),
    };
    run(&mut state, "seen", seen, 1_000);
    let at = |now| row_of(&view(&state, now), bob).state;
    assert_eq!(at(1_000 + 10 * 60_000), AgentState::Active);
    assert_eq!(at(1_000 + BRIEF_HORIZON_MS), AgentState::Active);
    assert_eq!(at(1_001 + BRIEF_HORIZON_MS), AgentState::Idle);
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

/// The one row of session `id`.
fn row_of<'a>(d: &'a Dashboard, id: &str) -> &'a AgentRow {
    let mut rows = (d.agents.iter()).filter(|row| row.session_id.as_deref() == Some(id));
    let row = rows.next().expect("a row of its own");
    assert!(rows.next().is_none(), "{id} is listed twice");
    row
}

fn active(d: &Dashboard) -> usize {
    let at_work = |row: &&AgentRow| matches!(row.state, AgentState::Editing | AgentState::Active);
    d.agents.iter().filter(at_work).count()
}
