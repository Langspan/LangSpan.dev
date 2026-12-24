use super::stale_request_id;
use crate::install::{Vendor, project_registrations, quote};
use langspan_core::{State, Workspace};
use std::path::{Path, PathBuf};

pub(super) fn shown<'a>(state: &'a State, root: Option<&Path>, every: bool) -> Vec<&'a Workspace> {
    let all = state.workspaces().values();
    if every {
        return all.collect();
    }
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

pub(super) fn findings(
    state: &State,
    shown: &[&Workspace],
    root: Option<&Path>,
) -> impl Iterator<Item = (bool, String)> {
    let renamed = perhaps_renamed(state, shown, root);
    renamed.into_iter().chain(finding(state, shown))
}

fn perhaps_renamed(
    state: &State,
    shown: &[&Workspace],
    root: Option<&Path>,
) -> Option<(bool, String)> {
    let here = here(root).filter(|_| shown.is_empty())?;
    let checkout = here.ancestors().find(|folder| folder.join(".git").exists());
    let folder = checkout.unwrap_or(&here);
    let all = state.workspaces().values();
    let missing: Vec<&Workspace> = all.filter(|one| !Path::new(&one.root).is_dir()).collect();
    let hooked: Vec<_> = Vendor::ALL
        .into_iter()
        .filter_map(|vendor| project_registrations(vendor, folder).ok())
        .flatten()
        .collect();
    let named = missing.iter().find(|one| {
        hooked
            .iter()
            .any(|hook| hook.workspace_id == one.workspace_id)
    });
    let (which, id, request_id) = match (named, missing.as_slice()) {
        (_, []) => return None,
        (Some(one), _) | (None, [one]) => (
            format!(
                "the folder {:?} of workspace {}",
                one.root, one.workspace_id
            ),
            quote(&one.workspace_id),
            quote(&stale_request_id("move", &one.workspace_id, &one.root)),
        ),
        (None, many) => (
            format!(
                "the folders of {} workspaces (`langspan workspace list`)",
                many.len()
            ),
            "ID".into(),
            "NEW_ID".into(),
        ),
    };
    let to = quote(&folder.to_string_lossy());
    Some((
        false,
        format!(
            "{} has no workspace, and {which} could not be found. If it was moved or renamed to here, run `langspan workspace move {id} {to} --request-id {request_id}`.",
            folder.display()
        ),
    ))
}

fn finding(state: &State, shown: &[&Workspace]) -> Option<(bool, String)> {
    let others: Vec<&Workspace> = state
        .workspaces()
        .values()
        .filter(|one| !shown.iter().any(|own| own.workspace_id == one.workspace_id))
        .collect();
    if others.is_empty() {
        return None;
    }
    let (kept, gone): (Vec<&Workspace>, Vec<&Workspace>) = others
        .iter()
        .copied()
        .partition(|one| Path::new(&one.root).is_dir());
    let gone = gone.len();
    let failed = kept
        .iter()
        .filter(|one| state.scan_failures().contains_key(&one.workspace_id))
        .count();
    let mut text = format!(
        "{} other workspace(s), not checked here: `langspan doctor --all` checks every one.",
        others.len()
    );
    if failed > 0 {
        text.push_str(&format!(" The last scan of {failed} failed."));
    }
    if gone > 0 {
        text.push_str(&format!(
            " The folder of {gone} was not found (deleted, moved, or on a disk that is not connected): `langspan workspace move ID NEW_ROOT` keeps a moved one with its notes, `langspan workspace remove ID` shows what removing one ends, and `langspan workspace list` names them."
        ));
    }
    Some((true, text))
}
