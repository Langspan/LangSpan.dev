//! Named contracts on an intent (issue #716, ADR 0047): two live intents in
//! one repository conflict when one changes a contract the other changes or
//! reads; two reads don't. Pure decisions and replay, in process.
use langspan_core::{Command, Event, Outcome, OverlapKind, State, apply, decide};

fn run(state: &mut State, id: &str, command: Command, at: u64) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, at);
    assert_eq!(*state, before, "decisions stay pure");
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

/// Registers `workspace` of `repository` (scanned unless `repository` is
/// empty) and a session in it.
fn join(state: &mut State, workspace: &str, repository: &str, session: &str) {
    let root = format!("/repos/{workspace}");
    run(
        state,
        &format!("w-{workspace}"),
        Command::WorkspaceRegister {
            workspace_id: workspace.into(),
            root,
        },
        0,
    );
    if !repository.is_empty() {
        run(
            state,
            &format!("g-{workspace}"),
            Command::ObserveWorkspaceGit {
                workspace_id: workspace.into(),
                repository_id: repository.into(),
                branch_ref: Some("refs/heads/main".into()),
            },
            0,
        );
    }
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

fn plan(state: &mut State, id: &str, session: &str, changes: &[&str], reads: &[&str]) -> Outcome {
    let keys = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    run(
        state,
        id,
        Command::IntentPlan {
            session_id: session.into(),
            paths: vec!["src/a.rs".into()],
            summary: "plan".into(),
            changes: keys(changes),
            reads: keys(reads),
            parts: Vec::new(),
        },
        1,
    )
}

fn two_sessions() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    join(&mut state, "main", "repo", "alice");
    join(&mut state, "main2", "repo", "bob");
    state
}

fn contract_entries(outcome: Outcome) -> Vec<langspan_core::IntentOverlap> {
    let Outcome::Intent { overlaps, .. } = outcome else {
        panic!("not an intent outcome: {outcome:?}");
    };
    overlaps
        .entries
        .into_iter()
        .filter(|entry| entry.kind == OverlapKind::Contract)
        .collect()
}

#[test]
fn a_change_and_a_read_of_one_contract_conflict_both_ways() {
    let mut state = two_sessions();
    assert!(contract_entries(plan(&mut state, "a", "alice", &["event-types"], &[])).is_empty());
    let seen_by_bob = contract_entries(plan(&mut state, "b", "bob", &[], &["event-types"]));
    assert_eq!(seen_by_bob.len(), 1);
    assert_eq!(seen_by_bob[0].session_id, "alice");
    assert_eq!(seen_by_bob[0].changes, ["event-types"]);
    assert!(seen_by_bob[0].reads.is_empty());
    // Alice declaring again sees Bob's read of what she changes.
    let seen_by_alice = contract_entries(plan(&mut state, "c", "alice", &["event-types"], &[]));
    assert_eq!(seen_by_alice.len(), 1);
    assert_eq!(seen_by_alice[0].session_id, "bob");
    assert_eq!(seen_by_alice[0].reads, ["event-types"]);
}

#[test]
fn two_changes_conflict_and_two_reads_do_not() {
    let mut state = two_sessions();
    plan(&mut state, "a", "alice", &["mcp-tools"], &["wire-protocol"]);
    let both_change = contract_entries(plan(&mut state, "b", "bob", &["mcp-tools"], &[]));
    assert_eq!(both_change[0].changes, ["mcp-tools"]);
    let both_read = contract_entries(plan(&mut state, "c", "bob", &[], &["wire-protocol"]));
    assert!(both_read.is_empty());
}

#[test]
fn an_ended_intent_conflicts_with_nothing() {
    let mut state = two_sessions();
    plan(&mut state, "a", "alice", &["event-types"], &[]);
    run(
        &mut state,
        "e",
        Command::IntentEnd {
            session_id: "alice".into(),
        },
        2,
    );
    assert!(contract_entries(plan(&mut state, "b", "bob", &[], &["event-types"])).is_empty());
}

#[test]
fn a_key_outside_the_reservation_form_is_refused_naming_the_rule() {
    let mut state = two_sessions();
    for bad in ["", "Event-Types", "has space", &"k".repeat(65)] {
        let Outcome::Error { message, .. } = plan(&mut state, "a", "alice", &[bad], &[]) else {
            panic!("{bad:?} was accepted");
        };
        assert!(message.contains("1 to 64 lowercase"), "{message}");
    }
    let nine: Vec<String> = (0..9).map(|n| format!("k{n}")).collect();
    let refs: Vec<&str> = nine.iter().map(String::as_str).collect();
    assert!(matches!(
        plan(&mut state, "b", "alice", &[], &refs),
        Outcome::Error { .. }
    ));
}

#[test]
fn keys_are_sorted_and_a_changed_key_is_not_also_read() {
    let mut state = two_sessions();
    let Outcome::Intent { intent, .. } =
        plan(&mut state, "a", "alice", &["b", "a", "a"], &["a", "c"])
    else {
        panic!("not an intent");
    };
    assert_eq!(intent.changes, ["a", "b"]);
    assert_eq!(intent.reads, ["c"]);
}

/// Older stored intents carry no contracts.
#[test]
fn an_intent_stored_without_contracts_reads_as_none() {
    let old =
        r#"{"session_id":"s","workspace_id":"w","paths":["a.rs"],"summary":"","generation":1}"#;
    let intent: langspan_core::Intent = serde_json::from_str(old).unwrap();
    assert!(intent.changes.is_empty() && intent.reads.is_empty());
    assert_eq!(serde_json::to_string(&intent).unwrap(), old);
}

/// A changes-only briefing, as a prompt hook asks for it.
fn brief(state: &mut State, id: &str, session: &str, at: u64) -> langspan_core::Briefing {
    let command = Command::Brief {
        session_id: session.into(),
        max_peers: 8,
        deliver: true,
        mid_turn: false,
        recent: false,
        recent_window_ms: None,
        mcp: false,
        left: Vec::new(),
        changes_only: true,
        confirm: false,
        remote_messages: false,
    };
    match run(state, id, command, at) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("not a briefing: {other:?}"),
    }
}

#[test]
fn both_sessions_are_told_a_met_contract_once_each() {
    let mut state = two_sessions();
    plan(&mut state, "a", "alice", &["event-types"], &[]);
    plan(&mut state, "b", "bob", &[], &["event-types"]);
    let bob = brief(&mut state, "k1", "bob", 2);
    assert_eq!(bob.peers.len(), 1);
    assert_eq!(bob.peers[0].session_id, "alice");
    assert_eq!(bob.peers[0].contract_changes, ["event-types"]);
    assert!(bob.peers[0].contract_reads.is_empty());
    let alice = brief(&mut state, "k2", "alice", 2);
    assert_eq!(alice.peers[0].session_id, "bob");
    assert_eq!(alice.peers[0].contract_reads, ["event-types"]);
    // Told once: the next changes-only briefing of either has no line.
    for (id, session) in [("k3", "bob"), ("k4", "alice")] {
        let again = brief(&mut state, id, session, 3);
        assert!(
            again
                .peers
                .iter()
                .all(|peer| peer.contract_changes.is_empty() && peer.contract_reads.is_empty()),
            "{session} was told twice"
        );
    }
}

#[test]
fn two_reads_make_no_briefing_line() {
    let mut state = two_sessions();
    plan(&mut state, "a", "alice", &[], &["wire-protocol"]);
    plan(&mut state, "b", "bob", &[], &["wire-protocol"]);
    let bob = brief(&mut state, "k1", "bob", 2);
    assert!(
        bob.peers
            .iter()
            .all(|peer| peer.contract_changes.is_empty() && peer.contract_reads.is_empty())
    );
}
