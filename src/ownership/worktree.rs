pub(crate) use super::commit::{Guarded, guard_hook as guard_commit};
pub(crate) use super::shell_credit::{Candidate, reformat_authors};
use super::{attribution::is_live, uncommitted};
pub(crate) use crate::ownership::formatter::notice as formatter_notice;
pub(crate) use crate::ownership::journal::{
    Origin, before_edit, before_shell, head_content, head_state, read_file, record, record_partial,
    rewrites_others,
};
use crate::{
    fs::file_state::{file_content, version_of},
    hosts::port::Config,
    ids::is_own,
    shell::Snapshot,
};
use langspan_core::{MAX_LEFT, MAX_WRITTEN, WrittenLines};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

pub(crate) fn session_paths(
    state_dir: &Path,
    root: &Path,
    me: &str,
    deadline: Instant,
) -> Vec<String> {
    crate::ownership::journal::entries_until(state_dir, root, deadline)
        .0
        .into_iter()
        .filter(|entry| is_own(me, &entry.session_id))
        .map(|entry| entry.path)
        .collect()
}

pub(crate) struct CommitSources {
    pub peers: Vec<(String, Vec<u8>, Vec<u8>)>,
    pub callers: Vec<(String, Vec<u8>)>,
}

fn selected_versions(
    root: &Path,
    start: &Path,
    steps: &[crate::shell::GitStep],
    changed: &BTreeMap<String, [u8; 2]>,
    deadline: Instant,
) -> Option<BTreeMap<String, bool>> {
    use crate::shell::GitStep;
    let mut selected = BTreeMap::new();
    for (path, [index, _]) in changed {
        if !matches!(index, b' ' | b'?' | b'D' | b'U') {
            selected.insert(path.clone(), false);
        }
    }
    let root = root.canonicalize().ok()?;
    for step in steps {
        let (cwd, paths, untracked, index_only, paths_only) = match step {
            GitStep::Add {
                cwd,
                pathspecs,
                update,
            } => (cwd, pathspecs, !update, false, false),
            GitStep::Commit {
                cwd,
                pathspecs,
                all,
                include,
            } => (
                cwd,
                pathspecs,
                false,
                !all && pathspecs.is_empty(),
                !include && !pathspecs.is_empty(),
            ),
        };
        let dir = start
            .join(cwd.as_deref().unwrap_or(Path::new("")))
            .canonicalize()
            .ok()?;
        if !dir.starts_with(&root) {
            return None;
        }
        if index_only {
            break;
        }
        let scoped;
        let listing = if paths.is_empty() {
            changed
        } else {
            let specs: Vec<_> = paths.iter().map(String::as_str).collect();
            scoped = uncommitted::path_status(&dir, &specs, deadline)?;
            &scoped
        };
        if paths_only {
            selected.retain(|path, _| listing.contains_key(path));
        }
        for (path, status) in listing {
            if status != b"??" || untracked || selected.contains_key(path) {
                selected.insert(path.clone(), true);
            }
        }
    }
    Some(selected)
}

pub(crate) fn commit_sources(
    state_dir: &Path,
    root: &Path,
    me: &str,
    call: &crate::hosts::port::ShellCall,
    limit: usize,
    deadline: Instant,
) -> Option<CommitSources> {
    let steps = crate::shell::git_steps(&call.command).ok()?;
    let commit = steps
        .iter()
        .position(|step| matches!(step, crate::shell::GitStep::Commit { .. }))?;
    let changed = uncommitted::path_status(root, &[], deadline)?;
    let start = call.cwd.as_deref().map(Path::new).unwrap_or(root);
    let mut selected = selected_versions(root, start, steps.get(..=commit)?, &changed, deadline)?;
    let mut entries = crate::ownership::journal::entries_until(state_dir, root, deadline).0;
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.at_ms));
    let mut seen = BTreeSet::new();
    let mut sources = CommitSources {
        peers: Vec::new(),
        callers: Vec::new(),
    };
    for (at, entry) in entries.iter().enumerate() {
        let path = &entry.path;
        if Instant::now() >= deadline {
            break;
        }
        if !changed.contains_key(path) || langspan_graph::Language::for_path(path).is_none() {
            continue;
        }
        let latest = seen.insert(path.clone());
        if is_own(me, &entry.session_id) && sources.callers.len() < limit {
            let Some(worktree) = selected.remove(path) else {
                continue;
            };
            let bytes = if worktree {
                read_file(root, path).flatten()
            } else {
                crate::git::output(
                    root,
                    &["cat-file", "blob", &format!(":{path}")],
                    deadline,
                    super::journal::MAX_FILE_BYTES as usize,
                )
                .ok()
            };
            if let Some(bytes) = bytes {
                sources.callers.push((path.clone(), bytes));
            }
        } else if latest
            && !is_own(me, &entry.session_id)
            && !entry.partial
            && sources.peers.len() < limit
            && let Some(Some(after)) = read_file(root, path)
            && version_of(Some(&after)) == entry.after
            && let Some(before) = head_content(root, path, Some("HEAD"), deadline)
            && let Some(outstanding) = crate::regions::line_keys::diff_lines(&before, &after)
            && sums_to(entries.iter().skip(at), entry, &outstanding)
        {
            sources.peers.push((path.clone(), before, after));
        }
    }
    Some(sources)
}

fn sums_to<'a>(
    entries: impl Iterator<Item = &'a crate::ownership::journal::Entry>,
    latest: &crate::ownership::journal::Entry,
    target: &crate::regions::line_keys::Lines,
) -> bool {
    let mut left: BTreeMap<&str, i64> = BTreeMap::new();
    for (lines, sign) in [(&target.added, 1), (&target.removed, -1)] {
        for key in lines {
            *left.entry(key).or_default() += sign;
        }
    }
    for entry in entries.filter(|entry| entry.path == latest.path) {
        let Some(lines) = entry.lines.as_ref().filter(|_| !entry.partial) else {
            return false;
        };
        if entry.session_id != latest.session_id {
            return false;
        }
        for (keys, sign) in [(&lines.added, -1), (&lines.removed, 1)] {
            for key in keys {
                *left.entry(key).or_default() += sign;
            }
        }
        left.retain(|_, count| *count != 0);
        if left.is_empty() {
            return true;
        }
    }
    false
}

/// Distinct files whose uncommitted change `left_sessions` reads, at most:
/// two bounded Git reads each.
const LEFT_PATHS: usize = 32;

/// The sessions other than `me` whose journaled lines are still among the
/// uncommitted changes of the checkout at `root`, at most `MAX_LEFT`. The
/// coordinator decides which of them have ended. Bounded by `LEFT_PATHS`
/// files read and by `deadline`; a file that cannot be read in time counts
/// as still changed.
pub(crate) fn left_sessions(
    state_dir: &Path,
    root: &Path,
    me: &str,
    deadline: Instant,
) -> Vec<String> {
    uncommitted::sessions_with_changes(state_dir, root, me, deadline, MAX_LEFT, LEFT_PATHS)
}

/// Of `paths`, which `session_id`'s command changed from the versions in
/// `before`, the lines it removed or replaced that another live session
/// wrote within `LINE_HORIZON_MS`, newest writer first.
fn replaced_lines(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    paths: &[String],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let entries = crate::ownership::journal::entries_for(&config.state_dir, &config.root, paths);
    let now_ms = crate::shell::now_ms();
    let mut found = Vec::new();
    for path in paths {
        if Instant::now() >= deadline {
            break;
        }
        if !entries
            .iter()
            .any(|entry| &entry.path == path && !is_own(session_id, &entry.session_id))
        {
            continue;
        }
        let Some(base) = crate::ownership::journal::shell_before(
            &config.state_dir,
            &config.root,
            before,
            path,
            deadline,
        ) else {
            continue;
        };
        let Some(now) = crate::ownership::journal::read_file(&config.root, path) else {
            continue;
        };
        let now = now.unwrap_or_default();
        let (Ok(old), Ok(new)) = (std::str::from_utf8(&base), std::str::from_utf8(&now)) else {
            continue;
        };
        let Some(changes) = crate::regions::line_diff::compared(old, new) else {
            continue;
        };
        let ranges = crate::ownership::lines::changed_ranges(&changes);
        found.extend(
            crate::ownership::overwritten(&entries, session_id, path, &base, Some(&ranges), now_ms)
                .into_iter()
                .filter(|written| !is_own(session_id, &written.session_id)),
        );
    }
    if found.is_empty() {
        return Ok(found);
    }
    let live =
        crate::ownership::commit::live_sessions(config, deadline).map_err(crate::Error::from)?;
    found.retain(|written| is_live(&live, &written.session_id));
    found.sort_by_key(|written| written.age_ms);
    found.truncate(MAX_WRITTEN);
    Ok(found)
}

/// `replaced_lines` for the files a shell run `changed`, less those in
/// `skipped` (another session's own edit while it ran, a file it only
/// reformatted).
pub(crate) fn replaced_in(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    changed: &[String],
    skipped: [&[String]; 2],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let paths: Vec<String> = changed
        .iter()
        .filter(|path| !skipped.iter().any(|skip| skip.contains(path)))
        .cloned()
        .collect();
    replaced_lines(config, session_id, before, &paths, deadline)
}

type Located = (
    Vec<langspan_core::ObservedFile>,
    Vec<langspan_core::PathRegions>,
    Vec<langspan_core::WrittenLines>,
);

/// Each file's version on disk; for a file with a stated edit, where the
/// edit falls in that same version; and, given the state directory and this
/// session's ID, the lines the edit would change that other sessions wrote
/// recently ([ADR 0028](../docs/adr/0028-line-ownership.md)), from the line
/// journal's entries for these files only (ADR 0026). Each file
/// is read once, so all three describe the same bytes. For a file that
/// cannot be placed there are no regions (it is held whole) and the edit may
/// change any line. From `locate_until` on there are no regions and no
/// written lines: with too little time left the lines go unchecked, and a
/// check that cannot finish never refuses.
pub(crate) fn located_files(
    root: &Path,
    keys: &[String],
    edits: &[(String, crate::regions::Edit)],
    locate_until: Instant,
    journal: Option<(&Path, &str)>,
) -> Located {
    let journal = journal.filter(|_| Instant::now() < locate_until);
    let journal = journal.map(|(state_dir, session_id)| {
        (
            crate::ownership::journal::entries_for(state_dir, root, keys),
            session_id,
        )
    });
    let mut base = Vec::new();
    let mut regions = Vec::new();
    let mut overwrites: Vec<langspan_core::WrittenLines> = Vec::new();
    let now_ms = crate::shell::now_ms();
    for key in keys {
        let Some(content) = file_content(root, key) else {
            continue;
        };
        base.push(langspan_core::ObservedFile {
            path: key.clone(),
            state: version_of(content.as_deref()),
        });
        let in_time = Instant::now() < locate_until;
        let edit = edits
            .iter()
            .find(|(path, _)| path == key)
            .map(|(_, edit)| edit)
            .filter(|_| in_time);
        if let (Some(bytes), Some(edit)) = (&content, edit)
            && let Some(located) = crate::regions::locate(key, bytes, edit)
        {
            regions.push(located);
        }
        if let (Some(bytes), Some((entries, session_id)), true) = (&content, &journal, in_time) {
            let changed = edit
                .and_then(|edit| crate::ownership::lines::changes(Some(bytes), edit))
                .map(|changes| crate::ownership::lines::changed_ranges(&changes));
            overwrites.extend(crate::ownership::overwritten(
                entries,
                session_id,
                key,
                bytes,
                changed.as_deref(),
                now_ms,
            ));
        }
    }
    overwrites.truncate(langspan_core::MAX_WRITTEN);
    (base, regions, overwrites)
}

#[cfg(test)]
mod journal_lookup {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn a_writes_admission_reads_no_journal_entry_of_another_path() {
        let base = std::env::temp_dir().join(format!("ls-hook-journal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (state, root) = (base.join("state"), base.join("root"));
        fs::create_dir_all(&root).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        let others: Vec<String> = (0..20).map(|i| format!("m{i}.rs")).collect();
        for path in &others {
            fs::write(root.join(path), "x\n").unwrap();
        }
        for op in 0..10 {
            crate::ownership::journal::record(
                &state,
                &root,
                "peer",
                &others,
                crate::ownership::journal::Origin::Edit {
                    operation_id: &format!("op-{op}"),
                },
            )
            .unwrap();
        }
        assert_eq!(crate::ownership::journal::entries(&state, &root).len(), 200);
        crate::ownership::journal::entry_reads();
        fs::write(root.join("fresh.rs"), "y\n").unwrap();
        let keys = ["fresh.rs".to_owned()];
        let (base_files, _, overwrites) =
            located_files(&root, &keys, &[], Instant::now(), Some((&state, "me")));
        assert_eq!(base_files.len(), 1);
        assert!(overwrites.is_empty());
        assert_eq!(crate::ownership::journal::entry_reads(), 0);
        let later = Instant::now() + Duration::from_secs(60);
        located_files(&root, &others[..1], &[], later, Some((&state, "me")));
        assert_eq!(crate::ownership::journal::entry_reads(), 10);
        let _ = fs::remove_dir_all(&base);
    }

    /// Less than half the hook budget left: the lines are not looked up, so
    /// the admission is decided without them and never refused for them.
    #[test]
    fn past_the_locating_deadline_no_written_lines_are_sent() {
        let base = std::env::temp_dir().join(format!("ls-hook-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (state, root) = (base.join("state"), base.join("root"));
        fs::create_dir_all(&root).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        let keys = ["a.txt".to_owned()];
        fs::write(root.join("a.txt"), "old line\n").unwrap();
        crate::ownership::journal::before_edit(&state, "op-1", &root, &keys);
        fs::write(root.join("a.txt"), "peer's fresh line\n").unwrap();
        crate::ownership::journal::record(
            &state,
            &root,
            "peer",
            &keys,
            crate::ownership::journal::Origin::Edit {
                operation_id: "op-1",
            },
        )
        .unwrap();
        let later = Instant::now() + Duration::from_secs(60);
        let (_, _, overwrites) = located_files(&root, &keys, &[], later, Some((&state, "me")));
        assert_eq!(overwrites.len(), 1, "in time, the peer's line is found");
        let (files, _, overwrites) =
            located_files(&root, &keys, &[], Instant::now(), Some((&state, "me")));
        assert_eq!(files.len(), 1, "the version is still sent");
        assert!(overwrites.is_empty(), "{overwrites:?}");
        let _ = fs::remove_dir_all(&base);
    }
}
