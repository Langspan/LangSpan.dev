use super::*;
/// The state owner's check for every worker report: a report about a
/// registration is handled only while the workspace still has it.
#[test]
fn a_report_about_a_registration_the_workspace_left_is_refused() {
    let directory =
        std::env::temp_dir().join(format!("langspan-registration-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir(&directory).unwrap();
    let mut store = Store::open(&directory.join("store.sqlite")).unwrap();
    let mut step = 0;
    let mut run = |store: &mut Store, command: Command, prepared: Command| {
        step += 1;
        let execution = store
            .execute(&format!("fixture-{step}"), &command, &prepared, 1)
            .unwrap();
        assert!(
            !matches!(execution.outcome, Outcome::Error { .. }),
            "{:?}",
            execution.outcome
        );
    };
    let register = |root: &str| Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: root.into(),
    };
    let report = |of: &Registration| {
        let (reply, _) = oneshot::channel();
        Job {
            request: Request::new("report", Command::Status),
            reply,
            of: Some(of.clone()),
            completed: None,
        }
    };
    let refused = |store: &Store, of: &Registration| {
        stale_report(store.state(), &report(of)).map(|response| response.outcome)
    };
    run(&mut store, register("/work"), register("/work"));
    let first = Registration::of(store.state(), "work").unwrap();
    assert!(refused(&store, &first).is_none());
    // Switched to another checkout.
    run(
        &mut store,
        Command::WorkspaceMove {
            workspace_id: "work".into(),
            root: "/other".into(),
            switch: true,
        },
        Command::WorkspaceMoveVerified {
            workspace_id: "work".into(),
            root: "/other".into(),
            verified_overlaps: Vec::new(),
        },
    );
    assert!(matches!(
        refused(&store, &first),
        Some(Outcome::Error { code, .. }) if code == "workspace_changed"
    ));
    let switched = Registration::of(store.state(), "work").unwrap();
    assert!(refused(&store, &switched).is_none());
    // Switched back to the first checkout: a report from before
    // both switches is of an earlier registration all the same.
    run(
        &mut store,
        Command::WorkspaceMove {
            workspace_id: "work".into(),
            root: "/work".into(),
            switch: true,
        },
        Command::WorkspaceMoveVerified {
            workspace_id: "work".into(),
            root: "/work".into(),
            verified_overlaps: Vec::new(),
        },
    );
    let back = Registration::of(store.state(), "work").unwrap();
    assert_eq!(back.root, first.root);
    assert_ne!(back, first);
    assert!(matches!(
        refused(&store, &first),
        Some(Outcome::Error { code, .. }) if code == "workspace_changed"
    ));
    assert!(refused(&store, &switched).is_some());
    run(
        &mut store,
        Command::WorkspaceMove {
            workspace_id: "work".into(),
            root: "/other".into(),
            switch: true,
        },
        Command::WorkspaceMoveVerified {
            workspace_id: "work".into(),
            root: "/other".into(),
            verified_overlaps: Vec::new(),
        },
    );
    let moved = Registration::of(store.state(), "work").unwrap();
    assert!(refused(&store, &moved).is_none());
    // Removed: no registration is current.
    let remove = Command::WorkspaceRemove {
        workspace_id: "work".into(),
        apply: true,
    };
    run(&mut store, remove.clone(), remove);
    assert!(refused(&store, &moved).is_some());
    // Registered again at the same root: a new lifetime.
    run(&mut store, register("/other"), register("/other"));
    let again = Registration::of(store.state(), "work").unwrap();
    assert_eq!(again.root, moved.root);
    assert_ne!(again, moved);
    assert!(refused(&store, &moved).is_some());
    assert!(refused(&store, &again).is_none());
    drop(store);
    fs::remove_dir_all(directory).unwrap();
}

/// Issue #614: a linked worktree joins its repository as it
/// registers, not only once the background scan reaches it, so a
/// session's first briefing already shows the other worktree's
/// sessions. Real Git, because what is read is Git's common
/// directory; no scan runs here.
#[test]
fn a_worktree_joins_its_repository_as_it_registers() {
    let directory = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("langspan-register-git-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    let (main, tree, plain) = (
        directory.join("main"),
        directory.join("tree"),
        directory.join("plain"),
    );
    fs::create_dir_all(&main).unwrap();
    fs::create_dir_all(&plain).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    };
    git(&["init", "--quiet", "--initial-branch=main"]);
    git(&["commit", "--quiet", "--allow-empty", "-m", "start"]);
    git(&[
        "worktree",
        "add",
        "--quiet",
        "-b",
        "feature",
        crate::git::plain(tree.as_os_str()).to_str().unwrap(),
    ]);
    let mut store = Store::open(&directory.join("store.sqlite")).unwrap();
    let mut step = 0;
    let mut call = |store: &mut Store, command: Command| {
        step += 1;
        let request = Request::new(format!("fixture-{step}"), command);
        let inputs =
            super::super::workspace_reader::read_for_test(store.state(), &directory, &request);
        let outcome = handle(store, None, &directory, request, inputs).outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        outcome
    };
    for (id, root) in [("main", &main), ("tree", &tree), ("plain", &plain)] {
        let root = root.to_str().unwrap().to_owned();
        let workspace_id = id.to_owned();
        call(
            &mut store,
            Command::WorkspaceRegister { workspace_id, root },
        );
        call(
            &mut store,
            Command::SessionRegister {
                session_id: format!("{id}-session"),
                workspace_id: id.into(),
                parent: None,
                headless: false,
            },
        );
    }
    let git_of = |store: &Store, id: &str| store.state().workspace_git().get(id).cloned();
    let main_git = git_of(&store, "main").expect("main's repository is recorded");
    let tree_git = git_of(&store, "tree").expect("tree's repository is recorded");
    // The ID the scan records, from the shared common directory.
    let common = fs::canonicalize(main.join(".git")).unwrap();
    let repository = crate::git::observer::repository_id(common.to_str().unwrap());
    assert_eq!(
        (main_git.repository_id, tree_git.repository_id),
        (repository.clone(), repository)
    );
    assert_eq!(
        (main_git.branch_ref, tree_git.branch_ref),
        (
            Some("refs/heads/main".to_owned()),
            Some("refs/heads/feature".to_owned())
        )
    );
    // A directory outside Git registers with no repository.
    assert!(git_of(&store, "plain").is_none());
    call(
        &mut store,
        Command::SessionPrompt {
            session_id: "tree-session".into(),
            summary: "Add retry".into(),
            line_digests: Vec::new(),
        },
    );
    let brief = Command::Brief {
        session_id: "main-session".into(),
        max_peers: 5,
        deliver: false,
        mid_turn: false,
        left: Vec::new(),
        recent: false,
        recent_window_ms: None,
        mcp: false,
        changes_only: false,
        confirm: false,
        confirm_messages: false,
        confirm_inflight: false,
        remote_messages: false,
    };
    let Outcome::Briefing { briefing } = call(&mut store, brief) else {
        panic!("a briefing");
    };
    let peers: Vec<&str> = briefing
        .peers
        .iter()
        .map(|peer| peer.session_id.as_str())
        .collect();
    assert_eq!(peers, ["tree-session"]);
    drop(store);
    fs::remove_dir_all(directory).unwrap();
}
