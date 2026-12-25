use crate::ownership::worktree::{
    baseline::{give_up, owes_a_picture, take_picture},
    push_hook,
};
use langspan_core::{Command, State};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const LONGEST: Duration = Duration::from_secs(60);
static LOOKING: Mutex<()> = Mutex::new(());
static WAITING: Mutex<BTreeSet<Owed>> = Mutex::new(BTreeSet::new());
static WITHOUT_A_COPY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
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

pub(super) fn take(state_dir: &Path, owed: Owed) {
    if !lock(&WAITING).insert(owed.clone()) {
        return;
    }
    let (state_dir, asked) = (state_dir.to_owned(), owed.clone());
    let look = move || {
        let _turn = lock(&LOOKING);
        lock(&WAITING).remove(&owed);
        let Owed {
            root,
            workspace_id,
            picture_for,
        } = owed;
        if picture_for.is_some() {
            push_hook::complete(&root, &state_dir, Instant::now() + LONGEST);
        }
        let result = crate::shell::keep_a_copy(&state_dir, &root, Instant::now() + LONGEST);
        if let Some(line) = copy_warning(&root, &workspace_id, result) {
            crate::text::log_line::log_json(&line);
        }
        if let Some(session_id) = picture_for
            && !take_picture(&state_dir, &root, &session_id, Instant::now() + LONGEST)
        {
            give_up(&state_dir, &session_id);
        }
    };
    let thread = std::thread::Builder::new().name("langspan-first-picture".into());
    if let Err(error) = thread.spawn(look) {
        lock(&WAITING).remove(&asked);
        crate::text::log_line::log_json(&serde_json::json!({
            "level": "warn", "event": "first_picture_not_taken", "detail": error.to_string()
        }));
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
