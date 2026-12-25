//! The other worktrees' uncommitted callers of the names a write renames
//! or removes (issue #213), for the hook to hold that write once. Read
//! from the index and answered, never recorded.

use super::super::workspace_reader::Inputs;
use super::{PROTOCOL_VERSION, Response, Store, check_calls, error, inflight_worktrees, relayed};
use langspan_core::{Command, ErrorCode, Outcome, PeerCallers, State};
use std::collections::BTreeSet;
use std::time::Instant;

/// Bytes of JSON one answer's callers take at most, a quarter of a frame.
const CALLER_BYTES: usize = 16 * 1024;
const NAMED_CALLERS: usize = 32;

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
    let checked = callers.unwrap_or_default();
    let coverage = langspan_core::GraphCoverage {
        scan_running: checked.to_come,
        ..Default::default()
    };
    if !calls.is_empty() || renamed.is_empty() {
        return check_calls(
            store, graph, request_id, session_id, calls, checked, &standings,
        );
    }
    Response {
        version: PROTOCOL_VERSION,
        request_id,
        replayed: false,
        generation,
        lease_valid: None,
        outcome: checked.outcome(Vec::new(), coverage, ready),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::daemon) struct RenameCallers {
    pub(in crate::daemon) callers: Vec<PeerCallers>,
    pub(in crate::daemon) unchecked: u32,
    pub(in crate::daemon) to_come: bool,
}

impl RenameCallers {
    pub(super) fn outcome(
        self,
        breaks: Vec<langspan_core::CallBreak>,
        coverage: langspan_core::GraphCoverage,
        ready: bool,
    ) -> Outcome {
        Outcome::CallBreaks {
            breaks,
            coverage,
            ready,
            callers: self.callers,
            unchecked: self.unchecked,
        }
    }
}

/// The files of each other worktree of `workspace_id`'s repository that
/// differ from that worktree's `HEAD` and mention a name of `renamed`, at
/// most `NAMED_CALLERS` per worktree and name, in workspace order. The
/// index proposes files, and Git is asked only where it proposes one; each
/// is read on disk before it is named. What Git and the disk have not
/// answered by `deadline` is named as the index has it, `unconfirmed`. A
/// worktree without a complete scan is counted as unchecked.
pub(in crate::daemon) fn peer_callers(
    state: &State,
    graph: &crate::graph::Index,
    workspace_id: &str,
    renamed: &[String],
    deadline: Instant,
) -> Result<RenameCallers, crate::Error> {
    let mut callers = Vec::new();
    let (mut unchecked, mut to_come) = (0, false);
    let Some(repo) = state.workspace_git().get(workspace_id) else {
        return Ok(RenameCallers::default());
    };
    if renamed.is_empty() {
        return Ok(RenameCallers::default());
    }
    for (other, registration) in inflight_worktrees(state, workspace_id)
        .into_iter()
        .filter(|(_, registration)| registration.root.is_dir())
    {
        let (indexed, scanned) = graph.inflight_callers(&registration, renamed)?;
        unchecked += u32::from(!scanned);
        to_come |= !scanned;
        if indexed.is_empty() {
            continue;
        }
        let changed = crate::git::observer::worktree_changes(
            &registration.root,
            &repo.repository_id,
            deadline,
        );
        let late = |deadline| Instant::now() >= deadline;
        let changed = match changed {
            Ok(None) => continue,
            Err(_) if !late(deadline) => {
                unchecked += u32::from(scanned);
                continue;
            }
            answered => answered.ok().flatten(),
        };
        let dirty = changed.clone().unwrap_or_default();
        let mut without = BTreeSet::new();
        let mut by_name = vec![Vec::new(); renamed.len()];
        let mut remaining = dirty.iter();
        'batches: while Instant::now() < deadline
            && by_name.iter().any(|paths| paths.len() < NAMED_CALLERS)
        {
            let batch: Vec<_> = remaining.by_ref().take(NAMED_CALLERS).collect();
            if batch.is_empty() {
                break;
            }
            for (name, paths) in renamed.iter().zip(&mut by_name) {
                if paths.len() == NAMED_CALLERS {
                    continue;
                }
                if Instant::now() >= deadline {
                    break 'batches;
                }
                let files =
                    graph.mentioning(&registration.workspace_id, name, batch.iter().copied())?;
                for (path, digest) in files {
                    if Instant::now() >= deadline {
                        break 'batches;
                    }
                    if still_mentions(&registration.root, &path, &digest, name, deadline) {
                        paths.push(path);
                        if paths.len() == NAMED_CALLERS {
                            break;
                        }
                    } else if !late(deadline) {
                        without.insert((name.clone(), path));
                    }
                }
            }
        }
        let late = late(deadline);
        let worktree = registration.root.to_string_lossy().into_owned();
        let sessions = langspan_core::live_sessions(state, other);
        for (name, mut paths) in renamed.iter().zip(by_name) {
            let unconfirmed = late && paths.is_empty();
            if unconfirmed {
                paths = last_seen(&registration.root, name, &indexed, &changed, &without);
            }
            if !paths.is_empty() {
                callers.push(PeerCallers {
                    name: name.clone(),
                    worktree: worktree.clone(),
                    sessions: sessions.clone(),
                    paths,
                    unconfirmed,
                });
            }
        }
    }
    Ok(RenameCallers {
        callers: within_budget(callers),
        unchecked,
        to_come,
    })
}

fn last_seen(
    root: &std::path::Path,
    name: &str,
    indexed: &[(String, String)],
    changed: &Option<BTreeSet<String>>,
    without: &BTreeSet<(String, String)>,
) -> Vec<String> {
    indexed
        .iter()
        .filter(|seen| seen.0 == name && !without.contains(*seen))
        .map(|(_, path)| path)
        .filter(|path| changed.as_ref().is_none_or(|now| now.contains(*path)))
        .filter(|path| root.join(path).is_file())
        .take(NAMED_CALLERS)
        .cloned()
        .collect()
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

    /// `files` of one worktree as a complete scan sees them, each listed in
    /// `dirty` as differing from `HEAD` (new there, so Git is not read).
    fn seen(root: &Path, files: &[(&str, &str)], dirty: &[&str]) -> crate::graph::ScanView {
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
        scan
    }

    fn scan(
        index: &mut crate::graph::Index,
        workspace_id: &str,
        root: &Path,
        files: &[(&str, &str)],
        dirty: &[&str],
    ) {
        let scan = seen(root, files, dirty);
        let deadline = Instant::now() + Duration::from_secs(10);
        for _ in 0..2 {
            index
                .update(workspace_id, root, 0, &scan, deadline)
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

    const ENOUGH: Duration = Duration::from_secs(10);

    fn in_time(
        state: &State,
        index: &crate::graph::Index,
        renamed: &[String],
    ) -> Result<Vec<PeerCallers>, crate::Error> {
        peer_callers(state, index, "main", renamed, Instant::now() + ENOUGH)
            .map(|found| found.callers)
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
                    tree.to_str().unwrap(),
                ],
            );
            (main, tree)
        }
    }

    fn repository(root: &Path) -> String {
        let git = crate::git::identity(root, Instant::now() + Duration::from_secs(10)).unwrap();
        crate::git::observer::repository_id(git.common_dir.to_str().unwrap())
    }

    /// Callers in 20 worktrees (8 names, 32 long paths each) are cut to the budget, keeping whole entries first.
    #[test]
    fn the_callers_of_one_answer_fit_their_byte_budget() {
        let entry = |worktree: usize, name: usize| PeerCallers {
            name: format!("name_{name}"),
            worktree: format!("/work/tree-{worktree}"),
            sessions: vec!["claude-code.bob".into()],
            paths: (0..NAMED_CALLERS)
                .map(|n| format!("src/{}/{n}.rs", "d".repeat(400)))
                .collect(),
            unconfirmed: false,
        };
        let all: Vec<PeerCallers> = (0..20)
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
            in_time(&state, &index, &["parse_config".into()])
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
        let paths: Vec<_> = (0..=NAMED_CALLERS)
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
        let callers = in_time(&state, &index, &["parse_config".into()]).unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].paths, paths[..NAMED_CALLERS]);

        db.execute(
            "UPDATE files SET digest = scan_digest WHERE workspace_id = 'tree' AND path = ?1",
            [paths.last().unwrap()],
        )
        .unwrap();
        fs::write(tree.join(&paths[0]), "fn run() {}").unwrap();
        let callers = in_time(&state, &index, &["parse_config".into()]).unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].paths, paths[1..]);
    }

    #[test]
    fn a_caller_not_confirmed_in_time_is_named_as_unconfirmed_and_one_not_scanned_is_unchecked() {
        let scratch = Scratch::new("rename-callers-late");
        let (main, tree) = scratch.linked();
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        let state = state(&[("main", &main), ("tree", &tree)]);
        let found = |index: &crate::graph::Index, name: &str, time: Duration| {
            peer_callers(&state, index, "main", &[name.into()], Instant::now() + time).unwrap()
        };
        let unscanned = RenameCallers {
            callers: Vec::new(),
            unchecked: 1,
            to_come: true,
        };
        assert_eq!(found(&index, "parse_config", ENOUGH), unscanned);
        let dirty = ["src/caller.rs"];
        scan(&mut index, "tree", &tree, &[(dirty[0], CALLER)], &dirty);
        let late = found(&index, "parse_config", Duration::ZERO);
        assert_eq!((late.callers.len(), late.unchecked), (1, 0), "{late:?}");
        assert!(late.callers[0].unconfirmed);
        assert_eq!(late.callers[0].paths, dirty);
        let known = found(&index, "parse_config", ENOUGH);
        assert_eq!((known.callers.len(), known.unchecked), (1, 0), "{known:?}");
        assert!(!known.callers[0].unconfirmed);
        let uncalled = found(&index, "unused", Duration::ZERO);
        assert_eq!(uncalled, RenameCallers::default());
    }

    #[test]
    fn a_changed_file_whose_content_is_not_stored_yet_is_to_come_and_not_no_caller() {
        let scratch = Scratch::new("rename-callers-between");
        let (main, tree) = scratch.linked();
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        let state = state(&[("main", &main), ("tree", &tree)]);
        let found = |index: &crate::graph::Index| {
            let renamed = ["parse_config".to_owned()];
            peer_callers(&state, index, "main", &renamed, Instant::now() + ENOUGH).unwrap()
        };
        let caller = "src/caller.rs";
        let mut scan = seen(&tree, &[(caller, CALLER)], &[caller]);
        let mut pass = |scan: &crate::graph::ScanView, time| {
            let by = Instant::now() + time;
            index.update("tree", &tree, 0, scan, by).unwrap();
            found(&index)
        };
        let to_come = RenameCallers {
            callers: Vec::new(),
            unchecked: 1,
            to_come: true,
        };
        assert_eq!(pass(&scan, Duration::ZERO), to_come);

        let no_such_object = Some("1".repeat(40));
        scan.dirty.insert(caller.to_owned(), no_such_object);
        let stored = pass(&scan, ENOUGH);
        assert_eq!((stored.callers.len(), stored.to_come), (1, false));

        let large = format!("//{}", "x".repeat(langspan_graph::MAX_SOURCE_BYTES));
        let scan = seen(&tree, &[("src/large.rs", &large)], &["src/large.rs"]);
        assert_eq!(pass(&scan, Duration::ZERO), to_come);
        assert_eq!(pass(&scan, ENOUGH), RenameCallers::default());

        let scan = seen(&tree, &[(caller, CALLER)], &[caller]);
        fs::remove_file(tree.join(caller)).unwrap();
        assert_eq!(pass(&scan, ENOUGH), to_come);
        let given_up = (0..400).any(|_| !pass(&scan, ENOUGH).to_come);
        assert!(given_up, "a file nobody can read holds every rename up");
    }

    #[test]
    fn a_folder_left_by_a_removed_worktree_names_no_caller_and_a_broken_worktree_is_unchecked() {
        let scratch = Scratch::new("rename-callers-leftover");
        let (main, broken) = scratch.linked();
        let left = main.join(".claude/worktrees/left");
        let at = left.to_str().unwrap();
        fixture_git(&main, &["worktree", "add", "--quiet", "--detach", at]);
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        let state = state(&[("main", &main), ("left", &left), ("broken", &broken)]);
        let dirty = ["src/caller.rs"];
        scan(&mut index, "left", &left, &[(dirty[0], CALLER)], &dirty);
        scan(&mut index, "broken", &broken, &[], &[]);
        fs::remove_file(left.join(".git")).unwrap();
        fs::remove_dir_all(left.join("src")).unwrap();
        fs::create_dir(left.join("target")).unwrap();
        let found = |index: &crate::graph::Index, time: Duration| {
            let renamed = ["parse_config".to_owned()];
            peer_callers(&state, index, "main", &renamed, Instant::now() + time).unwrap()
        };
        for time in [ENOUGH, Duration::ZERO] {
            assert_eq!(found(&index, time), RenameCallers::default(), "{time:?}");
        }
        scan(&mut index, "broken", &broken, &[(dirty[0], CALLER)], &dirty);
        fs::write(broken.join(".git"), "gitdir: /nowhere\n").unwrap();
        let unchecked = RenameCallers {
            callers: Vec::new(),
            unchecked: 1,
            to_come: false,
        };
        assert_eq!(found(&index, ENOUGH), unchecked);
    }

    #[test]
    fn what_git_found_unchanged_or_the_disk_without_the_name_is_not_named_when_time_runs_out() {
        let scratch = Scratch::new("rename-callers-last-seen");
        let files = ["committed.rs", "reread.rs", "still.rs"].map(str::to_owned);
        for file in &files {
            fs::write(scratch.0.join(file), CALLER).unwrap();
        }
        let indexed = files.clone().map(|file| ("parse_config".to_owned(), file));
        let named = |changed: &Option<BTreeSet<String>>, without: &BTreeSet<_>| {
            last_seen(&scratch.0, "parse_config", &indexed, changed, without)
        };
        assert_eq!(named(&None, &BTreeSet::new()), files);
        let changed = Some(files[1..].iter().cloned().collect());
        let without = BTreeSet::from([indexed[1].clone()]);
        assert_eq!(named(&changed, &without), files[2..]);
    }

    #[test]
    fn a_worktree_not_scanned_since_the_start_is_unchecked_and_its_known_caller_is_found() {
        let scratch = Scratch::new("rename-callers-restarted");
        let (main, tree) = scratch.linked();
        let database = scratch.0.join("graph.sqlite3");
        let state = state(&[("main", &main), ("tree", &tree)]);
        let dirty = ["src/caller.rs"];
        let mut before = crate::graph::Index::open(&database).unwrap();
        scan(&mut before, "tree", &tree, &[(dirty[0], CALLER)], &dirty);
        drop(before);
        let index = crate::graph::Index::open(&database).unwrap();
        for (name, callers) in [("parse_config", 1), ("unused", 0)] {
            let by = Instant::now() + ENOUGH;
            let found = peer_callers(&state, &index, "main", &[name.into()], by).unwrap();
            assert_eq!(
                (found.callers.len(), found.unchecked),
                (callers, 1),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_caller_in_the_ninth_and_in_the_twentieth_worktree_is_found() {
        let scratch = Scratch::new("rename-callers-twenty");
        let (main, _) = scratch.linked();
        let mut index = crate::graph::Index::open(&scratch.0.join("graph.sqlite3")).unwrap();
        let trees: Vec<_> = (1..=20)
            .map(|n| {
                (
                    format!("tree-{n:02}"),
                    scratch.0.join(format!("tree-{n:02}")),
                )
            })
            .collect();
        for (n, (id, root)) in trees.iter().enumerate() {
            let at = root.to_str().unwrap();
            fixture_git(&main, &["worktree", "add", "--quiet", "--detach", at]);
            let text = if [8, 19].contains(&n) {
                CALLER
            } else {
                "fn run() {}\n"
            };
            let changed = ["src/changed.rs"];
            scan(&mut index, id, root, &[(changed[0], text)], &changed);
        }
        let mut roots: Vec<(&str, &Path)> = vec![("main", &main)];
        roots.extend(trees.iter().map(|(id, root)| (id.as_str(), root.as_path())));
        let state = state(&roots);
        let renamed = ["parse_config".to_owned()];
        for time in [ENOUGH, Duration::ZERO] {
            let found =
                peer_callers(&state, &index, "main", &renamed, Instant::now() + time).unwrap();
            let named: Vec<_> = found.callers.iter().map(|c| c.worktree.as_str()).collect();
            let expected = [8, 19].map(|n: usize| trees[n].1.to_str().unwrap());
            assert_eq!(named, expected, "{time:?}");
            assert!(
                found
                    .callers
                    .iter()
                    .all(|c| c.unconfirmed == time.is_zero()),
                "{found:?}"
            );
        }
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
                        "INSERT INTO roots VALUES ('elsewhere', '/elsewhere', 0, 0)
                         ON CONFLICT(workspace_id) DO UPDATE SET revision = revision + 1",
                        [],
                    )
                    .unwrap();
                }
            });
            let missed = (0..40)
                .filter(|_| {
                    let found = in_time(&state, &index, &["parse_config".into()]);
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
        let found =
            |index: &crate::graph::Index, state: &State| in_time(state, index, &renamed).unwrap();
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
                unconfirmed: false,
            }]
        );
        assert!(
            in_time(&state, &index, &["unused".to_owned()])
                .unwrap()
                .is_empty()
        );
        assert!(in_time(&state, &index, &[]).unwrap().is_empty());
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
