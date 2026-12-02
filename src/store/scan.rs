//! Persisting a complete Git scan and the facts derived from it.

use super::{IDENTITY_CHANGED, Store, StoreResult};
use crate::observer::{
    FileKind, FileVersion, Limits, Snapshot, diff, holds_commit, repository_id, same_root,
};
use langspan_core::{
    Command, FileState, MAX_UNCOORDINATED_OBSERVED, ObservedFile, Outcome, ScanCoverage,
    ScanSummary, decide, validate_observed_file,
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

impl Store {
    /// Persist a complete read-only Git scan and its derived facts atomically.
    pub fn record_scan(
        &mut self,
        workspace_id: &str,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> StoreResult<usize> {
        let (branches, snapshot_json) = self.validate_scan(workspace_id, snapshot, now_ms)?;
        let previous = self.load_previous_snapshot(workspace_id, snapshot)?;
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
            events.extend(decision.events);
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
                .then(|| snapshot.coverage.clone()),
        };
        self.commit_with_snapshot(
            &events,
            None,
            Some((
                workspace_id,
                &snapshot_json,
                &serde_json::to_string(&summary)?,
            )),
        )?;
        Ok(observed)
    }

    fn validate_scan(
        &self,
        workspace_id: &str,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> StoreResult<(Branches, String)> {
        let workspace = self
            .state
            .workspaces()
            .get(workspace_id)
            .ok_or("cannot store a scan for an unregistered workspace")?;
        if workspace.root != snapshot.root
            && !same_root(Path::new(&workspace.root), Path::new(&snapshot.root))
        {
            return Err("scan root differs from the registered physical workspace".into());
        }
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

    fn load_previous_snapshot(
        &self,
        workspace_id: &str,
        snapshot: &Snapshot,
    ) -> StoreResult<Option<Snapshot>> {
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
        let mut old: Snapshot = serde_json::from_str(&json)?;
        if old.root != snapshot.root || old.common_dir != snapshot.common_dir {
            // When reached through a moved/symlinked path, require the same
            // directories and that the checkout still holds the previous HEAD.
            let same = |a: &str, b: &str| same_root(Path::new(a), Path::new(b));
            let same_checkout = same(&old.root, &snapshot.root)
                && same(&old.common_dir, &snapshot.common_dir)
                && old.head.as_deref().is_some_and(|head| {
                    holds_commit(
                        Path::new(&snapshot.root),
                        head,
                        Instant::now() + Duration::from_millis(500),
                    )
                    .unwrap_or(false)
                });
            if !same_checkout {
                return Err(IDENTITY_CHANGED.into());
            }
            old.root.clone_from(&snapshot.root);
            old.common_dir.clone_from(&snapshot.common_dir);
        }
        Ok(Some(old))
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
