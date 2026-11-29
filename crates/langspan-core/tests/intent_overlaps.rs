//! What `intent set` answers with (issue #715, ADR 0047): the other running
//! sessions' work that shares a path with the new intent, across the linked
//! worktrees of one repository. Pure decisions and replay, in process.
use langspan_core::{
    Command, Event, IntentOverlap, MAX_INTENT_OVERLAPS, Outcome, OverlapKind, State, apply, decide,
};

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

fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    state
}

fn paths(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

fn set(state: &mut State, id: &str, session: &str, files: &[&str], at: u64) -> Outcome {
    run(
        state,
        id,
        Command::IntentSet {
            session_id: session.into(),
            paths: paths(files),
            summary: "plan".into(),
        },
        at,
    )
}

fn overlaps(outcome: Outcome) -> langspan_core::IntentOverlaps {
    let Outcome::Intent { overlaps, .. } = outcome else {
        panic!("not an intent outcome");
    };
    overlaps
}

#[test]
fn an_admission_on_the_same_path_is_listed() {
    let mut state = ready();
    join(&mut state, "main", "repo", "alice");
    join(&mut state, "main2", "repo", "bob");
    run(
        &mut state,
        "a",
        Command::Admit {
            session_id: "alice".into(),
            paths: paths(&["src/a.rs"]),
            ttl_ms: 60_000,
        },
        1,
    );
    let found = overlaps(set(&mut state, "i", "bob", &["src/a.rs"], 2));
    assert_eq!(
        found.entries,
        vec![IntentOverlap {
            session_id: "alice".into(),
            kind: OverlapKind::Admission,
            paths: paths(&["src/a.rs"]),
            changes: Vec::new(),
            reads: Vec::new(),
            worktree: Some("/repos/main".into()),
        }]
    );
    assert!(!found.worktrees_unavailable);
}

#[test]
fn an_intent_in_the_same_checkout_names_no_worktree() {
    let mut state = ready();
    join(&mut state, "main", "repo", "alice");
    run(
        &mut state,
        "w",
        Command::SessionRegister {
            session_id: "bob".into(),
            workspace_id: "main".into(),
            parent: None,
            headless: false,
        },
        0,
    );
    set(&mut state, "i1", "alice", &["src/a.rs", "src/b.rs"], 1);
    let found = overlaps(set(&mut state, "i2", "bob", &["src/b.rs", "src/c.rs"], 2));
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].kind, OverlapKind::Intent);
    assert_eq!(found.entries[0].paths, paths(&["src/b.rs"]));
    assert_eq!(found.entries[0].worktree, None);
}

#[test]
fn a_prompt_target_counts_and_other_repositories_and_paths_do_not() {
    let mut state = ready();
    join(&mut state, "main", "repo", "alice");
    join(&mut state, "tree", "repo", "bob");
    join(&mut state, "elsewhere", "other", "carol");
    run(
        &mut state,
        "t",
        Command::SetPromptTargets {
            session_id: "alice".into(),
            paths: paths(&["src/a.rs"]),
        },
        1,
    );
    set(&mut state, "ic", "carol", &["src/a.rs"], 1);
    let found = overlaps(set(&mut state, "ib", "bob", &["src/a.rs"], 2));
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].session_id, "alice");
    assert_eq!(found.entries[0].kind, OverlapKind::PromptTarget);
    let unrelated = overlaps(set(&mut state, "iu", "bob", &["src/z.rs"], 3));
    assert!(unrelated.is_empty());
}

#[test]
fn ended_sessions_and_expired_admissions_are_not_listed() {
    let mut state = ready();
    join(&mut state, "main", "repo", "alice");
    join(&mut state, "tree", "repo", "bob");
    join(&mut state, "third", "repo", "carol");
    set(&mut state, "ia", "alice", &["src/a.rs"], 1);
    run(
        &mut state,
        "c",
        Command::Admit {
            session_id: "carol".into(),
            paths: paths(&["src/a.rs"]),
            ttl_ms: 10,
        },
        1,
    );
    run(
        &mut state,
        "end",
        Command::SessionEnd {
            session_id: "alice".into(),
            trail: None,
        },
        2,
    );
    // Carol's admission ran out at 11.
    let found = overlaps(set(&mut state, "ib", "bob", &["src/a.rs"], 100));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_answer_is_capped_and_counts_the_rest() {
    let mut state = ready();
    join(&mut state, "me", "repo", "me");
    for n in 0..MAX_INTENT_OVERLAPS + 3 {
        let session = format!("peer{n:02}");
        join(&mut state, &format!("w{n:02}"), "repo", &session);
        set(&mut state, &format!("i{n}"), &session, &["src/a.rs"], 1);
    }
    let found = overlaps(set(&mut state, "mine", "me", &["src/a.rs"], 2));
    assert_eq!(found.entries.len(), MAX_INTENT_OVERLAPS);
    assert_eq!(found.omitted, 3);
}

#[test]
fn an_unscanned_checkout_lists_its_own_work_and_says_the_rest_is_unavailable() {
    let mut state = ready();
    join(&mut state, "main", "", "alice");
    join(&mut state, "tree", "repo", "bob");
    run(
        &mut state,
        "w",
        Command::SessionRegister {
            session_id: "carol".into(),
            workspace_id: "main".into(),
            parent: None,
            headless: false,
        },
        0,
    );
    set(&mut state, "ib", "bob", &["src/a.rs"], 1);
    set(&mut state, "ia", "alice", &["src/a.rs"], 1);
    let found = overlaps(set(&mut state, "ic", "carol", &["src/a.rs"], 2));
    assert!(found.worktrees_unavailable);
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].session_id, "alice");
}

#[test]
fn a_repeated_request_answers_the_same_and_changes_nothing() {
    let mut state = ready();
    join(&mut state, "main", "repo", "alice");
    join(&mut state, "tree", "repo", "bob");
    set(&mut state, "ia", "alice", &["src/a.rs"], 1);
    let first = set(&mut state, "ib", "bob", &["src/a.rs"], 2);
    let again = set(&mut state, "ib", "bob", &["src/a.rs"], 2);
    assert_eq!(first, again);
}
