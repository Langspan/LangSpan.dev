use langspan_core::{State, Workspace};
use std::path::Path;

pub(super) fn shown<'a>(state: &'a State, root: Option<&Path>, every: bool) -> Vec<&'a Workspace> {
    let all = state.workspaces().values();
    if every {
        return all.collect();
    }
    let here = root.map_or_else(std::env::current_dir, |root| Ok(root.to_path_buf()));
    let Ok(here) = here.and_then(std::fs::canonicalize) else {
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

pub(super) fn finding(state: &State, shown: &[&Workspace]) -> Option<(bool, String)> {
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
            " The folder of {gone} no longer exists: `langspan workspace prune` lists them, and `langspan workspace prune --apply` removes them all."
        ));
    }
    Some((true, text))
}
