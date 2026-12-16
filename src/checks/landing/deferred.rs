//! A landing held while the line is stopped waits here instead of blocking
//! its agent (issue #814, ADR 0054).
//!
//! `land` with a session records the held commits as one small file in the
//! state directory and returns at once. When a promotion passes, `promote`
//! runs the waiting landings in the order they were queued, each through the
//! same gate as any landing, and tells the session that queued it what
//! happened: it reads that message on its next turn. One file per landing,
//! created exclusively, means no two writers share a file and the same
//! session landing the same commits twice queues them once.
//!
//! A landing that ran leaves a small record in `land-queue/ran/`: when it
//! was queued and ran, how many commits, and how it ended.

use super::{Landed, gate};
use langspan_core::{Command, Outcome};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DIRECTORY: &str = "land-queue";
const RAN: &str = "ran";
/// The ran records kept; older ones are removed when a drain ends.
const KEPT_RAN: usize = 256;
/// The most waiting landings read, and the largest file of one.
const MAX_WAITING: usize = 256;
const MAX_FILE: u64 = 64 * 1024;
const MAX_COMMITS: usize = 512;
const TELL_BUDGET: Duration = Duration::from_secs(10);
const SHOWN_PATHS: usize = 5;

/// One landing that waits for the line to start again.
#[derive(Debug, Serialize, Deserialize)]
struct Waiting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    submitted_workspace: Option<String>,
    session: String,
    commits: Vec<String>,
    queued_ms: u64,
}

fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join(DIRECTORY)
}

#[derive(Serialize, Deserialize)]
struct RanLanding {
    commits: usize,
    queued_ms: u64,
    ran_ms: u64,
    result: String,
}

/// Up to `MAX_WAITING` `.json` files in `directory`.
fn json_files(directory: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(directory) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .take(MAX_WAITING)
        .collect()
}

/// The JSON file at `path` as `T`, when it is a file no bigger than
/// `MAX_FILE`.
fn read_small<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Queue `session`'s landing of `commits`, in its place since `queued_ms`
/// when it already waited in line for the push turn, or from now. The same
/// commits of the same session are queued once: asking again keeps the
/// first place.
pub(super) fn enqueue(
    state_dir: &Path,
    workspace: &str,
    session: &str,
    commits: &[String],
    queued_ms: Option<u64>,
) -> Result<(), crate::Error> {
    use std::io::Write;
    let directory = directory(state_dir);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&directory)?;
    let mut fields = vec![session];
    fields.extend(commits.iter().map(String::as_str));
    let name = crate::ids::wire_id("queued-landing", &fields);
    let queued_ms = queued_ms.unwrap_or_else(now_ms);
    let key = super::batch::key(Some(session), commits);
    let key = super::submission::current_key(state_dir, workspace, &key)?;
    let submission = super::submission::directory(state_dir, workspace, &key);
    let entry = Waiting {
        submitted_workspace: super::submission::queued(&submission, queued_ms)?
            .then(|| workspace.to_owned()),
        session: session.to_owned(),
        commits: commits.to_vec(),
        queued_ms,
    };
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(directory.join(format!("{name}.json"))) {
        Ok(mut file) => Ok(file.write_all(&serde_json::to_vec(&entry)?)?),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// The waiting landings, oldest first, each with its file. A file that is
/// too big, unreadable or not an entry is left alone: it is not ours to
/// delete, and it must not stop the rest.
fn waiting(state_dir: &Path) -> Vec<(PathBuf, Waiting)> {
    let mut found: Vec<(PathBuf, Waiting)> = json_files(&directory(state_dir))
        .into_iter()
        .filter_map(|path| {
            let entry: Waiting = read_small(&path)?;
            (entry.commits.len() <= MAX_COMMITS).then_some((path, entry))
        })
        .collect();
    found.sort_by(|a, b| (a.1.queued_ms, &a.0).cmp(&(b.1.queued_ms, &b.0)));
    found
}

pub(crate) fn deferred_sessions(
    state_dir: &Path,
    state: &langspan_core::State,
) -> std::collections::BTreeSet<String> {
    waiting(state_dir)
        .into_iter()
        .filter_map(|(_, entry)| {
            let session = state.sessions().get(entry.session.as_str())?;
            entry
                .submitted_workspace
                .as_ref()
                .is_none_or(|id| *id == session.workspace_id)
                .then_some(entry.session)
        })
        .collect()
}

/// The landing's result tag, such as `landed`, or `not_run`.
fn result_tag(outcome: &Result<gate::GatedLanding, crate::Error>) -> String {
    let Ok(result) = outcome else {
        return "not_run".to_owned();
    };
    let json = serde_json::to_value(&result.landing).unwrap_or_default();
    let tag = json.get("result").and_then(serde_json::Value::as_str);
    tag.unwrap_or("finished").to_owned()
}

/// Record that `entry`, queued in the file `path`, ran with `result`.
fn record_ran(state_dir: &Path, path: &Path, entry: &Waiting, result: String) {
    let ran = RanLanding {
        commits: entry.commits.len(),
        queued_ms: entry.queued_ms,
        ran_ms: now_ms(),
        result,
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{stem}-{}.json", ran.ran_ms);
    let written = serde_json::to_vec(&ran)
        .map_err(crate::Error::from)
        .and_then(|bytes| {
            crate::fs::local::replace_private(&directory(state_dir).join(RAN), &name, &bytes)
        });
    if let Err(e) = written {
        crate::text::log_line::log_json(
            &serde_json::json!({"level": "warn", "message": format!("could not record how a queued landing ran: {e}")}),
        );
    }
}

/// Keep the newest `KEPT_RAN` ran records.
fn prune_ran(state_dir: &Path) {
    let directory = directory(state_dir).join(RAN);
    let Ok(read) = fs::read_dir(&directory) else {
        return;
    };
    let mut records: Vec<(u64, PathBuf)> = read
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|path| {
            let ran: Option<RanLanding> = read_small(&path);
            (ran.map_or(0, |r| r.ran_ms), path)
        })
        .collect();
    if records.len() <= KEPT_RAN {
        return;
    }
    records.sort();
    let over = records.len() - KEPT_RAN;
    for (_, path) in records.into_iter().take(over) {
        let _ = fs::remove_file(path);
    }
}

/// What running one waiting landing came to, as told to its session.
fn told(entry: &Waiting, outcome: &Result<gate::GatedLanding, crate::Error>) -> String {
    let waited = now_ms().saturating_sub(entry.queued_ms) / 1000;
    let head = format!(
        "Your queued landing of {} commit(s), held {waited} s while the integration branch was red,",
        entry.commits.len()
    );
    match outcome {
        Err(e) => format!("{head} could not run: {e}. Land again."),
        Ok(result) => {
            let json = serde_json::to_value(&result.landing).unwrap_or_default();
            let tag = result_tag(outcome);
            let paths: Vec<&str> = json["paths"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| p.as_str())
                        .take(SHOWN_PATHS)
                        .collect()
                })
                .unwrap_or_default();
            let files = match paths.is_empty() {
                true => String::new(),
                false => format!(" Files: {}.", paths.join(", ")),
            };
            let next = match result.landing.exit_code() {
                0 => " It is on the integration branch.",
                _ => " Nothing was pushed; fix that and land again.",
            };
            format!("{head} ended as `{tag}`.{files}{next}")
        }
    }
}

pub(super) fn tell(state_dir: &Path, workspace_id: &str, session: &str, text: String, id: &str) {
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("queued-landing-told", &[id]),
        Command::SendMessage {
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
    if !matches!(answer, Ok(Outcome::MessageSent { .. })) {
        crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message":
                format!("could not tell session {session} how its queued landing ended: {answer:?}")}));
    }
}

/// Run the waiting landings, oldest first, from the checkout at `root`,
/// after a promotion passed. Each goes through the same gate as any landing
/// and its session is told how it ended. A stopped line or a busy push
/// turn leaves that landing and everything behind it queued.
pub(super) fn drain(state_dir: &Path, root: &Path) -> usize {
    let mut ran = 0;
    for (path, entry) in waiting(state_dir) {
        if let Some(workspace) = &entry.submitted_workspace {
            let key = super::batch::key(Some(&entry.session), &entry.commits);
            match super::submission::after_green(state_dir, root, workspace, &key) {
                Ok(Some(result)) => {
                    record_ran(state_dir, &path, &entry, result.clone());
                    let _ = fs::remove_file(&path);
                    tell(
                        state_dir,
                        workspace,
                        &entry.session,
                        format!("Your held landing ended as {result}."),
                        &key,
                    );
                    ran += 1;
                }
                Ok(None) => continue,
                Err(error) => {
                    crate::text::log_line::log_text(&format!(
                        "Cannot resume held submission {key}: {error}"
                    ));
                    break;
                }
            }
            continue;
        }
        let id = super::fresh_id(
            &entry.session,
            "queued-landing-run",
            &[&path.to_string_lossy()],
        );
        let outcome = gate::land_commits(
            state_dir,
            root,
            &id,
            &entry.commits,
            Some(&entry.session),
            0,
        );
        if matches!(&outcome, Ok(r) if matches!(r.landing, Landed::LineStopped { .. } | Landed::Busy { .. }))
        {
            break;
        }
        let workspace = crate::ipc::client::status_from(state_dir, &["workspaces"])
            .ok()
            .and_then(|(state, _)| {
                gate::registered(&state, root, Instant::now() + TELL_BUDGET)
                    .ok()
                    .map(|(_, id)| id)
            });
        record_ran(state_dir, &path, &entry, result_tag(&outcome));
        let _ = fs::remove_file(&path);
        if let Some(workspace) = workspace {
            tell(
                state_dir,
                &workspace,
                &entry.session,
                told(&entry, &outcome),
                &id,
            );
        }
        ran += 1;
    }
    prune_ran(state_dir);
    ran
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_returns_the_oldest_landing_first() {
        let state = std::env::temp_dir().join(format!("ls-wait-order-{}", std::process::id()));
        let queue = directory(&state);
        crate::fs::local::private_directory(&queue).unwrap();
        for (name, queued_ms) in [("a", 20), ("b", 30), ("c", 10)] {
            let record =
                serde_json::json!({"commits": [name], "session": "s1", "queued_ms": queued_ms});
            fs::write(queue.join(format!("{name}.json")), record.to_string()).unwrap();
        }
        let waited: Vec<_> = waiting(&state)
            .iter()
            .map(|(_, entry)| 40 - entry.queued_ms)
            .collect();
        assert_eq!(waited, [30, 20, 10], "oldest first");
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn the_newest_ran_records_are_kept_and_read_back() {
        let state = std::env::temp_dir().join(format!("ls-land-queue-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        crate::fs::local::private_directory(&state).unwrap();
        enqueue(&state, "app", "s1", &["a".into(), "b".into()], None).unwrap();
        enqueue(&state, "app", "s1", &["a".into(), "b".into()], None).unwrap();
        let ran = directory(&state).join(RAN);
        for i in 0..KEPT_RAN as u64 + 2 {
            let record = RanLanding {
                commits: 1,
                queued_ms: i,
                ran_ms: i + 1,
                result: "landed".into(),
            };
            let bytes = serde_json::to_vec(&record).unwrap();
            crate::fs::local::replace_private(&ran, &format!("{i}.json"), &bytes).unwrap();
        }
        prune_ran(&state);
        let entries = waiting(&state);
        assert_eq!(entries.len(), 1, "queued once");
        assert_eq!(entries[0].1.commits, ["a", "b"]);
        let records: Vec<RanLanding> = json_files(&ran)
            .iter()
            .map(|path| read_small(path).unwrap())
            .collect();
        assert_eq!(records.len(), KEPT_RAN);
        assert_eq!(records.iter().map(|r| r.ran_ms).min(), Some(3));
        let _ = fs::remove_dir_all(&state);
    }
}
