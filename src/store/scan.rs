//! Persisting a complete Git scan and the facts derived from it.

use super::{
    EventTooLargeError, Store, StoreResult,
    baseline::{Previous, VerifiedBaseline},
    paging,
};
use crate::git::observer::{FileKind, FileVersion, Snapshot, Unread, repository_id};
use langspan_core::{
    Command, Event, FileState, ObservedFile, Outcome, ScanCoverage, ScanSummary,
    UncoordinatedChange, decide,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

type Branches = BTreeMap<String, (Option<String>, Option<String>)>;

/// Changed files restored to their committed version with HEAD unmoved before
/// counting as a checkout change (one file is often an edit undone by hand).
const CHECKOUT_RESTORED_FILES: usize = 2;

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
        let snapshot = Arc::new(snapshot.clone());
        let checked = VerifiedBaseline::check(
            Path::new(&workspace.root),
            self.previous_scan(workspace_id)?,
            &snapshot,
        )?;
        self.record_verified_scan(workspace_id, &snapshot, checked, now_ms)
    }

    pub(crate) fn record_verified_scan(
        &mut self,
        workspace_id: &str,
        snapshot: &Snapshot,
        mut checked: VerifiedBaseline,
        now_ms: u64,
    ) -> StoreResult<usize> {
        let branches = self.validate_branches(workspace_id, snapshot, now_ms)?;
        let changes = std::mem::take(&mut checked.changes);
        let previous = checked.previous.clone();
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
        let head_moved = previous
            .as_ref()
            .is_some_and(|old| old.head != snapshot.head);
        let mut left = known_but_unread(previous.as_deref(), snapshot);
        let to_come = (left.len() as u64).saturating_sub(snapshot.coverage.unreadable);
        let watched = self.behind.contains_key(workspace_id);
        let behind = self.behind.get(workspace_id).cloned().unwrap_or_default();
        let unknown = |path: &String| !self.known_by_session(workspace_id, path, None);
        let mut unexplained = head_moved && to_come > 0 && left.iter().any(unknown);
        let mut restored = 0usize;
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
            unexplained = unexplained
                || head_moved && !self.known_by_session(workspace_id, &change.path, Some(&after));
            if before.as_ref().is_some_and(|b| *b != after) {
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
        let previous_branches = previous
            .as_deref()
            .map(observed_branches)
            .unwrap_or_default();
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
        if let Some(old) = &previous
            && (old.branch != snapshot.branch
                || unexplained
                || !head_moved && restored >= CHECKOUT_RESTORED_FILES)
        {
            commands.push(Command::ObserveCheckout {
                workspace_id: workspace_id.into(),
                from_branch: branch_ref(&old.branch),
                to_branch: to_branch.clone(),
                from_head: old.head.clone(),
                to_head: snapshot.head.clone(),
                files: file_changes.saturating_add(u32::try_from(to_come).unwrap_or(u32::MAX)),
            });
            checkout_changed = true;
        } else if watched {
            left.retain(|path| behind.contains(path));
        }
        content_changes.retain(|file| !behind.contains(&file.path));
        if watched && !checkout_changed && !content_changes.is_empty() {
            commands.push(Command::ObserveUncoordinated {
                workspace_id: workspace_id.into(),
                files: content_changes,
                scanned_from_ms: checked.scanned_from_ms,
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
        self.behind.insert(workspace_id.into(), left);
        let going_on = checked.same || snapshot.coverage.omitted > 0;
        if events.is_empty() && !checked.respelled && previous.is_some() && going_on {
            self.rescans.insert(workspace_id.into(), summary);
            self.scans.insert(workspace_id.into(), checked.unstored());
            return Ok(observed);
        }
        let rows = checked.rows()?;
        self.commit_with_snapshot(&events, None, Some((workspace_id, &rows, &summary)))?;
        let recorded = Previous::Known {
            scan: checked.scan,
            written: true,
        };
        self.scans.insert(workspace_id.into(), recorded);
        Ok(observed)
    }

    /// Nobody watches the checkout from now on: what its next scan finds is
    /// laid to no session.
    pub(crate) fn unlook(&mut self, workspace_id: &str) {
        self.behind.remove(workspace_id);
    }

    fn validate_branches(
        &self,
        workspace_id: &str,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> StoreResult<Branches> {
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
        Ok(branches)
    }

    pub(crate) fn previous_scan(&self, workspace_id: &str) -> StoreResult<Previous> {
        if let Some(Previous::Known { scan, written }) = self.scans.get(workspace_id) {
            return Ok(Previous::Known {
                scan: scan.clone(),
                written: *written,
            });
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT workspace_id, snapshot_json FROM git_snapshots
             WHERE workspace_id = ?1 OR workspace_id > ?1 || '/' AND workspace_id < ?1 || '0'",
        )?;
        let mut rows = statement.query([workspace_id])?;
        let (mut row, mut parts) = (None, Vec::new());
        while let Some(stored) = rows.next()? {
            let name: String = stored.get(0)?;
            if name == workspace_id {
                row = Some(stored.get(1)?);
            } else {
                parts.push(stored.get(1)?);
            }
        }
        Ok(row.map_or(Previous::None, |row| Previous::Stored { row, parts }))
    }

    fn known_by_session(&self, workspace_id: &str, path: &str, after: Option<&FileState>) -> bool {
        self.state.activity().iter().any(|(session, activity)| {
            self.state
                .sessions()
                .get(session)
                .is_some_and(|s| s.workspace_id == workspace_id)
                && activity
                    .known
                    .iter()
                    .any(|v| v.path == path && after.is_none_or(|after| v.state == *after))
        })
    }
}

fn known_but_unread(old: Option<&Snapshot>, new: &Snapshot) -> BTreeSet<String> {
    let unread = new.unread.iter();
    let unread = unread.filter(|(_, why)| **why == Unread::Omitted);
    let known = unread.filter(|(path, _)| old.is_some_and(|old| old.files.contains_key(*path)));
    known.map(|(path, _)| path.clone()).collect()
}

fn branch_ref(name: &Option<String>) -> Option<String> {
    name.as_ref().map(|n| format!("refs/heads/{n}"))
}

pub(super) fn observed_file_state(version: Option<&FileVersion>) -> StoreResult<FileState> {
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
        more,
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
            more: if part == 1 { more } else { 0 },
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
        let named = [
            &mut coverage.submodule_paths,
            &mut coverage.too_large_paths,
            &mut coverage.unreadable_paths,
        ];
        let longest = named.into_iter().max_by_key(|paths| paths.len());
        if longest.and_then(Vec::pop).is_none() {
            return coverage;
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

    /// What a partial scan left out is never a deletion.
    #[test]
    fn a_partial_scan_is_recorded_with_its_coverage_and_omissions_are_not_deletions() {
        use crate::git::observer::{Limits, memo::tests::stopped_at};
        let (dir, mut store) = test_store("partial");
        let root = dir.join("checkout");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let write = |path: &str, text: &str| std::fs::write(root.join(path), text).unwrap();
        for index in 0..8 {
            write(&format!("f{index}.txt"), &format!("file {index}"));
        }
        write("big.bin", &"1".repeat(64));
        for arguments in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "x"]] {
            crate::git::test_support::git(&root, arguments);
        }
        let register = Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: root.to_str().unwrap().into(),
        };
        store.execute("reg", &register, &register, 0).unwrap();
        let limits = Limits {
            max_file_bytes: 32,
            ..Limits::default()
        };
        let disk = |store: &Store| {
            let Outcome::Changes { events, scan } = store.changes("work", 0, 1000).unwrap() else {
                panic!("no changes");
            };
            let mut disk = Vec::new();
            for record in events {
                if let Event::DiskObserved { observation } = record.event {
                    disk.push((observation.path, observation.before, observation.after));
                }
            }
            (disk, scan.unwrap())
        };
        let first = stopped_at(&root, 3, limits);
        store.record_scan("work", &first, 1).unwrap();
        let (changes, summary) = disk(&store);
        assert!(
            changes.is_empty(),
            "a clean baseline is silent: {changes:?}"
        );
        assert_eq!(summary.file_count, 3);
        let coverage = summary.coverage.expect("a partial scan says so");
        assert_eq!(coverage.too_large_paths, ["big.bin"]);
        assert_eq!(coverage.omitted, 5);

        write("f7.txt", "changed");
        let second = stopped_at(&root, 3, limits);
        assert!(
            first
                .files
                .keys()
                .any(|path| !second.files.contains_key(path))
        );
        store.record_scan("work", &second, 2).unwrap();
        let (changes, _) = disk(&store);
        let [(path, before, FileState::Present { .. })] = &changes[..] else {
            panic!("{changes:?}");
        };
        assert_eq!(path, "f7.txt");
        assert_eq!(*before, None, "the previous scan did not version it");
        let _ = std::fs::remove_dir_all(&dir);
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
        let previous = store.previous_scan("w1").expect("previous scan");
        let found = Arc::new(scan.clone());
        let root = Path::new("/scan-test-ws");
        let mut respelled = VerifiedBaseline::check(root, previous, &found).expect("check");
        respelled.respelled = true;
        let stored = store.record_verified_scan("w1", &scan, respelled, 9);
        stored.expect("scan by a new path");
        assert!(written(&store) > moved, "the new path is stored");
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_checkout_with_a_repository_inside_has_its_scans_on_record() {
        let (dir, mut store) = test_store("inside");
        let root = dir.join("checkout");
        std::fs::create_dir_all(root.join("tools/inside")).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for at in ["", "tools/inside"] {
            crate::git::test_support::git(&root.join(at), &["init", "-q"]);
        }
        let register = Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: root.to_str().unwrap().into(),
        };
        store.execute("reg", &register, &register, 0).unwrap();
        let ends = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let scan = crate::git::observer::scan(&root, ends).unwrap();
        store.record_scan("work", &scan, 1).unwrap();
        let observe = |failure: Option<&str>| Command::ObserveScan {
            workspace_id: "work".into(),
            failure: failure.map(str::to_owned),
            coverage: Some(bound_scan_coverage("work", scan.coverage.clone())),
        };
        for (at, failure) in [(2, Some("deadline")), (3, None)] {
            let command = observe(failure);
            let done = store.execute(&format!("scan-{at}"), &command, &command, at);
            let Outcome::ScanObserved { failed, .. } = done.unwrap().outcome else {
                panic!("the outcome of a scan was refused");
            };
            assert_eq!(failed, failure.is_some());
        }
        assert!(store.state().scan_failures().is_empty());
        let named = &store.state().scan_coverage()["work"].submodule_paths;
        assert_eq!(named, &["tools/inside"]);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn four(head: char, files: [(char, bool); 4], unread: &[usize]) -> Snapshot {
        let mut scan = Snapshot {
            root: "/scan-test-ws".into(),
            common_dir: "/scan-test-ws/.git".into(),
            head: Some(head.to_string().repeat(40)),
            head_tree: Some(head.to_string().repeat(40)),
            branch: Some("main".into()),
            ..Snapshot::default()
        };
        for (index, (digest, dirty)) in files.into_iter().enumerate() {
            let path = format!("f{index}.rs");
            if unread.contains(&index) {
                scan.coverage.omitted += 1;
                scan.unobserved.insert(path.clone());
                let why = crate::git::observer::Unread::Omitted;
                scan.unread.insert(path, why);
                continue;
            }
            let version = FileVersion {
                digest: Some(digest.to_string().repeat(64)),
                kind: ObsFileKind::Regular,
                dirty,
                conflicted: false,
            };
            scan.files.insert(path, version);
        }
        scan
    }

    #[test]
    fn what_a_look_did_not_get_to_after_a_branch_switch_belongs_to_the_switch() {
        for (name, unread) in [("some", &[2, 3][..]), ("none", &[0, 1, 2, 3])] {
            let (dir, mut store) = test_store(&format!("switch-{name}"));
            let old = [('a', false); 4];
            let new = [('b', false); 4];
            store.record_scan("w1", &four('1', old, &[]), 1).unwrap();
            store.record_scan("w1", &four('2', new, unread), 2).unwrap();
            let told = |store: &Store| {
                let by_hand = store.state().uncoordinated().get("w1");
                let by_hand = by_hand
                    .into_iter()
                    .flatten()
                    .flat_map(|change| &change.files);
                let checkouts = store.state().checkouts().get("w1");
                let checkouts = checkouts.into_iter().flatten().map(|change| change.files);
                (
                    checkouts.collect::<Vec<_>>(),
                    by_hand.map(|file| file.path.clone()).collect::<Vec<_>>(),
                )
            };
            let mut seen = vec![told(&store)];
            for (at, unread) in [(3, &[3][..]), (4, &[])] {
                store
                    .record_scan("w1", &four('2', new, unread), at)
                    .unwrap();
                seen.push(told(&store));
            }
            assert_eq!(seen, vec![(vec![4], Vec::new()); 3], "{name}");
            let mut edited = new;
            edited[3] = ('c', true);
            store.record_scan("w1", &four('2', edited, &[]), 5).unwrap();
            assert_eq!(told(&store), (vec![4], vec!["f3.rs".into()]), "{name}");
            drop(store);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn any_number_of_files_changed_by_hand_is_recorded_and_told_with_its_count() {
        for count in [1, 8, 9, 65, 300, 5000] {
            let (dir, mut store) = test_store(&format!("by-hand-{count}"));
            let scan = |digest: char| Snapshot {
                root: "/scan-test-ws".into(),
                common_dir: "/scan-test-ws/.git".into(),
                files: (0..count)
                    .map(|index| {
                        let version = FileVersion {
                            digest: Some(digest.to_string().repeat(64)),
                            kind: ObsFileKind::Regular,
                            dirty: true,
                            conflicted: false,
                        };
                        (format!("f{index:04}.rs"), version)
                    })
                    .collect(),
                ..Snapshot::default()
            };
            store.record_scan("w1", &scan('a'), 1).expect("baseline");
            let recorded = store.record_scan("w1", &scan('b'), 2);
            assert_eq!(recorded.map_err(|e| e.to_string()), Ok(count), "{count}");
            let told = &store.state().uncoordinated()["w1"];
            let told: Vec<_> = told
                .iter()
                .map(|change| serde_json::to_value(change).unwrap())
                .collect();
            assert_eq!(told.len(), 1, "{count}");
            assert_eq!(told[0]["files"].as_array().unwrap().len(), count.min(8));
            let more = told[0]["more"].as_u64().unwrap_or(0);
            assert_eq!(more, count.saturating_sub(8) as u64);
            assert!(told[0].to_string().len() < 2048, "{count}");
            assert_eq!(store.record_scan("w1", &scan('b'), 3).unwrap(), 0);
            drop(store);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_large_scan_outlives_a_restart_and_goes_with_its_workspace() {
        let (dir, mut store) = test_store("large");
        let version = |digest: usize| FileVersion {
            digest: Some(format!("{digest:064x}")),
            kind: ObsFileKind::Regular,
            dirty: false,
            conflicted: false,
        };
        let mut scan = Snapshot {
            root: "/scan-test-ws".into(),
            common_dir: "/scan-test-ws/.git".into(),
            files: (0..5000)
                .map(|index| (format!("f{index}"), version(index)))
                .collect(),
            ..Snapshot::default()
        };
        store.record_scan("w1", &scan, 1).expect("first scan");
        let rows = |store: &Store| -> i64 {
            let count = "SELECT count(*) FROM git_snapshots";
            let rows = store.connection.query_row(count, [], |row| row.get(0));
            rows.expect("count rows")
        };
        assert_eq!(rows(&store), 257);
        for (digest, reopen) in [(9001, false), (9002, true), (9003, false)] {
            if reopen {
                drop(store);
                store = Store::open(&dir.join("state.sqlite")).expect("reopen");
            }
            let before = scan.files.insert("f7".into(), version(digest)).unwrap();
            let seen = store.record_scan("w1", &scan, 2).expect("edited");
            assert_eq!(seen, 1, "{digest}");
            let last = "SELECT event_json FROM events
                 WHERE json_extract(event_json, '$.type') = 'disk_observed'
                 ORDER BY seq DESC LIMIT 1";
            let event: String = store
                .connection
                .query_row(last, [], |row| row.get(0))
                .expect("the edit is recorded");
            let Event::DiskObserved { observation } = serde_json::from_str(&event).unwrap() else {
                panic!("{event}");
            };
            assert_eq!(
                (observation.before, observation.after),
                (
                    Some(observed_file_state(Some(&before)).unwrap()),
                    observed_file_state(Some(&version(digest))).unwrap()
                )
            );
        }
        let remove = Command::WorkspaceRemove {
            workspace_id: "w1".into(),
            apply: true,
        };
        store.execute("rm", &remove, &remove, 3).expect("remove");
        assert_eq!(rows(&store), 0);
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
                more: 0,
                at_ms: 2,
                generation: store.state().generation(),
                delivered: Vec::new(),
            },
        };
        let raw_len = serde_json::to_string(&oversized_event)
            .expect("serialize")
            .len();
        assert!(!paging::event_fits_page(raw_len));

        let replaced = crate::store::baseline::Rows {
            row: r#"{"replaced":true}"#.into(),
            parts: vec![(0, "{}".into())],
            afresh: true,
        };
        let err = store
            .commit_with_snapshot(
                &[oversized_event],
                None,
                Some(("w1", &replaced, r#"{"replaced":true}"#)),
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
            ..ScanCoverage::default()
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
