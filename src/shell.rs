//! Shell commands run by an agent: the files a few literal forms will write,
//! and what a command really changed, found by comparing the workspace before
//! and after it ([ADR 0011](../docs/adr/0011-shell-writes.md)).
//!
//! The parser is pure and conservative: anything outside its small grammar is
//! "unknown", never a guess. The snapshot reads Git and file contents within
//! bounds and a deadline; when a bound is hit it is incomplete, and nothing is
//! inferred from it.

use langspan_core::FileState;
use serde::{Deserialize, Serialize};

mod formatters;
mod git_commands;
mod kept_index;
mod parse;
mod push_text;
pub(crate) mod running;
pub mod sender;
mod snapshot;
pub(crate) mod tidy;
pub(crate) mod written;
pub(crate) use formatters::GOLDEN;
pub use formatters::{Formatting, Reach, formatters};
pub use git_commands::{GitStep, git_steps, moves_checkout};
pub use parse::{MAX_COMMAND_BYTES, MAX_TARGETS, heredoc_write, write_targets};
pub(crate) use push_text::{PushText, push_text};
pub use snapshot::{
    CheckoutLeft, Entry, MAX_SNAPSHOT_BYTES, MAX_SNAPSHOT_FILES, Snapshot, changed, checkout_left,
    snapshot,
};
pub(crate) use snapshot::{differing, keep_a_copy, version, wants_a_copy};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, UNIX_EPOCH},
};

/// The longest a shell call is supported to run: two hours, the longest
/// Claude Code lets a `run_in_background` command run (a foreground call
/// stops at ten minutes). Until then an unfinished run counts as running,
/// so the run records and edit marks it needs are kept; after it, a run
/// whose result never arrived is taken as abandoned, and a run whose result
/// does arrive is credited with nothing (`outlived`).
pub const RUN_LIFETIME_MS: u64 = 2 * 60 * 60 * 1000;
const RECORD_LIMIT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 4096;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub session_id: String,
    /// The physical workspace the command ran in: its canonical root. Only
    /// runs of the same workspace can contest each other's changes, since
    /// changed paths are relative to it.
    pub workspace: PathBuf,
    pub started_ms: u64,
    pub admitted: bool,
    /// The workspace before the command, or why it could not be taken.
    pub before: Result<Snapshot, String>,
    pub finished_ms: Option<u64>,
    /// What the run changed, once finished; `None` when that is unknown.
    pub changed: Option<Vec<String>>,
    /// Once finished: why the change set is unknown, or may lack files.
    #[serde(default)]
    pub unobserved: Option<String>,
    /// Once finished: of `changed`, the paths attributed to no session.
    #[serde(default)]
    pub contested: Vec<String>,
    /// Finished and compared, but the daemon has not yet recorded the
    /// outcome. A redelivered post-tool hook records it then.
    #[serde(default)]
    pub pending: bool,
    /// The files the command names as literal write targets, when its whole
    /// write set parsed. Another session's overlapping run does not contest
    /// a change to one of these unless it names the file too.
    #[serde(default)]
    pub named: Vec<String>,
    /// The whole command parsed, so `named` is every file it can write.
    /// Another session's change to any other file is not this run's.
    #[serde(default)]
    pub writes_only_named: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub process_unseen: bool,
    /// Started in the background (Claude Code's `run_in_background`): it
    /// may still be running after its call returns, so until
    /// `RUN_LIFETIME_MS` after it started it contests other sessions' changes
    /// as a running command does.
    #[serde(default)]
    pub background: bool,
    /// The command runs `langspan` as someone (`message`, `commit --mine`,
    /// `land`): while it runs, that command takes its sender from this
    /// record (issue #64, ADR 0026).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub names_sender: bool,
    /// Host process that launched the pre-tool hook when `names_sender` is
    /// set, so a CLI command in another independent host process in the same
    /// checkout is not attributed to this session (issue #1013).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) caller: Option<langspan_core::ProcessIdentity>,
    /// Sender-taking `langspan` invocations parsed from `command` (issue #1013).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sender_calls: Vec<sender::SenderCall>,
    /// Once finished: of `changed`, the paths another session's hooked edit
    /// tool made what they are now while this run was going. They are that
    /// session's (its own hooks recorded them), not this run's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited_elsewhere: Vec<String>,
    /// Once finished: of `contested`, the paths part of whose change only
    /// reformatted lines, journaled as the sessions' that wrote them
    /// (issues #124 and #141).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reformatted: Vec<String>,
    /// The command line, redacted and capped (`kept_command`), for a later
    /// refusal to name. `None` in a record written before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The command runs a Git operation that changes the checkout
    /// (`moves_checkout`), read from the whole command line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moves_checkout: bool,
    /// Once finished: the checkout such a command left, when the checkout
    /// changed while it ran (issue #139).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<CheckoutLeft>,
    /// When the command started and finished on the daemon's clock
    /// (`crate::time::clock`, time since boot, the same in every process on this
    /// machine), unlike the wall-clock `started_ms` and `finished_ms`. A
    /// checkout report can preserve this window across delayed delivery. The
    /// finish is `None` until the run finishes.
    pub started_clock_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_clock_ms: Option<u64>,
}

impl Record {
    pub(crate) fn finish_now(&mut self) {
        self.finished_ms = Some(now_ms());
        self.finished_clock_ms = Some(crate::time::clock::now_ms());
    }

    /// A run's timing for its checkout run's report, as durations on the
    /// daemon's clock read at `now_clock`: how long it ran and how long ago
    /// it finished. A run not yet finished counts as finishing now, as does
    /// a finish reading later than `now_clock` (taken before a reboot
    /// restarted the clock). A reading from before a reboot that is earlier
    /// than `now_clock` gives a wrong age; the daemon's run is then in a new
    /// generation, so it explains no change from before the reboot.
    pub fn checkout_timing(&self, now_clock: u64) -> (u64, u64) {
        let finished = self.finished_clock_ms.unwrap_or(now_clock);
        (
            finished.saturating_sub(self.started_clock_ms),
            now_clock.saturating_sub(finished),
        )
    }

    /// A source finish usable by a coordinator sharing this boot clock.
    pub(crate) fn checkout_finish_clock(&self, now_clock: u64) -> Option<u64> {
        let started = self.started_clock_ms;
        let finished = self.finished_clock_ms?;
        (started <= finished && finished <= now_clock).then_some(finished)
    }

    /// Of `changed`, the paths this run's session is credited with: neither
    /// contested nor another session's edit.
    pub fn attributed(&self, changed: &[String]) -> Vec<String> {
        changed
            .iter()
            .filter(|path| !self.contested.contains(path) && !self.edited_elsewhere.contains(path))
            .cloned()
            .collect()
    }

    /// Whether the run took `RUN_LIFETIME_MS` or longer, by either clock: the
    /// marks and records it needed may be gone.
    pub fn outlived(&self) -> bool {
        let took = |started: u64, finished: Option<u64>| {
            finished.unwrap_or_default().saturating_sub(started) >= RUN_LIFETIME_MS
        };
        took(self.started_ms, self.finished_ms)
            || took(self.started_clock_ms, self.finished_clock_ms)
    }

    /// The time of day from which a finished edit overlapped this run: its
    /// start, earlier by as much as the clock was set back since.
    fn overlaps_from(&self, now: Clocks) -> u64 {
        let since_boot = now.boot_ms.saturating_sub(self.started_clock_ms);
        let set_back = (self.started_ms + since_boot).saturating_sub(now.day_ms);
        self.started_ms.saturating_sub(set_back)
    }
}

fn open_runs(state_dir: &Path) -> impl Iterator<Item = Record> {
    let now = now_ms();
    listing(state_dir)
        .into_iter()
        .filter(move |(_, done, modified)| !done && now.saturating_sub(*modified) < RUN_LIFETIME_MS)
        .filter_map(|(path, _, _)| read_json::<Record>(&path))
        .filter(|record| record.finished_ms.is_none())
}

pub(crate) fn open_tools(state_dir: &Path) -> BTreeSet<String> {
    let now = now_ms();
    let edits = loose_marks(state_dir)
        .filter_map(|path| read_json::<EditMark>(&path))
        .filter(|mark| {
            mark.finished_ms.is_none() && now.saturating_sub(mark.started_ms) < RUN_LIFETIME_MS
        })
        .map(|mark| mark.session_id);
    open_runs(state_dir)
        .map(|run| run.session_id)
        .chain(edits)
        .collect()
}

/// Open shell records for sender-taking commands running now in `workspace`.
pub(crate) fn sending_records(state_dir: &Path, workspace: &Path) -> Vec<Record> {
    open_runs(state_dir)
        .filter(|record| record.names_sender && record.workspace == workspace)
        .collect()
}

/// Whether an agent's shell command that names `commit` is running now in
/// the physical workspace `workspace`: a commit the Bash pre-tool guard
/// has already decided, which the Git `pre-commit` hook lets through.
pub fn commit_command_running(state_dir: &Path, workspace: &Path) -> bool {
    open_runs(state_dir).any(|record| {
        record.workspace == workspace
            && record
                .command
                .as_deref()
                .is_some_and(|command| command.contains("git") && command.contains("commit"))
    })
}

/// Close the runs of `session_id` whose result never arrived, when the
/// session's reply or the session itself ends: a call the host refused after
/// the pre-tool hook (its permission check) sends no post event, and no call
/// of a session's reply is still running once the reply has ended. Each is
/// finished with its changes unknown, so until it is old it still contests
/// overlapping runs as an unobserved run does, but it no longer counts as
/// running (`sending_records`). Returns how many were closed.
pub fn close_session(state_dir: &Path, session_id: &str, why: &str) -> usize {
    let now = now_ms();
    let mut closed = 0;
    for (path, done, _) in listing(state_dir) {
        if done {
            continue;
        }
        let Some(record) = read_json::<Record>(&path) else {
            continue;
        };
        if record.session_id != session_id || record.finished_ms.is_some() || record.pending {
            continue;
        }
        let Some(operation_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut run = record;
        run.finished_ms = Some(now);
        run.unobserved = Some(format!("the host sent no result for this command; {why}"));
        if finish(state_dir, operation_id, &run).is_ok() {
            closed += 1;
        }
    }
    closed
}

/// The identity of the physical workspace at `root`: its canonical path, or
/// `root` itself when it cannot be resolved.
pub fn workspace_identity(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

pub(crate) fn run_nonce() -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{call}", std::process::id(), now_ms())
}

pub fn now_ms() -> u64 {
    crate::time::clock::UnixMs::now().as_millis()
}

#[derive(Clone, Copy)]
pub(crate) struct Clocks {
    day_ms: u64,
    boot_ms: u64,
}

impl Clocks {
    pub(crate) fn now() -> Self {
        Self {
            day_ms: now_ms(),
            boot_ms: since_boot_ms(),
        }
    }
}

fn records(state_dir: &Path) -> PathBuf {
    state_dir.join("shell")
}

fn record_path(state_dir: &Path, operation_id: &str, done: bool) -> PathBuf {
    records(state_dir).join(format!(
        "{operation_id}.{}",
        if done { "done" } else { "run" }
    ))
}

/// Replace a file about commands in flight. It is not synced: no command
/// outlives a power loss, the only thing that can leave the file torn, and a
/// torn file is read as an incomplete observation (`is_torn`).
fn replace_unsynced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::fs::local::replace_file(path, bytes, false)
}

fn write_record(path: &Path, record: &Record) -> Result<(), String> {
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    replace_unsynced(path, &bytes).map_err(|e| format!("run record: {e}"))
}

/// Whether a record that could not be read is there all the same, written
/// so shortly before a run started that what it told could be of a command
/// going at the same time.
fn is_torn(path: &Path, modified: u64, run: &Record) -> bool {
    modified.saturating_add(RUN_LIFETIME_MS) > run.started_ms
        && !ended_by_a_reboot(modified, run)
        && fs::symlink_metadata(path).is_ok()
}

/// Whether a file was last written before this boot, taken as the earlier of
/// what the clocks say now and said when `run` started: setting the wall clock
/// must not make a file of this boot look older. Not known, it was not.
fn ended_by_a_reboot(modified: u64, run: &Record) -> bool {
    let booted = |wall: u64, since_boot: u64| {
        (since_boot > 0)
            .then(|| wall.checked_sub(since_boot))
            .flatten()
    };
    booted(now_ms(), since_boot_ms())
        .zip(booted(run.started_ms, run.started_clock_ms))
        .is_some_and(|(now, then)| modified < now.min(then))
}

#[cfg(not(test))]
use crate::time::clock::now_ms as since_boot_ms;

#[cfg(test)]
thread_local! {
    static SINCE_BOOT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn since_boot_ms() -> u64 {
    SINCE_BOOT.get().unwrap_or_else(crate::time::clock::now_ms)
}

/// A run record or edit mark, when it is readable, within the bound and
/// well-formed.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = crate::fs::local::read_private(path, RECORD_LIMIT_BYTES).ok()??;
    crate::text::read_or_skip(path, &bytes)
}

fn written_ms(path: &Path) -> Option<u64> {
    let written = fs::symlink_metadata(path).ok()?.modified().ok()?;
    Some(written.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Every record file in the directory, with its kind and modification time,
/// up to `MAX_RECORDS + 1` of them.
fn listing(state_dir: &Path) -> Vec<(PathBuf, bool, u64)> {
    let Ok(entries) = fs::read_dir(records(state_dir)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .take(MAX_RECORDS + 1)
        .filter_map(|entry| {
            let path = entry.path();
            let done = match path.extension()?.to_str()? {
                "done" => true,
                "run" => false,
                _ => return None,
            };
            let modified = written_ms(&path)?;
            Some((path, done, modified))
        })
        .collect()
}

/// Record the start of a run. Old records go first: a finished run no
/// running one overlaps, and anything older than a day.
pub fn start(state_dir: &Path, operation_id: &str, record: &Record) -> Result<(), String> {
    crate::fs::local::private_directory(&records(state_dir))
        .map_err(|e| format!("run records: {e}"))?;
    let now = now_ms();
    let entries = listing(state_dir);
    let earliest_running = entries
        .iter()
        .filter(|(_, done, modified)| !done && now.saturating_sub(*modified) < RUN_LIFETIME_MS)
        .map(|(_, _, modified)| *modified)
        .min()
        .unwrap_or(now);
    let mut kept = 0;
    for (path, done, modified) in entries {
        let background = done
            && now.saturating_sub(modified) < RUN_LIFETIME_MS
            && read_json::<Record>(&path).is_some_and(|record| record.background);
        let expired = now.saturating_sub(modified) > DAY_MS
            || (done
                && !background
                && modified + 2_000 < earliest_running.min(now.saturating_sub(60_000)));
        if expired {
            let _ = fs::remove_file(path);
        } else {
            kept += 1;
        }
    }
    if kept >= MAX_RECORDS {
        return Err("too many shell runs are recorded".into());
    }
    write_record(&record_path(state_dir, operation_id, false), record)
}

/// The record of a run, running or finished.
pub fn load(state_dir: &Path, operation_id: &str) -> Option<Record> {
    read_json::<Record>(&record_path(state_dir, operation_id, true))
        .or_else(|| read_json::<Record>(&record_path(state_dir, operation_id, false)))
}

/// Keep a finished run's outcome, compared but not yet recorded by the
/// daemon, so that a retry records it instead of comparing again. Its
/// snapshot is dropped; the change set it keeps is bounded by the snapshot's.
pub fn computed(state_dir: &Path, operation_id: &str, record: &Record) -> Result<(), String> {
    let mut pending = record.clone();
    pending.before = Err("finished".into());
    pending.pending = true;
    write_record(&record_path(state_dir, operation_id, false), &pending)
}

/// Sync a run's kept outcome, for a synced retry entry that needs it.
pub(crate) fn sync_computed(state_dir: &Path, operation_id: &str) -> Result<(), crate::Error> {
    let path = record_path(state_dir, operation_id, false);
    match crate::fs::local::read_private(&path, RECORD_LIMIT_BYTES)? {
        Some(record) => Ok(crate::fs::local::replace_file(&path, &record, true)?),
        None => Ok(()),
    }
}

/// Mark a run finished and its outcome recorded. Its snapshot is dropped.
pub fn finish(state_dir: &Path, operation_id: &str, record: &Record) -> Result<(), String> {
    let mut done = record.clone();
    done.before = Err("finished".into());
    done.pending = false;
    write_record(&record_path(state_dir, operation_id, true), &done)?;
    let _ = fs::remove_file(record_path(state_dir, operation_id, false));
    Ok(())
}

/// Of `changed`, the paths another session's shell run in the same physical
/// workspace could also have written: one that overlapped this run in time
/// and changed the same path, or whose changes are unknown (still running,
/// or not observed). Runs in other workspaces sharing the state directory
/// never contest: their paths name other files.
pub(crate) fn contested(
    state_dir: &Path,
    operation_id: &str,
    run: &Record,
    changed: &[String],
    running: &mut dyn FnMut(&Record) -> running::Running,
) -> Vec<String> {
    let now = now_ms();
    let mut contested = BTreeSet::new();
    for (path, _, modified) in listing(state_dir) {
        let Some(other_id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if other_id == operation_id {
            continue;
        }
        let Some(other) = read_json::<Record>(&path) else {
            if is_torn(&path, modified, run) {
                contested.extend(changed.iter().cloned());
            }
            continue;
        };
        if other.session_id == run.session_id || other.started_ms > now {
            continue;
        }
        if other.workspace != run.workspace {
            continue;
        }
        let still_running = |started: u64| now.saturating_sub(started) < RUN_LIFETIME_MS;
        let overlapping = match other.finished_ms {
            Some(_) if other.background => still_running(other.started_ms),
            Some(finished) => finished >= run.started_ms,
            None => still_running(other.started_ms),
        };
        if !overlapping {
            continue;
        }
        if other.writes_only_named {
            contested.extend(
                changed
                    .iter()
                    .filter(|path| other.named.contains(path))
                    .cloned(),
            );
            continue;
        }
        let theirs_too = |path: &&String| !run.named.contains(path) || other.named.contains(path);
        let lasts_while_its_process_runs = other.finished_ms.is_none() || other.background;
        if lasts_while_its_process_runs {
            if running::ended_by(state_dir, other_id).is_some_and(|ended| ended < run.started_ms) {
                continue;
            }
            match running(&other) {
                running::Running::Ended => running::note_ended(state_dir, other_id, now),
                running::Running::Launcher => {
                    contested.extend(
                        changed
                            .iter()
                            .filter(|path| other.named.contains(path))
                            .cloned(),
                    );
                    continue;
                }
                running::Running::Writing => {}
            }
        }
        let all_known = !other.background && other.unobserved.is_none();
        match (&other.finished_ms, &other.changed) {
            (Some(_), Some(theirs)) if all_known => contested.extend(
                changed
                    .iter()
                    .filter(|path| theirs.contains(path))
                    .filter(theirs_too)
                    .cloned(),
            ),
            _ => contested.extend(changed.iter().filter(theirs_too).cloned()),
        }
    }
    contested.into_iter().collect()
}

/// The command text a run record and a change note keep, at most, in bytes,
/// after redaction.
pub const NOTE_COMMAND_BYTES: usize = 120;
/// Change notes kept per workspace, and files noted per run, at most.
const MAX_NOTES: usize = 4096;
pub const MAX_NOTED_PER_RUN: usize = 256;
const NOTE_LIMIT_BYTES: u64 = 4096;
const NOTE_LIFETIME_MS: u64 = 7 * DAY_MS;

/// The last shell command known to have changed one file: whose it was,
/// its command line (redacted and capped), and the version it left. A
/// refusal names it only while that version is still the one on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeNote {
    pub session_id: String,
    #[serde(default)]
    pub command: Option<String>,
    pub after: FileState,
    pub at_ms: u64,
}

/// A shell command line as a run record and change note keep it: likely
/// secrets redacted, deceptive characters replaced, at most
/// `NOTE_COMMAND_BYTES` bytes.
pub fn kept_command(command: &str) -> String {
    crate::text::clean(&crate::text::redact::redact(command), NOTE_COMMAND_BYTES)
}

fn notes_dir(state_dir: &Path, root: &Path) -> PathBuf {
    let workspace = workspace_identity(root);
    state_dir.join("shell-changes").join(crate::ids::wire_id(
        "shell-changes",
        &[&workspace.to_string_lossy()],
    ))
}

fn note_path(directory: &Path, path: &str) -> PathBuf {
    directory.join(crate::ids::wire_id("shell-change", &[path]))
}

/// Note that `session_id`'s command changed each of `files` to the version
/// given, replacing any earlier note of the file. At most
/// `MAX_NOTED_PER_RUN` files are noted; the oldest notes beyond
/// `MAX_NOTES`, and any older than a week, are removed.
pub fn note_changes(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    command: Option<&str>,
    files: &[(String, FileState)],
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let directory = notes_dir(state_dir, root);
    crate::fs::local::private_directory(&state_dir.join("shell-changes"))
        .and_then(|()| crate::fs::local::private_directory(&directory))
        .map_err(|e| format!("change notes: {e}"))?;
    let now = now_ms();
    for (path, after) in files.iter().take(MAX_NOTED_PER_RUN) {
        let note = ChangeNote {
            session_id: session_id.to_owned(),
            command: command.map(kept_command),
            after: after.clone(),
            at_ms: now,
        };
        let bytes = serde_json::to_vec(&note).map_err(|e| e.to_string())?;
        replace_unsynced(&note_path(&directory, path), &bytes)
            .map_err(|e| format!("change note: {e}"))?;
    }
    prune_notes(&directory, now);
    Ok(())
}

fn prune_notes(directory: &Path, now: u64) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut notes: Vec<(u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .take(MAX_NOTES * 2)
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            let at = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((at, entry.path()))
        })
        .collect();
    notes.sort();
    let excess = notes.len().saturating_sub(MAX_NOTES);
    for (index, (at, path)) in notes.into_iter().enumerate() {
        if index < excess || now.saturating_sub(at) > NOTE_LIFETIME_MS {
            let _ = fs::remove_file(path);
        }
    }
}

/// The last shell command noted as changing `path` in the workspace at
/// `root`, when it is noted, readable and less than a week old.
pub fn change_note(state_dir: &Path, root: &Path, path: &str) -> Option<ChangeNote> {
    let file = note_path(&notes_dir(state_dir, root), path);
    let bytes = {
        use std::io::Read;
        let file = crate::fs::local::private_file(&file, false).ok()?;
        let mut bytes = Vec::new();
        file.take(NOTE_LIMIT_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= NOTE_LIMIT_BYTES).then_some(bytes)?
    };
    let note: ChangeNote = crate::text::read_or_skip(&file, &bytes)?;
    (now_ms().saturating_sub(note.at_ms) <= NOTE_LIFETIME_MS).then_some(note)
}

/// One file of an edit tool call: its version just before the call and, once
/// it finished, after it. `None` is a version that is not known.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkedFile {
    pub before: Option<FileState>,
    pub after: Option<FileState>,
}

/// An edit tool call (Edit, Write, a patch) admitted in a workspace, kept so
/// that a shell run going at the same time can tell that call's changes from
/// its command's. Written by the call's pre-tool hook and finished by its
/// post-tool hook; a call whose post never arrives is closed with its result
/// unknown when its session's reply or the session ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditMark {
    pub session_id: String,
    pub workspace: PathBuf,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub files: BTreeMap<String, MarkedFile>,
}

fn marks(state_dir: &Path) -> PathBuf {
    records(state_dir).join("edits")
}

const OPEN: &str = "open";
const FOLDER_MS: u64 = 10_000;
const KEPT_MS: u64 = 120_000;

fn open_mark(state_dir: &Path, operation_id: &str) -> PathBuf {
    marks(state_dir)
        .join(OPEN)
        .join(format!("{operation_id}.json"))
}

fn unfinished_places(state_dir: &Path, operation_id: &str) -> [PathBuf; 2] {
    let beside = marks(state_dir).join(format!("{operation_id}.json"));
    [open_mark(state_dir, operation_id), beside]
}

fn finished_places(state_dir: &Path, operation_id: &str) -> impl Iterator<Item = PathBuf> {
    let now = now_ms();
    (0..=KEPT_MS / FOLDER_MS).map(move |n| {
        finished_folder(state_dir, now.saturating_sub(n * FOLDER_MS))
            .join(format!("{operation_id}.json"))
    })
}

pub(crate) fn edit_mark(state_dir: &Path, operation_id: &str) -> Option<EditMark> {
    unfinished_places(state_dir, operation_id)
        .into_iter()
        .chain(finished_places(state_dir, operation_id))
        .find_map(|place| read_json(&place))
}

fn finished_folder(state_dir: &Path, finished_ms: u64) -> PathBuf {
    marks(state_dir).join((finished_ms / FOLDER_MS).to_string())
}

fn write_mark(path: &Path, mark: &EditMark) -> Result<(), String> {
    let folder = path.parent().unwrap_or(path);
    for folder in [folder.parent().unwrap_or(folder), folder] {
        crate::fs::local::private_directory(folder).map_err(|e| format!("edit marks: {e}"))?;
    }
    let bytes = serde_json::to_vec(mark).map_err(|e| e.to_string())?;
    replace_unsynced(path, &bytes).map_err(|e| format!("edit mark: {e}"))
}

fn into_its_folder(state_dir: &Path, path: &Path, finished_ms: u64) -> Result<(), crate::Error> {
    let folder = finished_folder(state_dir, finished_ms);
    let place = folder.join(path.file_name().unwrap_or_default());
    for _ in 0..2 {
        if fs::rename(path, &place).is_ok() {
            return Ok(());
        }
        crate::fs::local::private_directory(&folder)?;
    }
    Ok(fs::rename(path, &place)?)
}

fn entries(directory: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let entries = fs::read_dir(directory).into_iter().flatten();
    entries.filter_map(|entry| Some(entry.ok()?.path()))
}

fn marks_in(directory: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    entries(directory).filter(|path| path.extension().is_some_and(|e| e == "json"))
}

fn loose_marks(state_dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let marks = marks(state_dir);
    marks_in(&marks.join(OPEN)).chain(marks_in(&marks))
}

fn finished_folders(state_dir: &Path) -> impl Iterator<Item = (PathBuf, u64)> + use<> {
    entries(&marks(state_dir)).filter_map(|path| {
        let number: u64 = path.file_name()?.to_str()?.parse().ok()?;
        Some((path, number.saturating_add(1).saturating_mul(FOLDER_MS)))
    })
}

fn starting_now(session_id: &str, root: &Path) -> EditMark {
    EditMark {
        session_id: session_id.into(),
        workspace: workspace_identity(root),
        started_ms: now_ms(),
        finished_ms: None,
        files: BTreeMap::new(),
    }
}

/// Before an edit tool call runs, once it is not refused: keep the versions
/// its files had.
pub fn edit_started(
    state_dir: &Path,
    operation_id: &str,
    session_id: &str,
    root: &Path,
    before: BTreeMap<String, Option<FileState>>,
) -> Result<(), String> {
    let versions = |before| MarkedFile {
        before,
        after: None,
    };
    let mut mark = starting_now(session_id, root);
    mark.files = before
        .into_iter()
        .map(|(path, before)| (path, versions(before)))
        .collect();
    write_mark(&open_mark(state_dir, operation_id), &mark)
}

/// After an edit tool call: its files as they are now. A call whose start was
/// not kept is marked as starting now from versions that are not known.
pub fn edit_finished(
    state_dir: &Path,
    operation_id: &str,
    session_id: &str,
    root: &Path,
    after: BTreeMap<String, Option<FileState>>,
) -> Result<(), String> {
    let [open, beside] = unfinished_places(state_dir, operation_id);
    let path = if beside.exists() { beside } else { open };
    let mut mark = read_json::<EditMark>(&path)
        .filter(|mark| mark.session_id == session_id)
        .unwrap_or_else(|| starting_now(session_id, root));
    let now = now_ms();
    if finished_places(state_dir, operation_id).any(|place| place.exists()) {
        return Ok(());
    }
    let moved = |finished| match into_its_folder(state_dir, &path, finished) {
        Err(error) if path.exists() => Err(format!("edit mark: {error}")),
        _ => Ok(()),
    };
    if let Some(finished) = mark.finished_ms {
        return moved(finished);
    }
    mark.finished_ms = Some(now);
    for (file, state) in after {
        mark.files.entry(file).or_default().after = state;
    }
    write_mark(&path, &mark)?;
    moved(now)
}

/// Close `session_id`'s edit calls whose result never arrived: finished now,
/// with what they left unknown. Returns how many were closed.
pub fn close_edits(state_dir: &Path, session_id: &str) -> usize {
    let now = now_ms();
    let mut closed = 0;
    for path in loose_marks(state_dir) {
        let Some(mut mark) = read_json::<EditMark>(&path) else {
            continue;
        };
        if mark.session_id != session_id {
            continue;
        }
        let was_open = mark.finished_ms.is_none();
        let finished = *mark.finished_ms.get_or_insert(now);
        if was_open && write_mark(&path, &mark).is_err() {
            continue;
        }
        closed += usize::from(was_open);
        let _ = into_its_folder(state_dir, &path, finished);
    }
    closed
}

/// The edit marks a shell run is compared with, and whether they can be
/// missing an edit that overlapped it.
#[derive(Debug, Default)]
pub struct OverlappingEdits {
    pub marks: Vec<EditMark>,
    /// A mark was torn, or there was no time to read them all: a changed file
    /// no mark names may still be another session's, so none of the run's
    /// changes can be vouched for.
    pub incomplete: bool,
}

/// Every kept edit mark of another session than `run`'s, in its workspace,
/// that overlapped it in time: finished after it started, or still going
/// and not abandoned. The open ones are read first, so a mark that moves to
/// its folder meanwhile is seen at least once; the finished one counts.
pub fn overlapping_edits(state_dir: &Path, run: &Record, deadline: Instant) -> OverlappingEdits {
    let by = deadline - deadline.saturating_duration_since(Instant::now()) / 2;
    let now = Clocks::now();
    let from = run.overlaps_from(now);
    let mut marks = BTreeMap::new();
    let mut incomplete = false;
    let finished = std::iter::once_with(|| finished_folders(state_dir))
        .flatten()
        .filter(|(_, ended_ms)| *ended_ms > from)
        .flat_map(|(folder, _)| marks_in(&folder));
    for path in loose_marks(state_dir).chain(finished) {
        if Instant::now() >= by {
            incomplete = true;
            break;
        }
        if let Some(mark) = read_json::<EditMark>(&path) {
            marks.insert(path.file_name().map(ToOwned::to_owned), mark);
        } else {
            incomplete |= written_ms(&path).is_some_and(|at| is_torn(&path, at, run));
        }
    }
    let overlapped = |mark: &EditMark| match mark.finished_ms {
        Some(finished) => finished >= from,
        None => now.day_ms.saturating_sub(mark.started_ms) < RUN_LIFETIME_MS,
    };
    let marks = marks
        .into_values()
        .filter(|mark| mark.session_id != run.session_id && mark.workspace == run.workspace)
        .filter(overlapped)
        .collect();
    OverlappingEdits { marks, incomplete }
}

/// Of `changed`, the paths other sessions' edit calls (`marks`) touched while
/// the run was going: `(theirs, unknown)`.
///
/// A path is theirs when its edits, in the order they started, form one
/// chain of known versions from the file before the run (`before`) to the
/// file now (`current`): no other change came between them, so the command
/// did not change it. Otherwise both the command and an edit may have
/// changed it, or an edit is still going and the order cannot be known: it
/// is unknown, and the run's session is not credited with it.
pub fn classify_edits(
    marks: &[EditMark],
    changed: &[String],
    before: impl Fn(&str) -> Option<FileState>,
    current: impl Fn(&str) -> Option<FileState>,
) -> (Vec<String>, Vec<String>) {
    let mut theirs = Vec::new();
    let mut unknown = Vec::new();
    for path in changed {
        let mut edits: Vec<(&EditMark, &MarkedFile)> = marks
            .iter()
            .filter_map(|mark| mark.files.get(path).map(|file| (mark, file)))
            .collect();
        if edits.is_empty() {
            continue;
        }
        edits.sort_by_key(|(mark, _)| mark.started_ms);
        let chain = || -> Option<()> {
            let mut version = before(path)?;
            for (mark, file) in &edits {
                mark.finished_ms?;
                if file.before.as_ref()? != &version {
                    return None;
                }
                version = file.after.clone()?;
            }
            (current(path)? == version).then_some(())
        };
        if chain().is_some() {
            theirs.push(path.clone());
        } else {
            unknown.push(path.clone());
        }
    }
    (theirs, unknown)
}

#[cfg(test)]
mod parser {
    use super::*;

    fn targets(command: &str) -> Vec<String> {
        write_targets(command).unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    fn unknown(command: &str) {
        assert!(
            write_targets(command).is_err(),
            "{command} should be unknown, got {:?}",
            write_targets(command)
        );
    }

    #[test]
    fn each_supported_form_names_its_targets() {
        assert_eq!(targets("printf x > b.txt"), ["b.txt"]);
        assert_eq!(targets("echo hi >> log.txt"), ["log.txt"]);
        assert_eq!(targets("echo hi>b.txt"), ["b.txt"]);
        assert_eq!(targets("> empty.txt"), ["empty.txt"]);
        assert_eq!(
            targets("cat a.txt | tee -a b.txt c.txt"),
            ["b.txt", "c.txt"]
        );
        assert_eq!(targets("sed -i 's/a/b/' a.txt"), ["a.txt"]);
        assert_eq!(targets("sed -i '' 's/a/b/' a.txt"), ["a.txt"]);
        assert_eq!(
            targets("sed -i.bak -e 's/a/b/g' a.txt"),
            ["a.txt", "a.txt.bak"]
        );
        assert_eq!(targets("sed -n -i '1,3d;$p' a.txt"), ["a.txt"]);
        assert_eq!(targets("mv old.rs new.rs"), ["new.rs", "old.rs"]);
        assert_eq!(targets("cp -f a.txt b.txt"), ["b.txt"]);
        assert_eq!(targets("rm -f a.txt b.txt"), ["a.txt", "b.txt"]);
        assert_eq!(targets("touch -c a.txt"), ["a.txt"]);
        assert_eq!(targets("truncate -s 0 a.txt"), ["a.txt"]);
        assert_eq!(targets("truncate --size=10 a.txt"), ["a.txt"]);
        assert!(targets("true; echo done").is_empty());
    }

    #[test]
    fn chains_of_supported_forms_and_read_only_commands_are_a_union() {
        assert_eq!(
            targets("echo a > x.txt && sed -i s/a/b/ y.txt; cat x.txt | tee z.txt"),
            ["x.txt", "y.txt", "z.txt"]
        );
        assert!(targets("echo hello").is_empty());
        assert!(targets("cat a.txt | sed s/a/b/").is_empty());
        assert_eq!(targets("sed -i s/a/b/ a.txt 2>/dev/null"), ["a.txt"]);
        assert_eq!(targets("echo x > out.txt 2>&1"), ["out.txt"]);
    }

    #[test]
    fn quoting_is_literal_and_dot_segments_are_removed() {
        assert_eq!(targets("echo x > 'my file.txt'"), ["my file.txt"]);
        assert_eq!(targets(r#"echo "a;b" > "c d.txt""#), ["c d.txt"]);
        assert_eq!(targets("echo x > ./src/./a.txt"), ["src/a.txt"]);
        assert_eq!(targets("echo x > /tmp/abs.txt"), ["/tmp/abs.txt"]);
        assert_eq!(targets("echo '2'> f.txt"), ["f.txt"]);
        assert_eq!(targets("sed -i 's/a*$/b/' a.txt"), ["a.txt"]);
    }

    #[test]
    fn every_disqualifier_gives_no_decision() {
        for command in [
            "echo $HOME > a.txt",
            "echo x > $OUT",
            "echo x > \"$OUT\"",
            "echo $(date) > a.txt",
            "echo `date` > a.txt",
            "rm *.txt",
            "rm a?.txt",
            "rm a[12].txt",
            "touch {a,b}.txt",
            "echo x > ~/a.txt",
            "cd src && echo x > a.txt",
            "(echo x > a.txt)",
            "eval 'echo x > a.txt'",
            "ls | xargs rm",
            "for f in *.txt; do sed -i s/a/b/ $f; done",
            "echo x > a.txt &",
            "false || echo x > a.txt",
            "echo x |& tee a.txt",
            "echo x &> a.txt",
            "cat < a.txt > b.txt",
            "cat <<EOF > a.txt\nit's $HOME\nEOF",
            "echo x > a.txt\necho y > b.txt",
            "echo x > ../outside.txt",
            "echo x > a\\ b.txt",
            "echo 'unterminated > a.txt",
            "FOO=1 echo x > a.txt",
            "echo x >",
            "echo x 3> a.txt",
            "echo x >| a.txt",
            "python3 fix.py",
            "./x.sh",
            "npm run format",
            "cargo fmt",
            "rm -rf build",
            "cp -r a b",
            "mv a b c/",
            "rm",
            "sed -i 's/a/b/w other.txt' a.txt",
            "sed -i 's/a/b/e' a.txt",
            "sed -i 'w other.txt' a.txt",
            "sed -i -f script.sed a.txt",
            "sed -i 's/a/b/'",
            "sed -i.x/y s/a/b/ a.txt",
            "truncate a.txt",
            "touch -t 202601010000 a.txt",
            "echo x > a.txt # comment",
            "! echo x > a.txt",
            ";",
            "",
        ] {
            unknown(command);
        }
    }

    #[test]
    fn a_command_that_only_reads_the_working_tree_writes_nothing() {
        for command in [
            "cd /work/aegis && langspan land 1a2b3c 4d5e6f 2>&1 | tail -20",
            "langspan status; sleep 30; grep -rn todo src | wc -l",
            "ls -la src > /dev/null",
        ] {
            assert_eq!(targets(command), Vec::<String>::new(), "{command}");
        }
        for command in [
            "git status --short",
            "git checkout main",
            "langspan commit --mine -m x",
            "langspan",
            "cd src && grep x a.rs > hits.txt",
        ] {
            unknown(command);
        }
        assert_eq!(targets("grep x a.rs > hits.txt; cd src"), ["hits.txt"]);
    }

    #[test]
    fn a_heredoc_body_is_never_read_as_shell() {
        assert_eq!(targets("cat <<'EOF' > a.txt\ndon't\nEOF"), ["a.txt"]);
        assert_eq!(targets("cat > a.txt <<'EOF'\nx; rm x\n> y\nEOF"), ["a.txt"]);
        assert_eq!(
            write_targets("cat <<'EOF' > a.txt; rm x\nbody\nEOF"),
            Err("input redirection, a heredoc or process substitution")
        );
    }

    /// Issue #24 (ADR 0011): `cat`, one literal `>` target and one heredoc
    /// write that target, before the command runs.
    #[test]
    fn a_cat_heredoc_names_its_target_and_each_disqualifier_gives_no_decision() {
        for command in [
            "cat > notes.md <<'EOF'\n# Notes\n- old content\nEOF",
            "cat <<'EOF' > notes.md\n$HOME `date` \\\nEOF\n",
            "cat > ./notes.md <<\"EOF\"\nx\nEOF",
            "cat > notes.md <<EOF\nplain text\nEOF",
            "cat <<EOF > notes.md\nEOF",
        ] {
            assert_eq!(targets(command), ["notes.md"], "{command}");
        }
        for command in [
            "cat > a.txt <<EOF\n$HOME\nEOF",
            "cat > a.txt <<EOF\n`rm x`\nEOF",
            "cat > a.txt <<EOF\nx\\\nEOF\nEOF",
            "cat > a.txt <<'EOF' <<'TWO'\nx\nEOF\ny\nTWO",
            "cat > a.txt <<'EOF'\nx\nEOF\npython3 fix.py",
            "cat > a.txt <<'EOF'\nx\nEOF\ncat a.txt\nrm b.txt",
            "cat > a.txt <<'EOF'\nx\n EOF",
            "cat > a.txt <<'EOF'\nx",
            "cat >> a.txt <<'EOF'\nx\nEOF",
            "cat > a.txt <<-'EOF'\nx\nEOF",
            "cat > a.txt <<-EOF\nx\nEOF",
            "cat > a.txt <<EOF>b.txt\nx\nEOF",
            "tee a.txt <<'EOF'\nx\nEOF",
            "cat > ../a.txt <<'EOF'\nx\nEOF",
        ] {
            unknown(command);
        }
        assert_eq!(
            targets("cat > notes.md <<'EOF'\nx\nEOF\ncat notes.md"),
            ["notes.md"]
        );
        assert_eq!(
            targets("cat > a.txt <<'EOF'\nx\nEOF\nrm b.txt"),
            ["a.txt", "b.txt"]
        );
        assert_eq!(heredoc_write("cat > a.txt <<EOF\nx\nEOF"), None);
        assert_eq!(
            heredoc_write("cat > a.txt <<'EOF'\nx\nEOF\ncat a.txt"),
            None
        );
    }

    /// Issue #24: a variable given a literal value earlier in the same
    /// command line, on every path to its use, is read as that value.
    #[test]
    fn a_variable_assigned_a_literal_path_earlier_names_that_path() {
        for command in [
            "F=a.txt; sed -i s/a/b/ \"$F\"",
            "F=a.txt && sed -i s/a/b/ $F",
            "F='a.txt'; echo x > \"${F}\"",
            "F=b.txt; F=a.txt; touch ${F}",
            "D=x F=a.txt; tee $F",
        ] {
            assert_eq!(targets(command), ["a.txt"], "{command}");
        }
        assert_eq!(
            targets("A=a.txt; B=b.txt; mv $A \"$B\""),
            ["a.txt", "b.txt"]
        );
        assert_eq!(targets("echo k=v > k=v.txt"), ["k=v.txt"]);
        assert_eq!(
            targets("touch b.txt | cat && echo; F=a.txt; touch $F"),
            ["a.txt", "b.txt"]
        );
        for command in [
            "sed -i s/a/b/ \"$F\"",
            "G=a.txt; touch $F",
            "F=a.txt touch $F",
            "touch b.txt && F=a.txt; touch $F",
            "F=a.txt | touch $F",
            "true | F=b.txt; F=a.txt; touch $F",
            "F='a b.txt'; touch $F",
            "F='*.txt'; touch \"$F\"",
            "F=; touch \"$F\"",
            "F=a.txt; touch \"$F\".bak",
            "F=a.txt; touch dir/$F",
            "F=a.txt; touch $F.bak",
            "F=a.txt; touch \"$F x\"",
            "F=a.txt; touch $1",
            "F=a.txt; G=$F; touch $G",
            "F=a.txt; touch ${F:-b.txt}",
            "F=../a.txt; touch $F",
            "1F=a.txt; touch $F",
        ] {
            unknown(command);
        }
        unknown("F=a.txt; cat > $F <<'EOF'\nx\nEOF");
    }

    /// Issue #24: `for NAME in WORDS; do BODY; done` over literal words is
    /// each pass's literal form; any doubt is unknown.
    #[test]
    fn a_for_loop_over_literal_words_names_each_passs_targets() {
        assert_eq!(
            targets("for f in a.txt b.txt; do sed -i s/a/b/ \"$f\"; done"),
            ["a.txt", "b.txt"]
        );
        assert_eq!(
            targets("for f in a.txt; do echo x > $f; touch c.txt; done"),
            ["a.txt", "c.txt"]
        );
        for command in [
            "for f in *.txt; do touch $f; done",
            "for f in a.txt $X; do touch $f; done",
            "for f in $(ls); do touch $f; done",
            "for f in 'a b'; do touch $f; done",
            "for f in ; do touch $f; done",
            "for f in a.txt; do touch $f",
            "for f in a.txt; do touch $f; done; rm x",
            "for f in a.txt; do for g in b.txt; do touch $g; done; done",
            "for IFS in a.txt; do touch $IFS; done",
            "for f in a.txt; do python3 fix.py; done",
            "for f in a.txt; do touch $g; done",
            "for f in a.txt\ndo touch $f\ndone",
        ] {
            unknown(command);
        }
        let many = (0..65)
            .map(|n| format!("f{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        unknown(&format!("for f in {many}; do touch $f; done"));
    }

    #[test]
    fn a_quoted_heredoc_names_its_target_and_its_body() {
        let body = Some(("app/x.py".to_owned(), "a = 1\nb = '$HOME'\n".to_owned()));
        for command in [
            "cat > app/x.py <<'EOF'\na = 1\nb = '$HOME'\nEOF",
            "cat > ./app/x.py <<'EOF'\na = 1\nb = '$HOME'\nEOF\n",
            "cat <<\"EOF\" > app/x.py\na = 1\nb = '$HOME'\nEOF",
            "cat >app/x.py << 'EOF'\na = 1\nb = '$HOME'\nEOF",
        ] {
            assert_eq!(heredoc_write(command), body, "{command}");
        }
        assert_eq!(
            heredoc_write("cat > a.txt <<'END_1'\nEOF\nEND_1"),
            Some(("a.txt".into(), "EOF\n".into()))
        );
        assert_eq!(
            heredoc_write("cat > a.txt <<'EOF'\nEOF"),
            Some(("a.txt".into(), String::new()))
        );
        for command in [
            "cat > a.txt <<EOF\nx\nEOF",
            "cat >> a.txt <<'EOF'\nx\nEOF",
            "cat > a.txt <<-'EOF'\nx\nEOF",
            "cat > a.txt <<<'x'\n",
            "cat > a.txt <<'EOF'\nx\nEOF\nrm b.txt",
            "cat > a.txt <<'EOF'\nx\n EOF",
            "cat > a.txt <<'EOF' <<'TWO'\nx\nEOF\ny\nTWO",
            "cat > a.txt <<'EOF'; rm b.txt\nx\nEOF",
            "cat > a.txt > b.txt <<'EOF'\nx\nEOF",
            "cat 2> a.txt <<'EOF'\nx\nEOF",
            "tee a.txt <<'EOF'\nx\nEOF",
            "cat > /dev/null <<'EOF'\nx\nEOF",
            "cat > ../a.txt <<'EOF'\nx\nEOF",
            "cat > a.txt <<'E F'\nx\nE F",
            "cat > a.txt <<'EOF'x\nx\nEOFx",
            "cat > a.txt <<'EOF'\nx",
            "cat > a.txt",
        ] {
            assert_eq!(heredoc_write(command), None, "{command}");
        }
    }

    #[test]
    fn very_long_input_is_bounded_and_never_panics() {
        unknown(&format!("echo {} > a.txt", "x".repeat(MAX_COMMAND_BYTES)));
        let many: String = (0..65).map(|n| format!("touch f{n}.txt; ")).collect();
        assert!(many.len() < MAX_COMMAND_BYTES);
        unknown(&many);
        for probe in ["'", "\"", ">", ">>", "2>&", "&", "|", "sed", "sed -i", "s/"] {
            let _ = write_targets(probe);
            let _ = write_targets(&probe.repeat(3000));
        }
        let _ = write_targets("é\u{2028}> \u{0}");
    }
}

#[cfg(all(test, unix))]
mod change_notes {
    use super::*;

    fn present(digest: &str) -> FileState {
        FileState::Present {
            digest: digest.repeat(64),
            kind: langspan_core::FileKind::Regular,
        }
    }

    fn temporary() -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "ls-change-notes-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    /// A note is kept per workspace and file, the latest replaces the
    /// last, its command is redacted and capped, and a week-old note is
    /// neither read nor kept.
    #[test]
    fn a_note_is_the_latest_per_file_and_workspace_redacted_and_expires() {
        let base = temporary();
        let (state, one, two) = (base.join("state"), base.join("one"), base.join("two"));
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let long = format!(
            "TOKEN={}0123456789abcdefghijABCDEFGHIJ012345 {}",
            "ghp_",
            "y".repeat(300)
        );
        note_changes(
            &state,
            &one,
            "s.a",
            Some("first"),
            &[("f".into(), present("a"))],
        )
        .unwrap();
        note_changes(
            &state,
            &one,
            "s.b",
            Some(&long),
            &[("f".into(), present("b"))],
        )
        .unwrap();
        let note = change_note(&state, &one, "f").unwrap();
        assert_eq!(
            (note.session_id.as_str(), &note.after),
            ("s.b", &present("b"))
        );
        let command = note.command.unwrap();
        assert!(command.starts_with("TOKEN=[redacted] y"), "{command}");
        assert!(command.len() <= NOTE_COMMAND_BYTES && command.ends_with('…'));
        assert!(
            change_note(&state, &two, "f").is_none(),
            "another workspace"
        );
        assert!(change_note(&state, &one, "g").is_none(), "another file");

        let directory = notes_dir(&state, &one);
        let path = note_path(&directory, "f");
        let old = ChangeNote {
            at_ms: now_ms() - NOTE_LIFETIME_MS - 1,
            ..change_note(&state, &one, "f").unwrap()
        };
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(change_note(&state, &one, "f").is_none());
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(
                std::time::SystemTime::now()
                    - std::time::Duration::from_millis(NOTE_LIFETIME_MS + 60_000),
            )
            .unwrap();
        note_changes(&state, &one, "s.a", None, &[("g".into(), present("c"))]).unwrap();
        assert!(!path.exists());
        assert_eq!(change_note(&state, &one, "g").unwrap().command, None);
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod diff {
    use super::*;

    fn present(digest: &str) -> FileState {
        FileState::Present {
            digest: digest.into(),
            kind: langspan_core::FileKind::Regular,
        }
    }

    fn snap(files: &[(&str, &str, FileState)]) -> Snapshot {
        Snapshot {
            head: Some("h".into()),
            branch: None,
            files: files
                .iter()
                .map(|(path, code, state)| {
                    (
                        (*path).to_owned(),
                        Entry {
                            codes: vec![(*code).into()],
                            state: state.clone(),
                        },
                    )
                })
                .collect(),
            warned: false,
            in_progress: false,
        }
    }

    #[test]
    fn content_decides_and_a_file_git_now_lists_differs_from_head() {
        let before = snap(&[
            ("dirty.txt", " M", present("1")),
            ("same.txt", " M", present("2")),
            ("staged.txt", " M", present("5")),
        ]);
        let after = snap(&[
            ("dirty.txt", " M", present("3")),
            ("same.txt", " M", present("2")),
            ("staged.txt", "M ", present("5")),
            ("gone.txt", " D", FileState::Missing),
            ("edited.txt", " M", present("6")),
            ("new.txt", "??", present("4")),
            ("added.txt", "A ", present("7")),
        ]);
        let disk = |_: &str| None;
        assert_eq!(
            changed(&before, &after, disk, |_| BTreeMap::new())
                .unwrap()
                .0,
            [
                "added.txt",
                "dirty.txt",
                "edited.txt",
                "gone.txt",
                "new.txt"
            ]
        );
        assert!(
            changed(&before, &before, disk, |_| BTreeMap::new())
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[test]
    fn a_file_no_longer_listed_is_compared_with_its_content_on_disk() {
        let before = snap(&[
            ("reverted.txt", " M", present("1")),
            ("new.txt", "??", present("2")),
        ]);
        let after = snap(&[]);
        let disk = |path: &str| {
            Some(if path == "new.txt" {
                present("2")
            } else {
                present("head")
            })
        };
        assert_eq!(
            changed(&before, &after, disk, |_| BTreeMap::new())
                .unwrap()
                .0,
            ["reverted.txt"]
        );
        assert!(
            changed(&before, &after, |_| None, |_| BTreeMap::new()).is_err(),
            "unreadable now: unknown"
        );
    }

    fn edit(
        started_ms: u64,
        finished: Option<u64>,
        files: &[(&str, Option<&str>, Option<&str>)],
    ) -> EditMark {
        EditMark {
            session_id: "peer".into(),
            workspace: PathBuf::from("/w"),
            started_ms,
            finished_ms: finished,
            files: files
                .iter()
                .map(|(path, before, after)| {
                    (
                        (*path).to_owned(),
                        MarkedFile {
                            before: before.map(present),
                            after: after.map(present),
                        },
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn an_edit_that_alone_explains_a_change_is_the_editors_and_anything_else_is_unknown() {
        let marks = [
            edit(1, Some(2), &[("theirs.txt", Some("0"), Some("1"))]),
            edit(1, Some(2), &[("chain.txt", Some("0"), Some("1"))]),
            edit(3, Some(4), &[("chain.txt", Some("1"), Some("2"))]),
            edit(1, Some(2), &[("after.txt", Some("0"), Some("1"))]),
            edit(1, Some(2), &[("before.txt", Some("5"), Some("1"))]),
            edit(1, None, &[("going.txt", Some("0"), None)]),
            edit(1, Some(2), &[("closed.txt", Some("0"), None)]),
            edit(1, Some(2), &[("unkept.txt", None, Some("1"))]),
        ];
        let changed: Vec<String> = [
            "after.txt",
            "before.txt",
            "chain.txt",
            "closed.txt",
            "going.txt",
            "mine.txt",
            "theirs.txt",
            "unkept.txt",
        ]
        .map(String::from)
        .into();
        let now = |path: &str| {
            Some(present(match path {
                "chain.txt" => "2",
                "after.txt" => "9",
                _ => "1",
            }))
        };
        let (theirs, unknown) = classify_edits(&marks, &changed, |_| Some(present("0")), now);
        assert_eq!(theirs, ["chain.txt", "theirs.txt"]);
        assert_eq!(
            unknown,
            [
                "after.txt",
                "before.txt",
                "closed.txt",
                "going.txt",
                "unkept.txt"
            ]
        );
        let (theirs, unknown) = classify_edits(&marks[..1], &changed, |_| None, now);
        assert!(theirs.is_empty());
        assert_eq!(unknown, ["theirs.txt"]);
        assert_eq!(
            classify_edits(&[], &changed, |_| None, now),
            (vec![], vec![])
        );
    }

    #[test]
    fn after_a_moved_head_or_index_the_content_committed_before_decides() {
        let before = snap(&[]);
        let mut moved = snap(&[("new.txt", " M", present("1"))]);
        moved.head = Some("other".into());
        let mut kept = snap(&[("new.txt", "D ", present("1"))]);
        for entry in kept.files.values_mut() {
            entry.codes.push("??".into());
        }
        let both = snap(&[("new.txt", "MM", present("1"))]);
        for after in [&moved, &kept, &both] {
            let with = |same: Option<bool>| {
                changed(
                    &before,
                    after,
                    |_| None,
                    |_| {
                        same.map(|same| ("new.txt".to_owned(), same))
                            .into_iter()
                            .collect()
                    },
                )
            };
            let new = || vec!["new.txt".to_owned()];
            assert_eq!(with(None).unwrap(), (new(), new()), "not read: unknown");
            assert_eq!(with(Some(true)).unwrap(), (vec![], vec![]));
            assert_eq!(with(Some(false)).unwrap(), (new(), vec![]));
        }
        moved.files.clear();
        assert_eq!(
            changed(&before, &moved, |_| None, |_| BTreeMap::new()),
            Ok((vec![], vec![]))
        );
    }

    fn overlapping(state: &Path, run: &Record) -> OverlappingEdits {
        let by = Instant::now() + std::time::Duration::from_secs(60);
        overlapping_edits(state, run, by)
    }

    /// What a power loss can leave of files that are not synced: nothing,
    /// zeros, or a part. None of it reads as "no other command ran".
    fn torn_files_are_incomplete(state: &Path, run: &Record) {
        let changed = ["a.txt".to_owned()];
        let contested = |run: &Record| {
            contested(state, "own", run, &changed, &mut |_| {
                running::Running::Writing
            })
        };
        let mut later = run.clone();
        later.started_ms = run.started_ms + RUN_LIFETIME_MS + 60_000;
        let peer = Record {
            session_id: "peer".into(),
            finished_ms: Some(run.started_ms),
            changed: Some(Vec::new()),
            ..run.clone()
        };
        let record = serde_json::to_vec(&peer).unwrap();
        let mark = serde_json::to_vec(&edit(run.started_ms, None, &[])).unwrap();
        for (path, whole) in [
            (record_path(state, "peer", false), &record),
            (record_path(state, "peer", true), &record),
            (open_mark(state, "peer"), &mark),
            (marks(state).join("peer.json"), &mark),
        ] {
            let is_run = whole == &record;
            for left in [Vec::new(), vec![0; whole.len()], whole[..5].to_vec()] {
                replace_unsynced(&path, &left).unwrap();
                assert!(load(state, "peer").is_none());
                assert_eq!(contested(run) == changed, is_run, "{path:?} {left:?}");
                assert_eq!(overlapping(state, run).incomplete, !is_run);
                assert!(contested(&later).is_empty());
                assert!(!overlapping(state, &later).incomplete);
            }
            fs::remove_file(&path).unwrap();
        }
        assert!(contested(run).is_empty());
        assert!(!overlapping(state, run).incomplete);
    }

    #[test]
    fn a_torn_file_from_before_the_boot_leaves_a_later_change_credited() {
        let state =
            std::env::temp_dir().join(format!("ls-torn-boot-{}-{}", std::process::id(), now_ms()));
        crate::fs::local::private_directory(&state).unwrap();
        crate::fs::local::private_directory(&marks(&state).join(OPEN)).unwrap();
        const MINUTE: u64 = 60_000;
        SINCE_BOOT.set(Some(10 * MINUTE));
        let now = now_ms();
        let run = |workspace: &str, started_ms: u64, started_clock_ms: u64| -> Record {
            serde_json::from_value(serde_json::json!({
                "session_id": "mine", "workspace": workspace, "admitted": false,
                "started_ms": started_ms, "started_clock_ms": started_clock_ms,
                "before": {"Err": "test"}, "finished_ms": null, "changed": null,
            }))
            .unwrap()
        };
        let changed = ["a.txt".to_owned()];
        let credited = |run: &Record| {
            let mut writing = |_: &Record| running::Running::Writing;
            contested(&state, "own", run, &changed, &mut writing).is_empty()
                && !overlapping(&state, run).incomplete
        };
        for file in [
            record_path(&state, "peer", false),
            record_path(&state, "peer", true),
            open_mark(&state, "peer"),
        ] {
            let written = |at: u64| {
                replace_unsynced(&file, b"{\"ses").unwrap();
                let at = UNIX_EPOCH + std::time::Duration::from_millis(at);
                let torn = fs::OpenOptions::new().write(true).open(&file).unwrap();
                torn.set_modified(at).unwrap();
            };
            let started = now - MINUTE;
            written(now - 11 * MINUTE);
            for workspace in ["/w", "/elsewhere"] {
                assert!(credited(&run(workspace, started, 9 * MINUTE)), "{file:?}");
            }
            assert!(!credited(&run("/w", started, 0)), "boot not known");
            SINCE_BOOT.set(Some(0));
            assert!(!credited(&run("/w", started, 9 * MINUTE)), "boot not known");
            SINCE_BOOT.set(Some(10 * MINUTE));

            written(now - 9 * MINUTE);
            assert!(!credited(&run("/w", started, 9 * MINUTE)), "{file:?}");
            written(now + 50 * MINUTE);
            assert!(!credited(&run("/w", started, 9 * MINUTE)), "set back since");
            written(now - 39 * MINUTE);
            let before_it_was_set = now - 31 * MINUTE;
            assert!(
                !credited(&run("/w", before_it_was_set, 9 * MINUTE)),
                "set forward during the run"
            );
            fs::remove_file(&file).unwrap();
        }
        SINCE_BOOT.set(None);
        fs::remove_dir_all(&state).unwrap();
    }

    /// The marks a shell run is compared with are incomplete when one is torn
    /// or there was no time to read them all.
    #[test]
    fn torn_or_unread_edit_marks_make_a_runs_overlapping_edits_incomplete() {
        let state = std::env::temp_dir().join(format!(
            "ls-marks-unread-{}-{}",
            std::process::id(),
            now_ms()
        ));
        crate::fs::local::private_directory(&state).unwrap();
        crate::fs::local::private_directory(&marks(&state).join(OPEN)).unwrap();
        let now = now_ms();
        let run = Record {
            session_id: "shell".into(),
            workspace: PathBuf::from("/w"),
            started_ms: now,
            admitted: false,
            before: Err("test".into()),
            finished_ms: None,
            changed: None,
            unobserved: None,
            contested: Vec::new(),
            pending: false,
            named: Vec::new(),
            writes_only_named: false,
            process_unseen: false,
            background: false,
            names_sender: false,
            caller: None,
            sender_calls: Vec::new(),
            edited_elsewhere: Vec::new(),
            reformatted: Vec::new(),
            command: None,
            moves_checkout: false,
            checkout: None,
            started_clock_ms: 0,
            finished_clock_ms: None,
        };
        assert!(!overlapping(&state, &run).incomplete);
        assert!(!overlapping_edits(&state, &run, Instant::now()).incomplete);

        torn_files_are_incomplete(&state, &run);

        write_mark(&open_mark(&state, "peer"), &edit(now, None, &[])).unwrap();
        let unread = overlapping_edits(&state, &run, Instant::now());
        assert!(unread.incomplete && unread.marks.is_empty());
        let read = overlapping(&state, &run);
        assert!(!read.incomplete && read.marks.len() == 1);
        fs::remove_dir_all(&state).unwrap();
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let state =
                std::env::temp_dir().join(format!("ls-marks-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&state);
            Self(state)
        }

        fn finishes(&self, operation: &str, finished_ms: u64) {
            let path = open_mark(&self.0, operation);
            write_mark(&path, &edit(finished_ms, Some(finished_ms), &[])).unwrap();
            into_its_folder(&self.0, &path, finished_ms).unwrap();
        }

        fn seen(&self, started_ms: u64, started_clock_ms: u64) -> Vec<EditMark> {
            let run = serde_json::from_value(serde_json::json!({
                "session_id": "shell", "workspace": "/w", "admitted": false,
                "started_ms": started_ms, "started_clock_ms": started_clock_ms,
                "before": {"Err": "test"}, "finished_ms": null, "changed": null,
            }));
            let found = overlapping(&self.0, &run.unwrap());
            assert!(!found.incomplete);
            found.marks
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_mark_that_moves_while_marks_are_read_is_seen_once() {
        let folder = Folder::new("moving");
        let begun = std::sync::atomic::AtomicUsize::new(0);
        const EDITS: usize = 400;
        let root = Path::new("/w");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in 0..EDITS {
                    let id = format!("edit-{n}");
                    edit_started(&folder.0, &id, "peer", root, BTreeMap::new()).unwrap();
                    begun.store(n + 1, Ordering::Release);
                    edit_finished(&folder.0, &id, "peer", root, BTreeMap::new()).unwrap();
                }
            });
            let mut before = 0;
            while before < EDITS {
                before = begun.load(Ordering::Acquire);
                let seen = folder.seen(now_ms() - DAY_MS, 0).len();
                let after = begun.load(Ordering::Acquire) + 1;
                assert!((before..=after).contains(&seen), "{before} {seen} {after}");
            }
        });
        assert_eq!(folder.seen(now_ms() - DAY_MS, 0).len(), EDITS);

        let unfinished = edit(now_ms(), None, &[]);
        write_mark(&open_mark(&folder.0, "edit-0"), &unfinished).unwrap();
        let seen = folder.seen(now_ms() - DAY_MS, 0);
        assert_eq!(seen.len(), EDITS);
        assert!(seen.iter().all(|mark| mark.finished_ms.is_some()));
    }

    #[test]
    fn marks_at_the_turn_of_a_folder_or_dated_after_now_are_read() {
        let folder = Folder::new("turn");
        SINCE_BOOT.set(Some(DAY_MS));
        let turn = (now_ms() / FOLDER_MS - 3) * FOLDER_MS;
        let later = now_ms() + 60 * FOLDER_MS;
        for finished in [turn - 1, turn, turn + FOLDER_MS - 1, later] {
            folder.finishes(&finished.to_string(), finished);
        }
        let seen = |started: u64, set_back: u64| -> Vec<u64> {
            let clock = DAY_MS - (now_ms() - started) - set_back;
            let marks = folder.seen(started, clock).into_iter();
            marks.filter_map(|mark| mark.finished_ms).collect()
        };
        assert_eq!(seen(turn + 1, 0), [turn + FOLDER_MS - 1, later]);
        assert_eq!(seen(turn - 1000, 0).len(), 4);
        let set_back = seen(turn + FOLDER_MS + 1_000, 2 * FOLDER_MS);
        assert_eq!(set_back.len(), 4, "the clock was set back since");
        SINCE_BOOT.set(None);
    }

    #[test]
    fn a_finished_mark_that_was_not_moved_is_read_and_moved_later() {
        let folder = Folder::new("unmoved");
        let now = now_ms();
        let path = open_mark(&folder.0, "edit");
        write_mark(&path, &edit(now, Some(now), &[])).unwrap();
        assert_eq!(folder.seen(now - 1, 0).len(), 1);
        assert_eq!(close_edits(&folder.0, "peer"), 0, "it was finished");
        assert!(!path.exists() && finished_folder(&folder.0, now).join("edit.json").exists());
        assert_eq!(folder.seen(now - 1, 0).len(), 1);

        write_mark(&path, &edit(now, None, &[])).unwrap();
        assert_eq!(close_edits(&folder.0, "other"), 0);
        assert!(path.exists());
        assert_eq!(close_edits(&folder.0, "peer"), 1);
        assert!(!path.exists());
    }

    #[test]
    fn a_folder_removed_under_a_hook_is_made_again_and_a_result_sent_twice_counts_once() {
        let folder = Folder::new("again");
        let root = Path::new("/w");
        let finish = |id: &str| edit_finished(&folder.0, id, "peer", root, BTreeMap::new());
        edit_started(&folder.0, "one", "peer", root, BTreeMap::new()).unwrap();
        finish("one").unwrap();
        for (made, _) in finished_folders(&folder.0).collect::<Vec<_>>() {
            fs::remove_dir_all(made).unwrap();
        }
        finish("two").unwrap();
        let first = folder.seen(now_ms() - DAY_MS, 0);
        assert_eq!(first.len(), 1);
        finish("two").unwrap();
        assert_eq!(folder.seen(now_ms() - DAY_MS, 0), first);
    }

    #[test]
    fn a_result_sent_again_within_two_minutes_is_not_a_second_edit() {
        SINCE_BOOT.set(Some(DAY_MS));
        for seconds_ago in [15, 45, 75, 110, 120] {
            let folder = Folder::new("repeated");
            let finished = now_ms() - seconds_ago * 1_000;
            let path = open_mark(&folder.0, "edit");
            let first = edit(finished, Some(finished), &[("a.txt", Some("0"), Some("1"))]);
            write_mark(&path, &first).unwrap();
            into_its_folder(&folder.0, &path, finished).unwrap();
            let after = BTreeMap::from([("a.txt".to_owned(), Some(present("1")))]);
            edit_finished(&folder.0, "edit", "peer", Path::new("/w"), after).unwrap();
            let clock = DAY_MS - seconds_ago * 1_000;
            assert_eq!(folder.seen(finished, clock), [first], "{seconds_ago} s");
            let later = folder.seen(finished + FOLDER_MS, clock + FOLDER_MS);
            assert_eq!(later, [], "{seconds_ago} s");
        }
        SINCE_BOOT.set(None);
    }

    #[test]
    fn marks_an_earlier_version_left_are_read_and_finished() {
        let folder = Folder::new("beside");
        let now = now_ms();
        let beside = |name: &str| marks(&folder.0).join(format!("{name}.json"));
        write_mark(&beside("finished"), &edit(now, Some(now), &[])).unwrap();
        let mut open = edit(now, None, &[("a.txt", Some("1"), None)]);
        open.workspace = workspace_identity(Path::new("/w"));
        write_mark(&beside("open"), &open).unwrap();
        assert_eq!(folder.seen(now - 1, 0).len(), 2);
        let after = BTreeMap::from([("a.txt".to_owned(), Some(present("2")))]);
        edit_finished(&folder.0, "open", "peer", Path::new("/w"), after).unwrap();
        assert!(!beside("open").exists());
        let seen = folder.seen(now - 1, 0);
        let versions = seen.iter().find_map(|mark| mark.files.get("a.txt"));
        assert_eq!(versions.unwrap().before, Some(present("1")));
        assert_eq!(versions.unwrap().after, Some(present("2")));
    }
}

#[cfg(test)]
mod checkout_timing {
    use super::*;

    fn record(extra: serde_json::Value) -> serde_json::Value {
        let mut record = serde_json::json!({
            "session_id": "s", "workspace": "/w", "started_ms": 1_700_000_000_000_u64,
            "admitted": true, "before": {"Err": "test"}, "finished_ms": 1_700_000_000_300_u64,
            "changed": null, "started_clock_ms": 1_000,
        });
        record
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        record
    }

    #[test]
    fn a_record_without_its_workspace_or_start_clock_is_not_read() {
        for field in ["workspace", "started_clock_ms"] {
            let mut older = record(serde_json::json!({}));
            older.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Record>(older).is_err(), "{field}");
        }
    }

    #[test]
    fn durations_come_from_the_daemons_clock() {
        let mut record: Record = serde_json::from_value(record(serde_json::json!({}))).unwrap();
        assert_eq!(record.checkout_timing(5_000), (4_000, 0));
        assert_eq!(record.checkout_finish_clock(5_000), None);
        record.finished_clock_ms = Some(1_250);
        assert_eq!(record.checkout_timing(5_000), (250, 3_750));
        assert_eq!(record.checkout_timing(100), (250, 0));
        assert_eq!(record.checkout_finish_clock(5_000), Some(1_250));
        assert_eq!(record.checkout_finish_clock(100), None);
        record.started_clock_ms = 2_000;
        assert_eq!(record.checkout_finish_clock(5_000), None);
    }
}
