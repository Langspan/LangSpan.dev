//! A rename in one worktree of a repository, seen from another (issue
//! #194): a write check judges the change in the worktree that made it.
use crate::records;

use langspan_core::{
    BRIEF_HORIZON_MS, CallSite, Command, IndexedNames, InterfaceNotice, Outcome, Standing,
    StandingQuestion, Standings, State, SymbolRef, call_breaks, call_candidates,
    standing_questions,
};
use records::{Change, ok, run};
use std::collections::BTreeMap;

/// Two worktrees of one repository, `main` and `tree`, and `other` in
/// another repository. Alice works in `tree`, Bob in `main`, Dave in
/// `other`. Alice renamed `parse_config` to `load_config` in `tree`.
fn renamed() -> State {
    let mut state = records::booted();
    for (id, root, repository) in [
        ("main", "/repos/app", "repo-app"),
        ("tree", "/repos/app-tree", "repo-app"),
        ("other", "/repos/other", "repo-other"),
    ] {
        ok(run(
            &mut state,
            &format!("w-{id}"),
            records::workspace(id, root),
            0,
        ));
        let git = Command::ObserveWorkspaceGit {
            workspace_id: id.into(),
            repository_id: repository.into(),
            branch_ref: Some("refs/heads/main".into()),
        };
        ok(run(&mut state, &format!("g-{id}"), git, 0));
    }
    for (session, workspace) in [("alice", "tree"), ("bob", "main"), ("dave", "other")] {
        ok(run(
            &mut state,
            &format!("s-{session}"),
            records::session(session, workspace),
            0,
        ));
    }
    let edit = Command::Observe {
        session_id: "alice".into(),
        operation_id: "op-a1".into(),
        source: "test".into(),
        tool: "Write".into(),
        paths: vec!["src/config.rs".into()],
        result: langspan_core::ToolResult::Succeeded,
        lease_id: None,
    };
    ok(run(&mut state, "o-a1", edit, 10));
    let notice = Command::ObserveInterface {
        workspace_id: "tree".into(),
        path: "src/config.rs".into(),
        changes: vec![
            Change {
                before: Some("pub fn parse_config(text: &str) -> usize".into()),
                after: Some("pub fn load_config(text: &str) -> usize".into()),
                after_name: Some("load_config".into()),
                before_name: Some("parse_config".into()),
                evidence: Some("same_body".into()),
                ..Change::default()
            }
            .of("parse_config", "function", "renamed"),
        ],
        unwatched: false,
    };
    ok(run(&mut state, "notice-1", notice, 20));
    state
}

fn notice(state: &State) -> &InterfaceNotice {
    &state.interface_notices()["tree"][0]
}

fn call() -> CallSite {
    CallSite {
        path: "src/report.rs".into(),
        line: 2,
        name: "parse_config".into(),
        args: 1,
        member: true,
    }
}

/// `tree`'s index: `load_config` defined where the notice says, and no
/// `parse_config` left.
fn tree_index(complete: bool) -> BTreeMap<String, IndexedNames> {
    let definition = SymbolRef {
        path: "src/config.rs".into(),
        name: "load_config".into(),
        kind: "function".into(),
        signature: "pub fn load_config(text: &str) -> usize".into(),
        exported: true,
        ..SymbolRef::default()
    };
    BTreeMap::from([(
        "tree".to_owned(),
        IndexedNames {
            definitions: vec![definition],
            complete,
        },
    )])
}

#[test]
fn a_rename_in_another_worktree_is_judged_in_that_worktrees_index() {
    let state = renamed();
    let candidates = call_candidates(&state, "bob", &[call()], &none(), 30).unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|(workspace, names)| (workspace.as_str(), names.iter().cloned().collect()))
            .collect::<Vec<(&str, Vec<(String, String)>)>>(),
        [(
            "tree",
            ["load_config", "parse_config"]
                .map(|name| (name.into(), "src/config.rs".into()))
                .to_vec()
        )]
    );
    let breaks = call_breaks(&state, "bob", &[call()], &none(), &tree_index(true), 30).unwrap();
    assert_eq!(breaks.len(), 1, "{breaks:?}");
    assert_eq!(breaks[0].change, "renamed");
    assert_eq!(breaks[0].after_name.as_deref(), Some("load_config"));
    assert_eq!(breaks[0].worktree.as_deref(), Some("/repos/app-tree"));
    assert_eq!(breaks[0].by_session, "alice");

    assert!(
        call_breaks(&state, "bob", &[call()], &none(), &BTreeMap::new(), 30)
            .unwrap()
            .is_empty()
    );
    assert!(
        call_breaks(&state, "bob", &[call()], &none(), &tree_index(false), 30)
            .unwrap()
            .is_empty()
    );
    assert!(
        call_candidates(&state, "dave", &[call()], &none(), 30)
            .unwrap()
            .is_empty()
    );
    assert!(
        call_breaks(&state, "dave", &[call()], &none(), &tree_index(true), 30)
            .unwrap()
            .is_empty()
    );
    let carol = Command::SessionRegister {
        session_id: "carol".into(),
        workspace_id: "tree".into(),
        parent: None,
        headless: false,
    };
    let mut state = state;
    ok(run(&mut state, "s-carol", carol, 30));
    let breaks = call_breaks(&state, "carol", &[call()], &none(), &tree_index(true), 30).unwrap();
    assert_eq!(breaks[0].worktree, None);
}

fn none() -> Standings {
    Standings::new()
}

/// `tree`'s rename notice standing as `standing` for Bob's checkout.
fn standing(state: &State, standing: Standing) -> Standings {
    Standings::from([(
        ("tree".to_owned(), notice(state).notice_id.clone()),
        standing,
    )])
}

fn bob_told(state: &State, standings: &Standings, now: u64) -> bool {
    !call_candidates(state, "bob", &[call()], standings, now)
        .unwrap()
        .is_empty()
        && !call_breaks(state, "bob", &[call()], standings, &tree_index(true), now)
            .unwrap()
            .is_empty()
}

/// Issue #217: a change committed on another worktree's branch and not in
/// the asking checkout's `HEAD` is told whatever its age and whether or not
/// its session has ended; one in that `HEAD` is not; an uncommitted change,
/// or one Git did not answer for, keeps the earlier rules.
#[test]
fn a_committed_unmerged_change_is_told_until_the_peers_base_holds_it() {
    let mut state = renamed();
    let late = 20 + BRIEF_HORIZON_MS + 1;
    let questions = standing_questions(&state, "bob", &[call()], late).unwrap();
    assert_eq!(
        questions,
        [StandingQuestion {
            workspace_id: "tree".into(),
            notice_id: notice(&state).notice_id.clone(),
            path: "src/config.rs".into(),
        }]
    );
    assert!(
        standing_questions(&state, "dave", &[call()], 30)
            .unwrap()
            .is_empty()
    );
    let other = CallSite {
        name: "unrelated".into(),
        ..call()
    };
    assert!(
        standing_questions(&state, "bob", &[other], 30)
            .unwrap()
            .is_empty()
    );
    let carol = Command::SessionRegister {
        session_id: "carol".into(),
        workspace_id: "tree".into(),
        parent: None,
        headless: false,
    };
    ok(run(&mut state, "s-carol", carol, 30));
    assert!(
        standing_questions(&state, "carol", &[call()], 30)
            .unwrap()
            .is_empty()
    );

    assert!(bob_told(
        &state,
        &standing(&state, Standing::Unmerged),
        late
    ));
    for left in [
        none(),
        standing(&state, Standing::Uncommitted),
        standing(&state, Standing::Merged),
    ] {
        assert!(!bob_told(&state, &left, late), "{left:?}");
    }
    assert!(!bob_told(&state, &standing(&state, Standing::Merged), 30));
    assert!(bob_told(
        &state,
        &standing(&state, Standing::Uncommitted),
        30
    ));

    let end = Command::SessionEnd {
        session_id: "alice".into(),
    };
    ok(run(&mut state, "end-alice", end, 30));
    assert!(bob_told(&state, &standing(&state, Standing::Unmerged), 40));
    assert!(!bob_told(
        &state,
        &standing(&state, Standing::Uncommitted),
        40
    ));
    assert!(!bob_told(&state, &none(), 40));
}

/// Issue #881: a session in another worktree is told of a rename in its
/// briefing once it has read a file that uses the old name, before it writes a caller. The core is what decides who is
/// told, so no daemon is needed.
#[test]
fn a_rename_in_another_worktree_is_briefed_once_a_calling_file_is_read() {
    fn brief(state: &mut State, session: &str, id: &str, now: u64) -> langspan_core::Briefing {
        let command = Command::BriefPrepared {
            session_id: session.into(),
            max_peers: 8,
            deliver: true,
            mid_turn: false,
            recent: false,
            mcp: false,
            changes_only: false,
            confirm: false,
            confirm_messages: false,
            confirm_inflight: false,
            defer_messages: false,
            left: Vec::new(),
            inflight: Vec::new(),
            mentioned: records::BriefPrepared::mentioned(&[("parse_config", &["src/report.rs"])]),
        };
        match ok(run(state, id, command, now)) {
            Outcome::Briefing { briefing } => briefing,
            other => panic!("{other:?}"),
        }
    }
    let mut state = renamed();
    assert!(
        brief(&mut state, "bob", "b-1", 30)
            .interface_changes
            .is_empty()
    );

    let read = Command::Observe {
        session_id: "bob".into(),
        operation_id: "op-b1".into(),
        source: "test".into(),
        tool: "Read".into(),
        paths: vec!["src/report.rs".into()],
        result: langspan_core::ToolResult::Succeeded,
        lease_id: None,
    };
    ok(run(&mut state, "o-b1", read, 31));
    let briefing = brief(&mut state, "bob", "b-2", 32);
    assert_eq!(briefing.interface_changes.len(), 1, "{briefing:?}");
    assert_eq!(briefing.interface_changes[0].affected, ["src/report.rs"]);
    assert_eq!(
        briefing.interface_changes[0].by_session.as_deref(),
        Some("alice")
    );

    let read = Command::Observe {
        session_id: "dave".into(),
        operation_id: "op-d1".into(),
        source: "test".into(),
        tool: "Read".into(),
        paths: vec!["src/report.rs".into()],
        result: langspan_core::ToolResult::Succeeded,
        lease_id: None,
    };
    ok(run(&mut state, "o-d1", read, 33));
    assert!(
        brief(&mut state, "dave", "b-3", 34)
            .interface_changes
            .is_empty()
    );
}

#[test]
fn git_is_asked_about_every_change_a_write_could_break() {
    let mut state = renamed();
    let name = |n: usize| format!("function_{n}");
    for n in 0..20 {
        let path = format!("src/{n}.rs");
        let edit = Command::Observe {
            session_id: "alice".into(),
            operation_id: format!("op-{n}"),
            source: "test".into(),
            tool: "Write".into(),
            paths: vec![path.clone()],
            result: langspan_core::ToolResult::Succeeded,
            lease_id: None,
        };
        ok(run(&mut state, &format!("edit-{n}"), edit, 20));
        let removed = Command::ObserveInterface {
            workspace_id: "tree".into(),
            path,
            changes: vec![
                Change {
                    before: Some(format!("pub fn {}()", name(n))),
                    ..Change::default()
                }
                .of(name(n), "function", "removed"),
            ],
            unwatched: false,
        };
        ok(run(&mut state, &format!("removed-{n}"), removed, 20));
    }
    let calls: Vec<CallSite> = (0..20)
        .map(|n| CallSite {
            name: name(n),
            ..call()
        })
        .collect();
    let asked = standing_questions(&state, "bob", &calls, 30).unwrap();
    assert_eq!(asked.len(), 20);
}
