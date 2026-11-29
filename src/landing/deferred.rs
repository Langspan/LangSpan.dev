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

use super::{Landed, gate};
use langspan_core::{Command, Outcome};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DIRECTORY: &str = "land-queue";
/// The most waiting landings read, and the largest file of one.
const MAX_WAITING: usize = 256;
const MAX_FILE: u64 = 64 * 1024;
const MAX_COMMITS: usize = 512;
const TELL_BUDGET: Duration = Duration::from_secs(10);
const SHOWN_PATHS: usize = 5;

/// One landing that waits for the line to start again.
#[derive(Debug, Serialize, Deserialize)]
struct Waiting {
    session: String,
    commits: Vec<String>,
    queued_ms: u64,
}

fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join(DIRECTORY)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Queue `session`'s landing of `commits`. The same commits of the same
/// session are queued once: asking again keeps the first place.
pub(super) fn enqueue(
    state_dir: &Path,
    session: &str,
    commits: &[String],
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
    let entry = Waiting {
        session: session.to_owned(),
        commits: commits.to_vec(),
        queued_ms: now_ms(),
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
    let Ok(read) = fs::read_dir(directory(state_dir)) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, Waiting)> = read
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .take(MAX_WAITING)
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_FILE {
                return None;
            }
            let entry: Waiting = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            (entry.commits.len() <= MAX_COMMITS).then_some((path, entry))
        })
        .collect();
    found.sort_by(|a, b| (a.1.queued_ms, &a.0).cmp(&(b.1.queued_ms, &b.0)));
    found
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
            let tag = json["result"].as_str().unwrap_or("finished");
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

fn tell(state_dir: &Path, workspace_id: &str, session: &str, text: String, id: &str) {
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
    let answer = crate::client::call_until(state_dir, &request, deadline).map(|r| r.outcome);
    if !matches!(answer, Ok(Outcome::MessageSent { .. })) {
        eprintln!(
            "{}",
            serde_json::json!({"level": "warn", "message":
                format!("could not tell session {session} how its queued landing ended: {answer:?}")})
        );
    }
}

/// Run the waiting landings, oldest first, from the checkout at `root`,
/// after a promotion passed. Each goes through the same gate as any landing
/// and its session is told how it ended. One that finds the line stopped
/// again stays queued, and so does everything behind it. Returns how many
/// ran.
pub(super) fn drain(state_dir: &Path, root: &Path) -> usize {
    let mut ran = 0;
    for (path, entry) in waiting(state_dir) {
        let id = crate::ids::wire_id(
            "queued-landing-run",
            &[&entry.session, &path.to_string_lossy()],
        );
        let outcome = gate::land_commits(
            state_dir,
            root,
            &id,
            &entry.commits,
            Some(&entry.session),
            0,
        );
        if matches!(&outcome, Ok(r) if matches!(r.landing, Landed::LineStopped { .. })) {
            break;
        }
        let workspace = crate::client::status_from(state_dir, &["workspaces"])
            .ok()
            .and_then(|(state, _)| {
                gate::registered(&state, root, Instant::now() + TELL_BUDGET)
                    .ok()
                    .map(|(_, id)| id)
            });
        // Gone before it is told, so a failure to tell never runs it twice.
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
    ran
}
