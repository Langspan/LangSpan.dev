use super::*;

/// Removed worktrees and unmounted volumes, on real directories: scans
/// skip both, and only a removed worktree loses its source index.
#[test]
fn a_missing_root_is_not_scanned_and_only_a_removed_one_is_retired() {
    let base = std::env::temp_dir().join(format!("langspan-retire-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for dir in ["a", "z"] {
        fs::create_dir_all(base.join(dir)).unwrap();
    }
    let mut store = Store::open(&base.join("store.sqlite")).unwrap();
    let roots = [
        ("a", base.join("a")),
        ("gone", base.join("gone")),
        ("unmounted", base.join("volume/worktree")),
        ("z", base.join("z")),
    ];
    for (id, root) in &roots {
        let workspace_id = (*id).to_owned();
        let begins = Command::SessionRegister {
            session_id: format!("in-{id}"),
            workspace_id: workspace_id.clone(),
            parent: None,
            headless: false,
        };
        let root = root.to_str().unwrap().into();
        let register = Command::WorkspaceRegister { workspace_id, root };
        for (step, command) in [register, begins].iter().enumerate() {
            let execution = store
                .execute(&format!("fixture-{id}-{step}"), command, command, 1)
                .unwrap();
            assert!(
                !matches!(execution.outcome, Outcome::Error { .. }),
                "{:?}",
                execution.outcome
            );
        }
    }
    let state = store.state();
    let next = |after: Option<&str>| {
        next_workspace(state, &langspan_core::live_workspaces(state), after).map(|(id, _)| id)
    };
    assert_eq!(next(None).as_deref(), Some("a"));
    assert_eq!(
        next(Some("a")).as_deref(),
        Some("z"),
        "skips both missing roots"
    );
    assert_eq!(next(Some("z")).as_deref(), Some("a"), "wraps around");

    assert!(retired(&base.join("gone")));
    assert!(!retired(&base.join("volume/worktree")));
    assert!(!retired(&base.join("a")));
    assert_eq!(indexed_workspaces(state), ["a", "unmounted", "z"]);

    fs::create_dir_all(base.join("volume/worktree")).unwrap();
    assert_eq!(next(Some("a")).as_deref(), Some("unmounted"));
    let _ = fs::remove_dir_all(&base);
}
