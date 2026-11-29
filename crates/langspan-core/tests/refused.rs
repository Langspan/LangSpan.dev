//! Issue #714: the dashboard showed no active agent while six worked,
//! because each hook's workspace registration was refused (the ID was bound
//! to a checkout that had moved) and none of the sessions was registered.
//! In-process: the refusals the daemon keeps and the activity rule.
use langspan_core::{
    AgentState, BRIEF_HORIZON_MS, Command, Event, MAX_REFUSED, Outcome, Refusals, State, apply,
    decide,
};

fn run(state: &mut State, id: &str, command: Command, now: u64) {
    let decision = decide(state, &command, id, now);
    assert!(
        !matches!(decision.outcome, Outcome::Error { .. }),
        "{:?}",
        decision.outcome
    );
    for event in decision.events {
        apply(state, &event).unwrap();
    }
}

fn registered_at(root: &str) -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "shared".into(),
            root: root.into(),
        },
        0,
    );
    state
}

#[test]
fn a_refused_registration_names_the_root_the_id_is_bound_to() {
    let state = registered_at("/old/shared");
    // The hook asks to register the ID at the checkout's new root, and is
    // refused: the daemon notes each refusal.
    let refused = decide(
        &state,
        &Command::WorkspaceRegister {
            workspace_id: "shared".into(),
            root: "/new/shared".into(),
        },
        "w2",
        1_000,
    );
    assert!(
        matches!(&refused.outcome, Outcome::Error { code, .. } if code == "workspace_conflict"),
        "{:?}",
        refused.outcome
    );
    let mut refusals = Refusals::default();
    refusals.record("shared".into(), "/new/shared".into(), 1_000);
    refusals.record("shared".into(), "/new/shared".into(), 4_000);
    refusals.record("shared".into(), "/other/shared".into(), 2_000);
    let rows = refusals.rows(&state, 5_000);
    let seen: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.root.as_str(),
                row.registered_root.as_str(),
                row.refusals,
                row.age_ms,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("/new/shared", "/old/shared", 2, 1_000),
            ("/other/shared", "/old/shared", 1, 3_000),
        ]
    );
}

#[test]
fn a_resolved_old_or_unknown_refusal_is_not_shown() {
    let mut refusals = Refusals::default();
    refusals.record("shared".into(), "/new/shared".into(), 1_000);
    refusals.record("gone".into(), "/new/gone".into(), 1_000);
    // The person moved the ID to the refused root: nothing is left to fix.
    assert!(
        refusals
            .rows(&registered_at("/new/shared"), 2_000)
            .is_empty()
    );
    // Still bound elsewhere, but refused longer ago than the horizon.
    let state = registered_at("/old/shared");
    assert_eq!(refusals.rows(&state, 1_000 + BRIEF_HORIZON_MS).len(), 1);
    assert!(refusals.rows(&state, 1_001 + BRIEF_HORIZON_MS).is_empty());
}

#[test]
fn the_record_keeps_the_most_recent_refusals_up_to_its_bound() {
    let state = registered_at("/old/shared");
    let mut refusals = Refusals::default();
    for at in 0..=MAX_REFUSED as u64 {
        refusals.record("shared".into(), format!("/new/{at}"), 1_000 + at);
    }
    // The same pair again is not a new entry.
    refusals.record("shared".into(), format!("/new/{MAX_REFUSED}"), 2_000);
    let roots: Vec<String> = refusals
        .rows(&state, 3_000)
        .into_iter()
        .map(|row| row.root)
        .collect();
    // The newest first; `/new/0`, refused longest ago, made way.
    let expected: Vec<String> = (1..=MAX_REFUSED)
        .rev()
        .map(|at| format!("/new/{at}"))
        .collect();
    assert_eq!(roots, expected);
}

#[test]
fn the_rows_shown_fit_their_share_of_one_frame() {
    let state = registered_at("/old/shared");
    let mut refusals = Refusals::default();
    // Roots that encode at six bytes a character, each clipped to 240.
    for at in 0..MAX_REFUSED {
        let root = format!("/{at}{}", "\u{1}".repeat(400));
        refusals.record("shared".into(), root, 1_000 + at as u64);
    }
    let rows = refusals.rows(&state, 2_000);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|row| row.root.chars().count() == 240));
    assert!(serde_json::to_vec(&rows).unwrap().len() <= 4 * 1024);
}

/// The issue asked whether a session whose last tool call is a long command
/// drops out of the count. The hook's request at the command's start is the
/// session's last sign of work; Claude Code stops a foreground command after
/// ten minutes, well inside the horizon, so the session stays active.
#[test]
fn a_session_whose_last_tool_call_is_a_long_command_stays_active() {
    let mut state = registered_at("/old/shared");
    let session = "claude-code.long-1234567890";
    run(
        &mut state,
        "s",
        Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "shared".into(),
            parent: None,
            headless: true,
        },
        0,
    );
    // The command's PreToolUse hook reaches the daemon, which notes it.
    run(
        &mut state,
        "seen",
        Command::SessionSeen {
            session_id: session.into(),
        },
        1_000,
    );
    let view = |now: u64| match decide(&state, &Command::Dashboard, "read", now).outcome {
        Outcome::Dashboard { dashboard } => dashboard,
        other => panic!("{other:?}"),
    };
    let ten_minutes = 10 * 60 * 1000;
    let running = view(1_000 + ten_minutes);
    assert_eq!(running.active_agents, 1);
    assert_eq!(running.agents[0].state, AgentState::Active);
    let quiet = view(1_001 + BRIEF_HORIZON_MS);
    assert_eq!(quiet.active_agents, 0);
    assert_eq!(quiet.agents[0].state, AgentState::Idle);
}
