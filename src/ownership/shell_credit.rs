use crate::ownership::journal::{
    MAX_PATHS_PER_WRITE, by_file, entries_for, head_content, read_file, shell_before,
};
use crate::regions::line_keys::{Lines, diff_lines, line_key};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

/// Of the files a shell command changed, who keeps the lines it only
/// reformatted (issues #124 and #141): files whose whole change is the
/// command's session's, and the credited lines of the rest, by session.
#[derive(Debug, Default)]
pub(crate) struct Reformats {
    pub(crate) whole: Vec<String>,
    /// Path, session, and the lines credited to that session.
    pub(crate) partial: Vec<(String, String, Lines)>,
}

/// One file a shell command changed that it is not simply credited with.
pub(crate) struct Candidate {
    pub(crate) path: String,
    /// Another session's command could also have written it.
    pub(crate) overlapped: bool,
}

pub(crate) fn record_shell(
    (state_dir, root): (&Path, &Path),
    run: &crate::shell::Record,
    before: &crate::shell::Snapshot,
    paths: &[String],
    deadline: Instant,
) -> Result<usize, crate::Error> {
    if paths.len() > MAX_PATHS_PER_WRITE {
        return Ok(paths.len());
    }
    let clean = |path: &&String| !before.files.contains_key(*path);
    let clean: Vec<&str> = paths.iter().filter(clean).map(String::as_str).collect();
    let head = before.head.as_deref();
    let committed = head.map(|head| super::head_files::contents(root, &clean, head, deadline));
    let origin = super::journal::Origin::Shell {
        snapshot: before,
        committed: &committed.unwrap_or_default(),
        deadline,
        started_ms: run.started_ms,
    };
    super::journal::record_with_edits(state_dir, root, &run.session_id, paths, origin, &[])
}

/// Of `candidates`, files `session_id`'s shell command changed that are not
/// simply its own (another session's overlapping command could also have
/// written them, or the command rewrote another session's uncommitted
/// lines), who is credited with each part of the change
/// (`crate::ownership::reformat::authors`). A line of the file before the command is a
/// session's when every copy of it the file holds was gained since `HEAD`
/// and journaled writes of that session alone added it (a subagent's count
/// as its parent's, the command's session); it is committed when no copy
/// was. A file with a write whose lines are not known, or whose content
/// before the command, now or in `HEAD` is not known, has none.
pub(crate) fn reformat_authors(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    candidates: &[Candidate],
    snapshot: &crate::shell::Snapshot,
    deadline: Instant,
) -> Reformats {
    let mut found = Reformats::default();
    if candidates.len() > MAX_PATHS_PER_WRITE {
        return found;
    }
    let paths: Vec<String> = candidates.iter().map(|c| c.path.clone()).collect();
    let entries = entries_for(state_dir, root, &paths);
    let files = by_file(&entries);
    for candidate in candidates {
        if Instant::now() >= deadline {
            break;
        }
        let path = &candidate.path;
        let Some(file) = files.get(path.as_str()).filter(|f| f.unknown.is_empty()) else {
            continue;
        };
        let credited = || -> Option<crate::ownership::reformat::Credited> {
            let before = shell_before(state_dir, root, snapshot, path, deadline)?;
            let now = read_file(root, path)??;
            let head = head_content(root, path, snapshot.head.as_deref(), deadline)?;
            let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
            for line in before.split_inclusive(|byte| *byte == b'\n') {
                counts.entry(line_key(line)).or_default().0 += 1;
            }
            for key in diff_lines(&head, &before)?.added {
                counts.entry(key).or_default().1 += 1;
            }
            let change = crate::ownership::reformat::Change {
                before: &before,
                after: &now,
                language: crate::text::source_tokens::language(path),
                command: session_id,
                overlapped: candidate.overlapped,
            };
            crate::ownership::reformat::authors(&change, |key| {
                use crate::ownership::reformat::Author;
                let (copies, uncommitted) = counts.get(key).copied().unwrap_or_default();
                if uncommitted == 0 {
                    return Author::Committed;
                }
                if uncommitted < copies {
                    return Author::Unknown;
                }
                let writers: BTreeSet<&str> = file
                    .added
                    .get(key)
                    .into_iter()
                    .flatten()
                    .map(|session| {
                        if crate::ids::is_own(session_id, session) {
                            session_id
                        } else {
                            session
                        }
                    })
                    .collect();
                let mut writers = writers.into_iter();
                match (writers.next(), writers.next()) {
                    (Some(writer), None) => Author::Session(writer.to_owned()),
                    _ => Author::Unknown,
                }
            })
        };
        match credited() {
            Some(credited) if credited.whole => found.whole.push(path.clone()),
            Some(credited) => found.partial.extend(
                credited
                    .sessions
                    .into_iter()
                    .map(|(session, lines)| (path.clone(), session, lines)),
            ),
            None => {}
        }
    }
    found
}
