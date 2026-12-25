use crate::ownership::worktree::{
    baseline::{give_up, owes_a_picture, take_pictures},
    push_hook,
};
use langspan_core::{Command, State};
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const LONGEST: Duration = Duration::from_secs(60);
static WAITING: Mutex<Option<VecDeque<Batch>>> = Mutex::new(None);
static WITHOUT_A_COPY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Batch {
    state_dir: PathBuf,
    root: PathBuf,
    workspace_id: String,
    sessions: BTreeSet<String>,
}

pub(super) struct Owed {
    root: PathBuf,
    workspace_id: String,
    picture_for: Option<String>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn owed(state: &State, state_dir: &Path, command: &Command) -> Option<Owed> {
    let (workspace_id, picture_for) = match command {
        Command::SessionRegister {
            session_id,
            workspace_id,
            ..
        } if owes_a_picture(state_dir, session_id) => {
            (workspace_id.as_str(), Some(session_id.clone()))
        }
        Command::SessionSeen { session_id } => {
            let session = state.sessions().get(session_id.as_str())?;
            (session.workspace_id.as_str(), None)
        }
        _ => return None,
    };
    let workspace = state.workspaces().get(workspace_id)?;
    Some(Owed {
        root: PathBuf::from(&workspace.root),
        workspace_id: workspace_id.to_owned(),
        picture_for,
    })
}

#[cfg(test)]
static WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn take(state_dir: &Path, owed: Owed) {
    let Owed {
        root,
        workspace_id,
        picture_for,
    } = owed;
    let mut waiting = lock(&WAITING);
    let idle = waiting.is_none();
    let queue = waiting.get_or_insert_default();
    if let Some(batch) = queue
        .iter_mut()
        .find(|b| b.state_dir == state_dir && b.root == root)
    {
        batch.sessions.extend(picture_for);
        return;
    }
    queue.push_back(Batch {
        state_dir: state_dir.to_owned(),
        root,
        workspace_id,
        sessions: picture_for.into_iter().collect(),
    });
    if !idle {
        return;
    }
    let thread = std::thread::Builder::new().name("langspan-first-picture".into());
    if let Err(error) = thread.spawn(drain) {
        *waiting = None;
        drop(waiting);
        crate::text::log_line::log_json(&serde_json::json!({
            "level": "warn", "event": "first_picture_not_taken", "detail": error.to_string()
        }));
    }
}

fn next_batch() -> Option<Batch> {
    let mut waiting = lock(&WAITING);
    let batch = waiting.as_mut()?.pop_front();
    if batch.is_none() {
        *waiting = None;
    }
    batch
}

fn drain() {
    #[cfg(test)]
    WORKERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    while let Some(Batch {
        state_dir,
        root,
        workspace_id,
        sessions,
    }) = next_batch()
    {
        if !sessions.is_empty() {
            push_hook::complete(&root, &state_dir, Instant::now() + LONGEST);
        }
        let result = crate::shell::keep_a_copy(&state_dir, &root, Instant::now() + LONGEST);
        if let Some(line) = copy_warning(&root, &workspace_id, result) {
            crate::text::log_line::log_json(&line);
        }
        if !take_pictures(
            &state_dir,
            &root,
            sessions.iter().map(String::as_str),
            Instant::now() + LONGEST,
        ) {
            for id in sessions {
                give_up(&state_dir, &id);
            }
        }
    }
}

fn copy_warning(
    root: &Path,
    workspace_id: &str,
    result: Result<bool, crate::git::GitError>,
) -> Option<serde_json::Value> {
    match result {
        Ok(true) => {
            lock(&WITHOUT_A_COPY).remove(root);
        }
        Err(why) if lock(&WITHOUT_A_COPY).insert(root.to_owned()) => {
            return Some(serde_json::json!({
                "level": "warn", "event": "index_copy_not_kept", "workspace_id": workspace_id,
                "detail": why.to_string()
            }));
        }
        Ok(false) | Err(_) => {}
    }
    None
}

#[test]
fn warning_once_across_a_skipped_turn() {
    let root = Path::new("/absent/checkout");
    let skipped = crate::shell::keep_a_copy(root, root, Instant::now() + LONGEST);
    assert!(skipped.is_ok());
    let failed = || Err(crate::git::GitError::TimedOut);
    let lines: Vec<_> = [failed(), failed(), skipped, failed()]
        .into_iter()
        .filter_map(|result| copy_warning(root, "app", result))
        .collect();
    assert_eq!(lines.len(), 1);
    let line = lines.first().unwrap();
    assert_eq!(line.get("event").unwrap(), "index_copy_not_kept");
    assert_eq!(line.get("workspace_id").unwrap(), "app");
    assert!(copy_warning(root, "app", Ok(true)).is_none());
    assert!(copy_warning(root, "app", failed()).is_some());
    assert!(!line.to_string().contains(root.to_str().unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_during_a_listing_gets_one_more_turn_on_the_same_worker() {
        use crate::ownership::worktree::baseline;
        use std::{fs, thread};
        let Some(trace) = crate::text::test_setting::var_os("LANGSPAN_TEST_PICTURE_TRACE") else {
            let trace = std::env::temp_dir().join(format!("pictures-{}", std::process::id()));
            use crate::process::bounded::{BoundedOutput, Capture, run_configured};
            let capture = Capture::Complete(65536);
            let exe = std::env::current_exe().unwrap();
            let output = run_configured(exe, Instant::now() + LONGEST, capture, capture, |cmd| {
                cmd.args(["--exact", thread::current().name().unwrap(), "--nocapture"])
                    .env("LANGSPAN_TEST_PICTURE_TRACE", &trace)
                    .env("GIT_TRACE2_EVENT", &trace);
            })
            .unwrap();
            let _ = fs::remove_file(trace);
            let BoundedOutput::Exited {
                status,
                stdout,
                stderr,
            } = output
            else {
                panic!("picture test timed out");
            };
            assert!(status.success(), "{}", String::from_utf8_lossy(&stderr));
            assert!(String::from_utf8_lossy(&stdout).contains("1 passed"));
            return;
        };
        let state = std::env::temp_dir().join(format!("picture-state-{}", std::process::id()));
        fs::create_dir(&state).unwrap();
        let root = state.join("repo");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let until = Instant::now() + LONGEST;
        let git = |args: &[&str]| crate::git::output(&root, args, until, 1024).unwrap();
        git(&["init", "-q", "--object-format=sha1"]);
        let tree = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let commit = git(&[who.as_slice(), &["commit-tree", tree, "-m", "start"]].concat());
        let commit = String::from_utf8(commit).unwrap();
        git(&["update-ref", "HEAD", commit.trim()]);
        let start = |i: usize, at| {
            let id = i.to_string();
            baseline::begin(at, &state, (&id, &id));
            take(
                &state,
                Owed {
                    root: root.clone(),
                    workspace_id: "app".into(),
                    picture_for: Some(id),
                },
            );
        };
        let (tx, rx) = std::sync::mpsc::channel();
        *lock(&baseline::LISTED) = Some(tx);
        start(0, 0);
        let resume = rx.recv_timeout(LONGEST).unwrap();
        start(1, 0);
        fs::write(root.join("new"), "changed").unwrap();
        let stamp = baseline::stamp_ms(&root.join("new")).unwrap();
        for i in 2..200 {
            start(i, stamp - (i % 2) as u64);
        }
        resume.send(()).unwrap();
        let done = || {
            Ok((0..200)
                .all(|i| !owes_a_picture(&state, &i.to_string()))
                .then_some(()))
        };
        crate::process::bounded::poll_until(until, Duration::from_millis(10), done)
            .unwrap()
            .unwrap();
        let mut seen = BTreeSet::new();
        for file in fs::read_dir(state.join("baseline")).unwrap() {
            let bytes = fs::read(file.unwrap().path()).unwrap();
            let picture: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let i: usize = picture
                .get("by")
                .unwrap()
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            assert!(seen.insert(i));
            let dirty = picture.get("dirty").unwrap().as_object().unwrap();
            let version = match i {
                0 => None,
                _ if i.is_multiple_of(2) => {
                    Some(crate::fs::file_state::version_of(Some(b"changed")))
                }
                _ => Some(langspan_core::FileState::Missing),
            };
            let version = version.map(|version| serde_json::json!(version));
            assert_eq!(dirty.get("new"), version.as_ref());
        }
        assert_eq!(seen, (0..200).collect());
        let listings = fs::read_to_string(trace)
            .unwrap()
            .lines()
            .filter(|line| line.contains(r#""event":"start""#) && line.contains(r#""status""#))
            .count();
        let workers = WORKERS.load(std::sync::atomic::Ordering::Relaxed);
        fs::remove_dir_all(state).unwrap();
        assert_eq!((listings, workers), (2, 1));
    }
}
