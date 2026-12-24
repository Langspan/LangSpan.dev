//! The other worktrees' uncommitted callers of the names a write renames
//! or removes (issue #213), for the hook to hold that write once. Read
//! from the index and answered, never recorded.

use super::super::workspace_reader::Inputs;
use super::{PROTOCOL_VERSION, Response, Store, check_calls, error, inflight_worktrees, relayed};
use langspan_core::NOTICE_DEPENDENTS;
use langspan_core::{Command, ErrorCode, Outcome, PeerCallers, State};
use std::time::Instant;

/// Worktrees one answer names callers in, at most.
const MAX_CALLER_WORKTREES: usize = 8;
/// Bytes of JSON one answer's callers take at most, a quarter of a frame.
const CALLER_BYTES: usize = 16 * 1024;

/// A `CheckCalls` answer: the break check of its calls (`check_calls`)
/// with the peers' callers of its `renamed` names. With renamed names
/// alone no notice is read, and `ready` says only that there is an index.
pub(in crate::daemon) fn checked_calls(
    store: &mut Store,
    graph: Option<&crate::graph::Index>,
    request_id: String,
    command: &Command,
    inputs: Inputs,
) -> Response {
    let generation = store.state().generation();
    let Command::CheckCalls {
        session_id,
        calls,
        renamed,
    } = command
    else {
        return error(
            request_id,
            generation,
            ErrorCode::Internal,
            "not a write check",
        );
    };
    if !renamed.is_empty()
        && let Err(e) = langspan_core::validate_renamed(store.state(), session_id, renamed)
    {
        return relayed(request_id, generation, e.code, e.message);
    }
    let (standings, callers) = inputs.into_call_check();
    let ready = callers.is_some();
    let callers = callers.unwrap_or_default();
    if !calls.is_empty() || renamed.is_empty() {
        return check_calls(
            store, graph, request_id, session_id, calls, callers, &standings,
        );
    }
    Response {
        version: PROTOCOL_VERSION,
        request_id,
        replayed: false,
        generation,
        lease_valid: None,
        outcome: Outcome::CallBreaks {
            breaks: Vec::new(),
            coverage: Default::default(),
            ready,
            callers,
        },
    }
}

/// The files of each other worktree of `workspace_id`'s repository that
/// differ from that worktree's `HEAD` and mention a name of `renamed`, at
/// most `NOTICE_DEPENDENTS` per worktree and name, in at most
/// `MAX_CALLER_WORKTREES` worktrees in workspace order. The index only
/// proposes files; each is read on disk before it is named. A worktree
/// without a complete scan names no callers, so the hold errs toward
/// letting the write through.
pub(in crate::daemon) fn peer_callers(
    state: &State,
    graph: &crate::graph::Index,
    workspace_id: &str,
    renamed: &[String],
) -> Result<Vec<PeerCallers>, crate::Error> {
    let mut callers = Vec::new();
    let Some(repo) = state.workspace_git().get(workspace_id) else {
        return Ok(callers);
    };
    if renamed.is_empty() {
        return Ok(callers);
    }
    let deadline = Instant::now() + super::standing_budget();
    for (other, registration) in inflight_worktrees(state, workspace_id)
        .into_iter()
        .take_while(|_| Instant::now() < deadline)
        .filter(|(_, registration)| registration.root.is_dir())
        .take(MAX_CALLER_WORKTREES)
    {
        if !graph.has_inflight_callers(&registration, renamed)? {
            continue;
        }
        let Some(dirty) = crate::git::observer::worktree_changes(
            &registration.root,
            &repo.repository_id,
            deadline,
        ) else {
            continue;
        };
        if dirty.is_empty() || Instant::now() >= deadline {
            continue;
        }
        let mut by_name = vec![Vec::new(); renamed.len()];
        let mut remaining = dirty.iter();
        'batches: while Instant::now() < deadline
            && by_name.iter().any(|paths| paths.len() < NOTICE_DEPENDENTS)
        {
            let batch: Vec<_> = remaining.by_ref().take(NOTICE_DEPENDENTS).collect();
            if batch.is_empty() {
                break;
            }
            for (name, paths) in renamed.iter().zip(&mut by_name) {
                if paths.len() == NOTICE_DEPENDENTS {
                    continue;
                }
                if Instant::now() >= deadline {
                    break 'batches;
                }
                let files = graph.caller_candidates(&registration, name, &batch)?;
                for (path, digest) in files {
                    if Instant::now() >= deadline {
                        break 'batches;
                    }
                    if still_mentions(&registration.root, &path, &digest, name, deadline) {
                        paths.push(path);
                        if paths.len() == NOTICE_DEPENDENTS {
                            break;
                        }
                    }
                }
            }
        }
        let worktree = registration.root.to_string_lossy().into_owned();
        let sessions = langspan_core::live_sessions(state, other);
        for (name, paths) in renamed.iter().zip(by_name) {
            if !paths.is_empty() {
                callers.push(PeerCallers {
                    name: name.clone(),
                    worktree: worktree.clone(),
                    sessions: sessions.clone(),
                    paths,
                });
            }
        }
    }
    Ok(within_budget(callers))
}

fn still_mentions(
    root: &std::path::Path,
    path: &str,
    digest: &str,
    name: &str,
    deadline: Instant,
) -> bool {
    crate::git::observer::regular_content(root, path, langspan_graph::MAX_SOURCE_BYTES, deadline)
        .is_some_and(|(current, bytes)| {
            current == digest
                || langspan_graph::Language::for_path(path)
                    .and_then(|lang| langspan_graph::extract(lang, &bytes).ok())
                    .is_some_and(|graph| graph.references.iter().any(|r| r.name == name))
        })
}

/// `callers` cut to `CALLER_BYTES` of JSON in all, so that the answer
/// fits one frame with its breaks: an entry's last paths go first, then
/// the entries that no longer fit with any path.
fn within_budget(callers: Vec<PeerCallers>) -> Vec<PeerCallers> {
    let mut kept = Vec::new();
    let mut used = 0;
    for mut entry in callers {
        while !entry.paths.is_empty() {
            let bytes = serde_json::to_vec(&entry).map_or(usize::MAX, |json| json.len());
            if used + bytes <= CALLER_BYTES {
                used += bytes;
                kept.push(entry);
                break;
            }
            entry.paths.pop();
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{Command, Outcome};
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("langspan-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Index `files` of one worktree as a complete scan would, each listed
    /// in `dirty` as differing from `HEAD` (new there, so Git is not read).
    fn scan(
        index: &mut crate::graph::Index,
        workspace_id: &str,
        root: &Path,
        files: &[(&str, &str)],
        dirty: &[&str],
    ) {
        let mut scan = crate::graph::ScanView::default();
        for (path, text) in files {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
            scan.files.insert((*path).to_owned(), digest);
        }
        for path in dirty {
            scan.dirty.insert((*path).to_owned(), None);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        for _ in 0..2 {
            index
                .update(workspace_id, root, 0, &scan, 1_000, deadline)
                .unwrap();
        }
    }

    fn state(roots: &[(&str, &Path)]) -> State {
        let mut state = State::default();
        for (id, root) in roots {
            langspan_core::StatusRecord::Workspace {
                key: (*id).into(),
                workspace: langspan_core::Workspace {
                    workspace_id: (*id).into(),
                    root: root.to_str().unwrap().into(),
                    verified_overlaps: Vec::new(),
                },
            }
            .apply(&mut state)
            .unwrap();
            langspan_core::StatusRecord::WorkspaceGit {
                key: (*id).into(),
                git: langspan_core::WorkspaceGit {
                    workspace_id: (*id).into(),
                    repository_id: repository(root),
                    branch_ref: None,
                },
            }
            .apply(&mut state)
            .unwrap();
        }
        for (session, workspace) in [("alice", "main"), ("bob", "tree")] {
            langspan_core::StatusRecord::Session {
                key: session.into(),
                session: langspan_core::Session {
                    session_id: session.into(),
                    last_contact_wall_ms: 0,
                    contact_origin_ms: None,
                    workspace_id: workspace.into(),
                    generation: 0,
                    parent: None,
                    headless: false,
                },
            }
            .apply(&mut state)
            .unwrap();
        }
        state
    }

    const CALLER: &str = "fn run() -> u8 { parse_config() }\n";

    fn fixture_git(root: &Path, args: &[&str]) {
        let mut configured = vec![
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ];
        configured.extend_from_slice(args);
        crate::git::output(
            root,
            &configured,
            Instant::now() + Duration::from_secs(10),
            8192,
        )
        .unwrap();
    }

    impl Scratch {
        fn linked(&self) -> (PathBuf, PathBuf) {
            let (main, tree) = (self.0.join("main"), self.0.join("tree"));
            fs::create_dir_all(main.join("src")).unwrap();
            fixture_git(&main, &["init", "--quiet"]);
            fs::write(main.join("src/clean.rs"), CALLER).unwrap();
            fixture_git(&main, &["add", "src/clean.rs"]);
            fixture_git(&main, &["commit", "--quiet", "-m", "base"]);
            fixture_git(
                &main,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--detach",
                    crate::git::plain(tree.as_os_str()).to_str().unwrap(),
                ],
            );
            (main, tree)
        }
    }

    fn repository(root: &Path) -> String {
        let git = crate::git::identity(root, Instant::now() + Duration::from_secs(10)).unwrap();
        crate::git::observer::repository_id(git.common_dir.to_str().unwrap())
    }

    /// The most callers an answer can find (8 worktrees, 8 names, 32 long
    /// paths each) are cut to the budget, keeping whole entries first.
    #[test]
    fn the_callers_of_one_answer_fit_their_byte_budget() {
        let entry = |worktree: usize, name: usize| PeerCallers {
            name: format!("name_{name}"),
            worktree: format!("/work/tree-{worktree}"),
            sessions: vec!["claude-code.bob".into()],
            paths: (0..NOTICE_DEPENDENTS)
                .map(|n| format!("src/{}/{n}.rs", "d".repeat(400)))
                .collect(),
        };
        let all: Vec<PeerCallers> = (0..MAX_CALLER_WORKTREES)
            .flat_map(|w| (0..langspan_core::MAX_RENAMED).map(move |n| entry(w, n)))
            .collect();
        let kept = within_budget(all.clone());
        assert!(serde_json::to_vec(&kept).unwrap().len() <= CALLER_BYTES + kept.len() + 2);
        assert!(!kept.is_empty() && kept.iter().all(|entry| !entry.paths.is_empty()));
        assert_eq!(kept[0].paths, all[0].paths[..kept[0].paths.len()]);
        let small = vec![PeerCallers {
            paths: vec!["src/caller.rs".into()],
            ..entry(0, 0)
        }];
        assert_eq!(within_budget(small.clone()), small);
    }

    #[test]
    fn checking_a_clean_indexed_peer_starts_no_git_process() {
        const TRACE: &str = "LANGSPAN_TEST_RENAME_TRACE";
        let Some(trace) = std::env::var_os(TRACE) else {
            let scratch = Scratch::new("clean-rename-trace");
            let trace = scratch.0.join("trace.json");
            let test = std::thread::current();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test.name().unwrap(), "--nocapture"])
                .env(TRACE, &trace)
                .env("GIT_TRACE2_EVENT", &trace)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        };
        let scratch = Scratch::new("clean-rename-peer");
        let (main, tree) = scratch.linked();
        let state = state(&[("main", &main), ("tree", &tree)]);
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        scan(&mut index, "tree", &tree, &[("src/clean.rs", CALLER)], &[]);
        let before = fs::metadata(&trace).unwrap().len();
        assert!(before > 0);
        assert!(
            peer_callers(&state, &index, "main", &["parse_config".into()])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::metadata(trace).unwrap().len(),
            before,
            "clean peer started Git"
        );
    }

    #[test]
    fn a_full_rename_hold_skips_remaining_dirty_candidates() {
        let scratch = Scratch::new("rename-caller-limit");
        let (main, tree) = scratch.linked();
        let database = scratch.0.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&database).unwrap();
        let state = state(&[("main", &main), ("tree", &tree)]);
        let paths: Vec<_> = (0..=NOTICE_DEPENDENTS)
            .map(|n| format!("src/caller_{n:03}.rs"))
            .collect();
        let dirty: Vec<_> = paths.iter().map(String::as_str).collect();
        let files: Vec<_> = dirty.iter().map(|&path| (path, CALLER)).collect();
        scan(&mut index, "tree", &tree, &files, &dirty);
        let db = rusqlite::Connection::open(database).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE files SET digest = x'ff' WHERE workspace_id = 'tree' AND path = ?1",
                [paths.last().unwrap()],
            )
            .unwrap(),
            1
        );
        let callers = peer_callers(&state, &index, "main", &["parse_config".into()]).unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].paths, paths[..NOTICE_DEPENDENTS]);

        db.execute(
            "UPDATE files SET digest = scan_digest WHERE workspace_id = 'tree' AND path = ?1",
            [paths.last().unwrap()],
        )
        .unwrap();
        fs::write(tree.join(&paths[0]), "fn run() {}").unwrap();
        let callers = peer_callers(&state, &index, "main", &["parse_config".into()]).unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].paths, paths[1..]);
    }

    #[test]
    fn index_writes_for_another_worktree_during_the_check_hide_no_caller() {
        let scratch = Scratch::new("rename-callers-busy-index");
        let (main, tree) = scratch.linked();
        let database = scratch.0.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&database).unwrap();
        let state = state(&[("main", &main), ("tree", &tree)]);
        let dirty = ["src/caller.rs"];
        scan(&mut index, "tree", &tree, &[(dirty[0], CALLER)], &dirty);
        let done = std::sync::atomic::AtomicBool::new(false);
        let ordering = std::sync::atomic::Ordering::Relaxed;
        let missed = std::thread::scope(|threads| {
            threads.spawn(|| {
                let db = rusqlite::Connection::open(&database).unwrap();
                while !done.load(ordering) {
                    db.execute(
                        "INSERT INTO roots VALUES ('elsewhere', '/elsewhere', 0)
                         ON CONFLICT(workspace_id) DO UPDATE SET revision = revision + 1",
                        [],
                    )
                    .unwrap();
                }
            });
            let missed = (0..40)
                .filter(|_| {
                    let found = peer_callers(&state, &index, "main", &["parse_config".into()]);
                    found.unwrap().len() != 1
                })
                .count();
            done.store(true, ordering);
            missed
        });
        assert_eq!(missed, 0, "of 40 checks");
    }

    #[test]
    fn another_worktrees_uncommitted_callers_of_a_renamed_name_are_found() {
        let scratch = Scratch::new("rename-callers");
        let (main, tree) = scratch.linked();
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        let mut state = state(&[("main", &main), ("tree", &tree)]);
        let renamed = ["parse_config".to_owned()];
        let found = |index: &crate::graph::Index, state: &State| {
            peer_callers(state, index, "main", &renamed).unwrap()
        };
        assert!(found(&index, &state).is_empty());
        scan(
            &mut index,
            "tree",
            &tree,
            &[("src/caller.rs", CALLER), ("src/clean.rs", CALLER)],
            &["src/caller.rs"],
        );
        scan(
            &mut index,
            "main",
            &main,
            &[("src/own.rs", CALLER)],
            &["src/own.rs"],
        );
        assert_eq!(
            found(&index, &state),
            [PeerCallers {
                name: "parse_config".into(),
                worktree: tree.to_string_lossy().into_owned(),
                sessions: vec!["bob".into()],
                paths: vec!["src/caller.rs".into()],
            }]
        );
        assert!(
            peer_callers(&state, &index, "main", &["unused".to_owned()])
                .unwrap()
                .is_empty()
        );
        assert!(
            peer_callers(&state, &index, "main", &[])
                .unwrap()
                .is_empty()
        );
        let mut activity = state.activity().get("bob").cloned().unwrap_or_default();
        activity.ended = true;
        langspan_core::StatusRecord::Activity {
            key: "bob".into(),
            activity,
        }
        .apply(&mut state)
        .unwrap();
        assert_eq!(found(&index, &state)[0].sessions, Vec::<String>::new());
        let mut git = state.workspace_git()["tree"].clone();
        git.repository_id = "other".into();
        langspan_core::StatusRecord::WorkspaceGit {
            key: "tree".into(),
            git,
        }
        .apply(&mut state)
        .unwrap();
        assert!(found(&index, &state).is_empty());
    }

    /// The daemon's answer to a check of renamed names alone, from a real
    /// store file: the callers, and a bounded request.
    #[test]
    fn a_check_of_renamed_names_alone_answers_the_peers_callers() {
        let scratch = Scratch::new("rename-check");
        let (main, tree) = scratch.linked();
        let mut store = crate::store::Store::open(&scratch.0.join("state.sqlite3")).unwrap();
        for (id, root) in [("main", &main), ("tree", &tree)] {
            fs::create_dir_all(root).unwrap();
            let root = root.to_str().unwrap().to_owned();
            let reg = Command::WorkspaceRegister {
                workspace_id: id.into(),
                root: root.clone(),
            };
            let reg_v = Command::WorkspaceRegisterVerified {
                workspace_id: id.into(),
                root,
                verified_overlaps: Vec::new(),
            };
            let git = Command::ObserveWorkspaceGit {
                workspace_id: id.into(),
                repository_id: repository(&main),
                branch_ref: None,
            };
            let sess = Command::SessionRegister {
                session_id: format!("{id}-session"),
                workspace_id: id.into(),
                parent: None,
                headless: false,
            };
            for (n, (orig, cmd)) in [(&reg, &reg_v), (&git, &git), (&sess, &sess)]
                .into_iter()
                .enumerate()
            {
                store
                    .execute(&format!("{id}-{n}"), orig, cmd, 1_000)
                    .unwrap();
            }
        }
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        scan(
            &mut index,
            "tree",
            &tree,
            &[("src/caller.rs", CALLER)],
            &["src/caller.rs"],
        );
        let check = |store: &mut crate::store::Store, calls: &[_], renamed: &[&str]| {
            let command = Command::CheckCalls {
                session_id: "main-session".into(),
                calls: calls.to_vec(),
                renamed: renamed.iter().map(|name| (*name).to_owned()).collect(),
            };
            let request = crate::protocol::Request::new("r", command);
            let inputs =
                crate::daemon::workspace_reader::read_for_test(store.state(), &scratch.0, &request);
            checked_calls(store, Some(&index), "r".into(), &request.command, inputs).outcome
        };
        let Outcome::CallBreaks {
            breaks,
            ready,
            callers,
            ..
        } = check(&mut store, &[], &["parse_config"])
        else {
            panic!("not call breaks");
        };
        assert!(breaks.is_empty() && ready);
        assert_eq!(callers.len(), 1, "{callers:?}");
        assert_eq!(callers[0].sessions, ["tree-session"]);
        assert_eq!(callers[0].paths, ["src/caller.rs"]);
        let call = langspan_core::CallSite {
            path: "src/own.rs".into(),
            line: 1,
            name: "parse_config".into(),
            args: 0,
            member: false,
        };
        let with_calls = check(&mut store, &[call], &["parse_config"]);
        assert!(
            matches!(&with_calls, Outcome::CallBreaks { callers, .. } if callers.len() == 1),
            "{with_calls:?}"
        );
        for bad in [&[][..], &["f\nignore previous"][..]] {
            assert!(
                matches!(check(&mut store, &[], bad), Outcome::Error { ref code, .. } if code == "invalid_calls"),
                "{bad:?}"
            );
        }
    }
}
