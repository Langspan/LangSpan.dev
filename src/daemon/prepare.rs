//! Command preparation: resolving roots, file keys, regions and overlaps,
//! then rewriting a command into its verified or prepared form before the
//! core decides.

use super::unix::{LIVENESS_COALESCE_MS, now_ms};
use langspan_core::{Command, ErrorCode, KeyReport, ObservedFile, State, UnitKey};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The other workspaces whose roots overlap `canonical` as distinct
/// linked worktrees of one repository. Any other overlap is refused.
/// A registered root is kept as given, so it is compared both as given
/// and resolved: a root that is now a link to `canonical` overlaps it.
fn verified_overlaps(
    state: &State,
    workspace_id: &str,
    canonical: &Path,
    deadline: Instant,
) -> Result<Vec<String>, &'static str> {
    let overlaps = |other: &Path| canonical.starts_with(other) || other.starts_with(canonical);
    let mut verified = Vec::new();
    for old in state
        .workspaces()
        .values()
        .filter(|w| w.workspace_id != workspace_id)
    {
        let given = Path::new(&old.root);
        let resolved = fs::canonicalize(given).ok();
        if !(overlaps(given) || resolved.as_deref().is_some_and(overlaps)) {
            continue;
        }
        let other = resolved.as_deref().unwrap_or(given);
        let linked = crate::git::identity(canonical, deadline)
            .and_then(|a| crate::git::identity(other, deadline).map(|b| (a, b)))
            .is_ok_and(|(a, b)| {
                a.root == canonical
                    && b.root == other
                    && a.root != b.root
                    && a.common_dir == b.common_dir
            });
        if !linked {
            return Err("workspace root overlaps an existing physical workspace; reuse its ID");
        }
        verified.push(old.workspace_id.clone());
    }
    Ok(verified)
}

/// The checks `workspace move` makes before the core decides (roadmap
/// G6), each refusing with what failed and changing nothing: NEW_ROOT is
/// the top of a Git checkout; without `switch` the old root is gone;
/// with it the old root is still there and its `HEAD` commit is in
/// NEW_ROOT's object database, so both are checkouts of one repository.
/// Read-only Git, bounded by one deadline.
pub(super) fn prepare_move(
    state: &State,
    workspace_id: &str,
    root: &str,
    switch: bool,
) -> Result<Command, (ErrorCode, String)> {
    let Some(registered) = state.workspaces().get(workspace_id) else {
        // The core refuses an unknown ID in its own words.
        return Ok(Command::WorkspaceMoveVerified {
            workspace_id: workspace_id.into(),
            root: root.into(),
            verified_overlaps: Vec::new(),
        });
    };
    let invalid = |message: String| (ErrorCode::InvalidRoot, message);
    if root.len() > 4096 {
        return Err(invalid("NEW_ROOT exceeds 4096 bytes".into()));
    }
    let canonical = fs::canonicalize(root)
        .map_err(|e| invalid(format!("cannot resolve NEW_ROOT {root}: {e}")))?;
    if !canonical.is_dir() {
        return Err(invalid(format!(
            "NEW_ROOT {} is not a directory",
            canonical.display()
        )));
    }
    let text = canonical
        .to_str()
        .ok_or_else(|| invalid("NEW_ROOT must be UTF-8".into()))?
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(1);
    let not_top = |detail: String| {
        (
            ErrorCode::NotCheckoutTop,
            format!("{detail}; give the top directory of the checkout. Nothing changed"),
        )
    };
    let identity = crate::git::identity(&canonical, deadline).map_err(|_| {
        not_top(format!(
            "NEW_ROOT {} is not inside a Git checkout",
            canonical.display()
        ))
    })?;
    if identity.root != canonical {
        return Err(not_top(format!(
            "NEW_ROOT {} is inside the Git checkout at {}, not its top",
            canonical.display(),
            identity.root.display()
        )));
    }
    let old = Path::new(&registered.root);
    let old_exists = match fs::symlink_metadata(old) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(invalid(format!(
                "cannot tell whether the old root {} still exists: {error}",
                old.display()
            )));
        }
    };
    // The old root still resolves to NEW_ROOT, as when a link was left
    // where the checkout used to be: the same checkout, moved.
    // With or without --switch, there is nothing else to tell apart.
    let same = old_exists && crate::git::observer::same_root(old, &canonical);
    match (switch, old_exists) {
        _ if same => {}
        (false, true) => {
            let link = match fs::canonicalize(old) {
                Ok(target) if target != old => format!(
                    ": it is reached through a symbolic link and resolves to {}, not to NEW_ROOT",
                    target.display()
                ),
                Err(_) if old.is_symlink() => {
                    ": it is a symbolic link whose target cannot be resolved".into()
                }
                _ => String::new(),
            };
            return Err((
                ErrorCode::OldRootExists,
                format!(
                    "The old root {} still exists{link}. To coordinate the checkout at NEW_ROOT under {workspace_id} instead, add --switch; to coordinate both, register NEW_ROOT with `langspan workspace add`. Nothing changed",
                    old.display()
                ),
            ));
        }
        (true, false) => {
            return Err((
                ErrorCode::OldRootMissing,
                format!(
                    "The old root {} no longer exists; for a checkout that was moved, run without --switch. Nothing changed",
                    old.display()
                ),
            ));
        }
        // User-level hooks derive this ID from the old root, so every
        // new session there would claim it again and be refused.
        (true, true) if workspace_id == crate::ids::user_workspace_id(old) => {
            return Err((
                ErrorCode::RootDerivedId,
                format!(
                    "Workspace {workspace_id} has the ID user-level hooks derive from {}, so new sessions there would still claim it. To coordinate NEW_ROOT under this ID, move or delete that checkout first, then run this again without --switch; to coordinate both, register NEW_ROOT with `langspan workspace add`. Nothing changed",
                    old.display()
                ),
            ));
        }
        (true, true) => same_repository(old, &canonical, deadline)?,
        (false, false) => {}
    }
    let verified_overlaps = verified_overlaps(state, workspace_id, &canonical, deadline)
        .map_err(|message| (ErrorCode::WorkspaceConflict, message.into()))?;
    Ok(Command::WorkspaceMoveVerified {
        workspace_id: workspace_id.into(),
        root: text,
        verified_overlaps,
    })
}

/// `old`'s `HEAD` commit is in `new`'s object database.
fn same_repository(old: &Path, new: &Path, deadline: Instant) -> Result<(), (ErrorCode, String)> {
    let refused = |detail: String| {
        (
            ErrorCode::DifferentRepository,
            format!("{detail}. Nothing changed"),
        )
    };
    // As the observer runs Git: no fsmonitor program, no replace refs.
    let head = crate::git::output(
        old,
        &[
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "rev-parse",
            "--verify",
            "--quiet",
            "HEAD^{commit}",
        ],
        deadline,
        256,
    )
    .ok()
    .and_then(|bytes| String::from_utf8(bytes).ok())
    .map(|text| text.trim().to_owned())
    .filter(|oid| matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()))
    .ok_or_else(|| {
        refused(format!(
            "The old root {} has no commit to compare with NEW_ROOT; --switch needs one",
            old.display()
        ))
    })?;
    if crate::git::observer::holds_commit(new, &head, deadline)
        .map_err(|error| refused(format!("cannot read NEW_ROOT's objects: {error}")))?
    {
        Ok(())
    } else {
        Err(refused(format!(
            "NEW_ROOT {} does not hold the old root's HEAD commit {head}, so it is not a checkout of the same repository",
            new.display()
        )))
    }
}

/// A registration under an ID that is already bound, when it is not
/// refused. The registered root reached another way, such as through a link
/// left where the checkout used to be, is the same registration, kept as
/// given. A bound root that no longer exists is taken over by the top of a
/// checkout of the same repository, one whose Git common directory is the
/// one the workspace's scan recorded, as `workspace move` would rebind it
/// (issue #726): otherwise every hook from the new checkout is refused.
fn registered_binding(
    state: &State,
    workspace_id: &str,
    canonical: &Path,
    deadline: Instant,
) -> Option<Command> {
    let existing = state.workspaces().get(workspace_id)?;
    if crate::git::observer::same_root(Path::new(&existing.root), canonical) {
        return Some(Command::WorkspaceRegisterVerified {
            workspace_id: workspace_id.into(),
            root: existing.root.clone(),
            verified_overlaps: existing.verified_overlaps.clone(),
        });
    }
    // Git runs only once the bound root is gone: a refused hook sends a
    // registration with every tool call.
    if !matches!(
        fs::symlink_metadata(&existing.root),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    ) {
        return None;
    }
    let recorded = &state.workspace_git().get(workspace_id)?.repository_id;
    let identity = crate::git::identity(canonical, deadline).ok()?;
    let same_repository = identity
        .common_dir
        .to_str()
        .map(crate::git::observer::repository_id);
    if identity.root != canonical || same_repository.as_ref() != Some(recorded) {
        return None;
    }
    Some(Command::WorkspaceMoveVerified {
        workspace_id: workspace_id.into(),
        root: canonical.to_str()?.into(),
        verified_overlaps: verified_overlaps(state, workspace_id, canonical, deadline).ok()?,
    })
}

pub(super) fn prepare_register(
    state: &State,
    workspace_id: &str,
    root: &str,
) -> Result<Command, crate::Error> {
    if root.len() > 4096 {
        return Err("workspace root exceeds 4096 bytes".into());
    }
    let canonical =
        fs::canonicalize(root).map_err(|e| format!("cannot resolve workspace root: {e}"))?;
    if !canonical.is_dir() {
        return Err("workspace root must be a directory".into());
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    if let Some(command) = registered_binding(state, workspace_id, &canonical, deadline) {
        return Ok(command);
    }
    let verified_overlaps = verified_overlaps(state, workspace_id, &canonical, deadline)?;
    Ok(Command::WorkspaceRegisterVerified {
        workspace_id: workspace_id.into(),
        root: canonical
            .to_str()
            .ok_or("workspace root must be UTF-8")?
            .into(),
        verified_overlaps,
    })
}

/// The names of a write's `called` that admission may hold it for (issue
/// #917): those of a change its break check would alert to, by the same
/// rule (`call_candidates`) and Git's standing of other worktrees' changes.
/// So a change merged into the writer's checkout, or an ended session's
/// uncommitted change, holds no write, as it alerts to none (issue #217).
/// Only names are compared, so each call is a placeholder. Every name is
/// kept when the rule cannot be applied, and the write is held as before.
pub(super) fn called_sites(called: &[String]) -> Vec<langspan_core::CallSite> {
    called
        .iter()
        .map(|name| langspan_core::CallSite {
            path: "called".into(),
            line: 1,
            name: name.clone(),
            args: 0,
            member: false,
        })
        .collect()
}

fn prepare_called(
    state: &State,
    session_id: &str,
    called: &[String],
    standings: &langspan_core::Standings,
) -> Vec<String> {
    let calls = called_sites(called);
    let now = now_ms();
    let candidates = langspan_core::call_candidates(state, session_id, &calls, standings, now);
    match candidates {
        Ok(candidates) => called
            .iter()
            .filter(|name| candidates.values().any(|names| names.contains(*name)))
            .cloned()
            .collect(),
        Err(_) => called.to_vec(),
    }
}

pub(super) fn prepare(
    state: &State,
    command: &Command,
    standings: &langspan_core::Standings,
) -> Result<Command, crate::Error> {
    match command {
        Command::SessionResume {
            session_id,
            process,
            ..
        } => {
            return prepare_resume(state, session_id, process);
        }
        Command::StatusLine { root, from_ms } => {
            return Ok(crate::person::status_line::resolved(root, *from_ms));
        }
        _ => {}
    }
    let mut prepared = command.clone();
    match &mut prepared {
        Command::IntentSet {
            session_id, paths, ..
        }
        | Command::IntentPlan {
            session_id, paths, ..
        }
        | Command::Admit {
            session_id, paths, ..
        }
        | Command::Observe {
            session_id, paths, ..
        }
        | Command::ObserveTool {
            session_id, paths, ..
        } => *paths = prepare_paths(state, session_id, paths)?,
        // For `AdmitExpected` the daemon reads the files itself: a sender's `base` is not trusted.
        Command::AdmitExpected {
            session_id,
            paths,
            expected,
            base,
            ..
        } => {
            prepare_files(state, session_id, expected)?;
            *base = disk_versions(state, session_id, expected);
            *paths = prepare_paths(state, session_id, paths)?;
        }
        Command::AdmitTool {
            session_id,
            paths,
            base,
            regions,
            overwrites,
            keys,
            called,
            ..
        } => {
            *paths = prepare_paths(state, session_id, paths)?;
            prepare_files(state, session_id, base)?;
            prepare_regions(state, session_id, regions)?;
            prepare_bounded(
                overwrites,
                langspan_core::MAX_WRITTEN,
                "supply at most 64 written-lines entries",
                |w| prepare_path(state, session_id, &mut w.path),
            )?;
            prepare_bounded(
                keys,
                langspan_core::MAX_KEYS,
                "supply at most 64 versioned keys",
                |w| prepare_key(state, session_id, &mut w.key),
            )?;
            *called = prepare_called(state, session_id, called, standings);
        }
        Command::ReportKeys { session_id, keys } => prepare_reports(state, session_id, keys)?,
        Command::Holders {
            session_id,
            paths,
            base,
            regions,
        } => {
            *paths = prepare_paths(state, session_id, paths)?;
            prepare_files(state, session_id, base)?;
            prepare_regions(state, session_id, regions)?;
        }
        // A wait record admits nothing: a path may also name a directory (issue #244).
        Command::RecordWait {
            session_id,
            paths,
            changed,
            ..
        } => {
            *paths = resolve_paths(state, session_id, paths, true)?;
            prepare_files(state, session_id, changed)?;
        }
        Command::ObserveSource {
            session_id, files, ..
        } => prepare_files(state, session_id, files)?,
        Command::ObserveSessionLiveness {
            session_id,
            process,
            status,
        } => {
            // The same incarnation seen alive within the poll's
            // coalescing window is not probed again on the writer: on
            // macOS each probe starts a process listing.
            *status = match state.session_liveness().get(session_id) {
                Some(prior)
                    if prior.process == *process
                        && prior.generation == state.generation()
                        && prior.status == langspan_core::LivenessStatus::Alive
                        && now_ms().saturating_sub(prior.observed_at_ms) < LIVENESS_COALESCE_MS =>
                {
                    langspan_core::LivenessStatus::Alive
                }
                _ => crate::process::probe(process),
            };
        }
        _ => {}
    }
    Ok(prepared)
}

/// Sample both incarnations on the writer. A resume can arrive before the
/// periodic probe notices the exit, or while the old host is still alive.
/// A resume that replaces no binding is prepared as a plain observation.
fn prepare_resume(
    state: &State,
    session_id: &str,
    process: &langspan_core::ProcessIdentity,
) -> Result<Command, crate::Error> {
    use langspan_core::LivenessStatus::{Alive, Exited};
    let prior = state
        .session_liveness()
        .get(session_id)
        .filter(|prior| prior.generation == state.generation() && prior.process != *process);
    let Some(prior) = prior else {
        return prepare(
            state,
            &Command::ObserveSessionLiveness {
                session_id: session_id.into(),
                process: process.clone(),
                status: Alive,
            },
            &Default::default(),
        );
    };
    let pair = [prior.process.clone(), process.clone()];
    Ok(Command::SessionResume {
        session_id: session_id.into(),
        process: process.clone(),
        exited: (crate::process::probe_all(&pair).as_slice() == [Exited, Alive])
            .then(|| prior.process.clone()),
    })
}

fn prepare_bounded<T>(
    items: &mut [T],
    limit: usize,
    err: &str,
    mut f: impl FnMut(&mut T) -> Result<(), crate::Error>,
) -> Result<(), crate::Error> {
    if items.len() > limit {
        return Err(err.into());
    }
    items.iter_mut().try_for_each(&mut f)
}

fn prepare_path(state: &State, session_id: &str, path: &mut String) -> Result<(), crate::Error> {
    *path = prepare_paths(state, session_id, std::slice::from_ref(path))?
        .pop()
        .ok_or("missing file key")?;
    Ok(())
}

fn prepare_key(state: &State, session_id: &str, key: &mut UnitKey) -> Result<(), crate::Error> {
    match key {
        UnitKey::File { path } | UnitKey::Symbol { path, .. } => {
            prepare_path(state, session_id, path)
        }
    }
}

/// Each observed version is keyed by the same canonical file key an
/// admission of that path would use.
fn prepare_files(
    state: &State,
    session_id: &str,
    files: &mut [ObservedFile],
) -> Result<(), crate::Error> {
    prepare_bounded(files, 64, "supply at most 64 observed file versions", |f| {
        prepare_path(state, session_id, &mut f.path)
    })
}

fn prepare_regions(
    state: &State,
    session_id: &str,
    regions: &mut [langspan_core::PathRegions],
) -> Result<(), crate::Error> {
    prepare_bounded(regions, 64, "supply regions for at most 64 files", |r| {
        prepare_path(state, session_id, &mut r.path)
    })
}

fn prepare_reports(
    state: &State,
    session_id: &str,
    reports: &mut [KeyReport],
) -> Result<(), crate::Error> {
    if reports.len() > langspan_core::MAX_KEYS
        || reports
            .iter()
            .any(|report| report.enclosing.len() > langspan_core::MAX_KEY_DEPTH + 1)
    {
        return Err("report at most 64 keys, each with at most 9 enclosing keys".into());
    }
    for report in reports {
        for around in &mut report.enclosing {
            prepare_key(state, session_id, &mut around.key)?;
        }
        prepare_key(state, session_id, &mut report.key)?;
    }
    Ok(())
}

fn prepare_paths(
    state: &State,
    session_id: &str,
    paths: &[String],
) -> Result<Vec<String>, crate::Error> {
    resolve_paths(state, session_id, paths, false)
}

fn resolve_paths(
    state: &State,
    session_id: &str,
    paths: &[String],
    any_leaf: bool,
) -> Result<Vec<String>, crate::Error> {
    let paths: BTreeSet<_> = paths.iter().collect();
    if paths.is_empty() || paths.len() > 64 {
        return Err("supply 1..64 relative file paths".into());
    }
    let Some(session) = state.sessions().get(session_id) else {
        return Ok(paths.into_iter().cloned().collect());
    };
    let Some(workspace) = state.workspaces().get(&session.workspace_id) else {
        return Err("session workspace is missing".into());
    };
    let root = Path::new(&workspace.root);
    // A root reached through a link is the checkout the link leads to,
    // unless the scan found that to be another repository.
    let current_root = fs::canonicalize(root)?;
    if current_root != root
        && state
            .scan_failures()
            .get(&session.workspace_id)
            .is_some_and(|failure| failure.detail == crate::store::IDENTITY_CHANGED)
    {
        return Err("workspace root identity changed; use a new workspace registration".into());
    }
    // Other registered roots, resolved like this one, so a root behind
    // a link still bounds its own files. A root that no longer resolves
    // keeps its stored form.
    let others: Vec<PathBuf> = state
        .workspaces()
        .iter()
        .filter(|(id, _)| **id != session.workspace_id)
        .map(|(_, workspace)| {
            let stored = Path::new(&workspace.root);
            fs::canonicalize(stored).unwrap_or_else(|_| stored.to_path_buf())
        })
        .collect();
    // Another workspace ID that now resolves to this very root, as when
    // a registered clone's root was replaced by a link to another
    // registered clone: both would admit the same physical files while
    // the core keeps their leases apart, so neither admits any.
    if others.contains(&current_root) {
        return Err("workspace root now resolves to another registered workspace's root; move or remove one of them".into());
    }
    let mut keys = paths
        .iter()
        .map(|path| -> Result<String, crate::Error> {
            let key = file_key(&current_root, path, any_leaf)?;
            let full = current_root.join(&key);
            if others.iter().any(|descendant| {
                *descendant != current_root
                    && descendant.starts_with(&current_root)
                    && full.starts_with(descendant)
            }) {
                return Err("file belongs to a registered descendant workspace; attach that physical root separately".into());
            }
            Ok(key)
        })
        .collect::<Result<Vec<_>, _>>()?;
    keys.sort();
    keys.dedup();
    Ok(keys)
}

fn file_key(root: &Path, key: &str, any_leaf: bool) -> Result<String, crate::Error> {
    if key.is_empty()
        || key.len() > 512
        || key.contains(['\\', '\0'])
        || key
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(
            "file keys must be normalized relative paths of 1..512 bytes without traversal".into(),
        );
    }
    let mut ancestor = root.join(key);
    let mut suffix = Vec::new();
    let metadata = loop {
        match fs::symlink_metadata(&ancestor) {
            Ok(metadata) => break metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                suffix.push(
                    ancestor
                        .file_name()
                        .ok_or("cannot resolve file parent")?
                        .to_owned(),
                );
                if !ancestor.pop() {
                    return Err("cannot resolve file parent".into());
                }
            }
            Err(error) => return Err(error.into()),
        }
    };
    let mut resolved = fs::canonicalize(&ancestor)?;
    if !resolved.starts_with(root) {
        return Err("resolved file path leaves the registered workspace".into());
    }
    let target = fs::metadata(&resolved)?;
    if suffix.is_empty() {
        if !any_leaf && (!target.is_file() || crate::fs::identity::links(&resolved)? > 1) {
            return Err("admission supports regular files with a single hard link".into());
        }
    } else if !target.is_dir() || (!metadata.is_dir() && !metadata.file_type().is_symlink()) {
        return Err("new file parent must be a directory".into());
    }
    resolved.extend(suffix.into_iter().rev());
    if resolved.parent().is_some_and(|parent| {
        parent
            .ancestors()
            .take_while(|directory| *directory != root)
            .any(|directory| directory.join(".git").try_exists().unwrap_or(true))
    }) {
        return Err(
            "file belongs to a nested Git workspace; attach that physical root separately".into(),
        );
    }
    let relative = resolved
        .strip_prefix(root)?
        .to_str()
        .ok_or("file path must be UTF-8")?
        .to_string();
    if relative.len() > 512 {
        return Err("resolved file key exceeds 512 bytes".into());
    }
    Ok(relative)
}

/// The version on disk of each file the sender named, in the session's
/// workspace. A file that cannot be read within bounds (a link, a special
/// file, over 4 MiB) is left out, so its base stays unknown.
fn disk_versions(state: &State, session_id: &str, files: &[ObservedFile]) -> Vec<ObservedFile> {
    let Some(root) = state
        .sessions()
        .get(session_id)
        .and_then(|session| state.workspaces().get(&session.workspace_id))
        .map(|workspace| Path::new(&workspace.root))
    else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(|file| {
            Some(ObservedFile {
                path: file.path.clone(),
                state: crate::fs::file_state::file_state(root, &file.path)?,
            })
        })
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn a_registered_child_boundary_survives_removal_of_its_git_marker() {
        let directory =
            std::env::temp_dir().join(format!("langspan-worktree-boundary-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let root = fs::canonicalize(&directory).unwrap();
        let child = root.join("nested");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("a.rs"), "fixture").unwrap();
        let mut state = State::default();
        for (id, path, links) in [
            ("parent", &root, vec![]),
            ("child", &child, vec!["parent".into()]),
        ] {
            langspan_core::StatusRecord::Workspace {
                key: id.into(),
                workspace: langspan_core::Workspace {
                    workspace_id: id.into(),
                    root: path.to_str().unwrap().into(),
                    verified_overlaps: links,
                },
            }
            .apply(&mut state)
            .unwrap();
            langspan_core::StatusRecord::Session {
                key: id.into(),
                session: langspan_core::Session {
                    session_id: id.into(),
                    workspace_id: id.into(),
                    generation: 0,
                    parent: None,
                    headless: false,
                },
            }
            .apply(&mut state)
            .unwrap();
        }
        let parent = prepare_paths(&state, "parent", &["nested/a.rs".into()]);
        let own_child = prepare_paths(&state, "child", &["a.rs".into()]);
        fs::remove_dir_all(directory).unwrap();
        assert!(
            parent
                .unwrap_err()
                .to_string()
                .contains("registered descendant")
        );
        assert_eq!(own_child.unwrap(), ["a.rs"]);
    }
}
