//! Landings in batches (issue #886, ADR 0054): one gate run for every
//! landing that waits for the push turn, instead of one run each.
//!
//! A gate as thorough as CI's full lane takes most of an hour, and the push
//! turn lets one landing run it at a time, so landings one by one cap a
//! repository at a few dozen a day. Instead, each `land COMMIT...` first
//! records its commits here, one small file per landing, and then waits for
//! the turn. Whoever holds the turn lands everything recorded: the commits of
//! every waiting landing, oldest first, cherry-picked onto the newest tip and
//! gated once. When that run fails, the batch is split in halves and each
//! half is tried on its own (bisection), so a change that breaks the gate or
//! conflicts is found and refused alone while the rest land.
//!
//! Each landing's result is written next to its file, and its session is told
//! through the coordinator. A landing whose process still waits reads that
//! result when it gets the turn, without running anything. A batch carries
//! only landings whose process still waits: one killed, or that stopped
//! waiting, is canceled as a single landing is. Only the turn holder
//! reads or removes waiting files, and a file is created exclusively, so no
//! two writers share one; the same session landing the same commits twice is
//! one landing. Commit IDs are checked as commits before they are recorded,
//! and the files are owner-only, like the rest of the state directory.

use super::{Landed, Run, Target};
use crate::checks::integrate::pick::{self, Picked};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DIRECTORY: &str = "land-batch";
const DONE: &str = "done";
/// The most landings one batch carries; the rest wait for the next. A batch
/// of `MAX_BATCH` makes at most `RUNS` gate runs when bisected to the end.
pub(super) const MAX_BATCH: usize = 8;
/// Batches one turn runs at most, to reach the landing that holds it.
pub(super) const BATCHES: u32 = 4;
pub(super) const RUNS: u32 = (2 * MAX_BATCH as u32 - 1) * BATCHES;
const MAX_FILE: u64 = 64 * 1024;
const MAX_FILES: usize = 1024;
/// Results kept this long for a landing to read back.
const KEPT_DONE: Duration = Duration::from_secs(7 * 24 * 3600);
/// Picking a batch's commits, before each run.
const PICK_BUDGET: Duration = Duration::from_secs(120);

/// Sending one message to a landing's session.
pub(super) const TELL_BUDGET: Duration = Duration::from_secs(10);

/// One landing that waits for a batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    #[serde(skip)]
    pub key: String,
    pub session: Option<String>,
    pub commits: Vec<String>,
    pub queued_ms: u64,
    pub submitted: bool,
    /// The landing process that waits for it. A batch carries only the
    /// landings whose process still waits: one killed or stopped is
    /// canceled, as a single landing is.
    pub process: Option<langspan_core::ProcessIdentity>,
}

/// How a landing ended in a batch another landing ran.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Done {
    /// The landing record that carried it, when it landed.
    pub landing_id: Option<String>,
    /// Why it did not land, for a person.
    pub failed: Option<String>,
    retryable: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    state_disk_floor: bool,
}

fn directory(state_dir: &Path, workspace_id: &str) -> PathBuf {
    state_dir.join(DIRECTORY).join(workspace_id)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn private_dir(path: &Path) -> Result<(), crate::Error> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    Ok(builder.create(path)?)
}

/// Write `bytes` to a new file at `path`, owner-only; `false` when it exists.
fn create(path: &Path, bytes: &[u8]) -> Result<bool, crate::Error> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(bytes)?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// The record at `path`, or `None`. A record LangSpan before 0.52.0 wrote,
/// without `submitted` or `retryable`, is skipped with a warning.
fn read_small<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    read_record(path).map_err(|earlier| earlier.map(warn)).ok()
}

/// The waiting landing at `path`, or `None`. One LangSpan before 0.52.0
/// recorded, without `submitted`, is removed with a warning; one a newer
/// LangSpan recorded is kept for it, with a warning.
fn read_entry(path: &Path) -> Option<Entry> {
    match classify(path) {
        Ok(entry) => Some(entry),
        Err(Some(Unread::Earlier(_))) => {
            if fs::remove_file(path).is_ok() {
                warn(removed(path));
            }
            None
        }
        Err(Some(Unread::Newer(line))) => {
            warn(line);
            None
        }
        Err(None) => None,
    }
}

fn removed(path: &Path) -> String {
    format!(
        "removed {}: a waiting landing recorded by LangSpan before 0.52.0; land its commits again",
        path.display()
    )
}

fn warn(message: String) {
    crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message": message}));
}

/// The record at `path`; when there is none to read, the line that names
/// one from before 0.52.0 or from a newer LangSpan.
fn read_record<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Option<String>> {
    classify(path)
        .map_err(|unread| unread.map(|(Unread::Earlier(line) | Unread::Newer(line))| line))
}

/// A record this build can't read, by who wrote it, with the line that
/// says so.
enum Unread {
    Earlier(String),
    Newer(String),
}

fn classify<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Option<Unread>> {
    let meta = fs::symlink_metadata(path).map_err(|_| None)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(None);
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| None)?).map_err(|error| {
        let message = error.to_string();
        if ["submitted", "retryable"]
            .iter()
            .any(|field| message.starts_with(&format!("missing field `{field}`")))
        {
            return Some(Unread::Earlier(format!(
                "skipped {}: a landing batch record written by LangSpan before 0.52.0; move it aside and land its commits again",
                path.display()
            )));
        }
        crate::text::newer_record(path, &error).map(Unread::Newer)
    })
}

/// Record a landing of `commits` by `session` for the next batch, once.
/// Returns its key.
pub(super) fn key(session: Option<&str>, commits: &[String]) -> String {
    let mut fields = vec![session.unwrap_or("")];
    fields.extend(commits.iter().map(String::as_str));
    crate::ids::wire_id("batched-landing", &fields)
}

pub(super) fn enqueue(
    state_dir: &Path,
    workspace_id: &str,
    session: Option<&str>,
    commits: &[String],
) -> Result<String, crate::Error> {
    enqueue_after(state_dir, workspace_id, session, commits, 0)
}

/// [`enqueue`], recorded as queued after `after_ms` when it is new, so
/// landings recorded in one millisecond keep their order (issue #1936).
pub(super) fn enqueue_after(
    state_dir: &Path,
    workspace_id: &str,
    session: Option<&str>,
    commits: &[String],
    after_ms: u64,
) -> Result<String, crate::Error> {
    let directory = directory(state_dir, workspace_id);
    private_dir(&directory)?;
    let key = super::submission::current_key(state_dir, workspace_id, &key(session, commits))?;
    let path = directory.join(format!("{key}.json"));
    let previous = read_entry(&path);
    let queued_ms = previous
        .as_ref()
        .map_or_else(|| now_ms().max(after_ms + 1), |e| e.queued_ms);
    let receipt = super::submission::directory(state_dir, workspace_id, &key);
    let entry = Entry {
        key: key.clone(),
        session: session.map(str::to_owned),
        commits: commits.to_vec(),
        queued_ms,
        submitted: super::submission::queued(&receipt, queued_ms)?,
        process: crate::process::identify(std::process::id()).ok(),
    };
    let landed_before = match done(state_dir, workspace_id, &key) {
        Some(Done {
            landing_id: Some(_),
            ..
        }) => true,
        Some(_) => {
            let _ = fs::remove_file(done_path(state_dir, workspace_id, &key));
            false
        }
        None => false,
    };
    if !landed_before {
        let bytes = serde_json::to_vec(&entry)?;
        if entry.submitted && previous.as_ref().is_none_or(|old| !waits(old)) {
            crate::fs::local::replace_file(&path, &bytes, true)?;
        } else {
            create(&path, &bytes)?;
        }
    }
    Ok(key)
}

fn done_path(state_dir: &Path, workspace_id: &str, key: &str) -> PathBuf {
    directory(state_dir, workspace_id)
        .join(DONE)
        .join(format!("{key}.json"))
}

/// The result of the landing `key`, once a batch ran it.
pub(super) fn done(state_dir: &Path, workspace_id: &str, key: &str) -> Option<Done> {
    read_small(&done_path(state_dir, workspace_id, key))
}

/// When the landing `key`, still waiting, was recorded.
pub(super) fn queued_ms(state_dir: &Path, workspace_id: &str, key: &str) -> Option<u64> {
    let path = directory(state_dir, workspace_id).join(format!("{key}.json"));
    read_entry(&path).map(|entry| entry.queued_ms)
}

/// The commits every landing recorded here still waits to land, read
/// without changing the queue.
pub(super) fn queued_commits(state_dir: &Path, workspace_id: &str) -> Vec<String> {
    let Ok(read) = fs::read_dir(directory(state_dir, workspace_id)) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .take(MAX_FILES)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|path| classify(&path).ok())
        .flat_map(|entry: Entry| entry.commits)
        .collect()
}

/// Up to `MAX_BATCH` waiting landings that `keep` lets land now, oldest
/// first. A file that can't be read as one is left alone, and one `keep`
/// refuses keeps its place for a later batch.
fn waiting(state_dir: &Path, workspace_id: &str, keep: &dyn Fn(&Entry) -> bool) -> Vec<Entry> {
    let Ok(read) = fs::read_dir(directory(state_dir, workspace_id)) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .take(MAX_FILES)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|path| {
            let key = path.file_stem()?.to_str()?.to_owned();
            let entry = read_entry(&path)?;
            if !waits(&entry) {
                if !entry.submitted {
                    let _ = fs::remove_file(&path);
                }
                return None;
            }
            Some(Entry { key, ..entry })
        })
        .collect();
    entries.sort_by(|a, b| (a.queued_ms, &a.key).cmp(&(b.queued_ms, &b.key)));
    entries.retain(|entry| keep(entry));
    entries.truncate(MAX_BATCH);
    entries
}

/// Whether the process that recorded `entry` still runs. Where processes
/// can't be told apart, it is taken to. A zombie, exited but not yet reaped
/// by a parent that is stopped or busy, does not.
fn waits(entry: &Entry) -> bool {
    entry.process.as_ref().is_none_or(|process| {
        crate::process::probe(process) == langspan_core::LivenessStatus::Alive
    })
}

/// Take the landing `key` out of the queue unrun, as when its process stops
/// waiting.
pub(super) fn leave(state_dir: &Path, workspace_id: &str, key: &str) {
    let _ = fs::remove_file(directory(state_dir, workspace_id).join(format!("{key}.json")));
}

/// Write the result of `entry` and take it out of the queue.
fn finish(state_dir: &Path, workspace_id: &str, entry: &Entry, result: &Done) {
    let directory = directory(state_dir, workspace_id);
    let written = private_dir(&directory.join(DONE)).and_then(|()| {
        let path = done_path(state_dir, workspace_id, &entry.key);
        let _ = fs::remove_file(&path);
        create(&path, &serde_json::to_vec(result)?).map(|_| ())
    });
    if let Err(e) = written {
        crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message":
                format!("could not record how batched landing {} ended: {e}", entry.key)}));
    }
    let _ = fs::remove_file(directory.join(format!("{}.json", entry.key)));
}

/// Remove results older than `KEPT_DONE`.
fn prune(state_dir: &Path, workspace_id: &str) {
    let Ok(read) = fs::read_dir(directory(state_dir, workspace_id).join(DONE)) else {
        return;
    };
    for path in read
        .filter_map(Result::ok)
        .take(MAX_FILES)
        .map(|e| e.path())
    {
        let old = fs::symlink_metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > KEPT_DONE);
        if old {
            let _ = fs::remove_file(path);
        }
    }
}

/// What one gate run, or a refusal before it, gave a set of landings.
type Settled = Vec<(Entry, Landed)>;

/// Land the waiting landings that `keep` lets land now while the push turn
/// is held, through `run`. Every one ends with a result: landed, or refused
/// with the reason, after bisection. `request_id` is the holder's; each run
/// gets its own from it.
#[allow(clippy::too_many_arguments)]
pub(super) fn settle(
    state_dir: &Path,
    root: &Path,
    template: &Target,
    request_id: &str,
    run: &mut Run,
    keep: &dyn Fn(&Entry) -> bool,
) -> Result<Settled, crate::Error> {
    let mut entries = Vec::new();
    for entry in waiting(state_dir, &template.workspace_id, keep) {
        if entry.submitted && !super::submission::pending(state_dir, root, template, &entry.key)? {
            leave(state_dir, &template.workspace_id, &entry.key);
        } else {
            entries.push(entry);
        }
    }
    super::submission::BatchRun::selected(state_dir, &template.workspace_id, &entries)?;
    let mut runs = 0u32;
    let mut settled = Vec::new();
    try_together(
        state_dir,
        root,
        template,
        request_id,
        entries,
        run,
        &mut runs,
        &mut settled,
    )?;
    prune(state_dir, &template.workspace_id);
    Ok(settled)
}

/// Record which session landed each replayed commit of a batch (issue #1044).
fn record_batch_attribution(
    state_dir: &Path,
    workspace: &str,
    session_by_orig: &std::collections::BTreeMap<String, String>,
    replayed_map: &[(String, String)],
    landing: &langspan_core::Landing,
) {
    let mut by_session: std::collections::BTreeMap<&str, Vec<String>> =
        std::collections::BTreeMap::new();
    for (orig_oid, picked_oid) in replayed_map {
        let Some(session) = session_by_orig.get(orig_oid) else {
            continue;
        };
        let pushed = landing
            .rebased
            .iter()
            .find(|r| r.from == *picked_oid)
            .map(|r| r.to.clone())
            .unwrap_or_else(|| landing.commit_oid.clone());
        by_session.entry(session.as_str()).or_default().push(pushed);
    }
    for (session, commits) in by_session {
        super::promote::repair::record_landed_commits(state_dir, workspace, session, &commits);
    }
}

/// Land `entries` in one gate run; when that is refused for something one
/// of them may cause, try each half on its own.
#[allow(clippy::too_many_arguments)]
fn try_together(
    state_dir: &Path,
    root: &Path,
    template: &Target,
    request_id: &str,
    entries: Vec<Entry>,
    run: &mut Run,
    runs: &mut u32,
    settled: &mut Settled,
) -> Result<(), crate::Error> {
    if entries.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + PICK_BUDGET;
    let mut picks = Vec::new();
    let mut session_by_orig = std::collections::BTreeMap::new();
    for entry in &entries {
        match pick::picks(root, &entry.commits, deadline) {
            Ok(more) => {
                if let Some(session) = &entry.session {
                    for p in &more {
                        session_by_orig.insert(p.commit.clone(), session.clone());
                    }
                }
                picks.extend(more);
            }
            Err(_) if entries.len() > 1 => {
                return split(
                    state_dir, root, template, request_id, entries, run, runs, settled,
                );
            }
            Err(e) => return Err(e),
        }
    }
    let base =
        crate::checks::integrate::remote_tip(root, &template.remote, &template.onto, deadline)?;
    let mut replayed_map = Vec::new();
    let landed = match pick::pick_onto(root, &base, &picks, deadline)? {
        Picked::Tip { tip, .. } if tip == base => Landed::NothingToLand {
            target_oid: base,
            attempts: Vec::new(),
        },
        Picked::Tip { tip, replayed, .. } => {
            replayed_map = replayed;
            *runs += 1;
            let target = Target {
                branches: vec![tip],
                ..template.clone()
            };
            let batch = super::submission::BatchRun::waiting(
                state_dir,
                &template.workspace_id,
                &entries,
                &replayed_map,
            );
            run(&target, &format!("{request_id}-batch-{runs}"), &batch)?
        }
        Picked::Conflict {
            commit,
            paths,
            files,
        } => Landed::NotCombinable {
            target_oid: base,
            branch: commit.clone(),
            commit: Some(commit),
            paths,
            conflicts: files,
            attempts: Vec::new(),
        },
    };
    if matches!(landed, Landed::LineStopped { .. }) {
        return Ok(());
    }
    let one_of_them = matches!(
        landed,
        Landed::CheckFailed { .. } | Landed::NotCombinable { .. } | Landed::NotRebased { .. }
    );
    if one_of_them && entries.len() > 1 {
        return split(
            state_dir, root, template, request_id, entries, run, runs, settled,
        );
    }
    if let Landed::Landed { landing, .. } = &landed {
        record_batch_attribution(
            state_dir,
            &template.workspace_id,
            &session_by_orig,
            &replayed_map,
            landing,
        );
    }
    for entry in entries.iter().filter(|entry| entry.submitted) {
        let dir = super::submission::directory(state_dir, &template.workspace_id, &entry.key);
        super::submission::settled(
            &dir,
            &landed,
            &super::gate_log::latest(state_dir, &template.workspace_id),
        )?;
    }
    settled.extend(entries.into_iter().map(|entry| (entry, landed.clone())));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn split(
    state_dir: &Path,
    root: &Path,
    template: &Target,
    request_id: &str,
    mut entries: Vec<Entry>,
    run: &mut Run,
    runs: &mut u32,
    settled: &mut Settled,
) -> Result<(), crate::Error> {
    let second = entries.split_off(entries.len() / 2);
    try_together(
        state_dir, root, template, request_id, entries, run, runs, settled,
    )?;
    try_together(
        state_dir, root, template, request_id, second, run, runs, settled,
    )
}

/// Record how each settled landing ended and tell its session, except
/// `own`, which the caller reports itself.
pub(super) fn report(
    state_dir: &Path,
    workspace_id: &str,
    settled: &Settled,
    own: &str,
    log: &Path,
) {
    for (entry, landed) in settled {
        let result = match landed {
            Landed::Landed { landing, .. } => Done {
                landing_id: Some(landing.landing_id.clone()),
                failed: None,
                retryable: false,
                state_disk_floor: false,
            },
            other => Done {
                landing_id: None,
                failed: Some(failure(other, log)),
                retryable: entry.submitted && matches!(other, Landed::NotPushed { .. }),
                state_disk_floor: matches!(other, Landed::StateDiskFloor { .. }),
            },
        };
        finish(state_dir, workspace_id, entry, &result);
        if entry.key == own {
            continue;
        }
        if let Some(session) = &entry.session {
            let text = match (&result.landing_id, landed) {
                (Some(_), Landed::Landed { landing, .. }) => format!(
                    "Your landing of {} commit(s) landed in a batch as {} on {}; the gate passed on exactly that tree.",
                    entry.commits.len(),
                    landing.commit_oid,
                    landing.onto
                ),
                _ => format!(
                    "Your landing of {} commit(s) did not land: {}",
                    entry.commits.len(),
                    result.failed.as_deref().unwrap_or("")
                ),
            };
            tell(state_dir, workspace_id, session, text, &entry.key);
        }
    }
}

/// Why `landed` is not a landing, for a person.
pub(super) fn failure(landed: &Landed, log: &Path) -> String {
    match landed {
        Landed::GaveUp { attempts } => format!(
            "The remote target moved on all {} push attempts.",
            attempts.len()
        ),
        Landed::NotPushed { error, .. }
        | Landed::PushUnknown { error, .. }
        | Landed::PushedNotRecorded { error, .. }
        | Landed::Refused { error, .. } => error.clone(),
        Landed::StateDiskFloor { reason }
        | Landed::NotReady { reason, .. }
        | Landed::NotAdapted { reason, .. }
        | Landed::NotRebased { reason, .. } => reason.clone(),
        Landed::LineStopped { red, fix_line, .. } => {
            format!("The line stopped at {red}. {fix_line}")
        }
        Landed::Busy { reason, .. } => format!("could not take the push turn: {reason:?}"),
        Landed::CheckFailed { combined, .. } => {
            let details = super::gate_log::for_result(log, landed)
                .map(|path| {
                    super::gate_log::failure(&path)
                        .unwrap_or_else(|err| format!("Cannot read {}: {err}", path.display()))
                })
                .unwrap_or_default();
            format!("The gate failed on tree {}. {details}", combined.tree)
        }
        Landed::NotCombinable { paths, .. } => format!(
            "it conflicts with the branch in {}; edit those files so it fits, commit with --mine and land again.",
            paths.join(", ")
        ),
        Landed::NothingToLand { .. } => {
            "the branch already has every change in it; nothing was pushed.".into()
        }
        other => format!(
            "it ended as {}; land it again.",
            serde_json::to_value(other)
                .ok()
                .and_then(|v| v.get("result")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| "an unexpected result".into())
        ),
    }
}

/// The result for a landing a batch run by another landing settled:
/// `Landed::Landed` read back from the coordinator, or why it did not land.
pub(super) fn read_back(
    state: &langspan_core::State,
    workspace_id: &str,
    done: &Done,
) -> Result<Landed, crate::Error> {
    if done.retryable
        && let Some(reason) = &done.failed
    {
        return Err(super::submission::Transient(reason.clone()).into());
    }
    match (&done.landing_id, &done.failed) {
        (None, Some(reason)) if done.state_disk_floor => Ok(Landed::StateDiskFloor {
            reason: reason.clone(),
        }),
        (Some(id), _) => state
            .landings()
            .get(workspace_id)
            .and_then(|landings| landings.iter().find(|l| &l.landing_id == id))
            .map(|landing| Landed::Landed {
                landing: landing.clone(),
                attempts: Vec::new(),
                renames: Vec::new(),
                notes: Default::default(),
                waited_ms: 0,
                replayed: true,
                unfinished_push: None,
            })
            .ok_or_else(|| {
                format!("a batch landed these commits as landing {id}, which the coordinator no longer lists; check the branch with `git log`").into()
            }),
        (None, failed) => Err(format!(
            "Not landed in the batch another landing ran: {}",
            failed.as_deref().unwrap_or("no reason was recorded")
        )
        .into()),
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    /// 1 December 2026: a stopped parent left two landings' processes
    /// unreaped, and the turn holder carried both into its batch, where one
    /// broke the gate for the landing that held the turn.
    #[test]
    fn a_landing_whose_process_exited_unreaped_no_longer_waits() {
        let mut child = std::process::Command::new("sleep")
            .arg("0.2")
            .spawn()
            .unwrap();
        let entry = Entry {
            key: "k".into(),
            session: None,
            commits: Vec::new(),
            queued_ms: 0,
            submitted: false,
            process: crate::process::identify(child.id()).ok(),
        };
        assert!(entry.process.is_some() && waits(&entry));
        let deadline = Instant::now() + Duration::from_secs(10);
        while waits(&entry) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!waits(&entry), "the zombie still waits");
        child.wait().unwrap();
    }

    #[test]
    fn a_record_from_before_0_52_is_skipped_with_one_line_that_says_so() {
        let dir = std::env::temp_dir().join(format!("ls-batch-earlier-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        private_dir(&dir).unwrap();
        let entry = dir.join("entry.json");
        fs::write(
            &entry,
            br#"{"session":null,"commits":[],"queued_ms":1,"process":null}"#,
        )
        .unwrap();
        let done = dir.join("done.json");
        fs::write(&done, br#"{"landing_id":"l","failed":null}"#).unwrap();
        for (path, read) in [
            (&entry, read_record::<Entry>(&entry).map(|_| ())),
            (&done, read_record::<Done>(&done).map(|_| ())),
        ] {
            let skipped = read.unwrap_err().expect("an earlier record is named");
            assert_eq!(skipped.lines().count(), 1, "{skipped}");
            assert!(
                skipped.contains(&path.display().to_string())
                    && skipped.contains("LangSpan before 0.52.0")
                    && !skipped.contains("state directory"),
                "{skipped}"
            );
            assert!(read_small::<Entry>(path).is_none());
        }
        fs::write(&done, b"not json").unwrap();
        assert_eq!(read_record::<Done>(&done).unwrap_err(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_waiting_landing_from_before_0_52_is_removed_and_can_be_enqueued_again() {
        let state = std::env::temp_dir().join(format!("ls-batch-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        private_dir(&state).unwrap();
        let commits = ["c1".to_owned()];
        let earlier = br#"{"session":"s1","commits":["c1"],"queued_ms":1,"process":null}"#;
        let key = enqueue(&state, "ws", Some("s1"), &commits).unwrap();
        let path = directory(&state, "ws").join(format!("{key}.json"));
        fs::write(&path, earlier).unwrap();
        assert!(waiting(&state, "ws", &|_| true).is_empty());
        assert!(!path.exists());
        let line = removed(&path);
        assert!(
            line.contains(&path.display().to_string()) && !line.contains("state directory"),
            "{line}"
        );
        fs::write(&path, earlier).unwrap();
        assert_eq!(enqueue(&state, "ws", Some("s1"), &commits).unwrap(), key);
        let again: Entry = read_record(&path).unwrap();
        assert_eq!(
            (again.session.as_deref(), again.commits.as_slice()),
            (Some("s1"), &commits[..])
        );
        assert_ne!(again.queued_ms, 1);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_waiting_landing_from_a_newer_build_is_skipped_with_one_line_and_kept() {
        let state = std::env::temp_dir().join(format!("ls-batch-newer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        private_dir(&directory(&state, "ws")).unwrap();
        let path = directory(&state, "ws").join("newer.json");
        let newer = br#"{"session":"s1","commits":["c1"],"queued_ms":1,"submitted":false,"process":{"pid":1,"start_token":"t","from_the_future":1}}"#;
        fs::write(&path, newer).unwrap();
        let shown = path.display().to_string();
        assert_eq!(
            read_record::<Entry>(&path).unwrap_err(),
            Some(format!(
                "{shown} was written by a newer LangSpan (`from_the_future` is unknown to this build); upgrade, or move {shown} aside"
            ))
        );
        assert!(waiting(&state, "ws", &|_| true).is_empty());
        assert_eq!(fs::read(&path).unwrap(), newer);
        fs::remove_dir_all(state).unwrap();
    }
}

pub(super) fn tell(state_dir: &Path, workspace_id: &str, session: &str, text: String, id: &str) {
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("queued-landing-told", &[id]),
        langspan_core::Command::SendMessage {
            workspace_id: workspace_id.to_owned(),
            from: None,
            to: Some(session.to_owned()),
            text,
            paths: Vec::new(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    let deadline = Instant::now() + TELL_BUDGET;
    let answer = crate::ipc::client::call_until(state_dir, &request, deadline).map(|r| r.outcome);
    if !matches!(answer, Ok(langspan_core::Outcome::MessageSent { .. })) {
        crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message":
                format!("could not tell session {session} how its queued landing ended: {answer:?}")}));
    }
}
