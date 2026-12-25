use crate::{ids::user_workspace_id, install::quote};
use langspan_core::{State, Workspace};
use std::path::{Path, PathBuf};

pub(super) fn shown<'a>(state: &'a State, root: Option<&Path>) -> Vec<&'a Workspace> {
    let all = state.workspaces().values();
    let Some(here) = here(root) else {
        return Vec::new();
    };
    for folder in here.ancestors() {
        let own: Vec<_> = all
            .clone()
            .filter(|one| std::fs::canonicalize(&one.root).is_ok_and(|root| root == folder))
            .collect();
        if !own.is_empty() || folder.join(".git").exists() {
            return own;
        }
    }
    Vec::new()
}

fn here(root: Option<&Path>) -> Option<PathBuf> {
    let here = root.map_or_else(std::env::current_dir, |root| Ok(root.to_path_buf()));
    here.and_then(std::fs::canonicalize).ok()
}

pub(super) fn perhaps_renamed(
    state: &State,
    shown: &[&Workspace],
    root: Option<&Path>,
) -> Option<(bool, String)> {
    let begun = match shown {
        [] => None,
        [one] if one.workspace_id == user_workspace_id(Path::new(&one.root)) => Some(one),
        _ => return None,
    };
    let here = here(root)?;
    let mut folders = here.ancestors();
    let folder = folders.find(|folder| folder.join(".git").exists())?;
    let all = state.workspaces().values();
    let keeps = |one: &&Workspace| {
        let id = one.workspace_id.as_str();
        state.notes().get(id).is_some_and(|notes| !notes.is_empty())
    };
    let missing: Vec<&Workspace> = all
        .filter(|one| !Path::new(&one.root).is_dir())
        .filter(|one| begun.is_none() || keeps(one))
        .collect();
    let (which, id) = match missing.as_slice() {
        [] => return None,
        [one] => (
            format!(
                "the folder {:?} of workspace {}",
                one.root, one.workspace_id
            ),
            quote(&one.workspace_id),
        ),
        many => (
            format!(
                "the folders of {} workspaces (`langspan workspace list`)",
                many.len()
            ),
            "ID".into(),
        ),
    };
    let to = quote(&folder.to_string_lossy());
    let folder = folder.display();
    let (has, first) = match begun {
        None => ("has no workspace".into(), String::new()),
        Some(one) => (
            format!("began workspace {}", one.workspace_id),
            format!(
                "`langspan workspace remove {} --apply`, which drops what was recorded here since, and then ",
                quote(&one.workspace_id)
            ),
        ),
    };
    Some((
        false,
        format!(
            "{folder} {has}, and {which} could not be found. If it was moved or renamed to here, run {first}`langspan workspace move {id} {to}`."
        ),
    ))
}
