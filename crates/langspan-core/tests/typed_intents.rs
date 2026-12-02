//! Typed intents (issue #33, ADR 0017): a rename, signature change, removal or
//! move of a named symbol is told to the other session when its plan or its
//! files meet the name, and each side hears of the other. Pure decisions and
//! replay, in process; the index's answer is given in `TypedMentions`.
use std::collections::BTreeSet;

use langspan_core::{
    Briefing, Command, Event, IntentPart, Outcome, PartKind, State, ToolResult, TypedMentions,
    apply, decide,
};

fn run(state: &mut State, id: &str, command: Command, at: u64) -> Outcome {
    let decision = decide(state, &command, id, at);
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

fn two_sessions() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "main".into(),
            root: "/repos/app".into(),
        },
        0,
    );
    run(
        &mut state,
        "g",
        Command::ObserveWorkspaceGit {
            workspace_id: "main".into(),
            repository_id: "repo".into(),
            branch_ref: Some("refs/heads/main".into()),
        },
        0,
    );
    for session in ["alice", "bob"] {
        run(
            &mut state,
            session,
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "main".into(),
                parent: None,
                headless: false,
            },
            0,
        );
    }
    state
}

fn part(kind: PartKind, symbol: &str, to: Option<&str>) -> IntentPart {
    IntentPart {
        kind,
        symbol: symbol.into(),
        to: to.map(Into::into),
    }
}

fn declare(state: &mut State, session: &str, path: &str, parts: Vec<IntentPart>) -> Outcome {
    run(
        state,
        &format!("i-{session}-{}", path.replace('/', "-")),
        Command::IntentPlan {
            session_id: session.into(),
            paths: vec![path.into()],
            summary: "plan".into(),
            changes: Vec::new(),
            reads: Vec::new(),
            parts,
        },
        1_000,
    )
}

fn edited(state: &mut State, session: &str, path: &str) {
    run(
        state,
        &format!("o-{session}-{}", path.replace('/', "-")),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{session}-{}", path.replace('/', "-")),
            source: "test".into(),
            tool: "Edit".into(),
            paths: vec![path.into()],
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        2_000,
    );
}

/// A briefing of `session` with the index finding `symbol` mentioned in `files`.
fn briefed(
    state: &mut State,
    session: &str,
    mentions: &[(&str, &[&str])],
    complete: bool,
) -> Briefing {
    let typed = TypedMentions {
        files: mentions
            .iter()
            .map(|(symbol, files)| {
                (
                    (*symbol).to_owned(),
                    files.iter().map(|file| (*file).to_owned()).collect(),
                )
            })
            .collect(),
        complete,
    };
    let Outcome::Briefing { briefing } = run(
        state,
        &format!("b-{session}-{}", state.generation()),
        Command::BriefPrepared {
            session_id: session.into(),
            max_peers: 8,
            deliver: true,
            mid_turn: false,
            recent: false,
            recent_window_ms: None,
            mcp: false,
            left: Vec::new(),
            changes_only: false,
            confirm: false,
            remote_messages: false,
            inflight: Vec::new(),
            inflight_partial: false,
            mentioned: BTreeSet::new(),
            typed,
        },
        3_000,
    ) else {
        panic!("not a briefing");
    };
    briefing
}

fn rename_upload() -> Vec<IntentPart> {
    vec![part(PartKind::Rename, "upload", Some("put_file"))]
}

/// alice's rename of `upload` meets bob's recent file that mentions it, and
/// each of the two is told of the other.
#[test]
fn a_rename_is_told_to_the_session_whose_files_mention_the_name_and_to_the_renamer() {
    let mut state = two_sessions();
    declare(&mut state, "alice", "src/net.rs", rename_upload());
    edited(&mut state, "alice", "src/net.rs");
    edited(&mut state, "bob", "src/cli.rs");
    let mentions: &[(&str, &[&str])] = &[("upload", &["src/cli.rs"])];

    let bob = briefed(&mut state, "bob", mentions, true);
    let alice_line = &bob.peers[0];
    assert_eq!(alice_line.session_id, "alice");
    assert_eq!(alice_line.predicted.len(), 1);
    let theirs = &alice_line.predicted[0];
    assert_eq!(
        (theirs.kind, theirs.symbol.as_str(), theirs.to.as_deref()),
        (PartKind::Rename, "upload", Some("put_file"))
    );
    assert!(!theirs.yours);
    assert_eq!(theirs.paths, ["src/cli.rs"]);
    assert!(!alice_line.prediction_unavailable);

    let alice = briefed(&mut state, "alice", mentions, true);
    let bob_line = &alice.peers[0];
    assert_eq!(bob_line.session_id, "bob");
    assert_eq!(bob_line.predicted.len(), 1);
    assert!(bob_line.predicted[0].yours);
    assert_eq!(bob_line.predicted[0].paths, ["src/cli.rs"]);
}

/// Two intents on different symbols in one file make no line.
#[test]
fn unrelated_symbols_in_one_file_predict_nothing() {
    let mut state = two_sessions();
    declare(
        &mut state,
        "alice",
        "src/net.rs",
        vec![part(PartKind::Rename, "upload", Some("put_file"))],
    );
    declare(
        &mut state,
        "bob",
        "src/net.rs",
        vec![part(PartKind::Remove, "download", None)],
    );
    edited(&mut state, "bob", "src/net.rs");
    edited(&mut state, "alice", "src/net.rs");
    // The index finds each name only in a file neither session works on.
    let mentions: &[(&str, &[&str])] = &[("upload", &["src/other.rs"]), ("download", &[])];
    for session in ["alice", "bob"] {
        let briefing = briefed(&mut state, session, mentions, true);
        assert!(
            briefing.peers.iter().all(|peer| peer.predicted.is_empty()),
            "{session}: {:?}",
            briefing.peers
        );
    }
}

/// Both plans naming one symbol conflict without any file.
#[test]
fn two_plans_on_one_symbol_conflict_without_a_file() {
    let mut state = two_sessions();
    declare(&mut state, "alice", "src/net.rs", rename_upload());
    declare(
        &mut state,
        "bob",
        "src/api.rs",
        vec![part(PartKind::ChangeSignature, "upload", None)],
    );
    edited(&mut state, "alice", "src/net.rs");
    edited(&mut state, "bob", "src/api.rs");
    let briefing = briefed(&mut state, "bob", &[], true);
    let predicted = &briefing.peers[0].predicted;
    assert_eq!(predicted.len(), 1);
    assert!(predicted[0].paths.is_empty() && !predicted[0].yours);
}

/// Without a complete scan the typed parts are shown with the words that
/// prediction is unavailable, and no file-based line is invented.
#[test]
fn without_a_complete_scan_prediction_says_it_is_unavailable() {
    let mut state = two_sessions();
    declare(&mut state, "alice", "src/net.rs", rename_upload());
    edited(&mut state, "alice", "src/net.rs");
    edited(&mut state, "bob", "src/cli.rs");
    let briefing = briefed(&mut state, "bob", &[], false);
    let alice = &briefing.peers[0];
    assert!(alice.prediction_unavailable);
    assert!(alice.predicted.is_empty());
    // Nobody has a typed part: nothing to be unavailable.
    let mut plain = two_sessions();
    edited(&mut plain, "bob", "src/cli.rs");
    edited(&mut plain, "alice", "src/net.rs");
    let briefing = briefed(&mut plain, "bob", &[], false);
    assert!(
        briefing
            .peers
            .iter()
            .all(|peer| !peer.prediction_unavailable)
    );
}

#[test]
fn a_typed_part_is_validated_and_kept_on_the_intent() {
    let mut state = two_sessions();
    let message = |outcome: Outcome| match outcome {
        Outcome::Error { message, .. } => message,
        other => panic!("accepted: {other:?}"),
    };
    assert!(
        message(declare(
            &mut state,
            "alice",
            "a.rs",
            vec![part(PartKind::Rename, "upload", None)]
        ))
        .contains("--to")
    );
    assert!(
        message(declare(
            &mut state,
            "alice",
            "a.rs",
            vec![part(PartKind::Remove, "upload", Some("x"))]
        ))
        .contains("drop --to")
    );
    assert!(
        message(declare(
            &mut state,
            "alice",
            "a.rs",
            vec![part(PartKind::Remove, "has space", None)]
        ))
        .contains("symbol")
    );
    let nine: Vec<IntentPart> = (0..9)
        .map(|n| part(PartKind::Remove, &format!("s{n}"), None))
        .collect();
    assert!(message(declare(&mut state, "alice", "a.rs", nine)).contains("at most 8"));
    let Outcome::Intent { intent, .. } = declare(&mut state, "alice", "a.rs", rename_upload())
    else {
        panic!("not an intent");
    };
    assert_eq!(intent.parts, rename_upload());
    assert_eq!(state.intents()["alice"].parts, rename_upload());
}
