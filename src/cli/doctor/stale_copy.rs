//! Working copies that lack lines `HEAD` gained, with no live session owning
//! the edit (issue #899).

use crate::{
    git,
    git::observer::same_root,
    ownership::{
        commit_diff::{FileDiff, body_lines, parse_diff},
        journal::{self, Entry},
        liveness::{Live, live_in},
    },
};
use langspan_core::{LeaseStatus, State, Workspace};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

/// How many first-parent commits on `HEAD` are checked for gained lines.
const MAX_HEAD_COMMITS: usize = 64;
/// How many modified working files one check inspects, at most.
const MAX_CANDIDATE_FILES: usize = 200;
/// A removed line counts when its trimmed text has at least this many bytes,
/// matching `ownership::reverts::MIN_TEXT`.
const MIN_TEXT: usize = 4;
/// Output size limit for `git diff` and `git log` reads.
const GIT_DIFF_LIMIT: usize = 8 * 1024 * 1024;
/// Time limit for the Git reads of one checkout.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
/// ASCII record separator prefixing each commit header in `git log`.
const COMMIT_MARK: u8 = 0x1e;

/// Checkouts looked at together, at most.
const MAX_WORKERS: usize = 8;

/// What is known about the session that last wrote a flagged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LastWriter {
    Live(String),
    Ended(String),
    UnknownLiveness(String),
    None,
}

impl LastWriter {
    fn description(&self) -> String {
        match self {
            Self::Live(id) => {
                format!(
                    "last written by session {id} (still live), whose recorded edits did not remove those lines"
                )
            }
            Self::Ended(id) => {
                format!("last written by session {id} (ended)")
            }
            Self::UnknownLiveness(id) => {
                format!(
                    "last written by session {id} (liveness unknown: coordinator not reachable)"
                )
            }
            Self::None => "no session is recorded as its last writer".to_owned(),
        }
    }
}

/// One working file that lacks lines `HEAD` gained, with no live session
/// owning their removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StaleCopy {
    pub(super) path: String,
    pub(super) missing_lines: usize,
    pub(super) newest_commit: String,
    pub(super) writer: LastWriter,
    /// The live sessions with work in the file; `None` when nobody can tell.
    pub(super) ask: Option<BTreeSet<String>>,
}

pub(super) fn workspace_findings(
    state_dir: &Path,
    state: &State,
    shown: &[&Workspace],
) -> Vec<(bool, String)> {
    in_parallel(shown, |workspace| {
        let (id, root) = (&workspace.workspace_id, Path::new(&workspace.root));
        let items = match root.is_dir() {
            true => detect(state_dir, root, Some((state, id))),
            false => Vec::new(),
        };
        format_findings(&format!("Workspace {id}"), root, &items)
    })
    .into_iter()
    .flatten()
    .flatten()
    .collect()
}

pub(super) fn unregistered_findings(
    state_dir: &Path,
    state: Option<&State>,
    root: &Path,
) -> Vec<(bool, String)> {
    if !root.is_dir() || state.is_some_and(|state| workspace_for_root(state, root).is_some()) {
        return Vec::new();
    }
    let items = detect(state_dir, root, None);
    format_findings(&format!("Checkout {}", root.display()), root, &items)
}

fn format_findings(label: &str, root: &Path, items: &[StaleCopy]) -> Vec<(bool, String)> {
    let quoted_root = shell_arg(&root.display().to_string());
    items
        .iter()
        .map(|item| {
            let path = shell_arg(&format!(":(top,literal){}", item.path));
            let first = match &item.ask {
                None => "Ask any agent working here first, then run".into(),
                Some(live) if live.is_empty() => "Run".into(),
                Some(live) => {
                    let live: Vec<&str> = live.iter().map(String::as_str).collect();
                    format!("Ask session {} first, then run", live.join(" and session "))
                }
            };
            (
                false,
                format!(
                    "{label}: working copy of {} lacks {} line(s) HEAD gained (commit {}); {}. {first} `git -C {quoted_root} stash push -- {path}`: it saves the leftover edit and restores HEAD. `git -C {quoted_root} restore --source='stash@{{0}}' -- {path}` brings the edit back.",
                    item.path,
                    item.missing_lines,
                    item.newest_commit,
                    item.writer.description(),
                ),
            )
        })
        .collect()
}

fn workspace_for_root<'a>(state: &'a State, root: &Path) -> Option<&'a str> {
    state.workspaces().values().find_map(|workspace| {
        let candidate = Path::new(&workspace.root);
        (candidate == root || same_root(candidate, root)).then_some(workspace.workspace_id.as_str())
    })
}

/// Detect working copies in `root` that lack meaningful lines gained by recent
/// modifying commits on `HEAD`, with no live session owning their removal.
fn detect(state_dir: &Path, root: &Path, workspace: Option<(&State, &str)>) -> Vec<StaleCopy> {
    let deadline = Instant::now() + GIT_TIMEOUT;
    let Ok(identity) = git::identity(root, deadline) else {
        return Vec::new();
    };
    let top = identity.root;
    let Ok(overrides) = git::filter_overrides(&top, deadline) else {
        return Vec::new();
    };
    let candidates = match removed_from_head(&top, &overrides, deadline) {
        Ok(candidates) if !candidates.is_empty() => candidates,
        _ => return Vec::new(),
    };
    let paths: Vec<String> = candidates.keys().cloned().collect();
    let Ok(gained) = head_gained_lines(&top, &overrides, &paths, deadline) else {
        return Vec::new();
    };
    if gained.is_empty() {
        return Vec::new();
    }
    let entries = journal::entries_for(state_dir, &top, &paths);
    let live = workspace.and_then(|(state, id)| {
        let writers = entries.iter().map(|entry| entry.session_id.as_str());
        let adopters = state.adoptions().values().map(|a| a.session_id.as_str());
        let known = state.sessions().values().map(|s| s.session_id.as_str());
        let holders = state.leases().values().map(|l| l.session_id.as_str());
        let asked = writers.chain(adopters).chain(known).chain(holders);
        live_in(state_dir, id, asked, deadline).ok()
    });
    let adoptions = workspace.map(|(state, _)| state.adoptions());
    let mut found = Vec::new();
    for (path, removed_keys) in &candidates {
        let Some(gained_for_path) = gained.get(path) else {
            continue;
        };
        let mut missing: Vec<(&str, &GainedLine)> = removed_keys
            .iter()
            .filter_map(|key| {
                gained_for_path
                    .get(key.as_str())
                    .map(|info| (key.as_str(), info))
            })
            .collect();
        if missing.is_empty() {
            continue;
        }
        if let Some(live_set) = live.as_ref() {
            missing.retain(|(key, info)| {
                !owned_by_live(&entries, path, key, info.commit_ts, live_set, adoptions)
            });
        }
        if missing.is_empty() {
            continue;
        }
        let newest_commit = missing
            .iter()
            .max_by_key(|(_, info)| info.commit_ts)
            .map(|(_, info)| info.commit_short.clone())
            .unwrap_or_default();
        let writer = last_writer(&entries, path, workspace, live.as_ref());
        let ask = workspace
            .zip(live.as_ref())
            .map(|(workspace, live)| live_with_work(&entries, path, workspace, live));
        found.push(StaleCopy {
            path: path.clone(),
            missing_lines: missing.len(),
            newest_commit,
            writer,
            ask,
        });
    }
    found
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GainedLine {
    commit_short: String,
    commit_ts: u64,
}

fn git_with_overrides(
    root: &Path,
    overrides: &[String],
    args: &[&str],
    deadline: Instant,
) -> Result<Vec<u8>, crate::Error> {
    let mut full: Vec<&str> = overrides.iter().map(String::as_str).collect();
    full.extend_from_slice(args);
    Ok(git::output(root, &full, deadline, GIT_DIFF_LIMIT)?)
}

/// Meaningful line keys removed from `HEAD` in the working tree, per path.
fn removed_from_head(
    root: &Path,
    overrides: &[String],
    deadline: Instant,
) -> Result<BTreeMap<String, BTreeSet<String>>, crate::Error> {
    let bytes = git_with_overrides(
        root,
        overrides,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "-U0",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "HEAD",
            "--",
        ],
        deadline,
    )?;
    let files = parse_diff(&bytes).map_err(crate::Error::from)?;
    Ok(meaningful_removed(&files))
}

fn meaningful_removed(files: &[FileDiff]) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for file in files {
        if file.whole || file.created || file.deleted {
            continue;
        }
        let mut keys = BTreeSet::new();
        for hunk in &file.hunks {
            for (key, body) in hunk.removed.iter().zip(body_lines(&hunk.body)) {
                if is_meaningful_line(body) {
                    keys.insert(key.clone());
                }
            }
        }
        if !keys.is_empty() {
            out.insert(file.path.clone(), keys);
            if out.len() >= MAX_CANDIDATE_FILES {
                break;
            }
        }
    }
    out
}

fn is_meaningful_line(body_line: &[u8]) -> bool {
    let text = body_line.get(1..).unwrap_or_default();
    let text = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
    text.trim_ascii().len() >= MIN_TEXT
}

/// Meaningful line keys added to `paths` by recent modifying first-parent
/// commits on `HEAD` (including merge syncs via `-m --first-parent`).
fn head_gained_lines(
    root: &Path,
    overrides: &[String],
    paths: &[String],
    deadline: Instant,
) -> Result<BTreeMap<String, BTreeMap<String, GainedLine>>, crate::Error> {
    let limit = format!("-n{MAX_HEAD_COMMITS}");
    let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    let mut args = vec![
        "log",
        "--first-parent",
        "-m",
        "--no-renames",
        "--diff-filter=M",
        &limit,
        "-p",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "-U0",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--format=%x1e%h:%ct",
        "HEAD",
        "--",
    ];
    args.extend(literal.iter().map(String::as_str));
    let bytes = git_with_overrides(root, overrides, &args, deadline)?;
    Ok(parse_head_gained(&bytes))
}

fn parse_head_gained(bytes: &[u8]) -> BTreeMap<String, BTreeMap<String, GainedLine>> {
    let mut gained: BTreeMap<String, BTreeMap<String, GainedLine>> = BTreeMap::new();
    for section in bytes
        .split(|byte| *byte == COMMIT_MARK)
        .filter(|s| !s.is_empty())
    {
        let Some(nl) = section.iter().position(|byte| *byte == b'\n') else {
            continue;
        };
        let Some(header_bytes) = section.get(..nl) else {
            continue;
        };
        let header = std::str::from_utf8(header_bytes).unwrap_or_default().trim();
        let Some((commit_short, ts_text)) = header.split_once(':') else {
            continue;
        };
        let Ok(commit_ts) = ts_text.parse::<u64>() else {
            continue;
        };
        let rest = section.get(nl + 1..).unwrap_or_default();
        let Some(diff_start) = find_diff_start(rest) else {
            continue;
        };
        let Some(diff_bytes) = rest.get(diff_start..) else {
            continue;
        };
        let Ok(files) = parse_diff(diff_bytes) else {
            continue;
        };
        for file in files {
            if file.whole || file.created || file.deleted {
                continue;
            }
            let by_key = gained.entry(file.path).or_default();
            for hunk in &file.hunks {
                let added_bodies = body_lines(&hunk.body).into_iter().skip(hunk.removed.len());
                for (key, body) in hunk.added.iter().zip(added_bodies) {
                    if is_meaningful_line(body) {
                        by_key.entry(key.clone()).or_insert_with(|| GainedLine {
                            commit_short: commit_short.to_owned(),
                            commit_ts,
                        });
                    }
                }
            }
        }
    }
    gained
}

fn find_diff_start(bytes: &[u8]) -> Option<usize> {
    const PREFIX: &[u8] = b"diff --git ";
    if bytes.starts_with(PREFIX) {
        return Some(0);
    }
    let mut offset = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if line.starts_with(PREFIX) {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

/// Whether `session` is live directly, or its ended work was adopted by a
/// session that is live.
fn session_is_live_or_adopted(
    session_id: &str,
    live: &Live,
    adoptions: Option<&BTreeMap<String, langspan_core::Adoption>>,
) -> bool {
    if live.has(session_id) {
        return true;
    }
    adoptions
        .and_then(|map| map.get(session_id))
        .is_some_and(|adoption| live.has(&adoption.session_id))
}

/// Whether a live session's journaled edit owns the removal of `key`.
fn owned_by_live(
    entries: &[Entry],
    path: &str,
    key: &str,
    commit_ts: u64,
    live: &Live,
    adoptions: Option<&BTreeMap<String, langspan_core::Adoption>>,
) -> bool {
    let commit_ms = commit_ts.saturating_mul(1000);
    entries.iter().any(|entry| {
        if entry.path != path || !session_is_live_or_adopted(&entry.session_id, live, adoptions) {
            return false;
        }
        match &entry.lines {
            Some(lines) => lines.removed.iter().any(|removed| removed == key),
            None => entry.at_ms >= commit_ms,
        }
    })
}

/// The live sessions that wrote `path`, adopted its lines or hold it.
fn live_with_work(
    entries: &[Entry],
    path: &str,
    (state, workspace_id): (&State, &str),
    live: &Live,
) -> BTreeSet<String> {
    let wrote = (entries.iter())
        .filter(|entry| entry.path == path)
        .map(|entry| entry.session_id.as_str());
    let adopted = |id| Some(state.adoptions().get(id)?.session_id.as_str());
    let holds = (state.leases().values())
        .filter(|lease| lease.workspace_id == workspace_id && lease.status == LeaseStatus::Active)
        .filter(|lease| lease.paths.iter().any(|held| held == path))
        .map(|lease| lease.session_id.as_str());
    wrote
        .flat_map(|id| [Some(id), adopted(id)])
        .flatten()
        .chain(holds)
        .filter_map(|id| live.nearest(id))
        .map(str::to_owned)
        .collect()
}

fn last_writer(
    entries: &[Entry],
    path: &str,
    workspace: Option<(&State, &str)>,
    live: Option<&Live>,
) -> LastWriter {
    let from_journal = entries
        .iter()
        .filter(|entry| entry.path == path)
        .max_by(|a, b| {
            a.at_ms
                .cmp(&b.at_ms)
                .then_with(|| a.session_id.cmp(&b.session_id))
        })
        .map(|entry| entry.session_id.clone());
    let session_id = from_journal.or_else(|| {
        let (state, workspace_id) = workspace?;
        state
            .sessions()
            .values()
            .filter(|session| session.workspace_id == workspace_id)
            .filter_map(|session| {
                let activity = state.activity().get(&session.session_id)?;
                let at_ms = activity
                    .touched
                    .iter()
                    .filter(|touched| touched.path == path)
                    .map(|touched| touched.at_ms)
                    .max()?;
                Some((at_ms, session.session_id.clone()))
            })
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    });
    match (session_id, live) {
        (None, _) => LastWriter::None,
        (Some(id), None) => LastWriter::UnknownLiveness(id),
        (Some(id), Some(live_set)) => {
            if live_set.has(&id) {
                LastWriter::Live(id)
            } else {
                LastWriter::Ended(id)
            }
        }
    }
}

fn shell_arg(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b':'))
    {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = items.len().clamp(1, MAX_WORKERS);
    let done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut finished = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(at) else {
                            break finished;
                        };
                        let result =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(item)));
                        if let Ok(result) = result {
                            finished.push((at, result));
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    for (at, result) in done {
        if let Some(slot) = results.get_mut(at) {
            *slot = Some(result);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::line_keys::{Lines, line_key};
    use langspan_core::FileState;

    #[test]
    fn parse_head_gained_reads_modifying_commits_and_skips_short_lines() {
        let log = b"\x1eabc1234:1700000200\n\ndiff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2,0 +3,2 @@\n+fn added_by_head() {}\n+}\n\x1edef5678:1700000100\n\ndiff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,0 +2,1 @@\n+fn added_by_head() {}\n";
        let gained = parse_head_gained(log);
        let a = gained.get("src/a.rs").unwrap();
        assert_eq!(a.len(), 1, "brace-only line should be ignored: {a:?}");
        let info = a.get(&line_key(b"fn added_by_head() {}\n")).unwrap();
        assert_eq!(info.commit_short, "abc1234");
        assert_eq!(info.commit_ts, 1_700_000_200);
    }

    #[test]
    fn owned_by_live_respects_live_removal_and_ignores_ended_or_unrelated_edits() {
        let key = line_key(b"let head_line = 1;\n");
        let other = line_key(b"let unrelated = 2;\n");
        let entry = |session_id: &str, removed: Vec<String>| Entry {
            session_id: session_id.to_owned(),
            path: "src/a.rs".to_owned(),
            at_ms: 2_000_000,
            after: FileState::Missing,
            lines: Some(Lines {
                added: vec![other.clone()],
                removed,
            }),
            partial: false,
            adopted_from: None,
        };
        let live = Live::of([("s-live", true), ("s-ended", false)]);
        let entries = vec![entry("s-live", vec![])];
        assert!(!owned_by_live(
            &entries, "src/a.rs", &key, 1000, &live, None
        ));
        let entries = vec![entry("s-ended", vec![key.clone()])];
        assert!(!owned_by_live(
            &entries, "src/a.rs", &key, 1000, &live, None
        ));
        let entries = vec![entry("s-live", vec![key.clone()])];
        assert!(owned_by_live(&entries, "src/a.rs", &key, 1000, &live, None));
    }

    #[test]
    fn a_worker_that_panics_leaves_no_result_for_its_item_only() {
        let results = in_parallel(&[1, 2, 3], |item| {
            assert_ne!(*item, 2, "planted failure");
            *item * 10
        });
        assert_eq!(results, vec![Some(10), None, Some(30)]);
    }
}
