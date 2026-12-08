//! Working copies that lack lines `HEAD` gained, with no live session owning
//! the edit (issue #899), and `langspan doctor restore`, which saves each
//! leftover edit before restoring `HEAD`.

use crate::{
    cli::ask,
    fs::local::{private_directory, replace_file},
    git,
    git::observer::same_root,
    ownership::{
        attribution::is_live,
        commit_diff::{FileDiff, body_lines, parse_diff},
        journal::{self, Entry},
    },
};
use langspan_core::{Command, LeaseStatus, LivenessStatus, Outcome, State};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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
/// Per-file size limit when saving a leftover copy before restoring `HEAD`.
const MAX_BACKUP_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Time limit for the Git reads of one checkout.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
/// ASCII record separator prefixing each commit header in `git log`.
const COMMIT_MARK: u8 = 0x1e;

static BACKUP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// What is known about the session that last wrote a flagged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LastWriter {
    Live(String),
    Ended(String),
    UnknownLiveness(String),
    None,
}

impl LastWriter {
    fn session_id(&self) -> Option<&str> {
        match self {
            Self::Live(id) | Self::Ended(id) | Self::UnknownLiveness(id) => Some(id.as_str()),
            Self::None => None,
        }
    }

    fn status_name(&self) -> &'static str {
        match self {
            Self::Live(_) => "live",
            Self::Ended(_) => "ended",
            Self::UnknownLiveness(_) => "unknown",
            Self::None => "none",
        }
    }

    fn is_live(&self) -> bool {
        matches!(self, Self::Live(_))
    }

    fn description(&self) -> String {
        match self {
            Self::Live(id) => {
                format!(
                    "last written by session {id} (still live), whose recorded edits did not remove those lines"
                )
            }
            Self::Ended(id) => {
                format!("last written by session {id} (ended), so no live session owns the edit")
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
}

/// Append `doctor` findings for stale working copies across all registered
/// workspaces and (when not already covered by a registered workspace) `root`.
pub(super) fn append_findings(
    state_dir: &Path,
    state: Option<&State>,
    root: Option<&Path>,
    findings: &mut Vec<(bool, String)>,
) {
    let mut checked: Vec<PathBuf> = Vec::new();
    if let Some(state) = state {
        for workspace in state.workspaces().values() {
            let ws_root = Path::new(&workspace.root);
            if !ws_root.is_dir() {
                continue;
            }
            checked.push(ws_root.to_path_buf());
            findings.extend(workspace_findings(
                state_dir,
                state,
                &workspace.workspace_id,
                ws_root,
            ));
        }
    }
    if let Some(root) = root
        && root.is_dir()
        && !checked
            .iter()
            .any(|seen| seen == root || same_root(seen, root))
    {
        findings.extend(checkout_findings(state_dir, state, root));
    }
}

/// `doctor` findings for stale working copies in one registered workspace.
fn workspace_findings(
    state_dir: &Path,
    state: &State,
    workspace_id: &str,
    root: &Path,
) -> Vec<(bool, String)> {
    let items = detect(state_dir, root, Some((state, workspace_id)));
    format_findings(&format!("Workspace {workspace_id}"), root, &items)
}

/// `doctor` findings for stale working copies in a checkout named with
/// `--root` that was not already checked through a registered workspace.
fn checkout_findings(state_dir: &Path, state: Option<&State>, root: &Path) -> Vec<(bool, String)> {
    let matched = state.and_then(|s| workspace_for_root(s, root).map(|id| (s, id)));
    let items = detect(state_dir, root, matched);
    let label = match matched {
        Some((_, id)) => format!("Workspace {id}"),
        None => format!("Checkout {}", root.display()),
    };
    format_findings(&label, root, &items)
}

fn format_findings(label: &str, root: &Path, items: &[StaleCopy]) -> Vec<(bool, String)> {
    let quoted_root = shell_arg(&root.display().to_string());
    items
        .iter()
        .map(|item| {
            let quoted_path = shell_arg(&item.path);
            (
                false,
                format!(
                    "{label}: working copy of {} lacks {} line(s) HEAD gained (commit {}); {}. Run `langspan doctor restore --root {quoted_root} {quoted_path}` to preview saving the leftover edit and restoring HEAD, then pass `--apply`.",
                    item.path,
                    item.missing_lines,
                    item.newest_commit,
                    item.writer.description()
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
pub(super) fn detect(
    state_dir: &Path,
    root: &Path,
    workspace: Option<(&State, &str)>,
) -> Vec<StaleCopy> {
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
    let live = workspace.and_then(|(_, id)| live_sessions(state_dir, id));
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
        found.push(StaleCopy {
            path: path.clone(),
            missing_lines: missing.len(),
            newest_commit,
            writer,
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
                        // `git log` is newest-first, so keep the newest commit that added the line.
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

fn live_sessions(state_dir: &Path, workspace_id: &str) -> Option<BTreeSet<String>> {
    match ask(
        state_dir,
        "read".into(),
        Command::Recap {
            workspace_id: workspace_id.into(),
            tag: None,
            since: None,
        },
    ) {
        Ok(Outcome::Recap { recap }) => Some(
            recap
                .sessions
                .into_iter()
                .filter(|session| {
                    !session.ended && session.liveness != Some(LivenessStatus::Exited)
                })
                .map(|session| session.session_id)
                .collect(),
        ),
        _ => None,
    }
}

/// Whether `session` is live directly, or its ended work was adopted by a
/// session that is live.
fn session_is_live_or_adopted(
    session_id: &str,
    live: &BTreeSet<String>,
    adoptions: Option<&BTreeMap<String, langspan_core::Adoption>>,
) -> bool {
    if is_live(live, session_id) {
        return true;
    }
    adoptions
        .and_then(|map| map.get(session_id))
        .is_some_and(|adoption| is_live(live, &adoption.session_id))
}

/// Whether a live session's journaled edit owns the removal of `key`.
fn owned_by_live(
    entries: &[Entry],
    path: &str,
    key: &str,
    commit_ts: u64,
    live: &BTreeSet<String>,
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

fn last_writer(
    entries: &[Entry],
    path: &str,
    workspace: Option<(&State, &str)>,
    live: Option<&BTreeSet<String>>,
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
            if is_live(live_set, &id) {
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

#[derive(Debug, Serialize)]
struct RestoreItem {
    path: String,
    missing_lines: usize,
    commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_writer: Option<String>,
    writer_status: &'static str,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Debug, Serialize)]
struct RestoreReport {
    applied: bool,
    root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    backup_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<String>,
    files: Vec<RestoreItem>,
}

/// `langspan doctor restore [--root DIR] [--apply] [PATH...]`:
/// preview or safely restore flagged working copies to `HEAD`, saving each
/// leftover edit under `state_dir/backups/` before touching the checkout.
pub(super) fn restore(
    state_dir: &Path,
    root: Option<&Path>,
    paths: &[&str],
    apply: bool,
    json: bool,
) -> Result<u8, crate::Error> {
    let start = match root {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let deadline = Instant::now() + GIT_TIMEOUT;
    let top = git::identity(&start, deadline)?.root;
    let status = match crate::ipc::client::status_from(
        state_dir,
        &["workspaces", "leases", "adoptions", "activity"],
    ) {
        Ok((state, _)) => Some(state),
        Err(error) if apply => {
            return Err(format!("Cannot check current file holds before restore: {error}").into());
        }
        Err(_) => None,
    };
    let workspace = status
        .as_ref()
        .and_then(|s| workspace_for_root(s, &top).map(|id| (s, id)));
    let flagged = detect(state_dir, &top, workspace);
    let requested = normalize_requested_paths(&top, paths)?;
    let explicit = !requested.is_empty();
    let active_leases = active_lease_holders(workspace);

    let mut report = RestoreReport {
        applied: false,
        root: top.display().to_string(),
        backup_dir: None,
        patch: None,
        files: Vec::new(),
    };
    let mut eligible: Vec<StaleCopy> = Vec::new();
    let mut blocked = false;

    if explicit {
        for req in &requested {
            match flagged.iter().find(|item| item.path == *req) {
                None => {
                    report.files.push(RestoreItem {
                        path: req.clone(),
                        missing_lines: 0,
                        commit: String::new(),
                        last_writer: None,
                        writer_status: "none",
                        action: "skipped",
                        saved_to: None,
                        reason: Some("not flagged as lacking lines HEAD gained".to_owned()),
                    });
                }
                Some(item) => {
                    if let Some(reason) = skip_reason(&top, item, &active_leases, true) {
                        blocked = true;
                        report.files.push(skipped_item(item, reason));
                    } else {
                        eligible.push(item.clone());
                    }
                }
            }
        }
    } else {
        for item in &flagged {
            if let Some(reason) = skip_reason(&top, item, &active_leases, false) {
                report.files.push(skipped_item(item, reason));
            } else {
                eligible.push(item.clone());
            }
        }
    }

    if apply && !eligible.is_empty() {
        let overrides = git::filter_overrides(&top, deadline)?;
        let (backup_dir, patch_path, saved) =
            save_leftovers(state_dir, &top, &overrides, &eligible, deadline)?;
        undo_saved_patch(&top, &overrides, &patch_path, deadline)?;
        report.applied = true;
        report.backup_dir = Some(backup_dir.display().to_string());
        report.patch = Some(patch_path.display().to_string());
        for (item, saved_to) in eligible.iter().zip(saved) {
            report.files.push(RestoreItem {
                path: item.path.clone(),
                missing_lines: item.missing_lines,
                commit: item.newest_commit.clone(),
                last_writer: item.writer.session_id().map(str::to_owned),
                writer_status: item.writer.status_name(),
                action: "restored",
                saved_to: Some(saved_to.display().to_string()),
                reason: None,
            });
        }
    } else {
        for item in &eligible {
            report.files.push(RestoreItem {
                path: item.path.clone(),
                missing_lines: item.missing_lines,
                commit: item.newest_commit.clone(),
                last_writer: item.writer.session_id().map(str::to_owned),
                writer_status: item.writer.status_name(),
                action: "would_restore",
                saved_to: None,
                reason: None,
            });
        }
    }

    print_restore(&report, state_dir, json)?;
    Ok(u8::from(blocked))
}

fn active_lease_holders(workspace: Option<(&State, &str)>) -> BTreeMap<String, String> {
    let mut holders = BTreeMap::new();
    let Some((state, workspace_id)) = workspace else {
        return holders;
    };
    for lease in state.leases().values() {
        if lease.workspace_id == workspace_id && lease.status == LeaseStatus::Active {
            for path in &lease.paths {
                holders
                    .entry(path.clone())
                    .or_insert_with(|| lease.session_id.clone());
            }
        }
    }
    holders
}

fn skip_reason(
    root: &Path,
    item: &StaleCopy,
    active_leases: &BTreeMap<String, String>,
    explicit: bool,
) -> Option<String> {
    if let Some(holder) = active_leases.get(&item.path) {
        return Some(format!(
            "session {holder} holds an active admission lease on it"
        ));
    }
    if !explicit && item.writer.is_live() {
        let who = item.writer.session_id().unwrap_or("unknown");
        return Some(format!(
            "last writer session {who} is still live; name the path explicitly to restore it anyway"
        ));
    }
    let full = root.join(&item.path);
    match fs::symlink_metadata(&full) {
        Ok(meta) if meta.file_type().is_file() && meta.len() <= MAX_BACKUP_FILE_BYTES => None,
        Ok(meta) if !meta.file_type().is_file() => {
            Some("working path is a symlink or not a regular file".to_owned())
        }
        Ok(_) => Some(format!(
            "working file exceeds the {} MiB backup limit",
            MAX_BACKUP_FILE_BYTES >> 20
        )),
        Err(error) => Some(format!("working file could not be read: {error}")),
    }
}

fn skipped_item(item: &StaleCopy, reason: String) -> RestoreItem {
    RestoreItem {
        path: item.path.clone(),
        missing_lines: item.missing_lines,
        commit: item.newest_commit.clone(),
        last_writer: item.writer.session_id().map(str::to_owned),
        writer_status: item.writer.status_name(),
        action: "skipped",
        saved_to: None,
        reason: Some(reason),
    }
}

fn normalize_requested_paths(root: &Path, paths: &[&str]) -> Result<Vec<String>, crate::Error> {
    let mut normalized = Vec::new();
    for raw in paths {
        let path = Path::new(raw);
        let rel = if path.is_absolute() {
            path.strip_prefix(root)
                .map_err(|_| format!("path {raw:?} is outside checkout {}", root.display()))?
        } else {
            path
        };
        let mut parts = Vec::new();
        for component in rel.components() {
            match component {
                Component::Normal(part) => {
                    let text = part
                        .to_str()
                        .ok_or_else(|| format!("path {raw:?} is not valid UTF-8"))?;
                    parts.push(text);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!("path {raw:?} escapes checkout {}", root.display()).into());
                }
            }
        }
        if parts.is_empty() {
            return Err(format!("path {raw:?} does not name a file").into());
        }
        let joined = parts.join("/");
        if !normalized.contains(&joined) {
            normalized.push(joined);
        }
    }
    Ok(normalized)
}

fn create_backup_dir(state_dir: &Path) -> Result<PathBuf, crate::Error> {
    let backups_root = state_dir.join("backups");
    private_directory(&backups_root)?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let pid = std::process::id();
    for attempt in 0..1000u64 {
        let seq = BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("doctor-restore-{now_ms}-{pid}-{seq}-{attempt}");
        let candidate = backups_root.join(name);
        if fs::symlink_metadata(&candidate).is_err() {
            private_directory(&candidate)?;
            return Ok(candidate);
        }
    }
    Err("could not allocate a unique backup directory".into())
}

fn save_leftovers(
    state_dir: &Path,
    root: &Path,
    overrides: &[String],
    items: &[StaleCopy],
    deadline: Instant,
) -> Result<(PathBuf, PathBuf, Vec<PathBuf>), crate::Error> {
    let backup_dir = create_backup_dir(state_dir)?;
    let files_dir = backup_dir.join("files");
    private_directory(&files_dir)?;
    let literal: Vec<String> = items
        .iter()
        .map(|item| format!(":(literal){}", item.path))
        .collect();
    let mut diff_args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--binary",
        "HEAD",
        "--",
    ];
    diff_args.extend(literal.iter().map(String::as_str));
    let patch_bytes = git_with_overrides(root, overrides, &diff_args, deadline)?;
    let mut saved_paths = Vec::with_capacity(items.len());
    for item in items {
        let bytes = crate::fs::file_state::read_within(root, &item.path, MAX_BACKUP_FILE_BYTES)
            .flatten()
            .ok_or_else(|| format!("Could not back up {} within the size limit", item.path))?;
        let dst = files_dir.join(&item.path);
        if let Some(parent) = dst.parent() {
            private_directory(parent)?;
        }
        replace_file(&dst, &bytes, true)?;
        let saved_meta = fs::symlink_metadata(&dst)?;
        if saved_meta.len() != bytes.len() as u64 {
            return Err(format!("backup verification failed for {}", item.path).into());
        }
        saved_paths.push(dst);
    }
    let patch_path = backup_dir.join("leftover.patch");
    replace_file(&patch_path, &patch_bytes, true)?;
    Ok((backup_dir, patch_path, saved_paths))
}

/// Undo only the backed-up changes. Git checks the working file's context
/// before writing and leaves the index alone.
fn undo_saved_patch(
    root: &Path,
    overrides: &[String],
    patch: &Path,
    deadline: Instant,
) -> Result<(), crate::Error> {
    let patch = patch.to_str().ok_or("Backup path is not valid UTF-8")?;
    git_with_overrides(
        root,
        overrides,
        &["apply", "--reverse", "--whitespace=nowarn", "--", patch],
        deadline,
    )
    .map_err(|e| format!("Could not restore the working copy. Saved patch: {patch}. {e}"))?;
    Ok(())
}

fn print_restore(report: &RestoreReport, state_dir: &Path, json: bool) -> Result<(), crate::Error> {
    if json {
        println!("{}", serde_json::to_string(report)?);
        return Ok(());
    }
    if report.files.is_empty() {
        println!("No working copies lack lines HEAD gained.");
        return Ok(());
    }
    if report.applied {
        if let Some(dir) = &report.backup_dir {
            println!("Saved leftover edits to {dir}");
        }
        if let Some(patch) = &report.patch {
            println!("Saved diff against HEAD to {patch}");
        }
    } else {
        println!(
            "Dry run (pass --apply to save leftover edits under {} and restore HEAD):",
            state_dir.join("backups").display()
        );
    }
    for file in &report.files {
        match file.action {
            "restored" => println!(
                "restored {} ({} HEAD line(s) restored from commit {}; backup: {})",
                file.path,
                file.missing_lines,
                file.commit,
                file.saved_to.as_deref().unwrap_or("")
            ),
            "would_restore" => println!(
                "would restore {} ({} missing HEAD line(s) from commit {}; writer: {} [{}])",
                file.path,
                file.missing_lines,
                file.commit,
                file.last_writer.as_deref().unwrap_or("none"),
                file.writer_status
            ),
            _ => println!(
                "skipped {}: {}",
                file.path,
                file.reason.as_deref().unwrap_or("not eligible")
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::line_keys::{Lines, line_key};
    use langspan_core::FileState;

    #[test]
    fn a_new_edit_after_backup_survives_restore() {
        let scratch = crate::checks::rewrite::Scratch::new().unwrap();
        let file = scratch
            .file("tracked", b"another session's edit\n")
            .unwrap();
        let root = file.parent().unwrap();
        let deadline = Instant::now() + GIT_TIMEOUT;
        git_with_overrides(root, &[], &["init", "-q"], deadline).unwrap();
        let patch = scratch.file(
            "leftover.patch",
            b"diff --git a/tracked b/tracked\n--- a/tracked\n+++ b/tracked\n@@ -1 +1 @@\n-head\n+leftover\n",
        ).unwrap();
        assert!(undo_saved_patch(root, &[], &patch, deadline).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"another session's edit\n");
        fs::write(&file, b"leftover\n").unwrap();
        undo_saved_patch(root, &[], &patch, deadline).unwrap();
        assert_eq!(fs::read(file).unwrap(), b"head\n");
    }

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
        let live: BTreeSet<String> = ["s-live".to_owned()].into_iter().collect();
        // Live session did NOT remove `key`: not owned.
        let entries = vec![entry("s-live", vec![])];
        assert!(!owned_by_live(
            &entries, "src/a.rs", &key, 1000, &live, None
        ));
        // Ended session removed `key`: not owned by any live session.
        let entries = vec![entry("s-ended", vec![key.clone()])];
        assert!(!owned_by_live(
            &entries, "src/a.rs", &key, 1000, &live, None
        ));
        // Live session explicitly removed `key`: owned.
        let entries = vec![entry("s-live", vec![key.clone()])];
        assert!(owned_by_live(&entries, "src/a.rs", &key, 1000, &live, None));
    }

    #[test]
    fn normalize_requested_paths_rejects_traversal() {
        let root = Path::new("/tmp/repo");
        assert_eq!(
            normalize_requested_paths(root, &["./src/a.rs", "src/a.rs"]).unwrap(),
            vec!["src/a.rs"]
        );
        assert!(normalize_requested_paths(root, &["../outside.rs"]).is_err());
        assert!(normalize_requested_paths(root, &["/etc/passwd"]).is_err());
    }
}
