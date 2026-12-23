//! Which registration takes over a bound workspace (issue #726). Compiled
//! into the library's tests from `src/daemon/prepare.rs`, as the rule is
//! private to the coordinator.

use super::*;
use crate::fs::core_scratch;
use langspan_core::{Event, apply, decide};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Old {
    Gone,
    Directory,
    File,
}

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_register.txt"
        ),
        8,
    ))]

    /// Every candidate checkout is tried in each case: a bound ID moves only
    /// from a root that is gone to the top of a checkout of its repository.
    #[test]
    fn only_a_gone_roots_own_repository_takes_its_workspace_over(
        old in prop::sample::select(vec![Old::Gone, Old::Directory, Old::File]),
        name in "[a-z]{1,8}",
    ) {
        let scratch = core_scratch::Scratch::new();
        let base = scratch.path();
        let deadline = || Instant::now() + Duration::from_secs(20);
        let git = |at: &Path, args: &[&str]| {
            crate::git::output(at, args, deadline(), 8192).unwrap();
        };
        let (main, other, plain) = (base.join("main"), base.join("other"), base.join("plain"));
        for directory in [&main, &other, &plain] {
            fs::create_dir(directory).unwrap();
        }
        for repository in [&main, &other] {
            git(repository, &["init", "--quiet"]);
        }
        let as_author = [
            "-c", "user.name=t", "-c", "user.email=t@example.com",
            "commit", "--quiet", "--allow-empty", "-m", "first",
        ];
        git(&main, &as_author);
        let linked = base.join("linked");
        git(&main, &["worktree", "add", "--quiet", "--detach", linked.to_str().unwrap()]);
        let below = linked.join(&name);
        fs::create_dir(&below).unwrap();
        let bound = base.join(format!("bound-{name}"));
        match old {
            Old::Gone => {}
            Old::Directory => fs::create_dir(&bound).unwrap(),
            Old::File => fs::write(&bound, "").unwrap(),
        }
        let common = fs::canonicalize(main.join(".git")).unwrap();
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        for (id, command) in [
            ("register", Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: bound.to_str().unwrap().into(),
            }),
            ("git", Command::ObserveWorkspaceGit {
                workspace_id: "work".into(),
                repository_id: crate::git::observer::repository_id(common.to_str().unwrap()),
                branch_ref: None,
            }),
        ] {
            for event in decide(&state, &command, id, 0).events {
                apply(&mut state, &event).unwrap();
            }
        }
        for (candidate, same_repository_top) in [
            (&main, true), (&linked, true), (&below, false), (&other, false), (&plain, false),
        ] {
            let taken = registered_binding(&state, "work", candidate, deadline());
            let moved_to = match &taken {
                None => None,
                Some(Command::WorkspaceMoveVerified { root, .. }) => Some(root.as_str()),
                Some(other) => panic!("{other:?}"),
            };
            let expected = (old == Old::Gone && same_repository_top)
                .then(|| candidate.to_str().unwrap());
            prop_assert_eq!(moved_to, expected, "{:?} to {:?}", old, candidate);
        }
    }
}
