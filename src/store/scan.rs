//! Persisting a complete Git scan and the facts derived from it.

use super::{EventTooLargeError, IDENTITY_CHANGED, Store, StoreResult, paging};
use crate::git::observer::{
    FileKind, FileVersion, Limits, Snapshot, diff, holds_commit, repository_id, same_root,
};
use langspan_core::{
    Command, Event, FileState, MAX_UNCOORDINATED_OBSERVED, ObservedFile, Outcome, ScanCoverage,
    ScanSummary, UncoordinatedChange, decide, validate_observed_file,
};
use rusqlite::OptionalExtension;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

type Branches = BTreeMap<String, (Option<String>, Option<String>)>;

/// Changed files restored to their committed version with HEAD unmoved before
/// counting as a checkout change (one file is often an edit undone by hand).
const CHECKOUT_RESTORED_FILES: usize = 2;

pub(crate) struct VerifiedBaseline {
    previous: Option<Snapshot>,
    /// Whether the checkout is now reached by another path than the one stored.
    respelled: bool,
}

impl VerifiedBaseline {
    pub(crate) fn check(
        registered: &Path,
        previous: Option<Snapshot>,
        snapshot: &Snapshot,
    ) -> StoreResult<Self> {
        let root = Path::new(&snapshot.root);
        if registered.as_os_str() != root.as_os_str() && !same_root(registered, root) {
            return Err("scan root differs from the registered physical workspace".into());
        }
        let Some(mut old) = previous else {
            return Ok(Self {
                previous: None,
                respelled: false,
            });
        };
        let respelled = old.root != snapshot.root || old.common_dir != snapshot.common_dir;
        if respelled {
            if !same_root(Path::new(&old.root), root)
                || !same_root(Path::new(&old.common_dir), Path::new(&snapshot.common_dir))
                || !old.head.as_deref().is_some_and(|head| {
                    holds_commit(root, head, Instant::now() + Duration::from_millis(500))
                        .unwrap_or(false)
                })
            {
                return Err(IDENTITY_CHANGED.into());
            }
            old.root.clone_from(&snapshot.root);
            old.common_dir.clone_from(&snapshot.common_dir);
        }
        Ok(Self {
            previous: Some(old),
            respelled,
        })
    }
}

impl Store {
    /// Persist a complete read-only Git scan and its derived facts atomically.
    pub fn record_scan(
        &mut self,
        workspace_id: &str,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> StoreResult<usize> {
        let workspace = self
            .state
            .workspaces()
            .get(workspace_id)
            .ok_or("cannot store a scan for an unregistered workspace")?;
        let previous = VerifiedBaseline::check(
            Path::new(&workspace.root),
            self.previous_scan(workspace_id)?,
            snapshot,
        )?;
        self.record_verified_scan(workspace_id, snapshot, previous, now_ms)
    }

    pub(crate) fn record_verified_scan(
        &mut self,
        workspace_id: &str,
        snapshot: &Snapshot,
        VerifiedBaseline {
            previous,
            respelled,
        }: VerifiedBaseline,
        now_ms: u64,
    ) -> StoreResult<usize> {
        let (branches, snapshot_json) = self.validate_scan(workspace_id, snapshot, now_ms)?;
        let changes = diff(&previous, snapshot);
        // Use the sequence counter (not newest row) so retention never reuses a scan ID.
        let sequence: i64 = self.connection.query_row(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)",
            [],
            |row| row.get(0),
        )?;
        let scan_id = format!("scan-{}-{sequence}", self.state.generation());
        let file_changes = u32::try_from(changes.len()).unwrap_or(u32::MAX);
        let mut commands = Vec::new();
        let mut content_changes = Vec::new();
        let (mut restored, mut unexplained) = (0usize, 0usize);
        for change in changes {
            if change.before.as_ref().is_some_and(|b| b.dirty)
                && change.after.as_ref().is_some_and(|a| !a.dirty)
            {
                restored += 1;
            }
            let before = (previous.is_some() && !change.before_unknown)
                .then(|| observed_file_state(change.before.as_ref()))
                .transpose()?;
            let after = observed_file_state(change.after.as_ref())?;
            if !self.version_known_by_session(workspace_id, &change.path, &after) {
                unexplained += 1;
            }
            if before.as_ref().is_some_and(|b| *b != after)
                && content_changes.len() < MAX_UNCOORDINATED_OBSERVED
            {
                content_changes.push(ObservedFile {
                    path: change.path.clone(),
                    state: after.clone(),
                });
            }
            commands.push(Command::ObserveDisk {
                workspace_id: workspace_id.into(),
                path: change.path,
                before,
                after,
                related_operation_ids: Vec::new(),
            });
        }
        let previous_branches = previous.as_ref().map(observed_branches).unwrap_or_default();
        let names: BTreeSet<_> = branches.keys().chain(previous_branches.keys()).collect();
        for name in names {
            let current = branches.get(name);
            let changed = current != previous_branches.get(name)
                || name == "HEAD"
                    && previous
                        .as_ref()
                        .is_some_and(|old| old.branch != snapshot.branch);
            if changed {
                let (head_oid, tree_oid) = current.cloned().unwrap_or_default();
                commands.push(Command::ObserveBranch {
                    workspace_id: workspace_id.into(),
                    branch_ref: name.clone(),
                    head_oid,
                    tree_oid,
                });
            }
        }
        let facts = commands.len();
        let to_branch = branch_ref(&snapshot.branch);
        let mut checkout_changed = false;
        if let Some(old) = &previous {
            let head_moved = old.head != snapshot.head;
            if old.branch != snapshot.branch
                || head_moved && unexplained > 0
                || !head_moved && restored >= CHECKOUT_RESTORED_FILES
            {
                commands.push(Command::ObserveCheckout {
                    workspace_id: workspace_id.into(),
                    from_branch: branch_ref(&old.branch),
                    to_branch: to_branch.clone(),
                    from_head: old.head.clone(),
                    to_head: snapshot.head.clone(),
                    files: file_changes,
                });
                checkout_changed = true;
            }
        }
        if !checkout_changed && !content_changes.is_empty() {
            commands.push(Command::ObserveUncoordinated {
                workspace_id: workspace_id.into(),
                files: content_changes,
                scanned_from_ms: snapshot.scanned_from_ms,
            });
        }
        commands.push(Command::ObserveWorkspaceGit {
            workspace_id: workspace_id.into(),
            repository_id: repository_id(&snapshot.common_dir),
            branch_ref: to_branch.clone(),
        });
        let mut events = Vec::new();
        let mut observed = 0;
        for (index, command) in commands.iter().enumerate() {
            let decision = decide(&self.state, command, &format!("{scan_id}-{index}"), now_ms);
            if let Outcome::Error { code, message } = decision.outcome {
                return Err(format!("invalid Git observation: {code}: {message}").into());
            }
            extend_bounded_scan_events(&mut events, decision.events)?;
            if index + 1 == facts {
                observed = events.len();
            }
        }
        let summary = ScanSummary {
            workspace_id: workspace_id.into(),
            observed_at_ms: now_ms,
            generation: self.state.generation(),
            file_count: snapshot.files.len() as u64,
            branch_count: snapshot.branches.len() as u64,
            head_oid: snapshot.head.clone(),
            branch_ref: to_branch,
            coverage: (snapshot.coverage != ScanCoverage::default())
                .then(|| bound_scan_coverage(workspace_id, snapshot.coverage.clone())),
        };
        let summary = serde_json::to_string(&summary)?;
        if events.is_empty()
            && !respelled
            && previous.is_some_and(|previous| same_scan(&previous, snapshot))
        {
            self.rescans.insert(workspace_id.into(), summary);
            return Ok(observed);
        }
        self.commit_with_snapshot(
            &events,
            None,
            Some((workspace_id, &snapshot_json, &summary)),
        )?;
        Ok(observed)
    }

    fn validate_scan(
        &self,
        workspace_id: &str,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> StoreResult<(Branches, String)> {
        let limits = Limits::default();
        if snapshot.files.len() > limits.max_files || snapshot.branches.len() > limits.max_branches
        {
            return Err("complete scan exceeds the persistence bounds".into());
        }
        for (path, version) in &snapshot.files {
            validate_observed_file(path, &observed_file_state(Some(version))?)?;
        }
        let branches = observed_branches(snapshot);
        if branches.len() != snapshot.branches.len() + 1 {
            return Err("Git snapshot contains duplicate branch identities".into());
        }
        for (name, (head_oid, tree_oid)) in &branches {
            let command = Command::ObserveBranch {
                workspace_id: workspace_id.into(),
                branch_ref: name.clone(),
                head_oid: head_oid.clone(),
                tree_oid: tree_oid.clone(),
            };
            if let Outcome::Error { code, message } =
                decide(&self.state, &command, "scan-validation", now_ms).outcome
            {
                return Err(format!("invalid complete Git snapshot: {code}: {message}").into());
            }
        }
        let snapshot_json = serde_json::to_string(snapshot)?;
        if snapshot_json.len() > 4 * 1024 * 1024 {
            return Err("serialized Git snapshot exceeds 4 MiB".into());
        }
        Ok((branches, snapshot_json))
    }

    pub(crate) fn previous_scan(&self, workspace_id: &str) -> StoreResult<Option<Snapshot>> {
        let Some(json): Option<String> = self
            .connection
            .query_row(
                "SELECT snapshot_json FROM git_snapshots WHERE workspace_id=?1",
                [workspace_id],
                |row| row.get(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_str(&json)?))
    }

    fn version_known_by_session(&self, workspace_id: &str, path: &str, after: &FileState) -> bool {
        self.state.activity().iter().any(|(session, activity)| {
            self.state
                .sessions()
                .get(session)
                .is_some_and(|s| s.workspace_id == workspace_id)
                && activity
                    .known
                    .iter()
                    .any(|v| v.path == path && v.state == *after)
        })
    }
}

/// Whether a scan found all that `stored` holds. What a snapshot does not
/// persist is absent from a stored one, so it is not compared.
fn same_scan(stored: &Snapshot, found: &Snapshot) -> bool {
    let Snapshot {
        root,
        common_dir,
        head,
        head_tree,
        branch,
        files,
        branches,
        coverage,
        unobserved: _,
        unread: _,
        head_objects: _,
        scanned_from_ms: _,
    } = found;
    stored.root == *root
        && stored.common_dir == *common_dir
        && stored.head == *head
        && stored.head_tree == *head_tree
        && stored.branch == *branch
        && stored.files == *files
        && stored.branches == *branches
        && stored.coverage == *coverage
}

fn branch_ref(name: &Option<String>) -> Option<String> {
    name.as_ref().map(|n| format!("refs/heads/{n}"))
}

fn observed_file_state(version: Option<&FileVersion>) -> StoreResult<FileState> {
    match version {
        None
        | Some(FileVersion {
            kind: FileKind::Missing,
            digest: None,
            ..
        }) => Ok(FileState::Missing),
        Some(FileVersion {
            kind,
            digest: Some(digest),
            ..
        }) if *kind != FileKind::Missing => Ok(FileState::Present {
            digest: digest.clone(),
            kind: if *kind == FileKind::Symlink {
                langspan_core::FileKind::Symlink
            } else {
                langspan_core::FileKind::Regular
            },
        }),
        _ => Err("inconsistent file kind and digest in complete Git snapshot".into()),
    }
}

fn observed_branches(snapshot: &Snapshot) -> Branches {
    let mut branches = BTreeMap::from([(
        "HEAD".into(),
        (snapshot.head.clone(), snapshot.head_tree.clone()),
    )]);
    for branch in &snapshot.branches {
        branches.insert(
            format!("refs/heads/{}", branch.name),
            (Some(branch.commit.clone()), Some(branch.tree.clone())),
        );
    }
    branches
}

/// Appends scan-derived events to `events`, splitting any oversized
/// `Event::UncoordinatedChanged` into page-fitting chunks so a valid scan delta
/// never stalls snapshot persistence (S11).
fn extend_bounded_scan_events(events: &mut Vec<Event>, derived: Vec<Event>) -> StoreResult<()> {
    for event in derived {
        match event {
            Event::UncoordinatedChanged { change } => {
                events.extend(split_uncoordinated_change(change)?);
            }
            other => events.push(other),
        }
    }
    Ok(())
}

/// Splits `change` into the fewest `Event::UncoordinatedChanged` events that
/// each fit `paging::event_fits_page`, preserving all observed file facts in
/// sorted order.
fn split_uncoordinated_change(change: UncoordinatedChange) -> StoreResult<Vec<Event>> {
    let single = Event::UncoordinatedChanged {
        change: change.clone(),
    };
    if paging::event_fits_page(serde_json::to_string(&single)?.len()) {
        return Ok(vec![single]);
    }
    let UncoordinatedChange {
        change_id: base_id,
        workspace_id,
        sessions,
        files,
        at_ms,
        generation,
        delivered,
    } = change;
    let make_event = |part: usize, chunk_files: Vec<ObservedFile>| Event::UncoordinatedChanged {
        change: UncoordinatedChange {
            change_id: format!("{base_id}-p{part}"),
            workspace_id: workspace_id.clone(),
            sessions: sessions.clone(),
            files: chunk_files,
            at_ms,
            generation,
            delivered: delivered.clone(),
        },
    };
    let mut parts = Vec::new();
    let mut chunk = Vec::new();
    for file in files {
        let part = parts.len() + 1;
        let mut candidate_files = chunk.clone();
        candidate_files.push(file.clone());
        let candidate = make_event(part, candidate_files);
        if paging::event_fits_page(serde_json::to_string(&candidate)?.len()) {
            chunk.push(file);
            continue;
        }
        if !chunk.is_empty() {
            parts.push(make_event(part, std::mem::take(&mut chunk)));
        }
        let next_part = parts.len() + 1;
        let solo = make_event(next_part, vec![file.clone()]);
        if !paging::event_fits_page(serde_json::to_string(&solo)?.len()) {
            return Err(Box::new(EventTooLargeError));
        }
        chunk.push(file);
    }
    if !chunk.is_empty() {
        let part = parts.len() + 1;
        parts.push(make_event(part, chunk));
    }
    Ok(parts)
}

/// Bounds `coverage`'s sample path lists so `Event::ScanCoverageObserved` fits
/// `paging::event_fits_page`, preserving all counts (`omitted`, `too_large`,
/// `submodules`, `skip_worktree`) and as many sample paths as fit.
pub(crate) fn bound_scan_coverage(workspace_id: &str, mut coverage: ScanCoverage) -> ScanCoverage {
    loop {
        let event = Event::ScanCoverageObserved {
            workspace_id: workspace_id.into(),
            coverage: Some(coverage.clone()),
        };
        if serde_json::to_string(&event).is_ok_and(|json| paging::event_fits_page(json.len())) {
            return coverage;
        }
        if coverage.too_large_paths.is_empty() && coverage.submodule_paths.is_empty() {
            return coverage;
        }
        if coverage.too_large_paths.len() > coverage.submodule_paths.len() {
            coverage.too_large_paths.pop();
        } else {
            coverage.submodule_paths.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::observer::{BranchRecord, FileKind as ObsFileKind, FileVersion};
    use langspan_core::{ErrorCode, FileKind as CoreFileKind};

    fn test_store(name: &str) -> (std::path::PathBuf, Store) {
        let dir =
            std::env::temp_dir().join(format!("langspan-scan-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let db = dir.join("state.sqlite");
        let mut store = Store::open(&db).expect("open store");
        let reg = Command::WorkspaceRegister {
            workspace_id: "w1".into(),
            root: "/scan-test-ws".into(),
        };
        store.execute("reg-w1", &reg, &reg, 0).expect("register w1");
        let reg_codex = Command::SessionRegister {
            session_id: "codex.s1".into(),
            workspace_id: "w1".into(),
            parent: None,
            headless: false,
        };
        store
            .execute("reg-codex", &reg_codex, &reg_codex, 0)
            .expect("register codex");
        (dir, store)
    }

    /// Scanning a checkout that nothing touched must not make the store grow,
    /// yet when it was last scanned stays known.
    #[test]
    fn a_scan_that_found_nothing_new_writes_nothing() {
        let (dir, mut store) = test_store("unchanged");
        let mut scan = Snapshot {
            root: "/scan-test-ws".into(),
            common_dir: "/scan-test-ws/.git".into(),
            head: Some("1".repeat(40)),
            head_tree: Some("2".repeat(40)),
            branch: Some("main".into()),
            scanned_from_ms: Some(1),
            head_objects: BTreeMap::from([("edited.rs".into(), "4".repeat(40))]),
            unobserved: BTreeSet::from(["large.bin".into()]),
            unread: BTreeMap::from([("large.bin".into(), crate::git::observer::Unread::TooLarge)]),
            ..Snapshot::default()
        };
        store.record_scan("w1", &scan, 1).expect("first scan");
        let observe = |store: &mut Store, at: u64, failure: Option<&str>| {
            let command = Command::ObserveScan {
                workspace_id: "w1".into(),
                failure: failure.map(str::to_owned),
                coverage: None,
            };
            let done = store.execute(&format!("scan-{at}"), &command, &command, at);
            assert!(!matches!(
                done.expect("observe").outcome,
                Outcome::Error { .. }
            ));
        };
        observe(&mut store, 2, None);
        let written = |store: &Store| -> i64 {
            store
                .connection
                .query_row("SELECT total_changes()", [], |row| row.get(0))
                .expect("count writes")
        };
        let before = written(&store);
        scan.scanned_from_ms = Some(3);
        store.record_scan("w1", &scan, 4).expect("same scan");
        observe(&mut store, 5, None);
        assert_eq!(written(&store), before);
        let scanned_at = |store: &Store| match store.changes("w1", 0, 1).expect("changes") {
            Outcome::Changes {
                scan: Some(scan), ..
            } => scan.observed_at_ms,
            other => panic!("{other:?}"),
        };
        assert_eq!(scanned_at(&store), 4);

        observe(&mut store, 6, Some("unreadable"));
        let failed = written(&store);
        assert!(failed > before, "a new failure is recorded");
        observe(&mut store, 7, Some("unreadable"));
        assert_eq!(written(&store), failed);

        scan.head = Some("3".repeat(40));
        store.record_scan("w1", &scan, 8).expect("moved scan");
        assert!(written(&store) > failed);
        assert_eq!(scanned_at(&store), 8);

        let moved = written(&store);
        let respelled = VerifiedBaseline {
            previous: Some(scan.clone()),
            respelled: true,
        };
        let stored = store.record_verified_scan("w1", &scan, respelled, 9);
        stored.expect("scan by a new path");
        assert!(written(&store) > moved, "the new path is stored");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commit_with_snapshot_refuses_oversized_event_atomically() {
        let (dir, mut store) = test_store("commit-snapshot-refusal");
        let baseline = Snapshot {
            root: "/scan-test-ws".into(),
            common_dir: "/scan-test-ws/.git".into(),
            head: Some("1".repeat(40)),
            head_tree: Some("2".repeat(40)),
            branch: Some("main".into()),
            branches: vec![BranchRecord {
                name: "main".into(),
                commit: "1".repeat(40),
                tree: "2".repeat(40),
            }],
            ..Snapshot::default()
        };
        store.record_scan("w1", &baseline, 1).expect("baseline");

        let events_before: i64 = store
            .connection
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .expect("count events");
        let snapshot_before: (String, String) = store
            .connection
            .query_row(
                "SELECT snapshot_json, summary_json FROM git_snapshots WHERE workspace_id = 'w1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read snapshot");
        let state_before = store.state().clone();

        let oversized_event = Event::UncoordinatedChanged {
            change: UncoordinatedChange {
                change_id: "oversized-1".into(),
                workspace_id: "w1".into(),
                sessions: vec!["codex.s1".into()],
                files: (0..8)
                    .map(|i| ObservedFile {
                        path: format!("f{i}-{}", "\x01".repeat(509)),
                        state: FileState::Present {
                            digest: "b".repeat(64),
                            kind: CoreFileKind::Regular,
                        },
                    })
                    .collect(),
                at_ms: 2,
                generation: store.state().generation(),
                delivered: Vec::new(),
            },
        };
        let raw_len = serde_json::to_string(&oversized_event)
            .expect("serialize")
            .len();
        assert!(!paging::event_fits_page(raw_len));

        let err = store
            .commit_with_snapshot(
                &[oversized_event],
                None,
                Some(("w1", r#"{"replaced":true}"#, r#"{"replaced":true}"#)),
            )
            .expect_err("commit_with_snapshot must refuse oversized events");
        assert!(err.to_string().contains(ErrorCode::EventTooLarge.as_str()));

        let events_after: i64 = store
            .connection
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .expect("count events");
        let snapshot_after: (String, String) = store
            .connection
            .query_row(
                "SELECT snapshot_json, summary_json FROM git_snapshots WHERE workspace_id = 'w1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read snapshot");
        assert_eq!(events_after, events_before);
        assert_eq!(snapshot_after, snapshot_before);
        assert_eq!(store.state(), &state_before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bound_scan_coverage_preserves_counts_and_fits_event_page() {
        let (dir, mut store) = test_store("bound-coverage");
        let huge_coverage = ScanCoverage {
            omitted: 3,
            too_large: 8,
            too_large_paths: (0..8)
                .map(|i| format!("l{i}-{}", "\x01".repeat(509)))
                .collect(),
            submodules: 8,
            submodule_paths: (0..8)
                .map(|i| format!("s{i}-{}", "\x01".repeat(509)))
                .collect(),
            skip_worktree: 2,
        };
        let raw_event = Event::ScanCoverageObserved {
            workspace_id: "w1".into(),
            coverage: Some(huge_coverage.clone()),
        };
        assert!(!paging::event_fits_page(
            serde_json::to_string(&raw_event).expect("json").len()
        ));

        let bounded = bound_scan_coverage("w1", huge_coverage);
        assert_eq!(bounded.omitted, 3);
        assert_eq!(bounded.too_large, 8);
        assert_eq!(bounded.submodules, 8);
        assert_eq!(bounded.skip_worktree, 2);
        assert!(!bounded.too_large_paths.is_empty());
        assert!(!bounded.submodule_paths.is_empty());
        let bounded_event = Event::ScanCoverageObserved {
            workspace_id: "w1".into(),
            coverage: Some(bounded.clone()),
        };
        assert!(paging::event_fits_page(
            serde_json::to_string(&bounded_event).expect("json").len()
        ));

        let cmd = Command::ObserveScan {
            workspace_id: "w1".into(),
            failure: None,
            coverage: Some(bounded.clone()),
        };
        let first = store.execute("obs-cov-1", &cmd, &cmd, 10).expect("first");
        assert!(matches!(
            first.outcome,
            Outcome::ScanObserved { failed: false, .. }
        ));
        assert_eq!(store.state().scan_coverage().get("w1"), Some(&bounded));

        let events_before: i64 = store
            .connection
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .expect("count");
        let second = store.execute("obs-cov-2", &cmd, &cmd, 20).expect("second");
        assert!(matches!(
            second.outcome,
            Outcome::ScanObserved { failed: false, .. }
        ));
        let events_after: i64 = store
            .connection
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .expect("count");
        assert_eq!(events_after, events_before);

        let snapshot = Snapshot {
            root: "/scan-test-ws".into(),
            common_dir: "/scan-test-ws/.git".into(),
            head: Some("1".repeat(40)),
            head_tree: Some("2".repeat(40)),
            branch: Some("main".into()),
            files: BTreeMap::from([(
                "a.rs".into(),
                FileVersion {
                    digest: Some("a".repeat(64)),
                    kind: ObsFileKind::Regular,
                    dirty: false,
                    conflicted: false,
                },
            )]),
            branches: vec![BranchRecord {
                name: "main".into(),
                commit: "1".repeat(40),
                tree: "2".repeat(40),
            }],
            coverage: bounded.clone(),
            ..Snapshot::default()
        };
        store.record_scan("w1", &snapshot, 30).expect("record_scan");
        let summary_json: String = store
            .connection
            .query_row(
                "SELECT summary_json FROM git_snapshots WHERE workspace_id = 'w1'",
                [],
                |row| row.get(0),
            )
            .expect("summary_json");
        let summary: ScanSummary = serde_json::from_str(&summary_json).expect("summary");
        assert_eq!(summary.coverage, Some(bounded));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
