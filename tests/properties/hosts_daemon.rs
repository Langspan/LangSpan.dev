//! Properties of what a session is told of other worktrees that fixed bugs
//! violated: #194, #614 and #1335. Compiled into the library's tests from
//! `src/daemon/index_queries.rs`.

use super::*;
use crate::daemon::repository;
use crate::git::test_support::git;
use crate::graph::{Index, ScanView};
use crate::hook::hosts_support::{self, Scratch};
use langspan_core::{Outcome, Session, StatusRecord, Workspace, WorkspaceGit};
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn config(cases: u32) -> ProptestConfig {
    hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_daemon.txt"
        ),
        cases,
    )
}

const CALLER: &str = "pub fn run() -> u8 { parse_config() }\n";

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

/// `main`, two linked worktrees of it and a repository of its own, each
/// with a committed caller of `parse_config`.
fn checkouts(base: &Path) -> [PathBuf; 4] {
    let roots = ["main", "tree-a", "tree-b", "apart"].map(|dir| base.join(dir));
    for root in [&roots[0], &roots[3]] {
        fs::create_dir_all(root.join("src")).unwrap();
        git(root, &["init", "--quiet"]);
        fs::write(root.join("src/committed.rs"), CALLER).unwrap();
        git(root, &["add", "src/committed.rs"]);
        git(root, &["commit", "--quiet", "-m", "base"]);
    }
    for tree in &roots[1..3] {
        let tree = tree.to_str().unwrap();
        git(&roots[0], &["worktree", "add", "--quiet", "--detach", tree]);
    }
    roots
}

/// Index `files` as a complete scan would, each new there when `dirty`.
fn scan(index: &mut Index, id: &str, root: &Path, files: &[(String, String)], dirty: bool) {
    let mut scan = ScanView::default();
    for (path, text) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        scan.files.insert(path.clone(), digest);
        if dirty {
            scan.dirty.insert(path.clone(), None);
        }
    }
    for _ in 0..2 {
        index.update(id, root, 0, &scan, 1_000, soon()).unwrap();
    }
}

fn register(state: &mut State, id: &str, root: &Path, repository_id: &str) {
    StatusRecord::Workspace {
        key: id.into(),
        workspace: Workspace {
            workspace_id: id.into(),
            root: root.to_str().unwrap().into(),
            verified_overlaps: Vec::new(),
        },
    }
    .apply(state)
    .unwrap();
    StatusRecord::WorkspaceGit {
        key: id.into(),
        git: WorkspaceGit {
            workspace_id: id.into(),
            repository_id: repository_id.into(),
            branch_ref: None,
        },
    }
    .apply(state)
    .unwrap();
}

fn brief(session: String) -> Command {
    Command::Brief {
        session_id: session,
        max_peers: 8,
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
    }
}

/// What became of a worktree after the scan that saw its uncommitted callers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Since {
    Unchanged,
    Reverted,
    Removed,
}

proptest! {
    #![proptest_config(config(16))]

    /// Issue #194: a session is told of a name another worktree is adding
    /// when any of its files uses it, or is the session's copy of the file
    /// that defines it, and not otherwise.
    #[test]
    fn a_session_is_told_of_a_name_its_files_define_or_use(
        name in "[a-z]{4,8}_new",
        callers in prop::collection::vec(any::<bool>(), 3),
        looked_at in prop::collection::vec(any::<bool>(), 4),
    ) {
        let scratch = Scratch::new("told");
        let base = &scratch.0;
        let mut index = Index::open(&base.join("graph.sqlite3")).unwrap();
        let mut state = State::default();
        let (main, tree) = (base.join("main"), base.join("tree"));
        register(&mut state, "main", &main, "repo");
        register(&mut state, "tree", &tree, "repo");
        let session = format!("s-{name}");
        StatusRecord::Session {
            key: session.clone(),
            session: Session {
                session_id: session.as_str().into(),
                last_contact_wall_ms: 0,
                contact_origin_ms: None,
                workspace_id: "main".into(),
                generation: 0,
                parent: None,
                headless: false,
            },
        }
        .apply(&mut state)
        .unwrap();
        let defines = "src/api.rs".to_owned();
        let mine: Vec<(String, String)> =
            std::iter::once((defines.clone(), "pub fn old_name() -> u8 { 0 }\n".to_owned()))
                .chain(callers.iter().enumerate().map(|(n, calls)| {
                    let called = if *calls { name.as_str() } else { "unrelated" };
                    (format!("src/f{n}.rs"), format!("pub fn f{n}() -> u8 {{ {called}() }}\n"))
                }))
                .collect();
        let theirs = [(defines, format!("pub fn {name}() -> u8 {{ 0 }}\n"))];
        scan(&mut index, "main", &main, &mine, false);
        scan(&mut index, "tree", &tree, &theirs, true);
        let concerned: BTreeSet<String> = mine
            .iter()
            .zip(&looked_at)
            .filter(|(_, looked)| **looked)
            .map(|((path, _), _)| path.clone())
            .collect();
        let uses = callers.iter().zip(&looked_at[1..]).any(|(calls, looked)| *calls && *looked);
        let expected = if looked_at[0] || uses { vec![name.as_str()] } else { Vec::new() };
        let (found, partial) =
            brief_inflight(&index, &state, &session, "main", &concerned).unwrap();
        prop_assert!(!partial);
        let told: Vec<&str> = found.iter().map(|symbol| symbol.name.as_str()).collect();
        prop_assert_eq!(told, expected, "{:?}", concerned);
    }
}

/// Issue #1335: a rename is held only for a worktree that exists and a
/// file that is uncommitted there now, whatever the last scan saw: it saw
/// both callers uncommitted, and one is committed. An answer leaves out a
/// caller its Git budget had no time to check, so each may name only current
/// callers, and one given the time names them all.
#[test]
fn a_rename_is_held_only_for_callers_uncommitted_now() {
    let checkouts_at = Scratch::new("holds");
    let roots = checkouts(&checkouts_at.0);
    proptest!(config(8), |(since in prop::collection::vec(
            prop::sample::select(&[Since::Unchanged, Since::Reverted, Since::Removed][..]),
            2,
        ))| {
        let scratch = Scratch::new("holds-index");
        let base = &scratch.0;
        let mut index = Index::open(&base.join("graph.sqlite3")).unwrap();
        let mut state = State::default();
        let common = crate::git::identity(&roots[0], soon()).unwrap().common_dir;
        let repo = crate::git::observer::repository_id(common.to_str().unwrap());
        register(&mut state, "main", &roots[0], &repo);
        let caller = |path: &str| (path.to_owned(), CALLER.to_owned());
        let mut expected = BTreeSet::new();
        for (n, since) in since.iter().enumerate() {
            let root = match since {
                Since::Removed => base.join(format!("gone-{n}")),
                _ => roots[n + 1].clone(),
            };
            let id = format!("tree-{n}");
            register(&mut state, &id, &root, &repo);
            let files = [caller("src/committed.rs"), caller("src/extra.rs")];
            scan(&mut index, &id, &root, &files, true);
            match since {
                Since::Unchanged => {
                    let worktree = root.to_str().unwrap().to_owned();
                    expected.insert((worktree, "src/extra.rs".to_owned()));
                }
                Since::Reverted => fs::remove_file(root.join("src/extra.rs")).unwrap(),
                Since::Removed => fs::remove_dir_all(&root).unwrap(),
            }
        }
        let by = soon();
        loop {
            let named: BTreeSet<(String, String)> =
                peer_callers(&state, &index, "main", &["parse_config".to_owned()])
                    .unwrap()
                    .into_iter()
                    .flat_map(|callers| {
                        let worktree = callers.worktree;
                        callers.paths.into_iter().map(move |path| (worktree.clone(), path))
                    })
                    .collect();
            prop_assert!(named.is_subset(&expected), "{since:?}: {named:?}");
            if named == expected {
                break;
            }
            prop_assert!(Instant::now() < by, "{since:?}: {named:?}, not {expected:?}");
        }
    });
}

/// Issue #614: a session's first briefing names the sessions already in
/// other worktrees of its repository, with no scan having run, and none
/// of another repository (checkout 3).
#[test]
fn a_first_briefing_names_peers_in_linked_worktrees_before_any_scan() {
    let checkouts_at = Scratch::new("grouped");
    let roots = checkouts(&checkouts_at.0);
    proptest!(config(8), |(order in Just([0_usize, 1, 2, 3]).prop_shuffle())| {
        let scratch = Scratch::new("grouped-store");
        let base = &scratch.0;
        let mut store = Store::open(&base.join("langspan.sqlite3")).unwrap();
        let mut now = 1_000;
        let mut run = |store: &mut Store, command: Command| {
            now += 1;
            let id = format!("r{now}");
            let outcome = store.execute(&id, &command, &command, now).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
            outcome
        };
        for (n, at) in order.iter().enumerate() {
            let (id, session) = (format!("w{at}"), format!("s{at}"));
            let root = roots[*at].to_str().unwrap().to_owned();
            run(&mut store, Command::WorkspaceRegister {
                workspace_id: id.clone(),
                root: root.clone(),
            });
            if let Some(command) = repository::read(&id, &root) {
                repository::record(&mut store, command, 1_000);
            }
            run(&mut store, Command::SessionRegister {
                session_id: session.clone(),
                workspace_id: id,
                parent: None,
                headless: false,
            });
            run(&mut store, Command::SessionPrompt {
                session_id: session.clone(),
                summary: format!("Task {at}"),
                line_digests: Vec::new(),
            });
            let outcome = run(&mut store, brief(session));
            let Outcome::Briefing { briefing } = outcome else {
                return Err(TestCaseError::fail(format!("{outcome:?}")));
            };
            let named: BTreeSet<String> =
                briefing.peers.iter().map(|peer| peer.session_id.to_string()).collect();
            let expected: BTreeSet<String> = order[..n]
                .iter()
                .filter(|peer| (**peer == 3) == (*at == 3))
                .map(|peer| format!("s{peer}"))
                .collect();
            prop_assert_eq!(named, expected, "session {} of {:?}", at, order);
        }
    });
}
