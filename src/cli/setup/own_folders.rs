use crate::{
    Error,
    install::user_install::{Leftover, detect::UserHome, own_folders::not_allowed},
    ownership::{
        commit::git_hook::HookChange,
        own_folder::{HOOK, HOOK_IS_SET_IN, ON, all_folders, places, unfinished},
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) fn leftover(
    home: &Path,
    state_dir: &Path,
    purge: bool,
    (install, every_host): (bool, bool),
) -> Result<Option<Leftover>, Error> {
    let unfinished = || unfinished(all_folders(state_dir));
    Leftover::check(home, state_dir, purge, install, every_host, unfinished)
}

fn hook_not_set(own: &Path, apply: bool) -> Result<Option<PathBuf>, Error> {
    let note = own.join(HOOK_IS_SET_IN);
    let Ok(root) = fs::read_to_string(&note).map(PathBuf::from) else {
        return Ok(None);
    };
    if apply {
        if root.is_dir() {
            let ask = ["config", "--local", "--remove-section", HOOK];
            let until = Instant::now() + Duration::from_secs(10);
            crate::git::run_with_env(&root, &ask, &[], until, 4096)?;
        }
        fs::remove_file(note)?;
    }
    Ok(Some(
        format!("{HOOK} in {}", root.join(".git/config").display()).into(),
    ))
}

pub(super) fn folders_not_allowed(
    home: &UserHome,
    state_dir: &Path,
    apply: bool,
) -> Result<Vec<HookChange>, Error> {
    let mut changes = Vec::new();
    for own in places(state_dir) {
        let changed = not_allowed(home, &own, apply)?;
        let on = own.join(ON);
        if let Ok(root) = fs::read_to_string(&on) {
            if apply {
                fs::remove_file(on)?;
            }
            changes.push(HookChange {
                path: format!("the landing line of {root}").into(),
                applied: apply,
                content: None,
                advice: None,
            });
        }
        changes.extend(hook_not_set(&own, apply)?.map(|path| HookChange {
            path,
            applied: apply,
            content: None,
            advice: None,
        }));
        changes.extend(changed.map(|file| HookChange {
            path: format!("the agents' own folders in {}", file.display()).into(),
            applied: apply,
            content: None,
            advice: None,
        }));
    }
    Ok(changes)
}
