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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Owed {
    root: PathBuf,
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
        let Owed { root, picture_for } = owed;
        if picture_for.is_some() {
            push_hook::complete(&root, &state_dir, Instant::now() + LONGEST);
        }
        crate::shell::keep_a_copy(&state_dir, &root, Instant::now() + LONGEST);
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
